fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_edition((1, 19));
    slint_build::compile_with_config("ui/app.slint", config).unwrap();
    // Only on Windows itself: the check on Linux has no resource compiler.
    if cfg!(windows) {
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .set("ProductName", "Squiggle")
            .set("FileDescription", "Squiggle").compile().unwrap();
    }
}
