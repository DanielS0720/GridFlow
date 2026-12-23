use std::path::{Path, PathBuf};

use slint_build::{CompilerConfiguration, DefaultTranslationContext};

#[path = "build/update_key.rs"]
mod update_key;

fn main() {
    // Strings are translated by their English text alone: no implicit per-component context, so
    // the same text is translated once in the `.po` file. A string that needs a different
    // translation in another place uses an explicit context, `@tr("context" => "text")`.
    // So a word with two meanings (e.g. "Close" a window vs. "Close" a period) needs that context.
    //
    // Debug builds (and so the tests) keep the element type names and ids that the UI tests
    // search by; release builds leave them out.
    let debug = std::env::var("PROFILE").is_ok_and(|profile| profile == "debug");
    let config = CompilerConfiguration::new()
        .with_bundled_translations("lang")
        .with_default_translation_context(DefaultTranslationContext::None)
        .with_debug_info(debug);
    slint_build::compile_with_config("ui/app.slint", config).expect("the Slint UI compiles");
    windows_resource();
    update_trust();
}

/// Compiles in what the updates trust (spec §12.1), as `update_trust.rs` in `OUT_DIR`.
///
/// The owner's public key is `packaging/update-key.pub`. Without that file the build works and
/// updates are off; a file that is not a minisign Ed25519 public key
/// (`minisign -G -E`) stops the build.
///
/// `GRIDFLOW_UPDATE_KEY_FILE` is for test builds: it names another key file and turns on the
/// `gridflow_update_test_build` cfg. Only then may `GRIDFLOW_UPDATE_CA_FILE` name a PEM file with
/// one root certificate, trusted instead of the system's. In any other build that code does not
/// exist.
fn update_trust() {
    const KEY_FILE_ENV: &str = "GRIDFLOW_UPDATE_KEY_FILE";
    const CA_FILE_ENV: &str = "GRIDFLOW_UPDATE_CA_FILE";
    const PACKAGING: &str = "../../packaging";
    println!("cargo::rustc-check-cfg=cfg(gridflow_update_test_build)");
    println!("cargo::rerun-if-env-changed={KEY_FILE_ENV}");
    println!("cargo::rerun-if-env-changed={CA_FILE_ENV}");
    // The folder, not the key file: Cargo would run this script on every build while a file that
    // it watches is missing.
    println!("cargo::rerun-if-changed={PACKAGING}");
    println!("cargo::rerun-if-changed=build");

    let file_in_env = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let test_key = file_in_env(KEY_FILE_ENV);
    let test_ca = file_in_env(CA_FILE_ENV);
    assert!(
        test_ca.is_none() || test_key.is_some(),
        "{CA_FILE_ENV} is only for a build made with {KEY_FILE_ENV}"
    );
    let read = |path: &Path| {
        println!("cargo::rerun-if-changed={}", path.display());
        std::fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("{} cannot be read: {error}", path.display()))
    };
    let owner_key = Path::new(PACKAGING).join("update-key.pub");
    let key_file = match &test_key {
        Some(path) => Some(path.clone()),
        // `try_exists` fails, instead of saying no, when the file is there but out of reach.
        None => owner_key
            .try_exists()
            .expect("packaging/update-key.pub can be looked up")
            .then_some(owner_key),
    };
    let key = key_file.map(|path| {
        update_key::public_key(&read(&path))
            .unwrap_or_else(|error| panic!("{} cannot be the update key: {error}", path.display()))
    });
    let mut code = format!("pub(super) const PUBLIC_KEY: Option<&str> = {key:?};\n");
    if test_key.is_some() {
        println!("cargo::rustc-cfg=gridflow_update_test_build");
        println!(
            "cargo::warning=this build trusts the update key of {KEY_FILE_ENV}: never ship it"
        );
        let ca = test_ca.map(|path| {
            let pem = read(&path);
            update_key::one_certificate(&pem)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            pem
        });
        code += &format!("pub(super) const EXTRA_ROOT: Option<&str> = {ca:?};\n");
    }
    let out = std::env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR");
    std::fs::write(Path::new(&out).join("update_trust.rs"), code).expect("OUT_DIR can be written");
}

/// The icon and the version that Windows shows for `gridflow.exe`.
#[cfg(windows)]
fn windows_resource() {
    const ICON: &str = "../../packaging/icon/gridflow.ico";
    println!("cargo::rerun-if-changed={ICON}");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        winresource::WindowsResource::new()
            .set_icon(ICON)
            .set("ProductName", "GridFlow")
            .set("FileDescription", "GridFlow")
            .set("OriginalFilename", "gridflow.exe")
            .compile()
            .expect("the Windows resource compiles");
    }
}

#[cfg(not(windows))]
fn windows_resource() {}
