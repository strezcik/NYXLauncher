//! Looks on GitHub for a newer launcher and a newer Nyx and shows a bar about it. Closed, it stays away until the next day.

use crate::launch::{self, LAUNCHER_NAME, LAUNCHER_VERSION};
use crate::*;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const LATEST: &str = "https://api.github.com/repos/strezcik/NYXLauncher/releases/latest";
/// Never taken from the answer above, so nothing else can be started.
const FILES: &str = "https://github.com/strezcik/NYXLauncher/releases/download";
const EXE: &str = "NyxLauncher.exe";
const LARGEST: u64 = 128 * 1024 * 1024;
const EVERY: Duration = Duration::from_secs(60 * 60);

#[derive(Default)]
pub struct Updates {
    /// A version newer than this launcher.
    pub found: Option<String>,
    rx: Option<Receiver<(Option<String>, client::Latest)>>,
    asked: Option<Instant>,
    /// The newest Nyx and Nyx+ for every Minecraft; empty until the first check is through.
    latest: client::Latest,
    /// Instances with an older Nyx than that, by id.
    old: Vec<String>,
    counted: Option<Instant>,
    job: Option<Receiver<Step>>,
    /// Instances done, of how many.
    progress: (usize, usize),
    failed: Option<String>,
    finished: Option<Instant>,
    /// The new launcher on its way here.
    fetch: Option<Receiver<Result<PathBuf, String>>>,
    fetch_failed: Option<String>,
}

enum Step {
    Done(usize),
    End(Result<(), String>),
}

pub fn numbers(version: &str) -> Option<Vec<u32>> {
    let n: Option<Vec<u32>> = version.trim_start_matches('v').split('.').map(|p| p.parse().ok()).collect();
    n.filter(|n| n.len() == 3)
}

/// The version of a release tag when it is newer than `current`.
fn newer(tag: &str, current: &str) -> Option<String> {
    (numbers(tag)? > numbers(current)?).then(|| tag.trim_start_matches('v').to_string())
}

fn web() -> Option<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .user_agent(format!("{LAUNCHER_NAME}/{LAUNCHER_VERSION}"))
        .timeout(Duration::from_secs(15))
        .build()
        .ok()
}

/// None as well when GitHub can't be reached: no reason to bother anyone.
pub fn check(current: &str) -> Option<String> {
    let release: serde_json::Value = web()?.get(client::address(LATEST, "launcher")).send().ok()?.error_for_status().ok()?.json().ok()?;
    newer(release["tag_name"].as_str()?, current)
}

/// Downloads the newest launcher into `dir`. Only a file with GitHub's checksum gets there.
fn fetch(web: &reqwest::blocking::Client, dir: &Path, current: &str) -> Result<PathBuf, String> {
    let release: serde_json::Value = client::get(web, client::address(LATEST, "launcher"), 15)?.json().map_err(|e| e.without_url().to_string())?;
    let tag = release["tag_name"].as_str().filter(|t| newer(t, current).is_some()).ok_or("there is no newer launcher")?;
    let asset = release["assets"].as_array().and_then(|a| a.iter().find(|a| a["name"] == EXE));
    let sha = asset.and_then(|a| a["digest"].as_str()?.strip_prefix("sha256:")).ok_or("the release has no checksum")?;
    let answer = client::get(web, format!("{}/{tag}/{EXE}", client::address(FILES, "download")), 600)?;
    if answer.content_length().is_some_and(|n| n > LARGEST) {
        return Err("the download is far too big".into());
    }
    let bytes = answer.bytes().map_err(|e| e.without_url().to_string())?;
    if !launch::hex(&Sha256::digest(&bytes)).eq_ignore_ascii_case(sha) {
        return Err("the download does not match GitHub's checksum".into());
    }
    let file = dir.join(EXE);
    fs::create_dir_all(dir).and_then(|_| fs::write(&file, &bytes)).map_err(|e| e.to_string())?;
    Ok(file)
}

fn fetch_dir() -> PathBuf {
    launch::Paths::new().root.join("update")
}

fn today() -> String {
    chrono::Local::now().date_naive().to_string()
}

/// What the bar says about the instances with an old Nyx.
fn old_title(n: usize) -> String {
    if n == 1 {
        "1 of your instances has an old version of Nyx".into()
    } else {
        format!("{n} of your instances have an old version of Nyx")
    }
}

impl NyxApp {
    /// Asks at the start and then every hour, for launchers that stay open.
    pub fn poll_update(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.updates.fetch.as_ref().map(|rx| rx.try_recv()).filter(|r| *r != Err(TryRecvError::Empty)) {
            self.updates.fetch = None;
            match result.unwrap_or_else(|_| Err("Something went wrong".into())) {
                // Started from there, it puts itself in this one's place and opens again, see install.rs.
                Ok(new) if install::relaunch(&new) => ctx.send_viewport_cmd(ViewportCommand::Close),
                Ok(_) => self.updates.fetch_failed = Some("Windows didn't start the new launcher".into()),
                Err(e) => self.updates.fetch_failed = Some(e),
            }
        }

        if let Some(rx) = &self.updates.rx {
            match rx.try_recv() {
                Ok((found, latest)) => {
                    // An hour without internet doesn't make the new version go away.
                    self.updates.found = found.or(self.updates.found.take());
                    for (which, new) in latest {
                        let have = self.updates.latest.entry(which).or_default();
                        if numbers(&new) > numbers(have) {
                            *have = new;
                        }
                    }
                    self.updates.rx = None;
                    self.updates.counted = None;
                }
                Err(TryRecvError::Disconnected) => self.updates.rx = None,
                Err(TryRecvError::Empty) => {}
            }
        } else if self.updates.asked.is_none_or(|t| t.elapsed() > EVERY) {
            if self.updates.asked.replace(Instant::now()).is_none() {
                // Left over from the last update.
                let _ = fs::remove_dir_all(fetch_dir());
            }
            let (tx, rx) = mpsc::channel();
            self.updates.rx = Some(rx);
            thread::spawn(move || {
                if let Some(web) = web() {
                    let nyx = client::latest(&web, &launch::Paths::new().root.join("client"));
                    let _ = tx.send((check(LAUNCHER_VERSION), nyx));
                }
            });
        }

        while let Some(step) = self.updates.job.as_ref().map(|rx| rx.try_recv()) {
            match step {
                Ok(Step::Done(n)) => self.updates.progress.0 = n,
                Err(TryRecvError::Empty) => break,
                end => {
                    self.updates.job = None;
                    self.updates.counted = None;
                    match end {
                        Ok(Step::End(Ok(()))) => self.updates.finished = Some(Instant::now()),
                        Ok(Step::End(Err(e))) => self.updates.failed = Some(e),
                        _ => self.updates.failed = Some("Something went wrong".into()),
                    }
                }
            }
        }

        // Play, new and deleted instances change this too, so it is simply looked up again.
        if self.updates.job.is_none() && self.updates.counted.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            self.updates.counted = Some(Instant::now());
            let paths = launch::Paths::new();
            let dir = paths.root.join("client");
            let latest = &self.updates.latest;
            let old = |i: &&launch::Instance| client::outdated(&dir, &paths.mods_dir(i), i, latest);
            self.updates.old = self.settings.instances.iter().filter(old).map(|i| i.id.clone()).collect();
            if self.updates.old.is_empty() {
                self.updates.failed = None;
            }
        }
    }

    fn update_launcher(&mut self) {
        if self.busy || self.running {
            self.updates.fetch_failed = Some("Close Minecraft first, then try again.".into());
            return;
        }
        self.updates.fetch_failed = None;
        let (tx, rx) = mpsc::channel();
        self.updates.fetch = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(web().ok_or("No connection".to_string()).and_then(|web| fetch(&web, &fetch_dir(), LAUNCHER_VERSION)));
        });
    }

    fn update_nyx(&mut self) {
        self.updates.failed = None;
        // The running game holds its Nyx open.
        let list: Vec<_> = self
            .settings
            .instances
            .iter()
            .filter(|i| self.updates.old.contains(&i.id) && i.id != self.running_instance)
            .cloned()
            .collect();
        if list.is_empty() {
            self.updates.failed = Some("Close Minecraft first, then try again.".into());
            return;
        }
        self.updates.progress = (0, list.len());
        let (tx, rx) = mpsc::channel();
        self.updates.job = Some(rx);
        thread::spawn(move || {
            let paths = launch::Paths::new();
            let saved = list.iter().try_for_each(|i| worlds::back_up_all(&paths.game_dir(i), &|_| {}));
            let result = saved.and_then(|_| web().ok_or("No connection".to_string())).and_then(|web| {
                client::update_all(&web, &paths, &list, &|n| {
                    let _ = tx.send(Step::Done(n));
                })
            });
            let _ = tx.send(Step::End(result));
        });
    }

    pub fn draw_update(&mut self, ctx: &egui::Context, ui: &mut Ui, full: Rect) {
        let u = &self.updates;
        let (busy, n) = (u.job.is_some(), u.old.len());
        let finished = u.finished.is_some_and(|t| t.elapsed() < Duration::from_secs(4));
        let shown = busy || finished || (n > 0 && self.settings.nyx_hidden != today());
        let t = ctx.animate_bool_with_time(Id::new("nyx_bar"), shown, 0.25);
        if t > 0.001 {
            let (title, text, button) = if busy {
                (format!("Updating Nyx, {} of {} done", u.progress.0, u.progress.1), "You can keep using the launcher.".to_string(), None)
            } else if n > 0 {
                match &u.failed {
                    Some(why) => ("Update failed:".to_string(), why.clone(), Some("Try again")),
                    None => (old_title(n), "Worlds and settings stay.".to_string(), Some("Update now")),
                }
            } else {
                ("Nyx is up to date".to_string(), "Every instance has the newest version.".to_string(), None)
            };
            let (go, hide) = update_bar(ctx, ui, full, "nyx", t, &title, &text, button);
            if go && shown {
                self.update_nyx();
            }
            if hide && shown {
                self.settings.nyx_hidden = today();
                launch::save_settings(&self.settings);
            }
        }

        // Both bars have the same place: the one about the launcher waits until the other is gone.
        let shown = t <= 0.001 && (self.updates.fetch.is_some() || self.updates.found.is_some() && self.settings.update_hidden != today());
        let t = ctx.animate_bool_with_time(Id::new("update_bar"), shown, 0.25);
        let Some(version) = self.updates.found.clone().filter(|_| t > 0.001) else {
            return;
        };
        let (title, text, button) = if self.updates.fetch.is_some() {
            (format!("Getting Nyx Launcher {version}"), "It restarts by itself.".to_string(), None)
        } else if let Some(why) = &self.updates.fetch_failed {
            ("Update failed:".to_string(), why.clone(), Some("Try again"))
        } else {
            (format!("Nyx Launcher {version} is out"), "One click, and it restarts by itself.".to_string(), Some("Update launcher"))
        };
        let (go, hide) = update_bar(ctx, ui, full, "launcher", t, &title, &text, button);
        if go && shown {
            self.update_launcher();
        }
        if hide && shown {
            self.settings.update_hidden = today();
            launch::save_settings(&self.settings);
        }
    }
}

/// Returns whether the button and the X were pressed. Without a button there is no X either.
#[allow(clippy::too_many_arguments)]
pub fn update_bar(ctx: &egui::Context, ui: &mut Ui, full: Rect, id: &str, t: f32, title: &str, text: &str, button: Option<&str>) -> (bool, bool) {
    let bar = Rect::from_min_max(
        Pos2::new(full.left() + CONTENT_LEFT, full.top() + TOP_BAR_H + 4.0),
        Pos2::new(full.right() - CONTENT_RIGHT_MARGIN, full.top() + TOP_BAR_H + 44.0),
    )
    .translate(Vec2::new(0.0, -10.0 * (1.0 - t)));
    let p = ui.painter().clone();
    rect_paint(&p, bar, 12, with_alpha(PANEL, 0.94 * t), Some((1.0, wa(0.22 * t))));
    let mut right = bar.right();
    let mut pressed = (false, false);

    if let Some(label) = button {
        let x_rect = Rect::from_center_size(Pos2::new(bar.right() - 22.0, bar.center().y), Vec2::splat(30.0));
        let x_id = Id::new((id, "hide"));
        let x = ui.interact(x_rect, x_id, Sense::click());
        x.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, if id == "crash" { "Hide" } else { "Hide until tomorrow" }));
        let xh = ctx.animate_bool_with_time(x_id.with("h"), x.hovered(), 0.12);
        rect_paint(&p, x_rect, 9, wa(0.14 * xh * t), None);
        for s in [-1.0, 1.0] {
            p.line_segment(
                [x_rect.center() + Vec2::new(-4.0, -4.0 * s), x_rect.center() + Vec2::new(4.0, 4.0 * s)],
                Stroke::new(1.5, with_alpha(lerp_c(SOFT, Color32::WHITE, xh), t)),
            );
        }

        let w = (p.layout_no_wrap(label.to_string(), body_med(13.5), BG).size().x + 24.0).max(98.0);
        let b_rect = Rect::from_min_size(Pos2::new(x_rect.left() - 10.0 - w, bar.top() + 6.0), Vec2::new(w, 28.0));
        let b_id = Id::new((id, "go"));
        let b = ui.interact(b_rect, b_id, Sense::click());
        b.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
        let bh = ctx.animate_bool_with_time(b_id.with("h"), b.hovered(), 0.12);
        rect_paint(&p, b_rect, 9, with_alpha(lerp_c(SOFT, Color32::WHITE, bh), t), None);
        p.text(b_rect.center(), Align2::CENTER_CENTER, label, body_med(13.5), with_alpha(BG, t));

        if x.hovered() || b.hovered() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        pressed = (b.clicked(), x.clicked());
        x.on_hover_text(if id == "crash" { "Hide" } else { "Hide until tomorrow" });
        right = b_rect.left();
    }

    let title = p.text(
        Pos2::new(bar.left() + 16.0, bar.center().y),
        Align2::LEFT_CENTER,
        title,
        body_med(14.5),
        with_alpha(Color32::WHITE, t),
    );
    p.text(
        Pos2::new(title.right() + 12.0, bar.center().y),
        Align2::LEFT_CENTER,
        fit_text(&p, text, body(13.5), right - title.right() - 28.0),
        body(13.5),
        with_alpha(DIM, t),
    );
    pressed
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn release() -> String {
        serde_json::json!({"tag_name": "v9.0.0", "assets": [{"name": EXE, "digest": format!("sha256:{}", launch::hex(&Sha256::digest(b"new nyx")))}]}).to_string()
    }

    /// Called with the pretend GitHub of the test in client.rs, which answers every download with "new nyx".
    pub fn the_launcher_itself(at: &str) {
        let dir = std::env::temp_dir().join(format!("nyx-launcher-test-{}", std::process::id()));
        let web = web().unwrap();
        assert_eq!(fs::read(fetch(&web, &dir, "0.3.0").unwrap()).unwrap(), b"new nyx", "{at}");
        fs::remove_dir_all(&dir).unwrap();
        assert!(fetch(&web, &dir, "9.0.0").unwrap_err().contains("no newer"));
        assert!(!dir.exists());
    }

    #[test]
    fn only_a_higher_version_counts() {
        assert_eq!(newer("v0.2.0", "0.1.0").as_deref(), Some("0.2.0"));
        assert_eq!(newer("0.10.0", "0.9.9").as_deref(), Some("0.10.0"));
        assert_eq!(newer("v0.2.0", "0.2.0"), None);
        assert_eq!(newer("v0.1.9", "0.2.0"), None);
        assert_eq!(newer("nightly", "0.2.0"), None);
        assert_eq!(newer("v1.0", "0.2.0"), None);
    }
}
