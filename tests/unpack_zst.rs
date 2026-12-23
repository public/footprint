//! `fp unpack-zst`, the decoder `scripts/datasets/get` falls back to when there is no zstd.

use std::process::Command;

/// A zstd frame made by hand: one raw block holding "hello\n".
const HELLO: [u8; 15] = [
    0x28, 0xb5, 0x2f, 0xfd, 0x20, 0x06, 0x31, 0x00, 0x00, b'h', b'e', b'l', b'l', b'o', b'\n',
];

fn unpack(name: &str, bytes: &[u8]) -> std::process::Output {
    let dir = tempdir();
    let file = dir.join(format!("{name}.zst"));
    std::fs::write(&file, bytes).unwrap();
    Command::new(env!("CARGO_BIN_EXE_fp"))
        .arg("unpack-zst")
        .arg(&file)
        .output()
        .unwrap()
}

fn tempdir() -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("unpack-zst-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn decodes_a_zst_file_to_stdout() {
    let out = unpack("hello", &HELLO);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, b"hello\n");
}

#[test]
fn decodes_what_the_compressor_wrote_with_binary_bytes() {
    let data: Vec<u8> = (0..200_000u32).map(|i| (i * 31 % 251) as u8).collect();
    let zst =
        ruzstd::encoding::compress_to_vec(&data[..], ruzstd::encoding::CompressionLevel::Fastest);
    let out = unpack("binary", &zst);
    assert!(out.status.success());
    assert_eq!(out.stdout, data);
}

#[test]
fn refuses_what_is_not_zstd() {
    let out = unpack("junk", b"not zstd at all");
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
}
