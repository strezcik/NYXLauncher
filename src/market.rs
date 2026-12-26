//! Mod browser and installer: Modrinth API v2 and CurseForge (through the Curse.Tools mirror).

use crate::launch::{hex, InstalledMod};
use reqwest::blocking::Client;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

const MR_BASE: &str = "https://api.modrinth.com/v2";
const CF_BASE: &str = "https://api.curse.tools/v1";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Modrinth,
    CurseForge,
}

impl Source {
    pub fn of(key: &str) -> Source {
        if key == Source::CurseForge.key() {
            Source::CurseForge
        } else {
            Source::Modrinth
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Source::Modrinth => "modrinth",
            Source::CurseForge => "curseforge",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Source::Modrinth => "Modrinth",
            Source::CurseForge => "CurseForge",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ModHit {
    pub source: Source,
    pub project_id: String,
    pub title: String,
    pub author: String,
    pub description: String,
    pub downloads: u64,
    pub icon_url: Option<String>,
    pub page_url: String,
}

#[derive(Clone, Debug)]
struct FileRef {
    title: String,
    version: String,
    filename: String,
    url: String,
    sha1: Option<String>,
    icon_url: String,
    page_url: String,
}

#[derive(Clone, Debug)]
struct Dep {
    project_id: String,
}

fn get_json(client: &Client, url: &str, query: &[(&str, &str)]) -> Result<Value, String> {
    let mut req = client.get(url).header("Accept", "application/json");
    if !query.is_empty() {
        req = req.query(query);
    }
    let resp = req.send().map_err(|e| format!("Could not reach the mod site: {e}"))?;
    let status = resp.status();
    let text = resp.text().map_err(|e| format!("{e}"))?;
    if !status.is_success() {
        let short: String = text.chars().take(120).collect();
        return Err(format!("The mod site answered {status}. {short}"));
    }
    serde_json::from_str(&text).map_err(|e| format!("Bad data from the mod site: {e}"))
}

fn api_headers() -> reqwest::header::HeaderMap {
    let mut h = reqwest::header::HeaderMap::new();
    h.insert(
        reqwest::header::ACCEPT,
        reqwest::header::HeaderValue::from_static("application/json"),
    );
    h
}

pub fn new_client() -> Result<Client, String> {
    Client::builder()
        .user_agent(format!(
            "NyxLauncher/{} (Minecraft launcher)",
            crate::launch::LAUNCHER_VERSION
        ))
        .default_headers(api_headers())
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|e| format!("{e}"))
}

pub fn search(client: &Client, mc: &str, source: Source, query: &str) -> Result<Vec<ModHit>, String> {
    match source {
        Source::Modrinth => {
            // Three groups means AND: a mod, on Fabric, with a version for this Minecraft.
            let facets = json!([
                ["project_type:mod"],
                ["categories:fabric"],
                [format!("versions:{mc}")]
            ])
            .to_string();
            let q = query.trim();
            // An empty query shows the most downloaded mods ("top mods"), not a random list.
            let index = if q.is_empty() { "downloads" } else { "relevance" };
            let v = get_json(
                client,
                &format!("{MR_BASE}/search"),
                &[
                    ("query", q),
                    ("limit", "20"),
                    ("index", index),
                    ("facets", facets.as_str()),
                ],
            )?;
            let mut out = Vec::new();
            for h in v["hits"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
                let pid = h["project_id"].as_str().unwrap_or("").to_string();
                let slug = h["slug"].as_str().filter(|s| !s.is_empty()).unwrap_or(&pid);
                let page_url = format!("https://modrinth.com/mod/{slug}");
                let icon_url = h["icon_url"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                out.push(ModHit {
                    source,
                    project_id: pid,
                    title: h["title"].as_str().unwrap_or("").to_string(),
                    author: h["author"].as_str().unwrap_or("").to_string(),
                    description: h["description"].as_str().unwrap_or("").to_string(),
                    downloads: h["downloads"].as_u64().unwrap_or(0),
                    icon_url,
                    page_url,
                });
            }
            Ok(out)
        }
        Source::CurseForge => {
            let mut q: Vec<(&str, &str)> = vec![
                ("gameId", "432"),
                ("classId", "6"),
                ("gameVersion", mc),
                ("modLoaderType", "4"),
                ("pageSize", "20"),
                ("sortField", "2"),
                ("sortOrder", "desc"),
            ];
            if !query.trim().is_empty() {
                q.push(("searchFilter", query.trim()));
            }
            let v = get_json(client, &format!("{CF_BASE}/mods/search"), &q)?;
            let mut out = Vec::new();
            for m in v["data"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
                let id = match &m["id"] {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => continue,
                };
                let author = m["authors"]
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(|a| a["name"].as_str())
                    .unwrap_or("")
                    .to_string();
                let slug = m["slug"].as_str().filter(|s| !s.is_empty());
                let icon_url = m["logo"]["thumbnailUrl"]
                    .as_str()
                    .or_else(|| m["logo"]["url"].as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                let page_url = match slug {
                    Some(s) => format!("https://www.curseforge.com/minecraft/mc-mods/{s}"),
                    None => format!("https://www.curseforge.com/minecraft/mc-mods/{id}"),
                };
                out.push(ModHit {
                    source,
                    project_id: id,
                    title: m["name"].as_str().unwrap_or("").to_string(),
                    author,
                    description: m["summary"].as_str().unwrap_or("").to_string(),
                    downloads: m["downloadCount"].as_u64().unwrap_or(0),
                    icon_url,
                    page_url,
                });
            }
            Ok(out)
        }
    }
}

/// Fabric API ships inside the launcher, so it is never installed from a mod site.
pub fn is_builtin(source: Source, project_id: &str) -> bool {
    match source {
        Source::Modrinth => project_id == "P7dR8mSH", // Fabric API
        Source::CurseForge => project_id == "306612", // Fabric API
    }
}

/// Told apart from a site that can't be reached, see `change_minecraft`.
fn no_version(mc: &str) -> String {
    format!("This mod has no Fabric version for Minecraft {mc}.")
}

fn modrinth_resolve(client: &Client, mc: &str, project_id: &str) -> Result<(FileRef, Vec<Dep>), String> {
    let loaders = "[\"fabric\"]";
    let versions = format!("[\"{mc}\"]");
    let info = get_json(client, &format!("{MR_BASE}/project/{project_id}"), &[])?;
    let title = info["title"]
        .as_str()
        .unwrap_or("Mod")
        .to_string();
    let slug = info["slug"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(project_id);
    let icon_url = info["icon_url"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("")
        .to_string();
    let page_url = format!("https://modrinth.com/mod/{slug}");
    let v = get_json(
        client,
        &format!("{MR_BASE}/project/{project_id}/version"),
        &[("loaders", loaders), ("game_versions", versions.as_str())],
    )?;
    let arr = v.as_array().ok_or("Unexpected Modrinth answer.")?;
    let ver = arr
        .first()
        .ok_or_else(|| no_version(mc))?;
    let files = ver["files"].as_array().ok_or("This mod version has no files.")?;
    let f = files
        .iter()
        .find(|f| f["primary"].as_bool() == Some(true))
        .or_else(|| files.first())
        .ok_or("This mod version has no files.")?;
    let file = FileRef {
        title,
        version: ver["version_number"].as_str().unwrap_or("").to_string(),
        filename: f["filename"].as_str().unwrap_or("mod.jar").to_string(),
        url: f["url"].as_str().ok_or("No download link for this mod.")?.to_string(),
        sha1: f["hashes"]["sha1"].as_str().map(|s| s.to_string()),
        icon_url,
        page_url,
    };
    let mut deps = Vec::new();
    for d in ver["dependencies"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        if d["dependency_type"].as_str() != Some("required") {
            continue;
        }
        if let Some(pid) = d["project_id"].as_str() {
            deps.push(Dep { project_id: pid.to_string() });
        } else if let Some(vid) = d["version_id"].as_str() {
            if let Ok(ver2) = get_json(client, &format!("{MR_BASE}/version/{vid}"), &[]) {
                if let Some(pid) = ver2["project_id"].as_str() {
                    deps.push(Dep { project_id: pid.to_string() });
                }
            }
        }
    }
    Ok((file, deps))
}

fn cf_resolve(client: &Client, mc: &str, mod_id: &str) -> Result<(FileRef, Vec<Dep>), String> {
    let info = get_json(client, &format!("{CF_BASE}/mods/{mod_id}"), &[])?;
    let name = info["data"]["name"].as_str().unwrap_or("Mod").to_string();
    let slug = info["data"]["slug"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(mod_id);
    let page_url = info["data"]["links"]["websiteUrl"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://www.curseforge.com/minecraft/mc-mods/{slug}"));
    let icon_url = info["data"]["logo"]["thumbnailUrl"]
        .as_str()
        .or_else(|| info["data"]["logo"]["url"].as_str())
        .unwrap_or("")
        .to_string();
    let v = get_json(
        client,
        &format!("{CF_BASE}/mods/{mod_id}/files"),
        &[("gameVersion", mc), ("modLoaderType", "4"), ("pageSize", "10")],
    )?;
    let files = v["data"].as_array().ok_or("Unexpected CurseForge answer.")?;
    let f = files
        .first()
        .ok_or_else(|| no_version(mc))?;
    let file_id = f["id"].as_i64().unwrap_or(0);
    let mut url = f["downloadUrl"].as_str().unwrap_or("").to_string();
    if url.is_empty() {
        let d = get_json(client, &format!("{CF_BASE}/mods/{mod_id}/files/{file_id}/download-url"), &[])?;
        url = d["data"].as_str().unwrap_or("").to_string();
    }
    if url.is_empty() {
        return Err("CurseForge has no download link for this file.".to_string());
    }
    let sha1 = f["hashes"]
        .as_array()
        .and_then(|hs| hs.iter().find(|h| h["algo"].as_u64() == Some(1)))
        .and_then(|h| h["value"].as_str())
        .map(|s| s.to_string());
    let mut deps = Vec::new();
    for d in f["dependencies"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        if d["relationType"].as_u64() == Some(3) {
            if let Some(mid) = d["modId"].as_u64() {
                deps.push(Dep { project_id: mid.to_string() });
            }
        }
    }
    Ok((
        FileRef {
            title: name,
            version: f["displayName"].as_str().unwrap_or("").to_string(),
            filename: f["fileName"].as_str().unwrap_or("mod.jar").to_string(),
            url,
            sha1,
            icon_url,
            page_url,
        },
        deps,
    ))
}

#[allow(clippy::too_many_arguments)]
fn install_one(
    client: &Client,
    mc: &str,
    source: Source,
    project_id: &str,
    mods_dir: &Path,
    have: &[InstalledMod],
    seen: &mut HashSet<String>,
    out: &mut Vec<InstalledMod>,
    warnings: &mut Vec<String>,
    depth: u32,
) -> Result<(), String> {
    if depth > 6 || is_builtin(source, project_id) {
        return Ok(());
    }
    if !seen.insert(format!("{}:{project_id}", source.key())) {
        return Ok(());
    }
    let (file, deps) = match source {
        Source::Modrinth => modrinth_resolve(client, mc, project_id)?,
        Source::CurseForge => cf_resolve(client, mc, project_id)?,
    };
    if have.iter().any(|m| m.source == source.key() && m.project_id == project_id && m.version == file.version && m.filename == file.filename) {
        return Ok(());
    }
    if file.filename.contains(['/', '\\', ':']) {
        return Err(format!("{}: strange file name.", file.title));
    }
    let resp = client
        .get(&file.url)
        .send()
        .map_err(|e| format!("Download failed: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Download failed: {e}"))?;
    let bytes = resp.bytes().map_err(|e| format!("Download failed: {e}"))?;
    if let Some(want) = &file.sha1 {
        let got = hex(&Sha1::digest(&bytes));
        if &got != want {
            return Err(format!("{}: the download was corrupted (hash mismatch).", file.filename));
        }
    }
    fs::create_dir_all(mods_dir).map_err(|e| format!("Cannot create the mods folder: {e}"))?;
    let path = mods_dir.join(&file.filename);
    let tmp = path.with_extension("nyxpart");
    fs::write(&tmp, &bytes).map_err(|e| format!("Cannot write {}: {e}", file.filename))?;
    fs::rename(&tmp, &path).map_err(|e| format!("Cannot save {}: {e}", file.filename))?;
    out.push(InstalledMod {
        title: file.title.clone(),
        filename: file.filename.clone(),
        source: source.key().to_string(),
        project_id: project_id.to_string(),
        version: file.version.clone(),
        icon_url: file.icon_url.clone(),
        page_url: file.page_url.clone(),
    });
    for dep in deps {
        // A dependency that has no fitting version must not stop the main mod from installing,
        // but the player is told about it.
        if let Err(e) = install_one(
            client,
            mc,
            source,
            &dep.project_id,
            mods_dir,
            have,
            seen,
            out,
            warnings,
            depth + 1,
        ) {
            warnings.push(format!("dependency {e}"));
        }
    }
    Ok(())
}

/// Modrinth project, and how the file name starts when the player already added it by hand.
pub const TUNING: [(&str, &str); 5] = [
    ("AANobbMI", "sodium-fabric"),
    ("gvQqBUqZ", "lithium"),
    ("uXXizFIs", "ferritecore"),
    ("NNAgCjsB", "entityculling"),
    ("5ZwdcRci", "immediatelyfast"),
];

/// Adds the optimisation mods an instance does not have yet. Problems never stop the launch.
pub fn tune(client: &Client, instance: &crate::launch::Instance, mods_dir: &Path) -> (Vec<InstalledMod>, Vec<String>) {
    let files: Vec<String> = fs::read_dir(mods_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|f| f.file_name().to_string_lossy().to_lowercase())
        .filter(|n| n.ends_with(".jar"))
        .collect();
    let (mut added, mut problems) = (Vec::new(), Vec::new());
    for (project, prefix) in TUNING {
        if instance.mods.iter().any(|m| m.project_id == project) || files.iter().any(|f| f.starts_with(prefix)) {
            continue;
        }
        match install(client, &instance.minecraft, Source::Modrinth, project, mods_dir) {
            Ok(done) => added.extend(done.mods),
            Err(e) => problems.push(format!("{prefix}: {e}")),
        }
    }
    (added, problems)
}

pub struct InstallOutcome {
    pub mods: Vec<InstalledMod>,
    pub warnings: Vec<String>,
    /// What to tell the player instead of "Installed ...".
    pub text: Option<String>,
    /// The Minecraft the instance is on now, and the mods that are turned off because they have no version for it.
    pub moved: Option<(String, Vec<String>)>,
}

/// The versions from before the last update, next to the mods folder.
pub fn undo_dir(mods_dir: &Path) -> PathBuf {
    mods_dir.with_file_name("nyx-undo")
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Undo {
    old: Vec<InstalledMod>,
    new: Vec<InstalledMod>,
}

/// Brings every mod to its newest version. Nothing in the mods folder changes before all downloads are there.
pub fn update(client: &Client, mc: &str, mods_dir: &Path, mods: &[InstalledMod], say: &dyn Fn(String)) -> Result<InstallOutcome, String> {
    let stage = mods_dir.with_file_name("nyx-update");
    let _ = fs::remove_dir_all(&stage);
    let (mut seen, mut new, mut warnings) = (HashSet::new(), Vec::new(), Vec::new());
    let on: Vec<&InstalledMod> = mods.iter().filter(|m| m.filename.ends_with(".jar")).collect();
    for (i, m) in on.iter().enumerate() {
        say(format!("Checking {} ({} of {})…", m.title, i + 1, on.len()));
        let source = Source::of(&m.source);
        if let Err(e) = install_one(client, mc, source, &m.project_id, &stage, mods, &mut seen, &mut new, &mut warnings, 0) {
            warnings.push(format!("{}: {e}", m.title));
        }
    }
    if new.is_empty() {
        let text = if warnings.is_empty() { "All mods are up to date." } else { "No updates." };
        return Ok(InstallOutcome { mods: new, warnings, text: Some(text.into()), moved: None });
    }
    swap(mods_dir, &stage, mods, &new)?;
    let text = format!("Updated {} mod{}.", new.len(), if new.len() == 1 { "" } else { "s" });
    Ok(InstallOutcome { mods: new, warnings, text: Some(text), moved: None })
}

/// Swaps every mod for its version for another Minecraft. When a site can't be reached nothing changes.
pub fn change_minecraft(client: &Client, mc: &str, mods_dir: &Path, mods: &[InstalledMod], say: &dyn Fn(String)) -> Result<InstallOutcome, String> {
    let stage = mods_dir.with_file_name("nyx-update");
    let _ = fs::remove_dir_all(&stage);
    let (mut seen, mut new, mut warnings, mut off) = (HashSet::new(), Vec::new(), Vec::new(), Vec::new());
    let on: Vec<&InstalledMod> = mods.iter().filter(|m| m.filename.ends_with(".jar")).collect();
    for (i, m) in on.iter().enumerate() {
        say(format!("Getting {} for Minecraft {mc} ({} of {})…", m.title, i + 1, on.len()));
        match install_one(client, mc, Source::of(&m.source), &m.project_id, &stage, mods, &mut seen, &mut new, &mut warnings, 0) {
            Err(e) if e == no_version(mc) => off.push(*m),
            Err(e) => {
                let _ = fs::remove_dir_all(&stage);
                return Err(format!("{}: {e}", m.title));
            }
            Ok(()) => {}
        }
    }
    swap(mods_dir, &stage, mods, &new)?;
    // Undo would bring back mods for the other Minecraft.
    let _ = fs::remove_dir_all(undo_dir(mods_dir));
    let mut turned_off = Vec::new();
    for m in &off {
        let file = mods_dir.join(&m.filename);
        if file.exists() && fs::rename(&file, mods_dir.join(format!("{}.disabled", m.filename))).is_ok() {
            turned_off.push(m.filename.clone());
        }
    }
    let mut text = format!("This instance is on Minecraft {mc} now.");
    if !off.is_empty() {
        let names: Vec<&str> = off.iter().map(|m| m.title.as_str()).collect();
        text.push_str(&format!(" Turned off, no version for it: {}.", names.join(", ")));
    }
    Ok(InstallOutcome { mods: new, warnings, text: Some(text), moved: Some((mc.to_string(), turned_off)) })
}

/// Every mod of a shared instance.
pub fn install_all(client: &Client, mc: &str, list: &[(Source, String)], mods_dir: &Path, say: &dyn Fn(String)) -> InstallOutcome {
    let (mut seen, mut mods, mut warnings) = (HashSet::new(), Vec::new(), Vec::new());
    for (i, (source, id)) in list.iter().enumerate() {
        say(format!("Getting mod {} of {}…", i + 1, list.len()));
        if let Err(e) = install_one(client, mc, *source, id, mods_dir, &[], &mut seen, &mut mods, &mut warnings, 0) {
            warnings.push(e);
        }
    }
    let text = format!("Got {} mod{}.", mods.len(), if mods.len() == 1 { "" } else { "s" });
    InstallOutcome { mods, warnings, text: Some(text), moved: None }
}

fn swap(mods_dir: &Path, stage: &Path, mods: &[InstalledMod], new: &[InstalledMod]) -> Result<(), String> {
    let undo = undo_dir(mods_dir);
    let same = |a: &InstalledMod, b: &InstalledMod| a.source == b.source && a.project_id == b.project_id;
    let old: Vec<InstalledMod> = mods.iter().filter(|m| new.iter().any(|n| same(m, n))).cloned().collect();
    let moved = (|| {
        let _ = fs::remove_dir_all(&undo);
        fs::create_dir_all(&undo)?;
        fs::write(undo.join("mods.json"), serde_json::to_vec(&Undo { old: old.clone(), new: new.to_vec() })?)?;
        for m in &old {
            fs::rename(mods_dir.join(&m.filename), undo.join(&m.filename))?;
        }
        for m in new {
            fs::rename(stage.join(&m.filename), mods_dir.join(&m.filename))?;
        }
        Ok::<_, std::io::Error>(())
    })();
    let _ = fs::remove_dir_all(stage);
    moved.map_err(|e| {
        let _ = put_back(mods_dir);
        format!("Nothing was updated: {e}")
    })
}

/// Undoes the last update. Returns the mods that are back and the ones that are gone.
pub fn put_back(mods_dir: &Path) -> Result<(Vec<InstalledMod>, Vec<InstalledMod>), String> {
    let undo = undo_dir(mods_dir);
    let text = fs::read(undo.join("mods.json")).map_err(|e| e.to_string())?;
    let was: Undo = serde_json::from_slice(&text).map_err(|e| e.to_string())?;
    // First the old ones back in, so nothing is lost when a file can't be deleted.
    for m in &was.old {
        let from = undo.join(&m.filename);
        if from.exists() {
            fs::rename(from, mods_dir.join(&m.filename)).map_err(|e| e.to_string())?;
        }
    }
    for m in was.new.iter().filter(|n| was.old.iter().all(|o| o.filename != n.filename)) {
        let file = mods_dir.join(&m.filename);
        if file.exists() {
            fs::remove_file(file).map_err(|e| e.to_string())?;
        }
    }
    let _ = fs::remove_dir_all(&undo);
    Ok((was.old, was.new))
}

/// Install the newest file of a project for this Minecraft and its required dependencies.
pub fn install(
    client: &Client,
    mc: &str,
    source: Source,
    project_id: &str,
    mods_dir: &Path,
) -> Result<InstallOutcome, String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    install_one(
        client,
        mc,
        source,
        project_id,
        mods_dir,
        &[],
        &mut seen,
        &mut out,
        &mut warnings,
        0,
    )?;
    if out.is_empty() {
        return Err("this mod is built into the launcher".to_string());
    }
    Ok(InstallOutcome {
        mods: out,
        warnings,
        text: None,
        moved: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(project: &str, file: &str) -> InstalledMod {
        InstalledMod { title: project.into(), filename: file.into(), source: "modrinth".into(), project_id: project.into(), version: file.into(), icon_url: String::new(), page_url: String::new() }
    }

    #[test]
    fn an_update_can_be_undone() {
        let root = std::env::temp_dir().join(format!("nyx-undo-test-{}", std::process::id()));
        let (mods, stage) = (root.join("mods"), root.join("nyx-update"));
        let read = |f: &str| fs::read_to_string(mods.join(f)).ok();
        let fill = |with: &[(&str, &str)]| {
            fs::create_dir_all(&stage).unwrap();
            for (f, text) in with {
                fs::write(stage.join(f), text).unwrap();
            }
        };
        fs::create_dir_all(&mods).unwrap();
        for f in ["a1.jar", "same.jar", "hand.jar"] {
            fs::write(mods.join(f), "old").unwrap();
        }
        let have = [entry("a", "a1.jar"), entry("s", "same.jar")];

        // One gets a new name, one keeps it, one is a new dependency.
        fill(&[("a2.jar", "new"), ("same.jar", "new"), ("lib.jar", "new")]);
        swap(&mods, &stage, &have, &[entry("a", "a2.jar"), entry("s", "same.jar"), entry("l", "lib.jar")]).unwrap();
        assert_eq!([read("a1.jar"), read("a2.jar"), read("same.jar"), read("hand.jar")], [None, Some("new".into()), Some("new".into()), Some("old".into())]);
        let (back, gone) = put_back(&mods).unwrap();
        assert_eq!((back.len(), gone.len()), (2, 3));
        assert_eq!([read("a1.jar"), read("a2.jar"), read("same.jar"), read("lib.jar"), read("hand.jar")], [Some("old".into()), None, Some("old".into()), None, Some("old".into())]);
        assert!(!undo_dir(&mods).exists() && !stage.exists());

        // A download that is gone: everything stays as it was.
        fill(&[("a2.jar", "new")]);
        assert!(swap(&mods, &stage, &have, &[entry("a", "a2.jar"), entry("s", "same2.jar")]).is_err());
        assert_eq!([read("a1.jar"), read("a2.jar"), read("same.jar")], [Some("old".into()), None, Some("old".into())]);
        fs::remove_dir_all(root).unwrap();
    }

    /// Needs Modrinth: cargo test updates -- --ignored --nocapture
    #[test]
    #[ignore]
    fn updates_from_modrinth() {
        let root = std::env::temp_dir().join(format!("nyx-update-test-{}", std::process::id()));
        let mods = root.join("mods");
        let client = new_client().unwrap();
        let mut have = install(&client, "26.3", Source::Modrinth, "gvQqBUqZ", &mods).unwrap().mods;
        let right = have[0].filename.clone();
        let none = update(&client, "26.3", &mods, &have, &|_| {}).unwrap();
        assert!(none.mods.is_empty(), "{:?}", none.text);
        fs::rename(mods.join(&right), mods.join("lithium-old.jar")).unwrap();
        have[0].filename = "lithium-old.jar".into();
        have.push(entry("doesnotexist1234", "gone.jar"));
        let some = update(&client, "26.3", &mods, &have, &|s| println!("{s}")).unwrap();
        println!("{:?} {:?}", some.text, some.warnings);
        assert_eq!((some.mods.len(), some.warnings.len()), (1, 1));
        assert!(mods.join(&right).exists() && !mods.join("lithium-old.jar").exists());

        // Another Minecraft: its own file. One that was there before Nyx and never got a version: turned off.
        have = some.mods;
        let old = entry("9s6osm5g", "cloth.jar");
        for f in ["cloth.jar"] {
            fs::write(mods.join(f), "x").unwrap();
        }
        have.push(old);
        let there = change_minecraft(&client, "1.21.11", &mods, &have, &|s| println!("{s}")).unwrap();
        println!("{:?} {:?} {:?}", there.text, there.warnings, there.moved);
        assert!(there.mods.iter().any(|m| m.project_id == "gvQqBUqZ" && m.filename != right && mods.join(&m.filename).exists()));
        assert!(!mods.join(&right).exists() && !undo_dir(&mods).exists());
        let none = change_minecraft(&client, "1.0", &mods, &there.mods, &|_| {}).unwrap();
        let (mc, off) = none.moved.unwrap();
        assert_eq!((mc.as_str(), off.len(), none.mods.len()), ("1.0", there.mods.len(), 0));
        assert!(off.iter().all(|f| mods.join(format!("{f}.disabled")).exists() && !mods.join(f).exists()));
        fs::remove_dir_all(root).unwrap();
    }
}
