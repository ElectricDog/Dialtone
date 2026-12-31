use crate::{
    Error, Result,
    config::{Config, REDIRECT, SCOPES},
    transport::{Transport, status_error},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use rand::{RngCore, rngs::OsRng};
use reqwest::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::timeout,
};
use url::Url;

#[cfg(windows)]
pub static GUI: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(windows)]
pub fn open_browser(url: &str) -> Result<()> {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let url: Vec<u16> = url.encode_utf16().chain([0]).collect();
    let null = std::ptr::null();
    // Only fixed Spotify destinations constructed by this application are passed here.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            windows_sys::w!("open"),
            url.as_ptr(),
            null,
            null,
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        return Err(Error::Message(
            "Cannot launch a browser. Check the Windows default browser.",
        ));
    }
    Ok(())
}
fn nonce() -> Result<String> {
    let mut buf = [0; 32];
    OsRng
        .try_fill_bytes(&mut buf)
        .map_err(|_| Error::Message("OS randomness unavailable"))?;
    Ok(B64.encode(buf))
}
#[derive(Clone, Copy)]
struct Flow {
    redirect: &'static str,
    bind: &'static str,
    path: &'static str,
    scopes: &'static str,
    title: &'static str,
}
const WEB: Flow = Flow {
    redirect: REDIRECT,
    bind: "127.0.0.1:8888",
    path: "/callback",
    scopes: SCOPES,
    title: "Library",
};
fn callback(flow: Flow, line: &str, state: &str) -> Option<Result<String>> {
    let mut words = line.split_whitespace();
    if words.next()? != "GET" {
        return None;
    }
    let path = words.next()?;
    if path.split_once('?')?.0 != flow.path {
        return None;
    }
    let url = Url::parse(&format!("http://{}{path}", flow.bind)).ok()?;
    let param = |key: &str| {
        url.query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
    };
    if param("state")?.as_str() != state {
        return None;
    }
    Some(
        param("code")
            .filter(|c| !c.is_empty())
            .ok_or(Error::Message(
                "Spotify authorization denied. Restart to try again.",
            )),
    )
}
async fn authorize(id: &str, flow: Flow) -> Result<(String, String)> {
    let listener = if std::env::var("DIALTONE_MANUAL").as_deref() == Ok("1") {
        None
    } else {
        TcpListener::bind(flow.bind).await.ok()
    };
    let verifier = nonce()?;
    let state = nonce()?;
    let mut url = Url::parse("https://accounts.spotify.com/authorize")
        .map_err(|_| Error::Message("Invalid authorization URL"))?;
    url.query_pairs_mut().extend_pairs([
        ("response_type", "code"),
        ("client_id", id),
        ("redirect_uri", flow.redirect),
        ("scope", flow.scopes),
        ("state", &state),
        ("code_challenge_method", "S256"),
        (
            "code_challenge",
            &B64.encode(Sha256::digest(verifier.as_bytes())),
        ),
    ]);
    #[cfg(windows)]
    if GUI.load(std::sync::atomic::Ordering::Relaxed) {
        let listener = listener.ok_or(Error::Message(
            "Close other copies of Dialtone, free port 8888 and unset DIALTONE_MANUAL.",
        ))?;
        open_browser(url.as_str())?;
        let code = timeout(Duration::from_secs(180), listen(listener, &state, flow))
            .await
            .map_err(|_| Error::Message("Browser sign-in timed out. Try again."))??;
        return Ok((code, verifier));
    }
    eprintln!(
        "{} sign-in. Use the same Spotify account. Open this URL on this computer within 3 minutes:\n{url}",
        flow.title
    );
    let Some(listener) = listener else {
        eprintln!(
            "Manual login: paste the entire redirected URL here, even if the browser could not connect."
        );
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        let query = line
            .trim()
            .strip_prefix(flow.redirect)
            .filter(|s| s.starts_with('?'))
            .ok_or(Error::Message("Unexpected redirect address"))?;
        let code = callback(flow, &format!("GET {}{query} HTTP/1.1", flow.path), &state)
            .ok_or(Error::Message("OAuth state mismatch"))??;
        return Ok((code, verifier));
    };
    let code = timeout(Duration::from_secs(180), listen(listener, &state, flow))
        .await
        .map_err(|_| Error::Message("Login timed out. Restart to retry."))??;
    Ok((code, verifier))
}
async fn listen(listener: TcpListener, state: &str, flow: Flow) -> Result<String> {
    loop {
        let (mut socket, _) = listener.accept().await?;
        let mut buf = [0; 8192];
        let read = async {
            let mut n = 0;
            while n < buf.len() {
                let size = socket.read(&mut buf[n..]).await.ok()?;
                if size == 0 {
                    return None;
                }
                n += size;
                if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    return callback(
                        flow,
                        std::str::from_utf8(&buf[..n]).ok()?.lines().next()?,
                        state,
                    );
                }
            }
            None
        };
        let result = timeout(Duration::from_secs(3), read).await.ok().flatten();
        let status = if result.is_some() {
            "200 OK"
        } else {
            "400 Bad Request"
        };
        let headers = format!(
            "HTTP/1.1 {status}\r\nConnection: close\r\nCache-Control: no-store\r\nContent-Type: text/plain\r\n\r\n"
        );
        let _ = socket
            .write_all(format!("{headers}Return to Dialtone for login status.").as_bytes())
            .await;
        if let Some(code) = result {
            return code;
        }
    }
}

#[derive(Deserialize)]
struct Grant {
    access_token: String,
    expires_in: u64,
    refresh_token: Option<String>,
}
// Keep the OAuth token bundle private. Cache only its refresh token.
struct Tokens {
    access_token: String,
    refresh_token: String,
    expires_at: Instant,
}
impl Tokens {
    fn new(access: String, expires: Instant, refresh: String) -> Self {
        Self {
            access_token: access,
            refresh_token: refresh,
            expires_at: expires,
        }
    }
    fn valid(&self, now: Instant) -> bool {
        self.expires_at.saturating_duration_since(now) > Duration::from_secs(60)
    }
    fn merge(g: Grant, old: Option<&Self>, now: Instant) -> Result<Self> {
        let refresh = g
            .refresh_token
            .or_else(|| old.map(|t| t.refresh_token.clone()))
            .filter(|s| !s.is_empty())
            .ok_or(Error::Message("Missing refresh token. Use --login"))?;
        let expires = now
            .checked_add(Duration::from_secs(g.expires_in))
            .ok_or(Error::Message("Invalid token lifetime"))?;
        if g.access_token.is_empty() || g.expires_in == 0 {
            return Err(Error::Message("Invalid Spotify access token"));
        }
        Ok(Self::new(g.access_token, expires, refresh))
    }
}

enum Store {
    Read,
    Write(String),
    Clear,
}
async fn vault(id: String, op: Store) -> Result<Option<String>> {
    tokio::task::spawn_blocking(move || {
        let entry = keyring::Entry::new("dialtone-embedded", &id)?;
        match op {
            Store::Read => match entry.get_password() {
                Ok(v) => return Ok(Some(v)),
                Err(keyring::Error::NoEntry) => {}
                Err(e) => return Err(e.into()),
            },
            Store::Write(v) => entry.set_password(&v)?,
            Store::Clear => match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => {}
                Err(e) => return Err(e.into()),
            },
        }
        Ok(None)
    })
    .await
    .map_err(|_| Error::Message("Credential worker failed"))?
}
pub struct Auth {
    key: String,
    token_url: String,
    id: String,
    persist: bool,
    tokens: Option<Tokens>,
}
impl Auth {
    pub async fn login(
        cfg: &Config,
        client: &Client,
        gate: &mut Transport,
        force: bool,
    ) -> Result<Self> {
        Self::login_as(cfg, client, gate, force, WEB, &cfg.client_id).await
    }
    async fn login_as(
        cfg: &Config,
        client: &Client,
        gate: &mut Transport,
        force: bool,
        flow: Flow,
        id: &str,
    ) -> Result<Self> {
        let mut auth = Self {
            key: format!("studio-16-{}", cfg.client_id),
            token_url: "https://accounts.spotify.com/api/token".into(),
            id: id.to_owned(),
            persist: !cfg.ephemeral,
            tokens: None,
        };
        if auth.persist
            && !force
            && let Some(refresh) = vault(auth.key.clone(), Store::Read).await?
        {
            auth.tokens = Some(Tokens::new(String::new(), Instant::now(), refresh));
            match auth.access(client, gate, false).await {
                Ok(_) => return Ok(auth),
                Err(Error::Revoked) => {}
                Err(e) => return Err(e),
            }
        }
        let (code, verifier) = authorize(&auth.id, flow).await?;
        auth.exchange(
            client,
            gate,
            &[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", flow.redirect),
                ("code_verifier", &verifier),
            ],
        )
        .await?;
        Ok(auth)
    }
    async fn exchange(
        &mut self,
        client: &Client,
        gate: &mut Transport,
        params: &[(&str, &str)],
    ) -> Result<()> {
        let mut form = params.to_vec();
        form.push(("client_id", &self.id));
        let now = Instant::now();
        let r = gate
            .send(false, || client.post(&self.token_url).form(&form))
            .await?;
        if !r.status().is_success() {
            let status = r.status();
            if status.as_u16() == 400
                && r.json::<serde_json::Value>()
                    .await
                    .ok()
                    .and_then(|v| v["error"].as_str().map(|s| s == "invalid_grant"))
                    == Some(true)
            {
                if self.tokens.take().is_some() && self.persist {
                    vault(self.key.clone(), Store::Clear).await?;
                }
                return Err(Error::Revoked);
            }
            return Err(status_error(status));
        }
        let tokens = Tokens::merge(r.json().await?, self.tokens.as_ref(), now)?;
        let changed = self
            .tokens
            .as_ref()
            .is_none_or(|old| old.refresh_token != tokens.refresh_token);
        self.tokens = Some(tokens);
        if self.persist && changed {
            vault(
                self.key.clone(),
                Store::Write(self.current()?.refresh_token.clone()),
            )
            .await?;
        }
        Ok(())
    }
    fn current(&self) -> Result<&Tokens> {
        self.tokens.as_ref().ok_or(Error::Revoked)
    }
    pub(crate) async fn access(
        &mut self,
        client: &Client,
        gate: &mut Transport,
        force: bool,
    ) -> Result<&str> {
        if force || !self.current()?.valid(Instant::now()) {
            let refresh = self.current()?.refresh_token.clone();
            self.exchange(
                client,
                gate,
                &[("grant_type", "refresh_token"), ("refresh_token", &refresh)],
            )
            .await?;
        }
        Ok(&self.current()?.access_token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn grant(refresh: Option<&str>) -> Grant {
        Grant {
            access_token: "new".into(),
            expires_in: 3600,
            refresh_token: refresh.map(str::to_owned),
        }
    }
    #[test]
    fn renews_one_minute_early() -> Result<()> {
        let now = Instant::now();
        let t = Tokens::merge(grant(Some("first")), None, now)?;
        assert!(t.valid(now + Duration::from_secs(3539)));
        assert!(!t.valid(now + Duration::from_secs(3540)));
        Ok(())
    }
    #[test]
    fn rotation_and_omission() -> Result<()> {
        let now = Instant::now();
        let old = Tokens::merge(grant(Some("first")), None, now)?;
        let next = Tokens::merge(grant(None), Some(&old), now)?;
        assert_eq!(next.refresh_token, "first");
        let rotated = Tokens::merge(grant(Some("second")), Some(&next), now)?;
        assert_eq!(rotated.refresh_token, "second");
        assert!(Tokens::merge(grant(None), None, now).is_err());
        Ok(())
    }
    #[test]
    fn rejects_wrong_state_and_paths() {
        assert!(callback(WEB, "GET /callback?code=x&state=b HTTP/1.1", "a").is_none());
        assert!(callback(WEB, "GET /other?state=a&code=x HTTP/1.1", "a").is_none());
        assert!(matches!(
            callback(
                WEB,
                "GET /callback?state=a&error=access_denied HTTP/1.1",
                "a"
            ),
            Some(Err(_))
        ));
        assert!(
            matches!(callback(WEB,"GET /callback?state=a&code=x%2By HTTP/1.1","a"),Some(Ok(v)) if v=="x+y")
        );
    }

    #[tokio::test]
    async fn refresh_exchange_is_cached_and_revocation_clears_session() -> anyhow::Result<()> {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let mut auth = Auth {
            key: "fixture".into(),
            token_url: format!("http://{}/token", listener.local_addr()?),
            id: "fixture".into(),
            persist: false,
            tokens: Some(Tokens::new(
                "expired".into(),
                Instant::now(),
                "first".into(),
            )),
        };
        let server = tokio::spawn(async move {
            for (expected, status, body) in [
                (
                    "first",
                    "200 OK",
                    r#"{"access_token":"fresh","expires_in":3600,"refresh_token":"second"}"#,
                ),
                ("second", "400 Bad Request", r#"{"error":"invalid_grant"}"#),
            ] {
                let (stream, _) = listener.accept().await?;
                let mut reader = BufReader::new(stream);
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    let n = reader.read_line(&mut line).await?;
                    assert!(n > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length: ") {
                        len = value.trim().parse::<usize>()?;
                    }
                }
                let mut data = vec![0; len];
                reader.read_exact(&mut data).await?;
                let form =
                    url::form_urlencoded::parse(&data).collect::<std::collections::HashMap<_, _>>();
                assert_eq!(form["grant_type"], "refresh_token");
                assert_eq!(form["client_id"], "fixture");
                assert_eq!(form["refresh_token"], expected);
                assert!(!form.contains_key("client_secret"));
                reader.get_mut().write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await?;
            }
            Ok::<_, anyhow::Error>(())
        });
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()?;
        let mut gate = Transport::default();
        for _ in 0..2 {
            assert_eq!(auth.access(&client, &mut gate, false).await?, "fresh");
        }
        assert!(matches!(
            auth.access(&client, &mut gate, true).await,
            Err(Error::Revoked)
        ));
        assert!(auth.tokens.is_none());
        server.await??;
        Ok(())
    }
}
