use eframe::egui::*;
include!(concat!(env!("OUT_DIR"), "/assets.rs"));

pub fn logo() -> IconData {
    IconData {
        rgba: include_bytes!(concat!(env!("OUT_DIR"), "/logo.rgba")).to_vec(),
        width: 64,
        height: 64,
    }
}
#[cfg(test)]
pub fn exists(key: &str) -> bool {
    pixels(key).is_some()
}
pub fn paint(p: &Painter, key: &str, center: Pos2, size: f32, color: Color32) {
    let Some(bytes) = pixels(key) else {
        debug_assert!(false, "missing {key}");
        return;
    };
    let id = Id::unique(("svg", key));
    // A single 72px master covers both flag sizes and 100–200% scaling.
    let ctx = p.ctx();
    let texture = ctx
        .data(|d| d.get_temp::<TextureHandle>(id))
        .unwrap_or_else(|| {
            let handle = ctx.load_texture(
                key,
                ColorImage::from_rgba_unmultiplied([72, 72], bytes),
                TextureOptions::LINEAR,
            );
            ctx.data_mut(|d| d.insert_temp(id, handle.clone()));
            handle
        });
    p.image(
        texture.id(),
        Rect::from_center_size(center, Vec2::splat(size)),
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        color,
    );
}
pub fn icon(p: &Painter, name: &str, center: Pos2, size: f32, color: Color32) {
    paint(p, &format!("icons/{name}"), center, size, color);
}
#[test]
fn vector_resources() {
    assert!(exists("icons/globe"));
    assert_eq!(logo().rgba.len(), 64 * 64 * 4);
}
