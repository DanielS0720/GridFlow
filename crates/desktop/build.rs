use slint_build::{CompilerConfiguration, DefaultTranslationContext};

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
