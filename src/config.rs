use crate::{Error, Result};

use std::env;

pub const REDIRECT: &str = "http://127.0.0.1:8888/callback";
pub const SCOPES: &str = "playlist-modify-private playlist-modify-public user-modify-playback-state user-top-read user-read-recently-played user-library-modify user-library-read playlist-read-private playlist-read-collaborative user-read-playback-state user-read-currently-playing";
pub struct Config {
    pub client_id: String,

    pub ephemeral: bool,
}
impl Config {
    pub fn load() -> Result<Self> {
        let client_id = env::var("SPOTIFY_CLIENT_ID").unwrap_or_default();
        Self::from_id(client_id)
    }
    pub fn from_id(client_id: String) -> Result<Self> {
        if client_id.is_empty() || !client_id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(Error::Message(
                "Set SPOTIFY_CLIENT_ID to your Dashboard client ID",
            ));
        }
        Ok(Self {
            client_id,
            ephemeral: env::var("DIALTONE_MEMORY").as_deref() == Ok("1"),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Audio {
    pub exclusive: bool,
    pub normal: u8,
    pub volume: u8,
}
impl Default for Audio {
    fn default() -> Self {
        Self {
            exclusive: false,
            normal: 0,
            volume: 40,
        }
    }
}
impl Audio {
    pub const MODES: [&'static str; 5] = ["auto", "off", "quiet", "normal", "loud"];
    pub fn mode(self) -> &'static str {
        Self::MODES
            .get(self.normal as usize)
            .copied()
            .unwrap_or("auto")
    }
    pub fn read(path: &std::path::Path) -> Self {
        let mut settings: Self = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if settings.volume > 100 {
            settings.volume = 40
        }
        if settings.normal >= 5 {
            settings.normal = 0
        }
        settings
    }
    pub fn args(self) -> Vec<String> {
        let mut args = vec![
            "--volume-normalization".into(),
            self.mode().into(),
            "--initial-volume".into(),
            self.volume.min(100).to_string(),
        ];
        if self.exclusive {
            args.push("--exclusive".into());
        }
        args
    }
}
#[test]
fn audio_settings() {
    let audio = Audio::default();
    assert_eq!(
        audio.args(),
        ["--volume-normalization", "auto", "--initial-volume", "40"]
    );
    let audio = Audio {
        normal: 3,
        volume: 25,
        exclusive: true,
    };
    assert_eq!(
        audio.args(),
        [
            "--volume-normalization",
            "normal",
            "--initial-volume",
            "25",
            "--exclusive"
        ]
    );
}
