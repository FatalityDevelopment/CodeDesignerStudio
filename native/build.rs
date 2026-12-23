//! Compiles the Console Debug Protocol (`server/proto/consoledbg/v1/*`, the copy the web build's server uses)
//! into gRPC clients with protox, a protobuf compiler in Rust, so no `protoc` install is needed; as Ps2Emulator's
//! debug server builds the same files.

const CDP: [&str; 9] = [
    "consoledbg/v1/common.proto",
    "consoledbg/v1/target.proto",
    "consoledbg/v1/session.proto",
    "consoledbg/v1/debug.proto",
    "consoledbg/v1/media.proto",
    "consoledbg/v1/devices.proto",
    "consoledbg/v1/analysis.proto",
    // The PS2's own network capture and online servers' services (ps2debug.v1), served beside CDP by the emulator
    // and by the standalone online server.
    "ps2debug/v1/network.proto",
    "ps2debug/v1/online.proto",
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = "../server/proto";
    // The UI runs on the main thread, which Windows gives 1 MiB of stack: a debug build's deep layouts (the colour
    // picker's palette, a long Settings page) overflowed it. 8 MiB, as other GPUI apps use.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
    println!("cargo:rerun-if-changed=assets/codedesigner.ico");
    embed_resource::compile("assets/codedesigner.rc", embed_resource::NONE).manifest_optional()?;
    println!("cargo:rerun-if-changed={root}/consoledbg");
    println!("cargo:rerun-if-changed={root}/ps2debug");
    let files = protox::compile(CDP, [root])?;
    // The tests' debug server (contrib/console/fake.rs), in a file of its own that the program does not include.
    let servers = std::path::Path::new(&std::env::var("OUT_DIR")?).join("servers");
    std::fs::create_dir_all(&servers)?;
    tonic_prost_build::configure()
        .build_client(false)
        .out_dir(servers)
        .compile_fds(files.clone())?;
    tonic_prost_build::configure()
        .build_server(false)
        .compile_fds(files)?;
    Ok(())
}
