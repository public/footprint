//! Escape control characters in text before it reaches a terminal or an agent.
//!
//! Repository text (file names, commit messages, code) can carry terminal escape sequences or
//! other control characters. Every command writes its text output through one [`Escaped`]
//! writer, so a file name or commit subject can't move the cursor, recolour output or forge
//! lines. JSON output already escapes them in serde, so it passes through unchanged.

use std::io::{self, Write};

const HEX: &[u8; 16] = b"0123456789abcdef";

/// A writer that escapes C0, DEL and C1 control characters. Newlines stay as line breaks
/// because they separate the lines of fp's own text output.
pub struct Escaped<W: Write> {
    inner: W,
    pending_c2: bool,
}

impl<W: Write> Escaped<W> {
    pub fn new(inner: W) -> Self {
        Escaped {
            inner,
            pending_c2: false,
        }
    }

    pub fn into_inner(self) -> W {
        self.inner
    }
}

/// Escape control characters in `text` (for stderr messages and similar).
pub fn escaped(text: &str) -> String {
    let mut out = Escaped::new(Vec::new());
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
    String::from_utf8(out.into_inner()).unwrap_or_default()
}

/// Write a formatted message and a newline to stderr, escaping control characters in it.
pub fn eprintln(args: std::fmt::Arguments<'_>) {
    let text = args.to_string();
    let mut out = Escaped::new(io::stderr().lock());
    let _ = out.write_all(text.as_bytes());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}

fn push_hex(out: &mut Vec<u8>, b: u8) {
    out.push(HEX[(b >> 4) as usize]);
    out.push(HEX[(b & 0x0f) as usize]);
}

fn push_c1(out: &mut Vec<u8>, b: u8) {
    out.extend_from_slice(b"\\u{");
    push_hex(out, b);
    out.push(b'}');
}

fn push_control(out: &mut Vec<u8>, b: u8) {
    match b {
        b'\n' => out.push(b'\n'),
        b'\t' => out.push(b'\t'),
        b'\r' => out.extend_from_slice(b"\\r"),
        0x00..=0x1f | 0x7f => {
            out.extend_from_slice(b"\\x");
            push_hex(out, b);
        }
        _ => out.push(b),
    }
}

impl<W: Write> Write for Escaped<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut out = Vec::with_capacity(buf.len());
        let mut i = 0;
        while i < buf.len() {
            if self.pending_c2 {
                self.pending_c2 = false;
                let b = buf[i];
                if (0x80..=0x9f).contains(&b) {
                    push_c1(&mut out, b);
                    i += 1;
                    continue;
                }
                out.push(0xc2);
            }
            let b = buf[i];
            if b == 0xc2 {
                if i + 1 == buf.len() {
                    self.pending_c2 = true;
                    i += 1;
                } else if (0x80..=0x9f).contains(&buf[i + 1]) {
                    push_c1(&mut out, buf[i + 1]);
                    i += 2;
                } else {
                    out.push(0xc2);
                    i += 1;
                }
                continue;
            }
            push_control(&mut out, b);
            i += 1;
        }
        self.inner.write_all(&out)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.pending_c2 {
            self.pending_c2 = false;
            self.inner.write_all(&[0xc2])?;
        }
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn escaped(text: &str) -> String {
        let mut out = Escaped::new(Vec::new());
        out.write_all(text.as_bytes()).unwrap();
        out.flush().unwrap();
        String::from_utf8(out.into_inner()).unwrap()
    }

    #[test]
    fn escapes_file_names_and_commit_subjects() {
        assert_eq!(
            escaped("bad\x1b[31m.py\nfixed \x1b[32mthing\x1b[0m\r\x7f\t"),
            "bad\\x1b[31m.py\nfixed \\x1b[32mthing\\x1b[0m\\r\\x7f\t"
        );
        // C1 controls (here CSI) and a two-byte sequence split across writes.
        let mut out = Escaped::new(Vec::new());
        out.write_all(b"a\xc2").unwrap();
        out.write_all(b"\x9bb").unwrap();
        out.flush().unwrap();
        assert_eq!(String::from_utf8(out.into_inner()).unwrap(), "a\\u{9b}b");
        // Ordinary UTF-8 and layout newlines survive.
        assert_eq!(escaped("caf\u{e9}\nnext"), "caf\u{e9}\nnext");
        assert_eq!(
            super::escaped("bad\x1b[31m.py: oops"),
            "bad\\x1b[31m.py: oops"
        );
    }
}
