use super::*;
use crate::platform;
use happrs::routing::{Action, Editor, Kind, Profile, Rule};
use std::thread::JoinHandle;

#[derive(Default)]
pub(super) struct Panel {
    editor: Option<Editor>,
    pending: Option<JoinHandle<(Option<Editor>, String)>>,
    selected: usize,
    message: String,
    import: bool,
    folder: String,
}

impl Panel {
    pub(super) fn editing(&self) -> bool {
        self.editor.is_some() || self.pending.is_some()
    }

    fn start(&mut self, source: i64, mut draft: Option<Editor>) {
        self.message.clear();
        if draft.is_none() {
            self.import = false;
            self.folder.clear();
        }
        #[cfg(windows)]
        let folder = self
            .import
            .then(|| std::path::PathBuf::from(self.folder.trim()));
        self.pending = Some(std::thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                let path = platform::database(false).map_err(|_| "Каталог недоступен")?;
                let mut db = rusqlite::Connection::open_with_flags(
                    path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
                )
                .map_err(|_| "Каталог недоступен")?;
                if let Some(editor) = &mut draft {
                    let previous = editor.profiles.assets.clone();
                    #[cfg(windows)]
                    if !editor.locked() {
                        crate::xray::geo::prepare(&mut editor.profiles, folder.as_deref())?;
                    }
                    if let Err(message) = editor.save(&mut db, platform::protect) {
                        editor.profiles.assets = previous;
                        return Err(message);
                    }
                    draft = None;
                } else {
                    let tx = db.transaction().map_err(|_| "Каталог недоступен")?;
                    draft = Some(Editor::open(&tx, source, platform::protect)?);
                }
                Ok(())
            })();
            let message = match result {
                Err(e) => e,
                Ok(()) if draft.is_none() => {
                    "Сохранено. Правила применятся при следующем подключении.".into()
                }
                _ => String::new(),
            };
            (draft, message)
        }));
    }

    pub(super) fn show(&mut self, ui: &mut Ui, data: &Catalog) {
        if let Some(task) = self.pending.take() {
            if !task.is_finished() {
                self.pending = Some(task);
                ui.spinner();
                ui.label("Проверяем данные маршрутизации…");
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(50));
                return;
            }
            (self.editor, self.message) = task
                .join()
                .unwrap_or_else(|_| (None, "Ошибка редактора маршрутизации".into()));
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
        let Some(editor) = self.editor.as_mut() else {
            if data.groups.is_empty() {
                ui.weak("Сначала добавьте подписку или локальный список.");
                return;
            }
            ui.weak("Выберите группу для настройки правил Xray.");
            for group in &data.groups {
                if ui
                    .add(Button::new(format!("{} · №{}", group.name, group.id)).truncate())
                    .clicked()
                {
                    self.selected = 0;
                    self.start(group.id, None);
                    break;
                }
            }
            return;
        };
        let id = editor.source();
        let Some(group) = data.groups.iter().find(|g| g.id == id) else {
            self.editor = None;
            self.message = "Группа удалена".into();
            return;
        };
        ui.strong(format!("{} · №{}", group.name, id));
        let locked = editor.locked();
        let mut save = false;
        let profiles = &mut editor.profiles;
        if locked {
            ui.label("JSON-подписка. Ручные профили недоступны.");
            if profiles.active.is_some() {
                ui.label("Для подключения отключите прежний профиль.");
                if ui.button("Отключить прежний профиль и сохранить").clicked()
                {
                    profiles.active = None;
                    save = true;
                }
            }
        } else {
            ui.weak("Первое совпадение определяет маршрут. DNS в TUN защищён отдельно. Исключения TUN применяются после правил, перед действием по умолчанию.");
            ui.horizontal_wrapped(|ui| {
                for (i, p) in profiles.items.iter().enumerate() {
                    let prefix = if profiles.active == Some(i) {
                        "✓ "
                    } else {
                        ""
                    };
                    ui.selectable_value(
                        &mut self.selected,
                        i,
                        format!("{prefix}{} · {}", i + 1, p.name),
                    );
                }
                if profiles.items.len() < 32 && ui.button("+ Профиль").clicked() {
                    let mut n = profiles.items.len() + 1;
                    while profiles
                        .items
                        .iter()
                        .any(|p| p.name.to_lowercase() == format!("профиль {n}"))
                    {
                        n += 1;
                    }
                    self.selected = profiles.items.len();
                    if profiles.items.is_empty() {
                        profiles.active = Some(0)
                    }
                    profiles.items.push(Profile {
                        name: format!("Профиль {n}"),
                        rules: vec![],
                        fallback: Action::Proxy,
                    });
                }
            });
            if let Some(p) = profiles.items.get_mut(self.selected) {
                let mut active = profiles.active == Some(self.selected);
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut p.name)
                            .id_salt(("routing-name", id, self.selected))
                            .char_limit(64)
                            .desired_width(170.),
                    );
                    if ui.checkbox(&mut active, "Активный").changed() {
                        profiles.active = active.then_some(self.selected)
                    }
                });
                ui.push_id((id, self.selected), |ui| edit_profile(ui, p));
                if ui.button("Удалить профиль").clicked() {
                    profiles.remove(self.selected);
                    self.selected = self.selected.saturating_sub(1);
                }
            }
            if profiles.active.is_none() {
                ui.weak("Профиль отключён. По умолчанию используется Proxy.");
            }
            #[cfg(windows)]
            {
                ui.separator();
                if let Some([ip, site]) = &profiles.assets {
                    ui.label(format!(
                        "Базы группы · GeoIP {} · GeoSite {}",
                        &ip[..8],
                        &site[..8]
                    ));
                }
                ui.checkbox(&mut self.import, "Обновить GeoIP и GeoSite при сохранении");
                if self.import {
                    ui.label("Папка с geoip.dat и geosite.dat из доверенного источника");
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            TextEdit::singleline(&mut self.folder)
                                .hint_text(r"C:\Geo")
                                .desired_width(360.),
                        );
                        if ui.button("Папка приложения").clicked()
                            && let Ok(exe) = std::env::current_exe()
                            && let Some(parent) = exe.parent()
                        {
                            self.folder = parent.to_string_lossy().into_owned();
                        }
                    });
                    ui.weak("Правила и обе базы будут сохранены только после проверки Xray.");
                }
            }
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if !locked {
                save = ui
                    .button(if self.message.is_empty() {
                        "Сохранить изменения"
                    } else {
                        "Повторить сохранение"
                    })
                    .clicked();
            }
            if ui.button("Закрыть без сохранения").clicked() {
                self.editor = None;
                self.message.clear();
            }
        });
        if save {
            let draft = self.editor.take();
            self.start(id, draft);
        }
    }
}

fn action(ui: &mut Ui, id: &str, value: &mut Action) {
    let label = |a| match a {
        Action::Proxy => "Proxy",
        Action::Direct => "Direct",
        Action::Block => "Block",
    };
    ComboBox::from_id_salt(id)
        .width(78.)
        .selected_text(label(*value))
        .show_ui(ui, |ui| {
            for a in [Action::Proxy, Action::Direct, Action::Block] {
                ui.selectable_value(value, a, label(a));
            }
        });
}
fn edit_profile(ui: &mut Ui, p: &mut Profile) {
    ui.weak("Домен включает поддомены. IP и CIDR проверяются по адресу назначения. Приложения работают только в TUN.");
    let mut change = None;
    let count = p.rules.len();
    for (i, r) in p.rules.iter_mut().enumerate() {
        ui.push_id(i, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{}.", i + 1));
                let label = |k| match k {
                    Kind::Domain => "Домен",
                    Kind::Ip => "IP / CIDR",
                    Kind::Process => "Приложение",
                    Kind::GeoIp => "GeoIP",
                    Kind::GeoSite => "GeoSite",
                };
                ComboBox::from_id_salt("kind")
                    .width(110.)
                    .selected_text(label(r.kind))
                    .show_ui(ui, |ui| {
                        for k in [
                            Kind::Domain,
                            Kind::Ip,
                            Kind::Process,
                            Kind::GeoIp,
                            Kind::GeoSite,
                        ] {
                            ui.selectable_value(&mut r.kind, k, label(k));
                        }
                    });
                let hint = match r.kind {
                    Kind::Domain => "example.org",
                    Kind::Ip => "192.0.2.0/24",
                    Kind::Process => "app.exe",
                    Kind::GeoIp => "private",
                    Kind::GeoSite => "google",
                };
                ui.add(
                    TextEdit::singleline(&mut r.value)
                        .hint_text(hint)
                        .char_limit(255)
                        .desired_width(140.),
                );
                action(ui, "rule", &mut r.action);
                if ui.add_enabled(i > 0, Button::new("↑")).clicked() {
                    change = Some((i, i - 1))
                }
                if ui.add_enabled(i + 1 < count, Button::new("↓")).clicked() {
                    change = Some((i, i + 1))
                }
                if ui.button("×").on_hover_text("Удалить правило").clicked() {
                    change = Some((i, i))
                }
            });
        });
    }
    if let Some((a, b)) = change {
        if a == b {
            p.rules.remove(a);
        } else {
            p.rules.swap(a, b)
        }
    }
    ui.horizontal_wrapped(|ui| {
        if count < 128 && ui.button("+ Правило").clicked() {
            p.rules.push(Rule {
                kind: Kind::Domain,
                value: String::new(),
                action: Action::Proxy,
            });
        }
        ui.label("По умолчанию");
        action(ui, "fallback", &mut p.fallback);
    });
}
