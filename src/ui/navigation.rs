use super::*;
impl Client<'_> {
    pub(super) fn navigation(&mut self, ui: &mut Ui, r: Rect) {
        ui.painter().rect_filled(r, 0, Color32::from_gray(30));
        let items = [
            (
                if self.expanded {
                    "arrow-left"
                } else {
                    "arrow-right"
                },
                "Меню",
            ),
            ("square-plus", "Добавить"),
            ("globe", "Серверы"),
            ("settings", "Настройки"),
            ("activity", "Статистика"),
            ("terminal", "Логи"),
            ("info", "О программе"),
        ];
        let compact = r.width() < 68.;
        for (i, (icon, title)) in items.into_iter().enumerate() {
            if compact && i == 0 {
                continue;
            }
            let y = if i == 6 {
                r.bottom() - 52.
            } else {
                r.top() + 6. + 44. * (i - usize::from(compact)) as f32
            };
            let rect = Rect::from_min_size(pos2(r.left() + 6., y), vec2(r.width() - 12., 40.));
            let response = ui
                .interact(rect, Id::unique(("nav", i)), Sense::click())
                .on_hover_text(title);
            response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), title));
            let active = i == self.page + 2;
            let p = ui.painter();
            if active || response.hovered() || response.has_focus() {
                p.rect_filled(
                    rect,
                    6,
                    Color32::from_gray(if response.is_pointer_button_down_on() {
                        74
                    } else if active {
                        16
                    } else {
                        54
                    }),
                );
            }
            if active {
                p.rect_filled(
                    Rect::from_center_size(rect.left_center(), vec2(4., 20.)),
                    2,
                    ACCENT,
                );
            }
            theme::focus_ring(ui, &response, 6);
            icons::icon(
                p,
                icon,
                pos2(
                    r.left() + 26. + 8. * (1. - ((r.width() - 68.) / 96.)),
                    rect.center().y,
                ),
                21.,
                Color32::WHITE,
            );
            if r.width() > 150. {
                p.text(
                    rect.left_center() + vec2(46., 0.),
                    Align2::LEFT_CENTER,
                    title,
                    FontId::proportional(14.),
                    Color32::WHITE,
                );
            } else if response.has_focus() && !response.hovered() {
                Tooltip::for_widget(&response).show(|ui| {
                    ui.label(title);
                });
            }
            if response.clicked() {
                match i {
                    0 => {
                        self.expanded = !self.expanded;
                        self.data.expanded = self.expanded;
                    }
                    1 => self.add = true,
                    _ => self.page = i - 2,
                }
            }
        }
    }
}
