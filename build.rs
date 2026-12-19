fn main() {
    // Without this, cargo does not rebuild when a migration file is added.
    println!("cargo:rerun-if-changed=migrations");
    #[cfg(feature = "ssr")]
    compile_proto();
}

/// The client of `auth`, and the server that the tests put in its place. No `protoc` needed.
#[cfg(feature = "ssr")]
fn compile_proto() {
    println!("cargo:rerun-if-changed=proto");
    let files =
        protox::compile(["mrt3d/auth/v1/auth.proto"], ["proto"]).expect("the proto is valid");
    tonic_prost_build::configure()
        .compile_fds(files)
        .expect("OUT_DIR can be written");
}
