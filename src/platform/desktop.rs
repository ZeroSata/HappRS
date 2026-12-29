use eframe::egui::{Context, IconData, ViewportCommand};
use std::{
    io,
    sync::{Arc, mpsc},
};
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem},
};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE},
};

pub struct Tray {
    _icon: TrayIcon,
    pub commands: mpsc::Receiver<String>,
}
pub fn show(ctx: &Context) {
    for cmd in [
        ViewportCommand::Visible(true),
        ViewportCommand::Minimized(false),
        ViewportCommand::Focus,
    ] {
        ctx.send_viewport_cmd(cmd);
    }
    ctx.request_repaint();
}
impl Tray {
    pub fn new(ctx: Context, logo: IconData) -> Option<Self> {
        let menu = Menu::new();
        for (id, text) in [
            ("show", "Открыть HappRS"),
            ("connect", "Подключить выбранный"),
            ("stop", "Отключить"),
            ("exit", "Выйти"),
        ] {
            menu.append(&MenuItem::with_id(id, text, true, None)).ok()?;
        }
        let icon = Icon::from_rgba(logo.rgba, logo.width, logo.height).ok()?;
        let icon = TrayIconBuilder::new()
            .with_tooltip("HappRS")
            .with_menu(Box::new(menu))
            .with_icon(icon)
            .build()
            .ok()?;
        let (tx, commands) = mpsc::channel();
        MenuEvent::set_event_handler(Some(Arc::new(move |event| {
            let _ = tx.send(event.id.0);
            show(&ctx);
        })));
        Some(Self {
            _icon: icon,
            commands,
        })
    }
}
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "HappRS";
fn value() -> io::Result<String> {
    let app = std::env::current_exe()?;
    let path = app.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    Ok(format!("\"{path}\""))
}
pub fn startup() -> io::Result<bool> {
    let hk = RegKey::predef(HKEY_CURRENT_USER);
    match hk
        .open_subkey(RUN)
        .and_then(|k| k.get_value::<String, _>(NAME))
    {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Ok(s) if s == value()? => Ok(true),
        Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
        Err(e) => Err(e),
    }
}
pub fn set_startup(on: bool) -> io::Result<()> {
    if startup()? == on {
        return Ok(());
    }
    let hk = RegKey::predef(HKEY_CURRENT_USER);
    if on {
        hk.create_subkey(RUN)?.0.set_value(NAME, &value()?)?;
    } else {
        hk.open_subkey_with_flags(RUN, KEY_READ | KEY_SET_VALUE)?
            .delete_value(NAME)?;
    }
    if startup()? != on {
        return Err(io::ErrorKind::Other.into());
    }
    Ok(())
}
