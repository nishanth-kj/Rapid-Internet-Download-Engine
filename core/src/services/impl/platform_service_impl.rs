//! Operating-system integration, done by the app itself on every OS:
//! `idr://` link handler, start at login, opening files and folders, light/dark mode.
//!
//! | Feature          | Windows                         | macOS                        | Linux                                |
//! |------------------|---------------------------------|------------------------------|--------------------------------------|
//! | `idr://` handler | `HKCU\Software\Classes\idr`     | app bundle `Info.plist`      | `.desktop` file + `xdg-mime`         |
//! | Start at login   | `HKCU\...\CurrentVersion\Run`   | `~/Library/LaunchAgents`     | `~/.config/autostart`                |
//! | Open / reveal    | `explorer`                      | `open` / `open -R`           | `xdg-open` (folder for reveal)       |
//! | Dark mode        | `AppsUseLightTheme`             | `dark-light`                 | `dark-light`                         |

use std::path::{Path, PathBuf};
use crate::constants::Browser;
use crate::services::*;

const APP_NAME: &str = "RIDE";
/// Reverse-DNS id used for the macOS LaunchAgent and the Linux .desktop files.
#[cfg_attr(windows, allow(dead_code))]
const APP_ID: &str = "io.github.nishanth_kj.ride";

/// A helper program and everything it starts. yt-dlp's Windows build is a small launcher that
/// runs the real program as a second process, so ending only the first one leaves the
/// download running. Dropping this ends whatever is still running.
pub struct ProcessTree {
    #[cfg(windows)]
    job: isize,
    #[cfg(unix)]
    group: Option<u32>,
}

impl ProcessTree {
    /// Starts `cmd` without a console window, tracked as one tree.
    pub fn spawn(cmd: &mut tokio::process::Command) -> std::io::Result<(tokio::process::Child, Self)> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::JobObjects::*;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let child = cmd.creation_flags(CREATE_NO_WINDOW).kill_on_drop(true).spawn()?;
            // SAFETY: plain Win32 calls; the info struct outlives the call that reads it, and
            // the child's handle is valid while `child` is alive.
            let job = unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if let Some(h) = child.raw_handle() {
                    AssignProcessToJobObject(job, h as _);
                }
                job as isize
            };
            Ok((child, Self { job }))
        }
        #[cfg(unix)]
        {
            let child = cmd.process_group(0).kill_on_drop(true).spawn()?;
            let group = child.id();
            Ok((child, Self { group }))
        }
    }

    /// The program ended by itself: nothing left to stop.
    pub fn finished(mut self) {
        #[cfg(unix)]
        {
            self.group = None;
        }
        let _ = &mut self;
    }
}

impl Drop for ProcessTree {
    fn drop(&mut self) {
        #[cfg(windows)]
        // SAFETY: `job` came from CreateJobObjectW and is closed only here. Closing it ends
        // every process in it (KILL_ON_JOB_CLOSE).
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.job as _);
        }
        #[cfg(unix)]
        if let Some(g) = self.group {
            let _ = std::process::Command::new("kill").args(["-KILL", "--", &format!("-{}", g)]).status();
        }
    }
}

fn current_exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("can't find the app's own path: {}", e))
}

#[cfg(target_os = "macos")]
fn home() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf())
}

#[cfg(windows)]
fn reg(args: &[&str]) -> std::io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("reg").args(args).creation_flags(CREATE_NO_WINDOW).output()
}

#[cfg(windows)]
fn reg_ok(args: &[&str]) -> Result<(), String> {
    let out = reg(args).map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

// ---- idr:// link handler -------------------------------------------------------------

#[cfg(target_os = "linux")]
fn desktop_entry_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| d.data_dir().join("applications"))
}

/// True when `idr://` links open this executable.
fn url_handler_registered() -> bool {
    #[cfg(windows)]
    {
        let Ok(exe) = current_exe() else { return false };
        let cmd_ok = reg(&["query", r"HKCU\Software\Classes\idr\shell\open\command", "/ve"])
            .map(|o| {
                o.status.success()
                    && String::from_utf8_lossy(&o.stdout)
                        .to_lowercase()
                        .contains(&exe.to_string_lossy().to_lowercase())
            })
            .unwrap_or(false);
        let desc_ok = reg(&["query", r"HKCU\Software\Classes\idr", "/ve"])
            .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("URL:RIDE Protocol"))
            .unwrap_or(false);
        cmd_ok && desc_ok
    }
    #[cfg(target_os = "linux")]
    {
        let Ok(exe) = current_exe() else { return false };
        desktop_entry_dir()
            .map(|d| d.join(format!("{}.desktop", APP_ID)))
            .and_then(|p| std::fs::read_to_string(p).ok())
            .is_some_and(|s| s.contains(&*exe.to_string_lossy()) && s.contains(&format!("Name={}", APP_NAME)))
    }
    #[cfg(target_os = "macos")]
    {
        // Declared by the app bundle's Info.plist; nothing to register at runtime.
        true
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

/// Makes `idr://` links (sent by the browser extension) open this executable.
fn register_url_handler() -> Result<(), String> {
    #[cfg(windows)]
    {
        let exe = current_exe()?;
        let key = r"HKCU\Software\Classes\idr";
        reg_ok(&["add", key, "/ve", "/d", "URL:RIDE Protocol", "/f"])?;
        reg_ok(&["add", key, "/v", "URL Protocol", "/d", "", "/f"])?;
        reg_ok(&["add", &format!(r"{}\DefaultIcon", key), "/ve", "/d", &format!("\"{}\",0", exe.display()), "/f"])?;
        reg_ok(&[
            "add",
            &format!(r"{}\shell\open\command", key),
            "/ve",
            "/d",
            &format!("\"{}\" \"%1\"", exe.display()),
            "/f",
        ])
    }
    #[cfg(target_os = "linux")]
    {
        let exe = current_exe()?;
        let dir = desktop_entry_dir().ok_or("no XDG data directory")?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = format!("{}.desktop", APP_ID);
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec=\"{exe}\" %u\nTerminal=false\n\
             NoDisplay=true\nMimeType=x-scheme-handler/idr;\nCategories=Network;FileTransfer;\n",
            name = APP_NAME,
            exe = exe.display()
        );
        std::fs::write(dir.join(&file), entry).map_err(|e| e.to_string())?;
        // Best effort: not every desktop ships xdg-mime / update-desktop-database.
        let _ = std::process::Command::new("xdg-mime").args(["default", &file, "x-scheme-handler/idr"]).status();
        let _ = std::process::Command::new("update-desktop-database").arg(&dir).status();
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        Err("not supported on this operating system".into())
    }
}

/// Registers the handler when it's missing or points at another copy, and points an
/// existing start-at-login entry at this copy. Logs, never fails.
fn ensure_url_handler() {
    if !url_handler_registered() {
        match register_url_handler() {
            Ok(()) => tracing::info!("Registered the idr:// link handler"),
            Err(e) => tracing::warn!("Couldn't register the idr:// link handler: {}", e),
        }
    }
    refresh_autostart();
}

/// When start at login is on but points at another copy of the program (it was moved or
/// reinstalled elsewhere), points it at this one.
fn refresh_autostart() {
    #[cfg(target_os = "linux")]
    {
        if let (Some(path), Ok(exe)) = (autostart_file(), current_exe()) {
            if let Ok(text) = std::fs::read_to_string(&path) {
                if !text.contains(&*exe.to_string_lossy()) {
                    let _ = set_autostart(true);
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let (Some(path), Ok(exe)) = (launch_agent_file(), current_exe()) {
            if let Ok(text) = std::fs::read_to_string(&path) {
                if !text.contains(&*exe.to_string_lossy()) {
                    let _ = set_autostart(true);
                }
            }
        }
    }
}

// ---- start at login --------------------------------------------------------------------

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(target_os = "linux")]
fn autostart_file() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| d.config_dir().join("autostart").join(format!("{}.desktop", APP_ID)))
}

#[cfg(target_os = "macos")]
fn launch_agent_file() -> Option<PathBuf> {
    home().map(|h| h.join("Library/LaunchAgents").join(format!("{}.plist", APP_ID)))
}

fn autostart_enabled() -> bool {
    #[cfg(windows)]
    {
        let has = |name: &str| reg(&["query", RUN_KEY, "/v", name]).map(|o| o.status.success()).unwrap_or(false);
        has(APP_NAME)
    }
    #[cfg(target_os = "linux")]
    {
        autostart_file().is_some_and(|p| p.is_file())
    }
    #[cfg(target_os = "macos")]
    {
        launch_agent_file().is_some_and(|p| p.is_file())
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

fn set_autostart(on: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        if on {
            let exe = current_exe()?;
            reg_ok(&["add", RUN_KEY, "/v", APP_NAME, "/t", "REG_SZ", "/d", &format!("\"{}\"", exe.display()), "/f"])
        } else {
            reg_ok(&["delete", RUN_KEY, "/v", APP_NAME, "/f"])
        }
    }
    #[cfg(target_os = "linux")]
    {
        let path = autostart_file().ok_or("no XDG config directory")?;
        if on {
            let exe = current_exe()?;
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            let entry = format!(
                "[Desktop Entry]\nType=Application\nName={}\nExec=\"{}\"\nX-GNOME-Autostart-enabled=true\n",
                APP_NAME,
                exe.display()
            );
            std::fs::write(&path, entry).map_err(|e| e.to_string())
        } else {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let path = launch_agent_file().ok_or("no home directory")?;
        if on {
            let exe = current_exe()?;
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            let plist = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                 <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
                 <plist version=\"1.0\"><dict>\n\
                 <key>Label</key><string>{id}</string>\n\
                 <key>ProgramArguments</key><array><string>{exe}</string></array>\n\
                 <key>RunAtLoad</key><true/>\n\
                 </dict></plist>\n",
                id = APP_ID,
                exe = exe.display()
            );
            std::fs::write(&path, plist).map_err(|e| e.to_string())
        } else {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            }
        }
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = on;
        Err("not supported on this operating system".into())
    }
}

// ---- opening files ---------------------------------------------------------------------

/// Opens a file with its default app, or shows it in the file manager (`reveal`).
fn open_path(path: &Path, reveal: bool) {
    let result = {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let mut cmd = std::process::Command::new("explorer.exe");
            if reveal {
                cmd.raw_arg(format!("/select,\"{}\"", path.display()));
            } else {
                cmd.raw_arg(format!("\"{}\"", path.display()));
            }
            cmd.spawn()
        }
        #[cfg(target_os = "macos")]
        {
            let mut cmd = std::process::Command::new("open");
            if reveal {
                cmd.arg("-R");
            }
            cmd.arg(path).spawn()
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            // xdg-open has no "select this file"; open its folder instead.
            let target = if reveal { path.parent().unwrap_or(path) } else { path };
            std::process::Command::new("xdg-open").arg(target).spawn()
        }
    };
    if let Err(e) = result {
        tracing::warn!("Couldn't open {}: {}", path.display(), e);
    }
}

// ---- browsers ------------------------------------------------------------------------

#[cfg(windows)]
fn browser_program(browser: Browser) -> Option<PathBuf> {
    let exe = match browser {
        Browser::Chrome => "chrome.exe",
        Browser::Edge => "msedge.exe",
        Browser::Brave => "brave.exe",
        Browser::Opera => "opera.exe",
        Browser::Firefox => "firefox.exe",
    };
    // Where Windows looks up programs by name; per-user installs are under HKCU.
    ["HKCU", "HKLM"].into_iter().find_map(|root| {
        let out = reg(&["query", &format!(r"{root}\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}"), "/ve"]).ok()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let path = PathBuf::from(text.split_once("REG_SZ")?.1.trim().trim_matches('"'));
        path.is_file().then_some(path)
    })
}

#[cfg(target_os = "macos")]
fn browser_program(browser: Browser) -> Option<PathBuf> {
    let app = format!("{}.app", browser.name());
    let app = match browser {
        Browser::Brave => "Brave Browser.app",
        _ => app.as_str(),
    };
    [Some(PathBuf::from("/Applications")), home().map(|h| h.join("Applications"))].into_iter().flatten().map(|d| d.join(app)).find(|p| p.exists())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn browser_program(browser: Browser) -> Option<PathBuf> {
    let names: &[&str] = match browser {
        Browser::Chrome => &["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"],
        Browser::Edge => &["microsoft-edge", "microsoft-edge-stable"],
        Browser::Brave => &["brave-browser", "brave"],
        Browser::Opera => &["opera"],
        Browser::Firefox => &["firefox"],
    };
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

fn open_browser(program: &Path) {
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg("-a").arg(program).spawn();
    #[cfg(not(target_os = "macos"))]
    let result = std::process::Command::new(program).spawn();
    if let Err(e) = result {
        tracing::warn!("Couldn't open {}: {}", program.display(), e);
    }
}

// ---- power ---------------------------------------------------------------------------

/// Puts the computer to sleep (`shutdown` = false) or shuts it down.
fn power_action(shutdown: bool) {
    #[cfg(windows)]
    let result = if shutdown {
        // 60 s grace period; `shutdown /a` cancels it.
        std::process::Command::new("shutdown").args(["/s", "/t", "60", "/c", "RIDE: all downloads finished"]).status()
    } else {
        std::process::Command::new("rundll32.exe").args(["powrprof.dll,SetSuspendState", "0,1,0"]).status()
    };
    #[cfg(target_os = "macos")]
    let result = if shutdown {
        std::process::Command::new("osascript").args(["-e", "tell application \"System Events\" to shut down"]).status()
    } else {
        std::process::Command::new("pmset").arg("sleepnow").status()
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let result = std::process::Command::new("systemctl").arg(if shutdown { "poweroff" } else { "suspend" }).status();
    if let Err(e) = result {
        tracing::warn!("Couldn't {}: {}", if shutdown { "shut down" } else { "sleep" }, e);
    }
}

// ---- sounds ---------------------------------------------------------------------------

/// Plays a sound file without blocking; an empty path plays the system's default sound.
fn play_sound(file: &str) {
    let file = file.trim().to_string();
    std::thread::spawn(move || {
        #[cfg(windows)]
        let result = {
            use std::os::windows::process::CommandExt;
            let script = if file.is_empty() {
                "[System.Media.SystemSounds]::Asterisk.Play(); Start-Sleep -Milliseconds 800".to_string()
            } else {
                format!("(New-Object Media.SoundPlayer '{}').PlaySync()", file.replace('\'', "''"))
            };
            std::process::Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .creation_flags(0x0800_0000)
                .status()
        };
        #[cfg(target_os = "macos")]
        let result = std::process::Command::new("afplay")
            .arg(if file.is_empty() { "/System/Library/Sounds/Glass.aiff" } else { file.as_str() })
            .status();
        #[cfg(not(any(windows, target_os = "macos")))]
        let result = if file.is_empty() {
            std::process::Command::new("canberra-gtk-play").args(["-i", "complete"]).status()
        } else {
            std::process::Command::new("paplay").arg(&file).status()
        };
        if let Err(e) = result {
            tracing::debug!("Couldn't play a sound: {}", e);
        }
    });
}

// ---- light / dark ----------------------------------------------------------------------

/// True when the OS is set to dark mode for apps.
fn system_prefers_dark() -> bool {
    #[cfg(windows)]
    {
        // AppsUseLightTheme = 0 means dark.
        reg(&[
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "/v",
            "AppsUseLightTheme",
        ])
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("0x0"))
        .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        matches!(dark_light::detect(), dark_light::Mode::Dark)
    }
}

/// OS integration for the current platform (see the table at the top of this file).
#[derive(Debug, Default, Clone, Copy)]
pub struct PlatformServiceImpl;

impl PlatformServiceTrait for PlatformServiceImpl {
    fn url_handler_registered(&self) -> bool {
        url_handler_registered()
    }

    fn register_url_handler(&self) -> Result<(), String> {
        register_url_handler()
    }

    fn ensure_url_handler(&self) {
        ensure_url_handler()
    }

    fn autostart_enabled(&self) -> bool {
        autostart_enabled()
    }

    fn set_autostart(&self, on: bool) -> Result<(), String> {
        set_autostart(on)
    }

    fn battery(&self) -> Option<(u8, bool)> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
            let mut st: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
            if unsafe { GetSystemPowerStatus(&mut st) } == 0 || st.BatteryFlag == 128 || st.BatteryLifePercent > 100 {
                return None; // no battery
            }
            Some((st.BatteryLifePercent, st.ACLineStatus == 0))
        }
        #[cfg(target_os = "macos")]
        {
            let out = std::process::Command::new("pmset").args(["-g", "batt"]).output().ok()?;
            let t = String::from_utf8_lossy(&out.stdout);
            let pct = t.split('%').next()?.rsplit(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
            Some((pct, t.contains("Battery Power")))
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let dir = std::fs::read_dir("/sys/class/power_supply").ok()?.flatten().map(|e| e.path()).find(|p| p.join("capacity").is_file())?;
            let pct = std::fs::read_to_string(dir.join("capacity")).ok()?.trim().parse().ok()?;
            let status = std::fs::read_to_string(dir.join("status")).unwrap_or_default();
            Some((pct, status.trim() == "Discharging"))
        }
    }

    fn pac_proxy(&self, pac_url: &str, url: &str) -> Option<Option<String>> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::GlobalFree;
            use windows_sys::Win32::Networking::WinHttp::*;
            let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
            let agent = wide("RIDE");
            let target = wide(url);
            let script = wide(pac_url.trim());
            unsafe {
                let session = WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_NO_PROXY, std::ptr::null(), std::ptr::null(), 0);
                if session.is_null() {
                    return None;
                }
                let auto = pac_url.trim().eq_ignore_ascii_case("auto");
                let mut opts = WINHTTP_AUTOPROXY_OPTIONS {
                    dwFlags: if auto { WINHTTP_AUTOPROXY_AUTO_DETECT } else { WINHTTP_AUTOPROXY_CONFIG_URL },
                    dwAutoDetectFlags: if auto { WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A } else { 0 },
                    lpszAutoConfigUrl: if auto { std::ptr::null() } else { script.as_ptr() },
                    lpvReserved: std::ptr::null_mut(),
                    dwReserved: 0,
                    fAutoLogonIfChallenged: 1,
                };
                let mut info: WINHTTP_PROXY_INFO = std::mem::zeroed();
                let ok = WinHttpGetProxyForUrl(session, target.as_ptr(), &mut opts, &mut info) != 0;
                WinHttpCloseHandle(session);
                if !ok {
                    return None;
                }
                let read = |p: *mut u16| {
                    if p.is_null() {
                        return None;
                    }
                    let mut n = 0;
                    while *p.add(n) != 0 {
                        n += 1;
                    }
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                    GlobalFree(p as _);
                    Some(s)
                };
                let proxy = read(info.lpszProxy);
                let _ = read(info.lpszProxyBypass);
                // "host:port;host2:port" or "http=host:port": take the first entry.
                Some(proxy.and_then(|p| p.split([';', ' ']).find(|x| !x.is_empty()).map(|x| x.rsplit('=').next().unwrap_or(x).to_string())))
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (pac_url, url);
            None
        }
    }

    fn script_font_family(&self, script: &str) -> &'static str {
        if cfg!(windows) {
            match script {
                "Arabic" => "Segoe UI",
                "Chinese" => "Microsoft YaHei",
                "Japanese" => "Yu Gothic",
                "Korean" => "Malgun Gothic",
                _ => "Nirmala UI",
            }
        } else if cfg!(target_os = "macos") {
            match script {
                "Arabic" => "Geeza Pro",
                "Chinese" => "PingFang SC",
                "Japanese" => "Hiragino Sans",
                "Korean" => "Apple SD Gothic Neo",
                "Kannada" => "Kannada MN",
                "Tamil" => "Tamil MN",
                "Telugu" => "Kohinoor Telugu",
                "Malayalam" => "Malayalam MN",
                "Bengali" => "Kohinoor Bangla",
                "Gujarati" => "Kohinoor Gujarati",
                "Gurmukhi" => "Gurmukhi MN",
                "Oriya" => "Oriya MN",
                _ => "Kohinoor Devanagari",
            }
        } else {
            crate::ui::i18n::noto_family(script)
        }
    }

    fn script_fonts(&self, script: &str) -> Vec<std::path::PathBuf> {
        let candidates: &[&str] = if cfg!(windows) {
            match script {
                "Arabic" => &[
                    r"C:\Windows\Fonts\segoeui.ttf",
                    r"C:\Windows\Fonts\tahoma.ttf",
                    r"C:\Windows\Fonts\arial.ttf",
                ],
                "Chinese" => &[r"C:\Windows\Fonts\msyh.ttc", r"C:\Windows\Fonts\simsun.ttc"],
                "Japanese" => &[
                    r"C:\Windows\Fonts\YuGothR.ttc",
                    r"C:\Windows\Fonts\meiryo.ttc",
                    r"C:\Windows\Fonts\msgothic.ttc",
                ],
                "Korean" => &[r"C:\Windows\Fonts\malgun.ttf"],
                _ => &[
                    r"C:\Windows\Fonts\Nirmala.ttc",
                    r"C:\Windows\Fonts\Nirmala.ttf",
                    r"C:\Windows\Fonts\mangal.ttf",
                ],
            }
        } else if cfg!(target_os = "macos") {
            match script {
                "Arabic" => &[
                    "/System/Library/Fonts/GeezaPro.ttc",
                    "/System/Library/Fonts/SFArabic.ttf",
                    "/Library/Fonts/Arial Unicode.ttf",
                ],
                "Chinese" => &[
                    "/System/Library/Fonts/PingFang.ttc",
                    "/System/Library/Fonts/STHeiti Light.ttc",
                    "/System/Library/Fonts/Supplemental/Songti.ttc",
                ],
                "Japanese" => &[
                    "/System/Library/Fonts/Hiragino Sans GB.ttc",
                    "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
                ],
                "Korean" => &["/System/Library/Fonts/AppleSDGothicNeo.ttc"],
                _ => &[
                    "/System/Library/Fonts/Kohinoor.ttc",
                    "/System/Library/Fonts/Supplemental/DevanagariMT.ttc",
                    "/System/Library/Fonts/Supplemental/KohinoorBangla.ttc",
                    "/System/Library/Fonts/Supplemental/KohinoorGujarati.ttc",
                    "/System/Library/Fonts/Supplemental/KohinoorTelugu.ttc",
                    "/System/Library/Fonts/Supplemental/Tamil MN.ttc",
                    "/System/Library/Fonts/Supplemental/Kannada MN.ttc",
                    "/System/Library/Fonts/Supplemental/Malayalam MN.ttc",
                    "/System/Library/Fonts/Supplemental/Gurmukhi MN.ttc",
                    "/System/Library/Fonts/Supplemental/Oriya MN.ttc",
                    "/Library/Fonts/Arial Unicode.ttf",
                ],
            }
        } else {
            &[]
        };
        let mut out: Vec<std::path::PathBuf> = candidates.iter().map(std::path::PathBuf::from).filter(|p| p.is_file()).collect();
        if !cfg!(windows) {
            // Noto Sans / CJK / Arabic in system and user font folders (Linux / macOS).
            let wanted: &[&str] = match script {
                "Arabic" => &["Arabic", "Amiri", "Vazirmatn"],
                "Chinese" | "Japanese" | "Korean" => &["CJK", "NotoSansSC", "NotoSansJP", "NotoSansKR", "WenQuanYi", "Nanum"],
                _ => &["Devanagari", "Kannada", "Tamil", "Telugu", "Malayalam", "Bengali", "Gujarati", "Gurmukhi", "Oriya"],
            };
            fn walk(dir: &std::path::Path, depth: u32, wanted: &[&str], out: &mut Vec<std::path::PathBuf>) {
                for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    let p = e.path();
                    if p.is_dir() && depth > 0 {
                        walk(&p, depth - 1, wanted, out);
                    } else if p.file_name().is_some_and(|n| {
                        let n = n.to_string_lossy();
                        (n.ends_with(".ttf") || n.ends_with(".otf") || n.ends_with(".ttc"))
                            && (n.contains("-Regular") || n.ends_with(".ttc"))
                            && wanted.iter().any(|s| n.contains(s))
                    }) {
                        out.push(p);
                    }
                }
            }
            let mut roots = vec![
                std::path::PathBuf::from("/usr/share/fonts"),
                std::path::PathBuf::from("/usr/local/share/fonts"),
                std::path::PathBuf::from("/Library/Fonts"),
            ];
            if let Ok(home) = std::env::var("HOME") {
                roots.push(std::path::Path::new(&home).join(".local/share/fonts"));
                roots.push(std::path::Path::new(&home).join(".fonts"));
                roots.push(std::path::Path::new(&home).join("Library/Fonts"));
            }
            for root in roots {
                if root.is_dir() {
                    walk(&root, 4, wanted, &mut out);
                }
            }
        }
        out
    }

    fn to_trash(&self, path: &Path) -> bool {
        // The path goes through an environment variable, never into the script.
        let mut cmd = if cfg!(windows) {
            let mut c = std::process::Command::new("powershell");
            c.args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($env:IDR_PATH, 'OnlyErrorDialogs', 'SendToRecycleBin')",
            ]);
            c
        } else if cfg!(target_os = "macos") {
            let mut c = std::process::Command::new("osascript");
            c.args(["-e", "tell application \"Finder\" to delete (POSIX file (system attribute \"IDR_PATH\"))"]);
            c
        } else {
            let mut c = std::process::Command::new("gio");
            c.arg("trash").arg(path);
            c
        };
        cmd.env("IDR_PATH", path);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        cmd.status().map(|s| s.success()).unwrap_or(false) && !path.exists()
    }

    fn notify(&self, title: &str, body: &str) {
        // Title and text go through environment variables, never into the script itself.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const SCRIPT: &str = "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null; \
                $x = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
                $t = $x.GetElementsByTagName('text'); $t.Item(0).InnerText = $env:IDR_TITLE; $t.Item(1).InnerText = $env:IDR_BODY; \
                $n = [Windows.UI.Notifications.ToastNotification]::new($x); \
                [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\WindowsPowerShell\\v1.0\\powershell.exe').Show($n)";
            let _ = std::process::Command::new("powershell")
                .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
                .env("IDR_TITLE", title)
                .env("IDR_BODY", body)
                .creation_flags(0x0800_0000)
                .spawn();
        }
        #[cfg(target_os = "macos")]
        {
            let _ = std::process::Command::new("osascript")
                .args(["-e", "display notification (system attribute \"IDR_BODY\") with title (system attribute \"IDR_TITLE\")"])
                .env("IDR_TITLE", title)
                .env("IDR_BODY", body)
                .spawn();
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let _ = std::process::Command::new("notify-send").args(["--app-name", APP_NAME, "--", title, body]).spawn();
        }
    }

    fn free_space(&self, path: &Path) -> Option<u64> {
        // The folder may not exist yet: use the closest existing parent.
        let mut p = path.to_path_buf();
        while !p.exists() {
            p = p.parent()?.to_path_buf();
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            let wide: Vec<u16> = p.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            let mut free: u64 = 0;
            // SAFETY: `wide` is NUL-terminated; the out pointer is valid for the call.
            let ok = unsafe {
                windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut())
            };
            return (ok != 0).then_some(free);
        }
        #[cfg(unix)]
        {
            // POSIX df: one line with available 1K blocks in column 4.
            let out = std::process::Command::new("df").arg("-Pk").arg(&p).output().ok()?;
            let text = String::from_utf8_lossy(&out.stdout);
            let kb: u64 = text.lines().nth(1)?.split_whitespace().nth(3)?.parse().ok()?;
            return Some(kb * 1024);
        }
        #[allow(unreachable_code)]
        None
    }

    fn open_path(&self, path: &Path, reveal: bool) {
        open_path(path, reveal)
    }

    fn browser_program(&self, browser: Browser) -> Option<PathBuf> {
        browser_program(browser)
    }

    fn open_browser(&self, program: &Path) {
        open_browser(program)
    }

    fn power_action(&self, shutdown: bool) {
        power_action(shutdown)
    }

    fn play_sound(&self, file: &str) {
        play_sound(file)
    }

    fn system_prefers_dark(&self) -> bool {
        system_prefers_dark()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn app_id_is_reverse_dns() {
        assert!(super::APP_ID.split('.').count() >= 3);
        assert_eq!(super::APP_NAME, "RIDE");
        assert_eq!(super::APP_ID, "io.github.nishanth_kj.ride");
    }
}

#[cfg(all(test, windows))]
mod pac_tests {
    use super::*;
    use crate::services::PlatformServiceTrait;

    #[test]
    fn pac_script_picks_the_proxy() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming().flatten().take(4) {
                let mut s = s;
                let mut b = [0u8; 2048];
                let _ = s.read(&mut b);
                let body = "function FindProxyForURL(url, host) { if (shExpMatch(host, \"*.direct.example\")) return \"DIRECT\"; return \"PROXY 10.1.2.3:8080\"; }";
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/x-ns-proxy-autoconfig\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            }
        });
        let pac = format!("http://127.0.0.1:{}/proxy.pac", port);
        assert_eq!(PlatformServiceImpl.pac_proxy(&pac, "https://files.example.com/a.zip"), Some(Some("10.1.2.3:8080".to_string())));
        assert_eq!(PlatformServiceImpl.pac_proxy(&pac, "https://a.direct.example/b.zip"), Some(None));
    }
}
