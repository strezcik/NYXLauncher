//! Looks on GitHub for a newer launcher and shows a bar about it, once a day after it was closed.

use crate::launch::{self, LAUNCHER_NAME, LAUNCHER_VERSION};
use crate::*;

const LATEST: &str = "https://api.github.com/repos/strezcik/NYXLauncher/releases/latest";
/// Always the newest release. Never taken from the answer above, so nothing else can be opened.
const DOWNLOAD: &str = "https://github.com/strezcik/NYXLauncher/releases/latest/download/NyxLauncher.exe";
const EVERY: Duration = Duration::from_secs(60 * 60);

#[derive(Default)]
pub struct Updates {
    /// A version newer than this launcher.
    pub found: Option<String>,
    rx: Option<Receiver<Option<String>>>,
    asked: Option<Instant>,
}

fn numbers(version: &str) -> Option<Vec<u32>> {
    let n: Option<Vec<u32>> = version.trim_start_matches('v').split('.').map(|p| p.parse().ok()).collect();
    n.filter(|n| n.len() == 3)
}

/// The version of a release tag when it is newer than `current`.
fn newer(tag: &str, current: &str) -> Option<String> {
    (numbers(tag)? > numbers(current)?).then(|| tag.trim_start_matches('v').to_string())
}

/// None as well when GitHub can't be reached: no reason to bother anyone.
pub fn check(current: &str) -> Option<String> {
    let client = reqwest::blocking::Client::builder()
        .user_agent(format!("{LAUNCHER_NAME}/{LAUNCHER_VERSION}"))
        .timeout(Duration::from_secs(15))
        .build()
        .ok()?;
    let release: serde_json::Value = client.get(LATEST).send().ok()?.error_for_status().ok()?.json().ok()?;
    newer(release["tag_name"].as_str()?, current)
}

fn today() -> String {
    chrono::Local::now().date_naive().to_string()
}

impl NyxApp {
    /// Asks at the start and then every hour, for launchers that stay open.
    pub fn poll_update(&mut self) {
        if let Some(rx) = &self.updates.rx {
            match rx.try_recv() {
                Ok(found) => {
                    // An hour without internet doesn't make the new version go away.
                    self.updates.found = found.or(self.updates.found.take());
                    self.updates.rx = None;
                }
                Err(TryRecvError::Disconnected) => self.updates.rx = None,
                Err(TryRecvError::Empty) => {}
            }
        } else if self.updates.asked.is_none_or(|t| t.elapsed() > EVERY) {
            self.updates.asked = Some(Instant::now());
            let (tx, rx) = mpsc::channel();
            self.updates.rx = Some(rx);
            thread::spawn(move || {
                let _ = tx.send(check(LAUNCHER_VERSION));
            });
        }
    }

    pub fn draw_update(&mut self, ctx: &egui::Context, ui: &mut Ui, full: Rect) {
        let shown = self.updates.found.is_some() && self.settings.update_hidden != today();
        let t = ctx.animate_bool_with_time(Id::new("update_bar"), shown, 0.25);
        let Some(version) = self.updates.found.clone().filter(|_| t > 0.001) else {
            return;
        };
        let bar = Rect::from_min_max(
            Pos2::new(full.left() + CONTENT_LEFT, full.top() + TOP_BAR_H + 4.0),
            Pos2::new(full.right() - CONTENT_RIGHT_MARGIN, full.top() + TOP_BAR_H + 44.0),
        )
        .translate(Vec2::new(0.0, -10.0 * (1.0 - t)));
        let p = ui.painter().clone();
        rect_paint(&p, bar, 12, with_alpha(PANEL, 0.94 * t), Some((1.0, wa(0.22 * t))));
        let white = with_alpha(Color32::WHITE, t);

        let x_rect = Rect::from_center_size(Pos2::new(bar.right() - 22.0, bar.center().y), Vec2::splat(30.0));
        let x_id = Id::new("update_hide");
        let x = ui.interact(x_rect, x_id, Sense::click());
        x.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Hide until tomorrow"));
        let xh = ctx.animate_bool_with_time(x_id.with("h"), x.hovered(), 0.12);
        rect_paint(&p, x_rect, 9, wa(0.14 * xh * t), None);
        for s in [-1.0, 1.0] {
            p.line_segment(
                [x_rect.center() + Vec2::new(-4.0, -4.0 * s), x_rect.center() + Vec2::new(4.0, 4.0 * s)],
                Stroke::new(1.5, with_alpha(lerp_c(SOFT, Color32::WHITE, xh), t)),
            );
        }

        let b_rect = Rect::from_min_size(Pos2::new(x_rect.left() - 108.0, bar.top() + 6.0), Vec2::new(98.0, 28.0));
        let b_id = Id::new("update_get");
        let b = ui.interact(b_rect, b_id, Sense::click());
        b.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Download"));
        let bh = ctx.animate_bool_with_time(b_id.with("h"), b.hovered(), 0.12);
        rect_paint(&p, b_rect, 9, with_alpha(lerp_c(SOFT, Color32::WHITE, bh), t), None);
        p.text(b_rect.center(), Align2::CENTER_CENTER, "Download", body_med(13.5), with_alpha(BG, t));

        let title = p.text(
            Pos2::new(bar.left() + 16.0, bar.center().y),
            Align2::LEFT_CENTER,
            format!("Nyx Launcher {version} is out"),
            body_med(14.5),
            white,
        );
        p.text(
            Pos2::new(title.right() + 12.0, bar.center().y),
            Align2::LEFT_CENTER,
            fit_text(&p, "Download it and run it once, that's all.", body(13.5), b_rect.left() - title.right() - 28.0),
            body(13.5),
            with_alpha(DIM, t),
        );

        if !shown {
            return;
        }
        if x.hovered() || b.hovered() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        x.clone().on_hover_text("Hide until tomorrow");
        if b.clicked() {
            launch::open_url(DOWNLOAD);
        }
        if x.clicked() {
            self.settings.update_hidden = today();
            launch::save_settings(&self.settings);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
