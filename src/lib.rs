//! skopeo — a Rust port (Rust implementation) of [skopeo](https://github.com/podman-container-tools/skopeo).
//!
//! The crate is split into the same conceptual layers that the original Go
//! implementation uses:
//!
//! * [`reference`] — parsing of `transport:details` image names.
//! * [`manifest`]  — OCI / Docker manifest documents and platform selection.
//! * [`registry`]  — Docker Registry HTTP API v2 client (auth, manifests, blobs).
//! * [`transports`] — `docker://`, `dir:`, `oci:`, `oci-archive:`, `docker-archive:`.
//! * [`copy`]      — the transport-agnostic image copy engine.
//! * [`commands`]  — one module per CLI subcommand.

pub mod archive;
pub mod auth;
pub mod cli;
pub mod cobra;
pub mod pflag;
pub mod commands;
pub mod copy;
pub mod digest;
pub mod manifest;
pub mod manifest_format;
pub mod options;
pub mod reference;
pub mod registry;
pub mod transports;
pub mod util;

pub use anyhow::Result;

/// Helpers for the integration test crate (`doc(hidden)`, not public API).
#[doc(hidden)]
pub mod _test_support {
    pub use sha2::Sha256;

    pub fn hex_encode(bytes: &[u8]) -> String {
        hex::encode(bytes)
    }
}

/// The upstream skopeo release this Rust port forked from.
pub const UPSTREAM_VERSION: &str = "v1.25.2";

/// The containers/image release vendored by [`UPSTREAM_VERSION`]; it appears
/// in signatures as the creator (`"atomic " + version.Version`).
pub const CONTAINERS_IMAGE_VERSION: &str = "5.42.1";

/// This port's version (`<upstream>-rs`), the single source for `--version`
/// and the `skopeo/<version>` user agent.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// `rootCommand.Version`: the version, plus ` commit: <sha>` when the build
/// recorded one (upstream uses the `vcs.revision` build setting; the build
/// scripts here export `SKOPEO_COMMIT`).
pub fn cli_version() -> String {
    match option_env!("SKOPEO_COMMIT").filter(|c| !c.is_empty() && *c != "unknown") {
        Some(commit) => format!("{VERSION} commit: {commit}"),
        None => VERSION.to_string(),
    }
}

pub fn user_agent(opts: &options::ImageOptions) -> String {
    match &opts.user_agent_prefix {
        Some(prefix) if !prefix.is_empty() => format!("{prefix} skopeo/{VERSION}"),
        _ => format!("skopeo/{VERSION}"),
    }
}
