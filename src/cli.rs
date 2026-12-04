//! The command-line interface, a faithful reimplementation of skopeo's
//! cobra/pflag command tree (skopeo v1.25.2 `cmd/skopeo`).
//!
//! * [`build_app`] constructs the command tree with exact `Use`/`Short`/`Long`
//!   /`Example` strings and per-command flag sets (including flag types,
//!   shorthands, defaults, hidden flags and help texts, exactly matching
//!   pflag's `UnquoteUsage` varnames).
//! * [`execute`] runs cobra's `ExecuteC` flow for `TraverseChildren`.
//! * [`GlobalOptions`], [`image_options_from`], [`retry_options`] map parsed
//!   flags onto [`crate::options::ImageOptions`].

use std::time::Duration;

use anyhow::{bail, Result};

use crate::cobra::{self, ArgsRule, Command};
use crate::options::ImageOptions;
use crate::pflag::{Flag, FlagSet, Kind};
use crate::util;

pub use crate::cobra::Command as CobraCommand;

/// `help` flag name.
pub const CLI_VERSION: &str = "1.25.2";
pub const HELP_FLAG: &str = "help";

// ---------------------------------------------------------------------------
// Static help text
// ---------------------------------------------------------------------------

const ROOT_LONG: &str = "Various operations with container images and container image registries";

const AUTHFILE_HELP: &str =
    "path of the registry credentials file. Default is ${XDG_RUNTIME_DIR}/containers/auth.json";



const COPY_LONG: &str = concat!(
    "Container \"IMAGE-NAME\" uses a \"transport\":\"details\" format.\n",
    "\n",
    "Supported transports:\n",
    // TRANSPORTS_LIST
    "containers-storage, dir, docker, docker-archive, docker-daemon, oci, oci-archive, sif, tarball",
    "\n",
    "\n",
    "See skopeo(1) section \"IMAGE NAMES\" for the expected format\n",
);

const INSPECT_LONG: &str = concat!(
    "Return low-level information about \"IMAGE-NAME\" in a registry/transport\n",
    "Supported transports:\n",
    "containers-storage, dir, docker, docker-archive, docker-daemon, oci, oci-archive, sif, tarball",
    "\n",
    "\n",
    "See skopeo(1) section \"IMAGE NAMES\" for the expected format\n",
);

const DELETE_LONG: &str = concat!(
    "Delete an \"IMAGE_NAME\" from a transport\n",
    "Supported transports:\n",
    "containers-storage, dir, docker, docker-archive, docker-daemon, oci, oci-archive, sif, tarball",
    "\n",
    "See skopeo(1) section \"IMAGE NAMES\" for the expected format\n",
);

const LIST_TAGS_LONG: &str = concat!(
    "Return the list of tags from the transport/repository \"SOURCE-IMAGE\"\n",
    "\n",
    "Supported transports:\n",
    "docker docker-archive\n",
    "\n",
    "See skopeo-list-tags(1) section \"REPOSITORY NAMES\" for the expected format\n",
);

const SYNC_LONG: &str = concat!(
    "Copy all the images from a SOURCE to a DESTINATION.\n",
    "\n",
    "Allowed SOURCE transports (specified with --src): docker, dir, yaml.\n",
    "Allowed DESTINATION transports (specified with --dest): docker, dir.\n",
    "\n",
    "See skopeo-sync(1) for details.\n",
);

const STANDALONE_VERIFY_LONG: &str = concat!(
    "Verify a signature using local files\n",
    "\n",
    "KEY-FINGERPRINTS can be a comma separated list of fingerprints, or \"any\" if you trust all the keys in the public key file.",
);

const COMPLETION_LONG: &str = concat!(
    "Generate the autocompletion script for skopeo for the specified shell.\n",
    "See each sub-command's help for details on how to use the generated script.",
);

const HELP_CMD_LONG: &str = concat!(
    "Help provides help for any command in the application.\n",
    "Simply type skopeo help [path to command] for full details.",
);

const COPY_EXAMPLE: &str =
    "skopeo copy docker://quay.io/skopeo/stable:latest docker://registry.example.com/skopeo:latest";

const INSPECT_EXAMPLE: &str = concat!(
    "skopeo inspect docker://registry.fedoraproject.org/fedora\n",
    "skopeo inspect --config docker://docker.io/alpine\n",
    "skopeo inspect --format \"Name: {{.Name}} Digest: {{.Digest}}\" docker://registry.access.redhat.com/ubi8\n",
    "skopeo inspect --override-os linux --override-arch amd64 docker://docker.io/library/alpine",
);

const DELETE_EXAMPLE: &str = "skopeo delete docker://registry.example.com/example/pause:latest";
const LIST_TAGS_EXAMPLE: &str = "skopeo list-tags docker://docker.io/fedora";
const LOGIN_EXAMPLE: &str = "skopeo login quay.io";
const LOGOUT_EXAMPLE: &str = "skopeo logout quay.io";
const SYNC_EXAMPLE: &str =
    "skopeo sync --src docker --dest dir --scoped registry.example.com/busybox /media/usb";
const MANIFEST_DIGEST_EXAMPLE: &str = "skopeo manifest-digest manifest.json";
const GENERATE_SIGSTORE_KEY_EXAMPLE: &str = "skopeo generate-sigstore-key --output-prefix my-key";

// ---------------------------------------------------------------------------
// Flag construction helpers
// ---------------------------------------------------------------------------

fn bool_flag(name: &str, shorthand: Option<char>, usage: &str) -> Flag {
    let mut f = Flag::new(name, Kind::Bool, usage);
    f.shorthand = shorthand;
    f
}

fn string_flag(name: &str, shorthand: Option<char>, usage: &str) -> Flag {
    let mut f = Flag::new(name, Kind::String, usage);
    f.shorthand = shorthand;
    f
}

fn opt_string(name: &str, usage: &str) -> Flag {
    Flag::new(name, Kind::OptionalString, usage)
}

fn opt_bool(name: &str, usage: &str) -> Flag {
    Flag::new(name, Kind::OptionalBool, usage)
}

fn int_flag(name: &str, usage: &str) -> Flag {
    Flag::new(name, Kind::Int, usage)
}

fn string_slice(name: &str, usage: &str) -> Flag {
    Flag::new(name, Kind::StringSlice, usage)
}

fn int_slice(name: &str, usage: &str) -> Flag {
    Flag::new(name, Kind::IntSlice, usage)
}

fn opt_int(name: &str, usage: &str) -> Flag {
    Flag::new(name, Kind::OptionalInt, usage)
}

fn duration_flag(name: &str, usage: &str) -> Flag {
    Flag::new(name, Kind::Duration, usage)
}

/// `authfile` (`sharedImageFlags`, default `$REGISTRY_AUTH_FILE` or "").
fn shared_authfile() -> Flag {
    let mut f = string_flag("authfile", None, AUTHFILE_HELP);
    let default = std::env::var("REGISTRY_AUTH_FILE").unwrap_or_default();
    if !default.is_empty() {
        f.def_value = default.clone();
        f.value = crate::pflag::Value::Str(default);
    }
    f
}

/// `dockerImageFlags(global, shared, deprecatedTLSVerify, flagPrefix, credsOptionAlias)`.
fn docker_image_flags(prefix: &str, creds_alias: Option<&str>, with_authfile: bool) -> Vec<Flag> {
    let mut out = Vec::new();
    if with_authfile && !prefix.is_empty() {
        // non-prefixed flag is the shared one; prefixed is an OptionalString override
        out.push(opt_string(&format!("{prefix}authfile"), AUTHFILE_HELP));
    }
    out.push(opt_string(
        &format!("{prefix}creds"),
        "Use `USERNAME[:PASSWORD]` for accessing the registry",
    ));
    out.push(opt_string(&format!("{prefix}username"), "Username for accessing the registry"));
    out.push(opt_string(&format!("{prefix}password"), "Password for accessing the registry"));
    if let Some(alias) = creds_alias {
        let mut f = opt_string(alias, "Use `USERNAME[:PASSWORD]` for accessing the registry");
        f.hidden = true;
        out.push(f);
    }
    out.push(opt_string(
        &format!("{prefix}registry-token"),
        "Provide a Bearer token for accessing the registry",
    ));
    out.push(string_flag(
        &format!("{prefix}cert-dir"),
        None,
        "use certificates at `PATH` (*.crt, *.cert, *.key) to connect to the registry or daemon",
    ));
    out.push(opt_bool(
        &format!("{prefix}tls-verify"),
        "require HTTPS and verify certificates when talking to the container registry or daemon",
    ));
    out.push(bool_flag(&format!("{prefix}no-creds"), None, "Access the registry anonymously"));
    out
}

/// `imageFlags` = `dockerImageFlags` + shared-blob-dir + daemon-host.
fn image_flags(prefix: &str, creds_alias: Option<&str>, with_authfile: bool) -> Vec<Flag> {
    let mut out = docker_image_flags(prefix, creds_alias, with_authfile);
    out.push(string_flag(
        &format!("{prefix}shared-blob-dir"),
        None,
        "`DIRECTORY` to use to share blobs across OCI repositories",
    ));
    out.push(string_flag(
        &format!("{prefix}daemon-host"),
        None,
        "use docker daemon host at `HOST` (docker-daemon: only)",
    ));
    out
}

/// `imageDestFlags`.
fn image_dest_flags(prefix: &str, creds_alias: Option<&str>, with_authfile: bool) -> Vec<Flag> {
    let mut out = image_flags(prefix, creds_alias, with_authfile);
    out.push(bool_flag(
        &format!("{prefix}compress"),
        None,
        "Compress tarball image layers when saving to directory using the 'dir' transport. (default is same compression type as source)",
    ));
    out.push(bool_flag(
        &format!("{prefix}decompress"),
        None,
        "Decompress tarball image layers when saving to directory using the 'dir' transport. (default is same compression type as source)",
    ));
    out.push(bool_flag(
        &format!("{prefix}oci-accept-uncompressed-layers"),
        None,
        "Allow uncompressed image layers when saving to an OCI image using the 'oci' transport. (default is to compress things that aren't compressed)",
    ));
    out.push(string_flag(&format!("{prefix}compress-format"), None, "`FORMAT` to use for the compression"));
    out.push(opt_int(&format!("{prefix}compress-level"), "`LEVEL` to use for the compression"));
    out.push(bool_flag(
        &format!("{prefix}precompute-digests"),
        None,
        "Precompute digests to prevent uploading layers already on the registry using the 'docker' transport.",
    ));
    out.push(bool_flag(
        &format!("{prefix}force-compress-format"),
        None,
        "Force exclusive use of the compression algorithm set in --dest-compress-format",
    ));
    out
}

/// `retryFlags`.
fn retry_flags() -> Vec<Flag> {
    vec![
        int_flag("retry-times", "the number of times to possibly retry"),
        duration_flag("retry-delay", "Fixed delay between retries. If not set, retry uses an exponential backoff delay."),
    ]
}

/// `sharedCopyFlags`.
fn shared_copy_flags() -> Vec<Flag> {
    vec![
        bool_flag("remove-signatures", None, "Do not copy signatures from source"),
        bool_flag(
            "remove-list-signatures",
            None,
            "Do not copy manifest list signatures (preserves per-instance signatures)",
        ),
        string_flag("sign-by", None, "Sign the image using a GPG key with the specified `FINGERPRINT`"),
        string_flag(
            "sign-by-sq-fingerprint",
            None,
            "Sign the image using a Sequoia-PGP key with the specified `FINGERPRINT`",
        ),
        string_flag("sign-by-sigstore", None, "Sign the image using a sigstore parameter file at `PATH`"),
        string_flag(
            "sign-by-sigstore-private-key",
            None,
            "Sign the image using a sigstore private key at `PATH`",
        ),
        string_flag("sign-passphrase-file", None, "Read a passphrase for signing an image from `PATH`"),
        Flag::new(
            "format",
            Kind::OptionalString,
            "MANIFEST TYPE (oci, v2s1, or v2s2) to use in the destination (default is manifest type of source, with fallbacks)",
        )
        .shorthand('f'),
        bool_flag("preserve-digests", None, "Preserve digests of images and lists"),
        bool_flag("download-foreign-layers", None, "Download nondistributable (foreign) layers"),
    ]
}

fn command(name: &str, use_line: &str, short: &str) -> Command {
    let mut c = Command::new(name);
    c.use_line = use_line.to_string();
    c.short = short.to_string();
    c
}

fn adjust_usage(cmd: &mut Command) {
    cmd.adjusted_usage = true;
    cmd.disable_flags_in_use_line = true;
}

// ---------------------------------------------------------------------------
// Command tree
// ---------------------------------------------------------------------------

pub fn build_app() -> Command {
    let mut root = command("skopeo", "skopeo", "");
    root.long = ROOT_LONG.to_string();
    root.runnable = true; // RunE: requireSubcommand

    // ---- persistent flags -----------------------------------------------
    let persistent = root.persistent.clone();
    let _ = persistent;

    let mut p = FlagSet::new();
    p.add(bool_flag("debug", None, "enable debug output"));
    p.add(string_flag("tls-details", None, "path to a containers-tls-details.yaml(5) file"));
    p.add(string_flag("policy", None, "Path to a trust policy file"));
    p.add(bool_flag("insecure-policy", None, "run the tool without any policy check"));
    p.add(bool_flag("require-signed", None, "require any pulled image to be signed"));
    p.add(string_flag(
        "registries.d",
        None,
        "use registry configuration files in `DIR` (e.g. for container signature storage)",
    ));
    p.add(string_flag("override-arch", None, "use `ARCH` instead of the architecture of the machine for choosing images"));
    p.add(string_flag("override-os", None, "use `OS` instead of the running OS for choosing images"));
    p.add(string_flag(
        "override-variant",
        None,
        "use `VARIANT` instead of the running architecture variant for choosing images",
    ));
    p.add(duration_flag("command-timeout", "timeout for the command execution (e.g. 30s, 10m)"));
    {
        let mut f = string_flag("registries-conf", None, "path to the registries.conf file");
        f.hidden = true;
        p.add(f);
    }
    p.add(string_flag("tmpdir", None, "directory used to store temporary files"));
    p.add(string_flag("user-agent-prefix", None, "prefix to add to the user agent string"));
    root.persistent = p;

    // ---- root local flags -----------------------------------------------
    root.local.add(bool_flag("version", Some('v'), "Version for Skopeo"));
    {
        let mut f = opt_bool("tls-verify", "Require HTTPS and verify certificates when accessing the registry");
        f.hidden = true;
        root.local.add(f);
    }

    // ---- subcommands -----------------------------------------------------
    let mut subs: Vec<Command> = Vec::new();

    // copy
    {
        let mut c = command("copy", "copy [command options] SOURCE-IMAGE DESTINATION-IMAGE", "Copy an IMAGE-NAME from one location to another");
        c.long = COPY_LONG.to_string();
        c.example = COPY_EXAMPLE.to_string();
        adjust_usage(&mut c);

        // sharedImageFlags
        c.local.add(shared_authfile());
        // deprecatedTLSVerifyFlags
        {
            let mut f = opt_bool("tls-verify", "require HTTPS and verify certificates when accessing the container registry");
            f.hidden = true;
            c.local.add(f);
        }
        // srcFlags = imageFlags(... "src-", "screds")
        for f in image_flags("src-", Some("screds"), true) {
            c.local.add(f);
        }
        // destFlags = imageDestFlags(... "dest-", "dcreds")
        for f in image_dest_flags("dest-", Some("dcreds"), true) {
            c.local.add(f);
        }
        for f in retry_flags() {
            c.local.add(f);
        }
        for f in shared_copy_flags() {
            c.local.add(f);
        }
        // copyFlags
        c.local.add(string_slice("additional-tag", "additional tags (supports docker-archive)"));
        c.local.add(bool_flag("quiet", Some('q'), "Suppress output information when copying images"));
        c.local.add(bool_flag("all", Some('a'), "Copy all images if SOURCE-IMAGE is a list"));
        c.local.add(Flag::new(
            "multi-arch",
            Kind::OptionalString,
            "How to handle multi-architecture images (system, all, index-only, or comma-separated platform list like linux/amd64,linux/arm64)",
        ));
        c.local.add(string_flag(
            "sign-identity",
            None,
            "Identity of signed image, must be a fully specified docker reference. Defaults to the target docker reference.",
        ));
        c.local.add(string_flag("digestfile", None, "Write the digest of the pushed image to the specified file"));
        c.local.add(string_slice(
            "encryption-key",
            "*Experimental* key with the encryption protocol to use needed to encrypt the image (e.g. jwe:/path/to/key.pem)",
        ));
        c.local.add(int_slice(
            "encrypt-layer",
            "*Experimental* the 0-indexed layer indices, with support for negative indexing (e.g. 0 is the first layer, -1 is the last layer)",
        ));
        c.local.add(string_slice("decryption-key", "*Experimental* key needed to decrypt the image"));
        c.local.add(Flag::new(
            "image-parallel-copies",
            Kind::Uint,
            "Maximum number of image layers to be copied (pulled/pushed) simultaneously. Not setting this field will fall back to containers/image defaults.",
        ));
        c.local.add(bool_flag(
            "strip-removed-platforms",
            None,
            "Strip removed platforms when copying specific platforms (requires signature removal)",
        ));
        subs.push(c);
    }

    // delete
    {
        let mut c = command("delete", "delete [command options] IMAGE-NAME", "Delete image IMAGE-NAME");
        c.long = DELETE_LONG.to_string();
        c.example = DELETE_EXAMPLE.to_string();
        adjust_usage(&mut c);
        c.local.add(shared_authfile());
        for f in image_flags("", None, false) {
            c.local.add(f);
        }
        for f in retry_flags() {
            c.local.add(f);
        }
        subs.push(c);
    }

    // generate-sigstore-key
    {
        let mut c = command(
            "generate-sigstore-key",
            "generate-sigstore-key [command options] --output-prefix PREFIX",
            "Generate a sigstore public/private key pair",
        );
        c.example = GENERATE_SIGSTORE_KEY_EXAMPLE.to_string();
        adjust_usage(&mut c);
        c.local.add(string_flag("output-prefix", None, "Write the keys to `PREFIX`.pub and `PREFIX`.private"));
        c.local.add(string_flag("passphrase-file", None, "Read a passphrase for the private key from `PATH`"));
        subs.push(c);
    }

    // inspect
    {
        let mut c = command("inspect", "inspect [command options] IMAGE-NAME", "Inspect image IMAGE-NAME");
        c.long = INSPECT_LONG.to_string();
        c.example = INSPECT_EXAMPLE.to_string();
        adjust_usage(&mut c);
        c.local.add(shared_authfile());
        for f in image_flags("", None, false) {
            c.local.add(f);
        }
        for f in retry_flags() {
            c.local.add(f);
        }
        c.local.add(bool_flag("raw", None, "output raw manifest or configuration"));
        c.local.add(bool_flag("config", None, "output configuration"));
        c.local.add(Flag::new("format", Kind::String, "Format the output to a Go template").shorthand('f'));
        c.local.add(bool_flag("no-tags", Some('n'), "Do not list the available tags from the repository in the output"));
        c.local.add(Flag::new(
            "manifest-digest",
            Kind::Algorithm,
            "Algorithm to use for computing manifest digest (sha256, sha512); defaults to algorithm used in config digest",
        ));
        subs.push(c);
    }

    // layers (hidden)
    {
        let mut c = command("layers", "layers [command options] IMAGE-NAME [LAYER...]", "Get layers of IMAGE-NAME");
        c.hidden = true;
        adjust_usage(&mut c);
        c.local.add(shared_authfile());
        for f in image_flags("", None, false) {
            c.local.add(f);
        }
        for f in retry_flags() {
            c.local.add(f);
        }
        subs.push(c);
    }

    // login
    {
        let mut c = command("login", "login [command options] REGISTRY", "Login to a container registry");
        c.long = "Login to a container registry on a specified server.".to_string();
        c.example = LOGIN_EXAMPLE.to_string();
        adjust_usage(&mut c);
        // auth.GetLoginFlags
        c.local.add(string_flag("authfile", None, "path of the authentication file. Use REGISTRY_AUTH_FILE environment variable to override"));
        c.local.add(string_flag("compat-auth-file", None, "path of a Docker-compatible config file to update instead"));
        c.local.add(string_flag("cert-dir", None, "use certificates at the specified path to access the registry"));
        c.local.add(string_flag("password", Some('p'), "Password for registry"));
        c.local.add(string_flag("username", Some('u'), "Username for registry"));
        c.local.add(bool_flag("password-stdin", None, "Take the password from stdin"));
        c.local.add(bool_flag("get-login", None, "Return the current login user for the registry"));
        c.local.add(bool_flag("verbose", Some('v'), "Write more detailed information to stdout"));
        // optional tls-verify
        c.local.add(opt_bool("tls-verify", "require HTTPS and verify certificates when accessing the registry"));
        subs.push(c);
    }

    // logout
    {
        let mut c = command("logout", "logout [command options] REGISTRY", "Logout of a container registry");
        c.long = "Logout of a container registry on a specified server.".to_string();
        c.example = LOGOUT_EXAMPLE.to_string();
        adjust_usage(&mut c);
        c.local.add(string_flag("authfile", None, "path of the authentication file. Use REGISTRY_AUTH_FILE environment variable to override"));
        c.local.add(string_flag("compat-auth-file", None, "path of a Docker-compatible config file to update instead"));
        c.local.add(bool_flag("all", Some('a'), "Remove the cached credentials for all registries in the auth file"));
        c.local.add(opt_bool("tls-verify", "require HTTPS and verify certificates when accessing the registry"));
        subs.push(c);
    }

    // manifest-digest
    {
        let mut c = command("manifest-digest", "manifest-digest MANIFEST-FILE", "Compute a manifest digest of a file");
        c.example = MANIFEST_DIGEST_EXAMPLE.to_string();
        adjust_usage(&mut c);
        subs.push(c);
    }

    // experimental-image-proxy (Windows stub; empty name => unreachable)
    {
        let mut c = command("", "", "");
        c.hidden = true;
        c.args_rule = ArgsRule::Exact(0);
        subs.push(c);
    }

    // sync
    {
        let mut c = command("sync", "sync [command options] --src TRANSPORT --dest TRANSPORT SOURCE DESTINATION", "Synchronize one or more images from one location to another");
        c.long = SYNC_LONG.to_string();
        c.example = SYNC_EXAMPLE.to_string();
        adjust_usage(&mut c);
        c.local.add(shared_authfile());
        {
            let mut f = opt_bool("tls-verify", "require HTTPS and verify certificates when accessing the container registry");
            f.hidden = true;
            c.local.add(f);
        }
        for f in docker_image_flags("src-", Some("screds"), true) {
            c.local.add(f);
        }
        for f in docker_image_flags("dest-", Some("dcreds"), true) {
            c.local.add(f);
        }
        for f in retry_flags() {
            c.local.add(f);
        }
        for f in shared_copy_flags() {
            c.local.add(f);
        }
        c.local.add(Flag::new("src", Kind::String, "SOURCE transport type").shorthand('s'));
        c.local.add(Flag::new("dest", Kind::String, "DESTINATION transport type").shorthand('d'));
        c.local.add(bool_flag("scoped", None, "Images at DESTINATION are prefix using the full source image path as scope"));
        c.local.add(string_flag("append-suffix", None, "String to append to DESTINATION tags"));
        c.local.add(string_flag(
            "digestfile",
            None,
            "Write the digests and Image References of the resulting images to the specified file, separated by newlines",
        ));
        c.local.add(bool_flag("all", Some('a'), "Copy all images if SOURCE-IMAGE is a list"));
        c.local.add(bool_flag("dry-run", None, "Run without actually copying data"));
        c.local.add(bool_flag("keep-going", None, "Do not abort the sync if any image copy fails"));
        subs.push(c);
    }

    // standalone-sign
    {
        let mut c = command(
            "standalone-sign",
            "standalone-sign [command options] MANIFEST DOCKER-REFERENCE KEY-FINGERPRINT --output|-o SIGNATURE",
            "Create a signature using local files",
        );
        adjust_usage(&mut c);
        c.local.add(Flag::new("output", Kind::String, "output the signature to `SIGNATURE`").shorthand('o'));
        c.local.add(string_flag("passphrase-file", None, "file that contains a passphrase for the --sign-by key"));
        subs.push(c);
    }

    // standalone-verify
    {
        let mut c = command(
            "standalone-verify",
            "standalone-verify MANIFEST DOCKER-REFERENCE KEY-FINGERPRINTS SIGNATURE",
            "Verify a signature using local files",
        );
        c.long = STANDALONE_VERIFY_LONG.to_string();
        adjust_usage(&mut c);
        c.local.add(string_flag(
            "public-key-file",
            None,
            "File containing public keys. If not specified, will use local GPG keys.",
        ));
        subs.push(c);
    }

    // list-tags
    {
        let mut c = command("list-tags", "list-tags [command options] SOURCE-IMAGE", "List tags in the transport/repository specified by the SOURCE-IMAGE");
        c.long = LIST_TAGS_LONG.to_string();
        c.example = LIST_TAGS_EXAMPLE.to_string();
        adjust_usage(&mut c);
        c.local.add(shared_authfile());
        // dockerImageFlags (no shared-blob-dir / daemon-host)
        for f in docker_image_flags("", None, false) {
            c.local.add(f);
        }
        for f in retry_flags() {
            c.local.add(f);
        }
        subs.push(c);
    }

    // untrusted-signature-dump-without-verification (hidden)
    {
        let mut c = command(
            "untrusted-signature-dump-without-verification",
            "untrusted-signature-dump-without-verification SIGNATURE",
            "Dump contents of a signature WITHOUT VERIFYING IT",
        );
        c.hidden = true;
        adjust_usage(&mut c);
        subs.push(c);
    }

    // ---- cobra built-ins: help + completion ------------------------------
    let mut help = command("help", "help [command]", "Help about any command");
    help.long = HELP_CMD_LONG.to_string();
    subs.push(help);

    let mut completion = command("completion", "completion", "Generate the autocompletion script for the specified shell");
    completion.long = COMPLETION_LONG.to_string();
    completion.runnable = false;
    completion.hidden = true;
    completion.args_rule = ArgsRule::NoArgs;
    completion.subcommands = vec![
        shell_command("bash", "Generate the autocompletion script for bash", BASH_LONG, true),
        shell_command("zsh", "Generate the autocompletion script for zsh", ZSH_LONG, false),
        shell_command("fish", "Generate the autocompletion script for fish", FISH_LONG, false),
        shell_command("powershell", "Generate the autocompletion script for powershell", POWERSHELL_LONG, false),
    ];
    subs.push(completion);

    root.subcommands = subs;
    root
}

fn shell_command(name: &str, short: &str, long: &str, disable_flags_in_use_line: bool) -> Command {
    let mut c = command(name, name, short);
    c.long = long.to_string();
    c.args_rule = ArgsRule::NoArgs;
    c.disable_flags_in_use_line = disable_flags_in_use_line;
    c.local.add(bool_flag("no-descriptions", None, "disable completion descriptions"));
    c
}

const BASH_LONG: &str = concat!(
    "Generate the autocompletion script for the bash shell.\n",
    "\n",
    "This script depends on the 'bash-completion' package.\n",
    "If it is not installed already, you can install it via your OS's package manager.\n",
    "\n",
    "To load completions in your current shell session:\n",
    "\n",
    "\tsource <(skopeo completion bash)\n",
    "\n",
    "To load completions for every new session, execute once:\n",
    "\n",
    "#### Linux:\n",
    "\n",
    "\tskopeo completion bash > /etc/bash_completion.d/skopeo\n",
    "\n",
    "#### macOS:\n",
    "\n",
    "\tskopeo completion bash > $(brew --prefix)/etc/bash_completion.d/skopeo\n",
    "\n",
    "You will need to start a new shell for this setup to take effect.\n",
);

const ZSH_LONG: &str = concat!(
    "Generate the autocompletion script for the zsh shell.\n",
    "\n",
    "If shell completion is not already enabled in your environment you will need\n",
    "to enable it.  You can execute the following once:\n",
    "\n",
    "\techo \"autoload -U compinit; compinit\" >> ~/.zshrc\n",
    "\n",
    "To load completions in your current shell session:\n",
    "\n",
    "\tsource <(skopeo completion zsh)\n",
    "\n",
    "To load completions for every new session, execute once:\n",
    "\n",
    "#### Linux:\n",
    "\n",
    "\tskopeo completion zsh > \"${fpath[1]}/_skopeo\"\n",
    "\n",
    "#### macOS:\n",
    "\n",
    "\tskopeo completion zsh > $(brew --prefix)/share/zsh/site-functions/_skopeo\n",
    "\n",
    "You will need to start a new shell for this setup to take effect.\n",
);

const FISH_LONG: &str = concat!(
    "Generate the autocompletion script for the fish shell.\n",
    "\n",
    "To load completions in your current shell session:\n",
    "\n",
    "\tskopeo completion fish | source\n",
    "\n",
    "To load completions for every new session, execute once:\n",
    "\n",
    "\tskopeo completion fish > ~/.config/fish/completions/skopeo.fish\n",
    "\n",
    "You will need to start a new shell for this setup to take effect.\n",
);

const POWERSHELL_LONG: &str = concat!(
    "Generate the autocompletion script for powershell.\n",
    "\n",
    "To load completions in your current shell session:\n",
    "\n",
    "\tskopeo completion powershell | Out-String | Invoke-Expression\n",
    "\n",
    "To load completions for every new session, add the output of the above command\n",
    "to your powershell profile.\n",
);

// ---------------------------------------------------------------------------
// Command location + help rendering context
// ---------------------------------------------------------------------------

/// Context for rendering a command's help.
pub struct Ctx<'a> {
    pub cmd: &'a Command,
    pub parent_path: String,
    pub has_parent: bool,
    pub parents_persistent: Vec<Flag>,
    pub name_padding: usize,
}

impl<'a> Ctx<'a> {
    pub fn cmd_path(&self) -> String {
        self.cmd.command_path(&self.parent_path)
    }
}

/// Find a command by path (`skopeo a b` â†’ `["a","b"]`).
pub fn find_command<'a>(root: &'a Command, path: &[String]) -> Option<&'a Command> {
    let mut cur = root;
    for seg in path {
        cur = cur.subcommands.iter().find(|c| c.name() == *seg)?;
    }
    Some(cur)
}

/// Render help for a command found by `find_command`, with its parent context.
pub fn render_help_for(root: &Command, path: &[String]) -> String {
    let (parent_path, parents_persistent, name_padding) = context_for(root, path);
    let cmd = find_command(root, path).unwrap_or(root);
    cobra::render_help(cmd, &parent_path, &parents_persistent, name_padding)
}

/// Render usage for a command found by `find_command`.
pub fn render_usage_for(root: &Command, path: &[String]) -> String {
    let (parent_path, parents_persistent, name_padding) = context_for(root, path);
    let cmd = find_command(root, path).unwrap_or(root);
    cobra::usage_string(cmd, &parent_path, &parents_persistent, name_padding)
}

fn context_for(root: &Command, path: &[String]) -> (String, Vec<Flag>, usize) {
    let (pp, np, inherited) = compute_ctx(root, path);
    (pp, inherited, np)
}

fn compute_ctx(root: &Command, path: &[String]) -> (String, usize, Vec<Flag>) {
    let mut cur = root;
    // inherited persistent flags from ancestors of `cur`
    let mut inherited: Vec<Flag> = Vec::new();
    // `cur` starts at root; root persistent is inherited by children but not by root itself.
    let mut name_padding = root.name_padding();
    let mut parent_path = String::new();

    for seg in path {
        let cur_path = cur.command_path(&parent_path);
        match cur.subcommands.iter().find(|c| c.name() == *seg) {
            Some(c) => {
                // root + intermediate ancestors' persistent flags become inherited
                for f in cur.persistent.flags() {
                    if !inherited.iter().any(|x| x.name == f.name) {
                        inherited.push(f.clone());
                    }
                }
                parent_path = cur_path;
                name_padding = cur.name_padding();
                cur = c;
            }
            None => break,
        }
    }

    inherited.sort_by(|a, b| a.name.cmp(&b.name));
    inherited.dedup_by(|a, b| a.name == b.name);
    (parent_path, name_padding, inherited)
}

// ---------------------------------------------------------------------------
// Global options
// ---------------------------------------------------------------------------

/// `globalOptions`.
#[derive(Clone, Debug, Default)]
pub struct GlobalOptions {
    pub debug: bool,
    pub override_arch: Option<String>,
    pub override_os: Option<String>,
    pub override_variant: Option<String>,
    pub timeout: Option<Duration>,
    pub tmpdir: Option<std::path::PathBuf>,
    pub user_agent_prefix: Option<String>,
    pub policy: Option<std::path::PathBuf>,
    pub insecure_policy: bool,
    pub require_signed: bool,
    /// The hidden, deprecated root `--tls-verify`.
    pub deprecated_tls_verify: Option<bool>,
}

impl GlobalOptions {
    pub fn from_flags(m: &FlagSet) -> Result<Self> {
        if flag_bool(m, "insecure-policy") && flag_bool(m, "require-signed") {
            bail!("--insecure-policy and --require-signed are mutually exclusive");
        }
        // `command-timeout`: `time.Duration`, parsed by pflag; 0 => no timeout.
        let timeout = match m.lookup("command-timeout").map(|f| f.duration_value()).unwrap_or(0) {
            0 => None,
            nanos => Some(Duration::from_nanos(nanos.max(0) as u64)),
        };
        // root `--tls-verify` (OptionalBool, hidden)
        let deprecated_tls_verify = m.lookup("tls-verify").and_then(|f| f.optional_bool());
        if deprecated_tls_verify.is_some() {
            util::slog_line(
                "WARN",
                "'--tls-verify' is deprecated, please set this on the specific subcommand",
                &[],
            );
        }
        Ok(GlobalOptions {
            debug: flag_bool(m, "debug"),
            override_arch: non_empty(m, "override-arch"),
            override_os: non_empty(m, "override-os"),
            override_variant: non_empty(m, "override-variant"),
            timeout,
            tmpdir: non_empty(m, "tmpdir").map(std::path::PathBuf::from),
            user_agent_prefix: non_empty(m, "user-agent-prefix"),
            policy: non_empty(m, "policy").map(std::path::PathBuf::from),
            insecure_policy: flag_bool(m, "insecure-policy"),
            require_signed: flag_bool(m, "require-signed"),
            deprecated_tls_verify,
        })
    }

    /// Base [`ImageOptions`] with platform and global settings applied.
    pub fn base_image_options(&self) -> ImageOptions {
        let mut opts = ImageOptions::new();
        if let Some(arch) = &self.override_arch {
            opts.arch = crate::manifest::normalize_arch_name(arch);
        }
        if let Some(os) = &self.override_os {
            opts.os = normalize_os_name(os);
        }
        if let Some(variant) = &self.override_variant {
            opts.variant = Some(variant.clone());
        }
        opts.debug = self.debug;
        opts.timeout = self.timeout;
        opts.tmpdir = self.tmpdir.clone();
        opts.user_agent_prefix = self.user_agent_prefix.clone();
        opts
    }
}

/// Map a user-supplied OS name onto OCI platform names.
pub fn normalize_os_name(os: &str) -> String {
    match os {
        "macos" | "osx" => "darwin".to_string(),
        other => other.to_string(),
    }
}

fn flag_bool(m: &FlagSet, name: &str) -> bool {
    m.lookup(name).map(|f| f.bool_value()).unwrap_or(false)
}

fn non_empty(m: &FlagSet, id: &str) -> Option<String> {
    m.lookup(id)
        .map(|f| f.string_value().to_string())
        .filter(|v| !v.is_empty())
}

// ---------------------------------------------------------------------------
// Per-image options
// ---------------------------------------------------------------------------

/// `imageOptions` -> [`ImageOptions`]. `prefix` is "" or "src-"/"dest-".
/// `deprecated` names the command-level hidden `--tls-verify`, if any.
pub fn image_options_from(
    m: &FlagSet,
    prefix: &str,
    global: &GlobalOptions,
    deprecated: Option<&str>,
) -> Result<ImageOptions> {
    let mut opts = global.base_image_options();
    let id = |name: &str| format!("{prefix}{name}");

    // shared `--authfile`, then prefixed `--src-authfile` / `--dest-authfile`
    let shared_authfile = non_empty(m, "authfile");
    let prefixed_authfile = m.lookup(&id("authfile")).and_then(|f| f.optional_string()).map(|s| s.to_string());
    let authfile = match prefixed_authfile {
        Some(v) if !v.is_empty() => Some(v),
        Some(_) => None, // present-empty overrides; empty => default resolution
        None => shared_authfile,
    };
    opts.auth.authfile = authfile.map(std::path::PathBuf::from);

    // creds + legacy alias
    let creds = m.lookup(&id("creds")).and_then(|f| f.optional_string()).map(|s| s.to_string());
    let creds_value = if creds.is_some() {
        creds
    } else if !prefix.is_empty() {
        let alias = if prefix == "src-" { "screds" } else { "dcreds" };
        m.lookup(alias).and_then(|f| f.optional_string()).map(|s| s.to_string())
    } else {
        None
    };

    // `imageOptions.newSystemContext` validation order
    let no_creds = flag_bool(m, &id("no-creds"));
    let username_present = m.lookup(&id("username")).and_then(|f| f.optional_string()).map(|s| s.to_string());
    let password_present = m.lookup(&id("password")).and_then(|f| f.optional_string()).map(|s| s.to_string());

    if creds_value.is_some() && no_creds {
        bail!("creds and no-creds cannot be specified at the same time");
    }
    if username_present.is_some() && no_creds {
        bail!("username and no-creds cannot be specified at the same time");
    }
    if creds_value.is_some() && username_present.is_some() {
        bail!("creds and username cannot be specified at the same time");
    }
    if username_present.is_some() != password_present.is_some() {
        if username_present.is_some() {
            bail!("password must be specified when username is specified");
        }
        return Err(anyhow::anyhow!("username must be specified when password is specified"));
    }

    if let Some(creds) = &creds_value {
        // `parseCreds` validation
        if creds.is_empty() {
            bail!("credentials can't be empty");
        }
        let (username, password) = match creds.split_once(':') {
            Some((u, p)) => (u.to_string(), p.to_string()),
            None => (creds.clone(), String::new()),
        };
        if username.is_empty() {
            bail!("username can't be empty");
        }
        opts.auth.creds = Some(crate::options::Credentials { username, password });
    }

    opts.auth.username = username_present;
    opts.auth.password = password_present;
    opts.auth.registry_token = m
        .lookup(&id("registry-token"))
        .and_then(|f| f.optional_string())
        .map(|s| s.to_string())
        .filter(|v| !v.is_empty());
    opts.auth.no_creds = no_creds;
    opts.cert_dir = non_empty(m, &id("cert-dir")).map(std::path::PathBuf::from);

    // TLS verify: prefixed optional bool, then root deprecated, then command-level deprecated.
    let tls_verify = m.lookup(&id("tls-verify")).and_then(|f| f.optional_bool()).or(global.deprecated_tls_verify);
    let tls_verify = match (tls_verify, deprecated) {
        (Some(v), _) => Some(v),
        (None, Some(name)) => match m.lookup(name).and_then(|f| f.optional_bool()) {
            Some(value) => {
                let instead = match prefix {
                    "src-" | "dest-" => "--src-tls-verify, --dest-tls-verify".to_string(),
                    _ => "--tls-verify".to_string(),
                };
                util::slog_line("WARN", &format!("'{name}' is deprecated, instead use: {instead}"), &[]);
                Some(value)
            }
            None => None,
        },
        (None, None) => None,
    };
    opts.tls_verify = tls_verify;

    // Retry options are shared, only read for the unprefixed (single) image.
    if prefix.is_empty() {
        let retries = m.lookup("retry-times").map(|f| f.int_value()).unwrap_or(0).max(0) as u32;
        opts.retries = retries;
        let delay_ns = m.lookup("retry-delay").map(|f| f.duration_value()).unwrap_or(0);
        opts.retry_delay = if delay_ns == 0 { None } else { Some(Duration::from_nanos(delay_ns.max(0) as u64)) };
    }

    Ok(opts)
}

/// `retryFlags` read for prefixed (copy/sync) commands.
pub fn retry_options(m: &FlagSet) -> (u32, Option<Duration>) {
    let retries = m.lookup("retry-times").map(|f| f.int_value()).unwrap_or(0).max(0) as u32;
    let delay_ns = m.lookup("retry-delay").map(|f| f.duration_value()).unwrap_or(0);
    let delay = if delay_ns == 0 { None } else { Some(Duration::from_nanos(delay_ns.max(0) as u64)) };
    (retries, delay)
}

// ---------------------------------------------------------------------------
// cobra execute flow
// ---------------------------------------------------------------------------

/// The command-name tokens that are subcommands in `argv`, plus splitting.
fn is_flag_arg(arg: &str) -> bool {
    arg.starts_with('-') && arg.len() > 1
}

/// Build a scanning flagset for `cmd` (no auto `-h`, matching cobra during `Traverse`).
fn scan_flagset(cmd: &Command, parents_persistent: &[Flag]) -> FlagSet {
    cmd.merged_flags(parents_persistent)
}

fn has_no_opt_def_val(name: &str, flags: &FlagSet) -> bool {
    flags.lookup(name).and_then(|f| f.kind.no_opt_def_val()).map(|d| !d.is_empty()).unwrap_or(false)
}

fn short_has_no_opt_def_val(name: &str, flags: &FlagSet) -> bool {
    if name.is_empty() {
        return false;
    }
    let c = name.chars().next().unwrap();
    flags.shorthand_lookup(c).and_then(|f| f.kind.no_opt_def_val()).map(|d| !d.is_empty()).unwrap_or(false)
}

/// cobra `Traverse`, scanning version. Returns found command, remaining args for it,
/// `root_pre` (flags before the first subcommand, at root level).
fn traverse_scan<'a>( cmd: &'a Command,
    args: &'a [String],
    parents_persistent: &[Flag],
    root_pre: &mut Vec<String>,
    path_out: &mut Vec<String>,
    depth: usize,
) -> (&'a Command, Vec<String>) {
    let mut flags: Vec<String> = Vec::new();
    let mut in_flag = false;
    let scan_set = scan_flagset(cmd, parents_persistent);

    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];

        if arg.starts_with("--") && !arg.contains('=') {
            let name = &arg[2..];
            in_flag = !has_no_opt_def_val(name, &scan_set);
            flags.push(arg.clone());
            i += 1;
            continue;
        }
        if arg.starts_with('-') && !arg.contains('=') && arg.len() == 2 && !short_has_no_opt_def_val(&arg[1..], &scan_set) {
            in_flag = true;
            flags.push(arg.clone());
            i += 1;
            continue;
        }
        if in_flag {
            in_flag = false;
            flags.push(arg.clone());
            i += 1;
            continue;
        }
        if is_flag_arg(arg) {
            flags.push(arg.clone());
            i += 1;
            continue;
        }

        match cmd.subcommands.iter().find(|c| c.name() == *arg) {
            Some(c) => {
                let mut child_parents = parents_persistent.to_vec();
                for f in cmd.persistent.flags() {
                    if !child_parents.iter().any(|x| x.name == f.name) {
                        child_parents.push(f.clone());
                    }
                }
                // cobra parses `flags` at THIS command before descending.
                // We re-parse later; for root-level we remember pre flags.
                if depth == 0 {
                    root_pre.extend(flags.clone());
                }
                path_out.push(c.name());
                return traverse_scan(c, &args[i + 1..], &child_parents, root_pre, path_out, depth + 1);
            }
            None => {
                return (cmd, args.to_vec());
            }
        }
    }
    (cmd, args.to_vec())
}
/// Build `cmd` merged flagset (with auto `-h/--help`).
pub fn merged_with_help(cmd: &Command, parents_persistent: &[Flag], help_for_name: &str) -> FlagSet {
    let mut set = cmd.merged_flags(parents_persistent);
    if set.lookup(HELP_FLAG).is_none() {
        let mut f = crate::pflag::Flag::new(HELP_FLAG, Kind::Bool, &format!("help for {help_for_name}"));
        f.shorthand = Some('h');
        set.add(f);
    }
    set
}


// ---------------------------------------------------------------------------
// `cobra.Command.execute` + `ExecuteC`
// ---------------------------------------------------------------------------

/// Result of parsing: command + flags + positionals.
pub struct Invocation {
    pub command_name: String,
    pub path: Vec<String>,
    pub flags: FlagSet,
    pub global: GlobalOptions,
    pub args: Vec<String>,
}

/// cobra `ExecuteC` + `execute`. Prints help/version side effects; returns
/// `Err(message)` for `flag` parse errors, `unknown command`, arg errors, or
/// handler-driven errors. Returns `Ok(None)` when help/version was shown.
pub fn run_cli(root: &Command, argv: &[String], version: &str) -> i32 {
    let mut root_pre: Vec<String> = Vec::new();
    let mut path: Vec<String> = Vec::new();
    let root_persistent: Vec<Flag> = root.persistent.flags().to_vec();

    let (cmd, child_args) = traverse_scan(root, argv, &root_persistent, &mut root_pre, &mut path, 0);

    let parents_persistent = collect_parents_persistent(root, &path);
    let parents_persistent_names: Vec<String> = parents_persistent.iter().map(|f| f.name.clone()).collect();
    let has_parent = !path.is_empty();
    let help_name = if cmd.name().is_empty() { "this command".to_string() } else { cmd.name() };
    let mut cmd_set = merged_with_help(cmd, &parents_persistent, &help_name);

    // Re-apply root-level pre-subcommand args (cobra parses them at the parent,
    // then the shared persistent flags are visible to the child).
    // First parse root-level pre args against a root clone to extract values,
    // then copy persistent ones into cmd_set.
    let mut root_parse = root.merged_flags(&[]);
    let _root_pos = match root_parse.parse(&root_pre) {
        Ok(p) => p,
        Err(e) => {
            return report_error(root, &path, e);
        }
    };

    // copy root-persistent values into cmd_set's persistent clones
    for f in root_persistent.iter() {
        if let Some(rf) = root_parse.lookup(&f.name) {
            if rf.changed {
                if let Some(slot) = cmd_set.lookup_mut(&f.name) {
                    slot.value = rf.value.clone();
                    slot.changed = true;
                }
            }
        }
    }
    // root local `--tls-verify` (hidden) for `before()`

    let root_version_set = root_parse.lookup("version").map(|f| f.bool_value()).unwrap_or(false);

    // Now parse child args.
    let args = match cmd_set.parse(&child_args) {
        Ok(p) => p,
        Err(e) => return report_error(root, &path, e),
    };

    // `execute` help check
    if cmd_set.lookup(HELP_FLAG).map(|f| f.bool_value()).unwrap_or(false) {
        // print help to stdout, exit 0
        let out = render_help_path(root, &path);
        print!("{out}");
        let _ = std::io::Write::flush(&mut std::io::stdout());
        return 0;
    }

    // version flag (root only; root registers it; also check root-pre set)
    let is_root = path.is_empty();
    if is_root && (cmd_set.lookup("version").map(|f| f.bool_value()).unwrap_or(false) || root_version_set) {
        print!("{}", cobra::render_version(&cmd.name(), version));
        let _ = std::io::Write::flush(&mut std::io::stdout());
        return 0;
    }

    // non-runnable
    if !cmd.runnable {
        let out = render_help_path(root, &path);
        print!("{out}");
        let _ = std::io::Write::flush(&mut std::io::stdout());
        return 0;
    }

    // ValidateArgs
    if let Err(e) = cobra::validate_args(cmd, &args, has_parent) {
        return report_error(root, &path, e);
    }

    // Build global view: root parsed (local + persistent) + persistent set on child.
    let mut global_view = root_parse.clone();
    for f in cmd_set.flags().iter().filter(|f| parents_persistent_names.iter().any(|n| n == &f.name)) {
        if f.changed {
            if let Some(slot) = global_view.lookup_mut(&f.name) {
                slot.value = f.value.clone();
                slot.changed = true;
            }
        }
    }

    let global = match GlobalOptions::from_flags(&global_view) {
        Ok(g) => g,
        Err(e) => return report_error(root, &path, e.to_string()),
    };

    // layers emits DEPRECATED before anything else.
    // (handled in commands::layers)

    let inv = Invocation {
        command_name: cmd.name(),
        path: path.clone(),
        flags: cmd_set,
        global,
        args,
    };

    // `help` command (cobra `InitDefaultHelpCmd`).
    if inv_command_is_help(cmd) {
        return run_help_command(root, &inv.args);
    }

    if cmd.name() == "skopeo" { return require_subcommand(root, &inv.args); }

    match crate::commands::dispatch(&inv) {
        Ok(code) => code,
        Err(err) => {
            // `commandAction`: on `errorShouldDisplayUsage`, print help to stderr.
            if is_usage_error(&err) {
                let help = render_help_path(root, &path);
                eprint!("{help}");
            }
            eprintln!("Error: {err:#}");
            if is_not_found_error(&err) {
                2
            } else {
                1
            }
        }
    }
}

fn inv_command_is_help(cmd: &Command) -> bool {
    cmd.name() == "help"
}

fn run_help_command(root: &Command, args: &[String]) -> i32 {
    // cobra `InitDefaultHelpCmd.Run`.
    let (parent_path, name_padding, inherited) = compute_ctx(root, args);
    // Find the target command (cobra `c.Root().Find(args)`).
    let found_path = resolve_help_target(root, args);
    match found_path {
        Some(target_path) => {
            let out = render_help_path(root, &target_path);
            print!("{out}");
            let _ = std::io::Write::flush(&mut std::io::stdout());
            0
        }
        None => {
            // `Unknown help topic %#q`
            let mut quoted = String::from("[");
            for (k, a) in args.iter().enumerate() {
                if k > 0 {
                    quoted.push(' ');
                }
                quoted.push('`');
                quoted.push_str(a);
                quoted.push('`');
            }
            quoted.push(']');
            eprintln!("Unknown help topic {quoted}");
            // root usage (no Long)
            let root_path = root.name();
            let out = cobra::usage_string(root, "", &[], root.name_padding());
            eprint!("{out}");
            let _ = root_path;
            let _ = (parent_path, name_padding, inherited);
            0
        }
    }
}

/// Resolve `help a b c` to a command path (`cobra.Find`).
fn resolve_help_target(root: &Command, args: &[String]) -> Option<Vec<String>> {
    let mut cur = root;
    let mut path: Vec<String> = Vec::new();
    // cobra stripFlags to find non-flag tokens
    let stripped = cobra::strip_flags(args, &cur.merged_flags(&[]));
    for seg in &stripped {
        match cur.subcommands.iter().find(|c| c.name() == *seg) {
            Some(c) => {
                cur = c;
                path.push(c.name());
            }
            None => break,
        }
    }
    // `legacyArgs` on root: unknown first token => error (Unknown help topic)
    if path.is_empty() && !stripped.is_empty() {
        return None;
    }
    Some(path)
}

fn require_subcommand(root: &Command, args: &[String]) -> i32 {
    if !args.is_empty() {
        let first = &args[0];
        let suggestions = cobra::suggestions_for(root, first, 2);
        let msg = if suggestions.is_empty() {
            format!("unrecognized command `skopeo {first}`\nTry 'skopeo --help' for more information")
        } else {
            let joined = suggestions.join("\n\t");
            format!("unrecognized command `skopeo {first}`\n\nDid you mean this?\n\t{joined}\n\nTry 'skopeo --help' for more information")
        };
        eprintln!("Error: {msg}");
        return 1;
    }
    eprintln!("Error: missing command 'skopeo COMMAND'\nTry 'skopeo --help' for more information");
    1
}
fn collect_parents_persistent(root: &Command, path: &[String]) -> Vec<Flag> {
    let mut cur = root;
    let mut out: Vec<Flag> = Vec::new();
    for seg in path.iter().take(path.len().saturating_sub(1)) {
        if let Some(c) = cur.subcommands.iter().find(|c| c.name() == *seg) {
            for f in c.persistent.flags() {
                if !out.iter().any(|x| x.name == f.name) {
                    out.push(f.clone());
                }
            }
            cur = c;
        }
    }
    // root persistent flags are inherited (added first by cobra; order irrelevant)
    let mut root_p: Vec<Flag> = root.persistent.flags().to_vec();
    root_p.extend(out);
    root_p
}

fn render_help_path(root: &Command, path: &[String]) -> String {
    let (parent_path, name_padding, inherited) = compute_ctx(root, path);
    let base = find_command(root, path).unwrap_or(root);
    let mut cmd = base.clone();
    if cmd.local.lookup(HELP_FLAG).is_none() {
        let help_name = if cmd.name().is_empty() { "this command".to_string() } else { cmd.name() };
        let mut f = crate::pflag::Flag::new(HELP_FLAG, Kind::Bool, &format!("help for {help_name}"));
        f.shorthand = Some('h');
        cmd.local.add(f);
    }
    cobra::render_help(&cmd, &parent_path, &inherited, name_padding)
}

fn report_error(root: &Command, _path: &[String], message: String) -> i32 {
    // SilenceUsage + SilenceErrors on root; main-style `Error:` + exit 1.
    // For unknown-command at root, cobra still goes through `requireSubcommand`.
    let _ = root;
    eprintln!("Error: {message}");
    1
}

/// `errorShouldDisplayUsage`.
fn is_usage_error(err: &anyhow::Error) -> bool {
    err.chain()
        .any(|c| c.downcast_ref::<crate::commands::UsageError>().is_some())
}

/// skopeo exits 2 for "image not known" errors.
fn is_not_found_error(err: &anyhow::Error) -> bool {
    for cause in err.chain() {
        if let Some(status) = cause.downcast_ref::<crate::registry::HttpStatusError>() {
            if status.status == 404 {
                return true;
            }
        }
    }
    let text = err.to_string();
    text.contains("manifest unknown")
        || text.contains("MANIFEST_UNKNOWN")
        || text.contains("manifest does not exist")
        || text.contains("no such image")
}

