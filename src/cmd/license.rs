//! `fp license`: print fp's licence and THIRD-PARTY-NOTICES.md, compiled into the binary so a
//! copy without the repository still has them (fp-8h5). Needs no repository.

use std::io::Write;

use anyhow::Result;

/// Written to standard output as it is: licence texts are not for the escaping writer.
pub fn run() -> Result<()> {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    write!(
        out,
        "{}\n{}",
        include_str!("../../LICENSE"),
        include_str!("../../THIRD-PARTY-NOTICES.md")
    )?;
    out.flush()?;
    Ok(())
}
