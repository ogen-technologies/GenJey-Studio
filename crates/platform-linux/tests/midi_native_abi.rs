#![cfg(feature = "midi-input")]
use std::{fs, path::PathBuf, process::Command};
#[test]
fn official_sdk_scalar_conversion_return_codes_payload_and_consuming_close() {
    let path = std::env::temp_dir().join(format!("studio-midi-abi-{}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    let binary = path.join("abi");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/midi_native_abi.c");
    let mut cc = Command::new("cc");
    cc.args(["-std=c11", "-Wall", "-Wextra", "-Werror"]);
    if let Some(include) = std::env::var_os("STUDIO_ALSA_INCLUDE") {
        cc.arg("-I").arg(include);
    }
    let result = cc
        .arg(source)
        .arg("-ldl")
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let result = Command::new(&binary).output().unwrap();
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    println!("{}", String::from_utf8_lossy(&result.stdout));
    fs::remove_dir_all(path).unwrap();
}
