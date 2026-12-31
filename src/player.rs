// Local-only Spotify Soloist adapter. Browser OAuth belongs to the library client.
// No Web API bearer tokens or Soloist API keys travel over this connection.
use crate::{Error, Result, api::Item};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    net::TcpStream,
    process::{Child, Command},
    sync::{mpsc, watch},
    task::JoinHandle,
    time::{sleep, timeout},
};
use tokio_tungstenite::{WebSocketStream, client_async, tungstenite::Message};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repeat {
    Off,
    All,
    One,
}
impl Repeat {
    fn parse(value: &Value) -> Option<Self> {
        match value.as_str()? {
            "off" => Some(Self::Off),
            "context" => Some(Self::All),
            "track" => Some(Self::One),
            _ => None,
        }
    }
    /// The order the repeat button steps through.
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
    /// The name Spotify's Web API uses.
    pub fn state(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::All => "context",
            Self::One => "track",
        }
    }
}

#[derive(Clone)]
pub struct Now {
    pub credits: Vec<crate::api::Detail>,
    pub artist_detail: Option<crate::api::Detail>,
    pub album_detail: Option<crate::api::Detail>,
    pub name: String,
    pub by: String,
    pub album: String,
    pub uri: String,
    pub device: String,
    pub quality: String,
    pub cover: Option<String>,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub duration: u32,
    pub volume: u16,
    pub status: &'static str,
    pub paired: bool,
    pub active: bool,
    position: u32,
    speed: f64,
    at: Instant,
}
impl Default for Now {
    fn default() -> Self {
        Self {
            name: "Select Dialtone in Spotify".into(),
            by: String::new(),
            album: String::new(),
            uri: String::new(),
            device: "Dialtone".into(),
            credits: vec![],
            artist_detail: None,
            album_detail: None,
            quality: "Automatic".into(),
            cover: None,
            shuffle: false,
            repeat: Repeat::Off,
            duration: 0,
            volume: 0,
            status: "Pairing",
            paired: false,
            active: false,
            position: 0,
            speed: 1.,
            at: Instant::now(),
        }
    }
}
impl Now {
    pub fn web(v: &Value, id: &str) -> Result<Self> {
        if v["device"]["id"].as_str() != Some(id) {
            return Err(Error::Message(
                "Playback moved. Choose the active device in Outputs.",
            ));
        }
        let mut n = Self {
            device: v["device"]["name"]
                .as_str()
                .unwrap_or("Spotify Connect")
                .to_owned(),
            paired: true,
            active: true,
            quality: "Spotify Connect".into(),
            volume: ((v["device"]["volume_percent"].as_u64().unwrap_or(0).min(100) * 65535) / 100)
                as u16,
            shuffle: v["shuffle_state"] == true,
            repeat: Repeat::parse(&v["repeat_state"]).unwrap_or(Repeat::Off),
            position: v["progress_ms"].as_u64().unwrap_or_default() as u32,
            ..Default::default()
        };
        n.status = if v["is_playing"] == true {
            n.speed = 1.;
            "Playing"
        } else {
            "Paused"
        };
        if !v["item"].is_null() {
            let t: Item = serde_json::from_value(v["item"].clone())?;
            n.credits = t.credits();
            n.cover = t.cover().map(str::to_owned);
            n.artist_detail = t.artist_detail();
            n.album_detail = t.album_detail();
            n.by = t.artist();
            n.album = t.album().to_owned();
            n.name = t.name;
            n.uri = t.uri;
            n.duration = t.duration_ms.unwrap_or_default();
        }
        Ok(n)
    }
    /// Freeze the transport at its current position after losing Soloist.
    pub fn disconnect(&mut self) {
        self.position = self.elapsed();
        self.at = Instant::now();
        self.active = false;
        self.status = "Reconnecting";
    }
    pub fn volume_percent(&self) -> u8 {
        ((self.volume as u32 * 100 + 32767) / 65535) as u8
    }
    pub fn elapsed(&self) -> u32 {
        let delta = if self.status == "Playing" {
            (self.at.elapsed().as_secs_f64() * 1000. * self.speed) as u32
        } else {
            0
        };
        self.position.saturating_add(delta).min(self.duration)
    }
    fn apply(&mut self, v: &Value) {
        self.position = self.elapsed();
        self.at = Instant::now();
        if let Some(name) = v["device_name"].as_str() {
            self.device = name.into()
        }
        if let Some(b) = v["is_active"].as_bool() {
            self.active = b
        }
        if let Some(b) = v["logged_in"].as_bool() {
            self.paired = b;
            if !b {
                let device = self.device.clone();
                *self = Self {
                    device,
                    ..Default::default()
                };
                return;
            }
            if self.status == "Pairing" {
                self.status = "Ready";
                self.name = "Choose a track or album".into()
            }
        }
        if let Some(t) = Item::from_soloist(&v["item"]) {
            if self.uri != t.uri {
                self.position = 0;
                self.duration = 0;
            }
            self.cover = t.cover().map(str::to_owned);
            self.credits = t.credits();
            self.artist_detail = t.artist_detail();
            self.album_detail = t.album_detail();
            self.by = t.artist();
            self.album = t.album().to_owned();
            self.name = t.name;
            self.uri = t.uri;
            self.duration = t.duration_ms.unwrap_or(self.duration);
        }
        if let Some(v) = v["options"]["shuffle"].as_bool() {
            self.shuffle = v
        }
        if let Some(mode) = Repeat::parse(&v["options"]["repeat"]) {
            self.repeat = mode
        }
        if let Some(vol) = v["volume"].as_u64() {
            self.volume = (vol.min(100) * 65535 / 100) as u16;
        }
        if let Some(q) = v["audio_quality"]["tier"].as_str() {
            self.quality = q.replace('_', " ");
            if let Some(depth) = v["audio_quality"]["source_bit_depth"].as_u64() {
                self.quality.push_str(&format!(" · {depth}-bit"));
            }
        }
        if let Some(status) = v["status"].as_str() {
            self.status = match status {
                "playing" => "Playing",
                "paused" => "Paused",
                "buffering" => "Buffering",
                _ => "Ready",
            };
            if status == "playing" && self.speed == 0. {
                self.speed = 1.
            }
        }
        let pos = &v["position"];
        if let Some(ms) = pos["position_ms"].as_f64() {
            self.speed = pos["speed"].as_f64().unwrap_or(1.).clamp(0., 10.);
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let drift = now.saturating_sub(pos["timestamp_ms"].as_u64().unwrap_or(now));
            let delay = if self.status == "Playing" && drift < 300000 {
                drift as f64 * self.speed
            } else {
                0.
            };
            self.position = (ms + delay) as u32;
        }
    }
}
#[derive(Default, Clone)]
pub struct Report(String);
impl Report {
    pub fn summary(&self) -> String {
        self.0.clone()
    }
    pub fn primary(&self) -> &str {
        &self.0
    }
}

type Socket = WebSocketStream<TcpStream>;
fn endpoint(dir: &Path) -> Option<u16> {
    let host = std::fs::read_to_string(dir.join("ws.addr")).ok()?;
    if host.trim() != "127.0.0.1" {
        return None;
    }
    std::fs::read_to_string(dir.join("ws.port"))
        .ok()?
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|p| *p != 0)
}
async fn connect(port: u16) -> Option<Socket> {
    // Connect directly to loopback, without HTTP redirects or proxy discovery.
    let stream = TcpStream::connect(("127.0.0.1", port)).await.ok()?;
    let (ws, _) = client_async(format!("ws://127.0.0.1:{port}/"), stream)
        .await
        .ok()?;
    Some(ws)
}
fn data_dir() -> Result<PathBuf> {
    if let Some(d) = std::env::var_os("DIALTONE_SOLOIST_DATA") {
        return Ok(PathBuf::from(d));
    }
    let root =
        std::env::var_os("LOCALAPPDATA").ok_or(Error::Message("LOCALAPPDATA is missing."))?;
    Ok(PathBuf::from(root).join("soloist").join("data"))
}
fn running(dir: &Path) -> bool {
    let path = dir.join("soloist.pid");
    if !path.exists() {
        return false;
    }
    #[cfg(windows)]
    if let Some(id) = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
    {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, GetLastError},
            System::Threading::{
                GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        };
        unsafe {
            let proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
            if proc.is_null() {
                return GetLastError() != ERROR_INVALID_PARAMETER;
            }
            // A crashed process stays openable while anything still holds a handle to it.
            let mut code = 259;
            GetExitCodeProcess(proc, &mut code);
            CloseHandle(proc);
            return code == 259;
        }
    }
    true
}
fn valid_key(key: &str) -> bool {
    (1..=4096).contains(&key.len()) && key.bytes().all(|v| v.is_ascii_graphic())
}
/// Soloist reads exactly one line on stdin. Never send the key in argv, URLs or logs.
pub async fn setup(key: zeroize::Zeroizing<String>) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    if key.is_empty() {
        return Ok(());
    }
    if !valid_key(&key) {
        return Err(Error::Message(
            "The Soloist key must be printable ASCII with no spaces.",
        ));
    }
    let dir = data_dir()?;
    if running(&dir) {
        return Err(Error::Message(
            "Soloist is running. Leave the key blank to reuse it, or stop Soloist before replacing its saved key.",
        ));
    }
    let path = std::env::current_exe()?.with_file_name("soloist.exe");
    if !path.is_file() {
        return Err(Error::Message(
            "Place Dialtone beside Spotify’s official soloist.exe before entering a key.",
        ));
    }
    let mut cmd = Command::new(path);
    cmd.arg("setup-api-key")
        .arg("--data-dir")
        .arg(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = cmd.spawn()?;
    let mut pipe = child
        .stdin
        .take()
        .ok_or(Error::Message("Soloist key input unavailable"))?;
    pipe.write_all(key.as_bytes()).await?;
    pipe.write_all(b"\n").await?;
    drop(pipe);
    drop(key);
    let status = timeout(Duration::from_secs(12), child.wait())
        .await
        .map_err(|_| Error::Message("Soloist setup timed out"))??;
    if !status.success() {
        return Err(Error::Message(
            "Soloist could not save this key. Check the official Soloist installation.",
        ));
    }
    Ok(())
}
fn launch(dir: &Path, audio: crate::config::Audio) -> Result<Child> {
    let mut path = std::env::current_exe()?;
    path.set_file_name("soloist.exe");
    if !path.is_file() {
        return Err(Error::Message(
            "Start Soloist with --ws 127.0.0.1:0 or place Dialtone.exe beside the official soloist.exe.",
        ));
    }
    let mut cmd = Command::new(path);
    cmd.args(audio.args())
        .args([
            "--device-name",
            "Dialtone",
            "--ws",
            "127.0.0.1:0",
            "--data-dir",
        ])
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    Ok(cmd.spawn()?)
}
async fn discover(dir: &Path, audio: crate::config::Audio) -> Result<(Socket, Option<Child>)> {
    let mut child: Option<Child> = None;
    for i in 0..60 {
        if let Some(c) = child.as_mut() {
            if let Some(status) = c.try_wait()? {
                return Err(Error::Message(if status.code() == Some(10) {
                    "Your Soloist build expired. Download the latest one from Spotify."
                } else {
                    "Soloist exited. Check setup-api-key and close other Soloist instances."
                }));
            }
        }
        if let Some(port) = endpoint(dir)
            && let Ok(Some(ws)) = timeout(Duration::from_secs(2), connect(port)).await
        {
            return Ok((ws, child));
        }
        if i == 2 {
            if running(dir) {
                return Err(Error::Message(
                    "No local control port. Stop Soloist and restart with --ws 127.0.0.1:0.",
                ));
            }
            child = Some(launch(dir, audio)?);
        }
        sleep(Duration::from_millis(250)).await;
    }
    Err(Error::Message(
        "Soloist did not open a local WebSocket. Check the saved key and start Soloist manually.",
    ))
}
fn command(name: &str) -> Value {
    json!({"type":"command","command":name})
}
/// Soloist can answer a mode command with command_result alone, without options_changed.
/// Results name the command but not its value, so remember what was sent.
#[derive(Default)]
struct Modes(Vec<(String, bool, usize)>);
impl Modes {
    fn sent(&mut self, v: &Value) {
        let (Some(name), Some(on)) = (v["command"].as_str(), v["enabled"].as_bool()) else {
            return;
        };
        if let Some(entry) = self.0.iter_mut().find(|e| e.0 == name) {
            entry.1 = on;
            entry.2 += 1;
        } else {
            self.0.push((name.into(), on, 1));
        }
    }
    /// Returns the options to apply once the newest command of this kind is accepted.
    fn accepted(&mut self, v: &Value, repeat: Repeat) -> Option<Value> {
        let name = v["command"].as_str()?;
        let i = self.0.iter().position(|e| e.0 == name)?;
        self.0[i].2 -= 1;
        if self.0[i].2 > 0 {
            return None;
        }
        let on = self.0.swap_remove(i).1;
        let mode = match (name, on, repeat) {
            ("set_shuffle", ..) => return Some(json!({"options":{"shuffle":on}})),
            ("set_repeat_track", true, _) => "track",
            ("set_repeat_context", true, _) => "context",
            ("set_repeat_track", false, Repeat::One) => "off",
            ("set_repeat_context", false, Repeat::All) => "off",
            _ => return None,
        };
        Some(json!({"options":{"repeat":mode}}))
    }
}
pub struct Control {
    tx: mpsc::Sender<Value>,
    now: watch::Receiver<Now>,
}
impl Control {
    fn dispatch(&self, v: Value) -> Result<()> {
        if !self.now.borrow().paired {
            return Err(Error::Message(
                "Open Spotify on your phone and select Dialtone in Devices first.",
            ));
        }
        self.tx
            .try_send(v)
            .map_err(|_| Error::Message("Soloist is busy or disconnected. Try again."))
    }
    pub fn add(&self, uri: &str) -> Result<()> {
        self.dispatch(json!({"type":"command","command":"add_to_queue","uri":uri}))
    }
    pub fn refresh_state(&self) -> Result<()> {
        self.dispatch(command("get_state"))
    }
    pub fn shuffle(&self, enabled: bool) -> Result<()> {
        self.dispatch(json!({"type":"command","command":"set_shuffle","enabled":enabled}))
    }
    /// Two switches, sent in the order Spotify documents: clear one, then set the other.
    pub fn repeat(&self, mode: Repeat) -> Result<()> {
        let set = |name: &str, on: bool| {
            self.dispatch(json!({"type":"command","command":name,"enabled":on}))
        };
        if mode == Repeat::One {
            set("set_repeat_context", false)?;
            set("set_repeat_track", true)
        } else {
            set("set_repeat_track", false)?;
            set("set_repeat_context", mode == Repeat::All)
        }
    }
    pub fn activate(&self) -> Result<()> {
        self.dispatch(command("activate"))
    }
    pub fn play_pause(&self) -> Result<()> {
        self.dispatch(command(if self.now.borrow().status == "Playing" {
            "pause"
        } else {
            "play"
        }))
    }
    pub fn next(&self) -> Result<()> {
        self.dispatch(command("skip_next"))
    }
    pub fn prev(&self) -> Result<()> {
        self.dispatch(command("skip_prev"))
    }
    pub fn queue(&self) -> Result<()> {
        self.dispatch(json!({"type":"command","command":"get_queue","limit":20}))
    }
    pub fn set_position_ms(&self, pos: u32) -> Result<()> {
        self.dispatch(json!({"type":"command","command":"seek","position_ms":pos}))
    }
    pub fn set_volume(&self, v: u16) -> Result<()> {
        self.dispatch(
            json!({"type":"command","command":"set_volume","volume":(v as u32*100+32767)/65535}),
        )
    }
}
pub struct Engine {
    pub control: Control,
    pub now: watch::Receiver<Now>,
    pub diagnostic: watch::Receiver<Report>,
    pub queue: watch::Receiver<Vec<Item>>,
    worker: JoinHandle<()>,
    child: Option<Child>,
}
impl Engine {
    pub async fn open(audio: crate::config::Audio) -> Result<Self> {
        let (ws, child) = discover(&data_dir()?, audio).await?;
        Self::attach(ws, child).await
    }
    async fn attach(mut ws: Socket, child: Option<Child>) -> Result<Self> {
        let first = timeout(Duration::from_secs(5), ws.next())
            .await
            .ok()
            .flatten()
            .and_then(|m| m.ok())
            .ok_or(Error::Message(
                "No Soloist greeting. Restart Spotify Soloist.",
            ))?;
        let auth: Value = serde_json::from_slice(first.into_data().as_ref())?;
        if auth["type"] != "auth_state" {
            return Err(Error::Message("Expected a Spotify Soloist WebSocket."));
        }
        let mut state = Now::default();
        state.apply(&auth);
        let (updates, now) = watch::channel(state);
        let (alerts, diagnostic) = watch::channel(Report::default());
        let (list, queue) = watch::channel(Vec::new());
        let (tx, mut rx) = mpsc::channel::<Value>(16);
        let control = Control {
            tx,
            now: now.clone(),
        };
        let worker = tokio::spawn(async move {
            let mut modes = Modes::default();
            loop {
                tokio::select! {
                out=rx.recv()=>{
                let Some(v)=out else{break};
                if v["command"]=="play"&&!updates.borrow().active
                && ws.send(Message::text(command("activate").to_string())).await.is_err(){break}
                if ws.send(Message::text(v.to_string())).await.is_err(){break}
                modes.sent(&v);
                }
                msg=ws.next()=>{
                let Some(Ok(msg))=msg else{break};
                if msg.is_close(){break}
                if msg.is_ping(){if ws.flush().await.is_err(){break}continue}
                if !msg.is_text(){continue}
                let Ok(v)=serde_json::from_slice::<Value>(&msg.into_data()) else{continue};
                match v["type"].as_str().unwrap_or_default(){
                "error"=>{modes=Modes::default();let detail=v["message"].as_str().unwrap_or("Command failed").chars().take(150).collect::<String>();alerts.send_replace(Report(format!("Soloist: {detail}")));},
                "command_result"=>{
                let repeat=updates.borrow().repeat;
                if let Some(options)=modes.accepted(&v,repeat){updates.send_modify(|state|state.apply(&options));}
                alerts.send_replace(Report::default());},
                "queue_changed"=>{list.send_replace(v["upcoming"].as_array().into_iter().flatten().take(20).filter_map(|entry|Item::from_soloist(&entry["item"])).collect());},
                "auth_state"|"playback_state"|"position_sync"|"playback_changed"|"track_changed"|"device_changed"|"volume_changed"|"options_changed"=>{
                updates.send_modify(|state|state.apply(&v));
                if v["logged_in"]==false {list.send_replace(vec![]);}
                if v["logged_in"]==true {alerts.send_replace(Report::default());}
                }
                _=>{}
                }
                }
                }
            }
            alerts.send_replace(Report(
                "Soloist disconnected.".into(),
            ));
        });
        Ok(Self {
            control,
            now,
            diagnostic,
            queue,
            worker,
            child,
        })
    }
    pub fn take_child(&mut self) -> Option<Child> {
        self.child.take()
    }
    /// Stops what is left of a failed Soloist, then finds or launches a new one.
    pub async fn reopen(child: Option<Child>, audio: crate::config::Audio) -> Result<Self> {
        if let Some(mut child) = child {
            let _ = child.kill().await;
        }
        Self::open(audio).await
    }
    pub fn check(&self) -> Result<()> {
        if self.worker.is_finished() {
            Err(Error::Message("Soloist disconnected."))
        } else {
            Ok(())
        }
    }
    pub fn load(&self, uris: Vec<String>, i: usize) -> Result<()> {
        let uri = uris.get(i).ok_or(Error::Message("Select a track first."))?;
        self.control
            .dispatch(json!({"type":"command","command":"play","uri":uri}))
    }
    pub async fn close(mut self) {
        self.worker.abort();
        let _ = self.worker.await;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill().await;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    #[test]
    fn connect_metadata_and_changed_device() -> Result<()> {
        let v = json!({"device":{"name":"Kitchen","id":"one","volume_percent":40},"progress_ms":1234,"is_playing":false,"item":{"name":"Fixture","uri":"spotify:track:t","duration_ms":32000,"artists":[{"name":"A","uri":"spotify:artist:a"},{"name":"B","uri":"spotify:artist:b"}],"album":{"name":"Album"}}});
        assert!(Now::web(&v, "two").is_err());
        let n = Now::web(&v, "one")?;
        assert_eq!(n.elapsed(), 1234);
        assert_eq!(n.device, "Kitchen");
        assert_eq!(n.credits.len(), 2);
        assert_eq!(n.volume, 26214);
        Ok(())
    }
    #[test]
    fn options_survive_partial_events_and_match_connect() -> Result<()> {
        let mut n = Now::default();
        for (raw, mode, enabled) in [("context", Repeat::All, true), ("track", Repeat::One, true), ("off", Repeat::Off, false)] {
            n.apply(&json!({"type":"options_changed","options":{"shuffle":enabled,"repeat":raw}}));
            n.apply(&json!({"type":"position_sync","position":{"position_ms":700}}));
            let remote = Now::web(&json!({"device":{"id":"a"},"shuffle_state":enabled,"repeat_state":raw}), "a")?;
            assert_eq!(n.repeat, mode);
            assert_eq!(mode.state(), raw);
            assert_eq!(n.shuffle, enabled);
            assert_eq!((remote.repeat, remote.shuffle), (n.repeat, n.shuffle));
        }
        Ok(())
    }
    #[tokio::test]
    async fn accepted_modes_apply_without_options_changed() -> anyhow::Result<()> {
        timeout(Duration::from_secs(5), async {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let port = listener.local_addr()?.port();
            let (go, mut gate) = mpsc::channel::<()>(1);
            let server = tokio::spawn(async move {
                let (stream, _) = listener.accept().await?;
                let mut ws = tokio_tungstenite::accept_async(stream).await?;
                ws.send(Message::text(json!({"type":"auth_state","logged_in":true}).to_string())).await?;
                // Each round reads its commands, then sends only command_result.
                for count in [1, 1, 2, 2, 2, 2] {
                    let mut names = vec![];
                    for _ in 0..count {
                        let frame = ws.next().await.ok_or_else(|| anyhow::anyhow!("closed"))??;
                        let v: Value = serde_json::from_slice(&frame.into_data())?;
                        names.push(v["command"].clone());
                    }
                    for name in names {
                        ws.send(Message::text(json!({"type":"command_result","command":name}).to_string())).await?;
                    }
                }
                gate.recv().await;
                Ok::<_, anyhow::Error>(())
            });
            let ws = connect(port).await.ok_or_else(|| anyhow::anyhow!("mock connection failed"))?;
            let mut e = Engine::attach(ws, None).await?;
            e.control.shuffle(true)?;
            e.now.wait_for(|n| n.shuffle).await?;
            e.control.shuffle(false)?;
            e.now.wait_for(|n| !n.shuffle).await?;
            // Step the button all the way round.
            let mut mode = Repeat::Off;
            for _ in 0..3 {
                mode = mode.next();
                e.control.repeat(mode)?;
                e.now.wait_for(|n| n.repeat == mode).await?;
            }
            assert_eq!(mode, Repeat::Off);
            // Two quick clicks: only the newest value is applied.
            e.control.shuffle(false)?;
            e.control.shuffle(true)?;
            e.now.wait_for(|n| n.shuffle).await?;
            go.send(()).await?;
            server.await??;
            e.close().await;
            Ok(())
        })
        .await?
    }
    #[test]
    fn accepted_modes_wait_for_newest() {
        let mut m = Modes::default();
        let send = |on: bool| json!({"command":"set_shuffle","enabled":on});
        let ok = json!({"type":"command_result","command":"set_shuffle"});
        m.sent(&send(true));
        m.sent(&send(false));
        assert_eq!(m.accepted(&ok, Repeat::Off), None);
        assert_eq!(m.accepted(&ok, Repeat::Off), Some(json!({"options":{"shuffle":false}})));
        assert_eq!(m.accepted(&ok, Repeat::Off), None);
        m.sent(&json!({"command":"set_repeat_track","enabled":false}));
        let track = json!({"command":"set_repeat_track"});
        assert_eq!(m.accepted(&track, Repeat::One), Some(json!({"options":{"repeat":"off"}})));
    }
    #[test]
    fn activation_and_volume_events() {
        let mut n = Now::default();
        n.apply(&json!({"type":"auth_state","logged_in":true,"is_active":false}));
        assert!(n.paired && !n.active);
        n.apply(&json!({"type":"device_changed","is_active":true}));
        n.apply(&json!({"type":"volume_changed","volume":23}));
        assert!(n.active);
        assert_eq!((n.volume as u32 * 100 + 32767) / 65535, 23);
        n.apply(&json!({"type":"auth_state","logged_in":false}));
        assert!(!n.paired && !n.active);
    }
    #[test]
    fn disconnect_freezes_position() {
        let mut n = Now::default();
        n.apply(&json!({"type":"playback_state","is_active":true,"status":"playing","volume":35,"position":{"position_ms":5000}}));
        n.duration = 60000;
        n.disconnect();
        assert!(!n.active && (5000..6000).contains(&n.elapsed()));
        assert_eq!(n.volume_percent(), 35);
    }
    #[test]
    fn soloist_key_boundaries() {
        for bad in ["", "a b", "x\nextra", "ø", &"a".repeat(4097)] {
            assert!(!valid_key(bad));
        }
        assert!(valid_key(&"a".repeat(4096)));
        assert!(valid_key("a-b_C+9/="));
    }
    #[test]
    fn endpoint_only_allows_localhost() -> anyhow::Result<()> {
        let d = std::env::temp_dir().join(format!("dialtone-ws-test-{}", std::process::id()));
        std::fs::create_dir(&d)?;
        std::fs::write(d.join("ws.addr"), "0.0.0.0")?;
        std::fs::write(d.join("ws.port"), "9090\n")?;
        assert_eq!(endpoint(&d), None);
        std::fs::write(d.join("ws.addr"), "127.0.0.1\n")?;
        assert_eq!(endpoint(&d), Some(9090));
        std::fs::write(d.join("ws.port"), "0")?;
        assert_eq!(endpoint(&d), None);
        std::fs::remove_dir_all(d)?;
        Ok(())
    }
    #[tokio::test]
    async fn local_pairing_playback_and_controls() -> anyhow::Result<()> {
        timeout(Duration::from_secs(5),async{
 let listener=TcpListener::bind("127.0.0.1:0").await?;
 let port=listener.local_addr()?.port();
 let server=tokio::spawn(async move{
 let (stream,_)=listener.accept().await?;
 let mut ws=tokio_tungstenite::accept_async(stream).await?;
 let item=json!({"uri":"spotify:track:fixture","decorations":{"identity":{"name":"Fixture"},"creators":[{"entity":{"uri":"spotify:artist:a","decorations":{"identity":{"name":"Artist"}}}}],"playback":{"duration_ms":120000}}});
 for frame in [
 json!({"type":"auth_state","logged_in":false,"device_name":"Dialtone","is_active":false}),
 json!({"type":"auth_state","logged_in":true,"device_name":"Dialtone","is_active":false}),
 json!({"type":"queue_changed","upcoming":[{"item":item.clone()}]}),
 json!({"type":"playback_state","item":item,"volume":20,"status":"paused","position":{"position_ms":3000,"speed":0}})]{
 ws.send(Message::text(frame.to_string())).await?;
 }
 for expected in [command("activate"),json!({"type":"command","command":"play","uri":"spotify:track:fixture"}),json!({"type":"command","command":"seek","position_ms":10000}),json!({"type":"command","command":"set_volume","volume":50}),command("skip_next"),command("skip_prev"),json!({"type":"command","command":"add_to_queue","uri":"spotify:track:fixture"}),json!({"type":"command","command":"set_shuffle","enabled":true}),json!({"type":"command","command":"set_repeat_track","enabled":false}),json!({"type":"command","command":"set_repeat_context","enabled":true}),command("get_state")]{
 let frame=ws.next().await.ok_or_else(||anyhow::anyhow!("missing command"))??;
 assert_eq!(serde_json::from_slice::<Value>(&frame.into_data())?,expected);
 }
 Ok::<_,anyhow::Error>(())
 });
 let mut e=Engine::attach(connect(port).await.ok_or_else(||anyhow::anyhow!("mock connection failed"))?,None).await?;
 e.now.wait_for(|s|s.status=="Paused").await?;
 assert_eq!(e.now.borrow().by,"Artist");assert_eq!(e.now.borrow().artist_detail.as_ref().map(|d|d.uri.as_str()),Some("spotify:artist:a"));
 assert_eq!(e.now.borrow().elapsed(),3000);
 assert_eq!(e.queue.borrow()[0].name,"Fixture");
 e.load(vec!["spotify:track:fixture".into()],0)?;
 e.control.set_position_ms(10000)?;
 e.control.set_volume(32768)?;
 e.control.next()?;
 e.control.prev()?; e.control.add("spotify:track:fixture")?;e.control.shuffle(true)?;e.control.repeat(Repeat::All)?;e.control.refresh_state()?;
 server.await??;
 e.close().await;
 Ok::<_,anyhow::Error>(())
 }).await?
    }
}
