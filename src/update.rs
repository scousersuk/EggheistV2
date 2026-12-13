#[allow(unused_imports)]
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use crate::data::APP_VERSION;

pub enum Phase {
    Idle,
    Checking,
    Current,
    Available { version: String, notes: String, url: String, beta: bool, sha256: String },
    Downloading { version: String, pct: f32 },
    Ready { version: String, path: PathBuf, sha256: String },
    Failed(String),
}

pub struct Updater {
    pub phase: Phase,
    pub feed_draft: String,
    rx: Option<Receiver<Msg>>,
}

enum Msg {
    Current,
    Available { version: String, notes: String, url: String, beta: bool, sha256: String },
    Progress { version: String, pct: f32 },
    Ready { version: String, path: PathBuf, sha256: String },
    Failed(String),
}

pub fn cmp_version(left: &str, right: &str) -> i32 {
    let parse = |text: &str| {
        text.trim()
            .split(|c: char| !c.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .map(|part| part.parse::<u32>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    let a = parse(left);
    let b = parse(right);
    let n = a.len().max(b.len());
    for i in 0..n {
        let av = *a.get(i).unwrap_or(&0);
        let bv = *b.get(i).unwrap_or(&0);
        if av != bv {
            return if av > bv { 1 } else { -1 };
        }
    }
    0
}

pub struct Feed {
    pub version: String,
    pub notes: String,
    pub url: String,
    pub beta: bool,
    /// Optional SHA-256 of the zip; the installer refuses a download that does not match.
    pub sha256: String,
}

pub fn parse_feed(body: &str, feed: &str) -> Result<Feed, String> {
    let value: serde_json::Value = serde_json::from_str(body).map_err(|_| "The update page was not valid.".to_string())?;
    let rust = value.get("rust").ok_or_else(|| "This site has no native app update yet.".to_string())?;
    let version = rust
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if version.is_empty() {
        return Err("The update page has no version.".into());
    }
    let notes = rust.get("notes").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let file = rust
        .get("url")
        .and_then(|v| v.as_str())
        .or_else(|| rust.get("file").and_then(|v| v.as_str()))
        .unwrap_or("heist-rust.zip");
    let url = if file.starts_with("http://") || file.starts_with("https://") {
        file.to_string()
    } else {
        format!("{}/{}", feed.trim_end_matches('/'), file.trim_start_matches('/'))
    };
    let beta = rust.get("beta").and_then(|v| v.as_bool()).unwrap_or(false)
        || version.to_ascii_lowercase().contains("beta")
        || notes.to_ascii_lowercase().contains("beta");
    let sha256 = rust.get("sha256").and_then(|v| v.as_str()).unwrap_or("").trim().to_ascii_lowercase();
    let sha256 = if sha256.len() == 64 && sha256.chars().all(|c| c.is_ascii_hexdigit()) { sha256 } else { String::new() };
    Ok(Feed { version, notes, url, beta, sha256 })
}

pub fn normalize_feed(raw: &str) -> Option<String> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    let with_scheme = if text.starts_with("http://") || text.starts_with("https://") {
        text.to_string()
    } else {
        format!("https://{text}")
    };
    let trimmed = with_scheme.trim_end_matches('/');
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return None;
    }
    Some(trimmed.to_string())
}

impl Updater {
    pub fn new(feed: &str) -> Self {
        Self { phase: Phase::Idle, feed_draft: feed.to_string(), rx: None }
    }

    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        while let Ok(msg) = rx.try_recv() {
            self.phase = match msg {
                Msg::Current => Phase::Current,
                Msg::Available { version, notes, url, beta, sha256 } => Phase::Available { version, notes, url, beta, sha256 },
                Msg::Progress { version, pct } => Phase::Downloading { version, pct },
                Msg::Ready { version, path, sha256 } => Phase::Ready { version, path, sha256 },
                Msg::Failed(text) => Phase::Failed(text),
            };
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::Checking | Phase::Downloading { .. })
    }

    pub fn check(&mut self, feed: &str) {
        if self.busy() {
            return;
        }
        let Some(feed) = normalize_feed(feed) else {
            self.phase = Phase::Failed("Enter the website address, starting with https://".into());
            return;
        };
        self.feed_draft = feed.clone();
        self.phase = Phase::Checking;
        self.rx = Some(spawn(move |tx| check_feed(&feed, &tx)));
    }

    pub fn download(&mut self) {
        let Phase::Available { version, url, sha256, .. } = &self.phase else { return };
        let (version, url, sha256) = (version.clone(), url.clone(), sha256.clone());
        self.phase = Phase::Downloading { version: version.clone(), pct: 0.0 };
        self.rx = Some(spawn(move |tx| download(&url, &version, &sha256, &tx)));
    }
}

fn spawn(work: impl FnOnce(&std::sync::mpsc::Sender<Msg>) + Send + 'static) -> Receiver<Msg> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || work(&tx));
    rx
}

fn agent() -> ureq::Agent {
    let mut builder = ureq::AgentBuilder::new();
    if let Ok(tls) = native_tls::TlsConnector::new() {
        builder = builder.tls_connector(std::sync::Arc::new(tls));
    }
    builder
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(180))
        .build()
}

fn check_feed(feed: &str, tx: &std::sync::mpsc::Sender<Msg>) {
    let url = if feed.ends_with(".json") { feed.to_string() } else { format!("{feed}/version.json") };
    let result = (|| {
        let response = agent().get(&url).call().map_err(|err| format!("Could not reach the website ({err})"))?;
        let status = response.status();
        let body = response.into_string().map_err(|_| "Could not read the update page.".to_string())?;
        let trimmed = body.trim_start();
        if status != 200 || trimmed.starts_with('<') || trimmed.starts_with("<!") {
            return Err("That website is not published, so there is no update page yet. Republish the site, then check again.".into());
        }
        let feed_info = parse_feed(body.trim_start_matches('\u{feff}'), feed.trim_end_matches("/version.json"))?;
        if cmp_version(&feed_info.version, APP_VERSION) > 0 {
            let _ = tx.send(Msg::Available {
                version: feed_info.version,
                notes: feed_info.notes,
                url: feed_info.url,
                beta: feed_info.beta,
                sha256: feed_info.sha256,
            });
        } else {
            let _ = tx.send(Msg::Current);
        }
        Ok::<(), String>(())
    })();
    if let Err(err) = result {
        let _ = tx.send(Msg::Failed(err));
    }
}

fn download(url: &str, version: &str, sha256: &str, tx: &std::sync::mpsc::Sender<Msg>) {
    let result = (|| {
        let response = agent().get(url).call().map_err(|err| format!("Download failed ({err})"))?;
        let total = response.header("content-length").and_then(|value| value.parse::<u64>().ok()).unwrap_or(0);
        let mut reader = response.into_reader();
        let mut file_path = std::env::temp_dir();
        file_path.push(format!("heist-rust-{version}.zip"));
        let mut file = File::create(&file_path).map_err(|_| "Could not save the download.".to_string())?;
        let mut got = 0u64;
        let mut buf = [0u8; 64 * 1024];
        let mut magic = [0u8; 2];
        let mut magic_len = 0usize;
        loop {
            let n = reader.read(&mut buf).map_err(|_| "The download stopped early.".to_string())?;
            if n == 0 {
                break;
            }
            if magic_len < 2 {
                let take = (2 - magic_len).min(n);
                magic[magic_len..magic_len + take].copy_from_slice(&buf[..take]);
                magic_len += take;
                if magic_len == 2 && magic != [b'P', b'K'] {
                    return Err("The website sent a page instead of the update. Republish the site, then try again.".into());
                }
            }
            file.write_all(&buf[..n]).map_err(|_| "Could not save the download.".to_string())?;
            got += n as u64;
            let pct = if total > 0 { (got as f32 / total as f32).clamp(0.0, 1.0) } else { 0.0 };
            let _ = tx.send(Msg::Progress { version: version.to_string(), pct });
        }
        file.flush().ok();
        if got < 100_000 {
            return Err("The download was too small to be the app.".into());
        }
        let _ = tx.send(Msg::Ready { version: version.to_string(), path: file_path, sha256: sha256.to_string() });
        Ok::<(), String>(())
    })();
    if let Err(err) = result {
        let _ = tx.send(Msg::Failed(err));
    }
}

pub fn install_and_restart(zip: &Path, sha256: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        return install_windows(zip, sha256);
    }
    #[cfg(not(windows))]
    {
        let _ = (zip, sha256);
        Err("Install the update on Windows.".into())
    }
}

/// PowerShell that swaps in the new version once this process has quit.
/// Every update ships the whole app folder, so this is a clean reinstall each time:
/// each top-level item in the package replaces the old one (folders are replaced, not merged).
/// Old items are moved to a backup folder first and moved back if anything fails.
/// Settings live in %APPDATA%, so they are never touched.
#[cfg(windows)]
fn installer_script(zip: &Path, sha256: &str, dest: &Path, exe: &Path, pid: u32) -> String {
    let quote = |path: &Path| format!("'{}'", path.display().to_string().replace('\'', "''"));
    let temp = std::env::temp_dir();
    const SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$log = __LOG__
$zip = __ZIP__
$dest = __DEST__
$exe = __EXE__
$unpack = __UNPACK__
$backup = Join-Path $dest '.update-backup'
$moved = @()
$added = @()
function Log($m) { Add-Content -LiteralPath $log -Value ("{0:u} {1}" -f (Get-Date), $m) }
function Rollback {
  foreach ($name in $added) { Remove-Item -LiteralPath (Join-Path $dest $name) -Recurse -Force -ErrorAction SilentlyContinue }
  foreach ($name in $moved) {
    $target = Join-Path $dest $name
    if (Test-Path -LiteralPath $target) { Remove-Item -LiteralPath $target -Recurse -Force -ErrorAction SilentlyContinue }
    Move-Item -LiteralPath (Join-Path $backup $name) -Destination $target -Force
  }
}
try {
  Log 'starting'
  $deadline = (Get-Date).AddSeconds(15)
  while ((Get-Process -Id __PID__ -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 300 }
  Stop-Process -Id __PID__ -Force -ErrorAction SilentlyContinue
  Start-Sleep -Milliseconds 400
  $want = '__SHA__'
  if ($want -ne '') {
    $got = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash
    if ($got -ne $want) { throw 'The download is damaged (its checksum does not match). Check for updates again.' }
  }
  if (Test-Path -LiteralPath $unpack) { Remove-Item -LiteralPath $unpack -Recurse -Force }
  New-Item -ItemType Directory -Path $unpack | Out-Null
  Expand-Archive -LiteralPath $zip -DestinationPath $unpack -Force
  $program = Get-ChildItem -LiteralPath $unpack -Recurse -Filter 'AniimoChaosEggHeistMaps.exe' | Select-Object -First 1
  if (-not $program) { throw 'The update archive did not contain the program.' }
  $root = $program.DirectoryName
  if (Test-Path -LiteralPath $backup) { Remove-Item -LiteralPath $backup -Recurse -Force }
  New-Item -ItemType Directory -Path $backup | Out-Null
  foreach ($item in Get-ChildItem -LiteralPath $root -Force) {
    $target = Join-Path $dest $item.Name
    if (Test-Path -LiteralPath $target) {
      Move-Item -LiteralPath $target -Destination (Join-Path $backup $item.Name) -Force
      $moved += $item.Name
    } else {
      $added += $item.Name
    }
    Copy-Item -LiteralPath $item.FullName -Destination $target -Recurse -Force
  }
  Start-Process -FilePath $exe -WorkingDirectory $dest
  Remove-Item -LiteralPath $backup -Recurse -Force -ErrorAction SilentlyContinue
  Remove-Item -LiteralPath $zip -Force -ErrorAction SilentlyContinue
  Remove-Item -LiteralPath $unpack -Recurse -Force -ErrorAction SilentlyContinue
  Log 'done'
} catch {
  $why = $_.Exception.Message
  Log "failed: $why"
  try { Rollback; Log 'rolled back' } catch { Log ("rollback failed: " + $_.Exception.Message) }
  $sh = New-Object -ComObject Wscript.Shell
  $sh.Popup("The update could not be installed, so the old version was kept.`n`n$why`n`nDetails: $log", 0, 'Egg heist maps', 16) | Out-Null
  if (Test-Path -LiteralPath $exe) { Start-Process -FilePath $exe -WorkingDirectory $dest }
}
"#;
    SCRIPT
        .replace("__LOG__", &quote(&temp.join("heist-update.log")))
        .replace("__ZIP__", &quote(zip))
        .replace("__DEST__", &quote(dest))
        .replace("__EXE__", &quote(exe))
        .replace("__UNPACK__", &quote(&temp.join(format!("heist-unpack-{pid}"))))
        .replace("__PID__", &pid.to_string())
        .replace("__SHA__", sha256)
}

#[cfg(windows)]
fn install_windows(zip: &Path, sha256: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|_| "Could not find this program.".to_string())?;
    let dest = exe.parent().ok_or("Could not find the program folder.")?.to_path_buf();
    let pid = std::process::id();
    let ps_path = std::env::temp_dir().join(format!("heist-update-{pid}.ps1"));
    let vbs_path = std::env::temp_dir().join(format!("heist-update-{pid}.vbs"));
    fs::write(&ps_path, installer_script(zip, sha256, &dest, &exe, pid)).map_err(|_| "Could not prepare the update.".to_string())?;
    // A folder like Program Files needs admin rights: ask Windows for them (one UAC prompt) instead of failing.
    let probe = dest.join(".heist-write-test");
    let writable = fs::write(&probe, b"ok").is_ok();
    let _ = fs::remove_file(&probe);
    let args = format!("-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File \"\"{}\"\"", ps_path.display());
    let vbs = if writable {
        format!("CreateObject(\"Wscript.Shell\").Run \"powershell.exe {args}\", 0, False\r\n")
    } else {
        format!("CreateObject(\"Shell.Application\").ShellExecute \"powershell.exe\", \"{args}\", \"\", \"runas\", 0\r\n")
    };
    fs::write(&vbs_path, vbs).map_err(|_| "Could not prepare the update.".to_string())?;
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x00000200;
    std::process::Command::new("wscript.exe")
        .arg("//B")
        .arg("//Nologo")
        .arg(&vbs_path)
        .creation_flags(CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map_err(|_| "Windows could not start the update.".to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_order() {
        assert!(cmp_version("2.0.0", "1.1.0") > 0);
        assert!(cmp_version("2.0.0", "2.0.0") == 0);
        assert!(cmp_version("2.0.0", "2.1.0") < 0);
        assert!(cmp_version("2.4.0-beta", "2.3.0") > 0);
        assert!(cmp_version("2.4.0-beta", "2.4.0") == 0);
    }

    #[test]
    fn feed_uses_rust_package() {
        let body = r#"{"version":"1.1.0","rust":{"version":"2.4.0-beta","beta":true,"file":"heist-rust.zip","notes":"Arrow previews now fill the screen."}}"#;
        let feed = parse_feed(body, "https://example.com").unwrap();
        assert_eq!(feed.version, "2.4.0-beta");
        assert!(feed.beta);
        assert_eq!(feed.url, "https://example.com/heist-rust.zip");
        assert_eq!(feed.sha256, "", "no checksum in this feed");
        let hash = "AB".repeat(32);
        let body = format!(r#"{{"rust":{{"version":"3.3.0","url":"https://github.com/o/r/releases/download/v3.3.0/heist-rust.zip","sha256":"{hash}"}}}}"#);
        let feed = parse_feed(&body, "https://github.com/o/r/releases/latest/download").unwrap();
        assert_eq!(feed.url, "https://github.com/o/r/releases/download/v3.3.0/heist-rust.zip", "absolute links are kept");
        assert_eq!(feed.sha256, "ab".repeat(32));
    }

    #[cfg(windows)]
    #[test]
    fn installer_script_checks_backs_up_and_rolls_back() {
        let ps = installer_script(Path::new("C:/T/u.zip"), "ab".repeat(32).as_str(), Path::new("C:/App's"), Path::new("C:/App's/AniimoChaosEggHeistMaps.exe"), 42);
        assert!(ps.contains("Get-FileHash"), "checks the download");
        assert!(ps.contains("C:/App''s"), "quotes paths for PowerShell");
        assert!(ps.contains("$backup") && ps.contains("Rollback"), "keeps the old files until the new ones are in");
        assert!(!ps.contains("__"), "every placeholder filled");
    }
}
