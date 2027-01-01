fn main() {
    alexa_helper();
    wipro_helper();
    tauri_build::build()
}

/// The optional, self-contained Ubuntu AlexaPy helper. Build it with
/// scripts/build-alexa-helper.py; it contains no account or device data.
fn alexa_helper() {
    println!("cargo:rustc-check-cfg=cfg(alexa_helper)");
    println!("cargo:rerun-if-env-changed=KAGAZ_ALEXA_HELPER");
    let Ok(file) = std::env::var("KAGAZ_ALEXA_HELPER") else { return };
    assert_eq!(std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default(), "linux", "Alexa integration currently targets Ubuntu only");
    let file = std::path::Path::new(&file).canonicalize().expect("KAGAZ_ALEXA_HELPER must be an existing helper executable");
    assert!(file.is_file(), "KAGAZ_ALEXA_HELPER must be a file");
    println!("cargo:rerun-if-changed={}", file.display());
    println!("cargo:rustc-cfg=alexa_helper");
    println!("cargo:rustc-env=KAGAZ_ALEXA_HELPER_FILE={}", file.display());
}

/// A build can carry the Wipro sign-in's helper (docs/lights.md):
/// `KAGAZ_WIPRO_HELPER` is the packed file, named
/// `wipro-helper-<os>-<arch>-<hash>.tar.gz` for the system it runs on.
/// Without it the app is built as usual and cannot sign in to Wipro.
fn wipro_helper() {
    println!("cargo:rustc-check-cfg=cfg(wipro_helper)");
    println!("cargo:rerun-if-env-changed=KAGAZ_WIPRO_HELPER");
    let Ok(file) = std::env::var("KAGAZ_WIPRO_HELPER") else { return };
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    let arch = if var("CARGO_CFG_TARGET_ARCH") == "aarch64" { "arm64" } else { "x64" };
    let wanted = format!("wipro-helper-{}-{arch}-", var("CARGO_CFG_TARGET_OS"));
    let name = std::path::Path::new(&file).file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".tar.gz")).unwrap_or_default();
    assert!(name.starts_with(&wanted) && std::path::Path::new(&file).is_file(), "KAGAZ_WIPRO_HELPER has to be a file called {wanted}<hash>.tar.gz");
    println!("cargo:rerun-if-changed={file}");
    println!("cargo:rustc-cfg=wipro_helper");
    println!("cargo:rustc-env=KAGAZ_WIPRO_HELPER_FILE={file}");
    println!("cargo:rustc-env=KAGAZ_WIPRO_HELPER_NAME={name}");
}
