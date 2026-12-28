//! Compiles the Console Debug Protocol (`proto/consoledbg/v1/*`) into gRPC clients with protox, a protobuf compiler in
//! Rust, so no `protoc` install is needed; as Ps2Emulator's debug server builds the same files. It also lists the packs
//! the program carries (`contrib/shipped_packs.rs`).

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
    let root = "../proto";
    // The UI runs on the main thread, which Windows gives 1 MiB of stack: a debug build's deep layouts (the colour
    // picker's palette, a long Settings page) overflowed it. 8 MiB, as other GPUI apps use.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
    println!("cargo:rerun-if-changed=assets/codedesigner.ico");
    embed_resource::compile("assets/codedesigner.rc", embed_resource::NONE).manifest_optional()?;
    shipped_packs()?;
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

/// Writes `FILES`: every file of `packs/` the program reads, built in. The scripts that make their data are not.
fn shipped_packs() -> Result<(), Box<dyn std::error::Error>> {
    let packs = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR")?).join("../packs");
    println!("cargo:rerun-if-changed=../packs");
    let mut files = Vec::new();
    let mut folders = vec![(packs, String::new())];
    while let Some((folder, below)) = folders.pop() {
        for entry in std::fs::read_dir(&folder)? {
            let (path, name) = {
                let entry = entry?;
                (
                    entry.path(),
                    entry.file_name().to_string_lossy().into_owned(),
                )
            };
            if path.is_dir() {
                if name != "scripts" {
                    folders.push((path, format!("{below}{name}/")));
                }
            } else if !name.ends_with(".md") {
                files.push((format!("{below}{name}"), path));
            }
        }
    }
    files.sort();
    let mut code = String::from("static FILES: &Files = &[\n");
    for (name, path) in files {
        let path = path.display().to_string();
        code += &format!("    ({name:?}, include_bytes!({path:?})),\n");
    }
    code += "];\n";
    let out = std::path::Path::new(&std::env::var("OUT_DIR")?).join("shipped_packs.rs");
    std::fs::write(out, code)?;
    Ok(())
}
