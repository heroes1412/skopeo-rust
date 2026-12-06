//! `skopeo completion <shell>` (hidden): generate shell completions.
//!
//! The completion *script bodies* are generated with `clap_complete` (this port
//! reuses clap solely for that). The clap tree is derived from the real
//! cobra-style command tree in [`crate::cli::build_app`], so every visible
//! subcommand and flag is completed and nothing has to be listed twice.

use anyhow::Result;

use crate::cli::Invocation;
use crate::cobra::Command;
use crate::pflag::Flag;

pub fn run(inv: &Invocation) -> Result<()> {
    let shell = match inv.command_name.as_str() {
        "bash" => clap_complete::Shell::Bash,
        "zsh" => clap_complete::Shell::Zsh,
        "fish" => clap_complete::Shell::Fish,
        "powershell" => clap_complete::Shell::PowerShell,
        other => unreachable!("dispatch only routes known shells here, got {other:?}"),
    };
    let mut cmd = clap_app(&crate::cli::build_app());
    let mut buffer = Vec::new();
    clap_complete::generate(shell, &mut cmd, "skopeo", &mut buffer);
    use std::io::Write;
    // Ignore broken pipes (`skopeo completion bash | head`).
    let _ = std::io::stdout().write_all(&buffer);
    let _ = std::io::stdout().flush();
    Ok(())
}

/// One pflag flag as a clap argument.
fn clap_arg(flag: &Flag) -> clap::Arg {
    let mut arg = clap::Arg::new(flag.name.clone())
        .long(flag.name.clone())
        .help(flag.usage.clone());
    if let Some(c) = flag.shorthand.filter(|c| *c != 'h') {
        arg = arg.short(c);
    }
    if flag.kind.is_bool() {
        arg.action(clap::ArgAction::SetTrue)
    } else {
        arg.action(clap::ArgAction::Append).num_args(1)
    }
}

/// Whether a flag should be offered for completion.
fn completable(flag: &Flag, taken: &[String]) -> bool {
    !flag.hidden && flag.name != crate::cli::HELP_FLAG && !taken.contains(&flag.name)
}

/// Mirror a cobra command (and its visible subcommands) as a clap command.
/// `inherited` are the names of persistent flags already declared `global`
/// on an ancestor (clap rejects redeclaring them).
fn clap_command(cmd: &Command, inherited: &[String]) -> clap::Command {
    let mut out = clap::Command::new(cmd.name())
        .about(cmd.short.clone())
        .disable_version_flag(true);
    let mut taken = inherited.to_vec();
    for flag in cmd.persistent.flags() {
        if completable(flag, &taken) {
            out = out.arg(clap_arg(flag).global(true));
            taken.push(flag.name.clone());
        }
    }
    let mut local_taken = taken.clone();
    for flag in cmd.local.flags() {
        if completable(flag, &local_taken) {
            out = out.arg(clap_arg(flag));
            local_taken.push(flag.name.clone());
        }
    }
    for sub in &cmd.subcommands {
        if !sub.hidden && sub.name() != "help" {
            out = out.subcommand(clap_command(sub, &taken));
        }
    }
    out
}

fn clap_app(root: &Command) -> clap::Command {
    clap_command(root, &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_tree_has_commands_and_flags() {
        let app = clap_app(&crate::cli::build_app());
        app.clone().debug_assert();
        let copy = app.find_subcommand("copy").expect("copy subcommand");
        let longs: Vec<_> = copy.get_arguments().filter_map(|a| a.get_long()).collect();
        for expected in ["src-tls-verify", "multi-arch", "strip-removed-platforms", "download-foreign-layers"] {
            assert!(longs.contains(&expected), "missing --{expected} in {longs:?}");
        }
        // Root persistent flags are global (propagated to subcommands by clap).
        let root_globals: Vec<_> = app
            .get_arguments()
            .filter(|a| a.is_global_set())
            .filter_map(|a| a.get_long())
            .collect();
        assert!(root_globals.contains(&"debug"), "{root_globals:?}");
        // Hidden flags are not offered.
        assert!(!longs.contains(&"tls-verify"));
        assert!(app.find_subcommand("list-tags").is_some());
        assert!(app.find_subcommand("sync").is_some());
    }
}
