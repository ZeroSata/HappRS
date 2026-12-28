use crate::{
    domain::Metadata,
    import::{self, LIMIT},
};
use reqwest::{Client, StatusCode, header};
use std::{
    error::Error,
    fmt,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const AGENT: &str = concat!("HappRS/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, PartialEq, Eq)]
pub enum DownloadError {
    Status(u16),
    Dns,
    Tls,
    Timeout,
    Network,
    Cancelled,
    Size,
    Empty,
    Html,
    Invalid,
}
impl fmt::Display for DownloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use DownloadError::*;
        f.write_str(match self {
            Status(401) => "HTTP 401 · Требуется авторизация",
            Status(403) => "HTTP 403 · Поставщик отказал в доступе",
            Status(404) => "HTTP 404 · Подписка не найдена",
            Status(429) => "HTTP 429 · Слишком много запросов. Повторите позже",
            Status(n @ 500..=599) => return write!(f, "HTTP {n} · Ошибка сервера подписки"),
            Status(n) => return write!(f, "HTTP {n} · Ожидался полный ответ 200"),
            Dns => "DNS · Не удалось определить адрес сервера",
            Tls => "TLS · Ошибка защищённого соединения или сертификата",
            Timeout => "Истекло время ожидания ответа",
            Network => "Не удалось получить ответ целиком. Проверьте сеть",
            Cancelled => "Операция отменена",
            Size => "Ответ превышает 2 МиБ",
            Empty => "Пустой ответ",
            Html => "Вместо подписки получена страница HTML",
            Invalid => "Формат ответа не поддерживается",
        })
    }
}
impl Error for DownloadError {}
impl From<reqwest::Error> for DownloadError {
    fn from(err: reqwest::Error) -> Self {
        if err.is_timeout() {
            return Self::Timeout;
        }
        if err.is_dns() {
            return Self::Dns;
        }
        let mut cause = err.source();
        while let Some(e) = cause {
            if e.is::<native_tls::Error>() {
                return Self::Tls;
            }
            cause = e.source();
        }
        Self::Network
    }
}
type Response = Result<(String, Metadata), DownloadError>;

pub fn fetch(address: &str, cancel: &AtomicBool) -> Response {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| DownloadError::Network)?;
    let result = runtime.block_on(async {
        let client = builder()
            .https_only(true)
            .timeout(Duration::from_secs(15))
            .build()?;
        receive(client, address, cancel).await
    });
    // The OS resolver can still be finishing a cancelled lookup.
    runtime.shutdown_background();
    result
}
fn builder() -> reqwest::ClientBuilder {
    Client::builder()
        .user_agent(AGENT)
        .redirect(reqwest::redirect::Policy::none())
}
async fn receive(client: Client, address: &str, cancel: &AtomicBool) -> Response {
    let mut request = std::pin::pin!(download(client, address));
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(DownloadError::Cancelled);
        }
        // Keep polling the same future, including while waiting for headers.
        if let Ok(result) = tokio::time::timeout(Duration::from_millis(40), &mut request).await {
            return result;
        }
    }
}
async fn download(client: Client, address: &str) -> Response {
    use DownloadError::*;
    let mut response = client.get(address).send().await?;
    if response.status() != StatusCode::OK {
        return Err(Status(response.status().as_u16()));
    }
    if response.content_length().is_some_and(|n| n > LIMIT as u64) {
        return Err(Size);
    }
    let header = |name: &str| std::str::from_utf8(response.headers().get(name)?.as_bytes()).ok();
    if let Some(value) = response.headers().get(header::CONTENT_TYPE) {
        let mime = value
            .to_str()
            .map_err(|_| Invalid)?
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match mime.as_str() {
            "text/html" | "application/xhtml+xml" => return Err(Html),
            "text/plain"
            | "application/json"
            | "text/json"
            | "application/octet-stream"
            | "application/base64"
            | "text/base64"
            | "application/x-ndjson" => {}
            other if other.ends_with("+json") => {}
            _ => return Err(Invalid),
        }
    }
    let mut meta = import::usage(header("subscription-userinfo").unwrap_or(""));
    meta.hours = header("profile-update-interval")
        .and_then(|v| v.parse().ok())
        .filter(|n| *n > 0);
    meta.notice = header("announce").and_then(import::announcement);
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if chunk.len() > LIMIT - bytes.len() {
            return Err(Size);
        }
        bytes.extend_from_slice(&chunk);
    }
    let body = String::from_utf8(bytes).map_err(|_| Invalid)?;
    let start = body.trim_start_matches('\u{feff}').trim_start();
    if start.is_empty() {
        return Err(Empty);
    }
    if start.starts_with('<') {
        return Err(Html);
    }
    if body.contains('\0') {
        return Err(Invalid);
    }
    Ok((body, meta))
}

#[cfg(test)]
mod tests;
