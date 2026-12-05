#[test]
fn prints_hi() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_rs")).output().unwrap();
    assert_eq!(out.stdout, b"hi\n");
}
