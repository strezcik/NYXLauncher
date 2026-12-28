//! Self-install: on first run the exe copies itself into the user's Programs folder,
//! registers a Start Menu shortcut, an "Apps & features" entry and an App Paths entry,
//! then starts the installed copy. Later runs just open the installed launcher.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const APP_NAME: &str = "Nyx Launcher";
const EXE_NAME: &str = "NyxLauncher.exe";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\NyxLauncher";
const APP_PATH_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\NyxLauncher.exe";

/// What the launcher should do after the install check.
pub enum Flow {
    /// Keep running this process (it is the installed launcher).
    Run,
    /// Open the copy in the install folder instead.
    Relaunch(PathBuf),
}

fn install_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|v| PathBuf::from(v).join("Programs").join("NyxLauncher"))
}

fn shortcut_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|v| {
        PathBuf::from(v)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join(format!("{APP_NAME}.lnk"))
    })
}

fn norm_path(p: &Path) -> String {
    let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = p.to_string_lossy().replace('/', "\\");
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s).to_string();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    norm_path(a) == norm_path(b)
}

#[cfg(not(windows))]
pub fn bootstrap() -> Flow {
    Flow::Run
}

#[cfg(windows)]
pub fn bootstrap() -> Flow {
    // Debug builds (`cargo run`) stay portable so development never touches the installed app.
    if cfg!(debug_assertions) {
        return Flow::Run;
    }
    match bootstrap_inner() {
        Ok(flow) => flow,
        Err(e) => {
            log_error(&e);
            Flow::Run
        }
    }
}

#[cfg(windows)]
fn bootstrap_inner() -> Result<Flow, String> {
    let dir = install_dir().ok_or("LOCALAPPDATA is not set")?;
    let target = dir.join(EXE_NAME);
    let cur = std::env::current_exe().map_err(|e| format!("Cannot find the launcher path: {e}"))?;
    let cur = std::fs::canonicalize(&cur).unwrap_or(cur);

    if same_path(&cur, &target) {
        // This is the installed launcher. Repair the registration if a shortcut or
        // registry entry was removed.
        if !registration_ok() {
            if let Err(e) = register(&dir, &target) {
                log_error(&e);
            }
        }
        return Ok(Flow::Run);
    }

    // Started from another place (Downloads, a build folder, a USB stick...).
    // Keep an existing install when it is the same file or newer than this exe.
    let mut copy = true;
    if target.is_file() {
        match (std::fs::read(&cur), std::fs::read(&target)) {
            (Ok(a), Ok(b)) if a == b => copy = false,
            _ => {
                if let (Ok(cm), Ok(tm)) = (std::fs::metadata(&cur), std::fs::metadata(&target)) {
                    if let (Ok(c), Ok(t)) = (cm.modified(), tm.modified()) {
                        if c < t {
                            copy = false;
                        }
                    }
                }
            }
        }
    }
    if copy {
        install_copy(&cur, &dir, &target)?;
    }
    if copy || !registration_ok() {
        if let Err(e) = register(&dir, &target) {
            // The shortcut or registry entry failed, but the launcher itself is in place.
            log_error(&e);
        }
    }
    Ok(Flow::Relaunch(target))
}

#[cfg(windows)]
fn registration_ok() -> bool {
    let shortcut = shortcut_path().map(|p| p.is_file()).unwrap_or(false);
    shortcut && key_exists(UNINSTALL_KEY) && key_exists(APP_PATH_KEY)
}

#[cfg(windows)]
fn install_copy(src: &Path, dir: &Path, target: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let tmp = dir.join("NyxLauncher.new.exe");
    let _ = std::fs::remove_file(&tmp);
    std::fs::copy(src, &tmp).map_err(|e| format!("Cannot copy the launcher: {e}"))?;
    if std::fs::rename(&tmp, target).is_err() {
        // The installed launcher may be open. Move it aside, then put the new copy in place.
        let old = dir.join("NyxLauncher.old.exe");
        let _ = std::fs::remove_file(&old);
        let moved = std::fs::rename(target, &old).is_ok();
        if let Err(e) = std::fs::rename(&tmp, target) {
            if moved {
                let _ = std::fs::rename(&old, target);
            }
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("Cannot replace the installed launcher: {e}"));
        }
        let _ = std::fs::remove_file(&old);
    }
    Ok(())
}

#[cfg(windows)]
fn register(dir: &Path, target: &Path) -> Result<(), String> {
    let mut errs: Vec<String> = Vec::new();

    match shortcut_path().map(|lnk| create_shortcut(&lnk, target)) {
        Some(Ok(())) => {}
        other => errs.push(format!("Could not create the Start Menu shortcut: {other:?}.")),
    }

    // "Apps & features" entry (per-user, so no admin rights are needed).
    let icon = format!("\"{}\",0", target.display());
    let uninstall = format!("\"{}\" --uninstall", target.display());
    let size_kb = std::fs::metadata(target).map(|m| m.len() / 1024).unwrap_or(0) as u32;
    let date = chrono::Local::now().format("%Y%m%d").to_string();
    let values = [
        ("DisplayName", Value::Text(APP_NAME.to_string())),
        ("DisplayVersion", Value::Text(env!("CARGO_PKG_VERSION").to_string())),
        ("Publisher", Value::Text("Nyx".to_string())),
        ("DisplayIcon", Value::Text(icon)),
        ("InstallLocation", Value::Text(dir.display().to_string())),
        ("UninstallString", Value::Text(uninstall)),
        ("NoModify", Value::Number(1)),
        ("NoRepair", Value::Number(1)),
        ("EstimatedSize", Value::Number(size_kb)),
        ("InstallDate", Value::Text(date)),
    ];
    for (name, value) in values {
        if !reg_set(UNINSTALL_KEY, Some(name), value) {
            errs.push(format!("Could not write the uninstall entry ({name})."));
            break;
        }
    }

    // App Paths lets "NyxLauncher" work from the Run box and app search.
    if !reg_set(APP_PATH_KEY, None, Value::Text(target.display().to_string()))
        || !reg_set(APP_PATH_KEY, Some("Path"), Value::Text(dir.display().to_string()))
    {
        errs.push("Could not write the App Paths entry.".to_string());
    }

    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.join(" "))
    }
}

/// Text the way Windows wants it: UTF-16 with a zero at the end.
#[cfg(windows)]
fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.as_ref().encode_wide().chain([0]).collect()
}

#[cfg(windows)]
fn create_shortcut(lnk: &Path, target: &Path) -> windows::core::Result<()> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    let dir = target.parent().unwrap_or(target);
    let (file, to, folder, about) = (wide(lnk), wide(target), wide(dir), wide("Nyx Launcher - Minecraft launcher for the Nyx client"));
    if let Some(menu) = lnk.parent() {
        std::fs::create_dir_all(menu)?;
    }
    // SAFETY: every text outlives the calls, and COM is closed after the last object is gone.
    unsafe {
        let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let made = (|| {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(PCWSTR(to.as_ptr()))?;
            link.SetWorkingDirectory(PCWSTR(folder.as_ptr()))?;
            link.SetIconLocation(PCWSTR(to.as_ptr()), 0)?;
            link.SetDescription(PCWSTR(about.as_ptr()))?;
            link.cast::<IPersistFile>()?.Save(PCWSTR(file.as_ptr()), true)
        })();
        if started {
            CoUninitialize();
        }
        made
    }
}

/// Writes one value of a key under HKCU, which is made when it is missing. No name is the key's own value.
#[cfg(windows)]
fn reg_set(key: &str, name: Option<&str>, value: Value) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ};

    let (key, name) = (wide(key), name.map(wide));
    let (kind, data) = match value {
        Value::Text(t) => (REG_SZ, wide(t).iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>()),
        Value::Number(n) => (REG_DWORD, n.to_le_bytes().to_vec()),
    };
    let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
    // SAFETY: the texts and the data outlive the call, and the length is the data's own.
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), name, kind.0, Some(data.as_ptr().cast()), data.len() as u32).is_ok() }
}

#[cfg(windows)]
enum Value {
    Text(String),
    Number(u32),
}

#[cfg(windows)]
fn key_exists(key: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ};

    let (key, mut open) = (wide(key), HKEY::default());
    // SAFETY: the key is closed again only when it was opened.
    unsafe {
        let found = RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), None, KEY_READ, &mut open).is_ok();
        if found {
            let _ = RegCloseKey(open);
        }
        found
    }
}

#[cfg(windows)]
fn reg_delete(key: &str) {
    let key = wide(key);
    // SAFETY: the text outlives the call.
    let _ = unsafe { windows::Win32::System::Registry::RegDeleteTreeW(windows::Win32::System::Registry::HKEY_CURRENT_USER, windows::core::PCWSTR(key.as_ptr())) };
}

/// Opens a web page in the browser. Only web pages: the addresses come from the internet.
#[cfg(windows)]
pub fn open_page(url: &str) {
    use windows::core::{w, PCWSTR};
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return;
    }
    let url = wide(url);
    // SAFETY: the text outlives the call.
    unsafe { windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), PCWSTR(url.as_ptr()), None, None, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL) };
}

/// Starts the installed launcher in place of this process.
pub fn relaunch(target: &Path) -> bool {
    let mut cmd = Command::new(target);
    if let Some(dir) = target.parent() {
        cmd.current_dir(dir);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn().is_ok()
}

#[cfg(windows)]
pub fn uninstall() -> ! {
    if let Some(lnk) = shortcut_path() {
        let _ = std::fs::remove_file(lnk);
    }
    reg_delete(UNINSTALL_KEY);
    reg_delete(APP_PATH_KEY);
    if let Some(dir) = install_dir() {
        let target = dir.join(EXE_NAME);
        let running_installed = std::env::current_exe()
            .map(|c| same_path(&std::fs::canonicalize(&c).unwrap_or(c), &target))
            .unwrap_or(false);
        if running_installed {
            // A running exe cannot be deleted, but it can be moved: Windows empties its temp folder by itself.
            let temp = std::env::temp_dir();
            let _ = std::env::set_current_dir(&temp);
            let _ = std::fs::rename(&target, temp.join(format!("NyxLauncher-removed-{}.exe", std::process::id())));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    // User data in %APPDATA%\NyxLauncher (settings, instances, mods) is kept.
    std::process::exit(0);
}

#[cfg(not(windows))]
pub fn uninstall() -> ! {
    std::process::exit(0);
}

#[cfg(windows)]
fn log_error(msg: &str) {
    let Some(base) = std::env::var_os("APPDATA") else {
        return;
    };
    let dir = PathBuf::from(base).join("NyxLauncher");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("install.log"))
    {
        use std::io::Write;
        let _ = writeln!(f, "{} {msg}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn shortcut_and_registry() {
        let dir = std::env::temp_dir().join(format!("nyx-install-test-{}", std::process::id()));
        let exe = std::env::current_exe().unwrap();
        create_shortcut(&dir.join("menu").join("Nyx.lnk"), &exe).unwrap();
        let link = std::fs::read(dir.join("menu").join("Nyx.lnk")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let name = wide(exe.file_name().unwrap());
        let name: Vec<u8> = name[..name.len() - 1].iter().flat_map(|c| c.to_le_bytes()).collect();
        assert!(link.windows(name.len()).any(|w| w == name), "the shortcut points somewhere else");

        let key = format!(r"Software\NyxLauncherTest{}", std::process::id());
        assert!(!key_exists(&key));
        assert!(reg_set(&key, None, Value::Text("ünder".into())) && reg_set(&key, Some("Size"), Value::Number(7)));
        assert!(key_exists(&key));
        // Read back by Windows' own tool.
        let out = Command::new("reg.exe").args(["query", &format!(r"HKCU\{key}")]).output().unwrap();
        let out = String::from_utf8_lossy(&out.stdout).to_string();
        reg_delete(&key);
        assert!(out.contains("REG_SZ") && out.contains("nder") && out.contains("0x7"), "{out}");
        assert!(!key_exists(&key));
    }
}
