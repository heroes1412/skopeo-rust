//! One module per CLI subcommand, mirroring `cmd/skopeo/*.go`.

pub mod completions;
pub mod copy;
pub mod delete;
pub mod generate_sigstore_key;
pub mod inspect;
pub mod layers;
pub mod list_tags;
pub mod login;
pub mod logout;
pub mod manifest_digest;
pub mod signing;
pub mod sync;

use anyhow::Result;

use crate::cli::Invocation;

/// Mirrors Go's `errorShouldDisplayUsage`: the subcommand's help is printed to
/// stderr before the error itself (see `commandAction` in `cmd/skopeo/utils.go`).
#[derive(Debug)]
pub struct UsageError(pub String);

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

/// Build the `errorShouldDisplayUsage` equivalent.
pub fn usage_error(message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(UsageError(message.into()))
}

/// Run a subcommand. Returns the process exit code.
pub fn dispatch(inv: &Invocation) -> Result<i32> {
    let m = &inv.flags;
    let global = &inv.global;
    let args = inv.args.as_slice();
    match inv.command_name.as_str() {
        "copy" => copy::run(m, args, global).map(|_| 0),
        "inspect" => inspect::run(m, args, global).map(|_| 0),
        "list-tags" => list_tags::run(m, args, global).map(|_| 0),
        "delete" => delete::run(m, args, global).map(|_| 0),
        "login" => login::run(m, args, global).map(|_| 0),
        "logout" => logout::run(m, args, global).map(|_| 0),
        "sync" => sync::run(m, args, global).map(|_| 0),
        "manifest-digest" => manifest_digest::run(m, args).map(|_| 0),
        "standalone-sign" => signing::standalone_sign(m, args),
        "standalone-verify" => signing::standalone_verify(m, args),
        "untrusted-signature-dump-without-verification" => signing::untrusted_dump(m, args).map(|_| 0),
        "generate-sigstore-key" => generate_sigstore_key::run(m, args),
        "layers" => layers::run(m, args, global).map(|_| 0),
        "bash" | "zsh" | "fish" | "powershell"
            if inv.path.first().map(String::as_str) == Some("completion") =>
        {
            completions::run(inv).map(|_| 0)
        }
        // `help`, `completion` and the root's `requireSubcommand` are handled
        // by `cli::run_cli` before dispatch; every runnable leaf is listed above.
        other => unreachable!("no handler for runnable command {other:?}"),
    }
}

/// Write bytes to stdout, failing on broken pipes like the Go tool does.
pub(crate) fn write_stdout(bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(bytes)?;
    stdout.flush()?;
    Ok(())
}
