//! A numeric notification-area icon, attached to the existing eframe window.
use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use eframe::CreationContext;
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        UI::{
            Shell::{
                DefSubclassProc, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
                NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
                RemoveWindowSubclass, SetWindowSubclass, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreateIcon, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
                IsIconic, MF_STRING, PostMessageW, RegisterWindowMessageW, SW_RESTORE, SW_SHOW,
                SetForegroundWindow, ShowWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
                TrackPopupMenu, WM_APP, WM_CONTEXTMENU, WM_LBUTTONUP, WM_NCDESTROY, WM_NULL,
                WM_RBUTTONUP,
            },
        },
    },
    core::w,
};

use super::{Item, Stage};

const TRAY: u32 = WM_APP + 41;
const REFRESH: u32 = WM_APP + 42;
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

pub(super) struct Indicator {
    hwnd: HWND,
}

impl Indicator {
    pub(super) fn new(cc: &CreationContext<'_>) -> Self {
        let hwnd = super::super::window::native(cc).filter(|&hwnd| {
            // SAFETY: eframe creates its HWND on this thread. The subclass holds
            // only a registered message number, never a pointer into the app.
            unsafe {
                let created = RegisterWindowMessageW(w!("TaskbarCreated"));
                SetWindowSubclass(hwnd, Some(callback), 1, created as usize) != 0
            }
        });
        Self {
            hwnd: hwnd.unwrap_or_default(),
        }
    }

    pub(super) fn notifier(&self) -> impl Fn() + Send + Sync + 'static + use<> {
        let hwnd = self.hwnd as usize;
        move || {
            if hwnd != 0 {
                // SAFETY: PostMessageW is thread-safe and carries no data.
                unsafe { PostMessageW(hwnd as HWND, REFRESH, 0, 0) };
            }
        }
    }

    pub(super) fn update(&mut self, item: Option<&Item>) -> bool {
        if self.hwnd.is_null() {
            return false;
        }
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        };
        let Some(item) = item else {
            // SAFETY: the HWND and icon ID identify this app's icon.
            unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
            return false;
        };
        data.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE | NIF_SHOWTIP;
        data.uCallbackMessage = TRAY;
        data.szTip = tooltip(&item.tooltip());
        let pixels = badge(item.stage);
        let mask = [0u8; SIDE * SIDE / 8];
        // SAFETY: 32 pixels per row aligns both the 1-bit mask and BGRA image.
        // CreateIcon copies both buffers. Explorer in turn copies the HICON.
        unsafe {
            data.hIcon = CreateIcon(
                std::ptr::null_mut(),
                SIDE as i32,
                SIDE as i32,
                1,
                32,
                mask.as_ptr(),
                pixels.as_ptr().cast(),
            );
            if data.hIcon.is_null() {
                return false;
            }
            let mut visible = Shell_NotifyIconW(NIM_MODIFY, &data) != 0;
            if !visible && Shell_NotifyIconW(NIM_ADD, &data) != 0 {
                visible = true;
                data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                Shell_NotifyIconW(NIM_SETVERSION, &data);
            }
            DestroyIcon(data.hIcon);
            visible
        }
    }
}

impl Drop for Indicator {
    fn drop(&mut self) {
        self.update(None);
        if !self.hwnd.is_null() {
            // SAFETY: the same window thread, callback and ID as in new().
            unsafe { RemoveWindowSubclass(self.hwnd, Some(callback), 1) };
        }
    }
}

/// Return Some(true) to quit, Some(false) to open, None on dismissal.
fn menu(hwnd: HWND) -> Option<bool> {
    // SAFETY: invoked on the owning thread with our live window. All text
    // is NUL terminated, and the popup is destroyed before returning.
    unsafe {
        let mut point = POINT::default();
        if GetCursorPos(&mut point) == 0 {
            return None;
        }
        let popup = CreatePopupMenu();
        if popup.is_null() {
            return None;
        }
        AppendMenuW(popup, MF_STRING, 1, w!("Открыть Drops"));
        AppendMenuW(popup, MF_STRING, 2, w!("Завершить Drops"));
        SetForegroundWindow(hwnd);
        let selection = TrackPopupMenu(
            popup,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(popup);
        match selection {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }
}

unsafe extern "system" fn callback(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    created: usize,
) -> LRESULT {
    // SAFETY: Windows calls this on the thread that owns hwnd. Forward all
    // unrelated messages, including Explorer's TaskbarCreated broadcast.
    unsafe {
        if msg == TRAY {
            let action = match lp as u32 & 0xffff {
                NIN_SELECT | NIN_KEYSELECT | WM_LBUTTONUP => Some(false),
                WM_CONTEXTMENU | WM_RBUTTONUP => menu(hwnd),
                _ => None,
            };
            if let Some(quit) = action {
                ShowWindow(
                    hwnd,
                    if IsIconic(hwnd) != 0 {
                        SW_RESTORE
                    } else {
                        SW_SHOW
                    },
                );
                SetForegroundWindow(hwnd);
                super::reopened(quit);
            }
            return 0;
        }
        if msg == REFRESH || (created != 0 && msg == created as u32) {
            super::refresh();
            if msg == REFRESH {
                return 0;
            }
        }
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(callback), id);
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

fn tooltip(text: &str) -> [u16; 128] {
    let mut tip = [0; 128];
    let mut pos = 0;
    for ch in text.chars() {
        if pos + ch.len_utf16() >= tip.len() {
            break;
        }
        pos += ch.encode_utf16(&mut tip[pos..]).len();
    }
    tip
}

const SIDE: usize = 32;

/// Explorer usually scales this to 16 logical pixels. Keep the caption short
/// and put the exact duration and reward name in the tooltip.
fn badge(stage: Stage) -> [[u8; 4]; SIDE * SIDE] {
    let (label, bg) = match stage {
        Stage::Watching(m) => {
            let label = match m.saturating_add(30) / 60 {
                _ if m < 1000 => m.to_string(),
                hours @ 0..=99 => format!("{hours}ч"),
                _ => "99+".into(),
            };
            (label, [134, 60, 244])
        }
        Stage::Idle => ("D".into(), [134, 60, 244]),
        Stage::Ready => ("✓".into(), [0, 140, 106]),
        Stage::Waiting => ("…".into(), [83, 78, 113]),
        Stage::Error => ("!".into(), [198, 41, 80]),
    };
    let [r, g, b] = bg;
    let mut pixels = std::array::from_fn(|i| {
        let edge = |v: usize| ((v as f32 - 15.5).abs() - 9.).max(0.);
        let coverage = (7. - edge(i % SIDE).hypot(edge(i / SIDE))).clamp(0., 1.);
        [b, g, r, 255].map(|v| (v as f32 * coverage) as u8)
    });
    let bytes = include_bytes!("../../../assets/inter/Inter-SemiBold.ttf");
    let Ok(font) = FontRef::try_from_slice(bytes) else {
        return pixels;
    };
    let height: f32 = if label.chars().count() == 1 { 38. } else { 32. };
    let scaled = font.as_scaled(height);
    let width: f32 = label
        .chars()
        .map(|c| scaled.h_advance(scaled.glyph_id(c)))
        .sum();
    let scale = PxScale {
        x: height * (28. / width).min(1.),
        y: height,
    };
    let font = font.as_scaled(scale);
    let baseline = match stage {
        Stage::Waiting => 18.,
        Stage::Ready => 26.,
        _ => 16. + height * 0.30,
    };
    let mut pen = point((32. - width.min(28.)) * 0.5, baseline);
    for ch in label.chars() {
        let glyph = font.glyph_id(ch).with_scale_and_position(scale, pen);
        pen.x += font.h_advance(glyph.id);
        if let Some(outline) = font.outline_glyph(glyph) {
            let corner = outline.px_bounds().min;
            outline.draw(|x, y, alpha| {
                let x = (corner.x + x as f32) as usize;
                let y = (corner.y + y as f32) as usize;
                if x < SIDE && y < SIDE {
                    for value in &mut pixels[y * SIDE + x] {
                        *value += ((255 - *value) as f32 * alpha.min(1.)) as u8;
                    }
                }
            });
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_reserves_the_terminator_and_keeps_surrogate_pairs_intact() {
        let end = tooltip(&format!("{}🎁", "а".repeat(125)));
        assert_eq!(
            String::from_utf16(&end[..127]).unwrap().chars().last(),
            Some('🎁')
        );
        assert_eq!(end[127], 0);
        let truncated = tooltip(&format!("{}🎁", "а".repeat(126)));
        assert_eq!(truncated[125], 'а' as u16);
        assert_eq!(truncated[126..], [0, 0]);
    }

    #[test]
    fn badge_keeps_exact_minutes_until_four_digits() {
        use Stage::Watching;
        assert!(badge(Watching(53)) != badge(Watching(54)));
        assert!(badge(Watching(99)) != badge(Watching(100)));
        assert!(badge(Watching(120)) != badge(Watching(121)));
        assert!(badge(Watching(998)) != badge(Watching(999)));
        assert!(badge(Watching(1000)) == badge(Watching(1021)));
        assert!(badge(Watching(1021)) != badge(Watching(1050)));
    }
}
