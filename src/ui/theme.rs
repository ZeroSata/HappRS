use eframe::egui::*;
pub const ACCENT: Color32 = Color32::from_rgb(130, 115, 255);
pub const MUTED: Color32 = Color32::from_gray(183);
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
pub fn install(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let mut regular = fonts.families[&FontFamily::Proportional].clone();
    let root = std::env::var_os("WINDIR").map(std::path::PathBuf::from);
    for name in ["seguisym", "seguiemj", "segoeui", "seguisb"] {
        if let Some(data) = root
            .as_ref()
            .and_then(|p| std::fs::read(p.join(format!("Fonts/{name}.ttf"))).ok())
        {
            fonts
                .font_data
                .insert(name.into(), FontData::from_owned(data).into());
            if name != "seguisb" {
                regular.insert(0, name.into());
            }
        }
    }
    fonts
        .families
        .insert(FontFamily::Proportional, regular.clone());
    if fonts.font_data.contains_key("seguisb") {
        regular.insert(0, "seguisb".into());
    }
    fonts.families.insert(semibold(14.).family, regular);
    ctx.set_fonts(fonts);
    ctx.set_visuals(Visuals::dark());
    ctx.global_style_mut(|s| {
        for style in [TextStyle::Body, TextStyle::Button] {
            s.text_styles.insert(style, FontId::proportional(14.));
        }
        s.text_styles.insert(TextStyle::Heading, semibold(24.));
        s.visuals.override_text_color = Some(Color32::from_gray(242));
        s.visuals.selection.bg_fill = ACCENT;
        s.spacing.button_padding = vec2(10., 5.);
    });
}
