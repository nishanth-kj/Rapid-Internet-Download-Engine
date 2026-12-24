use crate::config::ExtractionSettings;
use crate::services::r#impl::video_site_service_impl::{fetch_to, make_executable, tools_dir, unpack};
use crate::services::ExtractServiceTrait;
use std::path::{Path, PathBuf};
use std::process::Command;
use tracing::{info, warn};

pub struct ExtractServiceImpl;

fn lower_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// "a.part01.rar" -> ("a", 1); None if it isn't a .partN.rar name.
fn rar_part(name: &str) -> Option<(String, u32)> {
    let stem = name.strip_suffix(".rar")?;
    let (base, part) = stem.rsplit_once(".part")?;
    part.parse().ok().map(|n| (base.to_string(), n))
}

impl ExtractServiceTrait for ExtractServiceImpl {
    fn is_archive_start(&self, path: &Path) -> bool {
        let n = lower_name(path);
        if let Some((_, part)) = rar_part(&n) {
            return part == 1;
        }
        if let Some((_, num)) = n.rsplit_once('.') {
            if num.len() == 3 && num.chars().all(|c| c.is_ascii_digit()) {
                return num == "001"; // a.7z.001 / a.zip.001
            }
        }
        [".zip", ".rar", ".7z", ".tar", ".tar.gz", ".tgz", ".tar.xz", ".tar.bz2"].iter().any(|e| n.ends_with(e))
    }

    fn archive_parts(&self, first: &Path) -> Vec<PathBuf> {
        let n = lower_name(first);
        let Some(dir) = first.parent() else { return vec![first.to_path_buf()] };
        let prefix = if let Some((base, _)) = rar_part(&n) {
            Some(format!("{}.part", base))
        } else if n.ends_with(".001") {
            Some(n.trim_end_matches(".001").to_string() + ".")
        } else if n.ends_with(".rar") {
            Some(n.trim_end_matches(".rar").to_string() + ".r") // old style: a.rar, a.r00, a.r01
        } else {
            None
        };
        let mut parts = vec![first.to_path_buf()];
        if let (Some(prefix), Ok(entries)) = (prefix, std::fs::read_dir(dir)) {
            for e in entries.flatten() {
                let p = e.path();
                let name = lower_name(&p);
                if p != first && name.starts_with(&prefix) && p.is_file() {
                    parts.push(p);
                }
            }
        }
        parts.sort();
        parts
    }
}

impl ExtractServiceImpl {
    /// 7-Zip's command-line program: the configured path, the usual install folders, or PATH.
    pub fn seven_zip(settings: &ExtractionSettings) -> Option<PathBuf> {
        if !settings.seven_zip_path.trim().is_empty() {
            let p = PathBuf::from(settings.seven_zip_path.trim());
            return p.is_file().then_some(p);
        }
        let own = Self::own_seven_zip();
        if own.is_file() {
            return Some(own);
        }
        let candidates = [
            "C:\\Program Files\\7-Zip\\7z.exe",
            "C:\\Program Files (x86)\\7-Zip\\7z.exe",
            "/usr/bin/7z",
            "/usr/bin/7zz",
            "/usr/local/bin/7z",
            "/opt/homebrew/bin/7z",
            "/opt/homebrew/bin/7zz",
        ];
        candidates.iter().map(PathBuf::from).find(|p| p.is_file()).or_else(|| {
            ["7z", "7zz"].iter().find_map(|name| {
                Command::new(name).arg("i").output().ok().filter(|o| o.status.success()).map(|_| PathBuf::from(name))
            })
        })
    }

    /// The copy `fetch_seven_zip` saves.
    fn own_seven_zip() -> PathBuf {
        tools_dir().join("7zip").join(if cfg!(windows) { "7z.exe" } else { "7zz" })
    }

    /// Which file of a 7-Zip release fits this computer.
    fn seven_zip_asset(os: &str, arch: &str) -> &'static str {
        match (os, arch) {
            ("windows", "aarch64") => "-arm64.msi",
            ("windows", _) => "-x64.msi",
            ("macos", _) => "-mac.tar.xz",
            (_, "aarch64") => "-linux-arm64.tar.xz",
            _ => "-linux-x64.tar.xz",
        }
    }

    /// Downloads 7-Zip from its GitHub releases into the app's tools folder, without
    /// installing it (no administrator rights, nothing outside that folder).
    pub async fn fetch_seven_zip(&self) -> Result<PathBuf, String> {
        let release = reqwest::Client::builder()
            .user_agent("RIDE")
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| e.to_string())?
            .get("https://api.github.com/repos/ip7z/7zip/releases/latest")
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.without_url().to_string())?
            .text()
            .await
            .map_err(|e| e.without_url().to_string())?;
        let release: serde_json::Value = serde_json::from_str(&release).map_err(|e| e.to_string())?;
        let wanted = Self::seven_zip_asset(std::env::consts::OS, std::env::consts::ARCH);
        let asset = release["assets"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["name"].as_str().is_some_and(|n| n.ends_with(wanted))))
            .ok_or("no 7-Zip download for this computer")?;
        let name = asset["name"].as_str().unwrap_or_default();
        let url = asset["browser_download_url"].as_str().ok_or("the release has no download address")?;

        let work = tools_dir().join("7zip-download");
        let _ = std::fs::remove_dir_all(&work);
        let out = work.join("out");
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let result = Self::unpack_seven_zip(url, asset["digest"].as_str(), &work.join(name), &out).await;
        let _ = std::fs::remove_dir_all(&work);
        result
    }

    async fn unpack_seven_zip(url: &str, digest: Option<&str>, file: &Path, out: &Path) -> Result<PathBuf, String> {
        fetch_to(url, file).await?;
        if let Some(expected) = digest.and_then(|d| d.strip_prefix("sha256:")) {
            let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
            let actual: String = <sha2::Sha256 as sha2::Digest>::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
            if !actual.eq_ignore_ascii_case(expected) {
                return Err("the 7-Zip download doesn't match its checksum".into());
            }
        }
        let from = if cfg!(windows) {
            // An administrative install only unpacks the files.
            let (msi, target) = (file.to_path_buf(), out.to_path_buf());
            let done = tokio::task::spawn_blocking(move || {
                let mut cmd = Command::new("msiexec");
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.raw_arg(format!("/a \"{}\" /qn TARGETDIR=\"{}\"", msi.display(), target.display()));
                }
                let _ = (&msi, &target);
                cmd.status().is_ok_and(|s| s.success())
            })
            .await
            .unwrap_or(false);
            if !done {
                return Err("couldn't unpack 7-Zip".into());
            }
            out.join("Files").join("7-Zip")
        } else {
            if !unpack(file.to_path_buf(), out.to_path_buf()).await {
                return Err("couldn't unpack 7-Zip".into());
            }
            out.to_path_buf()
        };
        let program = Self::own_seven_zip();
        let folder = program.parent().ok_or("no tools folder")?;
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        let names: &[&str] = if cfg!(windows) { &["7z.dll", "License.txt", "7z.exe"] } else { &["License.txt", "7zz"] };
        for name in names {
            std::fs::copy(from.join(name), folder.join(name)).map_err(|e| format!("{name}: {e}"))?;
        }
        make_executable(&program);
        Ok(program)
    }

    /// Extracts `archive` into a folder named after it (or next to it), trying no password
    /// and then each saved one. Deletes the archive and its parts afterwards when asked.
    /// Runs the external tool, so call it off the UI thread.
    pub fn extract(&self, archive: &Path, settings: &ExtractionSettings) -> Result<PathBuf, String> {
        let dir = match settings.custom_folder.trim() {
            "" => archive.parent().ok_or("no folder")?.to_path_buf(),
            custom => PathBuf::from(custom),
        };
        let stem = crate::services::LinkGrabberServiceTrait::package_name(
            &crate::services::LinkGrabberServiceImpl,
            &archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        );
        let folder_name = if settings.sub_path.trim().is_empty() {
            stem.clone()
        } else {
            let archive_name = archive.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            settings
                .sub_path
                .trim()
                .replace("{package}", &stem)
                .replace("{archive}", &archive_name)
                .replace("{date}", &chrono::Local::now().format("%Y-%m-%d").to_string())
                .replace(['<', '>', ':', '"', '|', '?', '*'], "_")
        };
        let target = if settings.into_subfolder { dir.join(&folder_name) } else { dir.clone() };
        let _ = std::fs::create_dir_all(&target);
        let low = settings.low_priority;
        let quiet = |cmd: &mut Command| {
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                // No console window; BELOW_NORMAL_PRIORITY_CLASS when asked.
                cmd.creation_flags(0x0800_0000 | if low { 0x0000_4000 } else { 0 });
            }
            let _ = (cmd, low);
        };
        let overwrite = match settings.if_exists {
            crate::constants::ExtractExists::Overwrite => "-aoa",
            crate::constants::ExtractExists::Skip => "-aos",
            crate::constants::ExtractExists::Rename => "-aou",
        };
        let ok = if let Some(seven) = Self::seven_zip(settings) {
            let mut passwords: Vec<String> = vec![String::new()];
            passwords.extend(settings.passwords.iter().filter(|p| !p.is_empty()).cloned());
            passwords.into_iter().any(|pw| {
                let mut cmd = Command::new(&seven);
                // -p with an empty value stops 7-Zip from asking for a password.
                cmd.arg("x").arg("-y").arg(overwrite).arg(format!("-p{}", pw)).arg(format!("-o{}", target.display()));
                for skip in settings.skip_patterns.iter().filter(|s| !s.trim().is_empty()) {
                    cmd.arg(format!("-xr!{}", skip.trim()));
                }
                cmd.arg("-bsp1").arg(archive);
                quiet(&mut cmd);
                run_tracked(cmd, archive)
            })
        } else if lower_name(archive).ends_with(".zip") {
            // No 7-Zip: plain .zip files with the system's own tools.
            let mut cmd = if cfg!(windows) {
                let mut c = Command::new("powershell");
                c.args(["-NoProfile", "-Command", "Expand-Archive", "-Force", "-LiteralPath"]).arg(archive).arg("-DestinationPath").arg(&target);
                c
            } else {
                let mut c = Command::new("unzip");
                c.arg("-o").arg(archive).arg("-d").arg(&target);
                c
            };
            quiet(&mut cmd);
            cmd.output().map(|o| o.status.success()).unwrap_or(false)
        } else {
            return Err("7-Zip isn't installed (needed for .rar and .7z); get it in Help › Plugins".into());
        };
        if !ok {
            return Err("extraction failed (wrong password or damaged archive)".into());
        }
        info!("Extracted {} into {}", archive.display(), target.display());
        if settings.delete_info_files {
            if let Some(src_dir) = archive.parent() {
                let pkg = crate::services::LinkGrabberServiceTrait::package_name(
                    &crate::services::LinkGrabberServiceImpl,
                    &archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                );
                for e in std::fs::read_dir(src_dir).into_iter().flatten().flatten() {
                    let p = e.path();
                    let name = lower_name(&p);
                    if (name.ends_with(".nfo") || name.ends_with(".sfv")) && name.starts_with(&pkg.to_lowercase()) {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
        }
        if settings.delete_after {
            for part in self.archive_parts(archive) {
                use crate::services::PlatformServiceTrait;
                if settings.to_recycle_bin && crate::services::PlatformServiceImpl.to_trash(&part) {
                    continue;
                }
                if let Err(e) = std::fs::remove_file(&part) {
                    warn!("Couldn't delete {}: {}", part.display(), e);
                }
            }
        }
        // One file or folder inside: put it next to the archive instead of in an extra folder.
        let mut target = target;
        if settings.into_subfolder && settings.flatten_single {
            let entries: Vec<PathBuf> = std::fs::read_dir(&target).into_iter().flatten().flatten().map(|e| e.path()).collect();
            if let [only] = entries.as_slice() {
                if let Some(name) = only.file_name() {
                    let dest = dir.join(name);
                    if !dest.exists() && std::fs::rename(only, &dest).is_ok() {
                        let _ = std::fs::remove_dir(&target);
                        target = if dest.is_dir() { dest } else { dir.clone() };
                    }
                }
            }
        }
        if settings.deep {
            // Archives that were inside the archive (one level deep is enough in practice).
            let skip = |p: &Path| {
                let n = lower_name(p);
                settings.deep_skip_patterns.iter().any(|pat| !pat.trim().is_empty() && crate::config::wildcard_match(&pat.trim().to_lowercase(), &n))
            };
            let inner: Vec<PathBuf> = walk_files(&target, 3).into_iter().filter(|p| self.is_archive_start(p) && !skip(p)).collect();
            let once = ExtractionSettings { deep: false, custom_folder: String::new(), ..settings.clone() };
            for a in inner {
                if let Err(e) = self.extract(&a, &once) {
                    warn!("Inner archive {} not extracted: {}", a.display(), e);
                }
            }
        }
        Ok(target)
    }
}

impl ExtractServiceImpl {
    /// Tests an archive with 7-Zip (all saved passwords tried). Ok(message) or Err(reason).
    pub fn test(&self, archive: &Path, settings: &ExtractionSettings) -> Result<String, String> {
        let seven = Self::seven_zip(settings).ok_or("7-Zip isn't installed")?;
        let mut passwords: Vec<String> = vec![String::new()];
        passwords.extend(settings.passwords.iter().filter(|p| !p.is_empty()).cloned());
        for pw in passwords {
            let mut cmd = Command::new(&seven);
            cmd.arg("t").arg(format!("-p{}", pw)).arg(archive);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            if cmd.output().map(|o| o.status.success()).unwrap_or(false) {
                return Ok("The archive is OK".into());
            }
        }
        Err("damaged, incomplete or protected by an unknown password".into())
    }
}

/// Running extractions: archive file name -> (percent done, abort requested).
static RUNNING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, (u8, bool)>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Extractions in progress as (archive name, percent).
pub fn extraction_progress() -> Vec<(String, u8)> {
    RUNNING.lock().map(|m| m.iter().map(|(k, v)| (k.clone(), v.0)).collect()).unwrap_or_default()
}

/// Stops every running extraction (7-Zip is killed; the partly extracted files stay).
pub fn abort_extractions() {
    if let Ok(mut m) = RUNNING.lock() {
        for v in m.values_mut() {
            v.1 = true;
        }
    }
}

/// Runs 7-Zip with -bsp1, records its percentage and kills it when Abort is asked for.
fn run_tracked(mut cmd: Command, archive: &Path) -> bool {
    use std::io::Read;
    let name = lower_name(archive);
    cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    let Ok(mut child) = cmd.spawn() else { return false };
    if let Ok(mut m) = RUNNING.lock() {
        m.insert(name.clone(), (0, false));
    }
    let mut out = child.stdout.take();
    let name2 = name.clone();
    // 7-Zip rewrites " 42% 3 - file" with backspaces; take the last number before '%'.
    let reader = std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut tail = String::new();
        while let Some(o) = out.as_mut() {
            let Ok(n) = o.read(&mut buf) else { break };
            if n == 0 {
                break;
            }
            tail.push_str(&String::from_utf8_lossy(&buf[..n]));
            if let Some(p) = tail.rfind('%') {
                let digits: String = tail[..p].chars().rev().take_while(|c| c.is_ascii_digit()).collect::<Vec<_>>().into_iter().rev().collect();
                if let Ok(pct) = digits.parse::<u8>() {
                    if let Ok(mut m) = RUNNING.lock() {
                        if let Some(v) = m.get_mut(&name2) {
                            v.0 = pct.min(100);
                        }
                    }
                }
            }
            if tail.len() > 256 {
                tail = tail[tail.len() - 64..].to_string();
            }
        }
    });
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) => {}
            Err(_) => break false,
        }
        let abort = RUNNING.lock().map(|m| m.get(&name).is_some_and(|v| v.1)).unwrap_or(false);
        if abort {
            let _ = child.kill();
            let _ = child.wait();
            break false;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    let _ = reader.join();
    if let Ok(mut m) = RUNNING.lock() {
        m.remove(&name);
    }
    ok
}

/// Files under `dir`, up to `depth` folders down.
fn walk_files(dir: &Path, depth: u32) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() && depth > 0 {
            out.extend(walk_files(&p, depth - 1));
        } else if p.is_file() {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_archive_starts_and_parts() {
        let x = ExtractServiceImpl;
        assert!(x.is_archive_start(Path::new("a.zip")));
        assert!(x.is_archive_start(Path::new("a.part1.rar")));
        assert!(x.is_archive_start(Path::new("a.part01.rar")));
        assert!(!x.is_archive_start(Path::new("a.part2.rar")));
        assert!(x.is_archive_start(Path::new("a.7z.001")));
        assert!(!x.is_archive_start(Path::new("a.7z.002")));
        assert!(x.is_archive_start(Path::new("a.tar.gz")));
        assert!(!x.is_archive_start(Path::new("a.mp4")));

        let dir = std::env::temp_dir().join(format!("idr_parts_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        for f in ["m.part1.rar", "m.part2.rar", "m.part3.rar", "other.rar"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let parts = x.archive_parts(&dir.join("m.part1.rar"));
        assert_eq!(parts.len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extracts_a_zip() {
        // Builds a small zip with the system tools when they exist, then extracts it.
        let dir = std::env::temp_dir().join(format!("idr_zip_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src").join("hello.txt"), b"hello").unwrap();
        let zip = dir.join("pack.zip");
        let made = if cfg!(windows) {
            Command::new("powershell")
                .args(["-NoProfile", "-Command", "Compress-Archive", "-LiteralPath"])
                .arg(dir.join("src").join("hello.txt"))
                .arg("-DestinationPath")
                .arg(&zip)
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        } else {
            Command::new("zip").arg("-j").arg(&zip).arg(dir.join("src").join("hello.txt")).status().map(|s| s.success()).unwrap_or(false)
        };
        if !made {
            return; // no zip tool on this machine
        }
        let settings = ExtractionSettings { enabled: true, delete_after: true, into_subfolder: true, ..ExtractionSettings::default() };
        let out = ExtractServiceImpl.extract(&zip, &settings).expect("extracts");
        assert_eq!(std::fs::read(out.join("hello.txt")).unwrap(), b"hello");
        assert!(!zip.exists(), "archive deleted after extraction");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
