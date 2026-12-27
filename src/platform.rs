use happrs::diagnostics::Failure;
use std::path::PathBuf;
pub fn database(demo: bool) -> Result<PathBuf, Failure> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(Failure::Storage)?;
    let dir = base.join("HappRS");
    std::fs::create_dir_all(&dir).map_err(|_| Failure::Storage)?;
    Ok(dir.join(if demo { "demo.db" } else { "catalog.db" }))
}
