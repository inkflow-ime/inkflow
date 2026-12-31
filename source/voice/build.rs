fn main() {
    let target = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../build")
        .join(&target)
        .join("voice");
    println!("cargo:rerun-if-changed=recognizer.c");
    println!("cargo:rerun-if-changed={}", dir.display());
    cc::Build::new()
        .file("recognizer.c")
        .include(&dir)
        .define("SHERPA_ONNX_BUILD_SHARED_LIBS", None)
        .compile("voice");
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=dylib=sherpa-onnx-c-api");
    if target == "windows" {
        println!("cargo:rerun-if-changed=windows.cpp");
        cc::Build::new()
            .cpp(true)
            .file("windows.cpp")
            .compile("voice_sessions");
        println!("cargo:rustc-link-lib=ole32");
    }
    if target == "linux" {
        println!("cargo:rustc-link-arg=-Wl,--disable-new-dtags,-rpath,$ORIGIN");
    }
}
