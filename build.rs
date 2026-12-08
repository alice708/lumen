fn main() {
    // A dark style, so the standard widgets match the dark theme used by the screens.
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/main.slint", config).unwrap();
}
