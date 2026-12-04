//! `skopeo copy`.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};

use crate::cli::{self, GlobalOptions};
use crate::copy::{CopyOptions, MultiArch};
use crate::manifest::ManifestFormat;
use crate::options::ImageOptions;
use crate::pflag::FlagSet;
use crate::reference::DockerReference;

pub fn run(m: &FlagSet, args: &[String], global: &GlobalOptions) -> Result<()> {
    // Upstream validates positional count first.
    if args.len() != 2 {
        return Err(super::usage_error("exactly two arguments expected"));
    }

    // `commandAction`: `opts.deprecatedTLSVerify.warnIfUsed(["--src-tls-verify","--dest-tls-verify"])`
    // happens before image parsing on the success path. It's handled inside
    // `image_options_from` via `deprecated`; upstream warns once. We rely on
    // `image_options_from`. See cli.rs.

    let src_opts = with_retry(
        cli::image_options_from(m, "src-", global, Some("tls-verify"))?,
        cli::retry_options(m),
    );
    let dest_opts = with_retry(
        cli::image_options_from(m, "dest-", global, Some("tls-verify"))?,
        cli::retry_options(m),
    );

    let mut opts = CopyOptions::new(src_opts, dest_opts);
    opts.quiet = m.get_flag("quiet");
    opts.all = m.get_flag("all");
    if let Some(multi_arch) = m.string_opt("multi-arch") {
        // Upstream rejects the combination before parsing the option value.
        if m.get_flag("all") {
            bail!("cannot use --all and --multi-arch flags together");
        }
        opts.multi_arch = Some(MultiArch::parse(multi_arch)?);
    }
    if let Some(format) = m.string_opt("format").filter(|v| !v.is_empty()) {
        opts.format = Some(ManifestFormat::parse(format)?);
    }
    opts.preserve_digests = m.get_flag("preserve-digests");
    opts.remove_signatures = m.get_flag("remove-signatures");
    opts.remove_list_signatures = m.get_flag("remove-list-signatures");
    opts.download_foreign_layers = m.get_flag("download-foreign-layers");
    if let Some(path) = m.string_opt("digestfile").filter(|v| !v.is_empty()) {
        opts.digest_file = Some(PathBuf::from(path));
    }
    for tag in m.string_list_named("additional-tag") {
        let reference = DockerReference::parse(tag).with_context(|| {
            format!("parsing additional-tag '{tag}'")
        })?;
        if reference.digest.is_some() {
            bail!("additional-tag '{tag}' must be a tagged reference");
        }
        opts.additional_tags.push(reference);
    }
    let encryption_keys = m.string_list_named("encryption-key").to_vec();
    let decryption_keys = m.string_list_named("decryption-key").to_vec();
    if !encryption_keys.is_empty() && !decryption_keys.is_empty() {
        bail!("--encryption-key and --decryption-key cannot be specified together");
    }
    if !encryption_keys.is_empty() || !decryption_keys.is_empty() {
        bail!("image encryption/decryption is not supported by this port");
    }
    if !m.int_list_named("encrypt-layer").is_empty() && encryption_keys.is_empty() {
        bail!("--encrypt-layer can only be used with --encryption-key");
    }
    for flag in [
        "sign-by",
        "sign-by-sq-fingerprint",
        "sign-by-sigstore",
        "sign-by-sigstore-private-key",
    ] {
        if let Some(value) = m.string_opt(flag).filter(|v| !v.is_empty()) {
            bail!("signing with {flag}={value:?} is not supported by this port");
        }
    }
    if let Some(identity) = m.string_opt("sign-identity").filter(|v| !v.is_empty()) {
        DockerReference::parse(identity)
            .with_context(|| format!("parsing --sign-identity: {identity:?}"))?;
        bail!("signing is not supported by this port");
    }
    // `--image-parallel-copies` / `--strip-removed-platforms` are accepted no-ops.
    let _ = m.lookup("image-parallel-copies");
    let _ = m.get_flag("strip-removed-platforms");

    // Destination compression options (dir: destination).
    opts.dest_compress = m.get_flag("dest-compress");
    opts.dest_decompress = m.get_flag("dest-decompress");
    opts.dest_oci_accept_uncompressed = m.get_flag("dest-oci-accept-uncompressed-layers");
    if let Some(format) = m.string_opt("dest-compress-format").filter(|v| !v.is_empty()) {
        opts.dest_compress_format = Some(crate::copy::CompressionFormat::parse(format)?);
    }
    opts.dest_compress_level = m.opt_int("dest-compress-level").map(|v| v as i32);

    let source = &args[0];
    let destination = &args[1];
    crate::copy::copy_image_names(source, destination, &opts)?;
    Ok(())
}

fn with_retry(mut opts: ImageOptions, (retries, delay): (u32, Option<std::time::Duration>)) -> ImageOptions {
    opts.retries = retries;
    opts.retry_delay = delay;
    opts
}
