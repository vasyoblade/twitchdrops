//! HTTPS for Twitch. OAuth is added only to the fixed validation and GraphQL endpoints.
//! The CDN receives the same connection pool but never an account header.
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use reqwest::{
    StatusCode,
    blocking::{Client, RequestBuilder},
    header::{AUTHORIZATION, HeaderValue},
    redirect::Policy,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

// Public Twitch TV device-flow identifier. Overridable for a registered public client.
pub const TV_CLIENT_ID: &str = "ue6666qo983tsx6so1t0vnawi233wa";
const ID: &str = "https://id.twitch.tv/oauth2";
const MAX_JSON: u64 = 8 * 1024 * 1024;

pub struct Api {
    pub http: Client,
    pub bytes: u64,
    client_id: String,
    path: PathBuf,
    token: Option<Token>,
    pub user_id: String,
    pub account: Option<String>,
    check_at: Instant,
}

#[derive(Deserialize, Serialize)]
struct Token {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
}

#[derive(Deserialize)]
pub struct Challenge {
    pub user_code: String,
    device_code: String,
    pub expires_in: u64,
    pub interval: u64,
}

fn auth_header(value: &str) -> Result<HeaderValue> {
    let mut header = HeaderValue::from_str(&format!("OAuth {value}"))?;
    header.set_sensitive(true);
    Ok(header)
}

pub fn lock(dir: &Path) -> Result<File> {
    let mut dirs = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut dirs, 0o700);
    dirs.recursive(true).create(dir)?;
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("session.lock"))?;
    file.try_lock()
        .context("Этот профиль уже открыт в другом экземпляре Drops")?;
    Ok(file)
}

pub(crate) fn save_json(path: &Path, value: &impl Serialize) -> Result<()> {
    save_bytes(path, &serde_json::to_vec(value)?)
}

pub(crate) fn save_bytes(path: &Path, value: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut opts = File::options();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut file = opts.write(true).create_new(true).open(&tmp)?;
    let result = (|| {
        file.write_all(value)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

impl Api {
    pub fn search(&self) -> crate::search::Search {
        crate::search::Search {
            http: self.http.clone(),
            client_id: self.client_id.clone(),
        }
    }

    pub fn new(dir: &Path, client_id: String) -> Result<Self> {
        ensure!(
            !client_id.is_empty() && client_id.bytes().all(|b| b.is_ascii_alphanumeric()),
            "Неверный Client ID"
        );
        let http = Client::builder()
            .https_only(true)
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12))
            .user_agent(concat!("drops/", env!("CARGO_PKG_VERSION")))
            .build()?;
        let path = dir.join(format!("session-{client_id}.json"));
        Ok(Self {
            http,
            bytes: 0,
            client_id,
            path,
            token: None,
            user_id: String::new(),
            account: None,
            check_at: Instant::now(),
        })
    }

    fn json(&mut self, request: RequestBuilder) -> Result<(StatusCode, Value)> {
        let response = request
            .send()
            .map_err(|e| e.without_url())
            .context("Нет ответа от Twitch")?;
        let status = response.status();
        let mut buf = Vec::new();
        response
            .take(MAX_JSON + 1)
            .read_to_end(&mut buf)
            .context("Не удалось прочитать ответ Twitch")?;
        self.bytes = self.bytes.saturating_add(buf.len() as u64);
        ensure!(buf.len() as u64 <= MAX_JSON, "Слишком большой ответ Twitch");
        let data = serde_json::from_slice(&buf)
            .with_context(|| format!("Вместо JSON Twitch вернул HTTP {status}"))?;
        Ok((status, data))
    }

    pub fn device(&mut self) -> Result<Challenge> {
        let request = self
            .http
            .post(format!("{ID}/device"))
            .form(&[("client_id", self.client_id.as_str()), ("scopes", "")]);
        let (status, data) = self.json(request)?;
        ensure!(
            status.is_success(),
            "Twitch не выдал код устройства (HTTP {status}). Проверьте Client ID."
        );
        let code: Challenge = serde_json::from_value(data)?;
        ensure!(
            (4..=16).contains(&code.user_code.len())
                && code
                    .user_code
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-'),
            "Некорректный код устройства"
        );
        Ok(code)
    }

    pub fn confirm(&mut self, code: &mut Challenge) -> Result<bool> {
        let request = self.http.post(format!("{ID}/token")).form(&[
            ("client_id", self.client_id.as_str()),
            ("device_code", code.device_code.as_str()),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ]);
        let (status, data) = self.json(request)?;
        if !status.is_success() {
            match data["message"].as_str().or(data["error"].as_str()) {
                Some("authorization_pending") => return Ok(false),
                Some("slow_down") => {
                    code.interval = code.interval.saturating_add(5);
                    return Ok(false);
                }
                Some("expired_token") => bail!("Код истёк. Запросите новый код."),
                Some("access_denied") => bail!("Вход отклонён в Twitch."),
                _ => bail!("Вход не подтверждён (HTTP {status}). Запросите новый код."),
            }
        }
        self.token = Some(serde_json::from_value(data)?);
        self.validate()?;
        save_json(
            &self.path,
            self.token.as_ref().context("Нет токена Twitch")?,
        )?;
        Ok(true)
    }

    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }

    pub fn restore(&mut self) -> Result<()> {
        let data = match fs::read(&self.path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        self.token =
            Some(serde_json::from_slice(&data).context("Повреждён файл сессии. Войдите заново.")?);
        self.validate()
    }

    pub fn logout(&mut self) -> Result<()> {
        self.token = None;
        self.user_id.clear();
        self.account = None;
        if let Err(e) = fs::remove_file(&self.path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(e.into());
        }
        Ok(())
    }

    fn refresh(&mut self) -> Result<()> {
        let refresh = self
            .token
            .as_ref()
            .and_then(|t| t.refresh_token.as_deref())
            .context("Истёк срок входа. Войдите повторно.")?;
        let request = self.http.post(format!("{ID}/token")).form(&[
            ("grant_type", "refresh_token"),
            ("client_id", self.client_id.as_str()),
            ("refresh_token", refresh),
        ]);
        let (status, data) = self.json(request)?;
        ensure!(
            status.is_success(),
            "Не удалось обновить сессию. Войдите повторно."
        );
        let mut next: Token = serde_json::from_value(data)?;
        if next.refresh_token.is_none() {
            next.refresh_token = self.token.as_mut().and_then(|old| old.refresh_token.take());
        }
        save_json(&self.path, &next)?;
        self.token = Some(next);
        Ok(())
    }

    pub fn validate(&mut self) -> Result<()> {
        if self.account.is_some() && Instant::now() < self.check_at {
            return Ok(());
        }
        for attempt in 0..2 {
            let token = self.token.as_ref().context("Войдите в Twitch")?;
            let request = self
                .http
                .get(format!("{ID}/validate"))
                .header(AUTHORIZATION, auth_header(&token.access_token)?);
            let (status, data) = self.json(request)?;
            let ttl = data["expires_in"].as_u64().unwrap_or(3600);
            if attempt == 0
                && (status == StatusCode::UNAUTHORIZED
                    || (status.is_success() && (1..120).contains(&ttl)))
            {
                self.account = None;
                self.refresh()?;
                continue;
            }
            ensure!(
                status.is_success() && data["client_id"] == self.client_id,
                "Сессия Twitch недействительна. Войдите повторно."
            );
            self.user_id = data["user_id"]
                .as_str()
                .context("Twitch не вернул ID пользователя")?
                .to_owned();
            self.account = Some(
                data["login"]
                    .as_str()
                    .context("Нет логина Twitch")?
                    .to_owned(),
            );
            self.check_at = Instant::now()
                + Duration::from_secs(if ttl == 0 {
                    3300
                } else {
                    ttl.saturating_sub(90).clamp(30, 3300)
                });
            return Ok(());
        }
        bail!("Требуется повторный вход")
    }

    pub fn gql(&mut self, query: (&str, &str), variables: Value) -> Result<Value> {
        let (name, hash) = query;
        let mut request = self
            .http
            .post("https://gql.twitch.tv/gql")
            .header("Client-Id", self.client_id.as_str())
            .json(&json!({"operationName":name,"variables":variables,
              "extensions":{"persistedQuery":{"version":1,"sha256Hash":hash}}}));
        if let Some(token) = &self.token {
            request = request.header(AUTHORIZATION, auth_header(&token.access_token)?);
        }
        let (status, mut body) = self.json(request)?;
        if status == StatusCode::UNAUTHORIZED {
            self.check_at = Instant::now();
            bail!("Twitch отклонил сессию. Проверьте вход.");
        }
        ensure!(status.is_success(), "Twitch {name} — HTTP {status}");
        if let Some(err) = body["errors"].as_array().and_then(|l| l.first()) {
            let reason = match err["message"].as_str() {
                Some("PersistedQueryNotFound") => "изменилась версия запроса Twitch",
                Some("Unauthorized" | "unauthorized") => "нет доступа. Проверьте вход",
                _ => "Twitch отклонил запрос",
            };
            bail!("{name} — {reason}");
        }
        ensure!(
            body["data"].is_object(),
            "Twitch не вернул данные для {name}"
        );
        Ok(body["data"].take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_are_private() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "drops-storage-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&dir)?;
        let lock_file = lock(&dir)?;
        assert!(lock(&dir).is_err());
        let path = dir.join("token.json");
        let token = Token {
            access_token: "test-only".into(),
            refresh_token: None,
        };
        save_json(&path, &token)?;
        save_json(&path, &token)?;
        assert_eq!(
            serde_json::from_slice::<Token>(&fs::read(&path)?)?.access_token,
            "test-only"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(path)?.permissions().mode() & 0o077, 0);
        }
        drop(lock_file);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
