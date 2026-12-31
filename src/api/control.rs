use super::*;
use reqwest::Method;
use serde_json::{Value, json};
#[derive(Clone, Deserialize)]
pub struct Device {
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub is_restricted: bool,
    #[serde(default)]
    pub is_active: bool,
}
#[derive(Deserialize)]
struct Devices {
    devices: Vec<Device>,
}
pub enum Command {
    Devices,
    Transfer(Device),
    Poll(String),
    Create(String),
    Rename(Detail, String),
    Append(String, String),
    Remove(Detail, String),
    Play(String, String),
    Control(String, String),
    Order(Option<String>, String, Vec<String>),
    Queue,
}
pub enum Event {
    Devices(Vec<Device>),
    Transferred(Device),
    State(String, Box<crate::player::Now>),
    Changed(Detail),
    Notice(&'static str),
    Queue(Vec<Item>),
    Sent,
}
pub type Task = (Command, tokio::sync::oneshot::Sender<Result<Event>>);
impl Device {
    pub fn available(&self) -> bool {
        !self.is_restricted && self.id.as_ref().is_some_and(|id| !id.trim().is_empty())
    }
}
fn id(uri: &str) -> Result<&str> {
    uri.strip_prefix("spotify:playlist:")
        .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric()))
        .ok_or(Error::Message("Invalid playlist"))
}
fn playback(uri: &str) -> Value {
    if uri.starts_with("spotify:track:") {
        json!({"uris":[uri]})
    } else {
        json!({"context_uri":uri})
    }
}
impl Api {
    async fn change(
        &mut self,
        method: Method,
        path: &str,
        device: Option<&str>,
        body: Value,
    ) -> Result<Value> {
        for force in [false, true] {
            let token = self
                .auth
                .access(&self.client, &mut self.gate, force)
                .await?;
            let response = self
                .gate
                .send(false, || {
                    let mut b = self
                        .client
                        .request(method.clone(), format!("https://api.spotify.com/v1/{path}"))
                        .bearer_auth(token);
                    if let Some(dev) = device {
                        b = b.query(&[("device_id", dev)])
                    }
                    if body.is_null() {
                        b.header(reqwest::header::CONTENT_LENGTH, "0").body("")
                    } else {
                        b.json(&body)
                    }
                })
                .await?;
            if response.status() == StatusCode::UNAUTHORIZED && !force {
                continue;
            }
            if response.status() == StatusCode::FORBIDDEN {
                return Err(Error::Message(
                    "Spotify denied this action. Check playlist ownership, device access and app permissions.",
                ));
            }
            if !response.status().is_success() {
                return Err(status_error(response.status()));
            }
            let bytes = response.bytes().await?;
            return if bytes.is_empty() {
                Ok(Value::Null)
            } else {
                Ok(serde_json::from_slice(&bytes)?)
            };
        }
        Err(Error::Revoked)
    }
    pub(super) async fn control(&mut self, msg: Command) -> Result<Event> {
        use Command::*;
        match msg {
            Devices => Ok(Event::Devices(
                self.get::<self::Devices>("me/player/devices", &[])
                    .await?
                    .devices,
            )),
            Transfer(d) => {
                let key =
                    d.id.as_deref()
                        .ok_or(Error::Message("Device unavailable"))?;
                self.change(Method::PUT, "me/player", None, json!({"device_ids":[key]}))
                    .await?;
                Ok(Event::Transferred(d))
            }
            Poll(key) => {
                let v = self.get::<Value>("me/player", &[]).await?;
                Ok(Event::State(
                    key.clone(),
                    Box::new(crate::player::Now::web(&v, &key)?),
                ))
            }
            Create(name) => {
                let v = self
                    .change(
                        Method::POST,
                        "me/playlists",
                        None,
                        json!({"name":name,"public":false}),
                    )
                    .await?;
                let item: Item = serde_json::from_value(v)?;
                id(&item.uri)?;
                Ok(Event::Changed(item.detail()))
            }
            Rename(mut d, name) => {
                self.change(
                    Method::PUT,
                    &format!("playlists/{}", id(&d.uri)?),
                    None,
                    json!({"name":name}),
                )
                .await?;
                d.name = name;
                Ok(Event::Changed(d))
            }
            Append(list, track) => {
                self.change(
                    Method::POST,
                    &format!("playlists/{}/items", id(&list)?),
                    None,
                    json!({"uris":[track]}),
                )
                .await?;
                Ok(Event::Notice("Track added to playlist"))
            }
            Remove(d, uri) => {
                self.change(
                    Method::DELETE,
                    &format!("playlists/{}/items", id(&d.uri)?),
                    None,
                    json!({"items":[{"uri":uri}]}),
                )
                .await?;
                Ok(Event::Changed(d))
            }
            Queue => Ok(Event::Queue(
                self.get::<super::Queue>("me/player/queue", &[])
                    .await?
                    .queue
                    .into_iter()
                    .flatten()
                    .take(50)
                    .collect(),
            )),
            Play(key, uri) => {
                self.change(Method::PUT, "me/player/play", Some(&key), playback(&uri))
                    .await?;
                Ok(Event::Sent)
            }
            Control(key, path) => {
                let method =
                    if path.starts_with("queue?") || matches!(path.as_str(), "next" | "previous") {
                        Method::POST
                    } else {
                        Method::PUT
                    };
                self.change(
                    method,
                    &format!("me/player/{path}"),
                    Some(&key),
                    Value::Null,
                )
                .await?;
                Ok(Event::Sent)
            }
            Order(key, name, uris) => {
                if uris.is_empty() {
                    return Err(Error::Message("Add a song first"));
                }
                let current = self.get::<Value>("me/player", &[]).await?;
                let active = current["device"]["id"]
                    .as_str()
                    .ok_or(Error::Message("No active device"))?;
                if key.as_deref().map_or(
                    current["device"]["name"].as_str() != Some(name.as_str()),
                    |k| k != active,
                ) {
                    return Err(Error::Message("Device changed. Select your output first."));
                }
                if current["shuffle_state"] == true {
                    return Err(Error::Message("Turn shuffle off before playing this order"));
                }
                self.change(
                    Method::PUT,
                    "me/player/play",
                    Some(active),
                    json!({"uris":uris}),
                )
                .await?;
                Ok(Event::Notice("Started your custom order"))
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restricted_or_missing_connect_id() -> Result<()> {
        let devices: Devices = serde_json::from_value(
            json!({"devices":[{"name":"Missing","id":null},{"name":"TV","id":"d","is_restricted":true},{"name":"Office","id":"ok"}]}),
        )?;
        assert_eq!(devices.devices.iter().filter(|d| d.available()).count(), 1);
        Ok(())
    }
    #[test]
    fn playlist_ids() {
        assert_eq!(id("spotify:playlist:xyz").ok(), Some("xyz"));
        assert!(id("spotify:playlist:a/path").is_err());
        assert!(id("spotify:track:a").is_err())
    }
    #[test]
    fn track_vs_collection() {
        assert!(playback("spotify:track:t")["uris"].is_array());
        assert_eq!(
            playback("spotify:album:x")["context_uri"],
            "spotify:album:x"
        )
    }
}
