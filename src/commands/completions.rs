//! `skopeo completion <shell>` (hidden): generate shell completions.
//!
//! The completion *script bodies* are generated with `clap_complete` (this port
//! reuses clap solely for that), matching the "clap only for completion scripts"
//! design. The `completion` command/help surface is cobra-shaped.

use anyhow::Result;

use crate::cli::Invocation;

pub fn run(inv: &Invocation) -> Result<()> {
    let shell_name = inv.command_name.as_str();
    let shell = match shell_name {
        "bash" => clap_complete::Shell::Bash,
        "zsh" => clap_complete::Shell::Zsh,
        "fish" => clap_complete::Shell::Fish,
        "powershell" => clap_complete::Shell::PowerShell,
        _ => return Ok(()),
    };
    let mut cmd = clap_app();
    let mut buffer = Vec::new();
    clap_complete::generate(shell, &mut cmd, "skopeo", &mut buffer);
    use std::io::Write;
    let _ = std::io::stdout().write_all(&buffer);
    let _ = std::io::stdout().flush();
    Ok(())
}

/// A minimal clap command tree used only to render completion script bodies.
fn clap_app() -> clap::Command {
    let mut root = clap::Command::new("skopeo");
    for name in [
        "copy",
        "delete",
        "generate-sigstore-key",
        "inspect",
        "layers",
        "login",
        "logout",
        "manifest-digest",
        "sync",
        "standalone-sign",
        "standalone-verify",
        "list-tags",
        "untrusted-signature-dump-without-verification",
    ] {
        root = root.subcommand(clap::Command::new(name));
    }
    root
}
