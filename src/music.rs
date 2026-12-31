// Text-only synchronized lyric lookup. No Spotify token or audio goes to LRCLIB.
use serde::Deserialize;
use std::time::Duration;
#[derive(Default)]
pub struct Lyrics(pub Vec<(u32, String)>);
impl Lyrics {
    pub fn parse(raw: &str) -> Self {
        let mut out = Vec::new();
        let mut offset = 0i64;
        for line in raw.lines().take(4000) {
            let mut rest = line.trim().trim_start_matches('\u{feff}');
            let mut stamps = Vec::new();
            while let Some((tag, after)) = rest.strip_prefix('[').and_then(|s| s.split_once(']')) {
                rest = after;
                if let Some(s) = tag.strip_prefix("offset:") {
                    offset = s.parse::<i32>().unwrap_or_default() as i64;
                    continue;
                }
                let Some((m, s)) = tag.split_once(':') else {
                    continue;
                };
                if let (Ok(m), Ok(s)) = (m.parse::<u32>(), s.parse::<f64>())
                    && m < 1440
                    && (0.0..60.).contains(&s)
                {
                    stamps.push(m * 60000 + (s * 1000.).round() as u32);
                }
                if stamps.len() >= 16 {
                    break;
                }
            }
            let words = rest.trim().chars().take(400).collect::<String>();
            for t in stamps {
                out.push((t, words.clone()));
            }
            if out.len() >= 5000 {
                break;
            }
        }
        for (t, _) in &mut out {
            *t = (*t as i64 - offset).max(0) as u32
        }
        out.sort_by_key(|x| x.0);
        Self(out)
    }
    pub fn start(&self, line: usize) -> Option<u32> {
        self.0.get(line).map(|v| v.0)
    }
    pub fn at(&self, pos: u32) -> Option<usize> {
        self.0.partition_point(|v| v.0 <= pos).checked_sub(1)
    }
}
#[derive(Deserialize)]
struct Record {
    #[serde(rename = "syncedLyrics")]
    synced: Option<String>,
}
pub async fn lookup(
    title: String,
    artist: String,
    album: String,
    duration: u32,
) -> anyhow::Result<Lyrics> {
    let c = reqwest::Client::builder()
        .user_agent(concat!(
            "Dialtone/",
            env!("CARGO_PKG_VERSION"),
            " (https://github.com/ElectricDog/Dialtone)"
        ))
        .timeout(Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut q = vec![("track_name", title), ("artist_name", artist)];
    if !album.is_empty() {
        q.push(("album_name", album))
    }
    if duration >= 1000 {
        q.push(("duration", (duration / 1000).to_string()))
    }
    let mut r = c
        .get("https://lrclib.net/api/get")
        .query(&q)
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("LRCLIB unavailable"))?;
    anyhow::ensure!(
        r.status().is_success(),
        "No synchronized match from LRCLIB ({})",
        r.status()
    );
    let mut bytes = vec![];
    while let Some(chunk) = r
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!("Incomplete lyric response"))?
    {
        anyhow::ensure!(bytes.len() + chunk.len() <= 1_000_000, "Lyrics too large");
        bytes.extend_from_slice(&chunk);
    }
    let rec: Record = serde_json::from_slice(&bytes)?;
    let lyrics = Lyrics::parse(&rec.synced.unwrap_or_default());
    anyhow::ensure!(!lyrics.0.is_empty(), "No synchronized lyrics available");
    Ok(lyrics)
}
pub fn reorder<T>(rows: &mut Vec<T>, from: usize, to: usize) -> bool {
    if from == to || from >= rows.len() || to >= rows.len() {
        return false;
    }
    let item = rows.remove(from);
    rows.insert(to, item);
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timed_lines_and_seeks() {
        let l = Lyrics::parse("[offset:100]\n[00:03.20][00:01.1]one\n[00:02.000]two\n[bad]");
        assert_eq!(l.at(999), None);
        assert_eq!(l.at(3100), Some(2));
        assert_eq!(l.at(1900), Some(1));
        assert_eq!(l.at(1050), Some(0));
        // Jumping to a line highlights that line.
        for i in 0..3 {
            assert_eq!(l.at(l.start(i).unwrap()), Some(i));
        }
        assert_eq!(l.start(3), None);
    }
    #[test]
    fn drag_both_ways() {
        let mut r = vec![1, 2, 3];
        assert!(reorder(&mut r, 0, 2));
        assert_eq!(r, [2, 3, 1]);
        assert!(reorder(&mut r, 2, 0));
        assert!(!reorder(&mut r, 3, 0));
        assert_eq!(r, [1, 2, 3])
    }
}
