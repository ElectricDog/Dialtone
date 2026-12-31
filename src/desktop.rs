// Window handles and all GDI objects stay on the creating thread.
// The only unsafe operations are Win32 calls and the OS-provided window messages.
#[path = "smooth.rs"]
mod smooth;
#[path = "studio.rs"]
mod studio;
use dialtone::api::control::Command;
use studio::Panel;
#[path = "windows_tools.rs"]
mod windows_tools;
use dialtone::{
    api::{Api, ArtistTab, Kind, Listing, Request, View},
    auth,
    config::Config,
    player::{Engine, Now},
};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    path::PathBuf,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, watch},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, ProcessStatus::*, Threading::GetCurrentProcess},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    w,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn alert(s: &str) {
    unsafe {
        MessageBoxW(null_mut(), wide(s).as_ptr(), w!("Dialtone"), MB_ICONERROR);
    }
}
fn path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|p| PathBuf::from(p).join("Dialtone").join("client-id.txt"))
}
fn collection(i: usize) -> View {
    [
        View::Recent,
        View::RecentAlbums,
        View::RecentLists,
        View::Discover,
        View::Rediscover,
        View::Mixes,
    ][i]
        .clone()
}
fn clock(t: u32) -> String {
    format!("{}:{:02}", t / 60000, t / 1000 % 60)
}
fn mem() -> String {
    unsafe {
        let mut m: PROCESS_MEMORY_COUNTERS_EX = zeroed();
        m.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut m as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            m.cb,
        ) != 0
        {
            format!("{:.1} MB RAM", m.WorkingSetSize as f64 / 1048576.)
        } else {
            String::new()
        }
    }
}
const fn rgb(v: u32) -> u32 {
    (v & 255) << 16 | (v & 0xff00) | (v >> 16)
}
const BG: u32 = rgb(0x0e1015);
const SIDE: u32 = rgb(0x15181f);
const BOX: u32 = rgb(0x242a34);
const PALE: u32 = rgb(0xa9b4bf);
const FG: u32 = rgb(0xf1f5f7);
thread_local! {
 static THEME:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};
 static TASKBAR:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
}
fn accent_color() -> u32 {
    rgb([0x72e4b5, 0x8acbff, 0xc6adff, 0xffb589][THEME.get()])
}
fn tint() -> u32 {
    rgb([0x203c36, 0x20354a, 0x342948, 0x452f28][THEME.get()])
}

const INK: u32 = rgb(0x10271f);
const LINE: u32 = rgb(0x303740);
const GOLD: u32 = rgb(0xffc584);
const ICON: usize = 4;
const SMALL: usize = 0;
const TEXT: usize = 1;
const BOLD: usize = 2;
const TITLE: usize = 3;
struct Fonts([HFONT; 6]);
impl Fonts {
    fn new() -> Self {
        let f = |size: i32, bold: bool, symbol: bool| unsafe {
            CreateFontW(
                -size,
                0,
                0,
                0,
                if bold { 650 } else { 400 },
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                if symbol {
                    w!("Segoe MDL2 Assets")
                } else {
                    w!("Segoe UI")
                },
            )
        };
        Self([
            f(13, false, false),
            f(16, false, false),
            f(16, true, false),
            f(30, true, false),
            f(17, false, true),
            f(23, false, true),
        ])
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        for font in self.0 {
            unsafe {
                DeleteObject(font);
            }
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    Panel(Panel),
    Consent,
    Line(usize),
    Choose(usize),
    Page(bool),
    NameList,
    Cancel,
    Order,
    Update,
    Mini,
    Pin,
    Tray,
    Theme(usize),
    Shelf(usize, bool),
    AutoOutput,
    AutoLogin,
    Startup,
    CloseTray,
    Output,
    Mute,
    Favorite,
    Tab(Kind),
    Return,
    Artist(ArtistTab),
    Collection(usize),
    Audio(u8),
    OpenSpotify,
    QualityHelp,
    PlayAll,
    Add(usize),
    Album(usize),
    By(usize),
    Shuffle,
    Repeat,
    Start,
    Dashboard,
    Search,
    Nav(usize),
    Row(usize),
    Back,
    More,
    Refresh,
    Prev,
    Play,
    Next,
    Seek,
    Volume,
    Info,
    Scroll,
    CloseInfo,
    Exit,
    Login,
}
struct Paint<'a> {
    dc: HDC,
    fonts: &'a Fonts,
    zones: &'a mut Vec<(RECT, Hit)>,
    hover: Option<Hit>,
}
fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
impl Paint<'_> {
    fn fade(&self, r: RECT, from: u32, to: u32) {
        let ht = (r.bottom - r.top).max(1) as u32;
        for i in 0..ht {
            let mut c = 0;
            for b in [0, 8, 16] {
                c |= ((((from >> b) & 255) * (ht - i) + ((to >> b) & 255) * i) / ht) << b;
            }
            self.fill(rect(r.left, r.top + i as i32, r.right - r.left, 1), c, 0)
        }
    }
    fn artwork(&self, r: RECT, img: Option<&dialtone::art::Tile>, seed: &str, circle: bool) {
        let size = r.right - r.left;
        let palette = [0x336963, 0x63468a, 0x9e4e58, 0x365e91, 0xad6346, 0x676f49];
        let hash = seed
            .bytes()
            .fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize));
        let shade = rgb(palette[hash % palette.len()]);
        if let Some(img) = img {
            let scale = size as f64 / img.w.max(img.h) as f64;
            let w = (img.w as f64 * scale).round().max(1.) as i32;
            let h = (img.h as f64 * scale).round().max(1.) as i32;
            if smooth::draw(
                self.dc,
                rect(r.left + (size - w) / 2, r.top + (size - h) / 2, w, h),
                if circle && w == h { size } else { 6 },
                shade,
                Some(img),
            ) {
                return;
            }
        }
        self.fill(r, shade, if circle { size } else { 7 });
        if circle {
            let initials = seed
                .split_whitespace()
                .filter_map(|s| s.chars().next())
                .take(2)
                .collect::<String>()
                .to_uppercase();
            self.text(
                r,
                &initials,
                if size >= 75 { TITLE } else { BOLD },
                FG,
                DT_CENTER,
            );
        } else {
            self.text(
                r,
                "\u{e8d6}",
                if size >= 60 { 5 } else { ICON },
                FG,
                DT_CENTER,
            );
        }
    }
    fn fill(&self, r: RECT, color: u32, radius: i32) {
        if r.right <= r.left || r.bottom <= r.top {
            return;
        }
        if radius > 0 && smooth::draw(self.dc, r, radius, color, None) {
            return;
        }
        unsafe {
            let brush = GetStockObject(DC_BRUSH);
            let old = SelectObject(self.dc, brush);
            let pen = SelectObject(self.dc, GetStockObject(NULL_PEN));
            SetDCBrushColor(self.dc, color);
            if radius == 0 {
                FillRect(self.dc, &r, brush);
            } else {
                RoundRect(
                    self.dc,
                    r.left,
                    r.top,
                    r.right,
                    r.bottom,
                    radius * 2,
                    radius * 2,
                );
            }
            SelectObject(self.dc, pen);
            SelectObject(self.dc, old);
        }
    }
    fn text(&self, mut r: RECT, s: &str, font: usize, color: u32, align: u32) {
        if r.right <= r.left {
            return;
        }
        let mut t = wide(s);
        unsafe {
            let old = SelectObject(self.dc, self.fonts.0[font]);
            SetTextColor(self.dc, color);
            SetBkMode(self.dc, TRANSPARENT as i32);
            DrawTextW(
                self.dc,
                t.as_mut_ptr(),
                -1,
                &mut r,
                align
                    | DT_NOPREFIX
                    | DT_END_ELLIPSIS
                    | if align & DT_WORDBREAK != 0 {
                        0
                    } else {
                        DT_SINGLELINE | DT_VCENTER
                    },
            );
            SelectObject(self.dc, old);
        }
    }
    fn button(&mut self, r: RECT, action: Hit, s: &str, font: usize, primary: bool) {
        let hot = self.hover == Some(action);
        self.fill(
            r,
            match (primary, hot) {
                (true, true) => rgb(0xe5f4fa),
                (true, false) => accent_color(),
                (false, true) => rgb(0x39434b),
                _ => BOX,
            },
            if primary {
                (r.bottom - r.top + 1) / 2
            } else {
                10
            },
        );
        self.text(r, s, font, if primary { INK } else { FG }, DT_CENTER);
        self.zones.push((r, action));
    }
    fn mode(&mut self, r: RECT, hit: Hit, label: &str, mini: bool) {
        let (icon, name) = if hit == Hit::Shuffle {
            ("\u{e8b1}", "Shuffle")
        } else {
            ("\u{e8ee}", "Repeat")
        };
        let on = label != "Off";
        let hot = self.hover == Some(hit);
        let bg = match (on, hot) {
            (true, _) => accent_color(),
            (false, true) => rgb(0x39434b),
            _ => BOX,
        };
        let fg = if on { INK } else { FG };
        self.fill(r, bg, 11);
        if mini {
            let width = r.right - r.left;
            self.text(rect(r.left, r.top + 3, width, 21), icon, ICON, fg, DT_CENTER);
            self.text(rect(r.left, r.top + 24, width, 18), label, SMALL, fg, DT_CENTER);
        } else {
            self.text(rect(r.left + 5, r.top, 24, 36), icon, ICON, fg, DT_CENTER);
            self.text(rect(r.left + 29, r.top, 72, 36), &format!("{name} {label}"), SMALL, fg, DT_CENTER);
        }
        self.zones.push((r, hit));
    }
    fn slider(&mut self, r: RECT, hit: Hit, v: f64) {
        let y = (r.top + r.bottom) / 2;
        let width = r.right - r.left;
        let fill = (width as f64 * v.clamp(0., 1.)) as i32;
        self.fill(rect(r.left, y - 2, width, 5), rgb(0x424b54), 2);
        self.fill(rect(r.left, y - 2, fill, 5), accent_color(), 2);
        let d = if self.hover == Some(hit) { 7 } else { 5 };
        self.fill(
            rect(r.left + fill - d, y - d, 2 * d + 1, 2 * d + 1),
            FG,
            d + 1,
        );
        self.zones.push((r, hit));
    }
}
struct Session {
    commands: mpsc::Sender<dialtone::api::control::Task>,
    actions: mpsc::Sender<(String, Option<bool>)>,
    saved: mpsc::Receiver<(String, bool, dialtone::Result<bool>)>,
    engine: Engine,
    request: watch::Sender<Request>,
    updates: mpsc::Receiver<(Request, dialtone::Result<Listing>)>,
    worker: tokio::task::JoinHandle<()>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum SignIn {
    Restore,
    Connect,
    Switch,
}

/// Brings Soloist back after it exits, without another sign-in.
#[derive(Default)]
struct Recovery {
    down: bool,
    wait: crate::interactions::Backoff,
    task: Option<tokio::sync::oneshot::Receiver<dialtone::Result<Engine>>>,
    // The song that was playing here, and when Soloist came back.
    resume: Option<(String, u32)>,
    since: Option<Instant>,
    seek: Option<(String, u32, Instant)>,
    volume: Option<u8>,
}

struct App {
    recovery: Recovery,
    startup: bool,
    close_tray: bool,
    background: bool,
    auto_login: bool,
    memory_only: bool,
    restoring: bool,
    modes: [crate::interactions::Toggle; 2],
    studio: studio::Studio,
    updater: dialtone::update::Updater,
    restart: Option<dialtone::update::Staged>,
    update_note: String,
    mini: bool,
    pinned: bool,
    restore: Option<WINDOWPLACEMENT>,
    shelves: [usize; 3],
    secret: HWND,
    art: dialtone::art::Art,
    art_dirty: bool,
    history: Vec<Request>,
    edit: HWND,
    fonts: Fonts,
    edit_brush: HBRUSH,
    zones: Vec<(RECT, Hit)>,
    hover: Option<Hit>,
    drag: Option<(Hit, RECT, f64)>,
    runtime: Runtime,
    joining: Option<tokio::sync::oneshot::Receiver<anyhow::Result<Option<(Engine, Api)>>>>,
    live: Option<Session>,
    req: Request,
    rows: Listing,
    scroll: usize,
    selection: usize,
    visible: usize,
    volume: crate::interactions::Volume,
    audio: dialtone::config::Audio,
    auto_output: bool,
    activated_once: bool,
    checked: String,
    favorite: Option<bool>,
    saving: bool,
    now: Now,
    error: String,
    report: String,
    busy: bool,
    info: bool,
    ram: String,
    memory_at: Instant,

    width: i32,
    height: i32,
}
thread_local! {static APP:RefCell<Option<App>>=const{RefCell::new(None)};}
impl App {
    fn new(runtime: Runtime) -> Self {
        Self {
            recovery: Default::default(),
            startup: windows_tools::startup(),
            close_tray: path().is_some_and(|p| p.with_file_name("close-to-tray").exists()),
            background: false,
            modes: Default::default(),
            studio: studio::Studio::new(),
            mini: false,
            pinned: false,
            restore: None,
            shelves: [0; 3],
            updater: Default::default(),
            restart: None,
            update_note: String::new(),
            secret: null_mut(),
            art: dialtone::art::Art::new(&runtime),
            art_dirty: false,
            history: vec![],
            edit: null_mut(),
            fonts: Fonts::new(),
            edit_brush: unsafe { CreateSolidBrush(BOX) },
            zones: Vec::with_capacity(48),
            hover: None,
            drag: None,
            runtime,
            joining: None,
            live: None,
            req: Request::default(),
            rows: Listing::default(),
            scroll: 0,
            selection: 0,
            visible: 1,
            volume: Default::default(),
            audio: path()
                .map(|p| dialtone::config::Audio::read(&p.with_file_name("audio.json")))
                .unwrap_or_default(),
            restoring: false,
            memory_only: std::env::var("DIALTONE_MEMORY").as_deref() == Ok("1"),
            auto_login: !path().is_some_and(|p| p.with_file_name("manual-login").exists()),
            auto_output: path().is_some_and(|p| p.with_file_name("auto-output").exists()),
            activated_once: false,
            checked: String::new(),
            favorite: None,
            saving: false,
            now: Now::default(),
            error: String::new(),
            report: String::new(),
            busy: false,
            info: false,
            ram: mem(),
            memory_at: Instant::now(),

            width: 1040,
            height: 690,
        }
    }
    fn input(&self) -> String {
        unsafe {
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(self.edit, buf.as_mut_ptr(), 512);
            String::from_utf16_lossy(&buf[..n as usize])
                .trim()
                .to_string()
        }
    }
    fn layout(&mut self, window: HWND) {
        unsafe {
            let mut r = RECT::default();
            GetClientRect(window, &mut r);
            self.width = r.right;
            self.height = r.bottom;
            self.art_dirty = true;
            if self.mini {
                ShowWindow(self.edit, SW_HIDE);
                return;
            }
            self.visible = self.geo().count();
            self.scroll = self
                .scroll
                .min(self.rows.rows.len().saturating_sub(self.visible));

            if self.edit.is_null() {
                return;
            }
            let (x, y, w) = if self.live.is_none() {
                (self.width / 2 - 198, self.height / 2 - 77, 396)
            } else {
                (309, 24, self.width - 585)
            };
            MoveWindow(
                self.secret,
                self.width / 2 - 198,
                self.height / 2 + 8,
                396,
                24,
                1,
            );
            ShowWindow(
                self.secret,
                if self.live.is_some() || self.joining.is_some() {
                    SW_HIDE
                } else {
                    SW_SHOWNA
                },
            );
            MoveWindow(self.edit, x, y, w, 24, 1);
            ShowWindow(
                self.edit,
                if self.studio.open() || self.info || self.joining.is_some() {
                    SW_HIDE
                } else {
                    SW_SHOWNA
                },
            );
        }
    }
    fn start(&mut self, window: HWND, mode: SignIn) -> anyhow::Result<()> {
        if self.joining.is_some() {
            return Ok(());
        }
        let id = self.input();
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            if mode == SignIn::Restore {
                return Ok(());
            }
            anyhow::bail!("Paste the 32-character Client ID from your Spotify app.")
        }
        let cfg = Config::from_id(id)?;
        if mode == SignIn::Restore && cfg.ephemeral {
            return Ok(());
        }
        self.restoring = mode == SignIn::Restore;
        let audio = self.audio;
        // The network is often not up yet when Windows starts Dialtone.
        let mut patience = if self.background { 6 } else { 0 };
        let key = unsafe {
            let mut buf = zeroize::Zeroizing::new(vec![0u16; 4098]);
            let size = GetWindowTextW(self.secret, buf.as_mut_ptr(), 4098);
            SetWindowTextW(self.secret, w!(""));
            SendMessageW(self.secret, 0x00cd, 0, 0);
            zeroize::Zeroizing::new(String::from_utf16_lossy(&buf[..size as usize]))
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.error.clear();
        self.joining = Some(rx);
        self.layout(window);
        self.runtime.spawn(async move {
            let result = async {
                let api = if mode == SignIn::Restore {
                    let restored = loop {
                        match Api::restore(&cfg).await {
                            Err(dialtone::Error::Network(_)) if patience > 0 => {
                                patience -= 1;
                                tokio::time::sleep(Duration::from_secs(10)).await;
                            }
                            result => break result?,
                        }
                    };
                    let Some(saved) = restored else {
                        return Ok(None);
                    };
                    saved
                } else {
                    dialtone::player::setup(key).await?;
                    let api = Api::login(&cfg, mode == SignIn::Switch).await?;
                    // Remember the public ID even if the separate Soloist startup fails.
                    if let Some(file) = path() {
                        if let Some(dir) = file.parent() {
                            let _ = std::fs::create_dir_all(dir);
                        }
                        let _ = std::fs::write(file, &cfg.client_id);
                    }
                    api
                };
                let engine = Engine::open(audio).await?;
                Ok(Some((engine, api)))
            }
            .await;
            let _ = tx.send(result);
        });
        Ok(())
    }
    fn geo(&self) -> crate::interactions::Layout {
        crate::interactions::layout(self.width, self.height, self.req.view.grid())
    }
    fn navigate(&mut self, view: View) {
        if view != self.req.view {
            if self.history.len() >= 32 {
                self.history.remove(0);
            }
            self.history.push(self.req.clone());
        }
        self.fetch(view, 0)
    }
    fn fetch(&mut self, view: View, offset: usize) {
        self.studio.drag = None;
        self.studio.draft = false;
        if self.req.view != view {
            self.studio.naming = None
        }
        if view != View::Playlists {
            self.studio.adding = None
        }
        let req = Request { view, offset };
        if self.req != req {
            self.rows = Listing::default();
            self.scroll = 0;
            self.selection = 0;
        }
        self.req = req.clone();
        self.art_dirty = true;
        self.visible = self.geo().count();
        self.busy = true;
        self.error.clear();
        if let Some(s) = &self.live {
            if req.view == View::Queue {
                self.busy = false;
                if self.studio.remote.is_some() {
                    self.rows.rows.clear();
                    if let Err(e) = self.send_op(Command::Queue) {
                        self.error = e.to_string()
                    }
                    return;
                }
                self.rows.rows = s.engine.queue.borrow().clone();
                if let Err(e) = s.engine.control.queue() {
                    self.error = e.to_string();
                }
                return;
            }
            s.request.send_replace(req);
        }
    }
    fn recover(&mut self) -> bool {
        let now = Instant::now();
        let r = &mut self.recovery;
        let Some(s) = &mut self.live else {
            return false;
        };
        if let Some(rx) = &mut r.task {
            use tokio::sync::oneshot::error::TryRecvError;
            let result = match rx.try_recv() {
                Ok(v) => v,
                Err(TryRecvError::Empty) => return false,
                Err(_) => Err(dialtone::Error::Message("Soloist restart stopped.")),
            };
            r.task = None;
            match result {
                Ok(engine) => {
                    s.engine = engine;
                    r.down = false;
                    r.wait.recovered(now);
                    r.since = Some(now);
                    self.error.clear();
                    self.report.clear();
                    if self.studio.remote.is_none() {
                        self.now = s.engine.now.borrow().clone();
                        if self.req.view == View::Queue {
                            self.fetch(View::Queue, 0)
                        }
                    }
                }
                Err(e) => {
                    let e = e.to_string();
                    // Retrying cannot fix an expired build.
                    if e.starts_with("Your Soloist build expired") || !r.wait.failed(now) {
                        self.now.status = "Stopped";
                        self.error = format!("{e} Press play to try again.");
                    }
                }
            }
            return true;
        }
        if r.down {
            if r.wait.due(now) {
                let child = s.engine.take_child();
                let mut audio = self.audio;
                // Come back at the volume in use, not the configured starting volume.
                audio.volume = r.volume.unwrap_or(audio.volume);
                let (tx, rx) = tokio::sync::oneshot::channel();
                r.task = Some(rx);
                self.runtime.spawn(async move {
                    let _ = tx.send(Engine::reopen(child, audio).await);
                });
            }
            return false;
        }
        if self.studio.remote.is_some() || s.engine.check().is_ok() {
            return false;
        }
        r.down = true;
        r.since = None;
        // A restart that dies early has reported no song or volume yet. Keep what we knew.
        if !self.now.uri.is_empty() {
            r.volume = Some(self.now.volume_percent());
        }
        if self.now.active && self.now.status == "Playing" {
            r.resume = Some((self.now.uri.clone(), self.now.elapsed()));
        }
        self.now.disconnect();
        self.modes = Default::default();
        self.error = if r.wait.failed(now) {
            "Soloist stopped. Reconnecting…"
        } else {
            self.now.status = "Stopped";
            "Soloist keeps stopping. Press play to try again."
        }
        .into();
        true
    }
    fn resume(&mut self) {
        let r = &mut self.recovery;
        if let (Some((uri, ms, asked)), Some(s)) = (&r.seek, &self.live) {
            let ready = self.now.status == "Playing" && self.now.uri == *uri;
            if ready && self.now.elapsed() + 3000 < *ms {
                let _ = s.engine.control.set_position_ms(*ms);
            }
            if ready || asked.elapsed() >= Duration::from_secs(10) {
                r.seek = None;
            }
        }
        let Some(since) = r.since else { return };
        if self.studio.remote.is_some() || since.elapsed() >= Duration::from_secs(30) {
            r.since = None;
            r.resume = None;
            return;
        }
        // Give Soloist a moment to report whether something already plays elsewhere.
        if !self.now.paired || since.elapsed() < Duration::from_secs(2) {
            return;
        }
        r.since = None;
        let (Some((uri, ms)), Some(s)) = (r.resume.take(), &self.live) else {
            return;
        };
        if self.now.status == "Playing" {
            return;
        }
        r.seek = Some((uri.clone(), ms, Instant::now()));
        let result = if self.now.uri.is_empty() {
            s.engine.load(vec![uri], 0)
        } else {
            s.engine.control.play_pause()
        };
        if let Err(e) = result {
            self.error = e.to_string()
        }
    }
    fn tick(&mut self, window: HWND) -> bool {
        let mut dirty = false;
        if let Some(note) = self.updater.poll() {
            self.update_note = note;
            dirty = true;
        }
        if let Some(rx) = &mut self.joining {
            use tokio::sync::oneshot::error::TryRecvError;
            let res = match rx.try_recv() {
                Ok(v) => v,
                Err(TryRecvError::Empty) => return false,
                Err(_) => Err(anyhow::anyhow!("Sign-in stopped. Restart Dialtone.")),
            };
            self.joining = None;
            self.restoring = false;
            match res {
                Ok(None) => {
                    self.error = "No valid saved login. Choose Connect to sign in once.".into();
                }
                Ok(Some((engine, api))) => {
                    let (request, rx) = watch::channel(Request::default());
                    let (tx, updates) = mpsc::channel(1);
                    let (actions, requests) = mpsc::channel(8);
                    let (results, saved) = mpsc::channel(8);
                    let (commands, cmdrx) = mpsc::channel(16);
                    let worker = self
                        .runtime
                        .spawn(api.serve(rx, tx, requests, results, cmdrx));
                    self.now = engine.now.borrow().clone();
                    self.live = Some(Session {
                        commands,
                        actions,
                        saved,
                        engine,
                        request,
                        updates,
                        worker,
                    });
                    self.busy = true;
                    unsafe {
                        SetWindowTextW(self.edit, w!(""));
                        SendMessageW(
                            self.edit,
                            0x1501,
                            1,
                            w!("Search songs, artists, albums or playlists") as isize,
                        );
                        SetFocus(window);
                    }
                }
                Err(e) => self.error = e.to_string(),
            }
            self.layout(window);
            if self.live.is_none() {
                unsafe { SetFocus(self.edit); }
            }
            dirty = true;
        }
        dirty |= self.recover();
        if let Some(s) = &mut self.live {
            if self.studio.remote.is_none() && s.engine.now.has_changed().unwrap_or(false) {
                let n = s.engine.now.borrow_and_update().clone();

                if n.cover != self.now.cover {
                    self.art_dirty = true;
                    dirty = true;
                }
                if n.shuffle != self.now.shuffle
                    || n.repeat != self.now.repeat
                    || n.uri != self.now.uri
                    || n.active != self.now.active
                    || n.paired != self.now.paired
                    || n.device != self.now.device
                    || n.quality != self.now.quality
                    || n.status != self.now.status
                    || n.volume != self.now.volume
                    || n.elapsed().abs_diff(self.now.elapsed()) > 400
                {
                    dirty = true
                }
                self.now = n;
            }
            if self.studio.remote.is_none() && s.engine.diagnostic.has_changed().unwrap_or(false) {
                let report = s.engine.diagnostic.borrow_and_update();
                self.report = report.summary();
                if !self.report.is_empty() {
                    self.modes = Default::default();
                    self.volume.sync(self.now.volume, Instant::now(), true);
                }
                self.error = report.primary().into();
                dirty = true;
            }
            while let Ok((req, result)) = s.updates.try_recv() {
                if req != self.req {
                    continue;
                }
                self.busy = false;
                dirty = true;
                match result {
                    Ok(rows) => {
                        self.rows = rows;
                        self.scroll = self
                            .scroll
                            .min(self.rows.rows.len().saturating_sub(self.visible));
                        self.selection = self.selection.min(self.rows.rows.len().saturating_sub(1))
                    }
                    Err(e) => self.error = e.to_string(),
                }
            }
            if self.req.view == View::Queue
                && self.studio.remote.is_none()
                && !self.studio.draft
                && self.studio.drag.is_none()
                && s.engine.queue.has_changed().unwrap_or(false)
            {
                self.rows.rows = s.engine.queue.borrow_and_update().clone();
                self.scroll = self
                    .scroll
                    .min(self.rows.rows.len().saturating_sub(self.visible));
                self.selection = self.selection.min(self.rows.rows.len().saturating_sub(1));
                dirty = true;
            }
        }
        self.resume();
        let mut refresh_likes = false;
        if let Some(s) = &mut self.live {
            if self.studio.remote.is_none()
                && self.auto_output
                && self.now.paired
                && !self.activated_once
            {
                self.activated_once = true;
                if !self.now.active
                    && let Err(e) = s.engine.control.activate()
                {
                    self.error = e.to_string();
                    dirty = true;
                }
            }
            if self.checked != self.now.uri {
                self.saving = false;
                self.favorite = None;
                if !self.now.uri.starts_with("spotify:track:")
                    || s.actions.try_send((self.now.uri.clone(), None)).is_ok()
                {
                    self.checked = self.now.uri.clone();
                }
                dirty = true;
            }
            while let Ok((uri, write, result)) = s.saved.try_recv() {
                if !write && self.saving {
                    continue;
                }
                if uri != self.now.uri {
                    continue;
                }
                dirty = true;
                match result {
                    Ok(value) => {
                        self.favorite = Some(value);
                        refresh_likes = self.saving && self.req.view == View::Likes;
                    }
                    Err(e) => {
                        if self.saving {
                            self.error = e.to_string();
                        }
                    }
                }
                self.saving = false;
            }
        }
        if refresh_likes {
            self.fetch(View::Likes, self.req.offset);
        }
        dirty |= self
            .volume
            .sync(self.now.volume, Instant::now(), !self.now.paired);
        if self.memory_at.elapsed() >= Duration::from_secs(5) {
            let reading = mem();
            dirty |= reading != self.ram;
            self.ram = reading;
            self.memory_at = Instant::now();
        }
        dirty |= self.studio_tick(window);
        let mut refresh = false;
        for (slot, actual) in self.modes.iter_mut().zip([self.now.shuffle, self.now.repeat.enabled()]) {
            use crate::interactions::Sync;
            if !self.now.paired || self.now.status == "Disconnected" {
                dirty |= slot.shown(actual) != actual;
                slot.cancel();
                continue;
            }
            match slot.sync(actual, Instant::now()) {
                Sync::Idle => {}
                Sync::Confirmed => dirty = true,
                Sync::Query => refresh = true,
                Sync::Expired => {
                    dirty = true;
                    if self.error.is_empty() {
                        self.error = "Spotify did not apply that shuffle or repeat change. Try again.".into();
                    }
                }
            }
        }
        if refresh && self.studio.remote.is_none() && let Some(s) = &self.live
            && let Err(e) = s.engine.control.refresh_state()
        {
            self.error = e.to_string();
            dirty = true;
        }
        // Hidden in the tray: covers wait until the window is back.
        if unsafe { IsWindowVisible(window) } == 0 {
            return dirty;
        }
        if self.art_dirty || dirty {
            let mut urls = Vec::new();
            urls.extend(self.now.cover.iter().cloned());
            if !self.mini && self.req.view == View::Home {
                let (_, _, count) = crate::interactions::home_layout(self.width, self.height);
                let mut first = 0;
                for (i, last) in self.rows.sections.into_iter().enumerate() {
                    let span =
                        crate::interactions::shelf(first, last, count as usize, self.shelves[i]);
                    urls.extend(
                        self.rows.rows[span]
                            .iter()
                            .filter_map(|t| t.cover().map(str::to_owned)),
                    );
                    first = last;
                }
            } else if !self.mini {
                if let View::Open(d, _) = &self.req.view {
                    urls.extend(d.image.as_ref().or(self.rows.portrait.as_ref()).cloned())
                }
                urls.extend(
                    self.rows
                        .rows
                        .iter()
                        .skip(self.scroll)
                        .take(self.visible)
                        .filter_map(|t| t.cover().map(str::to_owned)),
                );
            }
            self.art.request(urls);
            self.art_dirty = false;
        }
        dirty | self.art.update()
    }
    fn shuffled(&self) -> bool {
        self.modes[0].shown(self.now.shuffle)
    }
    fn repeating(&self) -> bool {
        self.modes[1].shown(self.now.repeat.enabled())
    }
    fn fraction(&self, hit: Hit, default: f64) -> f64 {
        self.drag.filter(|d| d.0 == hit).map_or(default, |d| d.2)
    }
    fn draw(&mut self, dc: HDC, only_bar: bool) {
        let (w, h) = (self.width, self.height);
        let y = h - 110;
        let n = &self.now;
        let shuffle = if self.shuffled() { "On" } else { "Off" };
        let repeat = match (self.repeating(), n.repeat.enabled()) {
            (true, false) => "All",
            (false, _) => "Off",
            _ => n.repeat.label(),
        };
        let vol = self.fraction(Hit::Volume, self.volume.displayed(n.volume));
        let progress = self.fraction(Hit::Seek, n.elapsed() as f64 / n.duration.max(1) as f64);
        if only_bar {
            self.zones.retain(|(_, hit)| {
                !matches!(
                    hit,
                    Hit::Prev
                        | Hit::Play
                        | Hit::Next
                        | Hit::Seek
                        | Hit::Volume
                        | Hit::Mute
                        | Hit::Favorite
                        | Hit::Output
                        | Hit::Shuffle
                        | Hit::Repeat
                )
            })
        } else {
            self.zones.clear()
        }
        let mut p = Paint {
            dc,
            fonts: &self.fonts,
            zones: &mut self.zones,
            hover: self.hover,
        };
        if self.mini {
            p.zones.clear();
            p.fade(rect(0, 0, w, h), rgb(0x233442), BG);
            p.artwork(
                rect(14, 12, 58, 58),
                self.art.get(n.cover.as_deref()),
                &n.name,
                false,
            );
            p.text(
                rect(84, 8, w - 215, 22),
                if !self.error.is_empty() {
                    &self.error
                } else {
                    n.status
                },
                SMALL,
                if self.error.is_empty() {
                    accent_color()
                } else {
                    GOLD
                },
                0,
            );
            p.text(rect(84, 29, w - 215, 22), &n.name, BOLD, FG, 0);
            p.text(rect(84, 51, w - 215, 19), &n.by, SMALL, PALE, 0);
            p.button(
                rect(w - 119, 13, 44, 29),
                Hit::Pin,
                "Pin",
                SMALL,
                self.pinned,
            );
            p.button(rect(w - 69, 13, 55, 29), Hit::Mini, "Full", SMALL, false);
            p.button(rect(w - 119, 46, 44, 26), Hit::Tray, "Tray", SMALL, false);
            p.button(
                rect(w - 69, 46, 55, 26),
                Hit::Favorite,
                if self.saving {
                    "…"
                } else if self.favorite == Some(true) {
                    "♥"
                } else {
                    "♡"
                },
                BOLD,
                self.favorite == Some(true),
            );
            p.text(
                rect(9, 74, 51, 23),
                &clock((progress * n.duration as f64) as u32),
                SMALL,
                PALE,
                DT_CENTER,
            );
            p.slider(rect(65, 73, w - 130, 26), Hit::Seek, progress);
            p.text(
                rect(w - 60, 74, 51, 23),
                &clock(n.duration),
                SMALL,
                PALE,
                DT_CENTER,
            );
            p.mode(rect(10, 105, 40, 46), Hit::Shuffle, shuffle, true);
            p.mode(rect(187, 105, 40, 46), Hit::Repeat, repeat, true);
            for (x, hit, glyph, on) in [
                (55, Hit::Prev, "\u{e892}", false),
                (149, Hit::Next, "\u{e893}", false),
                (
                    235,
                    Hit::Mute,
                    if vol < 0.005 { "\u{e74f}" } else { "\u{e767}" },
                    false,
                ),
            ] {
                p.button(rect(x, 111, 34, 34), hit, glyph, ICON, on);
            }
            p.button(
                rect(96, 105, 46, 46),
                Hit::Play,
                if n.status == "Playing" {
                    "\u{e769}"
                } else {
                    "\u{e768}"
                },
                5,
                true,
            );
            p.slider(rect(280, 112, w - 336, 32), Hit::Volume, vol);
            p.text(
                rect(w - 49, 111, 46, 34),
                &format!("{:.0}%", vol * 100.),
                SMALL,
                FG,
                DT_CENTER,
            );
            return;
        }
        if self.studio.open() && !only_bar {
            self.studio.draw(&mut p, n, w, y);
            p.text(
                rect(25, y - 33, w - 50, 28),
                &self.error,
                SMALL,
                GOLD,
                DT_CENTER,
            );
        } else if !only_bar {
            p.fill(rect(0, 0, w, h), BG, 0);
            if self.live.is_none() {
                let x = w / 2 - 214;
                let mid = h / 2;
                p.fade(rect(0, 0, w, h), rgb(0x163733), BG);
                p.fill(rect(x - 34, mid - 250, 496, 500), SIDE, 24);
                logo(&p, x, mid - 224);
                p.text(
                    rect(x, mid - 173, 430, 44),
                    "Connect your music",
                    TITLE,
                    FG,
                    0,
                );
                if self.joining.is_some() {
                    p.text(rect(x,mid-85,425,165),if self.restoring { "Restoring your saved Spotify session…" } else { "Connecting to Spotify…\n\nApprove library access in your browser if prompted. To pair Soloist, select Dialtone in Spotify’s device picker." },TEXT,accent_color(),DT_WORDBREAK);
                    p.button(
                        rect(x, mid + 126, 128, 40),
                        Hit::Exit,
                        "Cancel",
                        BOLD,
                        false,
                    );
                } else {
                    for (t, label) in [
                        (-112, "Spotify Dashboard client ID"),
                        (-27, "Soloist API key   ·   Leave blank if already saved"),
                    ] {
                        p.text(rect(x, mid + t, 425, 22), label, SMALL, PALE, 0);
                        p.fill(rect(x, mid + t + 26, 428, 42), BOX, 10);
                    }
                    p.button(
                        rect(x, mid + 61, 428, 44),
                        Hit::Start,
                        "Connect Spotify & Soloist",
                        BOLD,
                        true,
                    );
                    p.button(
                        rect(x, mid + 116, 135, 32),
                        Hit::Dashboard,
                        "Developer portal",
                        SMALL,
                        false,
                    );
                    p.button(
                        rect(x + 146, mid + 116, 135, 32),
                        Hit::Login,
                        "Sign in again",
                        SMALL,
                        false,
                    );
                    p.button(
                        rect(x + 292, mid + 116, 136, 32),
                        Hit::Update,
                        &self.updater.label(),
                        SMALL,
                        false,
                    );
                    p.text(rect(x,mid+164,430,74),if !self.update_note.is_empty(){&self.update_note}else if self.error.is_empty(){"Use the official soloist.exe beside Dialtone. Entering a new key replaces the one saved by Soloist."}else{&self.error},TEXT,if self.error.is_empty(){PALE}else{GOLD},DT_WORDBREAK);
                }
                return;
            }
            p.fill(rect(0, 0, 190, y), SIDE, 0);
            logo(&p, 21, 22);
            p.text(rect(24, 67, 150, 23), "YOUR LIBRARY", SMALL, PALE, 0);
            for (i, (v, label, glyph)) in [
                (View::Home, "Home", "\u{e80f}"),
                (View::Discover, "Made for you", "\u{e735}"),
                (View::Likes, "Liked songs", "\u{eb51}"),
                (View::Playlists, "Playlists", "\u{e90b}"),
                (View::Albums, "Albums", "\u{e93c}"),
                (View::Queue, "Play queue", "\u{e8fd}"),
                (View::TopArtists, "Top artists", "\u{e77b}"),
                (View::TopSongs, "Top songs", "\u{e8d6}"),
                (View::Recent, "Recently played", "\u{e81c}"),
            ]
            .into_iter()
            .enumerate()
            {
                let pitch = ((y - 208) / 9).clamp(24, 46);
                let b = rect(12, 91 + i as i32 * pitch, 166, pitch - 2);
                let active = self.req.view == v
                    || v == View::Recent
                        && matches!(self.req.view, View::RecentLists | View::RecentAlbums)
                    || v == View::Discover
                        && matches!(self.req.view, View::Mixes | View::Rediscover);
                if active || p.hover == Some(Hit::Nav(i)) {
                    p.fill(b, if active { tint() } else { BOX }, 11)
                }
                let tone = if active { accent_color() } else { FG };
                p.text(rect(25, b.top, 26, pitch - 2), glyph, ICON, tone, 0);
                p.text(rect(56, b.top, 120, pitch - 2), label, BOLD, tone, 0);
                p.zones.push((b, Hit::Nav(i)));
            }
            p.fill(rect(14, y - 119, 162, 104), BOX, 13);
            p.text(
                rect(27, y - 113, 135, 27),
                if self.recovery.down && n.status == "Stopped" {
                    "○   Soloist stopped"
                } else if self.recovery.down {
                    "○   Reconnecting"
                } else if n.paired {
                    "●   Soloist online"
                } else {
                    "○   Pair Soloist"
                },
                SMALL,
                if n.paired && !self.recovery.down { accent_color() } else { GOLD },
                0,
            );
            p.text(rect(27, y - 86, 130, 22), &self.ram, SMALL, PALE, 0);
            p.button(
                rect(18, y - 60, 66, 33),
                Hit::Info,
                "Settings",
                SMALL,
                false,
            );
            p.button(rect(86, y - 60, 43, 33), Hit::Mini, "Mini", SMALL, false);
            p.button(rect(130, y - 60, 42, 33), Hit::Tray, "Tray", SMALL, false);
            let start = 216;
            let end = w - 28;
            let view = &self.req.view;
            let accent = match view {
                View::Home => 0x19594e,
                View::Discover | View::Mixes | View::Rediscover => 0x533669,
                View::Likes => 0x423769,
                View::Queue => 0x1e4654,
                View::TopArtists => 0x593658,
                View::TopSongs => 0x285050,
                View::Recent => 0x403566,
                View::Playlists => 0x1c5146,
                View::Albums => 0x644035,
                View::Search(..) => 0x323b63,
                View::Open(d, _) if d.is_artist() => 0x57354d,
                _ => 0x24564c,
            };
            p.fade(rect(190, 0, w - 190, 227), rgb(accent), BG);
            if !self.history.is_empty() {
                p.button(
                    rect(start, 17, 37, 37),
                    Hit::Return,
                    "\u{e72b}",
                    ICON,
                    false,
                )
            }
            p.fill(rect(265, 15, w - 525, 41), BOX, 20);
            p.button(
                rect(end - 218, 16, 80, 39),
                Hit::Panel(Panel::Lyrics),
                "Lyrics",
                TEXT,
                false,
            );
            p.text(rect(272, 15, 36, 41), "\u{e721}", ICON, PALE, DT_CENTER);
            p.button(
                rect(end - 130, 16, 85, 39),
                Hit::Search,
                match self.studio.naming {
                    Some(Some(_)) => "Rename",
                    Some(None) => "Create",
                    None => "Search",
                },
                BOLD,
                true,
            );
            p.button(
                rect(end - 38, 16, 38, 39),
                Hit::Refresh,
                "\u{e72c}",
                ICON,
                false,
            );
            if *view == View::Home {
                p.text(rect(start, 70, end - start - 160, 33), "Home", TITLE, FG, 0);
                p.button(
                    rect(end - 152, 70, 152, 32),
                    Hit::Collection(2),
                    "Recent playlists",
                    SMALL,
                    false,
                );
                let (height, compact, count) = crate::interactions::home_layout(w, h);
                let step = (end - start + 10) / count;
                let mut first = 0;
                for (row, (label, action)) in [
                    ("Albums in rotation", Hit::Collection(1)),
                    ("From your long-term favorites", Hit::Collection(3)),
                    ("Top artists", Hit::Nav(6)),
                ]
                .into_iter()
                .enumerate()
                {
                    let t = 111 + row as i32 * height;
                    p.text(rect(start, t, end - start - 165, 26), label, BOLD, FG, 0);
                    p.button(rect(end - 74, t, 74, 24), action, "See all", SMALL, false);
                    let last = self.rows.sections[row];
                    if first == last {
                        p.text(
                            rect(start, t + 32, end - start, 39),
                            if self.busy {
                                "Loading…"
                            } else {
                                "No listening data available yet"
                            },
                            SMALL,
                            PALE,
                            0,
                        );
                    }
                    let range =
                        crate::interactions::shelf(first, last, count as usize, self.shelves[row]);
                    self.shelves[row] = range.start - first;
                    if range.start > first {
                        p.button(
                            rect(end - 147, t, 28, 24),
                            Hit::Shelf(row, false),
                            "\u{e76b}",
                            ICON,
                            false,
                        )
                    }
                    if range.end < last {
                        p.button(
                            rect(end - 114, t, 28, 24),
                            Hit::Shelf(row, true),
                            "\u{e76c}",
                            ICON,
                            false,
                        )
                    }
                    for (j, i) in range.enumerate() {
                        let Some(item) = self.rows.rows.get(i) else {
                            continue;
                        };
                        let x = start + step * j as i32;
                        let w = step - 10;
                        let ch = height - 39;
                        let card = rect(x, t + 31, w, ch);
                        let hot = p.hover == Some(Hit::Row(i));
                        p.fill(card, if hot { BOX } else { SIDE }, 12);
                        let size = if compact {
                            (ch - 12).min(72)
                        } else {
                            (ch - 59).min(w - 20).min(160)
                        };
                        let ax = if compact { x + 6 } else { x + (w - size) / 2 };
                        p.artwork(
                            rect(ax, t + 38, size, size),
                            self.art.get(item.cover()),
                            &item.name,
                            item.uri.starts_with("spotify:artist:"),
                        );
                        let dx = if compact { size + 14 } else { 10 };
                        let dy = if compact { (ch - 40) / 2 } else { size + 10 };
                        p.text(
                            rect(x + dx, t + 31 + dy, w - dx - 8, 21),
                            &item.name,
                            BOLD,
                            if hot { accent_color() } else { FG },
                            0,
                        );
                        p.text(
                            rect(x + dx, t + 52 + dy, w - dx - 8, 18),
                            &item.caption(),
                            SMALL,
                            PALE,
                            0,
                        );
                        p.zones.push((card, Hit::Row(i)));
                    }
                    first = last;
                }
            } else {
                let mut left = start;
                let label = match view {
                    View::Open(d, _) => {
                        p.artwork(
                            rect(start, 79, 96, 96),
                            self.art
                                .get(d.image.as_deref().or(self.rows.portrait.as_deref())),
                            &d.name,
                            d.is_artist(),
                        );
                        left += 114;
                        if d.is_artist() {
                            "ARTIST"
                        } else if d.uri.starts_with("spotify:album:") {
                            "ALBUM"
                        } else {
                            "PLAYLIST"
                        }
                    }
                    View::Search(..) => "SEARCH RESULTS",
                    View::Likes => "YOUR COLLECTION",
                    View::Queue => "UP NEXT",
                    _ => "YOUR LIBRARY",
                };
                p.text(rect(left, 70, 260, 21), label, SMALL, accent_color(), 0);
                if matches!(view, View::Open(..)) {
                    p.button(
                        rect(end - 138, 69, 138, 26),
                        Hit::OpenSpotify,
                        "Open in Spotify",
                        SMALL,
                        false,
                    );
                }
                p.text(
                    rect(left, 90, end - left - 158, 44),
                    &view.name(),
                    TITLE,
                    FG,
                    0,
                );
                match view {
                    View::Search(_, kind) => {
                        for (i, k) in Kind::ALL.iter().enumerate() {
                            p.button(
                                rect(left + i as i32 * 98, 145, 91, 33),
                                Hit::Tab(*k),
                                k.label(),
                                SMALL,
                                kind == k,
                            )
                        }
                    }
                    View::Open(d, tab) if d.is_artist() => {
                        for (i, (kind, label)) in [
                            (ArtistTab::Releases, "Releases"),
                            (ArtistTab::Songs, "Songs"),
                            (ArtistTab::Featured, "Featured on"),
                            (ArtistTab::Playlists, "Playlists"),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            p.button(
                                rect(left + i as i32 * 92, 145, 87, 33),
                                Hit::Artist(kind),
                                label,
                                SMALL,
                                *tab == kind,
                            );
                        }
                    }
                    View::Recent
                    | View::RecentAlbums
                    | View::RecentLists
                    | View::Discover
                    | View::Mixes
                    | View::Rediscover => {
                        let offset = if matches!(
                            view,
                            View::Recent | View::RecentAlbums | View::RecentLists
                        ) {
                            0
                        } else {
                            3
                        };
                        for i in offset..offset + 3 {
                            let label = [
                                "Songs",
                                "Albums",
                                "Playlists",
                                "For you",
                                "Rediscover",
                                "Saved mixes",
                            ][i];
                            p.button(
                                rect(left + (i - offset) as i32 * 112, 145, 105, 33),
                                Hit::Collection(i),
                                label,
                                SMALL,
                                *view == collection(i),
                            );
                        }
                    }
                    View::Queue => {
                        p.button(
                            rect(left, 145, 112, 33),
                            Hit::Order,
                            "Play order",
                            BOLD,
                            true,
                        );
                        p.button(
                            rect(left + 122, 145, 85, 33),
                            Hit::Refresh,
                            "Reset",
                            TEXT,
                            false,
                        );
                        p.text(
                            rect(left + 220, 145, end - left - 225, 33),
                            if self.studio.draft {
                                "Edited order   ·   Starts at #1"
                            } else {
                                "Drag songs to reorder"
                            },
                            SMALL,
                            PALE,
                            0,
                        );
                    }
                    View::Playlists => {
                        if self.studio.adding.is_some() || self.studio.naming.is_some() {
                            p.button(rect(left, 145, 91, 33), Hit::Cancel, "Cancel", TEXT, false);
                            p.text(
                                rect(left + 105, 145, end - left - 110, 33),
                                if self.studio.adding.is_some() {
                                    "Select a playlist to add this song"
                                } else {
                                    "Enter a playlist name in the search box"
                                },
                                TEXT,
                                FG,
                                0,
                            )
                        } else {
                            p.button(
                                rect(left, 145, 137, 33),
                                Hit::NameList,
                                "New playlist",
                                BOLD,
                                true,
                            );
                        }
                    }
                    View::Open(d, _) if d.uri.starts_with("spotify:playlist:") => {
                        p.button(
                            rect(left, 145, 110, 33),
                            Hit::PlayAll,
                            "Play all",
                            BOLD,
                            true,
                        );
                        let naming = self.studio.naming.is_some();
                        p.button(
                            rect(left + 120, 145, 104, 33),
                            if naming { Hit::Cancel } else { Hit::NameList },
                            if naming { "Cancel" } else { "Rename" },
                            TEXT,
                            false,
                        );
                    }
                    View::Open(..) => p.button(
                        rect(left, 145, 120, 33),
                        Hit::PlayAll,
                        "Play all",
                        BOLD,
                        true,
                    ),
                    _ => p.text(
                        rect(left, 141, end - left - 160, 32),
                        match view {
                            View::TopArtists => "Your most played artists",
                            View::TopSongs => "Your most played songs",
                            View::Recent => "Your last 50 songs",

                            View::Albums => "Your saved albums",
                            _ => "Your favorites, ready to play",
                        },
                        TEXT,
                        PALE,
                        0,
                    ),
                }
                p.text(
                    rect(end - 115, 100, 112, 34),
                    &format!("Page {}", self.req.offset / view.size() + 1),
                    SMALL,
                    PALE,
                    DT_RIGHT,
                );
                if self.req.offset > 0 {
                    p.button(
                        rect(end - 83, 143, 37, 35),
                        Hit::Back,
                        "\u{e76b}",
                        ICON,
                        false,
                    )
                }
                if self.rows.more {
                    p.button(
                        rect(end - 38, 143, 37, 35),
                        Hit::More,
                        "\u{e76c}",
                        ICON,
                        false,
                    )
                }
                let geo = crate::interactions::layout(w, h, view.grid());
                let col = start + (end - start) * 54 / 100;
                if !view.grid() {
                    p.text(rect(start + 65, 181, 150, 26), "TITLE", SMALL, PALE, 0);
                    p.text(rect(col, 181, 125, 26), "ALBUM", SMALL, PALE, 0);
                    p.text(rect(end - 114, 181, 50, 26), "TIME", SMALL, PALE, DT_RIGHT);
                }
                for (j, (i, item)) in self
                    .rows
                    .rows
                    .iter()
                    .enumerate()
                    .skip(self.scroll)
                    .take(self.visible)
                    .enumerate()
                {
                    let t = 208 + (j / geo.cols) as i32 * geo.pitch;
                    let hot = p.hover == Some(Hit::Row(i));
                    let active = n.uri == item.uri;
                    let image = self.art.get(item.cover());
                    if view.grid() {
                        let cw = (end - start + 12) / geo.cols as i32;
                        let x = start + cw * (j % geo.cols) as i32;
                        let r = rect(x, t, cw - 12, geo.pitch - 10);
                        p.fill(r, if hot { rgb(0x2c333d) } else { SIDE }, 14);
                        let size = (geo.pitch - 80).min(cw - 34).min(160);
                        let artist = item.uri.starts_with("spotify:artist:");
                        p.artwork(
                            rect(x + (cw - 12 - size) / 2, t + 10, size, size),
                            image,
                            &item.name,
                            artist,
                        );
                        p.text(
                            rect(x + 11, t + size + 16, cw - 34, 23),
                            &item.name,
                            BOLD,
                            if hot { accent_color() } else { FG },
                            DT_CENTER,
                        );
                        p.text(
                            rect(x + 11, t + size + 40, cw - 34, 20),
                            &item.caption(),
                            SMALL,
                            PALE,
                            DT_CENTER,
                        );
                        p.zones.push((r, Hit::Row(i)));
                    } else {
                        let r = rect(start, t, end - start, 54);
                        if hot || active || i == self.selection {
                            p.fill(
                                r,
                                if hot {
                                    BOX
                                } else if active {
                                    rgb(0x1a332e)
                                } else {
                                    SIDE
                                },
                                9,
                            );
                        }
                        p.zones.push((r, Hit::Row(i)));
                        if self.studio.drag.is_some_and(|(_, to)| to == i) {
                            p.fill(rect(start, t, end - start, 3), accent_color(), 0)
                        }
                        p.artwork(rect(start + 9, t + 6, 42, 42), image, &item.name, false);
                        p.text(
                            rect(start + 65, t + 3, col - start - 80, 25),
                            &item.name,
                            BOLD,
                            if active { accent_color() } else { FG },
                            0,
                        );
                        let by = rect(start + 65, t + 27, col - start - 80, 23);
                        p.text(
                            by,
                            &item.artist(),
                            SMALL,
                            if p.hover == Some(Hit::By(i)) {
                                accent_color()
                            } else {
                                PALE
                            },
                            0,
                        );
                        if item.artist_detail().is_some() {
                            p.zones.push((by, Hit::By(i)))
                        }
                        let alb = rect(col, t, end - col - 135, 54);
                        p.text(
                            alb,
                            item.album(),
                            SMALL,
                            if p.hover == Some(Hit::Album(i)) {
                                accent_color()
                            } else {
                                PALE
                            },
                            0,
                        );
                        if item.album_detail().is_some() {
                            p.zones.push((alb, Hit::Album(i)))
                        }
                        p.text(
                            rect(end - 117, t, 53, 54),
                            &item.duration_ms.map(clock).unwrap_or_default(),
                            SMALL,
                            PALE,
                            DT_RIGHT,
                        );
                        if item.uri.starts_with("spotify:track:") {
                            p.button(
                                rect(end - 48, t + 10, 35, 34),
                                Hit::Add(i),
                                if *view == View::Queue { "−" } else { "+" },
                                BOLD,
                                false,
                            );
                        }
                    }
                }
                if self.rows.rows.is_empty() {
                    p.text(
                        rect(start, 226, end - start, 72),
                        if self.busy {
                            "Loading…"
                        } else if matches!(view,View::Open(d,_) if d.uri.starts_with("spotify:playlist:")) && !self.error.is_empty(){
 "Track list unavailable. Try Play all or Open in Spotify."
 } else if !self.error.is_empty() {
                            &self.error
                        } else {
                            match view {
                                View::RecentLists => {
                                    "Spotify returned no playlist sources for your recent songs."
                                }
                                View::Mixes => {
                                    "No matching mixes in the first 150 saved playlists."
                                }
                                View::Open(_, ArtistTab::Playlists) => {
                                    "No matching public This Is or Radio playlists found."
                                }
                                View::Open(_, ArtistTab::Featured) => {
                                    "No guest releases returned for this artist."
                                }
                                _ => "Nothing here yet. Try a different search or category.",
                            }
                        },
                        TEXT,
                        PALE,
                        DT_CENTER,
                    );
                }
                if self.rows.rows.len() > self.visible {
                    let track = rect(end + 6, 208, 14, geo.track());
                    let (offset, thumb) = geo.thumb(self.rows.rows.len(), self.scroll);
                    p.fill(rect(end + 10, 208, 5, geo.track()), LINE, 3);
                    p.fill(rect(end + 10, 208 + offset, 5, thumb), PALE, 3);
                    p.zones.push((track, Hit::Scroll));
                }
            }
            let note = if !self.error.is_empty() {
                &self.error
            } else if *view == View::Queue {
                "Play order starts a new list   ·   Reset reloads Spotify’s queue"
            } else if !n.paired {
                "Select Dialtone in Spotify’s device picker to pair."
            } else if self.busy {
                "Updating…"
            } else if view.grid() {
                match view {
                    View::Open(_, ArtistTab::Featured) => {
                        "Albums and singles Spotify lists under Appears On"
                    }
                    View::Open(_, ArtistTab::Playlists) => {
                        "This Is and Radio search results   ·   Check the playlist owner"
                    }
                    View::Discover => {
                        "Releases from your top artists and favorites outside your last 50 plays"
                    }
                    View::Mixes => {
                        "Mixes and recurring playlists found by name in your saved playlists"
                    }
                    View::RecentLists => "Playlists identified in your last 50 plays",
                    _ => "Select a cover to explore",
                }
            } else {
                "Click an artist to explore   ·   + adds to queue"
            };
            p.text(
                rect(start, y - 31, end - start, 27),
                note,
                SMALL,
                if self.error.is_empty() { PALE } else { GOLD },
                0,
            );
        }
        p.fill(rect(0, y, w, 110), rgb(0x1b2127), 0);
        p.fill(rect(0, y, w, 1), LINE, 0);
        let cx = w / 2;
        p.artwork(
            rect(20, y + 22, 62, 62),
            self.art.get(n.cover.as_deref()),
            &n.name,
            false,
        );
        let tw = (cx - 310).min(cx - (w / 6).min(240) - 162);
        p.text(rect(96, y + 13, tw, 22), n.status, SMALL, accent_color(), 0);
        p.text(rect(96, y + 35, tw, 27), &n.name, BOLD, FG, 0);
        p.text(rect(96, y + 62, tw, 24), &n.by, SMALL, PALE, 0);
        p.mode(rect(cx - 205, y + 14, 104, 36), Hit::Shuffle, shuffle, false);
        p.mode(rect(cx + 101, y + 14, 104, 36), Hit::Repeat, repeat, false);
        p.button(
            rect(cx - 94, y + 13, 39, 39),
            Hit::Prev,
            "\u{e892}",
            ICON,
            false,
        );
        p.button(
            rect(cx - 23, y + 9, 47, 47),
            Hit::Play,
            if n.status == "Playing" {
                "\u{e769}"
            } else {
                "\u{e768}"
            },
            5,
            true,
        );
        p.button(
            rect(cx + 55, y + 13, 39, 39),
            Hit::Next,
            "\u{e893}",
            ICON,
            false,
        );
        let span = (w / 6).min(240).min(cx - 277);
        p.text(
            rect(cx - span - 61, y + 63, 51, 28),
            &clock((progress * n.duration as f64) as u32),
            SMALL,
            PALE,
            DT_RIGHT,
        );
        p.slider(rect(cx - span, y + 63, span * 2, 28), Hit::Seek, progress);
        p.text(
            rect(cx + span + 10, y + 63, 56, 28),
            &clock(n.duration),
            SMALL,
            PALE,
            0,
        );
        p.text(
            rect(w - 209, y + 16, 32, 32),
            if vol < 0.005 { "\u{e74f}" } else { "\u{e767}" },
            ICON,
            PALE,
            DT_CENTER,
        );
        p.zones.push((rect(w - 209, y + 16, 32, 32), Hit::Mute));
        p.button(
            rect(w - 204, y + 62, 126, 31),
            Hit::Output,
            if self.studio.remote.is_some() {
                &n.device
            } else if !n.paired {
                "Pair Dialtone"
            } else if n.active {
                "Outputs  ▾"
            } else {
                "Use Dialtone"
            },
            SMALL,
            n.active,
        );
        if n.uri.starts_with("spotify:track:") {
            p.button(
                rect(w - 71, y + 62, 54, 31),
                Hit::Favorite,
                if self.saving {
                    "…"
                } else if self.favorite == Some(true) {
                    "♥"
                } else {
                    "♡"
                },
                BOLD,
                self.favorite == Some(true),
            );
        }
        p.slider(rect(w - 168, y + 16, 102, 32), Hit::Volume, vol);
        p.text(
            rect(w - 60, y + 16, 46, 32),
            &format!("{:.0}%", vol * 100.),
            SMALL,
            FG,
            DT_CENTER,
        );
        if self.info {
            p.zones.clear();
            let x = w / 2 - 289;
            let t = h / 2 - 268;
            p.fill(rect(x - 1, t - 1, 580, 538), LINE, 20);
            p.fill(rect(x, t, 578, 536), SIDE, 20);
            p.text(rect(x + 16, t + 14, 116, 42), "Settings", TITLE, FG, 0);
            p.button(
                rect(x + 135, t + 16, 93, 36),
                Hit::Panel(Panel::Blocked),
                "Blocked",
                SMALL,
                false,
            );
            p.text(
                rect(x + 229, t + 14, 90, 42),
                concat!("v", env!("CARGO_PKG_VERSION")),
                SMALL,
                PALE,
                DT_CENTER,
            );
            p.button(
                rect(x + 322, t + 16, 177, 36),
                Hit::Update,
                &self.updater.label(),
                SMALL,
                false,
            );
            p.button(
                rect(x + 512, t + 15, 42, 38),
                Hit::CloseInfo,
                "\u{e711}",
                ICON,
                false,
            );
            p.text(
                rect(x + 24, t + 66, 526, 27),
                &format!("{}   •   {}   •   {}", n.device, n.quality, self.ram),
                BOLD,
                accent_color(),
                0,
            );
            p.text(rect(x+24,t+95,532,40),"Choose quality in Spotify mobile → Connect → device settings. Lossless depends on your account and output.",SMALL,PALE,DT_WORDBREAK);
            p.button(
                rect(x + 24, t + 139, 154, 32),
                Hit::QualityHelp,
                "Audio quality guide",
                SMALL,
                false,
            );
            p.button(
                rect(x + 186, t + 139, 180, 32),
                Hit::AutoOutput,
                if self.auto_output {
                    "Local output at start   ·   On"
                } else {
                    "Local output at start   ·   Off"
                },
                SMALL,
                self.auto_output,
            );
            p.button(
                rect(x + 374, t + 139, 177, 32),
                Hit::AutoLogin,
                if self.memory_only { "Memory-only session" } else if self.auto_login { "Auto sign-in   ·   On" } else { "Auto sign-in   ·   Off" },
                SMALL,
                self.auto_login && !self.memory_only,
            );
            p.button(
                rect(x + 24, t + 177, 259, 32),
                Hit::Startup,
                if self.startup { "Start with Windows   ·   On" } else { "Start with Windows   ·   Off" },
                SMALL,
                self.startup,
            );
            p.button(
                rect(x + 292, t + 177, 259, 32),
                Hit::CloseTray,
                if self.close_tray { "Close button hides to tray   ·   On" } else { "Close button hides to tray   ·   Off" },
                SMALL,
                self.close_tray,
            );
            p.text(
                rect(x + 24, t + 220, 530, 26),
                "AUDIO   /   NEXT DIALTONE-MANAGED SOLOIST START",
                SMALL,
                accent_color(),
                0,
            );
            p.text(rect(x + 24, t + 252, 188, 30), "Normalization", BOLD, FG, 0);
            for (i, mode) in dialtone::config::Audio::MODES.iter().enumerate() {
                p.button(
                    rect(x + 211 + i as i32 * 69, t + 251, 64, 31),
                    Hit::Audio(i as u8),
                    mode,
                    SMALL,
                    i == self.audio.normal as usize,
                );
            }
            p.text(
                rect(x + 24, t + 295, 230, 31),
                "Starting volume",
                BOLD,
                FG,
                0,
            );
            p.button(
                rect(x + 401, t + 295, 40, 31),
                Hit::Audio(5),
                "−",
                BOLD,
                false,
            );
            p.text(
                rect(x + 443, t + 295, 65, 31),
                &format!("{}%", self.audio.volume),
                BOLD,
                FG,
                DT_CENTER,
            );
            p.button(
                rect(x + 510, t + 295, 40, 31),
                Hit::Audio(6),
                "+",
                BOLD,
                false,
            );
            p.text(
                rect(x + 24, t + 339, 262, 31),
                "Exclusive output",
                BOLD,
                FG,
                0,
            );
            p.button(
                rect(x + 450, t + 339, 100, 31),
                Hit::Audio(7),
                if self.audio.exclusive { "On" } else { "Off" },
                SMALL,
                self.audio.exclusive,
            );
            p.text(rect(x+24,t + 378,529,48),"Exclusive access may silence other apps. It does not raise the stream bitrate. Restart Dialtone to apply audio changes.",SMALL,PALE,DT_WORDBREAK);
            p.fill(rect(x + 24, t + 429, 530, 1), LINE, 0);
            p.text(rect(x + 24, t + 436, 126, 30), "Accent color", BOLD, FG, 0);
            for (i, name) in ["Mint", "Sky", "Iris", "Peach"].into_iter().enumerate() {
                p.button(
                    rect(x + 174 + 95 * i as i32, t + 436, 91, 30),
                    Hit::Theme(i),
                    name,
                    SMALL,
                    THEME.get() == i,
                )
            }
            let detail = if !self.update_note.is_empty() {
                &self.update_note
            } else if !self.error.is_empty() {
                &self.error
            } else if !n.paired {
                "Pair by choosing Dialtone in Spotify Connect on the same network."
            } else if !self.report.is_empty() {
                &self.report
            } else {
                "Connected. Audio settings are saved automatically."
            };
            p.text(
                rect(x + 24, t + 477, 532, 52),
                detail,
                TEXT,
                if self.error.is_empty() { PALE } else { GOLD },
                DT_WORDBREAK,
            );
        }
    }
    fn action(&mut self, hwnd: HWND, hit: Hit, v: f64) -> anyhow::Result<()> {
        if self.studio_action(hwnd, hit, v)? {
            return Ok(());
        }
        if hit != Hit::Update {
            self.update_note.clear();
        }
        match hit {
            Hit::Update => {
                if let Some(stage) = self.updater.click(&self.runtime) {
                    self.restart = Some(stage);
                    unsafe {
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    }
                }
            }
            Hit::Theme(index) => {
                let file = path()
                    .ok_or_else(|| anyhow::anyhow!("Local settings unavailable"))?
                    .with_file_name("accent");
                std::fs::write(file, index.to_string())?;
                THEME.set(index);
            }
            Hit::Shelf(row, forward) => {
                self.art_dirty = true;
                self.shelves[row] =
                    self.shelves[row].saturating_add_signed(if forward { 1 } else { -1 })
            }
            Hit::Mini | Hit::Tray | Hit::Pin => unsafe {
                PostMessageW(
                    hwnd,
                    match hit {
                        Hit::Mini => windows_tools::SWITCH,
                        Hit::Tray => windows_tools::HIDE,
                        _ => windows_tools::PIN,
                    },
                    0,
                    0,
                );
            },
            Hit::OpenSpotify => {
                if let View::Open(d, _) = &self.req.view {
                    auth::open_browser(&d.link()?)?
                }
            }
            Hit::QualityHelp => auth::open_browser(
                "https://support.spotify.com/us/article/lossless-audio-quality/",
            )?,
            Hit::Audio(i) => {
                let mut next = self.audio;
                match i {
                    0..=4 => next.normal = i,
                    5 => next.volume = next.volume.saturating_sub(5),
                    6 => next.volume = (next.volume + 5).min(100),
                    _ => next.exclusive = !next.exclusive,
                }
                let file = path()
                    .ok_or_else(|| anyhow::anyhow!("Local settings folder unavailable"))?
                    .with_file_name("audio.json");
                std::fs::write(file, serde_json::to_vec(&next)?)?;
                self.audio = next;
            }
            Hit::AutoLogin => {
                anyhow::ensure!(!self.memory_only, "Unset DIALTONE_MEMORY and restart to save your login.");
                let file = path()
                    .ok_or_else(|| anyhow::anyhow!("Local settings folder unavailable"))?
                    .with_file_name("manual-login");
                if self.auto_login {
                    std::fs::write(file, b"manual")?;
                } else if let Err(e) = std::fs::remove_file(file)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    return Err(e.into());
                }
                self.auto_login = !self.auto_login;
            }
            Hit::Startup => {
                windows_tools::set_startup(!self.startup)?;
                self.startup = !self.startup;
            }
            Hit::CloseTray => {
                let file = path()
                    .ok_or_else(|| anyhow::anyhow!("Local settings folder unavailable"))?
                    .with_file_name("close-to-tray");
                if self.close_tray {
                    std::fs::remove_file(file)?
                } else {
                    std::fs::write(file, b"on")?
                }
                self.close_tray = !self.close_tray;
            }
            Hit::AutoOutput => {
                let file = path()
                    .ok_or_else(|| anyhow::anyhow!("Local settings folder unavailable"))?
                    .with_file_name("auto-output");
                if self.auto_output {
                    std::fs::remove_file(file)?
                } else {
                    std::fs::write(file, b"on")?
                }
                self.auto_output = !self.auto_output;
                self.activated_once = false;
            }
            Hit::Mute => {
                return self.action(hwnd, Hit::Volume, self.volume.toggle(self.now.volume));
            }
            Hit::Start => self.start(hwnd, SignIn::Connect)?,
            Hit::Dashboard => auth::open_browser("https://developer.spotify.com/dashboard")?,
            Hit::Login => self.start(hwnd, SignIn::Switch)?,
            Hit::Exit => unsafe {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            },
            Hit::Info | Hit::CloseInfo => {
                self.info = hit == Hit::Info;
                self.layout(hwnd);
            }
            Hit::Nav(i) => self.navigate(
                [
                    View::Home,
                    View::Discover,
                    View::Likes,
                    View::Playlists,
                    View::Albums,
                    View::Queue,
                    View::TopArtists,
                    View::TopSongs,
                    View::Recent,
                ][i]
                    .clone(),
            ),
            Hit::Return => {
                if let Some(req) = self.history.pop() {
                    if let View::Search(q, _) = &req.view {
                        unsafe {
                            SetWindowTextW(self.edit, wide(q).as_ptr());
                        }
                    }
                    self.fetch(req.view, req.offset)
                }
            }
            Hit::Tab(k) => {
                if let View::Search(q, _) = self.req.view.clone() {
                    self.fetch(View::Search(q, k), 0)
                }
            }
            Hit::Collection(i) if self.req.view == View::Home => self.navigate(collection(i)),
            Hit::Collection(i) => self.fetch(collection(i), 0),
            Hit::Artist(songs) => {
                if let View::Open(d, _) = self.req.view.clone() {
                    self.fetch(View::Open(d, songs), 0)
                }
            }
            Hit::Row(i) if self.req.view.grid() => {
                if let Some(item) = self.rows.rows.get(i) {
                    self.navigate(View::Open(item.detail(), ArtistTab::Releases))
                }
            }
            Hit::By(i) | Hit::Album(i) => {
                if let Some(d) = self.rows.rows.get(i).and_then(|t| {
                    if hit == Hit::By(i) {
                        t.artist_detail()
                    } else {
                        t.album_detail()
                    }
                }) {
                    self.navigate(View::Open(d, ArtistTab::Releases))
                }
            }
            Hit::Back | Hit::More | Hit::Refresh => {
                let step = self.req.view.size();
                self.fetch(
                    self.req.view.clone(),
                    match hit {
                        Hit::Back => self.req.offset.saturating_sub(step),
                        Hit::More => self.req.offset + step,
                        _ => self.req.offset,
                    },
                );
            }
            Hit::Search => {
                let q = self.input();
                if !q.is_empty() {
                    self.navigate(View::Search(q, Kind::Tracks))
                } else {
                    unsafe {
                        SetFocus(self.edit);
                    }
                }
            }
            _ => {
                if let Some(s) = &self.live {
                    let sp = &s.engine.control;
                    match hit {
                        Hit::Row(i) if i < self.rows.rows.len() => {
                            self.selection = i;
                            if self.now.uri == self.rows.rows[i].uri
                                && matches!(self.now.status, "Playing" | "Paused")
                            {
                                sp.play_pause()?
                            } else {
                                self.report.clear();
                                self.error.clear();
                                s.engine.load(vec![self.rows.rows[i].uri.clone()], 0)?
                            }
                        }
                        Hit::PlayAll => {
                            if let View::Open(d, _) = &self.req.view {
                                s.engine.load(vec![d.uri.clone()], 0)?;
                            }
                        }
                        Hit::Shuffle => sp.shuffle(!self.shuffled())?,
                        Hit::Repeat => sp.repeat(!self.repeating())?,
                        Hit::Prev => sp.prev()?,
                        Hit::Next => sp.next()?,
                        Hit::Play
                            if self.now.duration == 0
                                && !self.req.view.grid()
                                && !self.rows.rows.is_empty() =>
                        {
                            return self.action(hwnd, Hit::Row(self.selection), 0.);
                        }
                        Hit::Play => sp.play_pause()?,
                        Hit::Seek if self.now.duration > 0 => sp.set_position_ms(
                            (v * self.now.duration.saturating_sub(1) as f64) as u32,
                        )?,
                        Hit::Volume => {
                            let target = (v * 65535.).round() as u16;
                            sp.set_volume(target)?;
                            self.volume.set(target, Instant::now());
                        }
                        Hit::Favorite
                            if !self.saving && self.now.uri.starts_with("spotify:track:") =>
                        {
                            s.actions
                                .try_send((
                                    self.now.uri.clone(),
                                    Some(!self.favorite.unwrap_or(false)),
                                ))
                                .map_err(|_| anyhow::anyhow!("Library busy. Try again."))?;
                            self.saving = true;
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }
    fn click(&mut self, h: HWND, k: Hit, v: f64) {
        self.zones.clear();
        if k == Hit::Play && self.recovery.down && self.studio.remote.is_none() {
            if self.recovery.task.is_none() {
                self.recovery.wait.retry_now(Instant::now());
            }
            self.now.status = "Reconnecting";
            if !self.now.uri.is_empty() {
                self.recovery.resume = Some((self.now.uri.clone(), self.now.elapsed()));
            }
            self.error = "Reconnecting to Soloist…".into();
            invalidate(h);
            return;
        }
        if matches!(k, Hit::Play | Hit::Row(_) | Hit::PlayAll | Hit::Choose(_)) {
            self.recovery.resume = None;
            self.recovery.seek = None;
        }
        let mode = match k {
            Hit::Shuffle => Some((0, !self.shuffled())),
            Hit::Repeat => Some((1, !self.repeating())),
            _ => None,
        };
        match self.action(h, k, v.clamp(0., 1.)) {
            Err(e) => self.error = e.to_string(),
            Ok(()) => {
                if let Some((i, target)) = mode {
                    self.error.clear();
                    self.modes[i].set(target, Instant::now());
                }
            }
        }
        self.hover = None;
        invalidate(h);
    }
    fn hit(&self, x: i32, y: i32) -> Option<(RECT, Hit)> {
        self.zones
            .iter()
            .rev()
            .find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
            .copied()
    }
    fn key(&mut self, h: HWND, key: usize) {
        if self.studio.open() {
            if key == 27 {
                self.click(h, Hit::Panel(Panel::Closed), 0.);
                return;
            }
            if !matches!(key, 32 | 77 | 78 | 80 | 37..=40 | 68) {
                return;
            }
        }
        if self.info {
            if key == 27 {
                self.click(h, Hit::CloseInfo, 0.)
            }
            return;
        }
        if self.live.is_none() {
            if key == 13 {
                self.click(h, Hit::Start, 0.)
            }
            return;
        }
        match key {
            113 => self.click(h, Hit::Mini, 0.),
            114 => self.click(h, Hit::Tray, 0.),
            27 if self.mini => self.click(h, Hit::Mini, 0.),
            81 if self.mini => self.click(h, Hit::Pin, 0.),
            13 | 8 | 191 | 68 | 74 | 75 if self.mini => {}
            13 => self.click(h, Hit::Row(self.selection), 0.),
            77 => self.click(h, Hit::Mute, 0.),
            68 => self.click(h, Hit::Output, 0.),
            8 => self.click(h, Hit::Return, 0.),
            32 => self.click(h, Hit::Play, 0.),
            78 => self.click(h, Hit::Next, 0.),
            80 => self.click(h, Hit::Prev, 0.),
            37 | 39 => self.click(
                h,
                Hit::Seek,
                (self.now.elapsed() as f64 + if key == 37 { -10000. } else { 10000. })
                    / self.now.duration.max(1) as f64,
            ),
            38 | 40 => self.click(
                h,
                Hit::Volume,
                self.volume.displayed(self.now.volume) + if key == 38 { 0.05 } else { -0.05 },
            ),
            74 | 75 if self.req.view != View::Home => {
                self.selection = self
                    .selection
                    .saturating_add_signed(if key == 74 { 1 } else { -1 })
                    .min(self.rows.rows.len().saturating_sub(1));
                self.art_dirty = true;
                self.scroll = self
                    .scroll
                    .min(self.selection)
                    .max((self.selection + 1).saturating_sub(self.visible));
                invalidate(h)
            }
            191 => unsafe {
                SetFocus(self.edit);
                SendMessageW(self.edit, 0xb1, 0, -1);
            },
            _ => {}
        }
    }
    fn paint(&mut self, h: HWND) {
        unsafe {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(h, &mut ps);
            let r = ps.rcPaint;
            let w = r.right - r.left;
            let ht = r.bottom - r.top;
            if w > 0 && ht > 0 {
                // Only the invalidated strip gets a temporary surface. No retained full-window texture.
                let buf = CreateCompatibleDC(dc);
                let bmp = CreateCompatibleBitmap(dc, w, ht);
                if !buf.is_null() && !bmp.is_null() {
                    let old = SelectObject(buf, bmp);
                    SetViewportOrgEx(buf, -r.left, -r.top, null_mut());
                    self.draw(
                        buf,
                        self.live.is_some() && !self.info && r.top >= self.height - 110,
                    );
                    SetViewportOrgEx(buf, 0, 0, null_mut());
                    BitBlt(dc, r.left, r.top, w, ht, buf, 0, 0, SRCCOPY);
                    SelectObject(buf, old);
                } else {
                    self.draw(dc, false)
                }
                DeleteObject(bmp);
                DeleteDC(buf);
            }
            EndPaint(h, &ps);
        }
    }
}
fn logo(p: &Paint<'_>, x: i32, y: i32) {
    unsafe {
        let icon = LoadIconW(GetModuleHandleW(null()), 101usize as *const u16);
        if !icon.is_null() {
            DrawIconEx(p.dc, x, y, icon, 34, 34, 0, null_mut(), DI_NORMAL);
        }
    }
    p.text(rect(x + 45, y, 120, 34), "DIALTONE", BOLD, FG, 0);
}
fn invalidate(h: HWND) {
    unsafe {
        InvalidateRect(h, null(), 0);
    }
}
fn fraction(r: RECT, x: i32) -> f64 {
    crate::interactions::ratio(r.left, r.right - r.left, x)
}
unsafe extern "system" fn proc(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    // Win32 may re-enter this procedure during focus/layout changes. Nested messages use default handling.
    unsafe {
        if msg == WM_DESTROY {
            windows_tools::tray(h, false);
            PostQuitMessage(0);
            return 0;
        }
        if msg == windows_tools::SWITCH {
            windows_tools::switch(h);
            return 0;
        }
        if msg == windows_tools::PIN {
            let pin = APP.with(|c| {
                let mut g = c.borrow_mut();
                let a = g.as_mut()?;
                if !a.mini {
                    return None;
                }
                a.pinned = !a.pinned;
                Some(a.pinned)
            });
            if let Some(pin) = pin {
                SetWindowPos(
                    h,
                    if pin { HWND_TOPMOST } else { HWND_NOTOPMOST },
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                invalidate(h);
            }
            return 0;
        }
        if msg == windows_tools::HIDE {
            if windows_tools::tray(h, true) {
                ShowWindow(h, SW_HIDE);
                windows_tools::sleep(h);
            } else {
                ShowWindow(h, SW_MINIMIZE);
            }
            return 0;
        }
        if msg == windows_tools::SHOW {
            windows_tools::restore(h);
            return 0;
        }
        // Explorer may not be ready for icons this early in a Windows start.
        if msg == WM_TIMER && wp == 3 {
            if IsWindowVisible(h) != 0 || windows_tools::tray(h, true) {
                KillTimer(h, 3);
            }
            return 0;
        }
        // Only the close button and Alt+F4. Quit, updates and sign-out still exit.
        if msg == WM_SYSCOMMAND
            && wp & 0xfff0 == SC_CLOSE as usize
            && APP.with(|c| {
                c.try_borrow()
                    .ok()
                    .is_some_and(|v| v.as_ref().is_some_and(|a| a.close_tray && a.live.is_some()))
            })
        {
            PostMessageW(h, windows_tools::HIDE, 0, 0);
            return 0;
        }
        if msg == windows_tools::TRAY {
            match lp as u32 {
                WM_LBUTTONUP => windows_tools::restore(h),
                WM_RBUTTONUP => {
                    let choice = windows_tools::menu(
                        h,
                        &[
                            (1, "Show Dialtone"),
                            (2, "Switch player size"),
                            (0, ""),
                            (3, "Play / pause"),
                            (4, "Previous"),
                            (5, "Next"),
                            (6, "Mute / restore"),
                            (0, ""),
                            (7, "Quit Dialtone"),
                        ],
                    );
                    match choice {
                        1 => windows_tools::restore(h),
                        2 => {
                            windows_tools::restore(h);
                            windows_tools::switch(h)
                        }
                        3..=6 => APP.with(|c| {
                            if let Some(a) = c.borrow_mut().as_mut() {
                                a.click(
                                    h,
                                    [Hit::Play, Hit::Prev, Hit::Next, Hit::Mute]
                                        [choice as usize - 3],
                                    0.,
                                )
                            }
                        }),
                        7 => {
                            PostMessageW(h, WM_CLOSE, 0, 0);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            return 0;
        }
        if msg == WM_RBUTTONUP {
            windows_tools::context(h, lp as i16 as i32, (lp >> 16) as i16 as i32);
            return 0;
        }
        if msg > 0 && msg == TASKBAR.get() && IsWindowVisible(h) == 0 {
            // Explorer restarted. Put the icon back, or show the window if that fails.
            if !windows_tools::tray(h, true) {
                windows_tools::restore(h);
            }
            return 0;
        }
        if msg == WM_GETMINMAXINFO {
            let m = &mut *(lp as *mut MINMAXINFO);
            if APP.with(|c| {
                c.try_borrow()
                    .ok()
                    .is_some_and(|v| v.as_ref().is_some_and(|a| a.mini))
            }) {
                m.ptMinTrackSize = POINT { x: 420, y: 202 };
            } else {
                m.ptMinTrackSize = POINT { x: 850, y: 590 };
            }
            return 0;
        }
        if msg == WM_ERASEBKGND {
            return 1;
        }
        let answer = APP.with(|cell| -> Option<isize> {
            let mut guard = cell.try_borrow_mut().ok()?;
            let app = guard.as_mut()?;
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            match msg {
                WM_CTLCOLOREDIT => {
                    let dc = wp as HDC;
                    SetBkColor(dc, BOX);
                    SetTextColor(dc, FG);
                    return Some(app.edit_brush as isize);
                }
                WM_SIZE => {
                    if wp != SIZE_MINIMIZED as usize {
                        app.layout(h);
                        invalidate(h)
                    }
                }
                WM_PAINT => app.paint(h),
                WM_TIMER => {
                    let full = app.tick(h);
                    if IsIconic(h) == 0 && IsWindowVisible(h) != 0 {
                        if full
                            || app.studio.panel == Panel::Lyrics
                            || (app.mini && app.now.status == "Playing")
                        {
                            invalidate(h)
                        } else if app.now.status == "Playing" && !app.info {
                            if app.mini {
                                invalidate(h)
                            } else {
                                InvalidateRect(h, &rect(0, app.height - 110, app.width, 110), 0);
                            }
                        }
                    }
                }
                WM_MOUSEMOVE if app.studio.drag.is_some() => {
                    let pitch = app.geo().pitch;
                    let count = app.rows.rows.len();
                    if y < 208 {
                        app.scroll = app.scroll.saturating_sub(1)
                    }
                    if y >= 208 + app.visible as i32 * pitch {
                        app.scroll = (app.scroll + 1).min(count.saturating_sub(app.visible))
                    }
                    let to = (app.scroll + ((y - 208).max(0) / pitch) as usize)
                        .min(count.saturating_sub(1));
                    if let Some((_, dest)) = &mut app.studio.drag {
                        *dest = to
                    }
                    invalidate(h);
                }
                WM_MOUSEMOVE => {
                    if matches!(app.drag, Some((Hit::Scroll, _, _))) {
                        app.art_dirty = true;
                        app.scroll = app.geo().scroll_to(y, app.rows.rows.len());
                        invalidate(h);
                    } else if let Some((_, r, v)) = &mut app.drag {
                        *v = fraction(*r, x);
                        if app.mini {
                            invalidate(h)
                        } else {
                            InvalidateRect(h, &rect(0, app.height - 110, app.width, 110), 0);
                        }
                    } else {
                        let hit = app.hit(x, y).map(|v| v.1);
                        if hit.is_some() {
                            SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                        }
                        if hit != app.hover {
                            app.hover = hit;
                            invalidate(h)
                        }
                    }
                }
                WM_LBUTTONDOWN => {
                    SetFocus(h);
                    if let Some((r, hit)) = app.hit(x, y) {
                        if let Hit::Row(i) = hit
                            && app.req.view == View::Queue
                        {
                            app.studio.drag = Some((i, i));
                            SetCapture(h);
                        } else if hit == Hit::Scroll {
                            app.art_dirty = true;
                            app.scroll = app.geo().scroll_to(y, app.rows.rows.len());
                            app.drag = Some((hit, r, 0.));
                            SetCapture(h);
                            invalidate(h);
                        } else if matches!(hit, Hit::Volume | Hit::Seek) {
                            app.drag = Some((hit, r, fraction(r, x)));
                            SetCapture(h);
                            invalidate(h)
                        } else {
                            app.click(h, hit, 0.)
                        }
                    }
                }
                WM_LBUTTONUP if app.studio.drag.is_some() => {
                    if let Some((from, to)) = app.studio.drag.take() {
                        ReleaseCapture();
                        if from == to {
                            app.click(h, Hit::Row(from), 0.)
                        } else if dialtone::music::reorder(&mut app.rows.rows, from, to) {
                            app.studio.draft = true;
                            app.selection = to;
                            app.art_dirty = true;
                            invalidate(h)
                        }
                    }
                }
                WM_LBUTTONUP => {
                    if let Some((hit, r, _)) = app.drag.take() {
                        ReleaseCapture();
                        app.click(h, hit, fraction(r, x))
                    }
                }
                WM_CAPTURECHANGED => {
                    app.studio.drag = None;
                    app.drag = None;
                }
                WM_MOUSEWHEEL
                    if !app.studio.open()
                        && !app.mini
                        && !app.info
                        && app.req.view != View::Home =>
                {
                    app.art_dirty = true;
                    let delta = (wp >> 16) as i16;
                    let step = app.geo().cols.max(3) as isize;
                    app.scroll = app
                        .scroll
                        .saturating_add_signed(if delta > 0 { -step } else { step })
                        .min(app.rows.rows.len().saturating_sub(app.visible));
                    invalidate(h);
                }
                WM_APPCOMMAND if app.live.is_some() => {
                    let hit = match (lp >> 16) & 0xfff {
                        11 => Hit::Next,
                        12 => Hit::Prev,
                        14 => Hit::Play,
                        _ => return None,
                    };
                    app.click(h, hit, 0.);
                    return Some(1);
                }
                WM_KEYDOWN => app.key(h, wp),
                _ => return None,
            }
            Some(0)
        });
        answer.unwrap_or_else(|| DefWindowProcW(h, msg, wp, lp))
    }
}
pub fn run() -> anyhow::Result<()> {
    let class = w!("DialtoneDesktop");
    let background = std::env::args_os().any(|arg| arg == "--background");
    // One copy at a time: a second launch brings back the first, even from the tray.
    unsafe {
        let other = FindWindowW(class, null());
        if !other.is_null() {
            if !background {
                AllowSetForegroundWindow(u32::MAX);
                PostMessageW(other, windows_tools::SHOW, 0, 0);
            }
            return Ok(());
        }
    }
    let _graphics = smooth::Graphics::start()?;
    auth::GUI.store(true, std::sync::atomic::Ordering::Relaxed);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let mut app = App::new(runtime);
    app.background = background;
    unsafe {
        TASKBAR.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        if let Some(index) = path()
            .and_then(|p| std::fs::read_to_string(p.with_file_name("accent")).ok())
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&i| i < 4)
        {
            THEME.set(index);
        }
        let inst = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            hIcon: LoadIconW(inst, 101usize as *const u16),
            lpfnWndProc: Some(proc),
            hInstance: inst,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class,
            ..zeroed()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let w = GetSystemMetrics(SM_CXSCREEN).clamp(850, 1100);
        let ht = (GetSystemMetrics(SM_CYSCREEN) - 80).clamp(590, 850);
        let h = CreateWindowExW(
            0,
            class,
            wide(concat!(
                "Dialtone Studio ",
                env!("CARGO_PKG_VERSION"),
                "  •  Spotify Soloist"
            ))
            .as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            w,
            ht,
            null_mut(),
            null_mut(),
            inst,
            null(),
        );
        if h.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let id = std::env::var("SPOTIFY_CLIENT_ID")
            .ok()
            .or_else(|| std::fs::read_to_string(path()?).ok())
            .unwrap_or_default();
        let edit = CreateWindowExW(
            0,
            w!("EDIT"),
            wide(&id).as_ptr(),
            WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            10,
            10,
            h,
            null_mut(),
            inst,
            null(),
        );
        if edit.is_null() {
            DestroyWindow(h);
            anyhow::bail!("Windows could not create the search field")
        }
        let secret = CreateWindowExW(
            0,
            w!("EDIT"),
            w!(""),
            WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32 | ES_PASSWORD as u32,
            0,
            0,
            10,
            10,
            h,
            null_mut(),
            inst,
            null(),
        );
        if secret.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        app.secret = secret;
        SendMessageW(secret, WM_SETFONT, app.fonts.0[TEXT] as usize, 1);
        SendMessageW(secret, 0x00c5, 4096, 0);
        app.edit = edit;
        SendMessageW(edit, WM_SETFONT, app.fonts.0[TEXT] as usize, 1);
        SendMessageW(edit, 0x00c5, 200, 0);
        app.layout(h);
        // Shift or --setup bypasses restore for one launch, including after an update.
        if app.auto_login
            && GetAsyncKeyState(VK_SHIFT as i32) >= 0
            && !std::env::args_os().any(|arg| arg == "--setup")
            && let Err(e) = app.start(h, SignIn::Restore)
        {
            app.error = e.to_string();
        }
        let connecting = app.joining.is_some();
        APP.with(|c| c.replace(Some(app)));
        if background {
            if !windows_tools::tray(h, true) {
                SetTimer(h, 3, 2000, None);
            }
            windows_tools::sleep(h);
        } else {
            ShowWindow(h, SW_SHOW);
            SetTimer(h, 1, 250, None);
        }
        SetFocus(if connecting { h } else { edit });
        let mut msg: MSG = zeroed();
        loop {
            let status = GetMessageW(&mut msg, null_mut(), 0, 0);
            if status <= 0 {
                break;
            }
            if (msg.hwnd == edit || msg.hwnd == secret)
                && msg.message == WM_KEYDOWN
                && matches!(msg.wParam, 9 | 13 | 27)
            {
                if msg.wParam == 9 && IsWindowVisible(secret) != 0 {
                    SetFocus(if msg.hwnd == edit { secret } else { edit });
                    continue;
                }
                SetFocus(h);
                if msg.wParam == 13 {
                    APP.with(|c| {
                        if let Some(app) = c.borrow_mut().as_mut() {
                            app.click(
                                h,
                                if app.live.is_some() {
                                    Hit::Search
                                } else {
                                    Hit::Start
                                },
                                0.,
                            )
                        }
                    })
                }
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if let Some(mut app) = APP.with(|c| c.take()) {
            DeleteObject(app.edit_brush);
            if let Some(session) = app.live.take() {
                session.worker.abort();
                app.runtime.block_on(session.engine.close());
            }
            app.runtime.shutdown_timeout(Duration::from_secs(2));
            if let Some(stage) = app.restart.take() {
                dialtone::update::restart(stage)?;
            }
        }
    }
    Ok(())
}
