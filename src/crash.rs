//! Reads the log after a crash and says in plain words what happened, with a button that fixes it where one can.

use crate::launch::{hide_console, Instance, Paths};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    UpdateMods,
    /// The last update of the mods came shortly before.
    UndoUpdate,
    /// Download this mod again, with everything it needs.
    Reinstall(String),
    /// Rename the jar so Fabric skips it.
    TurnOff(String),
    Memory(u32),
    Log,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Crash {
    pub instance: String,
    pub title: String,
    pub text: String,
    pub fix: Fix,
}

impl Crash {
    pub fn button(&self) -> String {
        match &self.fix {
            Fix::UpdateMods => "Update mods".into(),
            Fix::UndoUpdate => "Undo the update".into(),
            Fix::Reinstall(_) => "Get it".into(),
            Fix::TurnOff(_) => "Turn it off".into(),
            Fix::Memory(mb) => format!("Use {} GB", mb / 1024),
            Fix::Log => "Open log".into(),
        }
    }
}

/// Windows brings a tar that also reads and writes zip files.
pub fn tar() -> Command {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut cmd = Command::new(Path::new(&windows).join("System32").join("tar.exe"));
    hide_console(&mut cmd);
    cmd
}

struct Jar {
    file: String,
    name: String,
}

/// The jars of a mods folder by their mod id.
fn jars(mods: &Path) -> HashMap<String, Jar> {
    let mut out = HashMap::new();
    for e in fs::read_dir(mods).into_iter().flatten().flatten() {
        let file = e.file_name().to_string_lossy().into_owned();
        if !file.ends_with(".jar") {
            continue;
        }
        let Ok(json) = tar().arg("-xOf").arg(e.path()).arg("fabric.mod.json").output() else { continue };
        // Fabric allows line breaks inside texts, JSON doesn't.
        let text: String = String::from_utf8_lossy(&json.stdout).chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        if let Some(id) = json["id"].as_str() {
            let name = json["name"].as_str().unwrap_or(id).to_string();
            out.insert(id.to_string(), Jar { file, name });
        }
    }
    out
}

pub fn look(paths: &Paths, instance: &Instance) -> Crash {
    let log = fs::read(paths.logs.join("latest.log")).unwrap_or_default();
    let mods = paths.mods_dir(instance);
    let undo = fs::metadata(crate::market::undo_dir(&mods)).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() < 86400));
    explain(&String::from_utf8_lossy(&log), instance, &jars(&mods), undo)
}

fn between<'a>(text: &'a str, from: &str, to: &str) -> Option<&'a str> {
    let start = text.find(from)? + from.len();
    Some(&text[start..start + text[start..].find(to)?])
}

/// The mod whose code Mixin put into the method that crashed, as in handler$abc000$sodium$name.
fn injected(line: &str) -> Option<&str> {
    let mut parts = line.split('$').skip(1);
    while let Some(p) = parts.next() {
        let code = p.as_bytes();
        if code.len() == 6 && code[..3].iter().all(u8::is_ascii_lowercase) && code[3..].iter().all(|c| c.is_ascii_alphanumeric()) {
            return parts.next();
        }
    }
    None
}

fn explain(log: &str, instance: &Instance, jars: &HashMap<String, Jar>, undo: bool) -> Crash {
    let name = |id: &str| match id {
        "fabric-api" => "Fabric API".to_string(),
        "nyxclient" => "Nyx".to_string(),
        "java" => "Java".to_string(),
        _ => jars.get(id).map_or(id, |j| j.name.as_str()).to_string(),
    };
    let crash = |title: String, text: &str, fix: Fix| Crash { instance: instance.id.clone(), title, text: text.into(), fix };
    // Nyx and Fabric API come with the launcher and are put back with every start.
    let off = |id: &str| match jars.get(id).filter(|_| !matches!(id, "nyxclient" | "fabric-api")) {
        Some(j) => Fix::TurnOff(j.file.clone()),
        None => Fix::Log,
    };

    // Fabric says this the same way in every language: Reason: [HARD_DEP iris 1.8 {depends sodium @ [>=0.9]}]
    if let Some(reason) = log.lines().find_map(|l| between(l, " Reason: [", "]}")) {
        let word = |after: &str| reason.split(after).nth(1).and_then(|r| r.split_whitespace().next()).unwrap_or("").to_string();
        let id = word("HARD_DEP ");
        if reason.starts_with("NEG_HARD_DEP") {
            let other = word("{breaks ");
            return crash(format!("{} doesn't work with {}", name(&id), name(&other)), "Minecraft can't start with both.", off(&id));
        }
        let needs = word("{depends ");
        return match needs.as_str() {
            "minecraft" => crash(format!("{} isn't made for Minecraft {}", name(&id), instance.minecraft), "Minecraft can't start with it.", off(&id)),
            "fabric-api" | "fabricloader" | "java" | "nyxclient" => {
                let what = if needs == "fabricloader" { "Fabric".into() } else { name(&needs) };
                crash(format!("{} needs another version of {what}", name(&id)), "Minecraft can't start with it.", off(&id))
            }
            _ if jars.contains_key(&needs) => {
                crash(format!("{} and {} don't fit together", name(&id), name(&needs)), "Newer versions usually do.", Fix::UpdateMods)
            }
            _ => {
                let file = jars.get(&id).map(|j| j.file.clone()).unwrap_or_default();
                let fix = if instance.mods.iter().any(|m| m.filename == file) { Fix::Reinstall(file) } else { off(&id) };
                crash(format!("{} needs the mod {needs}", name(&id)), "It isn't installed.", fix)
            }
        };
    }
    if log.contains("There is insufficient memory for the Java Runtime Environment") || log.contains("Could not reserve enough space") {
        let less = (instance.memory_mb / 2).max(2048);
        let fix = if less < instance.memory_mb { Fix::Memory(less) } else { Fix::Log };
        return crash("Your PC ran out of memory".into(), "Close other programs, or give Minecraft less.", fix);
    }
    if log.contains("java.lang.OutOfMemoryError") {
        let more = (instance.memory_mb / 1024 + 2) * 1024;
        let fix = if more <= 10240 { Fix::Memory(more) } else { Fix::Log };
        return crash("Minecraft needs more memory".into(), "It used up everything this instance may have.", fix);
    }
    if log.contains("EXCEPTION_ACCESS_VIOLATION") && ["nvoglv", "atio6axx", "atig6", "ig9icd", "ig11icd", "igxelpicd", "ig75icd"].iter().any(|d| log.contains(d)) {
        return crash("Your graphics driver crashed".into(), "Install the newest one from NVIDIA, AMD or Intel.", Fix::Log);
    }
    if log.contains("No space left on device") || log.contains("not enough space on the disk") || log.contains("nicht genug Speicherplatz") {
        return crash("Your disk is full".into(), "Free some space, then start again.", Fix::Log);
    }

    // The last crash in the log, because warnings about mixins that didn't matter come before it.
    let report = log.rfind("---- Minecraft Crash Report ----").map(|at| &log[at..]);
    let lines = || report.unwrap_or(log).lines();
    let guilty = lines()
        .filter(|l| l.contains("Mixin") && (l.contains("FAILED") || l.contains("failed injection check")))
        .find_map(|l| between(l, "from mod ", " ").map(|id| id.trim_end_matches([']', ',', '!'])))
        .or_else(|| lines().find_map(|l| between(l, "provided by '", "'")))
        .or_else(|| report.and_then(|r| r.lines().find_map(injected)));
    if let Some(id) = guilty {
        // A new version is what most often breaks a mod that worked before.
        let fix = if undo && id != "nyxclient" { Fix::UndoUpdate } else { off(id) };
        return crash(format!("{} crashed Minecraft", name(id)), "", fix);
    }
    let fix = if undo { Fix::UndoUpdate } else { Fix::Log };
    crash("Minecraft closed unexpectedly".into(), if undo { "Your mods were updated shortly before." } else { "The log may say why." }, fix)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines from real crashes of Minecraft 26.3 with small broken mods.
    #[test]
    fn says_what_happened() {
        let mut inst = crate::launch::load_settings().instances.remove(0);
        inst.memory_mb = 4096;
        inst.minecraft = "26.3".into();
        inst.mods = vec![serde_json::from_str(r#"{"title":"Iris","filename":"iris.jar","source":"modrinth","project_id":"x"}"#).unwrap()];
        let jars: HashMap<String, Jar> = [("iris", "Iris"), ("sodium", "Sodium"), ("byhand", "By Hand")]
            .map(|(id, name)| (id.to_string(), Jar { file: format!("{id}.jar"), name: name.into() }))
            .into();
        let say = |log: &str, undo: bool| {
            let c = explain(log, &inst, &jars, undo);
            (c.title, c.fix)
        };
        let reason = |r: &str| say(&format!("[17:53:49] [main/INFO] (FabricLoader/Resolution) Immediate reason: [X a 1 {{depends b @ [*]}}]\n[17:53:49] [main/INFO] (FabricLoader/Resolution) Reason: [{r}]\n"), true);
        let off = |f: &str| Fix::TurnOff(f.into());
        assert_eq!(reason("HARD_DEP iris 1.8 {depends sodium @ [>=99.0]}"), ("Iris and Sodium don't fit together".into(), Fix::UpdateMods));
        assert_eq!(reason("HARD_DEP iris 1.8 {depends somelib @ [>=2.0]}"), ("Iris needs the mod somelib".into(), Fix::Reinstall("iris.jar".into())));
        assert_eq!(reason("HARD_DEP byhand 1 {depends somelib @ [>=2.0]}"), ("By Hand needs the mod somelib".into(), off("byhand.jar")));
        assert_eq!(reason("HARD_DEP iris 1.8 {depends minecraft @ [1.21.4]}"), ("Iris isn't made for Minecraft 26.3".into(), off("iris.jar")));
        assert_eq!(reason("HARD_DEP iris 1.8 {depends fabric-api @ [>=99.0]}").0, "Iris needs another version of Fabric API");
        assert_eq!(reason("NEG_HARD_DEP iris 1.0.0 {breaks nyxclient @ [*]}"), ("Iris doesn't work with Nyx".into(), off("iris.jar")));

        let mixin = "Caused by: org.spongepowered.asm.mixin.throwables.MixinApplyError: Mixin [iris.mixins.json:Nope from mod iris] from phase [DEFAULT] in config [iris.mixins.json] FAILED during PREPARE";
        assert_eq!(say(mixin, false), ("Iris crashed Minecraft".into(), off("iris.jar")));
        assert_eq!(say(mixin, true).1, Fix::UndoUpdate);
        let entry = "---- Minecraft Crash Report ----\njava.lang.RuntimeException: Could not execute entrypoint stage 'client' due to errors, provided by 'sodium' at 'does.not.Exist'!";
        assert_eq!(say(entry, false), ("Sodium crashed Minecraft".into(), off("sodium.jar")));
        // A mixin that failed earlier without harm isn't blamed.
        assert_eq!(say(&format!("{mixin}\n{entry}"), false).0, "Sodium crashed Minecraft");
        let handler = "---- Minecraft Crash Report ----\n\tat knot//net.minecraft.client.Minecraft.handler$bcd000$byhand$onTick(Minecraft.java:5000)";
        assert_eq!(say(handler, false).0, "By Hand crashed Minecraft");
        let nyx = "---- Minecraft Crash Report ----\n\tat knot//net.minecraft.client.Minecraft.handler$zzz000$nyxclient$onTick(Minecraft.java:5000)";
        assert_eq!(say(nyx, true), ("Nyx crashed Minecraft".into(), Fix::Log));

        assert_eq!(say("java.lang.OutOfMemoryError: Java heap space", false).1, Fix::Memory(6144));
        assert_eq!(say("# There is insufficient memory for the Java Runtime Environment to continue.", false).1, Fix::Memory(2048));
        assert_eq!(say("# EXCEPTION_ACCESS_VIOLATION\n# C  [nvoglv64.dll+0x1]", false).0, "Your graphics driver crashed");
        assert_eq!(say("nothing", false).1, Fix::Log);
        assert_eq!(say("nothing", true).1, Fix::UndoUpdate);
    }

    #[test]
    fn reads_the_name_out_of_a_jar() {
        let dir = std::env::temp_dir().join(format!("nyx-jar-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("fabric.mod.json"), "{\"id\": \"iris\", \"name\": \"Iris\", \"description\": \"two\nlines\"}").unwrap();
        // tar picks zip by the ending.
        assert!(tar().current_dir(&dir).args(["-a", "-cf", "a.zip", "fabric.mod.json"]).status().unwrap().success());
        fs::rename(dir.join("a.zip"), dir.join("iris.jar")).unwrap();
        fs::write(dir.join("broken.jar"), "no zip").unwrap();
        let found = jars(&dir);
        assert_eq!((found.len(), found["iris"].file.as_str(), found["iris"].name.as_str()), (1, "iris.jar", "Iris"));
        fs::remove_dir_all(dir).unwrap();
    }
}
