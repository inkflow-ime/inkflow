fn main() {
    for path in [
        "src/routing.cpp",
        "../engine/routing.h",
        "../core/application.h",
        "../bindings/generated/actions.h",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    cc::Build::new()
        .cpp(true)
        .std("c++20")
        .file("src/routing.cpp")
        .compile("inkflow_mode");
}
