fn main() {
    // Keep generated item-tree debug information available so the native
    // accessibility tree (and the UI test ElementHandle API) can resolve
    // labels and roles in debug and test builds.
    let config = slint_build::CompilerConfiguration::new().with_debug_info(true);
    slint_build::compile_with_config("ui/main.slint", config)
        .expect("the Slint interface must compile");
}
