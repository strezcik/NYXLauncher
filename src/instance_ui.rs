//! Instance overview and the per-instance page (settings + mod browser).

use crate::{ghost_button, with_alpha};
use crate::launch;
use crate::market::{self, Source};
use crate::share;
use crate::{
    body, body_med, disp_semi, fit_text, fmt_count, lerp_c, paint_arrow, paint_arrow_left,
    paint_ext_icon, rect_paint, rr, wa, NyxApp, BG, DIM, ERR, LINE, SOFT,
};
use eframe::egui::{self, Align2, Color32, CursorIcon, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use std::time::{Duration, Instant};

impl NyxApp {
    // ---------- Instance overview ----------
    pub(crate) fn draw_instances(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        full: Rect,
        cl: f32,
        cr: f32,
        cw: f32,
        h: f32,
    ) {
        let top = full.top();
        let painter = ui.painter().clone();
        painter.text(
            Pos2::new(cl, top + 122.0),
            Align2::LEFT_CENTER,
            "Instances",
            disp_semi(40.0),
            Color32::WHITE,
        );
        let code_rect = Rect::from_min_size(Pos2::new(cr - 150.0 - 8.0 - 112.0, top + 106.0), Vec2::new(112.0, 38.0));
        if ghost_button(ctx, ui, code_rect, Id::new("use_code"), if self.share_text.is_some() { "Cancel" } else { "Use a code" }, 14.0, true) {
            self.share_text = if self.share_text.is_some() { None } else { Some(String::new()) };
        }
        if let Some(mut text) = self.share_text.take() {
            let row = Rect::from_min_size(Pos2::new(cl, top + 150.0), Vec2::new(cw, 40.0));
            rect_paint(&painter, row, 12, wa(0.06), Some((1.0, wa(0.3))));
            let shared = share::read(&text);
            let field = Rect::from_min_max(row.min + Vec2::new(14.0, 0.0), row.max - Vec2::new(if shared.is_some() { 330.0 } else { 220.0 }, 0.0));
            let edit = ui.put(
                field,
                egui::TextEdit::singleline(&mut text)
                    .frame(false)
                    .font(body(14.0))
                    .vertical_align(egui::Align::Center)
                    .text_color(Color32::WHITE)
                    .hint_text(egui::RichText::new("Paste the code of a shared instance").color(DIM)),
            );
            if text.is_empty() {
                edit.request_focus();
            }
            let info = match &shared {
                Some(s) => {
                    let n = s.mods.len();
                    let with = if s.setup.is_some() { " · with settings" } else { "" };
                    format!("{} · {n} mod{}{with}", if s.plus { "Nyx+" } else { "Nyx" }, if n == 1 { "" } else { "s" })
                }
                None if text.is_empty() => "It starts with NYXI1".to_string(),
                None => "This code isn't complete".to_string(),
            };
            let end = if shared.is_some() { 108.0 } else { 14.0 };
            painter.text(Pos2::new(row.right() - end, row.center().y), Align2::RIGHT_CENTER, info, body(12.5), SOFT);
            let add = Rect::from_min_size(Pos2::new(row.right() - 96.0, row.top() + 5.0), Vec2::new(90.0, 30.0));
            match shared {
                Some(s) if ghost_button(ctx, ui, add, Id::new("add_shared"), "Create", 13.0, self.install_rx.is_none()) => {
                    self.add_shared(s);
                    return;
                }
                _ => self.share_text = Some(text),
            }
        } else {
            painter.text(
                Pos2::new(cl, top + 160.0),
                Align2::LEFT_CENTER,
                "Open an instance to change its mods, memory and Minecraft version.",
                body(16.0),
                DIM,
            );
        }

        // New instance button.
        let new_rect =
            Rect::from_min_size(Pos2::new(cr - 150.0, top + 106.0), Vec2::new(150.0, 38.0));
        let new_id = Id::new("new_instance");
        let new_resp = ui.interact(new_rect, new_id, Sense::click());
        let new_h = ctx.animate_bool_with_time(new_id.with("h"), new_resp.hovered(), 0.15);
        let new_p = ctx.animate_bool_with_time(
            new_id.with("p"),
            new_resp.is_pointer_button_down_on(),
            0.06,
        );
        if new_resp.hovered() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        rect_paint(
            &painter,
            new_rect,
            12,
            lerp_c(wa(0.05), Color32::WHITE, new_h),
            Some((1.0, lerp_c(wa(0.18), Color32::WHITE, new_h))),
        );
        if new_p > 0.001 {
            rect_paint(
                &painter,
                new_rect,
                12,
                wa(0.08 * new_p),
                Some((1.0, Color32::from_white_alpha((200.0 * new_p) as u8))),
            );
        }
        painter.text(
            new_rect.center(),
            Align2::CENTER_CENTER,
            "New instance",
            body_med(14.0),
            lerp_c(Color32::WHITE, BG, new_h),
        );
        if new_resp.clicked() {
            let n = self.settings.instances.len() + 1;
            self.new_instance(format!("Instance {n}"), "nyx", launch::GAMES[0].0, false);
            return;
        }

        // Grid of instance cards.
        let panel = Rect::from_min_size(
            Pos2::new(cl, top + 198.0),
            Vec2::new(cw, (h - 198.0 - 40.0).max(140.0)),
        );
        rect_paint(&painter, panel, 16, wa(0.03), Some((1.0, wa(0.07))));
        let mut open_id: Option<String> = None;
        {
            let inner = panel.shrink(12.0);
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(inner)
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            let items: Vec<(String, String, String, bool)> = self
                .settings
                .instances
                .iter()
                .map(|i| {
                    (
                        i.id.clone(),
                        i.name.clone(),
                        format!(
                            "{} {} · {} mod{}",
                            i.edition_label(),
                            i.minecraft,
                            i.mods.len(),
                            if i.mods.len() == 1 { "" } else { "s" }
                        ),
                        i.id == self.settings.active_instance,
                    )
                })
                .collect();
            egui::ScrollArea::vertical()
                .id_salt("instances_grid")
                .auto_shrink([false, false])
                .show(&mut child, |ui| {
                    let avail = ui.available_width();
                    let cols: usize = if avail >= 640.0 {
                        3
                    } else if avail >= 420.0 {
                        2
                    } else {
                        1
                    };
                    let gap = 12.0f32;
                    let card_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32)
                        .floor()
                        .max(150.0);
                    let card_h = 128.0f32;
                    let rows = (items.len() + cols - 1) / cols;
                    for r in 0..rows {
                        let (row_rect, _) =
                            ui.allocate_exact_size(Vec2::new(avail, card_h + gap), Sense::hover());
                        for c in 0..cols {
                            let idx = r * cols + c;
                            if idx >= items.len() {
                                break;
                            }
                            let (iid, name, meta, active) = &items[idx];
                            let base = Rect::from_min_size(
                                Pos2::new(
                                    row_rect.left() + c as f32 * (card_w + gap),
                                    row_rect.top(),
                                ),
                                Vec2::new(card_w, card_h),
                            );
                            let cid = ui.make_persistent_id(("inst_card", iid.as_str()));
                            let resp = ui.interact(base, cid, Sense::click());
                            let hv = ui
                                .ctx()
                                .animate_bool_with_time(cid.with("h"), resp.hovered(), 0.16);
                            let pr = ui.ctx().animate_bool_with_time(
                                cid.with("p"),
                                resp.is_pointer_button_down_on(),
                                0.06,
                            );
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            // Lift the card a little on hover and push it down on press.
                            let lift = 3.0 * hv - 1.0 * pr;
                            let card = Rect::from_min_max(
                                Pos2::new(base.left(), base.top() - lift),
                                Pos2::new(base.right(), base.bottom() - lift),
                            );
                            let p = ui.painter();
                            if hv > 0.001 {
                                p.rect_filled(
                                    card.translate(Vec2::new(0.0, 6.0)),
                                    rr(16),
                                    Color32::from_rgba_unmultiplied(0, 0, 0, (80.0 * hv) as u8),
                                );
                            }
                            let fill = lerp_c(wa(0.045), wa(0.10), hv.max(pr * 0.7));
                            let stroke = if *active {
                                (
                                    1.5,
                                    lerp_c(Color32::from_white_alpha(200), Color32::WHITE, hv),
                                )
                            } else {
                                (1.0, lerp_c(wa(0.10), wa(0.36), hv))
                            };
                            rect_paint(p, card, 16, fill, Some(stroke));
                            // Letter tile.
                            let tile = Rect::from_min_size(
                                Pos2::new(card.left() + 16.0, card.top() + 18.0),
                                Vec2::new(36.0, 36.0),
                            );
                            rect_paint(
                                p,
                                tile,
                                11,
                                if *active { Color32::WHITE } else { wa(0.09) },
                                None,
                            );
                            let letter = name
                                .chars()
                                .next()
                                .unwrap_or('?')
                                .to_ascii_uppercase()
                                .to_string();
                            p.text(
                                tile.center(),
                                Align2::CENTER_CENTER,
                                letter,
                                disp_semi(16.0),
                                if *active { BG } else { Color32::WHITE },
                            );
                            p.text(
                                Pos2::new(card.left() + 62.0, card.top() + 29.0),
                                Align2::LEFT_CENTER,
                                fit_text(p, name, body_med(17.0), card.width() - 62.0 - 16.0),
                                body_med(17.0),
                                Color32::WHITE,
                            );
                            p.text(
                                Pos2::new(card.left() + 62.0, card.top() + 49.0),
                                Align2::LEFT_CENTER,
                                fit_text(p, meta, body(12.5), card.width() - 62.0 - 12.0),
                                body(12.5),
                                DIM,
                            );
                            if *active {
                                p.circle_filled(
                                    Pos2::new(card.left() + 22.0, card.bottom() - 22.0),
                                    3.0,
                                    Color32::WHITE,
                                );
                                p.text(
                                    Pos2::new(card.left() + 32.0, card.bottom() - 22.0),
                                    Align2::LEFT_CENTER,
                                    "ACTIVE",
                                    body_med(10.5),
                                    SOFT,
                                );
                            } else {
                                p.text(
                                    Pos2::new(card.left() + 18.0, card.bottom() - 22.0),
                                    Align2::LEFT_CENTER,
                                    "Open",
                                    body_med(12.5),
                                    lerp_c(DIM, Color32::WHITE, hv),
                                );
                            }
                            paint_arrow(
                                p,
                                Pos2::new(
                                    card.right() - 24.0 + 5.0 * hv,
                                    card.bottom() - 22.0,
                                ),
                                13.0,
                                lerp_c(DIM, Color32::WHITE, hv),
                            );
                            if resp.clicked() {
                                open_id = Some(iid.clone());
                            }
                        }
                    }
                });
        }
        if let Some(id) = open_id {
            self.open_instance = Some(id.clone());
            if self.settings.active_instance != id {
                self.settings.active_instance = id;
                launch::save_settings(&self.settings);
            }
            self.inst_name_editing.clear();
            self.delete_confirm = None;
            self.mod_msg = None;
            self.tab_anim = 0.0;
        }
    }

    // ---------- Inside one instance: settings + mods ----------
    pub(crate) fn draw_instance_page(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        full: Rect,
        cl: f32,
        cr: f32,
        cw: f32,
        _h: f32,
    ) {
        let top = full.top();
        let Some(mut inst) = self
            .open_instance
            .as_ref()
            .and_then(|id| self.settings.instances.iter().find(|i| &i.id == id).cloned())
        else {
            self.open_instance = None;
            return;
        };

        // Forget mod records whose files were removed outside the launcher.
        let missing: Vec<String> = {
            let dir = launch::Paths::new().mods_dir(&inst);
            inst.mods
                .iter()
                .filter(|m| !dir.join(&m.filename).exists())
                .map(|m| m.filename.clone())
                .collect()
        };
        if !missing.is_empty() {
            if let Some(i) = self.settings.instance_mut(&inst.id) {
                i.mods.retain(|m| !missing.contains(&m.filename));
            }
            launch::save_settings(&self.settings);
            inst.mods.retain(|m| !missing.contains(&m.filename));
        }

        let painter = ui.painter().clone();
        let inst_id = inst.id.clone();

        // ---- Header row: back, open folder, play ----
        let top_y = top + 94.0;
        let back_rect = Rect::from_min_size(Pos2::new(cl, top_y), Vec2::new(114.0, 36.0));
        let bid = Id::new("inst_back");
        let bresp = ui.interact(back_rect, bid, Sense::click());
        let bhv = ctx.animate_bool_with_time(bid.with("h"), bresp.hovered(), 0.15);
        let bpr = ctx.animate_bool_with_time(
            bid.with("p"),
            bresp.is_pointer_button_down_on(),
            0.06,
        );
        if bresp.hovered() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        rect_paint(
            &painter,
            back_rect,
            11,
            lerp_c(wa(0.05), wa(0.17), bhv),
            Some((1.0, lerp_c(wa(0.14), wa(0.40), bhv))),
        );
        if bpr > 0.001 {
            rect_paint(
                &painter,
                back_rect,
                11,
                wa(0.08 * bpr),
                Some((1.0, Color32::from_white_alpha((190.0 * bpr) as u8))),
            );
        }
        let bcol = lerp_c(SOFT, Color32::WHITE, bhv);
        paint_arrow_left(
            &painter,
            Pos2::new(back_rect.left() + 20.0 - 3.0 * bhv, back_rect.center().y),
            11.0,
            bcol,
        );
        painter.text(
            Pos2::new(back_rect.left() + 33.0, back_rect.center().y),
            Align2::LEFT_CENTER,
            "Instances",
            body_med(13.5),
            bcol,
        );
        if bresp.clicked() {
            self.open_instance = None;
            self.delete_confirm = None;
            self.tab_anim = 0.0;
            return;
        }

        // Play button for this instance.
        let play_rect = Rect::from_min_size(Pos2::new(cr - 110.0, top_y), Vec2::new(110.0, 36.0));
        let pid = Id::new("inst_play");
        let running_here = self.busy && self.running_instance == inst_id;
        let enabled = !self.busy;
        let presp = ui.interact(
            play_rect,
            pid,
            if enabled { Sense::click() } else { Sense::hover() },
        );
        let phv = ctx.animate_bool_with_time(pid.with("h"), enabled && presp.hovered(), 0.15);
        let ppr = ctx.animate_bool_with_time(
            pid.with("p"),
            enabled && presp.is_pointer_button_down_on(),
            0.06,
        );
        if enabled && presp.hovered() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        let (pbg, pfg, plabel) = if running_here && self.running {
            (wa(0.16), wa(0.85), "Game running")
        } else if running_here {
            (wa(0.92), BG, "Launching…")
        } else if !enabled {
            (wa(0.12), wa(0.50), "Wait…")
        } else {
            (
                lerp_c(Color32::WHITE, Color32::from_rgb(214, 214, 224), phv),
                BG,
                "Play",
            )
        };
        let pbg = if enabled && !running_here {
            lerp_c(pbg, Color32::from_rgb(168, 168, 184), ppr)
        } else {
            pbg
        };
        rect_paint(&painter, play_rect, 11, pbg, None);
        painter.text(play_rect.center(), Align2::CENTER_CENTER, plabel, body_med(14.5), pfg);
        if presp.clicked() && enabled {
            if self.settings.active_instance != inst_id {
                self.settings.active_instance = inst_id.clone();
                launch::save_settings(&self.settings);
            }
            self.start_play(None);
        }

        // Open folder.
        let of_rect = Rect::from_min_size(
            Pos2::new(play_rect.left() - 8.0 - 122.0, top_y),
            Vec2::new(122.0, 36.0),
        );
        let oid = Id::new("inst_open_folder");
        let oresp = ui.interact(of_rect, oid, Sense::click());
        let ohv = ctx.animate_bool_with_time(oid.with("h"), oresp.hovered(), 0.15);
        let opr = ctx.animate_bool_with_time(oid.with("p"), oresp.is_pointer_button_down_on(), 0.06);
        if oresp.hovered() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        rect_paint(
            &painter,
            of_rect,
            11,
            lerp_c(wa(0.05), Color32::WHITE, ohv),
            Some((1.0, lerp_c(wa(0.16), Color32::WHITE, ohv))),
        );
        if opr > 0.001 {
            rect_paint(
                &painter,
                of_rect,
                11,
                wa(0.10 * opr),
                Some((1.0, Color32::from_white_alpha((200.0 * opr) as u8))),
            );
        }
        painter.text(
            of_rect.center(),
            Align2::CENTER_CENTER,
            "Open folder",
            body(13.0),
            lerp_c(Color32::WHITE, BG, ohv.max(opr * 0.7)),
        );
        if oresp.clicked() {
            launch::open_folder(&launch::Paths::new().game_dir(&inst));
        }

        // Mods or worlds below.
        for (i, label) in ["Mods", "Worlds"].into_iter().enumerate() {
            let rect = Rect::from_min_size(Pos2::new(back_rect.right() + 14.0 + i as f32 * 78.0, top_y), Vec2::new(74.0, 36.0));
            let id = Id::new(("inst_view", i));
            let resp = ui.interact(rect, id, Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
            let on = self.worlds.open == (i == 1);
            let hv = ctx.animate_bool_with_time(id.with("h"), resp.hovered() && !on, 0.15);
            if resp.hovered() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            rect_paint(&painter, rect, 11, if on { Color32::WHITE } else { wa(0.13 * hv) }, None);
            painter.text(rect.center(), Align2::CENTER_CENTER, label, body_med(13.5), if on { BG } else { lerp_c(SOFT, Color32::WHITE, hv) });
            if resp.clicked() && !on {
                self.worlds.open = i == 1;
            }
        }

        let share_rect = Rect::from_min_size(Pos2::new(of_rect.left() - 8.0 - 84.0, top_y), Vec2::new(84.0, 36.0));
        let copied = self.shared_at.is_some_and(|t| t.elapsed() < Duration::from_secs(3));
        if ghost_button(ctx, ui, share_rect, Id::new("inst_share"), if copied { "Copied" } else { "Share" }, 13.0, true) {
            let (code, missing) = share::make(&launch::Paths::new(), &inst);
            self.copy(code);
            self.shared_at = Some(Instant::now());
            self.note(format!("Code copied. {}", missing.unwrap_or("Your friend picks Use a code on the Instances page.".into())), false);
        }

        // ---- Instance name (edits the opened instance) ----
        if self.inst_name_editing != inst.id {
            self.inst_name_editing = inst.id.clone();
            self.inst_name_buf = inst.name.clone();
        }
        let name_rect = Rect::from_min_size(Pos2::new(cl, top + 142.0), Vec2::new(cw, 48.0));
        rect_paint(&painter, name_rect, 13, wa(0.05), None);
        let nre = ui.put(
            name_rect.shrink2(Vec2::new(16.0, 0.0)),
            egui::TextEdit::singleline(&mut self.inst_name_buf)
                .frame(false)
                .font(disp_semi(23.0))
                .vertical_align(egui::Align::Center)
                .text_color(Color32::WHITE)
                .hint_text(egui::RichText::new("Instance name").color(DIM))
                .desired_width(f32::INFINITY),
        );
        let nh = ctx.animate_bool_with_time(Id::new("inst_name_focus"), nre.has_focus(), 0.15);
        rect_paint(
            &painter,
            name_rect,
            13,
            Color32::TRANSPARENT,
            Some((1.0, lerp_c(wa(0.14), Color32::WHITE, nh))),
        );
        if nre.changed() {
            let trimmed = self.inst_name_buf.trim().to_string();
            if let Some(i) = self.settings.instance_mut(&inst_id) {
                i.name = if trimmed.is_empty() {
                    "Unnamed".to_string()
                } else {
                    trimmed
                };
            }
            launch::save_settings(&self.settings);
        }
        if nre.lost_focus() {
            if self.inst_name_buf.trim().is_empty() {
                self.inst_name_buf = "Unnamed".to_string();
            } else {
                self.inst_name_buf = self.inst_name_buf.trim().to_string();
            }
        }

        // ---- Settings bar: memory, edition, delete ----
        let meta = Rect::from_min_size(Pos2::new(cl, top + 200.0), Vec2::new(cw, 72.0));
        rect_paint(&painter, meta, 14, wa(0.035), Some((1.0, wa(0.08))));
        let my = meta.top() + 17.0;
        let cy2 = meta.top() + 47.0;
        let mx0 = meta.left() + 16.0;

        let game_busy = self.busy && self.running_instance == inst_id;
        let installing_here = self.install_rx.is_some() && self.install_target == inst_id;
        let last_one = self.settings.instances.len() <= 1;
        let can_delete = !last_one && !game_busy && !installing_here;
        let confirming = self
            .delete_confirm
            .as_ref()
            .map(|(id, t)| id == &inst_id && t.elapsed() < Duration::from_secs(4))
            .unwrap_or(false);
        let del_w = if confirming { 160.0 } else { 122.0 };
        let del_rect = Rect::from_min_size(
            Pos2::new(meta.right() - 12.0 - del_w, cy2 - 16.0),
            Vec2::new(del_w, 32.0),
        );
        let did = Id::new("inst_delete");
        let dresp = ui.interact(
            del_rect,
            did,
            if can_delete { Sense::click() } else { Sense::hover() },
        );
        let dh = ctx.animate_bool_with_time(did.with("h"), dresp.hovered() && can_delete, 0.15);
        let dp = ctx.animate_bool_with_time(
            did.with("p"),
            dresp.is_pointer_button_down_on() && can_delete,
            0.06,
        );
        if dresp.hovered() && can_delete {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        let del_label = if last_one {
            "Last instance"
        } else if game_busy {
            "Game running"
        } else if installing_here {
            "Installing…"
        } else if confirming {
            "Click again to delete"
        } else {
            "Delete"
        };
        rect_paint(
            &painter,
            del_rect,
            10,
            lerp_c(
                lerp_c(wa(0.05), Color32::from_rgba_unmultiplied(255, 110, 110, 55), dh),
                Color32::from_rgba_unmultiplied(255, 110, 110, 110),
                dp,
            ),
            Some((1.0, lerp_c(wa(0.16), ERR, dh))),
        );
        painter.text(
            del_rect.center(),
            Align2::CENTER_CENTER,
            del_label,
            body(12.5),
            lerp_c(if can_delete { SOFT } else { wa(0.35) }, ERR, dh),
        );
        if dresp.clicked() && can_delete {
            if confirming {
                let removed = inst.clone();
                self.settings.instances.retain(|i| i.id != removed.id);
                if !removed.legacy {
                    let _ = std::fs::remove_dir_all(launch::Paths::new().instances.join(&removed.id));
                }
                self.settings.active_instance = self
                    .settings
                    .instances
                    .first()
                    .map(|i| i.id.clone())
                    .unwrap_or_default();
                launch::save_settings(&self.settings);
                self.delete_confirm = None;
                self.open_instance = None;
                self.inst_name_editing.clear();
                self.tab_anim = 0.0;
                return;
            } else {
                self.delete_confirm = Some((inst_id.clone(), Instant::now()));
            }
        }

        // Edition chips.
        let chip_w = 72.0;
        let chip_gap = 6.0;
        let del_left = meta.right() - 12.0 - del_w;
        let chips_x = del_left - 14.0 - (chip_w * 2.0 + chip_gap);
        painter.text(
            Pos2::new(chips_x, my),
            Align2::LEFT_CENTER,
            "EDITION",
            body_med(10.5),
            DIM,
        );
        let mut new_edition: Option<&str> = None;
        for (i, (key, label)) in [("nyx", "Nyx"), ("nyxplus", "Nyx+")].iter().enumerate() {
            let chip = Rect::from_min_size(
                Pos2::new(
                    chips_x + i as f32 * (chip_w + chip_gap),
                    cy2 - 15.0,
                ),
                Vec2::new(chip_w, 30.0),
            );
            let id = Id::new(("inst_edition", *key));
            let resp = ui.interact(chip, id, Sense::click());
            let selected = inst.edition == *key;
            let hv = ctx.animate_bool_with_time(id.with("h"), resp.hovered() && !selected, 0.15);
            let pr = ctx.animate_bool_with_time(
                id.with("p"),
                resp.is_pointer_button_down_on() && !selected,
                0.06,
            );
            if resp.hovered() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            let fill = if selected {
                Color32::WHITE
            } else {
                wa(0.07 + 0.07 * hv + 0.05 * pr)
            };
            rect_paint(&painter, chip, 10, fill, None);
            painter.text(
                chip.center(),
                Align2::CENTER_CENTER,
                *label,
                body_med(13.0),
                if selected { BG } else { lerp_c(SOFT, Color32::WHITE, hv) },
            );
            if resp.clicked() && !selected {
                new_edition = Some(key);
            }
        }
        if let Some(key) = new_edition {
            if let Some(i) = self.settings.instance_mut(&inst_id) {
                i.edition = key.to_string();
            }
            launch::save_settings(&self.settings);
        }

        // Minecraft version.
        let mc_rect = Rect::from_min_size(Pos2::new(chips_x - 14.0 - 92.0, cy2 - 15.0), Vec2::new(92.0, 30.0));
        painter.text(Pos2::new(mc_rect.left(), my), Align2::LEFT_CENTER, "MINECRAFT", body_med(10.5), DIM);
        let can_change = !game_busy && self.install_rx.is_none();
        if let Some(version) = version_picker(ctx, ui, mc_rect, &inst.minecraft, can_change) {
            self.change_minecraft(&inst_id, version);
        }

        // Memory slider.
        let mem_x = mx0;
        let mem_w = (mc_rect.left() - 16.0 - mem_x).max(80.0);
        painter.text(
            Pos2::new(mem_x, my),
            Align2::LEFT_CENTER,
            "MEMORY",
            body_med(10.5),
            DIM,
        );
        painter.text(
            Pos2::new(mem_x + mem_w, my),
            Align2::RIGHT_CENTER,
            format!("{:.1} GB", inst.memory_mb as f32 / 1024.0),
            body_med(12.0),
            Color32::WHITE,
        );
        let track_rect = Rect::from_min_size(Pos2::new(mem_x, cy2 - 10.0), Vec2::new(mem_w, 20.0));
        let sid = Id::new("inst_memory_slider");
        let sresp = ui.interact(track_rect, sid, Sense::click_and_drag());
        if sresp.hovered() || sresp.dragged() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        let min_mb = 1024.0f32;
        let max_mb = 16384.0f32;
        if sresp.dragged() || sresp.clicked() {
            if let Some(pos) = sresp.interact_pointer_pos() {
                let f = ((pos.x - track_rect.left()) / track_rect.width()).clamp(0.0, 1.0);
                let snapped = ((min_mb + f * (max_mb - min_mb)) / 512.0).round() * 512.0;
                let new_mb = snapped.clamp(min_mb, max_mb) as u32;
                if new_mb != inst.memory_mb {
                    if let Some(i) = self.settings.instance_mut(&inst_id) {
                        i.memory_mb = new_mb;
                    }
                    launch::save_settings(&self.settings);
                }
            }
        }
        let frac_m = ((inst.memory_mb as f32 - min_mb) / (max_mb - min_mb)).clamp(0.0, 1.0);
        let line_y = track_rect.center().y;
        painter.line_segment(
            [
                Pos2::new(track_rect.left(), line_y),
                Pos2::new(track_rect.right(), line_y),
            ],
            Stroke::new(3.0, LINE),
        );
        let knob_x = track_rect.left() + frac_m * track_rect.width();
        painter.line_segment(
            [Pos2::new(track_rect.left(), line_y), Pos2::new(knob_x, line_y)],
            Stroke::new(3.0, Color32::WHITE),
        );
        let kh = ctx.animate_bool_with_time(sid.with("h"), sresp.hovered() || sresp.dragged(), 0.12);
        painter.circle_filled(Pos2::new(knob_x, line_y), 7.0 + kh * 1.8, Color32::WHITE);

        // ---- Panels: installed mods (left) and mod browser (right) ----
        let panels_top = top + 284.0;
        let panels_h = (full.bottom() - 18.0 - panels_top).max(150.0);
        let left_w = (cw * 0.42).clamp(262.0, 344.0);
        let left_panel = Rect::from_min_size(Pos2::new(cl, panels_top), Vec2::new(left_w, panels_h));
        let right_panel = Rect::from_min_size(
            Pos2::new(cl + left_w + 12.0, panels_top),
            Vec2::new((cw - left_w - 12.0).max(180.0), panels_h),
        );
        rect_paint(&painter, left_panel, 16, wa(0.035), Some((1.0, wa(0.08))));
        rect_paint(&painter, right_panel, 16, wa(0.035), Some((1.0, wa(0.08))));
        if self.worlds.open {
            self.draw_worlds(ctx, ui, &inst, left_panel, right_panel);
            return;
        }

        // Start icon downloads for everything on this screen.
        let icon_urls: Vec<String> = self
            .mod_results
            .iter()
            .filter_map(|h| h.icon_url.clone())
            .chain(inst.mods.iter().map(|m| m.icon_url.clone()))
            .filter(|u| !u.is_empty())
            .collect();
        for u in icon_urls {
            self.want_icon(&u);
        }

        // ---- Installed mods ----
        painter.text(
            Pos2::new(left_panel.left() + 16.0, left_panel.top() + 21.0),
            Align2::LEFT_CENTER,
            format!("INSTALLED MODS · {}", inst.mods.len()),
            body_med(11.0),
            DIM,
        );
        let free = !game_busy && self.install_rx.is_none();
        let up_rect = Rect::from_min_size(Pos2::new(left_panel.right() - 10.0 - 78.0, left_panel.top() + 9.0), Vec2::new(78.0, 24.0));
        if ghost_button(ctx, ui, up_rect, Id::new("mods_update"), "Update all", 11.5, free && !inst.mods.is_empty()) {
            self.start_update_mods(&inst_id);
        }
        let undo_rect = Rect::from_min_size(Pos2::new(up_rect.left() - 6.0 - 52.0, up_rect.top()), Vec2::new(52.0, 24.0));
        if market::undo_dir(&launch::Paths::new().mods_dir(&inst)).exists() && ghost_button(ctx, ui, undo_rect, Id::new("mods_undo"), "Undo", 11.5, free) {
            self.undo_update(&inst_id);
        }
        let mut do_remove: Option<(String, String)> = None;
        let mut turn_on: Option<String> = None;
        let mut open_page: Option<String> = None;
        {
            let inner = Rect::from_min_max(
                Pos2::new(left_panel.left() + 8.0, left_panel.top() + 38.0),
                Pos2::new(left_panel.right() - 6.0, left_panel.bottom() - 8.0),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(inner)
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            let edition_lbl = inst.edition_label();
            let mods = inst.mods.clone();
            egui::ScrollArea::vertical()
                .id_salt("installed_mods_scroll")
                .auto_shrink([false, false])
                .show(&mut child, |ui| {
                    let row_w = ui.available_width();
                    // Built-in content.
                    for (letter, label) in [("N", edition_lbl), ("F", "Fabric API")] {
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::new(row_w, 42.0), Sense::hover());
                        let card = Rect::from_min_max(
                            rect.min,
                            Pos2::new(rect.right() - 4.0, rect.bottom() - 6.0),
                        );
                        let p = ui.painter();
                        rect_paint(p, card, 11, wa(0.03), Some((1.0, wa(0.06))));
                        let tile = Rect::from_min_size(
                            Pos2::new(card.left() + 8.0, card.center().y - 12.0),
                            Vec2::new(24.0, 24.0),
                        );
                        rect_paint(p, tile, 7, wa(0.07), None);
                        p.text(tile.center(), Align2::CENTER_CENTER, letter, body_med(11.0), SOFT);
                        let text = format!("{label} (built in)");
                        p.text(
                            Pos2::new(card.left() + 40.0, card.center().y),
                            Align2::LEFT_CENTER,
                            fit_text(p, &text, body_med(12.5), card.width() - 48.0),
                            body_med(12.5),
                            SOFT,
                        );
                    }
                    if mods.is_empty() {
                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(
                                    if inst.tuned {
                                        "No extra mods. Find mods on the right and press Install."
                                    } else {
                                        "Sodium, Lithium, FerriteCore, EntityCulling and ImmediatelyFast are added on the first start. You can remove them afterwards."
                                    },
                                )
                                .font(body(13.0))
                                .color(DIM),
                            )
                            .wrap(),
                        );
                    }
                    for m in &mods {
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::new(row_w, 66.0), Sense::hover());
                        let p = ui.painter();
                        let card = Rect::from_min_max(
                            rect.min,
                            Pos2::new(rect.right() - 4.0, rect.bottom() - 8.0),
                        );
                        rect_paint(p, card, 11, wa(0.05), Some((1.0, wa(0.08))));
                        let irect = Rect::from_min_size(
                            Pos2::new(card.left() + 8.0, card.center().y - 17.0),
                            Vec2::new(34.0, 34.0),
                        );
                        self.paint_mod_icon(p, irect, &m.icon_url, &m.title);
                        let off = m.filename.ends_with(".disabled");
                        let has_page = !m.page_url.is_empty();
                        let btn_w = 54.0;
                        let rrect = Rect::from_min_size(
                            Pos2::new(card.right() - 6.0 - btn_w, card.center().y - 13.0),
                            Vec2::new(btn_w, 26.0),
                        );
                        let orect = Rect::from_min_size(
                            Pos2::new(rrect.left() - 5.0 - 26.0, card.center().y - 13.0),
                            Vec2::new(26.0, 26.0),
                        );
                        let buttons_w = if has_page { btn_w + 5.0 + 26.0 } else { btn_w };
                        let text_x = card.left() + 50.0;
                        let text_w = (card.right() - 6.0 - buttons_w - 8.0 - text_x).max(40.0);
                        p.text(
                            Pos2::new(text_x, card.top() + 21.0),
                            Align2::LEFT_CENTER,
                            fit_text(p, &m.title, body_med(13.5), text_w),
                            body_med(13.5),
                            if off { DIM } else { Color32::WHITE },
                        );
                        p.text(
                            Pos2::new(text_x, card.top() + 41.0),
                            Align2::LEFT_CENTER,
                            fit_text(p, if off { "Turned off" } else { &m.filename }, body(10.5), text_w),
                            body(10.5),
                            DIM,
                        );
                        // Remove button.
                        let rid = ui.make_persistent_id(("inst_remove", m.filename.as_str()));
                        let rresp = ui.interact(rrect, rid, Sense::click());
                        let rhv = ui
                            .ctx()
                            .animate_bool_with_time(rid.with("h"), rresp.hovered(), 0.15);
                        let rpr = ui.ctx().animate_bool_with_time(
                            rid.with("p"),
                            rresp.is_pointer_button_down_on(),
                            0.06,
                        );
                        if rresp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let p = ui.painter();
                        // A mod that is turned off gets its way back in the same place.
                        let red = if off { Color32::WHITE } else { ERR };
                        rect_paint(
                            p,
                            rrect,
                            8,
                            lerp_c(
                                wa(0.04),
                                with_alpha(red, 0.21),
                                rhv.max(rpr * 0.8),
                            ),
                            Some((1.0, lerp_c(wa(0.14), red, rhv))),
                        );
                        p.text(
                            rrect.center(),
                            Align2::CENTER_CENTER,
                            if off { "Turn on" } else { "Remove" },
                            body(11.0),
                            lerp_c(DIM, red, rhv),
                        );
                        if rresp.clicked() && off {
                            turn_on = Some(m.filename.clone());
                        } else if rresp.clicked() {
                            do_remove = Some((m.filename.clone(), m.title.clone()));
                        }
                        // Open page button.
                        if has_page {
                            let oid = ui.make_persistent_id(("inst_openpage", m.filename.as_str()));
                            let oresp = ui.interact(orect, oid, Sense::click());
                            let ohv = ui
                                .ctx()
                                .animate_bool_with_time(oid.with("h"), oresp.hovered(), 0.15);
                            let opr = ui.ctx().animate_bool_with_time(
                                oid.with("p"),
                                oresp.is_pointer_button_down_on(),
                                0.06,
                            );
                            if oresp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            let p = ui.painter();
                            rect_paint(
                                p,
                                orect,
                                8,
                                lerp_c(wa(0.04), wa(0.16), ohv.max(opr * 0.8)),
                                Some((1.0, lerp_c(wa(0.12), wa(0.35), ohv))),
                            );
                            paint_ext_icon(p, orect.center(), lerp_c(DIM, Color32::WHITE, ohv));
                            if oresp.clicked() {
                                open_page = Some(m.page_url.clone());
                            }
                        }
                    }
                });
        }
        if let Some(file) = turn_on {
            if let Err(e) = self.switch_mod(&inst_id, &file, true) {
                self.mod_msg = Some((format!("Could not turn it on: {e}"), true));
            }
        }
        if let Some((filename, title)) = do_remove {
            if let Some(i) = self.settings.instance_mut(&inst_id) {
                let dir = launch::Paths::new().mods_dir(i);
                let _ = std::fs::remove_file(dir.join(&filename));
                i.mods.retain(|m| m.filename != filename);
            }
            launch::save_settings(&self.settings);
            self.mod_msg = Some((format!("Removed {title}."), false));
        }

        // ---- Mod browser ----
        let rpx = right_panel.left() + 10.0;
        let rpw = right_panel.width() - 20.0;
        let srow_y = right_panel.top() + 10.0;
        let input_rect = Rect::from_min_size(Pos2::new(rpx, srow_y), Vec2::new(rpw, 36.0));
        rect_paint(&painter, input_rect, 11, wa(0.06), None);
        let qre = ui.put(
            input_rect.shrink2(Vec2::new(13.0, 0.0)),
            egui::TextEdit::singleline(&mut self.mod_query)
                .frame(false)
                .font(body(14.0))
                .vertical_align(egui::Align::Center)
                .text_color(Color32::WHITE)
                .hint_text(egui::RichText::new("Search mods, like sodium or lithium").color(DIM))
                .desired_width(f32::INFINITY),
        );
        let qh = ctx.animate_bool_with_time(Id::new("mod_query_focus"), qre.has_focus(), 0.15);
        rect_paint(
            &painter,
            input_rect,
            11,
            Color32::TRANSPARENT,
            Some((1.0, lerp_c(wa(0.14), Color32::WHITE, qh))),
        );
        if qre.changed() {
            // Search by itself a short moment after typing stops.
            self.search_due = Some(Instant::now() + Duration::from_millis(320));
        }
        let enter = qre.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter));
        if enter {
            self.search_due = Some(Instant::now());
        }

        // Header line with the site chips on the right.
        let head_y = srow_y + 36.0 + 16.0;
        let label = format!(
            "{} · {}",
            self.mod_source.label().to_uppercase(),
            if self.mod_query.trim().is_empty() {
                "TOP MODS"
            } else {
                "RESULTS"
            }
        );
        let chips_w = 70.0 * 2.0 + 4.0;
        painter.text(
            Pos2::new(rpx + 4.0, head_y),
            Align2::LEFT_CENTER,
            fit_text(&painter, &label, body_med(10.5), rpw - chips_w - 12.0),
            body_med(10.5),
            DIM,
        );
        let mut switch_src: Option<Source> = None;
        for (i, src) in [Source::Modrinth, Source::CurseForge].iter().enumerate() {
            let crect = Rect::from_min_size(
                Pos2::new(rpx + rpw - chips_w + i as f32 * 74.0, head_y - 11.0),
                Vec2::new(70.0, 22.0),
            );
            let cid = Id::new(("mod_src", src.key()));
            let cresp = ui.interact(crect, cid, Sense::click());
            let sel = self.mod_source == *src;
            let chv = ctx.animate_bool_with_time(cid.with("h"), cresp.hovered() && !sel, 0.15);
            let cpr = ctx.animate_bool_with_time(
                cid.with("p"),
                cresp.is_pointer_button_down_on() && !sel,
                0.06,
            );
            if cresp.hovered() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            rect_paint(
                &painter,
                crect,
                7,
                if sel {
                    Color32::WHITE
                } else {
                    wa(0.07 + 0.07 * chv + 0.05 * cpr)
                },
                None,
            );
            painter.text(
                crect.center(),
                Align2::CENTER_CENTER,
                src.label(),
                body_med(10.5),
                if sel { BG } else { lerp_c(SOFT, Color32::WHITE, chv) },
            );
            if cresp.clicked() && !sel {
                switch_src = Some(*src);
            }
        }
        if let Some(src) = switch_src {
            self.mod_source = src;
            self.mod_results.clear();
            self.mod_msg = None;
            self.last_search = None;
            self.search_due = Some(Instant::now());
        }

        // Info line: install messages, searching state or a small hint.
        let info_y = head_y + 20.0;
        let t = ctx.input(|i| i.time) as f32;
        if let Some((msg, is_err)) = self.mod_msg.clone() {
            painter.text(
                Pos2::new(rpx + 4.0, info_y),
                Align2::LEFT_CENTER,
                fit_text(&painter, &msg, body(12.0), rpw - 8.0),
                body(12.0),
                if is_err { ERR } else { SOFT },
            );
        } else if self.mod_searching {
            let dots = ((t * 2.5) as usize % 3) + 1;
            painter.text(
                Pos2::new(rpx + 4.0, info_y),
                Align2::LEFT_CENTER,
                format!("Searching{}", ".".repeat(dots)),
                body(12.0),
                SOFT,
            );
        } else {
            let hint = if self.mod_query.trim().is_empty() {
                format!("Top mods for Fabric {}. Click a mod to open its page.", inst.minecraft)
            } else {
                "Click a mod to open its page in your browser.".to_string()
            };
            painter.text(
                Pos2::new(rpx + 4.0, info_y),
                Align2::LEFT_CENTER,
                fit_text(&painter, &hint, body(11.5), rpw - 8.0),
                body(11.5),
                wa(0.42),
            );
        }

        // Results list.
        let list_top = info_y + 14.0;
        let list_rect = Rect::from_min_max(
            Pos2::new(right_panel.left() + 8.0, list_top),
            Pos2::new(right_panel.right() - 6.0, right_panel.bottom() - 8.0),
        );
        let results = self.mod_results.clone();
        let busy = self.install_rx.is_some();
        let mut do_install: Option<(Source, String, String)> = None;
        {
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(list_rect)
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            egui::ScrollArea::vertical()
                .id_salt(("mod_browser_list", self.mod_results_gen))
                .auto_shrink([false, false])
                .show(&mut child, |ui| {
                    let row_w = ui.available_width();
                    if results.is_empty() {
                        let text = if self.mod_searching {
                            "Loading mods…".to_string()
                        } else if self.mod_msg.is_some() {
                            String::new()
                        } else if self.mod_query.trim().is_empty() {
                            "No top mods to show. Check your internet connection.".to_string()
                        } else {
                            format!("No mods found for Fabric {}.", inst.minecraft)
                        };
                        if !text.is_empty() {
                            ui.add_space(8.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(text).font(body(13.5)).color(DIM),
                                )
                                .wrap(),
                            );
                        }
                        return;
                    }
                    for hit in &results {
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::new(row_w, 88.0), Sense::hover());
                        let card = Rect::from_min_max(
                            rect.min,
                            Pos2::new(rect.right() - 4.0, rect.bottom() - 8.0),
                        );
                        let btn_w = 80.0;
                        let btn_right = card.right() - 8.0;
                        let info_rect = Rect::from_min_max(
                            card.min,
                            Pos2::new(btn_right - btn_w - 6.0, card.bottom()),
                        );
                        let cid = ui.make_persistent_id(("hit", hit.source.key(), hit.project_id.as_str()));
                        let cresp = ui.interact(
                            info_rect,
                            cid,
                            if hit.page_url.is_empty() {
                                Sense::hover()
                            } else {
                                Sense::click()
                            },
                        );
                        let hv = ui
                            .ctx()
                            .animate_bool_with_time(cid.with("h"), cresp.hovered(), 0.15);
                        let pr = ui.ctx().animate_bool_with_time(
                            cid.with("p"),
                            cresp.is_pointer_button_down_on(),
                            0.06,
                        );
                        if cresp.hovered() && !hit.page_url.is_empty() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let p = ui.painter();
                        rect_paint(
                            p,
                            card,
                            12,
                            lerp_c(wa(0.045), wa(0.09), hv.max(pr * 0.7)),
                            Some((1.0, lerp_c(wa(0.07), wa(0.26), hv))),
                        );
                        let irect = Rect::from_min_size(
                            Pos2::new(card.left() + 9.0, card.center().y - 22.0),
                            Vec2::new(44.0, 44.0),
                        );
                        self.paint_mod_icon(p, irect, hit.icon_url.as_deref().unwrap_or(""), &hit.title);
                        let text_x = card.left() + 62.0;
                        let text_w = (info_rect.right() - text_x - 6.0).max(50.0);
                        p.text(
                            Pos2::new(text_x, card.top() + 21.0),
                            Align2::LEFT_CENTER,
                            fit_text(p, &hit.title, body_med(15.0), text_w),
                            body_med(15.0),
                            Color32::WHITE,
                        );
                        let meta = if hit.author.is_empty() {
                            format!("{} downloads", fmt_count(hit.downloads))
                        } else {
                            format!("by {} · {} downloads", hit.author, fmt_count(hit.downloads))
                        };
                        p.text(
                            Pos2::new(text_x, card.top() + 40.0),
                            Align2::LEFT_CENTER,
                            fit_text(p, &meta, body(11.5), text_w),
                            body(11.5),
                            DIM,
                        );
                        p.text(
                            Pos2::new(text_x, card.top() + 60.0),
                            Align2::LEFT_CENTER,
                            fit_text(p, &hit.description, body(12.0), text_w),
                            body(12.0),
                            SOFT,
                        );
                        if cresp.clicked() && !hit.page_url.is_empty() {
                            open_page = Some(hit.page_url.clone());
                        }
                        // Install button.
                        let brect = Rect::from_min_size(
                            Pos2::new(btn_right - btn_w, card.top() + 9.0),
                            Vec2::new(btn_w, 32.0),
                        );
                        let orect = Rect::from_min_size(
                            Pos2::new(btn_right - btn_w, card.top() + 45.0),
                            Vec2::new(btn_w, 26.0),
                        );
                        let builtin = market::is_builtin(hit.source, &hit.project_id);
                        let installed = builtin
                            || inst.mods.iter().any(|m| {
                                m.source == hit.source.key() && m.project_id == hit.project_id
                            });
                        let bid =
                            ui.make_persistent_id(("install", hit.source.key(), hit.project_id.as_str()));
                        let clickable = !installed && !busy;
                        let bresp = ui.interact(
                            brect,
                            bid,
                            if clickable { Sense::click() } else { Sense::hover() },
                        );
                        let bhv = ui
                            .ctx()
                            .animate_bool_with_time(bid.with("h"), bresp.hovered() && clickable, 0.15);
                        let bpr = ui.ctx().animate_bool_with_time(
                            bid.with("p"),
                            bresp.is_pointer_button_down_on() && clickable,
                            0.06,
                        );
                        if bresp.hovered() && clickable {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let (bfill, bstroke, bcol, blabel) = if builtin {
                            (wa(0.03), wa(0.08), wa(0.55), "Built in")
                        } else if installed {
                            (wa(0.07), wa(0.20), SOFT, "Installed")
                        } else if busy {
                            (wa(0.06), wa(0.12), DIM, "Wait…")
                        } else {
                            (
                                lerp_c(
                                    lerp_c(wa(0.10), Color32::WHITE, bhv),
                                    Color32::from_rgb(170, 170, 186),
                                    bpr,
                                ),
                                lerp_c(wa(0.25), Color32::WHITE, bhv),
                                lerp_c(Color32::WHITE, BG, bhv),
                                "Install",
                            )
                        };
                        let p = ui.painter();
                        rect_paint(p, brect, 9, bfill, Some((1.0, bstroke)));
                        p.text(
                            brect.center(),
                            Align2::CENTER_CENTER,
                            blabel,
                            body_med(12.0),
                            bcol,
                        );
                        if bresp.clicked() && clickable {
                            do_install = Some((
                                hit.source,
                                hit.project_id.clone(),
                                hit.title.clone(),
                            ));
                        }
                        // Open page button.
                        if !hit.page_url.is_empty() {
                            let oid = ui.make_persistent_id((
                                "hit_open",
                                hit.source.key(),
                                hit.project_id.as_str(),
                            ));
                            let oresp = ui.interact(orect, oid, Sense::click());
                            let ohv = ui
                                .ctx()
                                .animate_bool_with_time(oid.with("h"), oresp.hovered(), 0.15);
                            let opr = ui.ctx().animate_bool_with_time(
                                oid.with("p"),
                                oresp.is_pointer_button_down_on(),
                                0.06,
                            );
                            if oresp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            let p = ui.painter();
                            rect_paint(
                                p,
                                orect,
                                8,
                                lerp_c(lerp_c(wa(0.04), wa(0.18), ohv), wa(0.26), opr),
                                Some((1.0, lerp_c(wa(0.12), wa(0.38), ohv))),
                            );
                            paint_ext_icon(
                                p,
                                Pos2::new(orect.left() + 15.0, orect.center().y),
                                lerp_c(SOFT, Color32::WHITE, ohv),
                            );
                            p.text(
                                Pos2::new(orect.left() + 26.0, orect.center().y),
                                Align2::LEFT_CENTER,
                                "Page",
                                body_med(11.0),
                                lerp_c(SOFT, Color32::WHITE, ohv),
                            );
                            if oresp.clicked() {
                                open_page = Some(hit.page_url.clone());
                            }
                        }
                    }
                });
        }
        if let Some((source, pid, title)) = do_install {
            self.start_install(&inst_id, source, pid, title);
        }
        if let Some(url) = open_page {
            launch::open_url(&url);
        }
    }
}

/// A button with the version on it that opens the list of all versions. Returns the one that was picked.
fn version_picker(ctx: &egui::Context, ui: &Ui, rect: Rect, now: &str, on: bool) -> Option<&'static str> {
    let id = Id::new("inst_minecraft");
    let resp = ui.interact(rect, id, if on { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, on, format!("Minecraft {now}")));
    let mut open = on && ctx.data(|d| d.get_temp(id).unwrap_or(false));
    let h = ctx.animate_bool_with_time(id.with("h"), on && (resp.hovered() || open), 0.15);
    let t = ctx.animate_bool_with_time(id.with("o"), open, 0.14);
    if on && resp.hovered() {
        ctx.set_cursor_icon(CursorIcon::PointingHand);
    }
    let color = if on { lerp_c(SOFT, Color32::WHITE, h) } else { wa(0.35) };
    rect_paint(ui.painter(), rect, 10, wa(0.07 + 0.07 * h), None);
    ui.painter().text(Pos2::new(rect.left() + 12.0, rect.center().y), Align2::LEFT_CENTER, now, body_med(13.0), color);
    let tip = Pos2::new(rect.right() - 15.0, rect.center().y + 2.0 - 4.0 * t);
    let arm = 4.0 - 8.0 * t;
    ui.painter().line(vec![tip + Vec2::new(-4.0, -arm), tip, tip + Vec2::new(4.0, -arm)], Stroke::new(1.5, color));

    let mut picked = None;
    if t > 0.001 {
        let row = 30.0;
        let list = Rect::from_min_size(Pos2::new(rect.left(), rect.bottom() + 6.0 - 6.0 * (1.0 - t)), Vec2::new(rect.width(), row * launch::GAMES.len() as f32 + 8.0));
        egui::Area::new(id.with("list")).order(egui::Order::Foreground).fixed_pos(list.min).show(ctx, |ui| {
            ui.set_opacity(t);
            ui.allocate_rect(list, Sense::click());
            rect_paint(ui.painter(), list, 12, Color32::from_rgb(20, 20, 24), Some((1.0, wa(0.14))));
            for (i, (version, _)) in launch::GAMES.iter().enumerate() {
                let r = Rect::from_min_size(list.min + Vec2::new(4.0, 4.0 + row * i as f32), Vec2::new(list.width() - 8.0, row));
                let rid = id.with(*version);
                let rr = ui.interact(r, rid, if open { Sense::click() } else { Sense::hover() });
                rr.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, *version == now, *version));
                let selected = *version == now;
                let rh = ctx.animate_bool_with_time(rid.with("h"), rr.hovered() && !selected, 0.12);
                if rr.hovered() {
                    ctx.set_cursor_icon(CursorIcon::PointingHand);
                }
                rect_paint(ui.painter(), r, 9, if selected { Color32::WHITE } else { wa(0.09 * rh) }, None);
                ui.painter().text(Pos2::new(r.left() + 8.0, r.center().y), Align2::LEFT_CENTER, *version, body_med(13.0), if selected { BG } else { lerp_c(SOFT, Color32::WHITE, rh) });
                if rr.clicked() {
                    open = false;
                    picked = (!selected).then_some(*version);
                }
            }
        });
        let away = ctx.input(|i| i.key_pressed(egui::Key::Escape) || (i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !list.contains(p) && !rect.contains(p))));
        open &= !away;
    }
    if resp.clicked() {
        open = !open;
    }
    ctx.data_mut(|d| d.insert_temp(id, open));
    picked
}
