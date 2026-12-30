//! Offline publisher. The seed arrives as one Base64 line on stdin, never as an argument.
use base64::prelude::*;
use ed25519_dalek::{Signer, SigningKey};
use happrs::update::{self, JSON, Release, SIGNATURE};
use std::{
    env,
    fs::File,
    io::{self, Read, Write},
    path::Path,
    process::ExitCode,
};
use zeroize::Zeroizing;

fn key() -> Result<SigningKey, &'static str> {
    let mut line = Zeroizing::new(String::with_capacity(47));
    io::stdin()
        .take(47)
        .read_to_string(&mut line)
        .map_err(|_| "Cannot read signing seed")?;
    if line.len() > 46 {
        return Err("Expected one Base64 line");
    }
    let mut bytes = Zeroizing::new([0u8; 32]);
    let n = BASE64_STANDARD
        .decode_slice(line.trim_end_matches(['\r', '\n']), &mut *bytes)
        .map_err(|_| "Expected a Base64 Ed25519 seed on stdin")?;
    if n != bytes.len() {
        return Err("Expected a 32-byte seed");
    }
    Ok(SigningKey::from_bytes(&bytes))
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), &'static str> {
    let mut f = File::create_new(path)
        .map_err(|_| "Cannot create output. Use a fresh release directory")?;
    f.write_all(bytes)
        .and_then(|_| f.sync_all())
        .map_err(|_| "Cannot write output")
}

fn verify(dir: &Path) -> Result<(), &'static str> {
    let release = Release::from_dir(dir).map_err(|_| "Invalid manifest, signature or build key")?;
    if release.version() != env!("CARGO_PKG_VERSION")
        || Some(release.release_id()) != update::current_release_id().ok()
    {
        return Err("Release does not match this build");
    }
    release
        .open_package(dir)
        .map_err(|_| "ZIP verification failed")?;
    println!(
        "Verified v{} / {} / {} bytes",
        release.version(),
        release.package(),
        release.size()
    );
    Ok(())
}

fn run() -> Result<(), &'static str> {
    let mut args = env::args_os().skip(1);
    match (
        args.next().as_deref().and_then(|v| v.to_str()),
        args.next(),
        args.next(),
    ) {
        (Some("public-key"), None, None) => {
            println!(
                "{}",
                BASE64_STANDARD.encode(key()?.verifying_key().as_bytes())
            );
            Ok(())
        }
        (Some("sign"), Some(path), None) => {
            let zip = Path::new(&path);
            let dir = zip.parent().ok_or("Missing ZIP path")?;
            let id = update::current_release_id().map_err(|_| "Invalid HAPPRS_RELEASE_ID")?;
            if id == 0 {
                return Err("Set a positive HAPPRS_RELEASE_ID at build time");
            }
            if dir.join(JSON).exists() || dir.join(SIGNATURE).exists() {
                return Err("Use a fresh release directory");
            }
            let json = update::prepare(zip, id).map_err(|_| "Invalid ZIP name, size or version")?;
            let sig = key()?.sign(&json).to_bytes();
            Release::from_bytes(&json, &sig)
                .map_err(|_| "Signing seed does not match the build public key")?;
            write_new(&dir.join(JSON), &json)?;
            write_new(&dir.join(SIGNATURE), &sig)?;
            verify(dir)
        }
        (Some("verify"), Some(dir), None) => verify(Path::new(&dir)),
        _ => Err("Usage: release public-key | sign <zip> | verify <directory>"),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
