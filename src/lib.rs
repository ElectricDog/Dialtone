pub mod api;
pub mod auth;
pub mod config;
pub mod player;
mod transport;
pub mod update;

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Message(&'static str),
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("Keyring unavailable. Unlock it or set DIALTONE_MEMORY=1: {0}")]
    Storage(#[from] keyring::Error),
    #[error("HTTP transport: {0}")]
    Network(reqwest::Error),
    #[error("Spotify HTTP 400. {0}")]
    BadQuery(String),
    #[error("Spotify HTTP {0}. {1}")]
    Http(reqwest::StatusCode, &'static str),
    #[error("Authorization expired or revoked. Restart to sign in again.")]
    Revoked,
    #[error("Unexpected API data: {0}")]
    Decode(#[from] serde_json::Error),
}
impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        Self::Network(e.without_url())
    }
}
pub mod art;
pub mod music;
