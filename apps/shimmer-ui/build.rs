include!("../../tools/link_icon.rs");

fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into())
        // the simulation finds elements by name
        .with_debug_info(std::env::var_os("CARGO_FEATURE_SIM").is_some());
    slint_build::compile_with_config("../../ui/main.slint", config).unwrap();
    link_icon();
    // building the pages needs more stack than the default 1 MB
    println!("cargo:rustc-link-arg=-Wl,--stack,8388608");
}
