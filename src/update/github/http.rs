use super::{Asset, Failure};
use reqwest::{Client, Response, StatusCode, Url, header};
use std::time::Duration;

pub(super) struct Api<'a> {
    client: Client,
    base: &'a str,
}

pub(super) fn allowed(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.fragment().is_none()
        && matches!(
            url.host_str(),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
        )
}

fn success(response: Response) -> Result<Response, Failure> {
    match response.status() {
        StatusCode::OK => Ok(response),
        StatusCode::NOT_FOUND => Err(Failure::NotFound),
        StatusCode::TOO_MANY_REQUESTS | StatusCode::FORBIDDEN => Err(Failure::RateLimit),
        status if status.is_redirection() => Err(Failure::Redirect),
        _ => Err(Failure::Network),
    }
}

impl<'a> Api<'a> {
    pub(super) fn new(base: &'a str) -> Result<Self, Failure> {
        let builder = Client::builder()
            .user_agent(concat!("HappRS/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(20));
        #[cfg(test)]
        let builder = if base.starts_with("http://127.0.0.1:") {
            builder.no_proxy()
        } else {
            builder.https_only(true)
        };
        #[cfg(not(test))]
        let builder = builder.https_only(true);
        Ok(Self {
            client: builder.build().map_err(|_| Failure::Network)?,
            base,
        })
    }

    pub(super) async fn latest(&self) -> Result<Vec<u8>, Failure> {
        let response = self
            .client
            .get(format!("{}/latest", self.base))
            .header(header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2026-03-10")
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|_| Failure::Network)?;
        collect(success(response)?, 1024 * 1024).await
    }

    pub(super) async fn asset(
        &self,
        id: u64,
        size: u64,
        timeout: Duration,
    ) -> Result<Response, Failure> {
        let mut response = self
            .client
            .get(format!("{}/assets/{id}", self.base))
            .header(header::ACCEPT, "application/octet-stream")
            .header("X-GitHub-Api-Version", "2026-03-10")
            .timeout(timeout)
            .send()
            .await
            .map_err(|_| Failure::Network)?;
        if response.status() == StatusCode::FOUND {
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| Url::parse(s).ok())
                .filter(allowed)
                .ok_or(Failure::Redirect)?;
            response = self
                .client
                .get(location)
                .timeout(timeout)
                .send()
                .await
                .map_err(|_| Failure::Network)?;
        }
        let response = success(response)?;
        if response.content_length().is_some_and(|n| n != size) {
            return Err(Failure::Metadata);
        }
        Ok(response)
    }

    pub(super) async fn small(&self, asset: &Asset) -> Result<Vec<u8>, Failure> {
        let response = self
            .asset(asset.id, asset.size, Duration::from_secs(20))
            .await?;
        let data = collect(response, asset.size).await?;
        if data.len() as u64 != asset.size {
            return Err(Failure::Metadata);
        }
        Ok(data)
    }
}

async fn collect(mut response: Response, limit: u64) -> Result<Vec<u8>, Failure> {
    if response.content_length().is_some_and(|n| n > limit) {
        return Err(Failure::Metadata);
    }
    let mut data = vec![];
    while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Network)? {
        if (data.len() + chunk.len()) as u64 > limit {
            return Err(Failure::Metadata);
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}
