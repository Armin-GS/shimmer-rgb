// Included by the apps' build scripts: compiles ui/icons/shimmer.rc (the app icon as resource 1)
// with llvm-windres and links it into the binaries. With SHIMMER_IDENTITY set, rgbd gets
// packaging/rgbd.rc instead: the icon and the manifest naming its package identity.
fn link_icon() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let identity = std::env::var_os("SHIMMER_IDENTITY").is_some() && env!("CARGO_PKG_NAME") == "rgbd";
    let (dir, rc) = if identity { (root.join("packaging"), "rgbd.rc") } else { (root.join("ui/icons"), "shimmer.rc") };
    println!("cargo:rerun-if-env-changed=SHIMMER_IDENTITY");
    println!("cargo:rerun-if-changed={}", root.join("ui/icons/shimmer.ico").display());
    println!("cargo:rerun-if-changed={}", root.join("packaging/rgbd.manifest").display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("icon.o");
    let built = std::process::Command::new("llvm-windres")
        .arg(rc)
        .args(["-O", "coff", "-o"])
        .arg(&out)
        .current_dir(&dir)
        .status()
        .is_ok_and(|s| s.success());
    if built {
        println!("cargo:rustc-link-arg-bins={}", out.display());
    } else if identity {
        panic!("llvm-windres failed: rgbd cannot carry its package identity");
    } else {
        println!("cargo:warning=llvm-windres not found or failed: the executables get no icon");
    }
}
