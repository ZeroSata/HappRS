use resvg::{tiny_skia, usvg};
use std::{
    env, fs,
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn render(path: &Path, size: u32) -> Result<Vec<u8>> {
    let tree = usvg::Tree::from_data(&fs::read(path)?, &Default::default(), &Default::default())?;
    let mut pixels = tiny_skia::Pixmap::new(size, size).ok_or("invalid size")?;
    let scale = size as f32 / tree.size().width();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    Ok(pixels
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect())
}
fn main() -> Result<()> {
    println!("cargo:rerun-if-changed=assets");
    let out = PathBuf::from(env::var("OUT_DIR")?);
    let mut table = String::from("fn pixels(key:&str)->Option<&'static [u8]>{match key {");
    for folder in ["icons", "flags"] {
        let dir = Path::new("assets").join(folder);
        if !dir.is_dir() {
            continue;
        }
        for file in fs::read_dir(dir)? {
            let path = file?.path();
            if path.extension().is_none_or(|x| x != "svg") {
                continue;
            }
            let key = path.file_stem().ok_or("name")?.to_string_lossy();
            let name = format!("{folder}-{key}.rgba");
            fs::write(out.join(&name), render(&path, 72)?)?;
            table.push_str(&format!(
                r#""{folder}/{key}"=>Some(include_bytes!("{name}")),"#
            ));
        }
    }
    fs::write(out.join("assets.rs"), table + "_=>None}}")?;
    let mut icons = ico::IconDir::new(ico::ResourceType::Icon);
    for size in [16, 24, 32, 48, 64, 128, 256] {
        let data = render(Path::new("assets/happrs.svg"), size)?;
        if size == 64 {
            fs::write(out.join("logo.rgba"), &data)?;
        }
        icons.add_entry(ico::IconDirEntry::encode(&ico::IconImage::from_rgba_data(
            size, size, data,
        ))?);
    }
    if env::var("CARGO_CFG_TARGET_OS")? == "windows" {
        let path = out.join("happrs.ico");
        icons.write(fs::File::create(&path)?)?;
        winresource::WindowsResource::new()
            .set_icon(path.to_str().ok_or("icon path")?)
            .compile()?;
    }
    Ok(())
}
