pub mod control;
use crate::{
    Error, Result,
    auth::Auth,
    config::Config,
    transport::{Transport, status_error},
};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, de::DeserializeOwned};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Tracks,
    Artists,
    Albums,
    Playlists,
}
impl Kind {
    pub const ALL: [Kind; 4] = [Self::Tracks, Self::Artists, Self::Albums, Self::Playlists];
    pub fn label(self) -> &'static str {
        match self {
            Self::Tracks => "Songs",
            Self::Artists => "Artists",
            Self::Albums => "Albums",
            Self::Playlists => "Playlists",
        }
    }
    fn param(self) -> &'static str {
        match self {
            Self::Tracks => "track",
            Self::Artists => "artist",
            Self::Albums => "album",
            Self::Playlists => "playlist",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detail {
    pub name: String,
    pub uri: String,
    pub image: Option<String>,
}
impl Detail {
    pub fn new(name: &str, uri: &str, image: Option<&str>) -> Self {
        Self {
            name: name.into(),
            uri: uri.into(),
            image: image.map(str::to_owned),
        }
    }
    pub fn link(&self) -> Result<String> {
        let kind = match self.uri.split(':').nth(1) {
            Some(k @ ("artist" | "album" | "playlist")) => k,
            _ => return Err(Error::Message("Unsupported Spotify link")),
        };
        Ok(format!("https://open.spotify.com/{kind}/{}", self.id()?))
    }
    fn id(&self) -> Result<&str> {
        self.uri
            .rsplit(':')
            .next()
            .filter(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric()))
            .ok_or(Error::Message("Invalid Spotify identifier"))
    }
    pub fn is_artist(&self) -> bool {
        self.uri.starts_with("spotify:artist:")
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtistTab {
    Releases,
    Songs,
    Featured,
    Playlists,
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    Home,
    Discover,
    Mixes,
    Rediscover,
    RecentAlbums,
    RecentLists,
    Likes,
    TopArtists,
    TopSongs,
    Recent,
    Albums,
    Playlists,
    Queue,
    Search(String, Kind),
    Open(Detail, ArtistTab),
}
impl View {
    pub fn name(&self) -> String {
        match self {
            Self::Home => "Home".into(),
            Self::Discover | Self::Mixes | Self::Rediscover => "Made for you".into(),
            Self::RecentAlbums | Self::RecentLists => "Recently played".into(),
            Self::Likes => "Liked songs".into(),
            Self::TopArtists => "Top artists".into(),
            Self::TopSongs => "Top songs".into(),
            Self::Recent => "Recently played".into(),
            Self::Albums => "Albums".into(),
            Self::Playlists => "Playlists".into(),
            Self::Queue => "Connect queue".into(),
            Self::Search(q, _) => format!("“{q}”"),
            Self::Open(d, _) => d.name.clone(),
        }
    }
    pub fn grid(&self) -> bool {
        matches!(
            self,
            Self::Home
                | Self::Discover
                | Self::Mixes
                | Self::RecentAlbums
                | Self::RecentLists
                | Self::Playlists
                | Self::TopArtists
                | Self::Albums
                | Self::Search(_, Kind::Artists | Kind::Albums | Kind::Playlists)
        ) || matches!(self,Self::Open(d,t) if d.is_artist() && *t!=ArtistTab::Songs)
    }
    pub fn size(&self) -> usize {
        // Personal API caps both search and artist releases at ten results.
        // The desktop also uses this value for page offsets.
        if *self == Self::RecentLists {
            return 6;
        }
        if matches!(self, Self::Search(..)) || matches!(self,Self::Open(d,_) if d.is_artist()) {
            10
        } else {
            20
        }
    }
}
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Request {
    pub view: View,
    pub offset: usize,
}
#[derive(Clone, Deserialize)]
pub struct Artist {
    name: String,
    uri: Option<String>,
}
#[derive(Clone, Deserialize)]
pub struct Image {
    width: Option<u32>,
    url: String,
}
#[derive(Clone, Deserialize)]
pub struct Album {
    uri: Option<String>,
    #[serde(default)]
    images: Option<Vec<Image>>,
    name: String,
}
#[derive(Clone, Deserialize)]
pub struct Item {
    #[serde(default, deserialize_with = "nullable")]
    pub name: String,
    #[serde(default, deserialize_with = "nullable")]
    pub uri: String,
    #[serde(default)]
    artists: Vec<Artist>,
    images: Option<Vec<Image>>,
    album: Option<Album>,
    pub duration_ms: Option<u32>,
    pub release_date: Option<String>,
    owner: Option<Owner>,
}
#[derive(Clone, Deserialize)]
struct Owner {
    display_name: Option<String>,
}
fn nullable<'de, D: serde::Deserializer<'de>>(de: D) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(de)?.unwrap_or_default())
}
impl Item {
    pub fn album_detail(&self) -> Option<Detail> {
        let album = self.album.as_ref()?;
        Some(Detail::new(
            &album.name,
            album.uri.as_deref()?,
            self.cover(),
        ))
    }
    pub fn credits(&self) -> Vec<Detail> {
        self.artists
            .iter()
            .filter_map(|a| Some(Detail::new(&a.name, a.uri.as_deref()?, None)))
            .collect()
    }
    pub fn artist_detail(&self) -> Option<Detail> {
        let a = self.artists.first()?;
        Some(Detail::new(&a.name, a.uri.as_deref()?, None))
    }
    pub fn detail(&self) -> Detail {
        Detail::new(&self.name, &self.uri, self.cover())
    }
    pub fn caption(&self) -> String {
        if self.uri.starts_with("spotify:artist:") {
            return "Artist".into();
        }
        if self.uri.starts_with("spotify:playlist:") {
            return self
                .owner
                .as_ref()
                .and_then(|s| s.display_name.clone())
                .unwrap_or_else(|| "Playlist".into());
        }
        let mut a = self.artist();
        if let Some(year) = self.release_date.as_deref().and_then(|v| v.get(..4)) {
            a = format!("{year}  ·  {a}")
        }
        a
    }
    pub fn artist(&self) -> String {
        self.artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
    pub fn cover(&self) -> Option<&str> {
        let images = self
            .images
            .as_ref()
            .filter(|v| !v.is_empty())
            .or_else(|| self.album.as_ref()?.images.as_ref())?;
        images
            .iter()
            .filter(|i| i.width.is_some_and(|w| w >= 160))
            .min_by_key(|i| i.width)
            .or_else(|| images.first())
            .map(|i| i.url.as_str())
    }
    pub fn album(&self) -> &str {
        self.album.as_ref().map_or("", |a| &a.name)
    }
}
#[derive(Deserialize)]
struct Saved {
    context: Option<Context>,
    #[serde(alias = "album", alias = "item")]
    track: Option<Item>,
}
#[derive(Deserialize)]
struct Context {
    uri: Option<String>,
}
#[derive(Deserialize)]
struct Page<T> {
    items: Vec<Option<T>>,
    next: Option<String>,
}
#[derive(Deserialize)]
struct Search {
    tracks: Option<Page<Item>>,
    artists: Option<Page<Item>>,
    albums: Option<Page<Item>>,
    playlists: Option<Page<Item>>,
}
#[derive(Deserialize)]
struct Queue {
    queue: Vec<Option<Item>>,
}
#[derive(Default)]
pub struct Listing {
    pub sections: [usize; 3],
    pub portrait: Option<String>,
    pub rows: Vec<Item>,
    pub more: bool,
}
impl From<Page<Item>> for Listing {
    fn from(p: Page<Item>) -> Self {
        Self {
            sections: [0; 3],
            portrait: None,
            rows: p.items.into_iter().flatten().collect(),
            more: p.next.is_some(),
        }
    }
}
pub struct Api {
    client: Client,
    auth: Auth,
    gate: Transport,
    recent_page: Option<(std::time::Instant, History)>,
    rankings: std::collections::HashMap<(String, String), (std::time::Instant, Vec<Item>)>,
    portraits: std::collections::VecDeque<(String, String)>,
}
fn spotify_reason(bytes: &[u8]) -> String {
    let payload = serde_json::from_slice::<serde_json::Value>(bytes).unwrap_or_default();
    payload["error"]["message"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Spotify rejected this request. Try another search or page.")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(180)
        .collect()
}
#[derive(Clone)]
struct History {
    tracks: Vec<Item>,
    albums: Vec<Item>,
    playlists: Vec<String>,
}
fn history(p: Page<Saved>) -> History {
    let mut tracks = vec![];
    let mut playlists = vec![];
    for entry in p.items.into_iter().flatten() {
        if let Some(uri) = entry.context.and_then(|c| c.uri)
            && uri.starts_with("spotify:playlist:")
            && !playlists.contains(&uri)
        {
            playlists.push(uri)
        }
        if let Some(t) = entry.track
            && t.uri.starts_with("spotify:track:")
        {
            tracks.push(t)
        }
    }
    History {
        albums: albums(&tracks),
        tracks,
        playlists,
    }
}
fn albums(tracks: &[Item]) -> Vec<Item> {
    let mut rows = vec![];
    for track in tracks {
        if let Some(a) = &track.album
            && let Some(uri) = &a.uri
            && uri.starts_with("spotify:album:")
            && !rows.iter().any(|i: &Item| i.uri == *uri)
        {
            rows.push(Item {
                name: a.name.clone(),
                uri: uri.clone(),
                artists: track.artists.clone(),
                images: a.images.clone(),
                album: None,
                duration_ms: None,
                release_date: None,
                owner: None,
            });
        }
    }
    rows
}
impl Api {
    pub async fn login(cfg: &Config, force: bool) -> Result<Self> {
        let client = Self::http_client()?;
        let mut gate = Transport::default();
        let auth = Auth::login(cfg, &client, &mut gate, force).await?;
        Ok(Self::authenticated(client, gate, auth))
    }

    pub async fn restore(cfg: &Config) -> Result<Option<Self>> {
        let client = Self::http_client()?;
        let mut gate = Transport::default();
        let auth = Auth::restore(cfg, &client, &mut gate).await?;
        Ok(auth.map(|auth| Self::authenticated(client, gate, auth)))
    }

    fn http_client() -> Result<Client> {
        Ok(Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()?)
    }

    fn authenticated(client: Client, gate: Transport, auth: Auth) -> Self {
        Self {
            client,
            auth,
            gate,
            recent_page: None,
            rankings: Default::default(),
            portraits: Default::default(),
        }
    }
    async fn get<T: DeserializeOwned>(&mut self, path: &str, q: &[(&str, &str)]) -> Result<T> {
        for force in [false, true] {
            let token = self
                .auth
                .access(&self.client, &mut self.gate, force)
                .await?;
            let r = self
                .gate
                .send(true, || {
                    self.client
                        .get(format!("https://api.spotify.com/v1/{path}"))
                        .bearer_auth(token)
                        .query(q)
                })
                .await?;
            if r.status() == StatusCode::UNAUTHORIZED && !force {
                continue;
            }
            if r.status() == StatusCode::NO_CONTENT {
                return Err(Error::Message(
                    "No active playback. Start a track and refresh.",
                ));
            }
            if r.status() == StatusCode::BAD_REQUEST {
                let reason = spotify_reason(&r.bytes().await?);
                return Err(Error::BadQuery(reason));
            }
            if !r.status().is_success() {
                return Err(status_error(r.status()));
            }
            return Ok(serde_json::from_slice(&r.bytes().await?)?);
        }
        Err(Error::Revoked)
    }
    async fn recent(&mut self) -> Result<History> {
        if let Some((time, h)) = &self.recent_page
            && time.elapsed() < Duration::from_secs(30)
        {
            return Ok(h.clone());
        }
        let p = self
            .get::<Page<Saved>>("me/player/recently-played", &[("limit", "50")])
            .await?;
        let page = history(p);
        self.recent_page = Some((std::time::Instant::now(), page.clone()));
        Ok(page)
    }
    async fn top(&mut self, kind: &str, period: &str) -> Result<Vec<Item>> {
        let key = (kind.to_owned(), period.to_owned());
        if let Some((time, items)) = self.rankings.get(&key)
            && time.elapsed() < Duration::from_secs(120)
        {
            return Ok(items.clone());
        }
        let page = self
            .get::<Page<Item>>(
                &format!("me/top/{kind}"),
                &[("limit", "20"), ("time_range", period)],
            )
            .await?;
        let items: Vec<_> = page.items.into_iter().flatten().collect();
        self.rankings
            .insert(key, (std::time::Instant::now(), items.clone()));
        Ok(items)
    }
    async fn artist_playlists(&mut self, d: &Detail) -> Result<Listing> {
        let mut rows = vec![];
        for term in [format!("This Is {}", d.name), format!("{} Radio", d.name)] {
            let result = self
                .get::<Search>(
                    "search",
                    &[("type", "playlist"), ("q", &term), ("limit", "10")],
                )
                .await;
            let page = match result {
                Ok(r) => r.playlists,
                Err(e) if rows.is_empty() => return Err(e),
                Err(_) => break,
            };
            if let Some(page) = page {
                for p in page.items.into_iter().flatten() {
                    if p.name.to_lowercase().contains(&d.name.to_lowercase())
                        && !rows.iter().any(|i: &Item| i.uri == p.uri)
                    {
                        rows.push(p)
                    }
                }
            }
        }
        rows.sort_by_key(|i| {
            (
                !i.owner
                    .as_ref()
                    .and_then(|o| o.display_name.as_ref())
                    .is_some_and(|v| v.eq_ignore_ascii_case("spotify")),
                !i.name.eq_ignore_ascii_case(&format!("This Is {}", d.name))
                    && !i.name.eq_ignore_ascii_case(&format!("{} Radio", d.name)),
            )
        });
        Ok(Listing {
            rows,
            ..Default::default()
        })
    }
    async fn browse(&mut self, req: &Request) -> Result<Listing> {
        let offset = req.offset.to_string();
        let limit = req.view.size().to_string();
        let mut q = vec![("offset", offset.as_str()), ("limit", limit.as_str())];
        let mut listing = match &req.view {
            View::Home | View::Discover | View::Rediscover => {
                let h = self.recent().await?;
                let top = self.top("tracks", "long_term").await;
                let tracks = match top {
                    Ok(t) => t,
                    Err(_) if req.view == View::Home => vec![],
                    Err(e) => return Err(e),
                };
                let old: Vec<_> = tracks
                    .into_iter()
                    .filter(|t| !h.tracks.iter().any(|r| r.uri == t.uri))
                    .collect();
                if req.view == View::Rediscover {
                    Listing {
                        rows: old,
                        ..Default::default()
                    }
                } else {
                    let mut picks = albums(&old);
                    picks.retain(|i| !h.albums.iter().any(|a| a.uri == i.uri));
                    if req.view == View::Discover {
                        let artists = self.top("artists", "short_term").await?;
                        for a in artists.iter().take(3) {
                            let detail = a.detail();
                            let path = format!("artists/{}/albums", detail.id()?);
                            let Ok(page) = self
                                .get::<Page<Item>>(
                                    &path,
                                    &[("limit", "5"), ("include_groups", "album,single")],
                                )
                                .await
                            else {
                                break;
                            };
                            for album in page.items.into_iter().flatten().rev() {
                                if !h.albums.iter().chain(&picks).any(|i| i.uri == album.uri) {
                                    picks.insert(0, album);
                                }
                            }
                        }
                        Listing {
                            rows: picks,
                            ..Default::default()
                        }
                    } else {
                        let artists = self.top("artists", "medium_term").await.unwrap_or_default();
                        let mut home = Listing::default();
                        for (index, group) in [h.albums, picks, artists].into_iter().enumerate() {
                            home.rows.extend(
                                group
                                    .into_iter()
                                    .filter(|it| {
                                        it.uri.starts_with("spotify:")
                                            && !it.uri.starts_with("spotify:local:")
                                    })
                                    .take(20),
                            );
                            home.sections[index] = home.rows.len();
                        }
                        home
                    }
                }
            }
            View::RecentAlbums => Listing {
                rows: self.recent().await?.albums,
                ..Default::default()
            },
            View::RecentLists => {
                let history = self.recent().await?;
                let mut rows = vec![];
                let more = history.playlists.len() > req.offset + 6;
                for uri in history.playlists.into_iter().skip(req.offset).take(6) {
                    let d = Detail::new("", &uri, None);
                    let Ok(id) = d.id() else { continue };
                    let path = format!("playlists/{id}");
                    match self
                        .get::<Item>(&path, &[("fields", "name,uri,images,owner(display_name)")])
                        .await
                    {
                        Ok(p) => rows.push(p),
                        Err(Error::Http(StatusCode::FORBIDDEN | StatusCode::NOT_FOUND, _)) => rows
                            .push(Item {
                                name: format!(
                                    "Playlist · {}",
                                    id.chars().take(6).collect::<String>()
                                ),
                                uri,
                                artists: vec![],
                                images: None,
                                album: None,
                                duration_ms: None,
                                release_date: None,
                                owner: Some(Owner {
                                    display_name: Some("Details unavailable".into()),
                                }),
                            }),
                        Err(e) => return Err(e),
                    }
                }
                Listing {
                    more,
                    rows,
                    ..Default::default()
                }
            }
            View::Mixes => {
                let mut rows = vec![];
                for offset in ["0", "50", "100"] {
                    let page = self
                        .get::<Page<Item>>("me/playlists", &[("limit", "50"), ("offset", offset)])
                        .await?;
                    rows.extend(page.items.into_iter().flatten().filter(|p| {
                        let n = p.name.to_lowercase();
                        [
                            "mix",
                            "discover weekly",
                            "release radar",
                            "daylist",
                            "on repeat",
                            "repeat rewind",
                            "wrapped",
                            "your top songs",
                            "made for",
                        ]
                        .iter()
                        .any(|term| n.contains(term))
                    }));
                    if page.next.is_none() {
                        break;
                    }
                }
                Listing {
                    rows,
                    ..Default::default()
                }
            }
            View::TopArtists => self.get::<Page<Item>>("me/top/artists", &q).await?.into(),
            View::TopSongs => self.get::<Page<Item>>("me/top/tracks", &q).await?.into(),
            View::Recent => Listing {
                rows: self.recent().await?.tracks,
                ..Default::default()
            },
            View::Queue => Listing {
                sections: [0; 3],
                portrait: None,
                rows: self
                    .get::<Queue>("me/player/queue", &[])
                    .await?
                    .queue
                    .into_iter()
                    .flatten()
                    .collect(),
                more: false,
            },
            View::Playlists => self.get::<Page<Item>>("me/playlists", &q).await?.into(),
            View::Likes | View::Albums => {
                let page: Page<Saved> = self
                    .get(
                        if req.view == View::Likes {
                            "me/tracks"
                        } else {
                            "me/albums"
                        },
                        &q,
                    )
                    .await?;
                Listing {
                    sections: [0; 3],
                    portrait: None,
                    rows: page
                        .items
                        .into_iter()
                        .flatten()
                        .filter_map(|s| s.track)
                        .collect(),
                    more: page.next.is_some(),
                }
            }
            View::Search(query, k) => {
                q.extend([("type", k.param()), ("q", query.as_str())]);
                let results = self.get::<Search>("search", &q).await?;
                match k {
                    Kind::Artists => results.artists,
                    Kind::Tracks => results.tracks,
                    Kind::Albums => results.albums,
                    Kind::Playlists => results.playlists,
                }
                .ok_or(Error::Message("No Spotify results for this category"))?
                .into()
            }
            View::Open(d, songs) => {
                let id = d.id()?;
                if d.is_artist() && *songs == ArtistTab::Playlists {
                    self.artist_playlists(d).await?
                } else if d.is_artist() && *songs == ArtistTab::Songs {
                    let query = format!("artist:\"{}\"", d.name.replace('"', ""));
                    q.extend([("type", "track"), ("q", query.as_str())]);
                    let mut list: Listing = self
                        .get::<Search>("search", &q)
                        .await?
                        .tracks
                        .ok_or(Error::Message("No matching songs"))?
                        .into();
                    list.rows.retain(|i| {
                        i.artists
                            .iter()
                            .any(|a| a.uri.as_deref() == Some(d.uri.as_str()))
                    });
                    list
                } else if d.is_artist() {
                    q.push((
                        "include_groups",
                        if *songs == ArtistTab::Featured {
                            "appears_on"
                        } else {
                            "album,single,compilation"
                        },
                    ));
                    self.get::<Page<Item>>(&format!("artists/{id}/albums"), &q)
                        .await?
                        .into()
                } else if d.uri.starts_with("spotify:album:") {
                    let mut list: Listing = self
                        .get::<Page<Item>>(&format!("albums/{id}/tracks"), &q)
                        .await?
                        .into();
                    for t in &mut list.rows {
                        t.album = Some(Album {
                            uri: None,
                            name: d.name.clone(),
                            images: d.image.as_ref().map(|url| {
                                vec![Image {
                                    width: None,
                                    url: url.clone(),
                                }]
                            }),
                        });
                    }
                    list
                } else {
                    let p: Page<Saved> = self.get(&format!("playlists/{id}/items"), &q).await?;
                    Listing {
                        sections: [0; 3],
                        portrait: None,
                        rows: p
                            .items
                            .into_iter()
                            .flatten()
                            .filter_map(|s| s.track)
                            .collect(),
                        more: p.next.is_some(),
                    }
                }
            }
        };
        listing.rows.retain(|row| {
            row.uri.starts_with("spotify:") && !row.uri.starts_with("spotify:local:")
        });
        if let View::Open(d, _) = &req.view
            && d.is_artist()
            && d.image.is_none()
        {
            listing.portrait = self
                .portraits
                .iter()
                .find(|(key, _)| key == &d.uri)
                .map(|(_, url)| url.clone());
            if listing.portrait.is_none()
                && let Ok(artist) = self.get::<Item>(&format!("artists/{}", d.id()?), &[]).await
                && let Some(url) = artist.cover()
            {
                if self.portraits.len() >= 48 {
                    self.portraits.pop_front();
                }
                self.portraits.push_back((d.uri.clone(), url.to_owned()));
                listing.portrait = Some(url.to_owned());
            }
        }
        Ok(listing)
    }
    async fn library(&mut self, uri: &str, save: Option<bool>) -> Result<bool> {
        if !uri.starts_with("spotify:track:")
            || !uri[14..].bytes().all(|b| b.is_ascii_alphanumeric())
            || uri.len() == 14
        {
            return Err(Error::Message("Choose a Spotify song first"));
        }
        let Some(save) = save else {
            return self
                .get::<Vec<bool>>("me/library/contains", &[("uris", uri)])
                .await?
                .first()
                .copied()
                .ok_or(Error::Message("No saved state for this song"));
        };
        for force in [false, true] {
            let token = self
                .auth
                .access(&self.client, &mut self.gate, force)
                .await?;
            let response = self
                .gate
                .send(true, || {
                    self.client
                        .request(
                            if save {
                                reqwest::Method::PUT
                            } else {
                                reqwest::Method::DELETE
                            },
                            "https://api.spotify.com/v1/me/library",
                        )
                        .query(&[("uris", uri)])
                        .bearer_auth(token)
                        .body("")
                })
                .await?;
            if response.status().is_success() {
                return Ok(save);
            }
            if response.status() != StatusCode::UNAUTHORIZED {
                return Err(status_error(response.status()));
            }
        }
        Err(Error::Revoked)
    }
    pub async fn serve(
        mut self,
        mut rx: watch::Receiver<Request>,
        tx: mpsc::Sender<(Request, Result<Listing>)>,
        mut actions: mpsc::Receiver<(String, Option<bool>)>,
        saved: mpsc::Sender<(String, bool, Result<bool>)>,
        mut commands: mpsc::Receiver<control::Task>,
    ) {
        let mut previous = None;
        rx.mark_changed();
        loop {
            tokio::select! {
                task = commands.recv() => {
                    let Some((cmd,reply)) = task else {break};
                    if !reply.is_closed(){let _=reply.send(self.control(cmd).await);}
                }
                changed = rx.changed() => {
                    if changed.is_err(){break}
                    let req=rx.borrow_and_update().clone();
                    if previous.as_ref()==Some(&req) {
                        self.recent_page=None;
                        self.rankings.clear();
                    }
                    previous=Some(req.clone());
                    let result=self.browse(&req).await;
                    if tx.send((req,result)).await.is_err(){break}
                }
                msg = actions.recv() => {
                    let Some((uri,action))=msg else{break};
                    let result=self.library(&uri,action).await;
                    if saved.send((uri,action.is_some(),result)).await.is_err(){break}
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn link_only_uses_valid_spotify_ids() {
        assert_eq!(
            Detail::new("", "spotify:playlist:abc", None)
                .link()
                .ok()
                .as_deref(),
            Some("https://open.spotify.com/playlist/abc")
        );
        assert!(
            Detail::new("", "spotify:playlist:a?b", None)
                .link()
                .is_err()
        );
    }
    #[test]
    fn artist_pagination_respects_personal_api_limits() {
        let artist = Detail::new("Artist", "spotify:artist:test", None);
        for songs in [
            ArtistTab::Releases,
            ArtistTab::Songs,
            ArtistTab::Featured,
            ArtistTab::Playlists,
        ] {
            let view = View::Open(artist.clone(), songs);
            assert_eq!(view.size(), 10);
            assert_eq!(view.grid(), songs != ArtistTab::Songs);
        }
        assert_eq!(
            View::Open(
                Detail::new("Album", "spotify:album:test", None),
                ArtistTab::Releases
            )
            .size(),
            20
        );
        for k in Kind::ALL {
            assert_eq!(View::Search("Artist".into(), k).size(), 10);
        }
    }
    #[test]
    fn artwork_and_null_items() -> Result<()> {
        let result: Search = serde_json::from_str(
            r#"{"tracks":{"items":[null,{"name":"Example","uri":"spotify:track:test","album":{"name":"A","images":[{"url":"https://example.org/image"}]}}]}}"#,
        )?;
        let list = Listing::from(result.tracks.ok_or(Error::Message("Missing results"))?);
        assert_eq!(list.rows.len(), 1);
        assert_eq!(list.rows[0].cover(), Some("https://example.org/image"));
        Ok(())
    }
    #[test]
    fn artist_and_playlist_navigation() -> Result<()> {
        let result: Search = serde_json::from_str(
            r#"{"artists":{"items":[{"name":"Artist","uri":"spotify:artist:id"}]}}"#,
        )?;
        let a = Listing::from(result.artists.ok_or(Error::Message("missing artists"))?);
        let d = a.rows[0].detail();
        assert!(View::Open(d.clone(), ArtistTab::Releases).grid());
        assert!(!View::Open(d, ArtistTab::Songs).grid());
        let p: Page<Saved> = serde_json::from_str(
            r#"{"items":[null,{"item":null},{"item":{"uri":null}},{"item":{"name":"Song","uri":"spotify:track:id","artists":[{"name":"Artist","uri":"spotify:artist:id"}],"album":{"name":"Record","uri":"spotify:album:id"}}}]}"#,
        )?;
        let t = p
            .items
            .into_iter()
            .flatten()
            .filter_map(|i| i.track)
            .find(|i| !i.uri.is_empty())
            .ok_or(Error::Message("missing song"))?;
        assert_eq!(t.album_detail().map(|d| d.name), Some("Record".into()));
        assert_eq!(t.artist_detail(), Some(a.rows[0].detail()));
        Ok(())
    }
    #[test]
    fn bad_query_displays_server_reason() {
        assert_eq!(
            spotify_reason(br#"{"error":{"status":400,"message":"Invalid limit"}}"#),
            "Invalid limit"
        );
        assert!(!spotify_reason(b"<html>bad gateway</html>").contains("html"));
    }
    #[test]
    fn artist_portrait_and_catalog_views() -> Result<()> {
        let item: Item = serde_json::from_str(
            r#"{"name":"Example","uri":"spotify:artist:id","images":[{"url":"https://i.scdn.co/image/a"}]}"#,
        )?;
        assert_eq!(
            item.detail().image.as_deref(),
            Some("https://i.scdn.co/image/a")
        );
        assert!(View::TopArtists.grid());
        assert!(!View::TopSongs.grid());
        assert!(!View::Recent.grid());
        Ok(())
    }
    #[test]
    fn prefer_small_portrait_with_enough_detail() -> Result<()> {
        let item: Item = serde_json::from_str(
            r#"{"name":"Example","uri":"spotify:artist:a","images":[{"width":1000,"url":"big"},{"width":320,"url":"mid"},{"width":64,"url":"small"}]}"#,
        )?;
        assert_eq!(item.cover(), Some("mid"));
        Ok(())
    }
    #[test]
    fn recent_contexts_are_unique_and_ordered() -> Result<()> {
        let p = serde_json::from_str(
            r#"{"items":[{"context":{"uri":"spotify:playlist:b"},"track":{"uri":"spotify:track:a","album":{"name":"A","uri":"spotify:album:a"}}},{"context":{"uri":"spotify:playlist:b"},"track":{"uri":"spotify:track:b","album":{"name":"A","uri":"spotify:album:a"}}},{"context":null},{"context":{"uri":"spotify:playlist:a"}},{"context":{"uri":"spotify:artist:c"}}]}"#,
        )?;
        let h = history(p);
        assert_eq!(h.playlists, ["spotify:playlist:b", "spotify:playlist:a"]);
        assert_eq!(h.albums.len(), 1);
        assert_eq!(h.tracks.len(), 2);
        Ok(())
    }
    #[test]
    fn saved_album() -> Result<()> {
        let item: Saved =
            serde_json::from_str(r#"{"album":{"name":"Album","uri":"spotify:album:test"}}"#)?;
        assert!(item.track.is_some());
        Ok(())
    }
}

impl Item {
    pub(crate) fn from_soloist(item: &serde_json::Value) -> Option<Self> {
        let d = &item["decorations"];
        let uri = item["uri"].as_str()?.to_owned();
        if uri.is_empty() {
            return None;
        }
        let name = d["identity"]["name"].as_str().unwrap_or(&uri).to_owned();
        let artists = d["creators"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| {
                a["entity"]["decorations"]["identity"]["name"]
                    .as_str()
                    .map(|s| Artist {
                        name: s.into(),
                        uri: a["entity"]["uri"].as_str().map(str::to_owned),
                    })
            })
            .collect();
        let album = d["parent"]["entity"]["decorations"]["identity"]["name"]
            .as_str()
            .map(|s| Album {
                uri: d["parent"]["entity"]["uri"].as_str().map(str::to_owned),
                name: s.into(),
                images: None,
            });
        let duration_ms = d["playback"]["duration_ms"]
            .as_u64()
            .and_then(|v| v.try_into().ok());
        Some(Self {
            name,
            uri,
            artists,
            album,
            duration_ms,
            release_date: None,
            owner: None,
            images: d["visual_identity"]["cover"][0]["url"].as_str().map(|s| {
                vec![Image {
                    width: None,
                    url: s.into(),
                }]
            }),
        })
    }
}
