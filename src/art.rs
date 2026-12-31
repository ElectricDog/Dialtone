// Artwork has its own unauthenticated client and bounded memory budget.
// New pages supersede pending work. Pixel buffers never touch disk.
use std::{collections::VecDeque, time::Duration};
use tokio::sync::{mpsc, watch};
pub struct Tile {
    pub w: i32,
    pub h: i32,
    pub pixels: Vec<u8>,
}
type Cached = (String, Option<Tile>);
pub struct Art {
    cache: VecDeque<Cached>,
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
    let im = r.decode().ok()?.thumbnail(160, 160).into_rgba8();
    let (w, h) = im.dimensions();
    let mut pixels = im.into_raw();
    for pix in pixels.chunks_exact_mut(4) {
        pix.swap(0, 2);
    }
    Some(Tile {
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
        }
    }
    pub fn request(&mut self, urls: Vec<String>) {
        let mut missing = Vec::new();
        for url in urls.into_iter().take(26) {
            if let Some(i) = self.cache.iter().position(|e| e.0 == url) {
                if let Some(entry) = self.cache.remove(i) {
                    self.cache.push_back(entry)
                }
            } else if !missing.contains(&url) {
                missing.push(url)
            }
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
            if self.cache.len() >= 32 {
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
    }
}
