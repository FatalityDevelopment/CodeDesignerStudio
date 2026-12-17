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
    println!("cargo:rerun-if-changed={root}/consoledbg");
    println!("cargo:rerun-if-changed={root}/ps2debug");
    let files = protox::compile(CDP, [root])?;
    tonic_prost_build::configure()
        .build_server(false)
        .compile_fds(files)?;
    Ok(())
}
