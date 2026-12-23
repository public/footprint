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

#[test]
fn pack_zst_makes_a_frame_unpack_zst_reads_back() {
    let dir = tempdir();
    let src = dir.join("pack-src.tar");
    let data: Vec<u8> = (0..300_000u32).map(|i| (i / 7 % 251) as u8).collect();
    std::fs::write(&src, &data).unwrap();
    let zst = dir.join("pack-src.tar.zst");
    let fp = env!("CARGO_BIN_EXE_fp");
    let st = Command::new(fp)
        .arg("pack-zst")
        .arg(&src)
        .arg("-o")
        .arg(&zst)
        .status()
        .unwrap();
    assert!(st.success());
    assert!(std::fs::metadata(&zst).unwrap().len() < data.len() as u64);
    let out = Command::new(fp)
        .arg("unpack-zst")
        .arg(&zst)
        .output()
        .unwrap();
    assert_eq!(out.stdout, data);
    // the real zstd, where there is one, reads it too
    if let Ok(z) = Command::new("zstd").arg("-dc").arg(&zst).output() {
        assert_eq!(z.stdout, data);
    }
}

#[test]
fn pin_builds_its_archive_with_fp_when_there_is_no_zstd() {
    let dir = tempdir().join("pin");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("data/a.jsonl"), "{\"x\":1}\n".repeat(500)).unwrap();
    // a PATH with fp (as `fp`) and python3 but no zstd
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_fp"), bin.join("fp")).unwrap();
    let py = String::from_utf8(
        Command::new("sh")
            .args(["-c", "command -v python3"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    std::os::unix::fs::symlink(py.trim(), bin.join("python3")).unwrap();
    let pin = concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/datasets/pin");
    let out = Command::new(bin.join("python3"))
        .args([
            pin,
            "t",
            "1",
            "--what",
            "w",
            "--source",
            "s",
            "--used-by",
            "u",
            "--dry-run",
        ])
        .arg(dir.join("data"))
        .arg("a.jsonl")
        .env("PATH", &bin)
        .env("TMPDIR", &dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let made = stdout
        .lines()
        .find_map(|l| l.strip_prefix("dry run: "))
        .unwrap();
    let zst = std::path::Path::new(made).join("t.tar.zst");
    let tar = Command::new(env!("CARGO_BIN_EXE_fp"))
        .arg("unpack-zst")
        .arg(&zst)
        .output()
        .unwrap();
    assert!(tar.status.success());
    assert!(tar.stdout.windows(7).any(|w| w == b"a.jsonl"));
}
