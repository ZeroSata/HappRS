use eframe::egui::*;
pub const ACCENT: Color32 = Color32::from_rgb(171, 157, 255);
pub const PRIMARY: Color32 = Color32::from_rgb(83, 61, 174);
pub const MUTED: Color32 = Color32::from_gray(183);
pub fn dark_visuals() -> Visuals {
    let mut visuals = Visuals::dark();
    visuals.weak_text_color = Some(MUTED);
    visuals.selection.bg_fill = PRIMARY;
    visuals.selection.stroke = Stroke::new(1.5, Color32::WHITE);
    visuals
}

pub fn focus_ring(ui: &Ui, response: &Response, radius: u8) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            radius,
            Stroke::new(2., ACCENT),
            StrokeKind::Inside,
        );
    }
}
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
    ctx.set_visuals(dark_visuals());
    ctx.global_style_mut(|s| {
        for style in [TextStyle::Body, TextStyle::Button] {
            s.text_styles.insert(style, FontId::proportional(14.));
        }
        s.text_styles.insert(TextStyle::Heading, semibold(24.));
        s.visuals.override_text_color = Some(Color32::from_gray(242));
        s.spacing.button_padding = vec2(10., 5.);
    });
}
pub fn line(ui: &Ui, s: &str, width: f32, font: FontId, color: Color32) -> std::sync::Arc<Galley> {
    let mut job = text::LayoutJob::simple_singleline(s.into(), font, color);
    job.wrap.max_width = width.max(1.);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    ui.fonts_mut(|f| f.layout_job(job))
}
pub fn tool(
    ui: &mut Ui,
    center: Pos2,
    name: &str,
    hint: &str,
    enabled: bool,
    active: bool,
) -> Response {
    let r = Rect::from_center_size(center, Vec2::splat(28.));
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    let response = ui
        .interact(
            r,
            id,
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        )
        .on_hover_text(hint);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled && ui.is_enabled(), hint));
    let p = ui.painter();
    if enabled && response.hovered() {
        p.rect_filled(
            r,
            5,
            Color32::from_white_alpha(if response.is_pointer_button_down_on() {
                42
            } else {
                24
            }),
        );
    }
    focus_ring(ui, &response, 5);
    icons::icon(
        p,
        name,
        center,
        18.,
        if !enabled {
            Color32::from_gray(119)
        } else if active {
            ACCENT
        } else {
            Color32::from_gray(225)
        },
    );
    response
}
use super::icons;
