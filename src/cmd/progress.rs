//! Progress lines rewritten in place with a carriage return: the line is padded to cover the
//! text printed before it, without escape codes, because stderr also goes to log files.

/// The text to print for a progress line, padded with spaces so that it covers the line printed
/// before it (whose width is `last`). Callers print it without a newline.
pub(crate) fn line(last: &mut usize, text: &str) -> String {
    let len = text.chars().count();
    let width = len.max(*last);
    *last = width;
    let mut out = String::with_capacity(width + 1);
    out.push('\r');
    out.push_str(text);
    for _ in len..width {
        out.push(' ');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::line;

    /// What a terminal shows after writing `parts`: `\r` starts the line over at column 0.
    fn rendered(parts: &[String]) -> String {
        let mut shown: Vec<char> = Vec::new();
        let mut at = 0;
        for part in parts {
            for ch in part.chars() {
                if ch == '\r' {
                    at = 0;
                } else {
                    if at == shown.len() {
                        shown.push(ch);
                    } else {
                        shown[at] = ch;
                    }
                    at += 1;
                }
            }
        }
        shown.into_iter().collect()
    }

    /// A long line followed by a shorter one leaves nothing of the long one showing.
    #[test]
    fn a_short_progress_line_erases_the_tail_of_a_longer_one() {
        let mut last = 0;
        let long = line(&mut last, "fp: measuring the version before 1/2");
        let short = line(&mut last, "fp: validating 2/2");
        let shown = rendered(&[long, short]);
        assert_eq!(shown.trim_end(), "fp: validating 2/2");
        assert!(!shown.contains("version before"), "{shown:?}");
    }
}
