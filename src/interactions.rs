// Logical pixel coordinates are independent of the Windows drawing API.
pub fn ratio(start: i32, length: i32, x: i32) -> f64 {
    ((x - start) as f64 / length.max(1) as f64).clamp(0., 1.)
}
pub struct Layout {
    pub cols: usize,
    pub pitch: i32,
    pub lines: usize,
}
pub fn layout(w: i32, h: i32, grid: bool) -> Layout {
    let available = (h - 350).max(160);
    let cols = if grid {
        ((w - 232) / 160).clamp(3, 7) as usize
    } else {
        1
    };
    let lines = (available / if grid { 188 } else { 56 }).max(1);
    Layout {
        cols,
        pitch: if grid {
            (available / lines).min(235)
        } else {
            56
        },
        lines: lines as usize,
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

pub fn home_layout(w: i32, h: i32) -> (i32, bool, i32) {
    let height = ((h - 254) / 3).clamp(85, 265);
    let compact = height < 157;
    let count = if compact {
        ((w - 244) / 200).clamp(2, 5)
    } else {
        ((w - 244) / 150).clamp(3, 7)
    };
    (height, compact, count)
}
#[test]
fn home_artwork_fits_cache() {
    for (w, h) in [(834, 550), (1080, 760), (2560, 1440)] {
        let (height, _, count) = home_layout(w, h);
        assert!(count * 3 + 1 <= 26);
        assert!(height * 3 + 254 <= h);
        let span = shelf(20, 40, count as usize, 19);
        assert_eq!(span.end, 40);
        assert_eq!(span.len(), count as usize);
    }
}
