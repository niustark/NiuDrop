fn main() {
    let protoc = protoc_bin_vendored::protoc_bin_path().expect("vendored protoc");
    unsafe {
        std::env::set_var("PROTOC", protoc);
    }
    let protos = [
        "proto/lyra.proto",
        "proto/auth.proto",
        "proto/mirror.proto",
        "proto/features.proto",
    ];
    for proto in protos {
        println!("cargo:rerun-if-changed={proto}");
    }
    prost_build::Config::new()
        .compile_protos(&protos, &["proto"])
        .expect("compile frozen HyperClix protobuf schemas");
}
