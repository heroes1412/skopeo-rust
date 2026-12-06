//! `skopeo generate-sigstore-key`.
//!
//! The upstream command writes a sigstore (cosign-style) encrypted ECDSA
//! key pair. Reproducing the exact encrypted key format would drag in a
//! full crypto stack, so this port reports the operation as unsupported
//! while keeping the CLI surface identical.

use anyhow::{bail, Context, Result};
use crate::pflag::FlagSet;

pub fn run(m: &FlagSet, args: &[String]) -> Result<i32> {
    if !args.is_empty() {
        return Err(super::usage_error("no arguments expected"));
    }
    let Some(prefix) = m.string_opt("output-prefix").filter(|v| !v.is_empty()) else {
        return Err(super::usage_error("--output-prefix must be specified"));
    };
    // Same pre-checks as upstream, so scripts see the same refusal.
    ensure_path_does_not_exist(&format!("{prefix}.pub"))?;
    ensure_path_does_not_exist(&format!("{prefix}.private"))?;
    bail!(
        "generate-sigstore-key is not supported by this Rust port: producing the \
         cosign encrypted-key format requires a PGP/sigstore crypto stack that \
         was intentionally left out to keep the binary small. Use `cosign \
         generate-key-pair` to create an equivalent key pair."
    )
}

/// `ensurePathDoesNotExist`.
fn ensure_path_does_not_exist(path: &str) -> Result<()> {
    match std::fs::metadata(path) {
        Ok(_) => bail!("refusing to overwrite existing {path:?}"),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("checking existence of {path:?}")),
    }
}
