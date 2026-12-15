use super::*;
use reqwest::{header, Client, Response};
use serde::Deserialize;
use std::{sync::Arc, time::Duration};
use tokio::{sync::Mutex, time::sleep};
use zeroize::Zeroizing;

#[derive(Clone)]
pub(super) struct Api {
    client: Client,
    bases: [String; 3],
    pub client_id: String,
    access: Arc<Mutex<Option<Zeroizing<String>>>>,
}

fn secret<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Zeroizing<String>, D::Error> {
    String::deserialize(d).map(Zeroizing::new)
}
#[derive(Deserialize)]
pub(super) struct Tokens {
    #[serde(deserialize_with = "secret")]
    pub access_token: Zeroizing<String>,
    #[serde(default, deserialize_with = "secret")]
    pub refresh_token: Zeroizing<String>,
    pub account_id: Option<String>,
}

const API: &str = "https://api.dropboxapi.com";
const CONTENT: &str = "https://content.dropboxapi.com";
const NOTIFY: &str = "https://notify.dropboxapi.com";
pub(super) const RPC_CAP: usize = 4 * 1024 * 1024;
const WATCH: &str = "files/list_folder/longpoll";

fn request_timeout(method: &str) -> Duration {
    // Dropbox can add up to 90 seconds of jitter to the 30 second watch.
    Duration::from_secs(if method == WATCH { 150 } else { 90 })
}

/// Follow only the discriminant and matching union payload, never error_summary.
pub(super) fn tagged_error(mut value: &Value) -> Error {
    while let Some(tag) = value[".tag"].as_str() {
        match tag {
            "member_error" if value[tag][".tag"] == "not_a_member" => return Error::NotMember,
            "folder_owner" => return Error::FolderOwner,
            "no_permission" => return Error::AccessDenied,
            "email_unverified" => return Error::UnverifiedEmail,
            "reset" => return Error::Reset,
            "not_found" | "invalid_root" => return Error::NotFound,
            "conflict" | "already_mounted" => return Error::AlreadyExists,
            "too_many_write_operations" => return Error::RateLimited,
            _ => value = &value[tag],
        }
    }
    Error::Protocol
}

impl Api {
    pub fn production(client_id: &str) -> Result<Self> {
        let client = Client::builder()
            .tls_backend_rustls()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(90))
            .build()?;
        Ok(Self {
            client,
            bases: [API.into(), CONTENT.into(), NOTIFY.into()],
            client_id: client_id.into(),
            access: Arc::default(),
        })
    }
    #[cfg(feature = "test-fixtures")]
    pub fn fixture(port: u16) -> Result<Self> {
        let mut api = Self::production("fixture")?;
        api.bases = std::array::from_fn(|_| format!("http://127.0.0.1:{port}"));
        api.client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(90))
            .build()?;
        Ok(api)
    }
    pub async fn exchange(&self, pairs: &[(&str, &str)]) -> Result<Tokens> {
        let body = Zeroizing::new(
            url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(pairs.iter().copied())
                .finish(),
        );
        let response = self
            .client
            .post(format!("{}/oauth2/token", self.bases[0]))
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(bytes::Bytes::from_owner(body))
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(Error::OAuth);
        }
        let raw = Zeroizing::new(read_limited(response, 65536).await?);
        serde_json::from_slice(&raw).map_err(|_| Error::OAuth)
    }
    pub async fn set_access(&self, token: Zeroizing<String>) {
        *self.access.lock().await = Some(token);
    }
    async fn bearer<H: Host>(&self, host: &H) -> Result<Zeroizing<String>> {
        let mut access = self.access.lock().await;
        if access.is_none() {
            let account = host
                .with_db(|db| load_dropbox_account(db.conn()))?
                .ok_or(Error::MissingAccount)?;
            let tokens = self
                .exchange(&[
                    ("grant_type", "refresh_token"),
                    ("refresh_token", &account.refresh_token),
                    ("client_id", &self.client_id),
                ])
                .await?;
            *access = Some(tokens.access_token);
        }
        access.clone().ok_or(Error::OAuth)
    }

    pub async fn call<H: Host>(
        &self,
        host: &H,
        method: &'static str,
        folder: Option<&str>,
        arg: Value,
        upload: Option<&[u8]>,
        cap: usize,
    ) -> Result<Vec<u8>> {
        let content = matches!(method, "files/download" | "files/upload");
        let base = &self.bases[if content {
            1
        } else if method == WATCH {
            2
        } else {
            0
        }];
        let mut refreshed = false;
        for attempt in 0..=4 {
            let mut req = self
                .client
                .post(format!("{base}/2/{method}"))
                .timeout(request_timeout(method));
            if method != WATCH {
                let token = self.bearer(host).await?;
                req = req.bearer_auth(token.as_str());
            }
            if let Some(ns) = folder {
                req = req.header(
                    "Dropbox-API-Path-Root",
                    json!({".tag":"namespace_id","namespace_id":ns}).to_string(),
                );
            }
            if content {
                req = req.header("Dropbox-API-Arg", arg.to_string());
                if let Some(bytes) = upload {
                    req = req
                        .header(header::CONTENT_TYPE, "application/octet-stream")
                        .body(bytes.to_vec());
                }
            } else {
                req = req.json(&arg);
            }
            let resp = req.send().await?;
            let status = resp.status().as_u16();
            if (200..300).contains(&status) {
                return read_limited(resp, cap).await;
            }
            if status == 401 && !refreshed && method != WATCH {
                *self.access.lock().await = None;
                refreshed = true;
                continue;
            }
            let delay = resp
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|h| h.to_str().ok()?.parse::<u64>().ok())
                .unwrap_or_default();
            let raw = Zeroizing::new(read_limited(resp, 65536).await?);
            let detail = serde_json::from_slice::<Value>(&raw).unwrap_or_default();
            let error = tagged_error(&detail["error"]);
            if status == 429 || error == Error::RateLimited {
                if attempt == 4 {
                    return Err(Error::RateLimited);
                }
                let mut jitter = [0];
                let _ = getrandom::fill(&mut jitter);
                sleep(
                    Duration::from_secs(delay)
                        .max(Duration::from_millis((250 << attempt) + jitter[0] as u64)),
                )
                .await;
                continue;
            }
            return Err(if status == 401 { Error::OAuth } else { error });
        }
        Err(Error::RateLimited)
    }
}
async fn read_limited(mut response: Response, cap: usize) -> Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|len| len > cap as u64)
    {
        return Err(Error::TooLarge);
    }
    let mut raw = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if raw.len() + chunk.len() > cap {
            return Err(Error::TooLarge);
        }
        raw.extend_from_slice(&chunk);
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn longpoll_timeout_covers_jitter() {
        assert_eq!(request_timeout(WATCH), Duration::from_secs(150));
        assert_eq!(
            request_timeout("files/list_folder"),
            Duration::from_secs(90)
        );
        assert_eq!(
            tagged_error(&json!({".tag":"other","message":"member_error/not_a_member"})),
            Error::Protocol
        );
        assert_eq!(
            tagged_error(&json!({".tag":"not_a_member"})),
            Error::Protocol
        );
    }
}
