//! The plain text output, run as the real program.
use std::process::{Command, Stdio};

/// Like `exactop --print | head`: the reader is gone before everything is written.
#[test]
fn a_reader_that_stops_early_is_no_error() {
    for option in ["--print", "--themes", "--help", "--version"] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let run = Command::new(env!("CARGO_BIN_EXE_exactop")).arg(option).stdout(writer).stderr(Stdio::piped()).output().unwrap();
        let said = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success() && said.is_empty(), "{option}: {} {said}", run.status);
    }
}

#[test]
fn the_numbers_are_printed_to_the_end() {
    let run = Command::new(env!("CARGO_BIN_EXE_exactop")).arg("--print").output().unwrap();
    let text = String::from_utf8(run.stdout).unwrap();
    assert!(run.status.success());
    for start in ["RAM ", "CPU ", "check ", "APP ", "read in "] {
        assert!(text.lines().any(|l| l.starts_with(start)), "no line {start:?} in\n{text}");
    }
    assert!(text.ends_with(" groups\n"));
}
