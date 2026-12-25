//! The Worlds view of an instance: its worlds on the left, the backups of one on the right.

use crate::worlds::{self, World};
use crate::*;
use std::path::PathBuf;

#[derive(Default)]
pub struct WorldsPage {
    pub open: bool,
    list: Vec<World>,
    read: Option<(String, Instant)>,
    selected: String,
    job: Option<Receiver<Result<String, String>>>,
    msg: Option<(String, bool)>,
    /// The backup whose button was pressed once.
    sure: Option<(PathBuf, Instant)>,
}

fn size(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GB", bytes as f64 / 1073741824.0)
    } else {
        format!("{:.0} MB", (bytes as f64 / 1048576.0).max(1.0))
    }
}

fn day(t: chrono::NaiveDateTime) -> String {
    use chrono::{Datelike, Timelike};
    format!("{} {} {}, {:02}:{:02}", t.day(), month_name(t.month()), t.year(), t.hour(), t.minute())
}

impl WorldsPage {
    pub fn working(&self) -> bool {
        self.job.is_some()
    }
}

impl NyxApp {
    fn world_job(&mut self, doing: &str, work: impl FnOnce() -> Result<String, String> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.worlds.job = Some(rx);
        self.worlds.msg = Some((doing.to_string(), false));
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }

    pub fn draw_worlds(&mut self, ctx: &egui::Context, ui: &mut Ui, inst: &launch::Instance, left: Rect, right: Rect) {
        let game = launch::Paths::new().game_dir(inst);
        if let Some(done) = self.worlds.job.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.worlds.job = None;
            self.worlds.read = None;
            self.worlds.msg = Some(match done {
                Ok(t) => (t, false),
                Err(e) => (e, true),
            });
        }
        if self.worlds.read.as_ref().is_none_or(|(id, t)| id != &inst.id || t.elapsed() > Duration::from_secs(2)) {
            if self.worlds.read.as_ref().is_some_and(|(id, _)| id != &inst.id) {
                self.worlds.msg = None;
            }
            self.worlds.list = worlds::list(&game);
            self.worlds.read = Some((inst.id.clone(), Instant::now()));
        }
        let list = self.worlds.list.clone();
        if !list.iter().any(|w| w.folder == self.worlds.selected) {
            self.worlds.selected = list.first().map(|w| w.folder.clone()).unwrap_or_default();
        }
        let playing = self.busy && self.running_instance == inst.id;
        let free = !playing && self.worlds.job.is_none();

        let p = ui.painter().clone();
        let head = |x: f32, text: &str| p.text(Pos2::new(x, left.top() + 21.0), Align2::LEFT_CENTER, text, body_med(11.0), DIM);
        head(left.left() + 16.0, &format!("WORLDS · {}", list.len()));
        let area = |panel: Rect, top: f32| Rect::from_min_max(Pos2::new(panel.left() + 8.0, panel.top() + top), Pos2::new(panel.right() - 6.0, panel.bottom() - 8.0));
        let inside = |ui: &mut Ui, r: Rect| ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::top_down(egui::Align::LEFT)));

        let mut child = inside(ui, area(left, 38.0));
        egui::ScrollArea::vertical().id_salt("worlds_list").auto_shrink([false, false]).show(&mut child, |ui| {
            if list.is_empty() {
                ui.add(egui::Label::new(RichText::new("No worlds yet. Once you play one, it shows up here.").font(body(13.0)).color(DIM)).wrap());
            }
            for w in &list {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 62.0), Sense::hover());
                let card = Rect::from_min_max(rect.min, rect.max - Vec2::new(4.0, 8.0));
                let id = ui.make_persistent_id(("world", &w.folder));
                let resp = ui.interact(card, id, Sense::click());
                let on = w.folder == self.worlds.selected;
                let h = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.15);
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                let line = if on { Color32::from_white_alpha(200) } else { lerp_c(wa(0.08), wa(0.3), h) };
                rect_paint(ui.painter(), card, 11, lerp_c(wa(0.05), wa(0.10), h), Some((1.0, line)));
                let text = |y: f32, t: &str, f: FontId, c: Color32| {
                    ui.painter().text(Pos2::new(card.left() + 14.0, card.top() + y), Align2::LEFT_CENTER, fit_text(ui.painter(), t, f.clone(), card.width() - 28.0), f, c);
                };
                text(19.0, &w.folder, body_med(14.0), Color32::WHITE);
                let n = w.backups.len();
                let sub = match n {
                    0 => "No backup yet".to_string(),
                    1 => "1 backup".to_string(),
                    _ => format!("{n} backups"),
                };
                text(38.0, &if w.played == std::time::SystemTime::UNIX_EPOCH { format!("Deleted, {sub}") } else { sub }, body(11.5), DIM);
                if resp.clicked() {
                    self.worlds.selected = w.folder.clone();
                }
            }
        });

        let Some(world) = list.into_iter().find(|w| w.folder == self.worlds.selected) else {
            return;
        };
        let name = fit_text(&p, &world.folder, disp_semi(20.0), right.width() - 280.0);
        p.text(Pos2::new(right.left() + 16.0, right.top() + 27.0), Align2::LEFT_CENTER, name, disp_semi(20.0), Color32::WHITE);
        let there = world.played != std::time::SystemTime::UNIX_EPOCH;
        let make = Rect::from_min_size(Pos2::new(right.right() - 12.0 - 104.0, right.top() + 11.0), Vec2::new(104.0, 32.0));
        if ghost_button(ctx, ui, make, Id::new("world_backup"), "Back up now", 12.5, free && there) {
            let (game, folder) = (game.clone(), world.folder.clone());
            self.world_job("Backing up…", move || worlds::back_up(&game, &folder, false).map(|_| "Backup made.".to_string()));
        }
        let open = Rect::from_min_size(Pos2::new(make.left() - 8.0 - 92.0, make.top()), Vec2::new(92.0, 32.0));
        if ghost_button(ctx, ui, open, Id::new("world_folder"), "Open folder", 12.5, !world.backups.is_empty()) {
            launch::open_folder(&worlds::dir_of(&game, &world.folder));
        }
        let (text, color) = match &self.worlds.msg {
            _ if playing => ("Close Minecraft first to back up or restore.".to_string(), SOFT),
            Some((t, bad)) => (t.clone(), if *bad { ERR } else { SOFT }),
            None => ("Nyx also makes them by itself before updates.".to_string(), wa(0.42)),
        };
        p.text(Pos2::new(right.left() + 16.0, right.top() + 57.0), Align2::LEFT_CENTER, fit_text(&p, &text, body(12.0), right.width() - 32.0), body(12.0), color);

        let mut child = inside(ui, area(right, 74.0));
        let mut wanted = None;
        egui::ScrollArea::vertical().id_salt(("backups", &world.folder)).auto_shrink([false, false]).show(&mut child, |ui| {
            if world.backups.is_empty() {
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new("No backup yet.").font(body(13.5)).color(DIM)));
            }
            for b in &world.backups {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 58.0), Sense::hover());
                let card = Rect::from_min_max(rect.min, rect.max - Vec2::new(4.0, 8.0));
                rect_paint(ui.painter(), card, 11, wa(0.045), Some((1.0, wa(0.07))));
                ui.painter().text(Pos2::new(card.left() + 14.0, card.top() + 17.0), Align2::LEFT_CENTER, day(b.made), body_med(13.5), Color32::WHITE);
                let kind = if b.auto { "Made by itself" } else { "Made by you" };
                ui.painter().text(Pos2::new(card.left() + 14.0, card.top() + 35.0), Align2::LEFT_CENTER, format!("{kind} · {}", size(b.size)), body(11.5), DIM);
                let sure = self.worlds.sure.as_ref().is_some_and(|(f, t)| f == &b.file && t.elapsed() < Duration::from_secs(4));
                let w = if sure { 140.0 } else { 78.0 };
                let btn = Rect::from_min_size(Pos2::new(card.right() - 10.0 - w, card.center().y - 14.0), Vec2::new(w, 28.0));
                let id = ui.make_persistent_id(("restore", &b.file));
                if ghost_button(ctx, ui, btn, id, if sure { "Click again to restore" } else { "Restore" }, 11.5, free) {
                    if sure {
                        wanted = Some(b.file.clone());
                    } else {
                        self.worlds.sure = Some((b.file.clone(), Instant::now()));
                    }
                }
            }
        });
        if let Some(file) = wanted {
            self.worlds.sure = None;
            let folder = world.folder;
            self.world_job("Restoring…", move || {
                worlds::restore(&game, &folder, &file).map(|_| "Restored. How it was before is a backup now.".to_string())
            });
        }
    }
}
