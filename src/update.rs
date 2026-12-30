// The updater has no access to the Spotify session. All network traffic starts
// with an explicit click, and only stable releases in the original repo qualify.
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::oneshot;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "https://api.github.com/repos/ElectricDog/Dialtone";
const MAX: u64 = 64 * 1024 * 1024;
#[derive(Deserialize)]
struct Repo {
    id: u64,
}
#[derive(Deserialize)]
struct Release {
    tag_name: String,
    prerelease: bool,
    draft: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}
pub struct Package {
    tag: String,
    url: String,
    size: u64,
    hash: String,
}
fn version(s: &str) -> Result<[u32; 3]> {
    let mut out = [0; 3];
    let mut parts = s.split('.');
    for v in &mut out {
        let p = parts.next().context("Expected a three-part version")?;
        ensure!(
            !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()),
            "Invalid version"
        );
        *v = p.parse()?;
    }
    ensure!(parts.next().is_none(), "Unexpected release suffix");
    Ok(out)
}
fn candidate(r: Release) -> Result<Option<Package>> {
    ensure!(!r.prerelease && !r.draft, "Not a stable release");
    let tag = r.tag_name;
    if version(tag.strip_prefix('v').context("Invalid release tag")?)? <= version(VERSION)? {
        return Ok(None);
    }
    let a = r
        .assets
        .into_iter()
        .find(|a| a.name == "Dialtone.exe")
        .context("No Windows release file")?;
    let url =
        format!("https://github.com/ElectricDog/Dialtone/releases/download/{tag}/Dialtone.exe");
    ensure!(
        a.browser_download_url == url && (1024..=MAX).contains(&a.size),
        "Unexpected release file"
    );
    let hash = a
        .digest
        .and_then(|s| s.strip_prefix("sha256:").map(str::to_owned))
        .context("Missing GitHub checksum")?;
    ensure!(
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid SHA-256"
    );
    Ok(Some(Package {
        tag,
        url,
        hash,
        size: a.size,
    }))
}
fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("Dialtone/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .timeout(Duration::from_secs(120))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 4
                && attempt.url().scheme() == "https"
                && matches!(
                    attempt.url().host_str(),
                    Some(
                        "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                    )
                )
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()?)
}
async fn latest() -> Result<Option<Package>> {
    let c = client()?;
    let repo = c
        .get(REPO)
        .send()
        .await?
        .error_for_status()?
        .json::<Repo>()
        .await?;
    ensure!(repo.id == 1518784150, "Unexpected GitHub repository");
    let r = c.get(format!("{REPO}/releases/latest")).send().await?;
    if r.status() == 404 {
        bail!("No stable GitHub release published yet")
    }
    candidate(r.error_for_status()?.json().await?)
}
fn verify(bytes: &[u8], p: &Package) -> Result<()> {
    ensure!(
        bytes.len() as u64 == p.size && bytes.starts_with(b"MZ"),
        "Incomplete or invalid executable"
    );
    ensure!(
        p.hash
            .eq_ignore_ascii_case(&format!("{:x}", Sha256::digest(bytes))),
        "Checksum mismatch. Installation canceled"
    );
    Ok(())
}
pub struct Staged {
    path: PathBuf,
    hash: String,
    size: u64,
}
impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
fn sibling(exe: &Path, label: &str) -> PathBuf {
    exe.with_file_name(format!(
        "Dialtone-{label}-{:016x}.exe",
        rand::random::<u64>()
    ))
}
async fn download(p: Package) -> Result<Staged> {
    let mut r = client()?.get(&p.url).send().await?.error_for_status()?;
    ensure!(r.status() == 200, "Unexpected GitHub response");
    let mut bytes = Vec::with_capacity(p.size as usize);
    while let Some(chunk) = r.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= p.size as usize,
            "Download larger than expected"
        );
        bytes.extend_from_slice(&chunk)
    }
    verify(&bytes, &p)?;
    let path = sibling(&std::env::current_exe()?, "pending");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .context("Cannot write here. Move Dialtone to a writable folder")?;
    let stage = Staged {
        path,
        hash: p.hash,
        size: p.size,
    };
    let result = file.write_all(&bytes).and_then(|_| file.sync_all());
    drop(file);
    result?;
    Ok(stage)
}
fn replace(
    stage: Staged,
    exe: &Path,
    launch: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<()> {
    let backup = sibling(exe, concat!("backup-", env!("CARGO_PKG_VERSION")));
    let f = fs::File::open(&stage.path)?;
    ensure!(f.metadata()?.len() == stage.size, "Staged file changed");
    let mut reader = std::io::Read::take(f, MAX);
    let mut hash = Sha256::new();
    std::io::copy(&mut reader, &mut hash)?;
    drop(reader);
    ensure!(
        format!("{:x}", hash.finalize()).eq_ignore_ascii_case(&stage.hash),
        "Staged file failed verification"
    );
    fs::rename(exe, &backup)
        .context("Cannot move Dialtone. Close other instances and let antivirus finish scanning")?;
    if let Err(e) = fs::rename(&stage.path, exe) {
        fs::rename(&backup, exe)
            .with_context(|| format!("Restore manually from {}", backup.display()))?;
        return Err(e.into());
    }
    if let Err(e) = launch(exe) {
        fs::rename(exe, &stage.path)
            .and_then(|_| fs::rename(&backup, exe))
            .with_context(|| format!("Restore manually from {}", backup.display()))?;
        return Err(e.into());
    }
    Ok(())
}
pub fn restart(stage: Staged) -> Result<()> {
    replace(stage, &std::env::current_exe()?, |exe| {
        std::process::Command::new(exe).spawn().map(|_| ())
    })
}
#[derive(Default)]
pub struct Updater {
    available: Option<Package>,
    pending: Option<oneshot::Receiver<Result<Outcome>>>,
    ready: Option<Staged>,
    status: String,
}
enum Outcome {
    Checked(Option<Package>),
    Downloaded(Staged),
}
impl Updater {
    pub fn label(&self) -> String {
        if self.pending.is_some() {
            return self.status.clone();
        }
        if self.ready.is_some() {
            return "Restart & install".into();
        }
        if let Some(p) = &self.available {
            return format!("Download {}", p.tag);
        }
        if self.status == "Up to date" {
            return self.status.clone();
        }
        "Check for updates".into()
    }
    pub fn click(&mut self, rt: &tokio::runtime::Runtime) -> Option<Staged> {
        if self.pending.is_some() {
            return None;
        }
        if self.ready.is_some() {
            return self.ready.take();
        }
        let p = self.available.take();
        self.status = if p.is_none() {
            "Checking…"
        } else {
            "Downloading…"
        }
        .into();
        let (tx, rx) = oneshot::channel();
        self.pending = Some(rx);
        rt.spawn(async move {
            let result = if let Some(p) = p {
                download(p).await.map(Outcome::Downloaded)
            } else {
                latest().await.map(Outcome::Checked)
            };
            let _ = tx.send(result);
        });
        None
    }
    pub fn poll(&mut self) -> Option<String> {
        let result = match self.pending.as_mut()?.try_recv() {
            Ok(r) => r,
            Err(oneshot::error::TryRecvError::Empty) => return None,
            Err(_) => Err(anyhow::anyhow!("Update task stopped")),
        };
        self.pending = None;
        self.status = match result {
            Ok(Outcome::Checked(Some(p))) => {
                let note = format!(
                    "{} available on GitHub. Click Download to verify it.",
                    p.tag
                );
                self.available = Some(p);
                note
            }
            Ok(Outcome::Checked(None)) => "Up to date".into(),
            Ok(Outcome::Downloaded(stage)) => {
                self.ready = Some(stage);
                "Verified. Restart will interrupt playback and keep a backup.".into()
            }
            Err(e) => format!("Update failed. {e}"),
        };
        Some(self.status.clone())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Vec<u8>, Release) {
        let mut b = vec![0; 2048];
        b[..2].copy_from_slice(b"MZ");
        let hash = format!("sha256:{:x}", Sha256::digest(&b));
        (b,Release{tag_name:"v99.0.0".into(),draft:false,prerelease:false,assets:vec![Asset{name:"Dialtone.exe".into(),size:2048,digest:Some(hash),browser_download_url:"https://github.com/ElectricDog/Dialtone/releases/download/v99.0.0/Dialtone.exe".into()}]})
    }
    #[test]
    fn checks_version_and_origin() -> Result<()> {
        assert!(version("1.10.0")? > version("1.9.0")?);
        assert!(version("1.5.1-beta").is_err());
        let (_, mut r) = fixture();
        r.tag_name = format!("v{VERSION}");
        assert!(candidate(r)?.is_none());
        let (_, mut r) = fixture();
        r.assets[0].browser_download_url = "https://example.org/".into();
        assert!(candidate(r).is_err());
        let (_, mut r) = fixture();
        r.assets[0].digest = None;
        assert!(candidate(r).is_err());
        Ok(())
    }
    #[test]
    fn integrity_and_rollback() -> Result<()> {
        let (mut bytes, r) = fixture();
        let p = candidate(r)?.context("candidate")?;
        verify(&bytes, &p)?;
        bytes[20] = 2;
        assert!(verify(&bytes, &p).is_err());
        bytes[20] = 0;
        let dir = std::env::temp_dir().join(format!("dialtone-test-{}", rand::random::<u64>()));
        fs::create_dir(&dir)?;
        let exe = dir.join("Dialtone.exe");
        fs::write(&exe, b"old")?;
        for success in [false, true] {
            let path = dir.join("new.exe");
            fs::write(&path, &bytes)?;
            let result = replace(
                Staged {
                    path,
                    size: p.size,
                    hash: p.hash.clone(),
                },
                &exe,
                |_| {
                    if success {
                        Ok(())
                    } else {
                        Err(std::io::Error::other("start failed"))
                    }
                },
            );
            assert_eq!(success, result.is_ok());
            assert_eq!(
                fs::read(&exe)?,
                if success { bytes.as_slice() } else { b"old" }
            );
        }
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
