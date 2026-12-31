fn main() {
    for path in ["probe.cpp", "routing.h", "../bindings/generated/actions.h"] {
        println!("cargo:rerun-if-changed={path}");
    }
    cc::Build::new()
        .cpp(true)
        .std("c++20")
        .file("probe.cpp")
        .compile("inkflow_probe");
}
