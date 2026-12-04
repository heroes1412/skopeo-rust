//! skopeo binary (Rust implementation): parse the CLI, dispatch the subcommand,
//! report errors and exit codes the way skopeo does (0 ok, 1 error, 2 image-not-found).

fn main() {
    std::process::exit(real_main());
}

fn real_main() -> i32 {
    // argv without argv[0]
    let argv: Vec<String> = std::env::args().skip(1).collect();

    // upstream version string (no commit for this forked build): `skopeo version X`
    let version = skopeo::cli::CLI_VERSION;

    let app = skopeo::cli::build_app();
    skopeo::cli::run_cli(&app, &argv, version)
}
