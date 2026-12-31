use crate::{Error, Result};
use reqwest::{RequestBuilder, Response, StatusCode};
use std::time::Duration;
use tokio::time::{Instant, sleep_until};

pub fn delay(attempt: u32, retry: Option<u64>) -> Duration {
    Duration::from_secs((1u64 << attempt.min(5)).max(retry.unwrap_or_default()))
}
pub struct Transport {
    resume: Instant,
}
impl Default for Transport {
    fn default() -> Self {
        Self {
            resume: Instant::now(),
        }
    }
}
impl Transport {
    // A single network actor owns this gate, including across successive operations.
    pub async fn send(
        &mut self,
        safe: bool,
        build: impl Fn() -> RequestBuilder,
    ) -> Result<Response> {
        for attempt in 0..=3 {
            sleep_until(self.resume).await;
            let wait = match build().send().await {
                Ok(r)
                    if r.status() == StatusCode::TOO_MANY_REQUESTS
                        || (safe && r.status().is_server_error()) =>
                {
                    let retry = r
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.parse().ok());
                    let wait = delay(attempt, retry);
                    self.resume = Instant::now()
                        .checked_add(wait)
                        .ok_or(Error::Message("Invalid server retry interval"))?;
                    if attempt == 3 {
                        return Err(status_error(r.status()));
                    }
                    wait
                }
                Ok(r) => return Ok(r),
                Err(e)
                    if attempt < 3
                        && (e.is_connect() || (safe && (e.is_timeout() || e.is_request()))) =>
                {
                    let wait = delay(attempt, None);
                    self.resume = Instant::now() + wait;
                    wait
                }
                Err(e) => return Err(e.into()),
            };
            tracing::warn!(
                attempt,
                seconds = wait.as_secs(),
                "retrying Spotify request"
            );
        }
        Err(Error::Message("Retry limit reached"))
    }
}
/// Finishes a command that has no body. Spotify answers 411 unless its zero length is stated.
pub fn empty(b: RequestBuilder) -> RequestBuilder {
    b.header(reqwest::header::CONTENT_LENGTH, "0").body("")
}
pub fn status_error(s: StatusCode) -> Error {
    Error::Http(
        s,
        match s.as_u16() {
            401 => "Restart with --login to grant access.",
            403 => "Check Premium, scopes, app access and device restrictions.",
            404 => "Check the resource or activate a Connect device.",
            411 => "Spotify refused this command. Update Dialtone and try again.",
            429 => "Rate limited. Waiting before the next request.",
            _ => "Check connectivity and Spotify service status.",
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    #[test]
    fn retry_after_is_a_floor() {
        assert_eq!(delay(0, None).as_secs(), 1);
        assert_eq!(delay(2, Some(1)).as_secs(), 4);
        assert_eq!(delay(2, Some(45)).as_secs(), 45);
        assert_eq!(delay(99, None).as_secs(), 32);
    }
    #[tokio::test]
    async fn empty_commands_state_their_length() -> anyhow::Result<()> {
        use reqwest::Method;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move {
            let mut lengths = vec![];
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().await?;
                let mut buf = Vec::new();
                while !buf.ends_with(b"\r\n\r\n") {
                    buf.push(stream.read_u8().await?);
                }
                let head = String::from_utf8_lossy(&buf).to_lowercase();
                lengths.push(head.matches("\r\ncontent-length: 0\r\n").count());
                stream
                    .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                    .await?;
            }
            Ok::<_, std::io::Error>(lengths)
        });
        let client = reqwest::Client::builder().no_proxy().build()?;
        for method in [Method::PUT, Method::POST, Method::DELETE] {
            empty(client.request(method, format!("http://{addr}/v1/me/library")))
                .send()
                .await?;
        }
        assert_eq!(server.await??, [1, 1, 1]);
        Ok(())
    }
    #[tokio::test]
    async fn retries_limited_request_then_returns_success() -> anyhow::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move {
            for status in ["429 Too Many Requests", "204 No Content"] {
                let (mut stream, _) = listener.accept().await?;
                let mut buf = Vec::new();
                while !buf.ends_with(b"\r\n\r\n") {
                    buf.push(stream.read_u8().await?);
                }
                stream.write_all(format!("HTTP/1.1 {status}\r\nRetry-After: 1\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").as_bytes()).await?;
            }
            Ok::<_, std::io::Error>(())
        });
        let client = reqwest::Client::builder().no_proxy().build()?;
        let start = Instant::now();
        let r = Transport::default()
            .send(true, || client.get(format!("http://{addr}")))
            .await?;
        assert_eq!(r.status(), 204);
        assert!(start.elapsed() >= Duration::from_secs(1));
        server.await??;
        Ok(())
    }
}
