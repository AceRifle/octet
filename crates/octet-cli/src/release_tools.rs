//! Hidden commands used by the release pipeline.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::Subcommand;
use octet_update::sign;

#[derive(Subcommand)]
pub enum ReleaseTool {
    /// Create a release signing key. The secret goes to the file, the public
    /// half is printed.
    #[command(name = "__keygen", hide = true)]
    Keygen {
        #[arg(long)]
        out: PathBuf,
    },
    /// Sign a release file with the key in OCTET_SIGNING_KEY; writes `<file>.sig`.
    #[command(name = "__sign", hide = true, disable_version_flag = true)]
    Sign {
        file: PathBuf,
        #[arg(long)]
        version: String,
        #[arg(long)]
        target: String,
    },
    /// Check a release file against its `.sig` and the built-in public key.
    #[command(name = "__verify", hide = true, disable_version_flag = true)]
    Verify {
        file: PathBuf,
        #[arg(long)]
        version: String,
        #[arg(long)]
        target: String,
    },
}

pub fn run(tool: ReleaseTool) -> Result<()> {
    match tool {
        ReleaseTool::Keygen { out } => {
            if out.exists() {
                bail!("{} already exists; refusing to overwrite a signing key", out.display());
            }
            let (secret, public) = sign::generate_keypair();
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&out, format!("{secret}\n"))?;
            println!("{public}");
            Ok(())
        }
        ReleaseTool::Sign { file, version, target } => {
            let secret = std::env::var("OCTET_SIGNING_KEY").context("OCTET_SIGNING_KEY is not set")?;
            let public = sign::public_from_secret(&secret)?;
            if public != octet_update::RELEASE_PUBLIC_KEY.trim() {
                bail!("the signing key does not match the public key built into Octet");
            }
            let signature = sign::sign_release_file(&secret, &file, &version, &target)?;
            let sig_path = sig_path(&file);
            std::fs::write(&sig_path, format!("{signature}\n"))?;
            println!("signed {} -> {}", file.display(), sig_path.display());
            Ok(())
        }
        ReleaseTool::Verify { file, version, target } => {
            let signature = std::fs::read_to_string(sig_path(&file)).context("missing .sig file")?;
            sign::verify_release_file(
                octet_update::RELEASE_PUBLIC_KEY,
                &file,
                &version,
                &target,
                &signature,
            )?;
            println!("signature ok");
            Ok(())
        }
    }
}

fn sig_path(file: &std::path::Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".sig");
    PathBuf::from(name)
}
