//! Authenticate release metadata before using its GitHub asset name.
pub mod github;
use base64::prelude::*;
use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek},
    path::Path,
};

pub const JSON: &str = "manifest.json";
pub const SIGNATURE: &str = "manifest.sig";
const MAX_JSON: u64 = 16 * 1024;
const MAX_ZIP: u64 = 256 * 1024 * 1024;
const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    NoTrustedKey,
    Signature,
    Manifest,
    WrongTarget,
    WrongTag,
    OlderSchema,
    NotNewer,
    Size,
    Digest,
    Io,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: u8,
    product: String,
    version: String,
    release_id: u64,
    platform: String,
    architecture: String,
    channel: String,
    package: String,
    size: u64,
    sha256: String,
    database_schema: i64,
}

/// Only produced after authenticating the exact original bytes.
#[derive(Debug)]
pub struct Release(Manifest);

pub fn current_release_id() -> Result<u64, Error> {
    option_env!("HAPPRS_RELEASE_ID")
        .unwrap_or("0")
        .parse()
        .map_err(|_| Error::Manifest)
}

fn trusted_key() -> Result<VerifyingKey, Error> {
    let encoded = option_env!("HAPPRS_UPDATE_PUBLIC_KEY").ok_or(Error::NoTrustedKey)?;
    let bytes: [u8; 32] = BASE64_STANDARD
        .decode(encoded)
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or(Error::NoTrustedKey)?;
    VerifyingKey::from_bytes(&bytes)
        .ok()
        .filter(|k| !k.is_weak())
        .ok_or(Error::NoTrustedKey)
}

fn validate(m: &Manifest) -> Result<(), Error> {
    if m.format != 1
        || m.product != "HappRS"
        || m.platform != "windows"
        || m.architecture != "x64"
        || m.channel != "stable"
    {
        return Err(Error::WrongTarget);
    }
    let version = Version::parse(&m.version).map_err(|_| Error::Manifest)?;
    if !version.pre.is_empty()
        || !version.build.is_empty()
        || m.release_id == 0
        || m.database_schema <= 0
        || m.sha256.len() != 64
        || !lower_hex(&m.sha256)
    {
        return Err(Error::Manifest);
    }
    // Only the basename produced by Export-Portable.ps1. No URLs or paths.
    let revision = m
        .package
        .strip_prefix(&format!("HappRS-{version}-windows-x64-"))
        .and_then(|s| s.strip_suffix(".zip"))
        .ok_or(Error::Manifest)?;
    if !(7..=40).contains(&revision.len()) || !lower_hex(revision) {
        return Err(Error::Manifest);
    }
    if !(1..=MAX_ZIP).contains(&m.size) {
        return Err(Error::Size);
    }
    Ok(())
}

fn lower_hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn authenticate(bytes: &[u8], signature: &[u8], key: &VerifyingKey) -> Result<Release, Error> {
    if bytes.is_empty() || bytes.len() as u64 > MAX_JSON {
        return Err(Error::Size);
    }
    let sig = Signature::from_slice(signature).map_err(|_| Error::Signature)?;
    key.verify_strict(bytes, &sig)
        .map_err(|_| Error::Signature)?;
    let manifest = serde_json::from_slice(bytes).map_err(|_| Error::Manifest)?;
    validate(&manifest)?;
    Ok(Release(manifest))
}

fn read_limited(path: &Path, max: u64) -> Result<Vec<u8>, Error> {
    let mut bytes = vec![];
    File::open(path)
        .map_err(|_| Error::Io)?
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Io)?;
    if bytes.len() as u64 > max {
        return Err(Error::Size);
    }
    Ok(bytes)
}

impl Release {
    pub fn from_selected(dir: &Path, digest: &str) -> Result<Self, Error> {
        let json = read_limited(&dir.join(JSON), MAX_JSON)?;
        if format!("{:x}", Sha256::digest(&json)) != digest {
            return Err(Error::Digest);
        }
        Self::from_bytes(&json, &read_limited(&dir.join(SIGNATURE), 64)?)
    }

    pub fn from_bytes(json: &[u8], signature: &[u8]) -> Result<Self, Error> {
        authenticate(json, signature, &trusted_key()?)
    }

    pub fn from_dir(dir: &Path) -> Result<Self, Error> {
        Self::from_bytes(
            &read_limited(&dir.join(JSON), MAX_JSON)?,
            &read_limited(&dir.join(SIGNATURE), 64)?,
        )
    }

    pub fn package(&self) -> &str {
        &self.0.package
    }
    pub fn size(&self) -> u64 {
        self.0.size
    }
    pub fn version(&self) -> &str {
        &self.0.version
    }
    pub fn release_id(&self) -> u64 {
        self.0.release_id
    }
    pub fn database_schema(&self) -> i64 {
        self.0.database_schema
    }

    /// Publishing may verify its own version. Installing requires a newer release.
    pub fn require_update(&self, tag: &str, last_id: u64) -> Result<(), Error> {
        if tag != format!("v{}", self.version()) {
            return Err(Error::WrongTag);
        }
        if self.database_schema() < crate::storage::SCHEMA {
            return Err(Error::OlderSchema);
        }
        let current = Version::parse(CURRENT).map_err(|_| Error::Manifest)?;
        if self.release_id() <= last_id.max(current_release_id()?)
            || Version::parse(self.version()).map_err(|_| Error::Manifest)? <= current
        {
            return Err(Error::NotNewer);
        }
        Ok(())
    }

    /// Consume the returned open handle for extraction; never reopen by path.
    pub fn open_package(&self, dir: &Path) -> Result<File, Error> {
        let (file, _, digest) = hash_file(&dir.join(self.package()), Some(self.size()))?;
        if digest != self.0.sha256 {
            return Err(Error::Digest);
        }
        Ok(file)
    }
}

fn hash_file(path: &Path, expected: Option<u64>) -> Result<(File, u64, String), Error> {
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    let mut file = options.open(path).map_err(|_| Error::Io)?;
    let meta = file.metadata().map_err(|_| Error::Io)?;
    let len = meta.len();
    if !meta.is_file() || !(1..=MAX_ZIP).contains(&len) || expected.is_some_and(|n| n != len) {
        return Err(Error::Size);
    }
    let mut hash = Sha256::new();
    let count = std::io::copy(&mut (&mut file).take(len + 1), &mut hash).map_err(|_| Error::Io)?;
    if count != len {
        return Err(Error::Size);
    }
    file.rewind().map_err(|_| Error::Io)?;
    Ok((file, len, format!("{:x}", hash.finalize())))
}

/// Offline publisher input. Signing keys are handled only by the release tool.
pub fn prepare(zip: &Path, release_id: u64) -> Result<Vec<u8>, Error> {
    let (_, size, sha256) = hash_file(zip, None)?;
    let manifest = Manifest {
        format: 1,
        product: "HappRS".into(),
        version: CURRENT.into(),
        release_id,
        platform: "windows".into(),
        architecture: "x64".into(),
        channel: "stable".into(),
        package: zip
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(Error::Manifest)?
            .into(),
        size,
        sha256,
        database_schema: crate::storage::SCHEMA,
    };
    validate(&manifest)?;
    serde_json::to_vec_pretty(&manifest).map_err(|_| Error::Manifest)
}

#[cfg(test)]
mod tests;
