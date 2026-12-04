//! `skopeo manifest-digest`.

use anyhow::Result;
use crate::pflag::FlagSet;

use crate::commands::write_stdout;
use crate::copy::manifest_digest_from_file;

pub fn run(_m: &FlagSet, args: &[String]) -> Result<()> {
    
    if args.len() != 1 {
        return Err(super::usage_error("exactly one argument expected"));
    }
    let digest = manifest_digest_from_file(std::path::Path::new(&args[0]))?;
    write_stdout(format!("{digest}\n").as_bytes())
}
