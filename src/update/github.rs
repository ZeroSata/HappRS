//! Public GitHub Releases. Only numeric asset IDs may influence API requests.
use super::{
    CURRENT, Error, JSON, MAX_JSON, Release, SIGNATURE, VerifyingKey, authenticate,
    current_release_id, trusted_key,
};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::Duration,
};
mod http;
mod staging;
use http::Api;

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    NotConfigured,
    Repository,
    Network,
    RateLimit,
    NotFound,
    Metadata,
    Redirect,
    Verification(Error),
    Storage,
    Cancelled,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Io => Self::Storage,
            e => Self::Verification(e),
        }
    }
}

#[derive(Default)]
pub struct Progress {
    cancel: AtomicBool,
    received: AtomicU64,
}

impl Progress {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub fn received(&self) -> u64 {
        self.received.load(Ordering::Acquire)
    }
    fn check(&self) -> Result<(), Failure> {
        if self.cancel.load(Ordering::Acquire) {
            Err(Failure::Cancelled)
        } else {
            Ok(())
        }
    }
}

fn run<T>(
    progress: &Progress,
    future: impl Future<Output = Result<T, Failure>>,
) -> Result<T, Failure> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Failure::Network)?;
    let result = rt.block_on(async {
        let mut pending = std::pin::pin!(future);
        loop {
            progress.check()?;
            if let Ok(result) = tokio::time::timeout(Duration::from_millis(60), &mut pending).await
            {
                return result;
            }
        }
    });
    rt.shutdown_background();
    result
}

fn repository(name: &str) -> Result<String, Failure> {
    let (owner, repo) = name.split_once('/').ok_or(Failure::Repository)?;
    if !(1..=39).contains(&owner.len())
        || owner.starts_with('-')
        || owner.ends_with('-')
        || !owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || !(1..=100).contains(&repo.len())
        || matches!(repo, "." | "..")
        || !repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return Err(Failure::Repository);
    }
    Ok(format!(
        "https://api.github.com/repos/{owner}/{repo}/releases"
    ))
}

#[derive(Clone)]
pub struct Source {
    base: String,
    key: VerifyingKey,
}
impl Source {
    pub fn configured() -> Result<Self, Failure> {
        let name = option_env!("HAPPRS_GITHUB_REPOSITORY").unwrap_or("");
        if name.is_empty() {
            return Err(Failure::NotConfigured);
        }
        let base = repository(name)?;
        current_release_id()?;
        Ok(Self {
            base,
            key: trusted_key()?,
        })
    }

    pub fn check(self, progress: &Progress) -> Result<Option<Offer>, Failure> {
        run(progress, async {
            let api = Api::new(&self.base)?;
            let info: Latest =
                serde_json::from_slice(&api.latest().await?).map_err(|_| Failure::Metadata)?;
            if info.draft || info.prerelease {
                return Err(Failure::Metadata);
            }
            let json = info.asset(JSON)?;
            let sig = info.asset(SIGNATURE)?;
            if json.size > MAX_JSON || sig.size != 64 || json.id == sig.id {
                return Err(Failure::Metadata);
            }
            let bytes = api.small(json).await?;
            let signature = api.small(sig).await?;
            let release = authenticate(&bytes, &signature, &self.key)?;
            let installed_id = current_release_id()?;
            match release.require_update(&info.tag_name, installed_id) {
                Err(Error::NotNewer)
                    if release.version() == CURRENT
                        && (installed_id == 0 || release.release_id() == installed_id) =>
                {
                    return Ok(None);
                }
                result => result?,
            }
            let package = info.asset(release.package())?;
            if package.size != release.size() || package.id == json.id || package.id == sig.id {
                return Err(Failure::Metadata);
            }
            Ok(Some(Offer {
                key: self.key,
                release,
                bytes,
                signature,
                base: self.base,
                asset: package.id,
            }))
        })
    }
}

#[derive(Deserialize)]
struct Latest {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    id: u64,
    size: u64,
    state: String,
}
impl Latest {
    fn asset(&self, name: &str) -> Result<&Asset, Failure> {
        let mut matches = self.assets.iter().filter(|a| a.name == name);
        let a = matches.next().ok_or(Failure::Metadata)?;
        if matches.next().is_some() || a.id == 0 || a.size == 0 || a.state != "uploaded" {
            return Err(Failure::Metadata);
        }
        Ok(a)
    }
}

/// A download can only be requested for an authenticated, newer release.
pub struct Offer {
    key: VerifyingKey,
    release: Release,
    bytes: Vec<u8>,
    signature: Vec<u8>,
    base: String,
    asset: u64,
}
impl Offer {
    pub fn manifest_digest(&self) -> String {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(&self.bytes))
    }

    /// Bind installation to the exact release the user accepted, even on a cache hit.
    pub fn open_download(&self, dir: &Path) -> Result<std::fs::File, Error> {
        let json = super::read_limited(&dir.join(JSON), MAX_JSON)?;
        let sig = super::read_limited(&dir.join(SIGNATURE), 64)?;
        let release = authenticate(&json, &sig, &self.key)?;
        if json != self.bytes || sig != self.signature {
            return Err(Error::Signature);
        }
        release.require_update(&format!("v{}", self.version()), current_release_id()?)?;
        release.open_package(dir)
    }

    pub fn database_schema(&self) -> i64 {
        self.release.database_schema()
    }
    pub fn version(&self) -> &str {
        self.release.version()
    }
    pub fn size(&self) -> u64 {
        self.release.size()
    }
    pub fn download(&self, root: &Path, progress: &Progress) -> Result<PathBuf, Failure> {
        run(progress, staging::download(self, root, progress))
    }
}

#[cfg(test)]
mod tests;
