//! The About page and the launch path use the same pinned Windows binaries.
use std::{
    fs::File,
    io::{ErrorKind, Read},
    os::windows::fs::OpenOptionsExt,
    path::Path,
};
use windows::Security::Cryptography::{Core::HashAlgorithmProvider, CryptographicBuffer};

const SHA256: &str = "ae822a90c80378365c4656b6606b3f226d36aa7cd4c1255c37fb8f031fcab3eb";
const WINTUN: &str = "e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Problem {
    Missing,
    Unreadable,
    Mismatch,
}

pub(crate) type Report = [Result<(), Problem>; 2];

pub(crate) fn inspect() -> Report {
    match std::env::current_exe() {
        Ok(exe) => inspect_beside(&exe),
        Err(_) => [Err(Problem::Unreadable); 2],
    }
}

fn inspect_beside(exe: &Path) -> Report {
    [
        verified(&exe.with_file_name("xray.exe")).map(drop),
        verified_driver(&exe.with_file_name("wintun.dll")).map(drop),
    ]
}

pub(super) fn verified(path: &Path) -> Result<File, Problem> {
    verify(path, SHA256)
}

pub(super) fn verified_driver(path: &Path) -> Result<File, Problem> {
    verify(path, WINTUN)
}

fn verify(path: &Path, expected: &str) -> Result<File, Problem> {
    // Reject oversized replacements without reading an unbounded file.
    let (image, digest) = read_hash(path, 64 * 1024 * 1024)?;
    if digest.eq_ignore_ascii_case(expected) {
        Ok(image)
    } else {
        Err(Problem::Mismatch)
    }
}

pub(super) fn hashed(path: &Path, limit: u64) -> Option<(File, String)> {
    read_hash(path, limit).ok()
}

fn read_hash(path: &Path, limit: u64) -> Result<(File, String), Problem> {
    // Keep FILE_SHARE_READ through process creation or DLL loading.
    let mut image = File::options()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                Problem::Missing
            } else {
                Problem::Unreadable
            }
        })?;
    let metadata = image.metadata().map_err(|_| Problem::Unreadable)?;
    if !metadata.is_file() {
        return Err(Problem::Unreadable);
    }
    if !(1..=limit).contains(&metadata.len()) {
        return Err(Problem::Mismatch);
    }
    let digest = sha256(&mut image).ok_or(Problem::Unreadable)?;
    Ok((image, digest))
}

fn sha256(image: &mut File) -> Option<String> {
    let hash = HashAlgorithmProvider::OpenAlgorithm(&"SHA256".into())
        .ok()?
        .CreateHash()
        .ok()?;
    let mut buf = vec![0; 128 * 1024];
    loop {
        let n = image.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hash.Append(&CryptographicBuffer::CreateFromByteArray(&buf[..n]).ok()?)
            .ok()?;
    }
    let digest = CryptographicBuffer::EncodeToHexString(&hash.GetValueAndReset().ok()?).ok()?;
    String::from_utf16(&digest).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{Seek, Write},
        path::PathBuf,
        time::SystemTime,
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let stamp = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir()
                .join(format!("happrs-components-{}-{stamp}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn inspect(&self) -> Report {
            inspect_beside(&self.0.join("happrs.exe"))
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            for name in ["xray.exe", "wintun.dll"] {
                let _ = fs::remove_file(self.0.join(name));
            }
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn distinguishes_missing_invalid_and_locked_files() {
        use Problem::*;
        let f = Fixture::new();
        assert_eq!(f.inspect(), [Err(Missing); 2]);
        let exe = f.0.join("xray.exe");
        let dll = f.0.join("wintun.dll");
        fs::write(&exe, b"wrong core").unwrap();
        assert_eq!(f.inspect(), [Err(Mismatch), Err(Missing)]);
        fs::write(&dll, b"").unwrap();
        let lock = File::options().read(true).share_mode(0).open(&exe).unwrap();
        assert_eq!(f.inspect(), [Err(Unreadable), Err(Mismatch)]);
        drop(lock);
        assert_eq!(f.inspect(), [Err(Mismatch); 2]);
        assert!(verified(&exe).is_err() && verified_driver(&dll).is_err());
    }

    #[test]
    #[ignore = "set HAPPRS_TEST_COMPONENTS to an unpacked Windows bundle, no execution"]
    fn check_packaged_components() {
        let source = PathBuf::from(std::env::var_os("HAPPRS_TEST_COMPONENTS").unwrap());
        let f = Fixture::new();
        for name in ["xray.exe", "wintun.dll"] {
            fs::copy(source.join(name), f.0.join(name)).unwrap();
        }
        assert_eq!(f.inspect(), [Ok(()); 2]);
        for (i, name) in ["xray.exe", "wintun.dll"].into_iter().enumerate() {
            let path = f.0.join(name);
            let guard = if i == 0 {
                verified(&path)
            } else {
                verified_driver(&path)
            }
            .unwrap();
            assert!(File::options().write(true).open(&path).is_err());
            drop(guard);
            let mut file = File::options().read(true).write(true).open(&path).unwrap();
            let mut byte = [0];
            file.read_exact(&mut byte).unwrap();
            file.rewind().unwrap();
            file.write_all(&[byte[0] ^ 1]).unwrap();
            drop(file);
            let mut expected = [Ok(()); 2];
            expected[i] = Err(Problem::Mismatch);
            assert_eq!(f.inspect(), expected);
            fs::copy(source.join(name), path).unwrap();
            assert_eq!(f.inspect(), [Ok(()); 2]);
        }
    }
}
