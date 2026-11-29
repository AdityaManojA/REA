//! Windows only: embeds the icon, version info and manifest into rf.exe with `winresource`.
//! On other targets this does nothing. A failure here only warns: the exe is then built
//! without those resources. Set `RF_NO_WINRES=1` to skip embedding on purpose.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=rf.manifest");
    println!("cargo:rerun-if-changed=../../assets/icon/rf.ico");
    println!("cargo:rerun-if-env-changed=RF_NO_WINRES");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resources();
    }
}

#[cfg(windows)]
fn embed_resources() {
    use std::path::Path;

    if std::env::var_os("RF_NO_WINRES").is_some() {
        println!("cargo:warning=RF_NO_WINRES is set: not embedding icon, version info or manifest");
        return;
    }
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    // <workspace>/assets/icon/rf.ico, built without `..` so rc.exe gets a plain path.
    let root = Path::new(&dir).parent().and_then(Path::parent).unwrap_or_else(|| Path::new(&dir));
    let icon = root.join("assets").join("icon").join("rf.ico");
    let manifest = Path::new(&dir).join("rf.manifest");
    let mut res = winresource::WindowsResource::new();
    // ProductName, FileVersion and ProductVersion default to the Cargo package name/version.
    res.set("ProductName", "rf");
    res.set("FileDescription", "rf vector design editor");
    res.set("OriginalFilename", "rf.exe");
    res.set("InternalName", "rf");
    res.set("LegalCopyright", "Copyright (c) 2026 AdityaManojA. MIT licence.");
    match icon.to_str() {
        Some(p) if icon.is_file() => {
            res.set_icon(p);
        }
        _ => println!("cargo:warning=icon not found at {}: building without an exe icon", icon.display()),
    }
    match manifest.to_str() {
        Some(p) if manifest.is_file() => {
            res.set_manifest_file(p);
        }
        _ => println!("cargo:warning=manifest not found at {}: building without one", manifest.display()),
    }
    if let Err(e) = res.compile() {
        println!("cargo:warning=could not embed Windows resources ({e}); rf.exe will have no icon, version info or manifest");
    }
}

#[cfg(not(windows))]
fn embed_resources() {
    // Cross-compiling to Windows from another OS is not supported by this script.
    println!("cargo:warning=building for Windows from a non-Windows host: no resources embedded");
}
