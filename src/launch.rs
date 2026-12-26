//! The launcher engine: settings, accounts, instances, downloads, mod setup and starting the game.

use crate::worlds;
use crate::auth;
use crate::client;
use crate::market;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub const LAUNCHER_NAME: &str = "NyxLauncher";
pub const LAUNCHER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Public client id of the open-source Prism Launcher Azure app.
/// It allows the device-code sign-in flow. You can set your own in Settings.
pub const DEFAULT_CLIENT_ID: &str = "c36a9fb6-4f2a-41ff-90bd-ae7cc92031eb";

const FABRIC_LOADER: &str = "0.20.1";
const VERSION_MANIFEST_URL: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const JAVA_LIST_URL: &str = "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";
/// Mojang's name for Java 25, which runs every version in GAMES.
const JAVA_COMPONENT: &str = "java-runtime-epsilon";
const RESOURCES_URL: &str = "https://resources.download.minecraft.net";

/// The Nyx inside this launcher. GitHub may have a newer one, see client.rs.
pub const NYX_VERSION: &str = "0.3.0";

/// The mods for one Minecraft version, or for a few that take the same files.
pub struct Build {
    /// The Minecraft in the names of released Nyx jars.
    pub label: &'static str,
    /// Nyx and Nyx+.
    pub nyx: [&'static [u8]; 2],
    pub api: &'static [u8],
    pub api_name: &'static str,
}

macro_rules! build {
    ($label:literal, $api:literal) => {
        Build {
            label: $label,
            nyx: [
                include_bytes!(concat!("../assets/mods/NyxClient-0.3.0+", $label, ".jar")),
                include_bytes!(concat!("../assets/mods/NyxClientPlus-0.3.0+", $label, ".jar")),
            ],
            api: include_bytes!(concat!("../assets/mods/", $api)),
            api_name: $api,
        }
    };
}

static BUILDS: [Build; 4] = [
    build!("26.3", "fabric-api-0.169.4+26.3.jar"),
    build!("26.2", "fabric-api-0.161.2+26.2.jar"),
    build!("26.1", "fabric-api-0.155.5+26.1.2.jar"),
    build!("1.21.11", "fabric-api-0.141.7+1.21.11.jar"),
];

/// Every Minecraft version Nyx runs on, the newest first.
pub static GAMES: [(&str, &Build); 6] = [
    ("26.3", &BUILDS[0]),
    ("26.2", &BUILDS[1]),
    ("26.1.2", &BUILDS[2]),
    ("26.1.1", &BUILDS[2]),
    ("26.1", &BUILDS[2]),
    ("1.21.11", &BUILDS[3]),
];

/// What instances from before there was a choice run on.
fn first_game() -> String {
    "26.3".into()
}

pub fn builds() -> &'static [Build] {
    &BUILDS
}

pub const PUBLIC_SKIES: [(&str, &str); 8] = [
    ("star-river", "Star river"),
    ("black-hole", "Black hole"),
    ("eclipse", "Eclipse"),
    ("ringed-world", "Ringed world"),
    ("moonlit-clouds", "Moonlit clouds"),
    ("silver-aurora", "Silver aurora"),
    ("liquid", "Liquid"),
    ("contours", "Contours"),
];

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Account {
    pub uuid: String,
    pub name: String,
    pub access_token: String,
    pub refresh_token: String,
    #[serde(default)]
    pub xuid: String,
    /// Unix time (seconds) when the Minecraft token expires.
    #[serde(default)]
    pub expires_at: u64,
    /// URL of the player's skin image (empty when unknown).
    #[serde(default)]
    pub skin_url: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct InstalledMod {
    pub title: String,
    pub filename: String,
    pub source: String,
    pub project_id: String,
    #[serde(default)]
    pub version: String,
    /// Mod icon (may be empty for old records or mods without an icon).
    #[serde(default)]
    pub icon_url: String,
    /// Web page of the mod on Modrinth or CurseForge (may be empty).
    #[serde(default)]
    pub page_url: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Instance {
    pub id: String,
    pub name: String,
    pub memory_mb: u32,
    pub edition: String,
    /// The first instance keeps the old shared game folder and its worlds.
    #[serde(default)]
    pub legacy: bool,
    #[serde(default)]
    pub mods: Vec<InstalledMod>,
    /// The optimisation mods were added once. What the player removes after that stays removed.
    #[serde(default)]
    pub tuned: bool,
    #[serde(default = "first_game")]
    pub minecraft: String,
}

impl Instance {
    pub fn plus(&self) -> bool {
        self.edition == "nyxplus"
    }

    /// The mods for its Minecraft. A version from a newer launcher that this one doesn't know gets the newest.
    pub fn build(&self) -> &'static Build {
        GAMES.iter().find(|g| g.0 == self.minecraft).unwrap_or(&GAMES[0]).1
    }

    pub fn edition_label(&self) -> &'static str {
        if self.plus() {
            "Nyx+"
        } else {
            "Nyx"
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Settings {
    #[serde(default)]
    pub active_account: String,
    #[serde(default)]
    pub active_instance: String,
    #[serde(default)]
    pub java_path: String,
    #[serde(default)]
    pub sky: String,
    #[serde(default)]
    pub client_id: String,
    /// The day the bar about a new launcher was closed; it comes back the day after.
    #[serde(default)]
    pub update_hidden: String,
    /// The same for the bar about instances with an old Nyx.
    #[serde(default)]
    pub nyx_hidden: String,
    #[serde(default)]
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub instances: Vec<Instance>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            active_account: String::new(),
            active_instance: String::new(),
            java_path: String::new(),
            sky: "black-hole".to_string(),
            client_id: DEFAULT_CLIENT_ID.to_string(),
            update_hidden: String::new(),
            nyx_hidden: String::new(),
            accounts: Vec::new(),
            instances: Vec::new(),
        }
    }
}

impl Settings {
    pub fn account(&self) -> Option<&Account> {
        self.accounts
            .iter()
            .find(|a| a.uuid == self.active_account)
            .or_else(|| self.accounts.first())
    }

    pub fn instance(&self) -> Option<&Instance> {
        self.instances
            .iter()
            .find(|i| i.id == self.active_instance)
            .or_else(|| self.instances.first())
    }

    pub fn account_mut(&mut self, uuid: &str) -> Option<&mut Account> {
        self.accounts.iter_mut().find(|a| a.uuid == uuid)
    }

    pub fn instance_mut(&mut self, id: &str) -> Option<&mut Instance> {
        self.instances.iter_mut().find(|i| i.id == id)
    }
}

#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
    /// Old shared game folder, used by the first ("Default") instance.
    pub game: PathBuf,
    pub instances: PathBuf,
    pub libraries: PathBuf,
    pub assets: PathBuf,
    pub versions: PathBuf,
    pub natives: PathBuf,
    pub logs: PathBuf,
}

impl Paths {
    pub fn new() -> Self {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        Self::at(&base.join("NyxLauncher"))
    }

    pub fn at(root: &Path) -> Self {
        let game = root.join("game");
        Paths {
            instances: root.join("instances"),
            libraries: root.join("libraries"),
            assets: root.join("assets"),
            versions: root.join("versions"),
            natives: root.join("natives"),
            logs: root.join("logs"),
            game,
            root: root.to_path_buf(),
        }
    }

    pub fn game_dir(&self, inst: &Instance) -> PathBuf {
        if inst.legacy {
            self.game.clone()
        } else {
            self.instances.join(&inst.id).join("game")
        }
    }

    pub fn mods_dir(&self, inst: &Instance) -> PathBuf {
        self.game_dir(inst).join("mods")
    }

    pub fn natives_dir(&self, inst: &Instance) -> PathBuf {
        self.natives.join(&inst.id)
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn load_settings() -> Settings {
    let paths = Paths::new();
    let p = paths.root.join("settings.json");
    let raw = fs::read_to_string(&p).ok();
    let mut settings: Settings = raw
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    if settings.client_id.trim().is_empty() {
        settings.client_id = DEFAULT_CLIENT_ID.to_string();
    }
    if settings.sky.is_empty() {
        settings.sky = "black-hole".to_string();
    }
    let mut dirty = false;

    // First run of this version: make a "Default" instance from the old settings.
    if settings.instances.is_empty() {
        let old: serde_json::Value = raw
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or(serde_json::Value::Null);
        let memory = old
            .get("memory_mb")
            .and_then(|v| v.as_u64())
            .unwrap_or(4096) as u32;
        let edition = old
            .get("edition")
            .and_then(|v| v.as_str())
            .unwrap_or("nyx")
            .to_string();
        let inst = Instance {
            id: "default".to_string(),
            name: "Default".to_string(),
            memory_mb: memory.clamp(1024, 32768),
            edition: if edition == "nyxplus" {
                "nyxplus".to_string()
            } else {
                "nyx".to_string()
            },
            legacy: paths.game.exists(),
            mods: Vec::new(),
            tuned: false,
            minecraft: GAMES[0].0.to_string(),
        };
        settings.active_instance = inst.id.clone();
        settings.instances.push(inst);
        dirty = true;
    }

    if !settings.instances.iter().any(|i| i.id == settings.active_instance) {
        settings.active_instance = settings.instances[0].id.clone();
        dirty = true;
    }
    if !settings
        .accounts
        .iter()
        .any(|a| a.uuid == settings.active_account)
    {
        settings.active_account = settings
            .accounts
            .first()
            .map(|a| a.uuid.clone())
            .unwrap_or_default();
        dirty = true;
    }
    if dirty {
        save_settings(&settings);
    }
    take_game_accounts(&mut settings);
    settings
}

/// Logins that were added or renewed inside the game wait in game-accounts.json.
pub fn take_game_accounts(settings: &mut Settings) {
    let file = Paths::new().root.join("game-accounts.json");
    let Ok(raw) = fs::read_to_string(&file) else {
        return;
    };
    // An unreadable file stays where it is: it may hold the only copy of a login.
    let Ok(list) = serde_json::from_str::<Vec<Account>>(&raw) else {
        return;
    };
    merge_accounts(settings, list);
    if save_settings(settings) {
        let _ = fs::remove_file(&file);
    }
}

fn merge_accounts(settings: &mut Settings, list: Vec<Account>) {
    for mut new in list {
        match settings.account_mut(&new.uuid) {
            Some(old) if old.expires_at >= new.expires_at => {}
            Some(old) => {
                if new.skin_url.is_empty() {
                    new.skin_url = std::mem::take(&mut old.skin_url);
                }
                *old = new;
            }
            None => settings.accounts.push(new),
        }
    }
    if settings.active_account.is_empty() {
        settings.active_account = settings.accounts.first().map(|a| a.uuid.clone()).unwrap_or_default();
    }
}

/// Returns whether the settings reached the disk.
pub fn save_settings(s: &Settings) -> bool {
    let paths = Paths::new();
    let _ = fs::create_dir_all(&paths.root);
    if let Ok(text) = serde_json::to_string_pretty(s) {
        // Write the new file first, then swap it in, so a crash cannot leave half a file.
        let target = paths.root.join("settings.json");
        let tmp = paths.root.join("settings.json.tmp");
        if fs::write(&tmp, &text).is_err() {
            return false;
        }
        if fs::rename(&tmp, &target).is_err() {
            // Windows can refuse the swap if another process holds the file open.
            let saved = fs::write(&target, &text).is_ok();
            let _ = fs::remove_file(&tmp);
            return saved;
        }
        return true;
    }
    false
}

pub enum Event {
    Status { text: String, frac: Option<f32> },
    Log(String),
    Prepared(String),
    AccountUpdated(Account),
    /// Optimisation mods were added to the instance; true when none is missing.
    Tuned(Vec<InstalledMod>, bool),
    Launched,
    /// With what went wrong, when it did.
    Exited(Option<i32>, Option<crate::crash::Crash>),
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct JavaInfo {
    pub path: String,
    pub version: String,
    pub major: u32,
}

#[cfg(windows)]
pub fn hide_console(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000);
}

#[cfg(not(windows))]
pub fn hide_console(_cmd: &mut Command) {}

pub fn probe_java(path: &Path) -> Option<JavaInfo> {
    let mut cmd = Command::new(path);
    cmd.arg("-version").stdout(Stdio::null()).stderr(Stdio::piped());
    hide_console(&mut cmd);
    let out = cmd.output().ok()?;
    let text = String::from_utf8_lossy(&out.stderr);
    let start = text.find("version \"")? + "version \"".len();
    let end = start + text[start..].find('"')?;
    let ver = &text[start..end];
    let mut parts = ver.split('.');
    let mut major: u32 = parts.next()?.parse().ok()?;
    if major == 1 {
        major = parts.next()?.parse().ok()?;
    }
    Some(JavaInfo {
        path: path.to_string_lossy().into_owned(),
        version: ver.to_string(),
        major,
    })
}

/// Find every Java on the machine and pick the best one that is 25 or newer.
pub fn find_java(preferred: &str) -> Option<JavaInfo> {
    let mut cands: Vec<PathBuf> = Vec::new();
    let preferred = preferred.trim();
    if !preferred.is_empty() {
        cands.push(PathBuf::from(preferred));
    }
    if let Ok(jh) = std::env::var("JAVA_HOME") {
        cands.push(PathBuf::from(jh).join("bin").join("java.exe"));
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(v) = std::env::var(var) {
            let p = PathBuf::from(v);
            roots.push(p.join("Java"));
            roots.push(p.join("Eclipse Adoptium"));
            roots.push(p.join("Microsoft"));
            roots.push(p.join("Zulu"));
            roots.push(p.join("BellSoft"));
            roots.push(p.join("Amazon Corretto"));
            roots.push(p.join("Oracle").join("Java"));
        }
    }
    if let Ok(la) = std::env::var("LOCALAPPDATA") {
        let p = PathBuf::from(la);
        roots.push(p.join("Programs").join("openjdk"));
        roots.push(p.join("Programs").join("Eclipse Adoptium"));
        roots.push(p.join("Programs").join("Microsoft"));
    }
    for root in roots {
        if let Ok(rd) = fs::read_dir(&root) {
            for e in rd.flatten() {
                let j = e.path().join("bin").join("java.exe");
                if j.is_file() {
                    cands.push(j);
                }
            }
        }
    }
    cands.push(PathBuf::from("java"));
    // Development only: a PC without Java.
    if cfg!(debug_assertions) && std::env::var_os("NYX_NO_JAVA").is_some() {
        cands.clear();
    }
    cands.push(java_exe(&Paths::new().root.join("java")));
    let found: Vec<JavaInfo> = thread::scope(|s| {
        let handles: Vec<_> = cands
            .into_iter()
            .map(|c| s.spawn(move || probe_java(&c)))
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect()
    });
    found
        .into_iter()
        .filter(|j| j.major >= 25)
        .max_by_key(|j| j.major)
}

fn java_exe(dir: &Path) -> PathBuf {
    dir.join("bin").join("java.exe")
}

/// Downloads the Java that Mojang made for the game into `dir`. It only gets there when it is complete.
fn fetch_java(client: &reqwest::blocking::Client, dir: &Path, tx: &Sender<Event>) -> Result<JavaInfo, String> {
    let list = json_get(JAVA_LIST_URL, client)?;
    let url = list["windows-x64"][JAVA_COMPONENT][0]["manifest"]["url"].as_str().ok_or("Mojang has no Java for this PC")?;
    let manifest = json_get(url, client)?;
    // What an interrupted download left there is used again.
    let part = dir.with_extension("part");
    let jobs = manifest["files"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, f)| {
            let raw = &f["downloads"]["raw"];
            Some(FileJob {
                url: raw["url"].as_str()?.to_string(),
                path: part.join(name),
                sha1: Some(raw["sha1"].as_str()?.to_string()),
                size: raw["size"].as_u64()?,
            })
        })
        .collect();
    download_all(client, jobs, 12, "Downloading Java", (0.0, 1.0), tx)?;
    let _ = fs::remove_dir_all(dir);
    fs::rename(&part, dir).map_err(|e| e.to_string())?;
    probe_java(&java_exe(dir)).ok_or_else(|| "it does not start".to_string())
}

struct FileJob {
    url: String,
    path: PathBuf,
    sha1: Option<String>,
    size: u64,
}

pub fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

fn sha1_file(path: &Path) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let mut hasher = Sha1::new();
    std::io::copy(&mut f, &mut hasher).ok()?;
    Some(hex(&hasher.finalize()))
}

fn ensure_file(client: &reqwest::blocking::Client, job: &FileJob) -> Result<(), String> {
    if let Ok(meta) = fs::metadata(&job.path) {
        let size_ok = job.size == 0 || meta.len() == job.size;
        if size_ok {
            let hash_ok = match &job.sha1 {
                Some(want) => sha1_file(&job.path).as_deref() == Some(want.as_str()),
                None => true,
            };
            if hash_ok {
                return Ok(());
            }
        }
    }
    let mut last_err = String::new();
    for _ in 0..4 {
        let attempt = (|| -> Result<(), String> {
            let resp = client
                .get(&job.url)
                .send()
                .map_err(|e| format!("{e}"))?
                .error_for_status()
                .map_err(|e| format!("{e}"))?;
            let bytes = resp.bytes().map_err(|e| format!("{e}"))?;
            if let Some(want) = &job.sha1 {
                let got = hex(&Sha1::digest(&bytes));
                if &got != want {
                    return Err("hash mismatch".to_string());
                }
            }
            if let Some(parent) = job.path.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("{e}"))?;
            }
            let tmp = PathBuf::from(format!("{}.nyxpart", job.path.display()));
            fs::write(&tmp, &bytes).map_err(|e| format!("{e}"))?;
            fs::rename(&tmp, &job.path).map_err(|e| format!("{e}"))?;
            Ok(())
        })();
        match attempt {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = e;
                thread::sleep(Duration::from_millis(350));
            }
        }
    }
    Err(format!("{}: {last_err}", job.url))
}

struct DlShared {
    queue: Mutex<VecDeque<FileJob>>,
    done: AtomicU64,
    error: Mutex<Option<String>>,
    permille: AtomicU32,
}

fn download_all(
    client: &reqwest::blocking::Client,
    jobs: Vec<FileJob>,
    workers: usize,
    label: &str,
    phase: (f32, f32),
    tx: &Sender<Event>,
) -> Result<(), String> {
    let total: u64 = jobs.iter().map(|j| j.size).sum();
    let shared = Arc::new(DlShared {
        queue: Mutex::new(jobs.into()),
        done: AtomicU64::new(0),
        error: Mutex::new(None),
        permille: AtomicU32::new(0),
    });
    let total_safe = total.max(1);
    let send_status = |done: u64| {
        let frac = phase.0 + (done as f32 / total_safe as f32) * (phase.1 - phase.0);
        let _ = tx.send(Event::Status {
            text: format!(
                "{} · {:.0} / {:.0} MB",
                label,
                done as f64 / 1e6,
                total as f64 / 1e6
            ),
            frac: Some(frac.clamp(0.0, 1.0)),
        });
    };
    send_status(0);
    let worker_count = workers.min(shared.queue.lock().unwrap().len().max(1));
    thread::scope(|s| {
        for _ in 0..worker_count {
            let shared = Arc::clone(&shared);
            let tx = tx.clone();
            s.spawn(move || loop {
                if shared.error.lock().unwrap().is_some() {
                    break;
                }
                let job = shared.queue.lock().unwrap().pop_front();
                let Some(job) = job else { break };
                match ensure_file(client, &job) {
                    Ok(()) => {
                        let done = shared.done.fetch_add(job.size, Ordering::SeqCst) + job.size;
                        let pm = (done as u128 * 1000 / total_safe as u128) as u32;
                        let prev = shared.permille.fetch_max(pm, Ordering::SeqCst);
                        if pm >= prev + 5 || done >= total {
                            let frac = phase.0
                                + (done as f32 / total_safe as f32) * (phase.1 - phase.0);
                            let _ = tx.send(Event::Status {
                                text: format!(
                                    "{} · {:.0} / {:.0} MB",
                                    label,
                                    done as f64 / 1e6,
                                    total as f64 / 1e6
                                ),
                                frac: Some(frac.clamp(0.0, 1.0)),
                            });
                        }
                    }
                    Err(e) => {
                        *shared.error.lock().unwrap() = Some(e);
                        break;
                    }
                }
            });
        }
    });
    if let Some(e) = shared.error.lock().unwrap().clone() {
        return Err(e);
    }
    send_status(total);
    Ok(())
}

fn json_get(url: &str, client: &reqwest::blocking::Client) -> Result<serde_json::Value, String> {
    let text = client
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.text())
        .map_err(|e| format!("Could not reach {url}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("Bad data from {url}: {e}"))
}

fn current_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else {
        "linux"
    }
}

fn current_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x86"
    }
}

fn rules_allow(rules: Option<&Vec<serde_json::Value>>) -> bool {
    let Some(rules) = rules else { return true };
    let mut allow = false;
    for r in rules {
        let action = r["action"].as_str().unwrap_or("allow");
        let mut matches = true;
        if let Some(os) = r.get("os") {
            if let Some(name) = os["name"].as_str() {
                if name != current_os() {
                    matches = false;
                }
            }
            if let Some(arch) = os["arch"].as_str() {
                if arch != current_arch() {
                    matches = false;
                }
            }
        }
        if let Some(features) = r["features"].as_object() {
            for (_, v) in features {
                if v.as_bool().unwrap_or(false) {
                    matches = false;
                }
            }
        }
        if matches {
            allow = action == "allow";
        }
    }
    allow
}

fn maven_path(name: &str) -> String {
    let parts: Vec<&str> = name.split(':').collect();
    if parts.len() < 3 {
        return name.to_string();
    }
    let group = parts[0].replace('.', "/");
    let artifact = parts[1];
    let version = parts[2];
    let file = match parts.get(3) {
        Some(classifier) => format!("{artifact}-{version}-{classifier}.jar"),
        None => format!("{artifact}-{version}.jar"),
    };
    format!("{group}/{artifact}/{version}/{file}")
}

fn send_log(tx: &Sender<Event>, log: &Arc<Mutex<File>>, line: &str) {
    let _ = tx.send(Event::Log(line.to_string()));
    if let Ok(mut f) = log.lock() {
        let _ = writeln!(f, "{line}");
    }
}

/// Replace every ${key} in a string with its value.
fn substitute(input: &str, map: &[(String, String)]) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find('}') {
            let key = &after[..end];
            if let Some((_, val)) = map.iter().find(|(k, _)| k == key) {
                out.push_str(val);
            } else {
                out.push_str("${");
                out.push_str(key);
                out.push('}');
            }
            rest = &after[end + 1..];
        } else {
            out.push_str("${");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn collect_args(list: &[serde_json::Value], map: &[(String, String)], out: &mut Vec<String>) {
    for item in list {
        match item {
            serde_json::Value::String(s) => out.push(substitute(s, map)),
            serde_json::Value::Object(_) => {
                let rules = item["rules"].as_array();
                if !rules_allow(rules) {
                    continue;
                }
                match &item["value"] {
                    serde_json::Value::String(s) => out.push(substitute(s, map)),
                    serde_json::Value::Array(arr) => {
                        for v in arr {
                            if let Some(s) = v.as_str() {
                                out.push(substitute(s, map));
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

pub fn write_if_different(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() == bytes.len() as u64 {
            if let Ok(existing) = fs::read(path) {
                if existing == bytes {
                    return Ok(());
                }
            }
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(path, bytes).map_err(|e| e.to_string())
}

/// `join`: the address of a server to go to right away.
pub fn start_job(settings: Settings, instance: Instance, join: Option<String>, tx: Sender<Event>, spawn_game: bool) {
    thread::spawn(move || {
        if let Err(e) = run_job(&settings, &instance, join, &tx, spawn_game) {
            let _ = tx.send(Event::Log(format!("Error: {e}")));
            let _ = tx.send(Event::Failed(e));
        }
    });
}

fn run_job(
    settings: &Settings,
    instance: &Instance,
    join: Option<String>,
    tx: &Sender<Event>,
    spawn_game: bool,
) -> Result<(), String> {
    let paths = Paths::new();
    let game_dir = paths.game_dir(instance);
    let mods_dir = paths.mods_dir(instance);
    let natives = paths.natives_dir(instance);
    for d in [
        &paths.root,
        &paths.instances,
        &game_dir,
        &mods_dir,
        &paths.libraries,
        &paths.assets,
        &paths.versions,
        &natives,
        &paths.logs,
    ] {
        fs::create_dir_all(d).map_err(|e| format!("Cannot create {}: {e}", d.display()))?;
    }
    let log_file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(paths.logs.join("latest.log"))
        .map_err(|e| format!("Cannot open log: {e}"))?;
    let log = Arc::new(Mutex::new(log_file));
    send_log(tx, &log, &format!("Nyx Launcher {LAUNCHER_VERSION}"));
    send_log(tx, &log, &format!("Instance: {}", instance.name));

    let status = |text: &str, frac: f32| {
        let _ = tx.send(Event::Status {
            text: text.to_string(),
            frac: Some(frac),
        });
    };

    let client = reqwest::blocking::Client::builder()
        .user_agent(format!("{LAUNCHER_NAME}/{LAUNCHER_VERSION}"))
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(900))
        .build()
        .map_err(|e| format!("Network error: {e}"))?;

    // ---- Java ----
    status("Finding Java 25…", 0.01);
    let java = match find_java(&settings.java_path) {
        Some(java) => java,
        None => fetch_java(&client, &paths.root.join("java"), tx).map_err(|e| format!("Could not download Java 25: {e}"))?,
    };
    send_log(
        tx,
        &log,
        &format!("Java {} ({}) at {}", java.version, java.major, java.path),
    );

    // ---- Account ----
    status("Checking account…", 0.02);
    let account = settings.account().cloned().ok_or_else(|| {
        "No Microsoft account yet. Add one on the Accounts page.".to_string()
    })?;
    let client_id = if settings.client_id.trim().is_empty() {
        DEFAULT_CLIENT_ID
    } else {
        settings.client_id.trim()
    };
    let (account, refreshed) = match auth::ensure_fresh(&client, client_id, &account) {
        Ok(v) => v,
        Err(err) => {
            // Microsoft may already have replaced the refresh token. Keep the new one
            // so the next try still works, even if this try failed later in the chain.
            if let Some(rotated) = err.rotated_refresh {
                let mut updated = account.clone();
                updated.refresh_token = rotated;
                updated.access_token.clear();
                updated.expires_at = 0;
                let _ = tx.send(Event::AccountUpdated(updated));
            }
            return Err(format!(
                "The Microsoft session for {} could not be renewed ({}). Sign in again on the Accounts page.",
                account.name, err.message
            ));
        }
    };
    if refreshed {
        send_log(tx, &log, &format!("Renewed the session for {}", account.name));
        let _ = tx.send(Event::AccountUpdated(account.clone()));
    }
    send_log(tx, &log, &format!("Account: {} ({})", account.name, account.uuid));

    let minecraft = instance.minecraft.as_str();
    if !GAMES.iter().any(|g| g.0 == minecraft) {
        return Err(format!("This launcher has no Nyx for Minecraft {minecraft}. Pick another version for this instance."));
    }
    send_log(tx, &log, &format!("Minecraft {minecraft}"));
    worlds::before_new_minecraft(&game_dir, minecraft, &|s| status(&s, 0.03))?;

    // ---- Mods ----
    status("Installing Nyx…", 0.03);
    let plus = instance.plus();
    let (version, problem) = client::install(&client, &paths.root.join("client"), &mods_dir, plus, instance.build(), &|s| status(s, 0.03))?;
    if let Some(p) = problem {
        send_log(tx, &log, &format!("No Nyx update this time: {p}"));
    }
    // Drop records of mods whose file was removed by hand.
    for m in &instance.mods {
        if !mods_dir.join(&m.filename).exists() {
            send_log(tx, &log, &format!("Mod file missing: {}", m.title));
        }
    }
    send_log(tx, &log, &format!("Installed Nyx{} {version} and Fabric API", if plus { "+" } else { "" }));
    if !instance.tuned {
        status("Adding optimisation mods…", 0.035);
        let (added, problems) = market::tune(&client, instance, &mods_dir);
        for m in &added {
            send_log(tx, &log, &format!("Added {}", m.title));
        }
        for p in &problems {
            send_log(tx, &log, &format!("Will try again next time: {p}"));
        }
        let _ = tx.send(Event::Tuned(added, problems.is_empty()));
    }

    // ---- Version data ----
    status("Fetching version data…", 0.04);
    let manifest = json_get(VERSION_MANIFEST_URL, &client)?;
    let version_url = manifest["versions"]
        .as_array()
        .and_then(|list| {
            list.iter()
                .find(|v| v["id"].as_str() == Some(minecraft))
                .and_then(|v| v["url"].as_str().map(|s| s.to_string()))
        })
        .ok_or_else(|| format!("Minecraft {minecraft} is not in the version list"))?;
    let version = json_get(&version_url, &client)?;
    let version_dir = paths.versions.join(minecraft);
    fs::create_dir_all(&version_dir).map_err(|e| e.to_string())?;
    let _ = fs::write(
        version_dir.join(format!("{minecraft}.json")),
        serde_json::to_string_pretty(&version).unwrap_or_default(),
    );

    // ---- Libraries ----
    let mut lib_jobs: Vec<FileJob> = Vec::new();
    let mut lib_paths: Vec<PathBuf> = Vec::new();
    if let Some(libs) = version["libraries"].as_array() {
        for lib in libs {
            if !rules_allow(lib["rules"].as_array()) {
                continue;
            }
            if let Some(artifact) = lib.get("downloads").and_then(|d| d.get("artifact")) {
                let rel = artifact["path"]
                    .as_str()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| maven_path(lib["name"].as_str().unwrap_or("")));
                let path = paths.libraries.join(&rel);
                let url = artifact["url"].as_str().unwrap_or("").to_string();
                if url.is_empty() {
                    continue;
                }
                lib_jobs.push(FileJob {
                    url,
                    path: path.clone(),
                    sha1: artifact["sha1"].as_str().map(|s| s.to_string()),
                    size: artifact["size"].as_u64().unwrap_or(0),
                });
                lib_paths.push(path);
            }
        }
    }

    // Fabric Loader libraries and arguments.
    let fabric = json_get(&format!("https://meta.fabricmc.net/v2/versions/loader/{minecraft}/{FABRIC_LOADER}/profile/json"), &client)?;
    let fabric_id = fabric["id"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| format!("fabric-loader-{FABRIC_LOADER}-{minecraft}"));
    if let Some(libs) = fabric["libraries"].as_array() {
        for lib in libs {
            let name = lib["name"].as_str().unwrap_or("");
            if name.is_empty() {
                continue;
            }
            let base = lib["url"]
                .as_str()
                .unwrap_or("https://maven.fabricmc.net/")
                .trim_end_matches('/');
            let rel = maven_path(name);
            let path = paths.libraries.join(&rel);
            lib_jobs.push(FileJob {
                url: format!("{base}/{rel}"),
                path: path.clone(),
                sha1: None,
                size: 0,
            });
            lib_paths.push(path);
        }
    }

    // Client jar.
    let client_jar = version_dir.join(format!("{minecraft}.jar"));
    if let Some(c) = version.get("downloads").and_then(|d| d.get("client")) {
        lib_jobs.push(FileJob {
            url: c["url"].as_str().unwrap_or("").to_string(),
            path: client_jar.clone(),
            sha1: c["sha1"].as_str().map(|s| s.to_string()),
            size: c["size"].as_u64().unwrap_or(0),
        });
        lib_paths.push(client_jar);
    }

    let lib_count = lib_jobs.len();
    send_log(tx, &log, &format!("Checking {lib_count} libraries"));
    download_all(&client, lib_jobs, 12, "Downloading libraries", (0.04, 0.15), tx)?;

    // ---- Assets ----
    status("Fetching asset index…", 0.16);
    let asset_index_url = version["assetIndex"]["url"]
        .as_str()
        .ok_or("No asset index in version data")?;
    let asset_index_id = version["assetIndex"]["id"]
        .as_str()
        .unwrap_or("34")
        .to_string();
    let index = json_get(asset_index_url, &client)?;
    let indexes_dir = paths.assets.join("indexes");
    fs::create_dir_all(&indexes_dir).map_err(|e| e.to_string())?;
    let _ = fs::write(
        indexes_dir.join(format!("{asset_index_id}.json")),
        serde_json::to_string(&index).unwrap_or_default(),
    );
    let mut asset_jobs = Vec::new();
    if let Some(objects) = index["objects"].as_object() {
        for (_, obj) in objects {
            let hash = obj["hash"].as_str().unwrap_or("");
            if hash.len() < 2 {
                continue;
            }
            let prefix = &hash[..2];
            asset_jobs.push(FileJob {
                url: format!("{RESOURCES_URL}/{prefix}/{hash}"),
                path: paths.assets.join("objects").join(prefix).join(hash),
                sha1: Some(hash.to_string()),
                size: obj["size"].as_u64().unwrap_or(0),
            });
        }
    }
    send_log(tx, &log, &format!("Checking {} assets", asset_jobs.len()));
    download_all(&client, asset_jobs, 16, "Downloading assets", (0.16, 0.95), tx)?;

    // ---- Build the command ----
    status("Starting Minecraft…", 0.97);
    let classpath_sep = if cfg!(windows) { ";" } else { ":" };
    let classpath = lib_paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(classpath_sep);
    for sub in ["java", "jna", "lwjgl", "netty"] {
        let _ = fs::create_dir_all(natives.join(sub));
    }

    let map: Vec<(String, String)> = vec![
        ("auth_player_name".into(), account.name.clone()),
        ("version_name".into(), fabric_id.clone()),
        ("game_directory".into(), game_dir.to_string_lossy().into_owned()),
        ("assets_root".into(), paths.assets.to_string_lossy().into_owned()),
        ("assets_index_name".into(), asset_index_id.clone()),
        ("auth_uuid".into(), account.uuid.clone()),
        ("auth_access_token".into(), account.access_token.clone()),
        ("clientid".into(), String::new()),
        ("auth_xuid".into(), account.xuid.clone()),
        ("user_type".into(), "msa".into()),
        ("version_type".into(), "release".into()),
        ("natives_directory".into(), natives.to_string_lossy().into_owned()),
        ("launcher_name".into(), LAUNCHER_NAME.into()),
        ("launcher_version".into(), LAUNCHER_VERSION.into()),
        ("classpath".into(), classpath.clone()),
        ("classpath_separator".into(), classpath_sep.into()),
        ("library_directory".into(), paths.libraries.to_string_lossy().into_owned()),
        ("resolution_width".into(), "1280".into()),
        ("resolution_height".into(), "720".into()),
        ("quickPlayPath".into(), String::new()),
        ("quickPlaySingleplayer".into(), String::new()),
        ("quickPlayMultiplayer".into(), String::new()),
        ("quickPlayRealms".into(), String::new()),
    ];

    let memory = instance.memory_mb.clamp(1024, 32768);
    let min_mem = (memory / 2).max(512);
    let mut version_jvm: Vec<String> = Vec::new();
    if let Some(jvm) = version["arguments"]["jvm"].as_array() {
        collect_args(jvm, &map, &mut version_jvm);
    }
    // Heap size comes from the instance's setting, not from Mojang's defaults.
    version_jvm.retain(|a| {
        !(a.starts_with("-Xms")
            || a.starts_with("-Xmx")
            || a.starts_with("-XstartOnFirstThread")
            || a.starts_with("-Xss")
            || a.contains("HeapDumpPath"))
    });
    let mut jvm_args: Vec<String> = vec![
        format!("-Xms{min_mem}M"),
        format!("-Xmx{memory}M"),
        "-XX:+UseCompactObjectHeaders".into(),
        "-XX:+AlwaysPreTouch".into(),
        "-XX:+UseStringDeduplication".into(),
        "-XX:+UseZGC".into(),
        // Without this the game fills all the memory it may have before it tidies up, and pushes
        // everything else on the PC out to the disk. It can still go past this when it has to.
        format!("-XX:SoftMaxHeapSize={}M", memory.min(4096).max(min_mem.min(6144))),
        // Lets the in-game account switcher find this launcher's accounts.
        format!("-Dnyx.launcher={}", paths.root.display()),
    ];
    jvm_args.extend(version_jvm);
    if let Some(jvm) = fabric["arguments"]["jvm"].as_array() {
        collect_args(jvm, &map, &mut jvm_args);
    }

    let mut game_args: Vec<String> = Vec::new();
    if let Some(game) = version["arguments"]["game"].as_array() {
        collect_args(game, &map, &mut game_args);
    }
    if let Some(game) = fabric["arguments"]["game"].as_array() {
        collect_args(game, &map, &mut game_args);
    }

    if let Some(address) = join {
        game_args.extend(["--quickPlayMultiplayer".to_string(), address]);
    }

    let main_class = fabric["mainClass"]
        .as_str()
        .unwrap_or("net.fabricmc.loader.impl.launch.knot.KnotClient");

    let mut cmd = Command::new(&java.path);
    cmd.args(&jvm_args)
        .arg(main_class)
        .args(&game_args)
        .current_dir(&game_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_console(&mut cmd);

    // Hide the access token in the logged command.
    let safe_args: Vec<String> = game_args
        .iter()
        .enumerate()
        .map(|(i, a)| {
            if i > 0 && game_args.get(i - 1).map(|s| s.as_str()) == Some("--accessToken") {
                "<hidden>".to_string()
            } else if a.as_str() == account.access_token.as_str() {
                "<hidden>".to_string()
            } else {
                a.clone()
            }
        })
        .collect();
    let preview = format!(
        "{} {} {} {}",
        java.path,
        jvm_args.join(" "),
        main_class,
        safe_args.join(" ")
    );
    let _ = tx.send(Event::Prepared(preview.clone()));
    send_log(tx, &log, &format!("Command: {preview}"));

    if !spawn_game {
        status("Ready.", 1.0);
        return Ok(());
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Could not start Java: {e}"))?;
    let pid = child.id();
    send_log(tx, &log, &format!("Minecraft started, pid {pid}"));
    let _ = tx.send(Event::Launched);
    status("Game running", 1.0);

    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        let log = Arc::clone(&log);
        readers.push(thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                send_log(&tx, &log, &line);
            }
        }));
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        let log = Arc::clone(&log);
        readers.push(thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                send_log(&tx, &log, &line);
            }
        }));
    }
    let code = child.wait().ok().and_then(|s| s.code());
    for r in readers {
        let _ = r.join();
    }
    send_log(tx, &log, &format!("Minecraft closed (exit code {code:?})"));
    let crash = (code != Some(0)).then(|| crate::crash::look(&paths, instance));
    if let Some(c) = &crash {
        send_log(tx, &log, &format!("{}. {}", c.title, c.text));
    }
    let _ = tx.send(Event::Exited(code, crash));
    Ok(())
}

pub fn open_folder(path: &Path) {
    let _ = fs::create_dir_all(path);
    #[cfg(windows)]
    {
        let _ = Command::new("explorer").arg(path).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(path).spawn();
    }
}

pub fn open_url(url: &str) {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "start", "", url]);
        hide_console(&mut cmd);
        let _ = cmd.spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(uuid: &str, token: &str, expires_at: u64) -> Account {
        Account {
            uuid: uuid.into(),
            name: uuid.into(),
            access_token: token.into(),
            refresh_token: String::new(),
            xuid: String::new(),
            expires_at,
            skin_url: String::new(),
        }
    }

    /// Downloads 106 MB, so only when asked: cargo test java -- --ignored
    #[test]
    #[ignore]
    fn java_arrives_and_starts() {
        let dir = std::env::temp_dir().join(format!("nyx-java-test-{}", std::process::id())).join("java");
        let (tx, rx) = std::sync::mpsc::channel();
        let client = reqwest::blocking::Client::new();
        // Left over from a broken download: a damaged file is replaced.
        fs::create_dir_all(dir.with_extension("part").join("bin")).unwrap();
        fs::write(java_exe(&dir.with_extension("part")), "half").unwrap();
        let java = fetch_java(&client, &dir, &tx).unwrap();
        assert_eq!(java.major, 25);
        assert!(!dir.with_extension("part").exists());
        assert!(rx.try_iter().count() > 3);
        println!("{java:?}");
        fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn game_logins_replace_only_older_ones() {
        let mut s = Settings::default();
        s.accounts = vec![login("a", "old", 10), login("b", "keep", 90)];
        s.accounts[0].skin_url = "skin".into();
        merge_accounts(&mut s, vec![login("a", "new", 50), login("b", "stale", 20), login("c", "added", 5)]);
        let got: Vec<_> = s.accounts.iter().map(|a| a.access_token.as_str()).collect();
        assert_eq!(got, ["new", "keep", "added"]);
        assert_eq!(s.accounts[0].skin_url, "skin");
        assert_eq!(s.active_account, "a");
    }

    #[test]
    fn a_file_written_by_the_game_reads_back() {
        let raw = r#"[{"uuid":"u","name":"n","access_token":"t","refresh_token":"r","xuid":"0","expires_at":7}]"#;
        assert_eq!(serde_json::from_str::<Vec<Account>>(raw).unwrap()[0].expires_at, 7);
    }
}
