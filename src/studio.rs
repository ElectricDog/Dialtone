use super::*;
use dialtone::{
    api::{
        Detail,
        control::{Command, Device, Event, Source, Target},
    },
    music::{Lyrics, lookup, saved},
};
use std::collections::{BTreeMap, VecDeque};
use tokio::sync::oneshot::{self, error::TryRecvError};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Panel {
    #[default]
    Closed,
    Lyrics,
    Outputs,
    Blocked,
}
pub const ALONE: &str = "Spotify could not open the whole list, so this song plays on its own.";
#[derive(Default)]
pub struct Studio {
    pub panel: Panel,
    pub remote: Option<String>,
    pub naming: Option<Option<Detail>>,
    pub adding: Option<String>,
    pub drag: Option<(usize, usize)>,
    pub draft: bool,
    pub blocked: BTreeMap<String, String>,
    skips: VecDeque<Instant>,
    skipped: String,
    devices: Vec<Device>,
    page: usize,
    poll: Option<Instant>,
    pending: Vec<Pending>,
    consent: bool,
    track: String,
    sought: bool,
    lyrics: Option<Lyrics>,
    message: String,
    lookup: Option<oneshot::Receiver<anyhow::Result<Lyrics>>>,
}
fn block_path() -> anyhow::Result<PathBuf> {
    Ok(path()
        .ok_or_else(|| anyhow::anyhow!("Missing local app folder"))?
        .with_file_name("blocked-artists.json"))
}
fn lyric_dir(memory_only: bool) -> Option<PathBuf> {
    path()
        .filter(|_| !memory_only)
        .map(|p| p.with_file_name("lyrics"))
}
struct Pending {
    poll: bool,
    transfer: bool,
    output: Option<String>,
    reply: oneshot::Receiver<dialtone::Result<Event>>,
}
impl Studio {
    pub fn new() -> Self {
        let blocked = block_path()
            .ok()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            blocked,
            ..Default::default()
        }
    }
    pub fn toggle(&mut self, d: &Detail) -> anyhow::Result<()> {
        anyhow::ensure!(d.is_artist(), "Missing artist ID");
        let mut list = self.blocked.clone();
        if list.remove(&d.uri).is_none() {
            list.insert(d.uri.clone(), d.name.clone());
        }
        let file = block_path()?;
        let tmp = file.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(&list)?)?;
        std::fs::rename(tmp, file)?;
        self.blocked = list;
        self.skipped.clear();
        Ok(())
    }
    pub fn muted(&self, credits: &[Detail]) -> bool {
        credits.iter().any(|a| self.blocked.contains_key(&a.uri))
    }
    pub fn open(&self) -> bool {
        self.panel != Panel::Closed
    }
    fn lines(&mut self, n: &Now, runtime: &Runtime, memory_only: bool) {
        if self.panel != Panel::Lyrics {
            return;
        }
        if self.track != n.uri {
            self.track = n.uri.clone();
            self.lookup = None;
            self.sought = false;
            self.lyrics = lyric_dir(memory_only).and_then(|d| saved(&d, &n.uri));
        }
        // Saved lyrics need no network request, so they need no consent either.
        if self.lyrics.is_none() && self.consent && !self.sought {
            self.sought = true;
            if self.track.starts_with("spotify:track:") {
                let (mut tx, rx) = oneshot::channel();
                let task = lookup(
                    n.name.clone(),
                    n.artist_detail.as_ref().map_or(&n.by, |d| &d.name).clone(),
                    n.album.clone(),
                    n.duration,
                    lyric_dir(memory_only).map(|d| (d, n.uri.clone())),
                );
                runtime.spawn(async move {
                    tokio::select! {
                        r = task => { let _ = tx.send(r); }
                        _ = tx.closed() => {}
                    }
                });
                self.lookup = Some(rx);
                self.message = "Looking up timed lyrics…".into();
            }
        }
        if let Some(rx) = &mut self.lookup {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(Ok(l)) => self.lyrics = Some(l),
                Ok(Err(e)) => self.message = e.to_string(),
                _ => self.message = "Lookup stopped".into(),
            }
            self.lookup = None;
        }
    }
    pub fn draw(&self, p: &mut Paint, n: &Now, w: i32, h: i32) {
        let mid = h / 2;
        p.fade(rect(0, 0, w, h), tint(), BG);
        p.ghost(
            rect(w - 110, 20, 84, 36),
            Hit::Panel(Panel::Closed),
            "Close",
            TEXT,
            false,
        );
        let title = match self.panel {
            Panel::Lyrics => "",
            Panel::Outputs => "Play on",
            _ => "Blocked artists",
        };
        p.text(rect(32, 18, w - 260, 40), title, LEAD, FG, 0);
        if self.panel == Panel::Blocked {
            p.text(rect(32, 54, w - 64, 22), "Select an artist to allow them again", SMALL, PALE, 0);
        }
        if matches!(self.panel, Panel::Outputs | Panel::Blocked) {
            let output = self.panel == Panel::Outputs;
            let mut labels = if output {
                vec!["This PC".to_owned()]
            } else {
                vec![]
            };
            if output {
                labels.extend(self.devices.iter().map(|d| {
                    format!(
                        "{}{}",
                        d.name,
                        if d.is_active { " (playing)" } else { "" }
                    )
                }))
            } else {
                labels.extend(self.blocked.values().cloned())
            }
            if labels.is_empty() {
                p.text(
                    rect(32, mid, w - 64, 30),
                    "No blocked artists",
                    TEXT,
                    PALE,
                    DT_CENTER,
                )
            }
            for (i, label) in labels.iter().enumerate().skip(self.page).take(6) {
                p.button(
                    rect(w / 2 - 245, 84 + 47 * (i - self.page) as i32, 490, 40),
                    Hit::Choose(i),
                    label,
                    TEXT,
                    output && i == 0 && self.remote.is_none(),
                );
            }
            if self.page > 0 {
                p.button(
                    rect(25, mid, 90, 36),
                    Hit::Page(false),
                    "Previous",
                    TEXT,
                    false,
                )
            }
            if labels.len() > self.page + 6 {
                p.button(
                    rect(w - 115, mid, 90, 36),
                    Hit::Page(true),
                    "More",
                    TEXT,
                    false,
                )
            }
            if output {
                p.button(
                    rect(w - 220, 20, 98, 36),
                    Hit::Output,
                    "Refresh",
                    TEXT,
                    false,
                )
            }
            return;
        }
        p.text(rect(32, 18, w - 170, 34), &n.name, LEAD, FG, 0);
        p.text(
            rect(32, 50, w - 170, 22),
            &format!("{}. Lyrics from LRCLIB.", n.by),
            SMALL,
            PALE,
            0,
        );
        if self.panel == Panel::Lyrics {
            if self.lyrics.is_none() && !self.consent {
                p.text(rect(12,mid-32,w-24,32),"While open, send title, artist, album and duration to LRCLIB for timed lyrics?",TEXT,FG,DT_CENTER);
                p.button(
                    rect(w / 2 - 110, mid + 18, 220, 42),
                    Hit::Consent,
                    "Allow for this session",
                    BOLD,
                    true,
                );
            } else if let Some(l) = &self.lyrics {
                let now = l.at(n.elapsed());
                let center = now.unwrap_or(0) as i32;
                let base = mid + 25;
                for (i, (_, s)) in
                    l.0.iter()
                        .enumerate()
                        .skip(center.saturating_sub(8).max(0) as usize)
                        .take(17)
                {
                    let y = base + 46 * (i as i32 - center);
                    if y < 90 || y + 44 >= h - 16 {
                        continue;
                    }
                    let lit = Some(i) == now;
                    let hot = p.hover == Some(Hit::Line(i));
                    let row = rect(24, y, w - 48, 44);
                    if hot {
                        p.fill(row, HOVER, 8)
                    }
                    // Lines dim with distance, so the eye rests on the one being sung.
                    let away = (i as i32 - center).unsigned_abs().min(6);
                    let grey = 0xb8 - away * 14;
                    p.text(
                        rect(32, y, w - 64, 44),
                        if s.is_empty() { "•  •  •" } else { s },
                        if lit { LEAD } else { HEAD },
                        if lit {
                            accent_color()
                        } else if hot {
                            FG
                        } else {
                            rgb(grey << 16 | grey << 8 | (grey + 8))
                        },
                        0,
                    );
                    p.zones.push((row, Hit::Line(i)));
                }
            } else {
                p.text(
                    rect(20, mid, w - 40, 34),
                    if self.track.is_empty() {
                        "Play a song"
                    } else {
                        &self.message
                    },
                    TEXT,
                    PALE,
                    DT_CENTER,
                )
            }
        }
    }
}
impl App {
    pub fn send_op(&mut self, cmd: Command) -> anyhow::Result<()> {
        let (tx, rx) = oneshot::channel();
        let poll = matches!(cmd, Command::Poll(_));
        let transfer = matches!(cmd, Command::Transfer(_));
        let output = self.studio.remote.clone();
        let Some(s) = &self.live else {
            anyhow::bail!("Sign in first")
        };
        s.commands
            .try_send((cmd, tx))
            .map_err(|_| anyhow::anyhow!("Spotify is busy. Retry in a moment."))?;
        self.studio.pending.push(Pending {
            poll,
            transfer,
            output,
            reply: rx,
        });
        Ok(())
    }
    fn received(&mut self, e: Event) {
        match e {
            Event::Devices(v) => {
                // Dialtone itself is the "This PC" entry.
                let own = self.live.as_ref().map(|s| s.engine.now.borrow().device.clone());
                self.studio.devices = v
                    .into_iter()
                    .filter(|d| d.available() && Some(&d.name) != own.as_ref())
                    .collect();
                self.error.clear();
            }
            Event::Transferred(d) => {
                self.error.clear();
                self.studio.skipped.clear();
                self.modes = Default::default();
                self.studio.remote = d.id;
                self.now = Now::default();
                self.now.device = d.name;
                self.now.status = "Connecting";
                self.now.name = "Waiting for playback".into();
                self.now.paired = true;
                self.studio.poll = None;
                if self.req.view == View::Queue {
                    self.fetch(View::Queue, 0)
                }
            }
            Event::State(k, n) if self.studio.remote.as_ref() == Some(&k) => {
                let changed = self.now.uri != n.uri;
                if self.now.status == "Disconnected" {
                    self.error.clear()
                }
                self.now = *n;
                if changed
                    && self.req.view == View::Queue
                    && self.studio.drag.is_none()
                    && !self.studio.draft
                {
                    self.fetch(View::Queue, 0)
                }
            }
            Event::Changed(d) => {
                self.navigate(View::Open(d, ArtistTab::Releases));
            }
            Event::Alone(uri) => {
                if self.studio.remote.is_none()
                    && let Some(s) = &self.live
                {
                    self.error = match s.engine.load(vec![uri], 0) {
                        Ok(()) => ALONE.into(),
                        Err(e) => e.to_string(),
                    }
                }
            }
            Event::Notice(msg) => self.error = msg.into(),
            Event::Queue(rows)
                if self.studio.remote.is_some()
                    && self.req.view == View::Queue
                    && !self.studio.draft
                    && self.studio.drag.is_none() =>
            {
                self.rows.rows = rows;
                self.scroll = self
                    .scroll
                    .min(self.rows.rows.len().saturating_sub(self.visible));
                self.busy = false;
            }
            Event::Sent => {
                self.studio.poll = None;
            }
            _ => {}
        }
    }
    pub fn studio_tick(&mut self, h: HWND) -> bool {
        let mut dirty = false;
        let mut ready = vec![];
        self.studio.pending.retain_mut(|pending| {
            if pending.poll && pending.output != self.studio.remote {
                return false;
            }
            let poll = &pending.poll;
            match pending.reply.try_recv() {
                Err(TryRecvError::Empty) => return true,
                Ok(v) => ready.push((*poll, v)),
                _ => ready.push((
                    *poll,
                    Err(dialtone::Error::Message("Spotify worker stopped")),
                )),
            }
            false
        });
        for (poll, r) in ready {
            dirty = true;
            match r {
                Ok(e) => self.received(e),
                Err(e) => {
                    self.error = e.to_string();
                    self.busy = false;
                    if !poll {
                        self.modes = Default::default();
                    }
                    if poll {
                        self.now.active = false;
                        self.now.status = "Disconnected"
                    }
                }
            }
        }
        if let Some(key) = self.studio.remote.clone()
            && self
                .studio
                .poll
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(4))
            && !self.studio.pending.iter().any(|v| v.poll || v.transfer)
        {
            self.studio.poll = Some(Instant::now());
            if let Err(e) = self.send_op(Command::Poll(key)) {
                self.error = e.to_string()
            }
        }
        if self.studio.skipped != self.now.uri {
            self.studio.skipped.clear()
        }
        if self.now.active
            && self.now.status == "Playing"
            && self.playing()
            && self.studio.skipped.is_empty()
            && self.studio.muted(&self.now.credits)
        {
            self.studio.skipped = self.now.uri.clone();
            self.studio
                .skips
                .retain(|t| t.elapsed() < Duration::from_secs(30));
            let pause = self.studio.skips.len() >= 6;
            self.studio.skips.push_back(Instant::now());
            self.error = match self.action(h, if pause { Hit::Play } else { Hit::Next }, 0.) {
                Err(e) => e.to_string(),
                Ok(()) if pause => "Paused after several blocked tracks".into(),
                Ok(()) => "Skipped a blocked artist".into(),
            };
            dirty = true;
        }
        let visible = !self.mini && unsafe { IsWindowVisible(h) != 0 && IsIconic(h) == 0 };
        if visible {
            self.studio.lines(&self.now, &self.runtime, self.memory_only);
        }
        dirty
    }
    pub fn enqueue(&mut self, uri: &str) -> anyhow::Result<()> {
        if let Some(k) = self.studio.remote.clone() {
            let encoded: String = url::form_urlencoded::byte_serialize(uri.as_bytes()).collect();
            self.send_op(Command::Control(k, format!("queue?uri={encoded}")))?
        } else if let Some(s) = &self.live {
            s.engine.control.add(uri)?
        }
        Ok(())
    }
    /// The list a song row belongs to. None plays it alone and lets Spotify continue with similar songs.
    fn source(&self, i: usize) -> Option<Source> {
        let rows = &self.rows.rows;
        let songs = |from: usize| {
            let mut at = 0;
            let mut uris = vec![];
            for (j, t) in rows.iter().enumerate().skip(from) {
                if t.uri.starts_with("spotify:track:") && !self.studio.muted(&t.credits()) {
                    if j == i {
                        at = uris.len();
                    }
                    uris.push(t.uri.clone());
                }
            }
            Source::Songs(uris, at)
        };
        match &self.req.view {
            View::Open(d, _) if !d.is_artist() => Some(Source::Context(d.uri.clone())),
            View::Likes => Some(Source::Likes(self.req.offset + i)),
            View::Queue => Some(songs(i)),
            View::TopSongs | View::Recent | View::Open(..) => Some(songs(0)),
            _ => None,
        }
    }
    pub fn set_panel(&mut self, h: HWND, panel: Panel) -> anyhow::Result<()> {
        if panel != Panel::Lyrics {
            self.studio.lookup = None;
            self.studio.lyrics = None;
            self.studio.track.clear()
        }
        self.info = false;
        self.studio.panel = panel;
        self.studio.page = 0;
        self.layout(h);
        Ok(())
    }
    pub fn studio_action(&mut self, h: HWND, hit: Hit, v: f64) -> anyhow::Result<bool> {
        match hit {
            Hit::Panel(panel) => self.set_panel(h, panel)?,
            Hit::Consent => self.studio.consent = true,
            Hit::Line(i) => {
                // Ignore a click that lands just as the song changes.
                let start = self
                    .studio
                    .lyrics
                    .as_ref()
                    .filter(|_| self.studio.track == self.now.uri && self.now.duration > 0)
                    .and_then(|l| l.start(i));
                if let Some(ms) = start {
                    let ms = ms.min(self.now.duration - 1);
                    if let Some(k) = self.studio.remote.clone() {
                        self.send_op(Command::Control(k, format!("seek?position_ms={ms}")))?
                    } else if let Some(s) = &self.live {
                        s.engine.control.set_position_ms(ms)?
                    }
                }
            }
            Hit::Output => {
                self.studio.devices.clear();
                self.set_panel(h, Panel::Outputs)?;
                self.error = "Checking Spotify devices…".into();
                self.send_op(Command::Devices)?
            }
            Hit::Page(next) => {
                if next {
                    self.studio.page += 6
                } else {
                    self.studio.page = self.studio.page.saturating_sub(6)
                }
            }
            Hit::Choose(i) if self.studio.panel == Panel::Blocked => {
                if let Some((uri, name)) = self.studio.blocked.iter().nth(i) {
                    let artist = Detail::new(name, uri, None);
                    self.studio.toggle(&artist)?;
                    self.studio.page = 0
                }
            }
            Hit::Choose(i) => {
                anyhow::ensure!(
                    !self.studio.pending.iter().any(|p| p.transfer),
                    "Wait for the previous transfer to finish"
                );
                self.error.clear();
                self.studio.skipped.clear();
                self.set_panel(h, Panel::Closed)?;
                if i == 0 {
                    self.modes = Default::default();
                    self.studio.remote = None;
                    if let Some(s) = &self.live {
                        self.now = s.engine.now.borrow().clone();
                        if self.now.paired {
                            s.engine.control.activate()?
                        } else {
                            self.info = true;
                            self.layout(h)
                        }
                    }
                    if self.req.view == View::Queue {
                        self.fetch(View::Queue, 0)
                    }
                } else if let Some(d) = self.studio.devices.get(i - 1).cloned() {
                    self.send_op(Command::Transfer(d))?
                }
            }
            Hit::NameList => {
                let d = match &self.req.view {
                    View::Open(d, _) => Some(d.clone()),
                    _ => None,
                };
                unsafe {
                    SetWindowTextW(
                        self.edit,
                        wide(d.as_ref().map_or("", |d| d.name.as_str())).as_ptr(),
                    );
                    SetFocus(self.edit);
                    SendMessageW(self.edit, 0xb1, 0, -1);
                }
                self.studio.naming = Some(d);
                self.error = "Type a playlist name above and press Enter".into();
            }
            Hit::Cancel => {
                self.studio.naming = None;
                self.studio.adding = None;
                self.error.clear();
                unsafe {
                    SetWindowTextW(self.edit, w!(""));
                }
            }
            Hit::Search if self.studio.naming.is_some() => {
                let text = self.input();
                let name = text.trim();
                anyhow::ensure!(
                    !name.is_empty() && name.chars().count() <= 100,
                    "Enter a name of 1–100 characters"
                );
                self.send_op(if let Some(Some(d)) = &self.studio.naming {
                    Command::Rename(d.clone(), name.into())
                } else {
                    Command::Create(name.into())
                })?;
                self.studio.naming = None;
                self.error.clear();
                unsafe {
                    SetWindowTextW(self.edit, w!(""));
                }
            }
            Hit::Row(i) if self.req.view == View::Playlists && self.studio.adding.is_some() => {
                if let (Some(t), Some(uri)) = (self.rows.rows.get(i), self.studio.adding.clone()) {
                    self.send_op(Command::Append(t.uri.clone(), uri))?;
                    self.studio.adding = None;
                }
            }
            Hit::Order => {
                anyhow::ensure!(self.now.active, "Choose an active output first");
                let tracks = self
                    .rows
                    .rows
                    .iter()
                    .filter(|t| {
                        t.uri.starts_with("spotify:track:") && !self.studio.muted(&t.credits())
                    })
                    .map(|t| t.uri.clone())
                    .collect();
                self.send_op(Command::Order(
                    self.studio.remote.clone(),
                    self.now.device.clone(),
                    tracks,
                ))?;
            }
            Hit::Add(i) if self.req.view == View::Queue => {
                if i < self.rows.rows.len() {
                    self.rows.rows.remove(i);
                    self.studio.draft = true;
                    self.scroll = self
                        .scroll
                        .min(self.rows.rows.len().saturating_sub(self.visible));
                    self.selection = self.selection.min(self.rows.rows.len().saturating_sub(1));
                }
            }
            Hit::Add(i) | Hit::Row(i) if !self.req.view.grid() => {
                let Some(t) = self.rows.rows.get(i) else {
                    return Ok(true);
                };
                anyhow::ensure!(
                    !self.studio.muted(&t.credits()),
                    "Artist blocked. Right-click the song to allow playback."
                );
                let uri = t.uri.clone();
                if hit == Hit::Add(i) {
                    self.enqueue(&uri)?
                } else if self.now.uri == uri
                    && self.studio.remote.is_none()
                    && matches!(self.now.status, "Playing" | "Paused")
                {
                    return Ok(false);
                } else {
                    let source = self.source(i).filter(|_| uri.starts_with("spotify:track:"));
                    let target = match self.studio.remote.clone() {
                        Some(k) => Target::Device(k),
                        None if source.is_none() || !self.now.paired => return Ok(false),
                        None => Target::Local(self.now.device.clone()),
                    };
                    self.selection = i;
                    self.error.clear();
                    self.report.clear();
                    self.send_op(match (source, target) {
                        (Some(s), t) => Command::From(t, s, uri),
                        (None, Target::Device(k) | Target::Local(k)) => Command::Play(k, uri),
                    })?
                }
            }
            Hit::PlayAll => {
                if let View::Open(d, _) = &self.req.view {
                    anyhow::ensure!(
                        !self.studio.blocked.contains_key(&d.uri),
                        "This artist is blocked"
                    );
                    if let Some(k) = self.studio.remote.clone() {
                        self.send_op(Command::Play(k, d.uri.clone()))?
                    } else {
                        return Ok(false);
                    }
                }
            }
            _ => {
                let Some(k) = self.studio.remote.clone() else {
                    return Ok(false);
                };
                let path = match hit {
                    Hit::Play => if self.playing() {
                        "pause"
                    } else {
                        "play"
                    }
                    .into(),
                    Hit::Next => "next".into(),
                    Hit::Prev => "previous".into(),
                    Hit::Shuffle => format!("shuffle?state={}", !self.shuffled()),
                    Hit::Repeat => format!(
                        "repeat?state={}",
                        self.repeating().next().state()
                    ),
                    Hit::Seek => format!(
                        "seek?position_ms={}",
                        (v * self.now.duration.saturating_sub(1) as f64) as u32
                    ),
                    Hit::Volume => {
                        self.volume.set((v * 65535.).round() as u16, Instant::now());
                        format!("volume?volume_percent={}", (v * 100.).round() as u32)
                    }
                    _ => return Ok(false),
                };
                self.send_op(Command::Control(k, path))?;
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_featured_artist_by_id() {
        let mut s = Studio::default();
        s.blocked.insert("spotify:artist:b".into(), "Same".into());
        let mut artists = vec![Detail::new("Same", "spotify:artist:a", None)];
        assert!(!s.muted(&artists));
        artists.push(Detail::new("New Name", "spotify:artist:b", None));
        assert!(s.muted(&artists));
    }
}
