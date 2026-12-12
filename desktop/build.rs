fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("slint");
    // the exe's own icon (Explorer, taskbar pin, installer shortcut) and version info
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new().set_icon("icons/icon.ico").compile().expect("icon resource (needs windres on PATH)");
    }
}
