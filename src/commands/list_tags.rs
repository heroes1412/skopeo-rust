//! `skopeo list-tags`.

use std::io::Read;

use anyhow::{bail, Context, Result};
use crate::pflag::FlagSet;

use crate::cli::{self, GlobalOptions};
use crate::commands::write_stdout;
use crate::reference::ImageReference;
use crate::util;

pub fn run(m: &FlagSet, args: &[String], global: &GlobalOptions) -> Result<()> {
    // Upstream validates the positional count before touching any flags.

    if args.len() != 1 {
        return Err(super::usage_error("exactly one non-option argument expected"));
    }
    let name = &args[0];

    let opts = cli::image_options_from(m, "", global, None)?;

    // `alltransports.TransportFromImageName`: split on the first ':' only.
    let transport = match name.split_once(':') {
        Some((transport, _)) => transport,
        None => bail!("invalid {name:?}: does not specify a transport"),
    };
    if !matches!(transport, "docker" | "docker-archive") {
        bail!(
            "unsupported transport '{transport}' for tag listing. Only supported: docker, docker-archive"
        );
    }

    let reference = ImageReference::parse(name)?;
    let tags = match &reference {
        ImageReference::Docker(docker_ref) => {
            if docker_ref.tag.is_some() || docker_ref.digest.is_some() {
                bail!("no tag or digest allowed in reference");
            }
            let mut src = crate::transports::open_source(&reference, &opts)?;
            src.tags().context("listing repository tags")?
        }
        ImageReference::DockerArchive { path, .. } => docker_archive_tags(path)?,
        _ => unreachable!("transport filtered above"),
    };

    let mut report = serde_json::Map::new();
    if let Some(docker_ref) = reference.docker() {
        report.insert(
            "Repository".to_string(),
            serde_json::Value::String(docker_ref.name()),
        );
    }
    report.insert("Tags".to_string(), serde_json::to_value(&tags)?);
    let value = serde_json::Value::Object(report);
    write_stdout(util::go_json_string(&value)?.as_bytes())
}

/// Tags listed for a `docker save` archive: the recorded repository tags, or
/// `@<imageIndex>` for each untagged image (upstream's
/// `listDockerArchiveTags`). An archive with no images yields an empty list.
fn docker_archive_tags(path: &std::path::Path) -> Result<Vec<String>> {
    let reader = crate::archive::open_maybe_gzip(path)?;
    let mut tar = tar::Archive::new(reader);
    let mut tags: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in tar.entries().context("reading archive entries")? {
        let mut entry = entry.context("reading archive entry")?;
        if entry.header().entry_type().is_dir() {
            continue;
        }
        let name = entry.path()?.to_path_buf();
        if name.file_name().and_then(|n| n.to_str()) != Some("manifest.json") {
            continue;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        let manifests: serde_json::Value =
            serde_json::from_slice(&bytes).context("parsing docker-archive manifest.json")?;
        if let Some(list) = manifests.as_array() {
            for (index, manifest) in list.iter().enumerate() {
                let mut per_image: Vec<String> = Vec::new();
                if let Some(repo_tags) = manifest.get("RepoTags").and_then(|t| t.as_array()) {
                    for tag in repo_tags {
                        if let Some(tag) = tag.as_str() {
                            per_image.push(tag.to_string());
                        }
                    }
                }
                if per_image.is_empty() {
                    per_image.push(format!("@{index}"));
                }
                for tag in per_image {
                    if seen.insert(tag.clone()) {
                        tags.push(tag);
                    }
                }
            }
        }
    }
    Ok(tags)
}
