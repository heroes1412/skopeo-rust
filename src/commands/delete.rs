//! `skopeo delete`.
//!
//! Like the Go implementation, the manifest is resolved first and the
//! deletion is issued against its digest (many registries only implement
//! delete-by-digest), using token scope `*`.

use anyhow::{bail, Context, Result};
use crate::pflag::FlagSet;

use crate::cli::{self, GlobalOptions};
use crate::registry::{HttpStatusError, RegistryClient};
use crate::reference::ImageReference;

pub fn run(m: &FlagSet, args: &[String], global: &GlobalOptions) -> Result<()> {
    // Upstream validates the positional count before touching any flags.
    if args.len() != 1 {
        return Err(super::usage_error("exactly one argument expected"));
    }
    let name = &args[0];

    let opts = cli::image_options_from(m, "", global, None)?;

    let reference = ImageReference::parse(name)
        .with_context(|| format!("invalid source name {name}"))?;
    let docker_ref = match &reference {
        ImageReference::Docker(r) => r,
        other => bail!(
            "Deleting images not implemented for {}: images",
            other.transport()
        ),
    };

    let mut client = RegistryClient::new(docker_ref, &opts, "*")?;

    // Resolve the manifest, then delete by its computed digest.
    let response = match client.get_manifest(&docker_ref.reference()) {
        Ok(response) => response,
        Err(err) => {
            let not_found = err
                .downcast_ref::<HttpStatusError>()
                .map(|e| e.status == 404)
                .unwrap_or(false);
            if not_found {
                // vendored c/image text, and a plain error (exit 1) — upstream
                // does not classify it as an image-not-found error.
                bail!(
                    "Unable to delete {}. Image may not exist or is not stored with a v2 Schema in a v2 registry",
                    docker_ref.familiar_name()
                );
            }
            return Err(err).context(format!("deleting {}", docker_ref.familiar_name()));
        }
    };
    // c/image `deleteImage` deletes by `manifest.Digest(body)`, not by the
    // registry's Docker-Content-Digest header (so a signed schema1 body is
    // verified against its JWS payload first).
    let digest = crate::manifest_format::digest(&response.manifest.bytes)
        .context("computing manifest digest")?;
    client.delete_manifest(&digest).context("deleting manifest")
}
