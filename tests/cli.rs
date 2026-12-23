//! End-to-end CLI tests (no network).

use std::io::Write;

use assert_cmd::Command;
use predicates::str::contains;

fn skopeo() -> Command {
    Command::cargo_bin("skopeo").expect("binary")
}

/// Write a minimal OCI layout with one gzip layer; returns the layout dir.
fn make_oci_layout(dir: &std::path::Path) -> String {
    use std::process::Command as StdCommand;

    let layout = dir.join("layout");
    std::fs::create_dir_all(layout.join("blobs/sha256")).unwrap();

    // Build the layer tar with the system tar (or python as fallback).
    let layer_dir = dir.join("layer-root");
    std::fs::create_dir_all(&layer_dir).unwrap();
    std::fs::write(layer_dir.join("hello.txt"), b"hello world\n").unwrap();
    let tar_path = dir.join("layer.tar");
    let status = StdCommand::new("tar")
        .arg("-cf")
        .arg(&tar_path)
        .arg("-C")
        .arg(&layer_dir)
        .arg("hello.txt")
        .status();
    let tar_bytes = match status {
        Ok(s) if s.success() => std::fs::read(&tar_path).unwrap(),
        _ => {
            // Minimal fallback tar (empty file entry is fine for the test).
            Vec::new()
        }
    };

    let config_json = format!(
        r#"{{"architecture":"amd64","os":"linux","rootfs":{{"type":"layers","diff_ids":["{}"]}},"created":"2024-01-01T00:00:00Z","docker_version":"20.10"}}"#,
        sha256_hex(&tar_bytes)
    );
    let write_blob = |data: &[u8]| -> (String, String) {
        let digest = sha256_hex(data);
        std::fs::write(layout.join("blobs/sha256").join(&digest), data).unwrap();
        (digest.clone(), format!("sha256:{digest}"))
    };
    let (_config_hex, config_digest) = write_blob(config_json.as_bytes());
    let manifest_json = format!(
        r#"{{"schemaVersion":2,"mediaType":"application/vnd.oci.image.manifest.v1+json","config":{{"mediaType":"application/vnd.oci.image.config.v1+json","digest":"{config_digest}","size":{}}},"layers":[]}}"#,
        config_json.len()
    );
    let (manifest_hex, manifest_digest) = write_blob(manifest_json.as_bytes());
    let _ = manifest_hex;

    let index = format!(
        r#"{{"schemaVersion":2,"mediaType":"application/vnd.oci.image.index.v1+json","manifests":[{{"mediaType":"application/vnd.oci.image.manifest.v1+json","digest":"{manifest_digest}","size":{},"platform":{{"architecture":"amd64","os":"linux"}}}}]}}"#,
        manifest_json.len()
    );
    std::fs::write(layout.join("index.json"), index).unwrap();
    std::fs::write(
        layout.join("oci-layout"),
        r#"{"imageLayoutVersion":"1.0.0"}"#,
    )
    .unwrap();
    config_digest
}

fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest;
    // sha2 is available transitively; the tests don't add it as a direct
    // dependency, so fall back to a trivial placeholder hash when absent.
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex_encode(&hasher.finalize())
}

// The test crate needs sha2/hex; declare them through the library crate.
use skopeo::_test_support::{hex_encode, Sha256};

#[test]
fn version_outputs_version() {
    skopeo()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicates::str::starts_with(format!(
            "skopeo version {}",
            env!("CARGO_PKG_VERSION")
        )));
}

#[test]
fn missing_command_fails() {
    skopeo()
        .assert()
        .failure()
        .stderr(contains("missing command 'skopeo COMMAND'"));
}

#[test]
fn inspect_local_oci_layout() {
    let dir = tempfile::tempdir().unwrap();
    make_oci_layout(dir.path());
    skopeo()
        .arg("inspect")
        .arg(format!("oci:{}", dir.path().join("layout").display()))
        .assert()
        .success()
        .stdout(contains("\"Architecture\""))
        .stdout(contains("\"Os\""));
}

#[test]
fn manifest_digest_matches_sha256() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("manifest.json");
    let mut file = std::fs::File::create(&path).unwrap();
    file.write_all(b"{\"schemaVersion\":2}").unwrap();
    drop(file);
    skopeo()
        .arg("manifest-digest")
        .arg(&path)
        .assert()
        .success()
        .stdout(contains("sha256:"));
}

// ---------------------------------------------------------------------------
// Multi-architecture copies (c/image `copy.Image` / `copyMultipleImages`)
// ---------------------------------------------------------------------------

const PLATFORMS: [(&str, &str); 3] = [("linux", "amd64"), ("linux", "arm64"), ("windows", "amd64")];

/// An OCI layout whose `latest` tag is an index of three single-platform
/// images (no layers). Returns the `oci:` reference.
fn make_multiarch_layout(dir: &std::path::Path) -> String {
    let layout = dir.join("multi");
    let blobs = layout.join("blobs/sha256");
    std::fs::create_dir_all(&blobs).unwrap();
    let write_blob = |data: &[u8]| -> String {
        let hex = sha256_hex(data);
        std::fs::write(blobs.join(&hex), data).unwrap();
        format!("sha256:{hex}")
    };
    let mut descriptors = Vec::new();
    for (os, arch) in PLATFORMS {
        let config = format!(
            r#"{{"architecture":"{arch}","os":"{os}","rootfs":{{"type":"layers","diff_ids":[]}}}}"#
        );
        let config_digest = write_blob(config.as_bytes());
        let manifest = format!(
            r#"{{"schemaVersion":2,"mediaType":"application/vnd.oci.image.manifest.v1+json","config":{{"mediaType":"application/vnd.oci.image.config.v1+json","digest":"{config_digest}","size":{}}},"layers":[]}}"#,
            config.len()
        );
        let manifest_digest = write_blob(manifest.as_bytes());
        descriptors.push(format!(
            r#"{{"mediaType":"application/vnd.oci.image.manifest.v1+json","digest":"{manifest_digest}","size":{},"platform":{{"architecture":"{arch}","os":"{os}"}}}}"#,
            manifest.len()
        ));
    }
    let index = format!(
        r#"{{"schemaVersion":2,"mediaType":"application/vnd.oci.image.index.v1+json","manifests":[{}]}}"#,
        descriptors.join(",")
    );
    let index_digest = write_blob(index.as_bytes());
    std::fs::write(
        layout.join("index.json"),
        format!(
            r#"{{"schemaVersion":2,"manifests":[{{"mediaType":"application/vnd.oci.image.index.v1+json","digest":"{index_digest}","size":{},"annotations":{{"org.opencontainers.image.ref.name":"latest"}}}}]}}"#,
            index.len()
        ),
    )
    .unwrap();
    std::fs::write(layout.join("oci-layout"), r#"{"imageLayoutVersion":"1.0.0"}"#).unwrap();
    format!("oci:{}:latest", layout.display())
}

/// The platforms (`os/arch`) listed by the index an `oci:` copy wrote.
fn written_index_platforms(layout: &std::path::Path) -> Vec<String> {
    let top: serde_json::Value =
        serde_json::from_slice(&std::fs::read(layout.join("index.json")).unwrap()).unwrap();
    let digest = top["manifests"][0]["digest"].as_str().unwrap();
    let hex = digest.trim_start_matches("sha256:");
    let index: serde_json::Value =
        serde_json::from_slice(&std::fs::read(layout.join("blobs/sha256").join(hex)).unwrap()).unwrap();
    index["manifests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| format!("{}/{}", d["platform"]["os"].as_str().unwrap(), d["platform"]["architecture"].as_str().unwrap()))
        .collect()
}

#[test]
fn copy_list_without_multi_arch_writes_only_the_system_instance() {
    let dir = tempfile::tempdir().unwrap();
    let src = make_multiarch_layout(dir.path());
    let dest = dir.path().join("single");
    skopeo()
        .args(["--override-os", "linux", "--override-arch", "arm64", "copy", "-q", &src])
        .arg(format!("dir:{}", dest.display()))
        .assert()
        .success();
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dest.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["mediaType"], "application/vnd.oci.image.manifest.v1+json");
    assert!(manifest.get("manifests").is_none(), "wrote a list: {manifest}");
}

#[test]
fn copy_platform_list_keeps_sparse_index_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let src = make_multiarch_layout(dir.path());
    let dest = dir.path().join("sparse");
    skopeo()
        .args(["copy", "-q", "--multi-arch=linux/amd64,windows/amd64", &src])
        .arg(format!("oci:{}:x", dest.display()))
        .assert()
        .success();
    assert_eq!(written_index_platforms(&dest), ["linux/amd64", "linux/arm64", "windows/amd64"]);
}

#[test]
fn copy_strip_removed_platforms_drops_uncopied_instances() {
    let dir = tempfile::tempdir().unwrap();
    let src = make_multiarch_layout(dir.path());
    let dest = dir.path().join("stripped");
    skopeo()
        .args(["copy", "-q", "--multi-arch=linux/amd64,windows/amd64", "--strip-removed-platforms", &src])
        .arg(format!("oci:{}:x", dest.display()))
        .assert()
        .success();
    assert_eq!(written_index_platforms(&dest), ["linux/amd64", "windows/amd64"]);
}

#[test]
fn copy_multi_arch_errors_match_c_image() {
    let dir = tempfile::tempdir().unwrap();
    let src = make_multiarch_layout(dir.path());
    // A fresh destination per case: a failed copy may leave its directory behind.
    let dest = |name: &str| format!("oci:{}:x", dir.path().join(name).display());
    skopeo()
        .args(["copy", "-q", "--multi-arch=linux/s390x", &src, &dest("o1")])
        .assert()
        .failure()
        .stderr(contains("Error: preparing instances for copy: no instances found for platform linux/s390x"));
    skopeo()
        .args(["copy", "-q", "--multi-arch=linux/amd64", "--strip-removed-platforms", "--preserve-digests", &src, &dest("o2")])
        .assert()
        .failure()
        .stderr(contains("but we cannot: Instructed to preserve digests"));
    skopeo()
        .args(["copy", "-q", "--multi-arch=index-only", "--strip-removed-platforms", &src, &dest("o3")])
        .assert()
        .failure()
        .stderr(contains("requested operation filtered out all platforms and would create an empty image"));
    skopeo()
        .args(["copy", "--all", "--multi-arch=all", &src, &dest("o4")])
        .assert()
        .failure()
        .stderr(contains("Error: cannot use --all and --multi-arch flags together"));
}

// ---------------------------------------------------------------------------
// v1.25 CLI behavior
// ---------------------------------------------------------------------------

#[test]
fn deprecated_tls_verify_warns_once() {
    let dir = tempfile::tempdir().unwrap();
    let src = format!("dir:{}", dir.path().join("missing").display());
    let dest = format!("dir:{}", dir.path().join("out").display());
    let output = skopeo()
        .args(["copy", "--tls-verify=false", &src, &dest])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        stderr.matches("'--tls-verify' is deprecated, instead use: --src-tls-verify, --dest-tls-verify").count(),
        1,
        "{stderr}"
    );
}

#[test]
fn usage_errors_print_help_to_stderr() {
    skopeo()
        .arg("inspect")
        .assert()
        .failure()
        .stderr(contains("Usage:"))
        .stderr(contains("Error: exactly one argument expected"));
}

#[test]
fn sync_fails_on_invalid_yaml() {
    let dir = tempfile::tempdir().unwrap();
    let yaml = dir.path().join("bad.yaml");
    std::fs::write(&yaml, "registry.example.com: [not, a, mapping]\n").unwrap();
    skopeo()
        .args(["sync", "--src", "yaml", "--dest", "dir"])
        .arg(&yaml)
        .arg(dir.path().join("out"))
        .assert()
        .failure()
        .stderr(contains("Error: unmarshaling"));
}

#[test]
fn sync_dir_source_without_images_fails() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    skopeo()
        .args(["sync", "--src", "dir", "--dest", "docker"])
        .arg(&empty)
        .arg("localhost:5000/x")
        .assert()
        .failure()
        .stderr(contains("Error: no images to sync found in"));
}

#[test]
fn ambiguous_manifest_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("image");
    std::fs::create_dir_all(&image).unwrap();
    std::fs::write(
        image.join("manifest.json"),
        r#"{"schemaVersion":2,"mediaType":"application/vnd.oci.image.manifest.v1+json","config":{"mediaType":"application/vnd.oci.image.config.v1+json","digest":"sha256:0000000000000000000000000000000000000000000000000000000000000000","size":2},"layers":[],"signatures":[]}"#,
    )
    .unwrap();
    std::fs::write(image.join("version"), "1.1").unwrap();
    skopeo()
        .arg("inspect")
        .arg(format!("dir:{}", image.display()))
        .assert()
        .failure()
        .stderr(contains(r#"rejecting ambiguous manifest, unexpected fields []string{"signatures"}"#));
}

// ---------------------------------------------------------------------------
// Help examples stay valid
// ---------------------------------------------------------------------------

/// The command lines in the `Examples:` section of a help text, with `\`
/// continuations joined, comments skipped, and shell pipes/redirections
/// reduced to the `skopeo` invocation itself.
fn example_command_lines(help: &str) -> Vec<String> {
    let Some(start) = help.find("Examples:\n") else {
        return Vec::new();
    };
    let section = &help[start + "Examples:\n".len()..];
    let end = ["\n\nFlags:", "\n\nAvailable Commands:", "\n\nGlobal Flags:"]
        .iter()
        .filter_map(|m| section.find(m))
        .min()
        .unwrap_or(section.len());
    let mut lines = Vec::new();
    let mut pending = String::new();
    for raw in section[..end].lines() {
        let line = raw.trim();
        if let Some(stripped) = line.strip_suffix('\\') {
            pending.push_str(stripped);
            continue;
        }
        pending.push_str(line);
        let full = std::mem::take(&mut pending);
        let full = match full.find("| ") {
            Some(i) => full[i + 2..].to_string(),
            None => full,
        };
        let full = match full.find(" > ") {
            Some(i) => full[..i].to_string(),
            None => full,
        };
        if full.starts_with("skopeo ") {
            lines.push(full);
        }
    }
    lines
}

/// Minimal shell word splitting (single and double quotes, no escapes).
fn shell_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut in_word = false;
    for c in line.chars() {
        match c {
            '"' | '\'' if quote.is_none() => {
                quote = Some(c);
                in_word = true;
            }
            c if quote == Some(c) => quote = None,
            ' ' if quote.is_none() => {
                if in_word {
                    words.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            c => {
                current.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(current);
    }
    words
}

#[test]
fn every_help_example_parses() {
    let commands: &[&[&str]] = &[
        &[],
        &["copy"],
        &["inspect"],
        &["delete"],
        &["list-tags"],
        &["login"],
        &["logout"],
        &["sync"],
        &["manifest-digest"],
    ];
    let mut checked = 0;
    for command in commands {
        let output = skopeo().args(*command).arg("--help").output().unwrap();
        assert!(output.status.success(), "help for {command:?} failed");
        let help = String::from_utf8(output.stdout).unwrap();
        let examples = example_command_lines(&help);
        assert!(!examples.is_empty(), "no examples in help for {command:?}");
        for line in examples {
            let words = shell_words(&line);
            assert_eq!(words[0], "skopeo");
            // Flags are parsed before `--help` is honored, so an unknown or
            // malformed flag in an example fails here; nothing is executed.
            skopeo()
                .args(&words[1..])
                .arg("--help")
                .assert()
                .success()
                .stdout(contains("Usage:"));
            checked += 1;
        }
    }
    assert!(checked >= 40, "only {checked} examples checked");
}

#[test]
fn help_includes_tls_verify_and_gcp_artifact_examples() {
    let output = skopeo().arg("--help").output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("--src-tls-verify=false"));
    assert!(stdout.contains("--dest-tls-verify=false"));
    assert!(stdout.contains("--dst-tls-verify=false"));
    assert!(stdout.contains("asia-southeast1-docker.pkg.dev"));
    assert!(stdout.contains("oauth2accesstoken"));
}

#[test]
fn dst_flag_aliases_are_accepted() {
    skopeo()
        .args(&[
            "copy",
            "--src-tls-verify=false",
            "--dst-tls-verify=false",
            "--dst-creds",
            "user:pass",
            "--help",
        ])
        .assert()
        .success()
        .stdout(contains("Usage:"));
}
