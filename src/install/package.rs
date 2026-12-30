use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};
use zip::ZipArchive;

const SUMS: &str = "SHA256SUMS.txt";
// Match Export-Portable.ps1. Move the running executable last.
pub(super) const FILES: [&str; 9] = [
    "xray.exe",
    "wintun.dll",
    "LICENSE-Wintun",
    "LICENSE",
    "LICENSE-circle-flags",
    "LICENSE-lucide",
    "README.txt",
    SUMS,
    "happrs.exe",
];
const INVALID: io::ErrorKind = io::ErrorKind::InvalidData;

pub(super) fn extract(file: File, stage: &Path) -> io::Result<Vec<File>> {
    let mut archive = ZipArchive::new(file)?;
    if archive.len() != FILES.len() || archive.has_duplicate_names() {
        return Err(INVALID.into());
    }
    let mut remaining = 512_u64 * 1024 * 1024;
    for name in FILES {
        let entry = archive.by_name(name)?;
        let size = entry.size();
        if !entry.is_file()
            || entry.encrypted()
            || entry.name_raw() != name.as_bytes()
            || size == 0
            || size > remaining
            || (name == SUMS && size > 4096)
        {
            return Err(INVALID.into());
        }
        remaining -= size;
        let mut out = File::create_new(stage.join(name))?;
        if io::copy(&mut entry.take(size + 1), &mut out)? != size {
            return Err(INVALID.into());
        }
        out.sync_all()?;
    }
    // Take the reference hashes directly from the authenticated archive.
    let mut sums = String::new();
    archive
        .by_name(SUMS)?
        .take(4097)
        .read_to_string(&mut sums)?;
    if sums.lines().count() != FILES.len() - 1 {
        return Err(INVALID.into());
    }
    let mut readers = Vec::new();
    for name in FILES {
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1 | 4); // Read and rename, but no writers through the swap.
        }
        let mut file = options.open(stage.join(name))?;
        if name == SUMS {
            let mut actual = String::new();
            (&mut file).take(4097).read_to_string(&mut actual)?;
            if actual != sums {
                return Err(INVALID.into());
            }
            readers.push(file);
            continue;
        }
        let mut hash = Sha256::new();
        io::copy(&mut file, &mut hash)?;
        let line = format!("{:X}  {name}", hash.finalize());
        if !sums.lines().any(|s| s == line) {
            return Err(INVALID.into());
        }
        if name.ends_with(".exe") || name.ends_with(".dll") {
            check_x64(&mut file)?;
        }
        readers.push(file);
    }
    Ok(readers)
}

fn check_x64(file: &mut File) -> io::Result<()> {
    file.rewind()?;
    let mut dos = [0; 64];
    file.read_exact(&mut dos)?;
    let offset = u32::from_le_bytes(dos[60..].try_into().unwrap());
    file.seek(SeekFrom::Start(offset.into()))?;
    let mut header = [0; 6];
    file.read_exact(&mut header)?;
    if &dos[..2] != b"MZ" || &header != b"PE\0\0\x64\x86" {
        return Err(INVALID.into());
    }
    Ok(())
}
