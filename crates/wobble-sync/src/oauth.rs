//! Public-client PKCE. No client secret, remote redirect, or configurable listener host.
use crate::{Error, Result};
use base64::{prelude::BASE64_URL_SAFE_NO_PAD as B64, Engine};
use sha2::{Digest, Sha256};
use std::{net::Ipv4Addr, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{timeout, timeout_at, Instant},
};
use url::Url;
use zeroize::Zeroizing;

const AUTHORIZE: &str = "https://www.dropbox.com/oauth2/authorize?";
pub fn validate_browser_url(url: &str) -> Result<()> {
    if !url.starts_with(AUTHORIZE) || url.chars().any(char::is_control) {
        return Err(Error::OAuth);
    }
    Ok(())
}
fn random() -> Result<Zeroizing<String>> {
    let mut b = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut *b).map_err(|_| Error::OAuth)?;
    Ok(Zeroizing::new(B64.encode(*b)))
}
pub struct PendingOAuth {
    socket: TcpListener,
    deadline: Instant,
    state: Zeroizing<String>,
    verifier: Zeroizing<String>,
    redirect: String,
    pub(crate) client_id: String,
}
pub(crate) struct Grant {
    pub verifier: Zeroizing<String>,
    pub code: Zeroizing<String>,
    pub redirect: String,
    pub client_id: String,
}
impl PendingOAuth {
    pub async fn bind(client_id: &str) -> Result<Self> {
        for port in 53682..=53691 {
            if let Ok(socket) = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
                return Ok(Self {
                    socket,
                    deadline: Instant::now() + Duration::from_secs(300),
                    state: random()?,
                    verifier: random()?,
                    redirect: format!("http://127.0.0.1:{port}/callback"),
                    client_id: client_id.to_owned(),
                });
            }
        }
        Err(Error::OAuth)
    }
    pub fn browser_url(&self) -> Result<Zeroizing<String>> {
        let challenge = B64.encode(Sha256::digest(self.verifier.as_bytes()));
        let mut url = Url::parse(AUTHORIZE).map_err(|_| Error::OAuth)?;
        url.query_pairs_mut()
            .append_pair("client_id", &self.client_id)
            .append_pair("response_type", "code")
            .append_pair("token_access_type", "offline")
            .append_pair("redirect_uri", &self.redirect)
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &challenge)
            .append_pair("state", &self.state);
        validate_browser_url(url.as_str())?;
        Ok(Zeroizing::new(url.into()))
    }
    pub(crate) async fn receive(self) -> Result<Grant> {
        timeout_at(self.deadline,async {
            loop{
                let (mut stream,_)=self.socket.accept().await.map_err(|_|Error::OAuth)?;
                let submitted=timeout(Duration::from_secs(2),callback(&mut stream,&self.state)).await;
                let Ok(Some(code))=submitted else{
                    let _=stream.try_write(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
                    continue
                };
                drop(self.socket);
                let _=stream.write_all(b"HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nReturn to Wobble.").await;
                return Ok(Grant{code,verifier:self.verifier,redirect:self.redirect,client_id:self.client_id})
            }
        }).await.map_err(|_|Error::Timeout)?
    }
}
async fn callback(stream: &mut TcpStream, state: &str) -> Option<Zeroizing<String>> {
    let mut buf = Zeroizing::new([0; 8192]);
    let mut n = 0;
    while !buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
        let count = stream.read(&mut buf[n..]).await.ok()?;
        if count == 0 {
            return None;
        }
        n += count;
    }
    let line = std::str::from_utf8(&buf[..n]).ok()?.lines().next()?;
    let args = line
        .strip_prefix("GET /callback?")?
        .strip_suffix(" HTTP/1.1")?;
    let mut code = None;
    let mut valid = false;
    for (k, v) in url::form_urlencoded::parse(args.as_bytes()) {
        match k.as_ref() {
            "code" if code.is_none() && !v.is_empty() => {
                code = Some(Zeroizing::new(v.into_owned()))
            }
            "state" if !valid && blake3::hash(v.as_bytes()) == blake3::hash(state.as_bytes()) => {
                valid = true
            }
            _ => return None,
        }
    }
    if valid {
        code
    } else {
        None
    }
}
