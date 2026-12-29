use std::{
    fs::{self, File},
    io,
    net::SocketAddrV4,
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail, ensure};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::{TempDir, tempdir};

pub(super) fn target() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok("macos-arm64"),
        ("linux", "aarch64") => Ok("linux-arm64"),
        ("linux", "x86_64") => Ok("linux-x86_64"),
        _ => bail!("unsupported host"),
    }
}

pub(super) fn digest(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Component {
    pub version: Version,
    pub length: u64,
    pub sha256: String,
    requires_cli: Option<VersionReq>,
    requires_book: Option<VersionReq>,
}

impl Component {
    fn check(&self, cli: Option<&Version>, book: Option<&Version>) -> Result<()> {
        ensure!(
            self.length > 0
                && self.sha256.len() == 64
                && self
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')),
            "invalid artifact length or digest"
        );
        for (requirement, installed) in [(&self.requires_cli, cli), (&self.requires_book, book)] {
            match (requirement, installed) {
                (None, None) => (),
                (Some(req), Some(v)) if req.matches(v) => (),
                _ => bail!("incompatible component set or missing compatibility requirement"),
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    schema: u32,
    pub version: Version,
    pub target: String,
    pub cli: Component,
    book: Option<Component>,
    query: Option<Component>,
}

impl Manifest {
    pub fn validate(&self, host: &str, cli_only: bool) -> Result<()> {
        self.validate_update(host, cli_only)?;
        ensure!(
            self.version.to_string() == env!("CARGO_PKG_VERSION"),
            "manifest version mismatch"
        );
        Ok(())
    }

    pub fn validate_update(&self, host: &str, cli_only: bool) -> Result<()> {
        ensure!(self.schema == 1, "unsupported manifest schema");
        ensure!(self.target == host, "manifest target mismatch");
        ensure!(
            self.version == self.cli.version,
            "manifest version mismatch"
        );
        self.cli.check(None, None)?;
        if !cli_only {
            let (book, query) = self.pack()?;
            book.check(Some(&self.cli.version), None)?;
            query.check(Some(&self.cli.version), Some(&book.version))?;
        }
        Ok(())
    }

    pub fn pack(&self) -> Result<(&Component, &Component)> {
        self.book
            .as_ref()
            .zip(self.query.as_ref())
            .context("incomplete default pack: expected book and query")
    }
}

// Preserve the exact signed bytes so a partially activated update can finish
// even after the release channel has advanced or become unavailable.
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct SignedManifest {
    body: String,
    signature: String,
}

const MANIFEST_NAMESPACE: &str = "health-brain-manifest-v1";

// Only the isolated loopback fixture is supported. No environment value is
// consulted at run time for the origin, signing identity or key.
pub(super) struct Release {
    origin: &'static str,
    scratch: TempDir,
}

impl Release {
    pub fn open() -> Result<Self> {
        let origin =
            option_env!("HB_RELEASE_ORIGIN").context("this build has no release origin")?;
        let addr: SocketAddrV4 = origin
            .strip_prefix("http://")
            .context("expected fixture origin")?
            .parse()?;
        ensure!(
            addr.ip().is_loopback() && addr.port() != 0,
            "expected loopback fixture origin"
        );
        let key = option_env!("HB_RELEASE_PUBKEY").context("this build has no release key")?;
        let blob = key
            .strip_prefix("ssh-ed25519 ")
            .context("expected Ed25519 key")?;
        ensure!(
            blob.len() == 68
                && blob.starts_with("AAAAC3NzaC1lZDI1NTE5AAAAI")
                && blob
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')),
            "invalid release key"
        );
        let scratch = tempdir()?;
        fs::write(scratch.path().join("signers"), format!("release {key}\n"))?;
        Ok(Self { origin, scratch })
    }

    pub fn manifest(&self) -> Result<Manifest> {
        let path = self.scratch.path().join("manifest.json");
        self.fetch("manifest.json", &path, 1024 * 1024)?;
        self.verify("manifest.json", &path, MANIFEST_NAMESPACE)?;
        serde_json::from_slice(&fs::read(path)?).context("invalid signed manifest")
    }

    pub fn retain_manifest(&self) -> Result<SignedManifest> {
        Ok(SignedManifest {
            body: fs::read_to_string(self.scratch.path().join("manifest.json"))?,
            signature: fs::read_to_string(
                self.scratch
                    .path()
                    .join(format!("{MANIFEST_NAMESPACE}.sig")),
            )?,
        })
    }

    pub fn resume_manifest(&self, signed: &SignedManifest) -> Result<Manifest> {
        let path = self.scratch.path().join("manifest.json");
        let signature = self
            .scratch
            .path()
            .join(format!("{MANIFEST_NAMESPACE}.sig"));
        fs::write(&path, &signed.body)?;
        fs::write(&signature, &signed.signature)?;
        self.verify_local("manifest.json", &path, MANIFEST_NAMESPACE, &signature)?;
        serde_json::from_str(&signed.body).context("invalid retained manifest")
    }

    pub fn binary(&self, host: &str, path: &Path, length: u64) -> Result<()> {
        let url = format!("{host}/health-brain");
        self.fetch(&url, path, length)?;
        self.verify(&url, path, "health-brain-binary-v1")
    }

    pub fn fetch(&self, asset: &str, path: &Path, limit: u64) -> Result<()> {
        let status = Command::new("curl")
            .args([
                "-q",
                "-fsS",
                "--noproxy",
                "*",
                "--max-time",
                "120",
                "--max-filesize",
            ])
            .arg(limit.to_string())
            .arg(format!("{}/v1/{asset}", self.origin))
            .stdin(Stdio::null())
            .stdout(File::create_new(path)?)
            .status()
            .context("cannot run curl")?;
        ensure!(
            status.success() && fs::metadata(path)?.len() <= limit,
            "download failed: {asset}"
        );
        Ok(())
    }

    fn verify(&self, asset: &str, path: &Path, namespace: &str) -> Result<()> {
        let signature = self.scratch.path().join(format!("{namespace}.sig"));
        self.fetch(&format!("{asset}.sig"), &signature, 16384)?;
        self.verify_local(asset, path, namespace, &signature)
    }

    fn verify_local(
        &self,
        asset: &str,
        path: &Path,
        namespace: &str,
        signature: &Path,
    ) -> Result<()> {
        let status = Command::new("ssh-keygen")
            .args(["-q", "-Y", "verify", "-I", "release", "-n", namespace, "-f"])
            .arg(self.scratch.path().join("signers"))
            .arg("-s")
            .arg(signature)
            .stdin(File::open(path)?)
            .stdout(Stdio::null())
            .status()
            .context("cannot run ssh-keygen")?;
        ensure!(status.success(), "signature verification failed: {asset}");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_components_must_declare_compatible_dependencies() {
        let cli = Version::new(0, 0, 1);
        let book = Version::new(1, 2, 3);
        let mut query = Component {
            version: Version::new(2, 0, 0),
            length: 10,
            sha256: "ab".repeat(32),
            requires_cli: Some("=0.0.1".parse().unwrap()),
            requires_book: None,
        };
        assert!(query.check(Some(&cli), Some(&book)).is_err());
        query.requires_book = Some("^2".parse().unwrap());
        assert!(query.check(Some(&cli), Some(&book)).is_err());
        query.requires_book = Some("^1.2".parse().unwrap());
        query.check(Some(&cli), Some(&book)).unwrap();
        query.sha256.replace_range(..1, "g");
        assert!(query.check(Some(&cli), Some(&book)).is_err());
    }
}
