//! Which Nyx to install: the newest one from GitHub, else the newest one downloaded before,
//! else the one inside this launcher. Without internet the game still starts.

use crate::launch::{hex, write_if_different, builds, Build, Instance, Paths, NYX_VERSION};
use crate::update::numbers;
use reqwest::blocking::Client;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

const RELEASES: &str = "https://api.github.com/repos/strezcik/NYX-Client/releases?per_page=30";
const FILES: &str = "https://github.com/strezcik/NYX-Client/releases/download";
/// Nyx is about 5 MB. Anything far bigger is not Nyx.
const LARGEST: u64 = 64 * 1024 * 1024;
/// Play and "Update now" may run at the same time; they write the same files.
static WRITING: Mutex<()> = Mutex::new(());

fn edition(plus: bool) -> &'static str {
    if plus { "NyxClientPlus" } else { "NyxClient" }
}

/// Releases carry the Minecraft version in the file name, so an old launcher never gets a Nyx for a newer game.
fn asset_name(plus: bool, version: &str, game: &str) -> String {
    format!("{}-{version}+{game}.jar", edition(plus))
}

struct Release {
    version: String,
    tag: String,
    sha256: String,
}

/// The newest release after `current` that has this edition for this Minecraft, with a checksum.
fn newest(releases: &serde_json::Value, plus: bool, game: &str, current: &str) -> Option<Release> {
    let current = numbers(current)?;
    releases
        .as_array()?
        .iter()
        .filter(|r| r["draft"] != true && r["prerelease"] != true)
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            let n = numbers(tag).filter(|n| *n > current)?;
            let version = tag.trim_start_matches('v').to_string();
            let name = asset_name(plus, &version, game);
            let asset = r["assets"].as_array()?.iter().find(|a| a["name"].as_str() == Some(name.as_str()))?;
            let sha256 = asset["digest"].as_str()?.strip_prefix("sha256:")?.to_lowercase();
            Some((n, Release { version, tag: tag.to_string(), sha256 }))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, r)| r)
}

/// The newest jar in the folder that is newer than the bundled one. Only checked files get there.
fn kept(dir: &Path, plus: bool, game: &str, bundled: &str) -> Option<(String, Vec<u8>)> {
    let end = format!("+{game}.jar");
    let start = format!("{}-", edition(plus));
    let version = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| Some(e.file_name().to_str()?.strip_prefix(&start)?.strip_suffix(&end)?.to_string()))
        .filter(|v| numbers(v) > numbers(bundled))
        .max_by_key(|v| numbers(v))?;
    let bytes = fs::read(dir.join(asset_name(plus, &version, game))).ok()?;
    Some((version, bytes))
}

/// Debug builds can be pointed at a pretend GitHub.
pub fn address(real: &str, test: &str) -> String {
    if cfg!(debug_assertions) {
        if let Ok(at) = std::env::var("NYX_FEED") {
            return format!("{at}/{test}");
        }
    }
    real.to_string()
}

pub fn get(client: &Client, url: String, wait: u64) -> Result<reqwest::blocking::Response, String> {
    client
        .get(url)
        .timeout(Duration::from_secs(wait))
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.without_url().to_string())
}

fn releases(client: &Client) -> Result<serde_json::Value, String> {
    get(client, address(RELEASES, "releases"), 6)?.json().map_err(|e| e.without_url().to_string())
}

/// The newest version there is of a Nyx, by the start and the end of its file name.
pub type Latest = HashMap<(bool, &'static str), String>;

/// On GitHub, downloaded before, or inside this launcher.
pub fn latest(client: &Client, dir: &Path) -> Latest {
    let releases = releases(client).unwrap_or_default();
    let of = |plus, game| {
        let online = newest(&releases, plus, game, NYX_VERSION).map(|r| r.version);
        let here = kept(dir, plus, game, NYX_VERSION).map(|(v, _)| v);
        online.into_iter().chain(here).max_by_key(|v| numbers(v)).unwrap_or_else(|| NYX_VERSION.to_string())
    };
    builds().iter().flat_map(|b| [false, true].map(|plus| ((plus, b.label), of(plus, b.label)))).collect()
}

/// The version in the name of a Nyx jar of either edition.
fn jar_version(name: &str) -> Option<Vec<u32>> {
    let rest = name.strip_prefix("NyxClientPlus-").or_else(|| name.strip_prefix("NyxClient-"))?;
    numbers(rest.strip_suffix(".jar")?)
}

/// Whether an instance has a Nyx older than the latest, or another build of that version. One that never started
/// has none, and Play brings the newest.
pub fn outdated(dir: &Path, mods: &Path, inst: &Instance, latest: &Latest) -> bool {
    let Some(latest) = latest.get(&(inst.plus(), inst.build().label)) else {
        return false;
    };
    let have = fs::read_dir(mods).into_iter().flatten().flatten().filter_map(|e| jar_version(e.file_name().to_str()?)).max();
    have.is_some() && (have < numbers(latest) || have == numbers(latest) && other_build(dir, mods, inst.plus(), inst.build(), latest))
}

/// shortcut: compares sizes, since this is asked every two seconds; compare checksums if two builds ever share one.
fn other_build(dir: &Path, mods: &Path, plus: bool, build: &Build, version: &str) -> bool {
    let size = |p: &Path| fs::metadata(p).map(|m| m.len()).ok();
    let right = if version == NYX_VERSION {
        Some(build.nyx[plus as usize].len() as u64)
    } else {
        size(&dir.join(asset_name(plus, version, build.label)))
    };
    let have = size(&mods.join(format!("{}-{version}.jar", edition(plus))));
    have.is_some() && right.is_some() && have != right
}

/// Updates the Nyx of all these instances. One that fails doesn't stop the others.
pub fn update_all(client: &Client, paths: &Paths, instances: &[Instance], done: &dyn Fn(usize)) -> Result<(), String> {
    let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = paths.root.join("client");
    let mut problem = Ok(());
    let kinds: HashSet<_> = instances.iter().map(|i| (i.plus(), i.build().label)).collect();
    for (plus, game) in kinds {
        // A version downloaded earlier is still put in when GitHub can't be reached.
        problem = problem.and(update(client, &dir, plus, game, NYX_VERSION, &|_| {}));
    }
    for (n, i) in instances.iter().enumerate() {
        problem = problem.and(place(&dir, &paths.mods_dir(i), i.plus(), i.build(), NYX_VERSION).map(|_| ()).map_err(|e| format!("{}: {e}", i.name)));
        done(n + 1);
    }
    problem
}

fn update(client: &Client, dir: &Path, plus: bool, game: &str, bundled: &str, say: &dyn Fn(&str)) -> Result<(), String> {
    let releases = releases(client)?;
    let Some(new) = newest(&releases, plus, game, bundled) else {
        return Ok(());
    };
    let name = asset_name(plus, &new.version, game);
    let file = dir.join(&name);
    let good = |bytes: &[u8]| hex(&Sha256::digest(bytes)) == new.sha256;
    if fs::read(&file).is_ok_and(|b| good(&b)) {
        return Ok(());
    }
    say(&format!("Updating Nyx to {}…", new.version));
    let answer = get(client, format!("{}/{}/{name}", address(FILES, "download"), new.tag), 180)?;
    if answer.content_length().is_some_and(|n| n > LARGEST) {
        return Err("the download is far too big".into());
    }
    let bytes = answer.bytes().map_err(|e| e.without_url().to_string())?;
    if !good(&bytes) {
        return Err("the download does not match GitHub's checksum".into());
    }
    let part = file.with_extension("nyxpart");
    fs::create_dir_all(dir).and_then(|_| fs::write(&part, &bytes)).and_then(|_| fs::rename(&part, &file)).map_err(|e| e.to_string())?;
    // Older downloads of this edition are never used again.
    let (start, end) = (format!("{}-", edition(plus)), format!("+{game}.jar"));
    for old in fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = old.file_name();
        if n.to_str().is_some_and(|n| n.starts_with(&start) && n.ends_with(&end) && n != name) {
            let _ = fs::remove_file(old.path());
        }
    }
    Ok(())
}

/// Puts Fabric API and one edition of Nyx into the mods folder. Returns the Nyx version, and why there was no update if that failed.
pub fn install(client: &Client, dir: &Path, mods: &Path, plus: bool, build: &Build, say: &dyn Fn(&str)) -> Result<(String, Option<String>), String> {
    let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    install_over(client, dir, mods, plus, build, NYX_VERSION, say)
}

fn install_over(client: &Client, dir: &Path, mods: &Path, plus: bool, build: &Build, bundled: &str, say: &dyn Fn(&str)) -> Result<(String, Option<String>), String> {
    let problem = update(client, dir, plus, build.label, bundled, say).err();
    Ok((place(dir, mods, plus, build, bundled)?, problem))
}

/// After an instance moved to another Minecraft: its Nyx and Fabric API. One that never started gets them with Play.
pub fn follow(paths: &Paths, inst: &Instance) -> Result<(), String> {
    let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let mods = paths.mods_dir(inst);
    if mods.is_dir() {
        place(&paths.root.join("client"), &mods, inst.plus(), inst.build(), NYX_VERSION)?;
    }
    Ok(())
}

/// Swaps the Nyx in a mods folder for the newest one on this PC. Returns its version.
fn place(dir: &Path, mods: &Path, plus: bool, build: &Build, bundled: &str) -> Result<String, String> {
    let (version, bytes) = kept(dir, plus, build.label, bundled).unwrap_or_else(|| (bundled.to_string(), build.nyx[plus as usize].to_vec()));
    // The one for the Minecraft this instance had before.
    for other in builds().iter().filter(|b| b.api_name != build.api_name) {
        let file = mods.join(other.api_name);
        if file.exists() && fs::remove_file(file).is_err() {
            return Err("Minecraft is still running in this instance. Close it and try again.".into());
        }
    }
    write_if_different(&mods.join(build.api_name), build.api)?;
    let keep = format!("{}-{version}.jar", edition(plus));
    for old in fs::read_dir(mods).map_err(|e| e.to_string())?.flatten() {
        let name = old.file_name();
        let nyx = name.to_str().is_some_and(|n| n.ends_with(".jar") && (n.starts_with("NyxClient-") || n.starts_with("NyxClientPlus-")) && n != keep);
        if nyx && fs::remove_file(old.path()).is_err() {
            return Err("Nyx is still running in this instance. Close it and try again.".into());
        }
    }
    write_if_different(&mods.join(&keep), &bytes)?;
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    fn release(tag: &str, sha: &str) -> serde_json::Value {
        let v = tag.trim_start_matches('v');
        serde_json::json!({"tag_name": tag, "draft": false, "prerelease": false, "assets": [
            {"name": asset_name(false, v, "26.3"), "digest": format!("sha256:{sha}")},
            {"name": asset_name(true, v, "26.3"), "digest": format!("sha256:{sha}")}]})
    }

    #[test]
    fn picks_the_newest_that_fits() {
        let mut other_game = release("v9.0.0", "aa");
        other_game["assets"] = serde_json::json!([{"name": "NyxClient-9.0.0+99.9.jar", "digest": "sha256:aa"}]);
        let mut early = release("v8.0.0", "aa");
        early["prerelease"] = true.into();
        let mut unchecked = release("v7.0.0", "aa");
        unchecked["assets"][0]["digest"] = serde_json::Value::Null;
        let all = serde_json::json!([release("v0.9.0", "aa"), other_game, early, unchecked, release("v0.10.0", "aa"), release("../x", "aa")]);
        assert_eq!(newest(&all, false, "26.3", "0.2.0").unwrap().version, "0.10.0");
        assert!(newest(&all, false, "26.3", "0.10.0").is_none());
        assert!(newest(&serde_json::json!({"message": "rate limit"}), false, "26.3", "0.2.0").is_none());
    }

    /// One pretend GitHub: a good update, a damaged one, no internet, and changing the edition.
    #[test]
    fn updates_keeps_and_falls_back() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", server.local_addr().unwrap());
        let sha = hex(&Sha256::digest(b"new nyx"));
        let body = Arc::new(Mutex::new((serde_json::json!([release("v98.0.0", &sha)]).to_string(), "new nyx")));
        let served = body.clone();
        std::thread::spawn(move || {
            for s in server.incoming() {
                let mut s = s.unwrap();
                let mut lines = BufReader::new(s.try_clone().unwrap()).lines();
                let first = lines.next().unwrap().unwrap();
                while lines.next().is_some_and(|l| !l.unwrap().is_empty()) {}
                let (list, jar) = served.lock().unwrap().clone();
                let out = if first.contains("/launcher ") {
                    crate::update::tests::release()
                } else if first.contains("/releases ") {
                    list
                } else {
                    jar.to_string()
                };
                write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).unwrap();
            }
        });
        std::env::set_var("NYX_FEED", &at);
        crate::update::tests::the_launcher_itself(&at);
        let root = std::env::temp_dir().join(format!("nyx-client-test-{}", std::process::id()));
        let (dir, mods) = (root.join("client"), root.join("mods"));
        fs::create_dir_all(&mods).unwrap();
        fs::write(mods.join("NyxClient-0.0.9.jar"), "old").unwrap();
        fs::write(mods.join("sodium.jar"), "theirs").unwrap();
        let web = Client::new();
        let build = &builds()[0];
        let names = || {
            let mut n: Vec<_> = fs::read_dir(&mods).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            n.sort();
            n
        };

        let said = Mutex::new(Vec::new());
        let got = install(&web, &dir, &mods, false, build, &|s| said.lock().unwrap().push(s.to_string())).unwrap();
        assert_eq!(got, ("98.0.0".to_string(), None));
        assert_eq!(names(), ["NyxClient-98.0.0.jar", build.api_name, "sodium.jar"]);
        assert_eq!(fs::read(mods.join("NyxClient-98.0.0.jar")).unwrap(), b"new nyx");
        // The second start downloads nothing.
        install(&web, &dir, &mods, false, build, &|s| said.lock().unwrap().push(s.to_string())).unwrap();
        assert_eq!(said.lock().unwrap().len(), 1);

        // A file that is not what GitHub says is thrown away; the last good one stays.
        *body.lock().unwrap() = (serde_json::json!([release("v99.0.0", &sha)]).to_string(), "damaged");
        let got = install(&web, &dir, &mods, false, build, &|_| {}).unwrap();
        assert_eq!(got.0, "98.0.0");
        assert!(got.1.unwrap().contains("checksum"));
        assert!(!dir.join(asset_name(false, "99.0.0", "26.3")).exists());

        // No internet: the update from before; for the other edition the bundled one.
        std::env::set_var("NYX_FEED", "http://127.0.0.1:1");
        assert_eq!(install(&web, &dir, &mods, false, build, &|_| {}).unwrap().0, "98.0.0");
        let got = install(&web, &dir, &mods, true, build, &|_| {}).unwrap();
        assert_eq!(got.0, NYX_VERSION);
        assert!(got.1.is_some());
        assert_eq!(names(), [format!("NyxClientPlus-{NYX_VERSION}.jar").as_str(), build.api_name, "sodium.jar"]);

        // All at once: both editions and an old one; the one that never started stays empty.
        std::env::set_var("NYX_FEED", &at);
        *body.lock().unwrap() = (serde_json::json!([release("v99.0.0", &sha)]).to_string(), "new nyx");
        let paths = Paths::at(&root);
        let list = ["a", "b", "c"].map(|id| Instance {
            id: id.into(),
            name: id.into(),
            memory_mb: 4096,
            edition: if id == "b" { "nyxplus" } else { "nyx" }.into(),
            legacy: false,
            mods: Vec::new(),
            tuned: true,
            minecraft: "26.3".into(),
        });
        for (i, jar) in list.iter().zip(["NyxClient-0.1.0.jar", "NyxClientPlus-0.2.0.jar", "other.jar"]) {
            fs::create_dir_all(paths.mods_dir(i)).unwrap();
            fs::write(paths.mods_dir(i).join(jar), "old").unwrap();
        }
        let old = |latest: &Latest| list.iter().filter(|i| outdated(&dir, &paths.mods_dir(i), i, latest)).cloned().collect::<Vec<_>>();
        let newest = latest(&web, &dir);
        let versions = |l: &Latest, game| [false, true].map(|plus| l[&(plus, game)].clone());
        assert_eq!(versions(&newest, "26.3"), ["99.0.0", "99.0.0"]);
        // This release has nothing for the older Minecraft.
        assert_eq!(versions(&newest, "1.21.11"), [NYX_VERSION, NYX_VERSION]);
        assert_eq!(old(&newest).len(), 2);
        let steps = Mutex::new(Vec::new());
        update_all(&web, &paths, &old(&newest), &|n| steps.lock().unwrap().push(n)).unwrap();
        assert_eq!(*steps.lock().unwrap(), [1, 2]);
        assert!(old(&newest).is_empty());
        assert_eq!(fs::read(paths.mods_dir(&list[1]).join("NyxClientPlus-99.0.0.jar")).unwrap(), b"new nyx");
        // Without internet the newest one downloaded still counts, and a newer Nyx is never replaced.
        std::env::set_var("NYX_FEED", "http://127.0.0.1:1");
        assert_eq!(versions(&latest(&web, &dir), "26.3"), ["99.0.0", "99.0.0"]);
        let at = |v: &str| Latest::from([((false, "26.3"), v.to_string())]);
        assert!(!outdated(&dir, &paths.mods_dir(&list[0]), &list[0], &at("98.0.0")));
        // Another build with the same version number is replaced as well.
        fs::write(paths.mods_dir(&list[0]).join("NyxClient-99.0.0.jar"), "a test build").unwrap();
        assert_eq!(old(&newest).len(), 1);
        update_all(&web, &paths, &old(&newest), &|_| {}).unwrap_err();
        assert!(old(&newest).is_empty());
        fs::remove_file(paths.mods_dir(&list[0]).join("NyxClient-99.0.0.jar")).unwrap();
        fs::write(paths.mods_dir(&list[0]).join(format!("NyxClient-{NYX_VERSION}.jar")), "a test build").unwrap();
        assert!(outdated(&dir, &paths.mods_dir(&list[0]), &list[0], &at(NYX_VERSION)));

        // Another Minecraft: its own Nyx and Fabric API instead of the old ones, and no update to ask for.
        let moved = Instance { minecraft: "1.21.11".into(), ..list[0].clone() };
        follow(&paths, &moved).unwrap();
        let in_mods = |f: &str| fs::read(paths.mods_dir(&moved).join(f)).ok();
        let other = moved.build();
        assert_eq!(other.label, "1.21.11");
        assert!(in_mods(&format!("NyxClient-{NYX_VERSION}.jar")).unwrap() == other.nyx[0]);
        assert!(in_mods(other.api_name).unwrap() == other.api && in_mods(build.api_name).is_none());
        assert!(!outdated(&dir, &paths.mods_dir(&moved), &moved, &newest));

        // A newer launcher brings a newer Nyx than the one kept here.
        assert_eq!(install_over(&web, &dir, &mods, false, build, "99.0.1", &|_| {}).unwrap().0, "99.0.1");
        fs::remove_dir_all(&root).unwrap();
    }
}
