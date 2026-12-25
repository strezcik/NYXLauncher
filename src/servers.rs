//! Reads the server list of an instance, to join one right from the Play page.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub name: String,
    pub address: String,
}

/// Minecraft's file format, as far as servers.dat needs it.
struct Nbt<'a>(&'a [u8]);

impl<'a> Nbt<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn int(&mut self) -> Option<usize> {
        usize::try_from(i32::from_be_bytes(self.take(4)?.try_into().ok()?)).ok()
    }

    fn text(&mut self) -> Option<String> {
        let n = u16::from_be_bytes(self.take(2)?.try_into().ok()?);
        Some(String::from_utf8_lossy(self.take(n as usize)?).into_owned())
    }

    fn skip(&mut self, kind: u8, depth: u8) -> Option<()> {
        if depth > 32 {
            return None;
        }
        match kind {
            1 => self.take(1).map(|_| ()),
            2 => self.take(2).map(|_| ()),
            3 | 5 => self.take(4).map(|_| ()),
            4 | 6 => self.take(8).map(|_| ()),
            7 => self.int().and_then(|n| self.take(n)).map(|_| ()),
            8 => self.text().map(|_| ()),
            9 => {
                let (kind, n) = (self.byte()?, self.int()?);
                (0..n).try_for_each(|_| if kind == 0 { None } else { self.skip(kind, depth + 1) })
            }
            10 => loop {
                let kind = self.byte()?;
                if kind == 0 {
                    return Some(());
                }
                self.text()?;
                self.skip(kind, depth + 1)?;
            },
            11 => self.int().and_then(|n| self.take(n.checked_mul(4)?)).map(|_| ()),
            12 => self.int().and_then(|n| self.take(n.checked_mul(8)?)).map(|_| ()),
            _ => None,
        }
    }
}

fn parse(bytes: &[u8]) -> Option<Vec<Server>> {
    let mut nbt = Nbt(bytes);
    let mut out = Vec::new();
    if nbt.byte()? != 10 {
        return None;
    }
    nbt.text()?;
    loop {
        let kind = nbt.byte()?;
        if kind == 0 {
            return Some(out);
        }
        if nbt.text()? != "servers" || kind != 9 {
            nbt.skip(kind, 0)?;
            continue;
        }
        let (inner, n) = (nbt.byte()?, nbt.int()?);
        for _ in 0..n {
            if inner != 10 {
                return None;
            }
            let (mut name, mut address, mut hidden) = (String::new(), String::new(), false);
            loop {
                let kind = nbt.byte()?;
                if kind == 0 {
                    break;
                }
                match (nbt.text()?.as_str(), kind) {
                    ("name", 8) => name = nbt.text()?,
                    ("ip", 8) => address = nbt.text()?,
                    ("hidden", 1) => hidden = nbt.byte()? != 0,
                    _ => nbt.skip(kind, 0)?,
                }
            }
            if !hidden && !address.is_empty() {
                out.push(Server { name: if name.trim().is_empty() { address.clone() } else { name }, address });
            }
        }
    }
}

/// The favorites picked in Nyx, or the first of the list when there are none.
pub fn quick(game: &Path, most: usize) -> Vec<Server> {
    let all = fs::read(game.join("servers.dat")).ok().and_then(|b| parse(&b)).unwrap_or_default();
    let notes: HashMap<String, serde_json::Value> =
        fs::read(game.join("config").join("nyxclient").join("servers.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let favorite = |s: &&Server| notes.get(&s.address).is_some_and(|n| n["favorite"] == true);
    let mut out: Vec<Server> = all.iter().filter(favorite).cloned().collect();
    if out.is_empty() {
        out = all;
    }
    out.truncate(most);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Vec<u8> {
        [&(s.len() as u16).to_be_bytes()[..], s.as_bytes()].concat()
    }

    fn server(name: &str, ip: &str, hidden: u8) -> Vec<u8> {
        [&[8u8][..], &text("name"), &text(name), &[8], &text("ip"), &text(ip), &[1], &text("hidden"), &[hidden], &[8], &text("icon"), &text("iVBOR"), &[0]].concat()
    }

    #[test]
    fn favorites_first() {
        let list = [server("Übung", "a.net", 0), server("", "b.net:25570", 0), server("Direct", "c.net", 1)];
        let bytes = [&[10u8, 0, 0, 3][..], &text("DataVersion"), &[0, 0, 0, 9], &[9], &text("servers"), &[10, 0, 0, 0, 3], &list.concat(), &[0]].concat();
        let game = std::env::temp_dir().join(format!("nyx-servers-test-{}", std::process::id()));
        fs::create_dir_all(game.join("config/nyxclient")).unwrap();
        assert!(quick(&game, 4).is_empty());
        fs::write(game.join("servers.dat"), &bytes).unwrap();
        let names = |most| quick(&game, most).into_iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(names(4), ["Übung", "b.net:25570"]);
        assert_eq!(names(1), ["Übung"]);
        fs::write(game.join("config/nyxclient/servers.json"), r#"{"b.net:25570":{"favorite":true,"pings":[]},"a.net":{"favorite":false,"pings":[]}}"#).unwrap();
        assert_eq!(names(4), ["b.net:25570"]);
        // A file that is cut off anywhere neither crashes nor hangs.
        for n in 0..bytes.len() {
            assert!(parse(&bytes[..n]).is_none(), "{n}");
        }
        assert!(parse(&[&bytes[..19], &[9, 0, 7], b"servers", &[10, 0x7f, 0xff, 0xff, 0xff]].concat()).is_none());
        fs::remove_dir_all(game).unwrap();
    }
}
