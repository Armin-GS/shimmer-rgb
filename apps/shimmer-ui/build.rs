include!("../../tools/link_icon.rs");

fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into())
        // a simulation finds elements by name
        .with_debug_info(std::env::var_os("CARGO_FEATURE_SIM").is_some());
    slint_build::compile_with_config("../../ui/main.slint", config).unwrap();
    link_icon();
    // the pages are built in one deep call, more than the usual 1 MB holds; only reserved, not used
    println!("cargo:rustc-link-arg=-Wl,--stack,8388608");
}
