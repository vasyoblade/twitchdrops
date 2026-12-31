fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        windows_resources();
    }
}

#[cfg(windows)]
fn windows_resources() {
    use std::{env, fs, path::PathBuf};
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=assets/drops.ico");
    println!("cargo:rerun-if-changed=assets/drops.rc");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("drops.res");
    let version = env!("CARGO_PKG_VERSION");
    let resource = output.with_extension("rc");
    let template = include_str!("assets/drops.rc");
    fs::write(
        &resource,
        template
            .replace(
                "@VERSION_PARTS@",
                &format!("{},0", version.replace('.', ",")),
            )
            .replace("@VERSION@", version),
    )
    .expect("Failed to write the Windows resource file");
    let mut rc = find_msvc_tools::find(&env::var("TARGET").unwrap(), "rc.exe")
        .expect("Windows SDK resource compiler rc.exe is required");
    let status = rc
        .arg("/nologo")
        .arg("/fo")
        .arg(&output)
        .arg(&resource)
        .status()
        .expect("Failed to run rc.exe");
    assert!(status.success(), "Failed to compile Drops resources");
    println!("cargo:rustc-link-arg-bin=drops={}", output.display());
}
