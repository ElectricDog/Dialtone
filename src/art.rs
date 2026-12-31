// Artwork has its own unauthenticated client and bounded memory budget.
// New pages supersede pending work. Pixel buffers never touch disk.
use std::{collections::VecDeque, time::Duration};
use tokio::sync::{mpsc, watch};
/// The most covers one screen can ask for. Only very wide windows get close.
pub const MOST: usize = 52;
/// Covers kept for going back and forth when the screen itself needs fewer.
const KEEP: usize = 32;
pub struct Tile {
    pub w: i32,
    pub h: i32,
    pub pixels: Vec<u8>,
    /// The colour that characterises this cover, as 0xRRGGBB.
    pub tone: u32,
}
/// Finds the most vivid common hue. Grey covers return grey.
fn tone(bgra: &[u8]) -> u32 {
    let mut bins = [[0f32; 4]; 18];
    for p in bgra.chunks_exact(4).step_by(7) {
        let (b, g, r) = (p[0] as f32, p[1] as f32, p[2] as f32);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        if d < 24. || max < 40. {
            continue;
        }
        let hue = if max == r {
            ((g - b) / d).rem_euclid(6.)
        } else if max == g {
            (b - r) / d + 2.
        } else {
            (r - g) / d + 4.
        };
        let weight = d * d / max;
        let bin = &mut bins[(hue * 3.) as usize % 18];
        for (sum, v) in bin.iter_mut().zip([weight, r * weight, g * weight, b * weight]) {
            *sum += v
        }
    }
    let best = bins.iter().max_by(|a, b| a[0].total_cmp(&b[0]));
    match best {
        Some(b) if b[0] > bgra.len() as f32 / 1000. => {
            let c = |v: f32| (v / b[0]) as u32;
            c(b[1]) << 16 | c(b[2]) << 8 | c(b[3])
        }
        _ => 0x808080,
    }
}
/// Keeps a colour's hue while fixing lightness and limiting saturation, both 0 to 1.
pub fn shade(color: u32, light: f32, floor: f32, ceiling: f32) -> u32 {
    let c = [color >> 16 & 255, color >> 8 & 255, color & 255].map(|v| v as f32 / 255.);
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let (mid, half) = ((max + min) / 2., (max - min) / 2.);
    if half < 0.03 {
        let v = (light * 255.) as u32;
        return v << 16 | v << 8 | v;
    }
    let sat = (half / mid.min(1. - mid)).clamp(floor, ceiling);
    let reach = sat * light.min(1. - light);
    let out = c.map(|v| ((light + (v - mid) / half * reach).clamp(0., 1.) * 255.) as u32);
    out[0] << 16 | out[1] << 8 | out[2]
}
type Cached = (String, Option<Tile>);
pub struct Art {
    cache: VecDeque<Cached>,
    limit: usize,
    tx: watch::Sender<Vec<String>>,
    rx: mpsc::Receiver<Cached>,
}
fn allowed(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.username().is_empty()
            && u.password().is_none()
            && u.port().is_none()
            && u.host_str().is_some_and(|h| {
                h.ends_with(".scdn.co")
                    || h.ends_with(".spotifycdn.com")
                    || h.ends_with(".spotifycdn.net")
            })
    })
}
fn decode(bytes: Vec<u8>) -> Option<Tile> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(24 * 1024 * 1024);
    r.limits(limits);
    let im = r.decode().ok()?;
    // Some playlist covers are wide or tall. Keep their middle so every cover is square.
    let side = im.width().min(im.height());
    let (x, y) = ((im.width() - side) / 2, (im.height() - side) / 2);
    let im = im.crop_imm(x, y, side, side).thumbnail(160, 160).into_rgba8();
    let (w, h) = im.dimensions();
    let mut pixels = im.into_raw();
    for pix in pixels.chunks_exact_mut(4) {
        pix.swap(0, 2);
    }
    Some(Tile {
        tone: tone(&pixels),
        w: w as i32,
        h: h as i32,
        pixels,
    })
}
async fn fetch(c: &reqwest::Client, u: &str) -> Option<Tile> {
    if !allowed(u) {
        return None;
    }
    let mut r = c.get(u).send().await.ok()?.error_for_status().ok()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = r.chunk().await.ok()? {
        if bytes.len() + chunk.len() > 1_500_000 {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    tokio::task::spawn_blocking(move || decode(bytes))
        .await
        .ok()?
}
impl Art {
    pub fn new(rt: &tokio::runtime::Runtime) -> Self {
        let (tx, mut pending) = watch::channel(Vec::<String>::new());
        let (done, rx) = mpsc::channel(3);
        rt.spawn(async move {
            let Ok(c) = reqwest::Client::builder()
                .timeout(Duration::from_secs(6))
                .redirect(reqwest::redirect::Policy::none())
                .pool_max_idle_per_host(1)
                .build()
            else {
                return;
            };
            while pending.changed().await.is_ok() {
                let urls = pending.borrow_and_update().clone();
                for url in urls {
                    if pending.has_changed().unwrap_or(true) {
                        break;
                    }
                    let image = fetch(&c, &url).await;
                    if done.send((url, image)).await.is_err() {
                        return;
                    }
                }
            }
        });
        Self {
            tx,
            rx,
            cache: VecDeque::new(),
            limit: KEEP,
        }
    }
    pub fn request(&mut self, urls: Vec<String>) {
        let mut missing = Vec::new();
        // Room for this screen, and no more than usual once it is gone.
        self.limit = (urls.len().min(MOST) + 6).max(KEEP);
        for url in urls.into_iter().take(MOST) {
            if let Some(i) = self.cache.iter().position(|e| e.0 == url) {
                if let Some(entry) = self.cache.remove(i) {
                    self.cache.push_back(entry)
                }
            } else if !missing.contains(&url) {
                missing.push(url)
            }
        }
        while self.cache.len() > self.limit {
            self.cache.pop_front();
        }
        self.tx.send_if_modified(|prior| {
            if *prior == missing {
                return false;
            }
            *prior = missing;
            true
        });
    }
    /// Drop decoded covers while nothing is on screen. They reload when needed.
    pub fn release(&mut self) {
        self.request(vec![]);
        self.cache = VecDeque::new();
    }
    pub fn update(&mut self) -> bool {
        let mut dirty = false;
        while let Ok(entry) = self.rx.try_recv() {
            self.cache.retain(|e| e.0 != entry.0);
            if self.cache.len() >= self.limit {
                self.cache.pop_front();
            }
            self.cache.push_back(entry);
            dirty = true
        }
        dirty
    }
    pub fn get(&self, url: Option<&str>) -> Option<&Tile> {
        let key = url?;
        self.cache.iter().find(|v| v.0 == key)?.1.as_ref()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_artwork() {
        assert!(allowed("https://i.scdn.co/image/a"));
        assert!(!allowed("https://i.scdn.co.bad.example/a"));
        assert!(!allowed("http://localhost/"));
    }
    #[test]
    fn pixels_bounded() {
        use image::{ImageBuffer, ImageFormat, Rgb};
        let mut b = std::io::Cursor::new(Vec::new());
        ImageBuffer::from_pixel(640, 640, Rgb([10u8, 50, 90]))
            .write_to(&mut b, ImageFormat::Png)
            .expect("fixture");
        let tile = decode(b.into_inner()).expect("valid");
        assert_eq!(tile.pixels.len(), 160 * 160 * 4);
        assert_eq!(tile.pixels[0], 90);
        assert_eq!(tile.tone, 0x0a325a);
        assert_eq!(tone(&[70; 4000]), 0x808080);
    }
    #[test]
    fn shades_keep_hue() {
        let c = shade(0x0a325a, 0.75, 0.5, 0.9);
        assert!(c & 255 > c >> 8 & 255 && c >> 8 & 255 > c >> 16);
        assert_eq!(shade(0x808080, 0.5, 0.5, 0.9), 0x7f7f7f);
    }
}
