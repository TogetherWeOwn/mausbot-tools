#[test]
fn caller_to_mcp() {
    let status = std::process::Command::new("node")
        .args(["tests/caller.mjs", env!("CARGO_BIN_EXE_t3-dispatch")])
        .status()
        .expect("run Node caller against the built binary");
    assert!(status.success());
}
