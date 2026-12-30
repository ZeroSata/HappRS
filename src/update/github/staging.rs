use super::{
    Api, Duration, Error, Failure, JSON, Offer, Ordering, Path, PathBuf, Progress, SIGNATURE,
};
use crate::update::{MAX_JSON, read_limited};
use std::{
    fs::{self, File},
    io::Write,
    time::SystemTime,
};

struct Pending<'a> {
    path: PathBuf,
    package: &'a str,
    published: bool,
}
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if self.published {
            return;
        }
        for name in [JSON, SIGNATURE, self.package] {
            let _ = fs::remove_file(self.path.join(name));
        }
        let _ = fs::remove_dir(&self.path);
    }
}

fn save(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let mut file = File::create_new(path).map_err(|_| Failure::Storage)?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| Failure::Storage)
}

fn verify(offer: &Offer, dir: &Path) -> Result<(), Failure> {
    // Match the exact authenticated bytes from the check, including on cache hits.
    if read_limited(&dir.join(JSON), MAX_JSON)? != offer.bytes
        || read_limited(&dir.join(SIGNATURE), 64)? != offer.signature
    {
        return Err(Failure::Verification(Error::Signature));
    }
    offer.release.open_package(dir)?;
    Ok(())
}

pub(super) async fn download(
    offer: &Offer,
    root: &Path,
    progress: &Progress,
) -> Result<PathBuf, Failure> {
    let dest = root.join(format!(
        "v{}-{}",
        offer.version(),
        offer.release.release_id()
    ));
    if dest.try_exists().map_err(|_| Failure::Storage)? {
        verify(offer, &dest)?;
        progress.check()?;
        return Ok(dest);
    }
    let api = Api::new(&offer.base)?;
    let mut response = api
        .asset(offer.asset, offer.size(), Duration::from_secs(300))
        .await?;
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| Failure::Storage)?
        .as_nanos();
    let path = root.join(format!(".partial-{}-{stamp}", std::process::id()));
    fs::create_dir_all(root)
        .and_then(|_| fs::create_dir(&path))
        .map_err(|_| Failure::Storage)?;
    let mut tmp = Pending {
        published: false,
        path,
        package: offer.release.package(),
    };
    let mut file = File::create_new(tmp.path.join(tmp.package)).map_err(|_| Failure::Storage)?;
    let mut received = 0;
    while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Network)? {
        progress.check()?;
        received += chunk.len() as u64;
        if received > offer.size() {
            return Err(Error::Size.into());
        }
        file.write_all(&chunk).map_err(|_| Failure::Storage)?;
        progress.received.store(received, Ordering::Release);
    }
    if received != offer.size() {
        return Err(Error::Size.into());
    }
    file.sync_all().map_err(|_| Failure::Storage)?;
    drop(file);
    save(&tmp.path.join(JSON), &offer.bytes)?;
    save(&tmp.path.join(SIGNATURE), &offer.signature)?;
    verify(offer, &tmp.path)?;
    progress.check()?;
    fs::rename(&tmp.path, &dest).map_err(|_| Failure::Storage)?;
    tmp.published = true;
    Ok(dest)
}
