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

#[cfg(windows)]
fn hide_console(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000);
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

    if !create_shortcut(target) {
        errs.push("Could not create the Start Menu shortcut.".to_string());
    }

    // "Apps & features" entry (per-user, so no admin rights are needed).
    let icon = format!("\"{}\",0", target.display());
    let uninstall = format!("\"{}\" --uninstall", target.display());
    let size_kb = std::fs::metadata(target).map(|m| m.len() / 1024).unwrap_or(0).to_string();
    let date = chrono::Local::now().format("%Y%m%d").to_string();
    let values: [(&str, &str, String); 10] = [
        ("DisplayName", "REG_SZ", APP_NAME.to_string()),
        ("DisplayVersion", "REG_SZ", env!("CARGO_PKG_VERSION").to_string()),
        ("Publisher", "REG_SZ", "Nyx".to_string()),
        ("DisplayIcon", "REG_SZ", icon),
        ("InstallLocation", "REG_SZ", dir.display().to_string()),
        ("UninstallString", "REG_SZ", uninstall),
        ("NoModify", "REG_DWORD", "1".to_string()),
        ("NoRepair", "REG_DWORD", "1".to_string()),
        ("EstimatedSize", "REG_DWORD", size_kb),
        ("InstallDate", "REG_SZ", date),
    ];
    for (name, ty, value) in &values {
        if !reg_add(UNINSTALL_KEY, Some(name), ty, value) {
            errs.push(format!("Could not write the uninstall entry ({name})."));
            break;
        }
    }

    // App Paths lets "NyxLauncher" work from the Run box and app search.
    if !reg_add(APP_PATH_KEY, None, "REG_SZ", &target.display().to_string())
        || !reg_add(APP_PATH_KEY, Some("Path"), "REG_SZ", &dir.display().to_string())
    {
        errs.push("Could not write the App Paths entry.".to_string());
    }

    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.join(" "))
    }
}

#[cfg(windows)]
fn powershell(script: &str, envs: &[(&str, &Path)]) -> Command {
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        script,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    for (key, value) in envs {
        cmd.env(key, value);
    }
    hide_console(&mut cmd);
    cmd
}

#[cfg(windows)]
fn create_shortcut(target: &Path) -> bool {
    let Some(lnk) = shortcut_path() else {
        return false;
    };
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$dir = Split-Path -Parent $env:NYX_LNK
if (-not (Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
$shell = New-Object -ComObject WScript.Shell
$sc = $shell.CreateShortcut($env:NYX_LNK)
$sc.TargetPath = $env:NYX_TARGET
$sc.WorkingDirectory = Split-Path -Parent $env:NYX_TARGET
$sc.IconLocation = "$env:NYX_TARGET,0"
$sc.Description = 'Nyx Launcher - Minecraft launcher for the Nyx client'
$sc.Save()
"#;
    let ok = powershell(SCRIPT, &[("NYX_LNK", &lnk), ("NYX_TARGET", target)])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    ok && lnk.is_file()
}

#[cfg(windows)]
fn run_reg(args: &[&str]) -> bool {
    let mut cmd = Command::new("reg.exe");
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_console(&mut cmd);
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

#[cfg(windows)]
fn reg_add(key: &str, name: Option<&str>, ty: &str, value: &str) -> bool {
    let full = format!("HKCU\\{key}");
    match name {
        Some(n) => run_reg(&["add", &full, "/v", n, "/t", ty, "/d", value, "/f"]),
        None => run_reg(&["add", &full, "/ve", "/t", ty, "/d", value, "/f"]),
    }
}

#[cfg(windows)]
fn key_exists(key: &str) -> bool {
    run_reg(&["query", &format!("HKCU\\{key}")])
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
    let _ = run_reg(&["delete", &format!("HKCU\\{UNINSTALL_KEY}"), "/f"]);
    let _ = run_reg(&["delete", &format!("HKCU\\{APP_PATH_KEY}"), "/f"]);
    if let Some(dir) = install_dir() {
        let target = dir.join(EXE_NAME);
        let running_installed = std::env::current_exe()
            .map(|c| same_path(&std::fs::canonicalize(&c).unwrap_or(c), &target))
            .unwrap_or(false);
        if running_installed {
            // A running exe cannot delete itself. Clean the folder after this process ends.
            let script = "Start-Sleep -Milliseconds 800; Remove-Item -LiteralPath $env:NYX_DIR -Recurse -Force -ErrorAction SilentlyContinue";
            let _ = powershell(script, &[("NYX_DIR", &dir)]).spawn();
        } else {
            let _ = std::fs::remove_dir_all(&dir);
        }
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
