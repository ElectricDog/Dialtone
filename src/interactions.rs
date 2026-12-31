// Logical pixel coordinates are independent of the Windows drawing API.
pub fn ratio(start: i32, length: i32, x: i32) -> f64 {
    ((x - start) as f64 / length.max(1) as f64).clamp(0., 1.)
}
/// Space between covers. It stays the same at every window size.
const GAP: i32 = 20;
/// Fits as many covers as the width allows. Returns the columns, their spacing and the cover size.
/// Covers shrink a little to fill the row. They never spread apart.
fn covers(width: i32, largest: i32, most: i32) -> (i32, i32, i32) {
    let full = largest + GAP;
    let cols = ((width + GAP + full - 1) / full).clamp(1, most);
    let step = ((width + GAP) / cols).min(full);
    (cols, step, step - GAP)
}
pub struct Layout {
    pub cols: usize,
    pub step: i32,
    pub art: i32,
    pub pitch: i32,
    pub lines: usize,
}
pub fn layout(w: i32, h: i32, grid: bool) -> Layout {
    let available = (h - 350).max(160);
    if !grid {
        return Layout {
            cols: 1,
            step: 0,
            art: 42,
            pitch: 56,
            lines: (available / 56).max(1) as usize,
        };
    }
    let guess = ((available + 40) / 240).max(1);
    let largest = (available / guess - 64).clamp(80, 176);
    let (cols, step, art) = covers(w - 244, largest, 20);
    let pitch = art + 64;
    Layout {
        cols: cols as usize,
        step,
        art,
        pitch,
        lines: (available / pitch).max(1) as usize,
    }
}
impl Layout {
    pub fn count(&self) -> usize {
        self.cols * self.lines
    }
    pub fn track(&self) -> i32 {
        self.pitch * self.lines as i32
    }
    pub fn thumb(&self, len: usize, scroll: usize) -> (i32, i32) {
        let size = (self.track() * self.count().min(len) as i32 / len.max(1) as i32).max(12);
        let max = len.saturating_sub(self.count()).max(1);
        (
            (self.track() - size) * scroll.min(max) as i32 / max as i32,
            size,
        )
    }
    pub fn scroll_to(&self, y: i32, len: usize) -> usize {
        let size = self.thumb(len, 0).1;
        (ratio(208 + size / 2, self.track() - size, y) * len.saturating_sub(self.count()) as f64)
            .round() as usize
    }
}
#[test]
fn scroll_bounds() {
    for grid in [true, false] {
        for (w, h) in [(834, 550), (1080, 750), (1800, 1000)] {
            let g = layout(w, h, grid);
            assert!(g.count() > 0 && g.track() <= h - 350);
            assert_eq!(g.scroll_to(9999, 0), 0);
            assert_eq!(g.scroll_to(-100, 100), 0);
            assert_eq!(g.scroll_to(9999, 100), 100 - g.count());
        }
    }
}

use std::time::{Duration, Instant};
#[derive(Default)]
pub struct Volume {
    pending: Option<(u16, Instant)>,
    previous: Option<u16>,
}
impl Volume {
    pub fn displayed(&self, actual: u16) -> f64 {
        self.pending.map_or(actual, |p| p.0) as f64 / 65535.
    }
    pub fn set(&mut self, value: u16, now: Instant) {
        if value != 0 {
            self.previous = Some(value)
        }
        self.pending = Some((value, now))
    }
    pub fn toggle(&self, actual: u16) -> f64 {
        if self.displayed(actual) > 0. {
            0.
        } else {
            self.previous.unwrap_or(16384) as f64 / 65535.
        }
    }
    pub fn sync(&mut self, actual: u16, now: Instant, failed: bool) -> bool {
        if let Some((target, since)) = self.pending {
            if !failed
                && actual.abs_diff(target) > 329
                && now.duration_since(since) < Duration::from_secs(3)
            {
                return false;
            }
            self.pending = None;
            return true;
        }
        if actual != 0 {
            self.previous = Some(actual)
        }
        false
    }
}
#[test]
fn volume_ignores_late_echo() {
    let now = Instant::now();
    let mut v = Volume::default();
    v.set(40000, now);
    v.set(12000, now);
    assert!(!v.sync(40000, now, false));
    assert_eq!(v.displayed(40000), 12000. / 65535.);
    assert!(v.sync(12124, now, false));
    v.set(0, now);
    assert!(v.toggle(12124) > 0.);
    assert!(v.sync(12124, now + Duration::from_secs(4), false));
    v.set(0, now);
    assert!(v.sync(12124, now, true));
}

/// Spaces out Soloist restarts and gives up on a crash loop.
#[derive(Default)]
pub struct Backoff {
    tries: usize,
    at: Option<Instant>,
    up: Option<Instant>,
}
impl Backoff {
    const WAITS: [u64; 5] = [0, 2, 5, 15, 30];
    /// Schedules the next attempt. Returns false once attempts run out.
    pub fn failed(&mut self, now: Instant) -> bool {
        if self
            .up
            .take()
            .is_some_and(|t| now.duration_since(t) >= Duration::from_secs(60))
        {
            self.tries = 0;
        }
        self.at = Self::WAITS
            .get(self.tries)
            .map(|&s| now + Duration::from_secs(s));
        self.tries += 1;
        self.at.is_some()
    }
    pub fn due(&mut self, now: Instant) -> bool {
        let due = self.at.is_some_and(|t| now >= t);
        if due {
            self.at = None
        }
        due
    }
    pub fn recovered(&mut self, now: Instant) {
        self.up = Some(now)
    }
    pub fn retry_now(&mut self, now: Instant) {
        self.tries = 0;
        self.at = Some(now)
    }
}
#[test]
fn restarts_back_off_then_stop() {
    let mut now = Instant::now();
    let mut b = Backoff::default();
    for wait in Backoff::WAITS {
        assert!(b.failed(now));
        if wait > 0 {
            assert!(!b.due(now));
        }
        now += Duration::from_secs(wait);
        assert!(b.due(now));
        assert!(!b.due(now));
        // Dying again soon after a restart still counts toward the limit.
        b.recovered(now);
        now += Duration::from_secs(1);
    }
    assert!(!b.failed(now) && !b.due(now));
    b.retry_now(now);
    assert!(b.due(now));
    b.recovered(now);
    now += Duration::from_secs(60);
    assert!(b.failed(now) && b.due(now));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sync {
    Idle,
    Confirmed,
    Query,
    Expired,
}
/// A shuffle or repeat button. It shows the latest choice at once and never blocks another click.
pub struct Toggle<T> {
    pending: Option<(T, Instant, bool)>,
}
impl<T> Default for Toggle<T> {
    fn default() -> Self {
        Self { pending: None }
    }
}
impl<T: Copy + PartialEq> Toggle<T> {
    pub fn shown(&self, actual: T) -> T {
        self.pending.map_or(actual, |p| p.0)
    }
    pub fn set(&mut self, target: T, now: Instant) {
        self.pending = Some((target, now, false))
    }
    pub fn sync(&mut self, actual: T, now: Instant) -> Sync {
        let Some((target, since, queried)) = &mut self.pending else {
            return Sync::Idle;
        };
        let age = now.duration_since(*since);
        // Hold briefly so echoes of earlier clicks cannot flicker the button.
        if actual == *target && age >= Duration::from_millis(400) {
            self.pending = None;
            Sync::Confirmed
        } else if age >= Duration::from_secs(6) {
            self.pending = None;
            Sync::Expired
        } else if actual != *target && !*queried && age >= Duration::from_secs(1) {
            *queried = true;
            Sync::Query
        } else {
            Sync::Idle
        }
    }
}
#[test]
fn toggle_accepts_clicks_while_unconfirmed() {
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let mut t = Toggle::default();
    t.set(!t.shown(false), now);
    assert!(t.shown(false));
    // A second click before any confirmation turns it straight back off.
    t.set(!t.shown(false), at(100));
    assert!(!t.shown(false));
    // The late echo of the first click must not show.
    assert_eq!(t.sync(true, at(200)), Sync::Idle);
    assert!(!t.shown(true));
    assert_eq!(t.sync(false, at(600)), Sync::Confirmed);
}
#[test]
fn toggle_queries_once_then_reverts() {
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let mut t = Toggle::default();
    t.set(true, now);
    assert_eq!(t.sync(false, at(500)), Sync::Idle);
    assert_eq!(t.sync(false, at(1000)), Sync::Query);
    assert_eq!(t.sync(false, at(1250)), Sync::Idle);
    assert!(t.shown(false));
    assert_eq!(t.sync(false, at(6000)), Sync::Expired);
    assert!(!t.shown(false));
}

pub fn share_url(uri: &str) -> Option<String> {
    let mut parts = uri.split(':');
    if parts.next()? != "spotify" {
        return None;
    }
    let kind = parts.next()?;
    let id = parts.next()?;
    if !matches!(kind, "track" | "album" | "artist" | "playlist")
        || id.is_empty()
        || !id.bytes().all(|c| c.is_ascii_alphanumeric())
        || parts.next().is_some()
    {
        return None;
    }
    Some(format!("https://open.spotify.com/{kind}/{id}"))
}
pub fn shelf(start: usize, end: usize, visible: usize, offset: usize) -> std::ops::Range<usize> {
    let first = start + offset.min(end.saturating_sub(start + visible));
    first..end.min(first + visible)
}
#[test]
fn shelf_bounds() {
    assert_eq!(shelf(3, 10, 4, 0), 3..7);
    assert_eq!(shelf(3, 10, 4, 100), 6..10);
    assert_eq!(shelf(3, 3, 2, 5), 3..3);
    assert_eq!(shelf(3, 6, 7, 4), 3..6);
}
#[test]
fn share_only_catalog_links() {
    assert_eq!(
        share_url("spotify:track:abc123").as_deref(),
        Some("https://open.spotify.com/track/abc123")
    );
    for input in [
        "spotify:local:dir",
        "spotify:track:bad?token",
        "spotify:album:",
        "spotify:track:a:b",
        "other:artist:a",
    ] {
        assert_eq!(share_url(input), None)
    }
}

pub struct Shelves {
    pub height: i32,
    /// Covers sit beside their titles in short windows.
    pub compact: bool,
    pub count: usize,
    pub step: i32,
    pub art: i32,
}
pub fn home_layout(w: i32, h: i32) -> Shelves {
    let height = ((h - 216) / 3).clamp(85, 265);
    let compact = height < 157;
    let (count, step, art) = if compact {
        let count = ((w - 224) / 220).clamp(2, 12);
        (count, (w - 224) / count, (height - 43).min(72))
    } else {
        covers(w - 244, (height - 92).min(176), 16)
    };
    Shelves {
        height,
        compact,
        count: count as usize,
        step,
        art,
    }
}
#[test]
fn covers_stay_close() {
    for w in (834..5200).step_by(37) {
        for h in [550, 760, 1000, 1370, 2100] {
            let g = layout(w, h, true);
            assert_eq!(g.step - g.art, GAP);
            assert!(g.art >= 80 && g.art <= 176);
            assert!(g.step * g.cols as i32 <= w - 224);
            let s = home_layout(w, h);
            assert!(s.compact || s.step - s.art == GAP);
            assert!(s.step * s.count as i32 <= w - 224);
        }
    }
    // A maximised 2560 wide window used to stop at seven.
    assert_eq!(layout(2560, 1370, true).cols, 12);
}
#[test]
fn home_artwork_fits_cache() {
    for (w, h) in [(834, 550), (1080, 760), (2560, 1440)] {
        let s = home_layout(w, h);
        assert!(s.count * 3 + 1 <= dialtone::art::MOST);
        assert!(s.height * 3 + 216 <= h);
        let span = shelf(20, 40, s.count, 19);
        assert_eq!(span.end, 40);
        assert_eq!(span.len(), s.count);
    }
}
