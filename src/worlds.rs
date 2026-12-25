//! Backups of worlds: by hand, and by themselves before mods, Nyx or Minecraft get a new version.

use crate::crash::tar;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Backups made by themselves; the ones made by hand stay until the player deletes them.
const KEEP: usize = 3;
const AUTO: &str = "_auto.zip";

#[derive(Clone, Debug)]
pub struct Backup {
    pub file: PathBuf,
    pub made: chrono::NaiveDateTime,
    pub auto: bool,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct World {
    pub folder: String,
    pub played: SystemTime,
    /// Newest first.
    pub backups: Vec<Backup>,
}

fn dir(game: &Path) -> PathBuf {
    game.join("nyx-backups")
}

pub fn dir_of(game: &Path, world: &str) -> PathBuf {
    dir(game).join(world)
}

fn backups(game: &Path, world: &str) -> Vec<Backup> {
    let mut out: Vec<Backup> = fs::read_dir(dir_of(game, world))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            let made = chrono::NaiveDateTime::parse_from_str(name.get(..19)?, "%Y-%m-%d_%H-%M-%S").ok()?;
            let ours = name.ends_with(".zip");
            ours.then(|| Backup { file: e.path(), made, auto: name.ends_with(AUTO), size: e.metadata().map_or(0, |m| m.len()) })
        })
        .collect();
    out.sort_by(|a, b| b.file.cmp(&a.file));
    out
}

/// Worlds that are there, and deleted ones that still have backups. Last played first.
pub fn list(game: &Path) -> Vec<World> {
    let names = |d: PathBuf| fs::read_dir(d).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).filter_map(|e| e.file_name().into_string().ok());
    let mut out: Vec<World> = Vec::new();
    for folder in names(game.join("saves")).chain(names(dir(game))) {
        if out.iter().any(|w| w.folder == folder) {
            continue;
        }
        let played = fs::metadata(game.join("saves").join(&folder).join("level.dat")).and_then(|m| m.modified()).ok();
        let backups = backups(game, &folder);
        if played.is_some() || !backups.is_empty() {
            out.push(World { folder, played: played.unwrap_or(SystemTime::UNIX_EPOCH), backups });
        }
    }
    out.sort_by_key(|w| std::cmp::Reverse(w.played));
    out
}

fn run(mut cmd: std::process::Command) -> Result<(), String> {
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("the zip tool of Windows failed").to_string())
}

pub fn back_up(game: &Path, world: &str, auto: bool) -> Result<(), String> {
    let to = dir_of(game, world);
    fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    // tar only gets plain names, because it can't open every name a world may have.
    let part = dir(game).join("new.zip");
    let mut cmd = tar();
    cmd.current_dir(game.join("saves").join(world)).args(["-a", "-cf", "../../nyx-backups/new.zip", "--exclude", "session.lock", "."]);
    let name = format!("{}{}", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S"), if auto { AUTO } else { ".zip" });
    if let Err(e) = run(cmd).and_then(|_| fs::rename(&part, to.join(name)).map_err(|e| e.to_string())) {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    for old in backups(game, world).into_iter().filter(|b| b.auto).skip(KEEP) {
        let _ = fs::remove_file(old.file);
    }
    Ok(())
}

/// Backs up every world that was played since its last backup.
pub fn back_up_all(game: &Path, say: &dyn Fn(String)) -> Result<(), String> {
    for w in list(game) {
        let last = w.backups.first().and_then(|b| fs::metadata(&b.file).and_then(|m| m.modified()).ok());
        if w.played > last.unwrap_or(SystemTime::UNIX_EPOCH) {
            say(format!("Backing up {}…", w.folder));
            back_up(game, &w.folder, true).map_err(|e| format!("Could not back up {}: {e}", w.folder))?;
        }
    }
    Ok(())
}

/// Puts a world back to a backup. How it is now becomes a backup first.
pub fn restore(game: &Path, world: &str, backup: &Path) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    let (new, old, zip) = (dir(game).join("restore"), dir(game).join("replaced"), dir(game).join("restore.zip"));
    let now = game.join("saves").join(world);
    for d in [&new, &old] {
        if d.exists() {
            // What an interrupted restore took away is the only copy: put it back.
            if d == &old && !now.exists() {
                fs::rename(d, &now).map_err(text)?;
            } else {
                fs::remove_dir_all(d).map_err(text)?;
            }
        }
    }
    let _ = fs::remove_file(&zip);
    fs::create_dir_all(&new).map_err(text)?;
    let done = (|| {
        fs::hard_link(backup, &zip).or_else(|_| fs::copy(backup, &zip).map(|_| ())).map_err(text)?;
        let mut cmd = tar();
        cmd.current_dir(&new).args(["-xf", "../restore.zip"]);
        run(cmd)?;
        if !new.join("level.dat").is_file() {
            return Err("this backup has no world in it".to_string());
        }
        if now.exists() {
            back_up(game, world, true)?;
            fs::rename(&now, &old).map_err(|_| "Minecraft still has this world open".to_string())?;
        }
        fs::create_dir_all(game.join("saves")).map_err(text)?;
        fs::rename(&new, &now).map_err(|e| {
            let _ = fs::rename(&old, &now);
            e.to_string()
        })
    })();
    let _ = fs::remove_file(&zip);
    let _ = fs::remove_dir_all(&new);
    if done.is_ok() {
        let _ = fs::remove_dir_all(&old);
    }
    done
}

/// Before Minecraft itself changes: older worlds can't go back once a newer version opened them.
pub fn before_new_minecraft(game: &Path, version: &str, say: &dyn Fn(String)) -> Result<(), String> {
    let file = game.join("nyx-minecraft.txt");
    let was = fs::read_to_string(&file).unwrap_or_default();
    if was == version {
        return Ok(());
    }
    if !was.is_empty() {
        back_up_all(game, say)?;
    }
    File::create(&file).and_then(|mut f| std::io::Write::write_all(&mut f, version.as_bytes())).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let game = std::env::temp_dir().join(format!("nyx-world-test-{}", std::process::id()));
        // A name that plain command lines can't carry.
        let name = "Wält 世界 ❤ (1)";
        let world = game.join("saves").join(name);
        fs::create_dir_all(world.join("region")).unwrap();
        let write = |f: &str, text: &str| fs::write(world.join(f), text).unwrap();
        write("level.dat", "one");
        write("region/ü.mca", "chunks");
        write("session.lock", "x");
        fs::create_dir_all(game.join("saves/no world")).unwrap();

        back_up(&game, name, false).unwrap();
        write("level.dat", "two");
        write("added.txt", "later");
        let was = list(&game);
        assert_eq!((was.len(), was[0].folder.as_str(), was[0].backups.len(), was[0].backups[0].auto), (1, name, 1, false));
        std::thread::sleep(std::time::Duration::from_millis(1100));
        restore(&game, name, &was[0].backups[0].file).unwrap();
        let read = |f: &str| fs::read_to_string(world.join(f)).ok();
        assert_eq!([read("level.dat"), read("region/ü.mca"), read("added.txt"), read("session.lock")], [Some("one".into()), Some("chunks".into()), None, None]);

        // How it was before is a backup too, and can come back.
        let now = list(&game).remove(0).backups;
        assert_eq!((now.len(), now[0].auto), (2, true));
        std::thread::sleep(std::time::Duration::from_millis(1100));
        restore(&game, name, &now[0].file).unwrap();
        assert_eq!([read("level.dat"), read("added.txt")], [Some("two".into()), Some("later".into())]);

        // A damaged backup changes nothing, also when the world is gone.
        let bad = dir_of(&game, name).join("2020-01-01_00-00-00.zip");
        fs::write(&bad, "broken").unwrap();
        assert!(restore(&game, name, &bad).is_err());
        assert_eq!(read("level.dat"), Some("two".into()));
        fs::remove_dir_all(&world).unwrap();
        assert_eq!(list(&game).len(), 1);
        restore(&game, name, &now[1].file).unwrap();
        assert_eq!(read("level.dat"), Some("one".into()));

        // By themselves: only when played since, and only the last three stay.
        for i in 0..4 {
            std::thread::sleep(std::time::Duration::from_millis(1100));
            write("level.dat", &i.to_string());
            back_up_all(&game, &|_| {}).unwrap();
            back_up_all(&game, &|_| panic!("nothing changed")).unwrap();
        }
        let left = list(&game).remove(0).backups;
        assert_eq!((left.iter().filter(|b| b.auto).count(), left.iter().filter(|b| !b.auto).count()), (3, 2));

        write("level.dat", "new");
        before_new_minecraft(&game, "26.3", &|_| panic!("the first start isn't an update")).unwrap();
        let said = std::cell::Cell::new(0);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        before_new_minecraft(&game, "26.4", &|_| said.set(said.get() + 1)).unwrap();
        before_new_minecraft(&game, "26.4", &|_| panic!("only once")).unwrap();
        assert_eq!(said.get(), 1);
        assert!(fs::read_dir(dir(&game)).unwrap().flatten().all(|e| e.path().is_dir()));
        fs::remove_dir_all(game).unwrap();
    }
}
