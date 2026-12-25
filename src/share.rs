//! An instance as a short text: its edition, its mods and the settings of Nyx. Only ids travel, the mods come from their sites.

use crate::launch::{Instance, Paths};
use crate::market::Source;
use std::fs;
use std::path::Path;

const START: &str = "NYXI1-";
const MOST: usize = 300;

#[derive(Debug, PartialEq)]
pub struct Shared {
    pub plus: bool,
    pub mods: Vec<(Source, String)>,
    /// A setup code of Nyx, which Nyx itself checks.
    pub setup: Option<String>,
}

fn setup_dir(game: &Path) -> std::path::PathBuf {
    game.join("config").join("nyxclient")
}

/// The code, and what isn't in it.
pub fn make(paths: &Paths, inst: &Instance) -> (String, Option<String>) {
    let setup = fs::read_to_string(setup_dir(&paths.game_dir(inst)).join("setup-code.txt")).unwrap_or_default();
    let ours = |f: &str| f.starts_with("NyxClient") || f.starts_with("fabric-api") || inst.mods.iter().any(|m| m.filename == f);
    let by_hand = fs::read_dir(paths.mods_dir(inst))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|f| f.ends_with(".jar") && !ours(f)))
        .count();
    let missing = match by_hand {
        0 if setup.is_empty() => Some("Your Nyx settings come along once you have started the newest Nyx here.".into()),
        0 => None,
        1 => Some("The mod you added by hand isn't in it.".into()),
        n => Some(format!("The {n} mods you added by hand aren't in it.")),
    };
    (write(inst, setup.trim()), missing)
}

fn write(inst: &Instance, setup: &str) -> String {
    let mods: Vec<String> = inst
        .mods
        .iter()
        .filter(|m| m.filename.ends_with(".jar"))
        .map(|m| format!("{}{}", if m.source == Source::CurseForge.key() { "c" } else { "m" }, m.project_id))
        .collect();
    format!("{START}{}-{}-{setup}", if inst.plus() { "p" } else { "n" }, mods.join("."))
}

/// The code somewhere in a text.
pub fn read(text: &str) -> Option<Shared> {
    let code = &text[text.find(START)? + START.len()..];
    let end = code.find(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c))).unwrap_or(code.len());
    let mut parts = code[..end].splitn(3, '-');
    let plus = match parts.next()? {
        "n" => false,
        "p" => true,
        _ => return None,
    };
    let mods: Vec<(Source, String)> = parts
        .next()?
        .split('.')
        .filter(|m| !m.is_empty())
        .map(|m| {
            let source = match m.chars().next()? {
                'm' => Source::Modrinth,
                'c' => Source::CurseForge,
                _ => return None,
            };
            // The id becomes part of a web address.
            let id = &m[1..];
            ((1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| (source, id.to_string()))
        })
        .collect::<Option<_>>()?;
    let setup = parts.next()?;
    (mods.len() <= MOST).then(|| Shared { plus, mods, setup: setup.starts_with("NYX1-").then(|| setup.to_string()) })
}

/// Nyx takes the settings over with its next start.
pub fn leave_setup(game: &Path, setup: &str) -> std::io::Result<()> {
    fs::create_dir_all(setup_dir(game))?;
    fs::write(setup_dir(game).join("use-code.txt"), setup)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let mut inst = crate::launch::load_settings().instances.remove(0);
        inst.edition = "nyxplus".into();
        inst.mods = serde_json::from_str(
            r#"[{"title":"A","filename":"a.jar","source":"modrinth","project_id":"AANobbMI"},
                {"title":"B","filename":"b.jar","source":"curseforge","project_id":"238222"},
                {"title":"C","filename":"c.jar.disabled","source":"modrinth","project_id":"off"}]"#,
        )
        .unwrap();
        let setup = "NYX1-ab_-cd";
        let code = write(&inst, setup);
        assert_eq!(code, "NYXI1-p-mAANobbMI.c238222-NYX1-ab_-cd");
        let want = Shared { plus: true, mods: vec![(Source::Modrinth, "AANobbMI".into()), (Source::CurseForge, "238222".into())], setup: Some(setup.into()) };
        assert_eq!(read(&format!("try this: ```{code}``` ok")), Some(want));
        inst.mods.clear();
        inst.edition = "nyx".into();
        assert_eq!(read(&write(&inst, "")), Some(Shared { plus: false, mods: vec![], setup: None }));
        for bad in ["", "NYXI1-", "NYXI1-n", "NYXI1-n-", "NYXI1-x--", "NYXI1-n-xabc-", "NYXI1-n-m-", "NYXI1-n-mab_c-", "NYXI1-n-m../..-", "NYX1-abc"] {
            assert_eq!(read(bad), None, "{bad}");
        }
    }
}
