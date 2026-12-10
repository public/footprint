//! `fp hook`: record a Claude Code hook call, or a pi extension's event with `--pi`. Never
//! fails, so it never gets in the agent's way.

use std::path::PathBuf;

use clap::Args;

#[derive(Args)]
pub struct HookArgs {
    /// The input is a pi extension's event (see `extensions/footprint`), not a Claude Code
    /// hook call.
    #[arg(long)]
    pi: bool,
    /// footprint's data directory, holding the database. Defaults to $XDG_DATA_HOME/footprint,
    /// else ~/.local/share/footprint.
    #[arg(long)]
    dir: Option<PathBuf>,
}

pub fn run(args: &HookArgs) {
    let mut input = String::new();
    let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut input);
    if let Some(dir) = args.dir.clone().or_else(footprint::mine::hook::default_dir) {
        let _ = if args.pi {
            footprint::mine::pi_hook::handle(&input, &dir)
        } else {
            footprint::mine::hook::handle(&input, &dir)
        };
    }
}
