//! `skopeo generate-sigstore-key`.
//!
//! The upstream command writes a sigstore (cosign-style) encrypted ECDSA
//! key pair. Reproducing the exact encrypted key format would drag in a
//! full crypto stack, so this port reports the operation as unsupported
//! while keeping the CLI surface identical.

use anyhow::{bail, Result};
use crate::pflag::FlagSet;

pub fn run(m: &FlagSet, args: &[String]) -> Result<i32> {
    if !args.is_empty() {
        return Err(super::usage_error("no arguments expected"));
    }
    let prefix = m
        .string_opt("output-prefix")
        .filter(|v| !v.is_empty());
    let Some(prefix) = prefix else {
        return Err(super::usage_error("--output-prefix must be specified"));
    };
    let _ = prefix;
    bail!(
        "generate-sigstore-key is not supported by this Rust port: producing the \
         cosign encrypted-key format requires a PGP/sigstore crypto stack that \
         was intentionally left out to keep the binary small. Use `cosign \
         generate-key-pair` to create an equivalent key pair."
    )
}
