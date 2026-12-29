use super::*;
use happrs::subscriptions::{browser_subscription, subscription_host};
use zeroize::{Zeroize, Zeroizing};

#[derive(Default, Copy, Clone, PartialEq, Eq)]
pub(super) enum Kind {
    #[default]
    Standard,
    Json,
    Qr,
}

fn qr(pixels: &image::GrayImage) -> Result<String, &'static str> {
    let (w, h) = pixels.dimensions();
    if !(21..=3072).contains(&w) || !(21..=3072).contains(&h) {
        return Err("Размер QR должен быть от 21 до 3072 пикселей по каждой стороне.");
    }
    let mut image = rqrr::PreparedImage::prepare_from_greyscale(w as usize, h as usize, |x, y| {
        pixels.get_pixel(x as u32, y as u32)[0]
    });
    let grids = image.detect_grids();
    let [grid] = grids.as_slice() else {
        return Err("Нужно изображение с одним QR-кодом.");
    };
    grid.decode()
        .map(|(_, text)| text)
        .map_err(|_| "Не удалось прочитать QR-код.")
}

fn image_file(file: &std::path::Path) -> Result<String, &'static str> {
    const BAD: &str = "Нужен PNG или JPEG до 8 МиБ и 3072 × 3072.";
    use std::io::Read;
    let mut bytes = Zeroizing::new(Vec::new());
    std::fs::File::open(file)
        .map_err(|_| BAD)?
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| BAD)?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(BAD);
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes[..]))
        .with_guessed_format()
        .map_err(|_| BAD)?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
    ) {
        return Err(BAD);
    }
    let mut limit = image::Limits::default();
    limit.max_image_width = Some(3072);
    limit.max_image_height = Some(3072);
    limit.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limit);
    qr(&reader.decode().map_err(|_| BAD)?.into_luma8())
}

fn clipboard(as_image: bool) -> Result<String, &'static str> {
    let mut board = arboard::Clipboard::new().map_err(|_| "Буфер обмена недоступен.")?;
    if !as_image {
        return board.get_text().map_err(|_| "В буфере обмена нет текста.");
    }
    let image = board
        .get_image()
        .map_err(|_| "Скопируйте изображение QR-кода или перетащите файл.")?;
    if image.width > 3072 || image.height > 3072 {
        return Err("Изображение больше 3072 пикселей.");
    }
    let rgba = image::RgbaImage::from_raw(
        image.width as u32,
        image.height as u32,
        image.bytes.into_owned(),
    )
    .ok_or("Ошибка изображения.")?;
    qr(&image::DynamicImage::ImageRgba8(rgba).into_luma8())
}

pub(super) fn classify(text: &str, json_only: bool) -> Result<(bool, String), &'static str> {
    let text = text.trim().trim_start_matches('\u{feff}').trim();
    if text.is_empty() || text.len() > happrs::import::LIMIT {
        return Err("Нет данных или превышен лимит 2 МиБ.");
    }
    if text
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("happ://"))
    {
        let url = browser_subscription(text)?;
        if json_only {
            return Err("Выберите «Подписка» для ссылки.");
        }
        return Ok((true, url.to_string()));
    }
    if json_only || text.starts_with(['{', '[']) {
        if !matches!(
            serde_json::from_str::<serde_json::Value>(text),
            Ok(serde_json::Value::Object(_) | serde_json::Value::Array(_))
        ) {
            return Err("Нужен корректный объект или массив JSON.");
        }
        return Ok((false, text.to_owned()));
    }
    if text
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
    {
        subscription_host(text).ok_or("Проверьте HTTPS-адрес подписки.")?;
        return Ok((true, text.to_owned()));
    }
    Ok((false, text.to_owned()))
}

impl Client<'_> {
    pub(super) fn input_mode(&mut self, ui: &mut Ui) {
        let mut mode = match self.kind {
            Kind::Json => 2,
            Kind::Qr => 3,
            Kind::Standard => usize::from(!self.remote),
        };
        let labels = ["Подписка", "Конфигурации", "JSON", "QR-код"];
        let old = mode;
        ComboBox::from_id_salt("type")
            .width(ui.available_width())
            .height(160.)
            .selected_text(labels[mode])
            .show_ui(ui, |ui| {
                for (i, label) in labels.iter().enumerate() {
                    ui.selectable_value(&mut mode, i, *label);
                }
            });
        if mode != old {
            self.kind = match mode {
                2 => Kind::Json,
                3 => Kind::Qr,
                _ => Kind::Standard,
            };
            self.remote = mode == 0;
            self.reveal = false;
            self.form_error.clear();
            if mode == 3 || old == 3 {
                self.input.zeroize();
            }
        }
        let is_qr = self.kind == Kind::Qr;
        let mut result = None;
        if is_qr {
            ui.label("Перетащите PNG или JPEG с одним QR-кодом на окно.");
            if let Some(files) =
                ui.input(|i| (!i.raw.dropped_files.is_empty()).then(|| i.raw.dropped_files.clone()))
            {
                result = Some(match files.as_slice() {
                    [one] => image_file(one.path()),
                    _ => Err("Перетащите один файл."),
                });
            }
        }
        if ui
            .button(if is_qr {
                "Прочитать изображение из буфера"
            } else {
                "Вставить из буфера"
            })
            .clicked()
            || self.paste
        {
            self.paste = false;
            result = Some(clipboard(is_qr));
        }
        if let Some(raw) = result {
            self.reveal = false;
            match raw.and_then(|s| classify(&Zeroizing::new(s), self.kind == Kind::Json)) {
                Ok((remote, s)) => {
                    self.input.zeroize();
                    self.input = s;
                    self.remote = remote;
                    self.form_error.clear();
                    if !is_qr && self.input.starts_with(['{', '[']) {
                        self.kind = Kind::Json;
                    }
                }
                Err(e) => {
                    if is_qr {
                        self.input.zeroize();
                    }
                    self.form_error = e.into();
                    self.journal.push(Record::Import);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn p5_qr_and_input_types() {
        let text = "https://example.invalid/fixture";
        let code = qrcode::QrCode::new(text).unwrap();
        let size = (code.width() as u32 + 8) * 5;
        let img = image::GrayImage::from_fn(size, size, |x, y| {
            let (x, y) = (x as usize / 5, y as usize / 5);
            image::Luma([
                if x >= 4
                    && y >= 4
                    && x < code.width() + 4
                    && y < code.width() + 4
                    && code[(x - 4, y - 4)] == qrcode::Color::Dark
                {
                    0
                } else {
                    255
                },
            ])
        });
        assert_eq!(qr(&img).unwrap(), text);
        let path = std::env::temp_dir().join(format!(
            "p5-{}-{}.png",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
        img.save(&path).unwrap();
        let scanned = image_file(&path);
        std::fs::remove_file(path).unwrap();
        assert_eq!(scanned.unwrap(), text);
        assert!(classify(text, false).unwrap().0);
        assert!(!classify("[]", true).unwrap().0);
        assert!(classify(text, true).is_err());
        assert!(classify("happ://crypt5/TEST", false).is_err());
        assert!(classify("{broken", true).is_err());
        assert!(qr(&image::GrayImage::new(40, 40)).is_err());
    }
}
