//! The Screenshots page: the pictures of every instance, newest first.

use crate::*;
use std::path::PathBuf;

const THUMB: u32 = 420;

#[derive(Clone)]
struct Picture {
    file: PathBuf,
    instance: String,
    taken: std::time::SystemTime,
}

pub struct Pictures {
    list: Vec<Picture>,
    read: Option<Instant>,
    tex: HashMap<PathBuf, Option<egui::TextureHandle>>,
    pending: HashSet<PathBuf>,
    tx: Sender<(PathBuf, Option<egui::ColorImage>)>,
    rx: Receiver<(PathBuf, Option<egui::ColorImage>)>,
}

impl Default for Pictures {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Pictures { list: Vec::new(), read: None, tex: HashMap::new(), pending: HashSet::new(), tx, rx }
    }
}

fn find(paths: &launch::Paths, instances: &[Instance]) -> Vec<Picture> {
    let mut out: Vec<Picture> = Vec::new();
    for i in instances {
        for e in fs::read_dir(paths.game_dir(i).join("screenshots")).into_iter().flatten().flatten() {
            let file = e.path();
            if file.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")) {
                if let Ok(taken) = e.metadata().and_then(|m| m.modified()) {
                    out.push(Picture { file, instance: i.name.clone(), taken });
                }
            }
        }
    }
    out.sort_by_key(|p| std::cmp::Reverse(p.taken));
    out
}

fn small(file: &std::path::Path) -> Option<egui::ColorImage> {
    let img = image::open(file).ok()?.thumbnail(THUMB, THUMB).to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
}

impl NyxApp {
    pub fn draw_pictures(&mut self, ctx: &egui::Context, ui: &mut Ui, full: Rect, cl: f32, cr: f32, cw: f32, h: f32) {
        let paths = launch::Paths::new();
        let pics = &mut self.pictures;
        if pics.read.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            pics.list = find(&paths, &self.settings.instances);
            pics.read = Some(Instant::now());
        }
        while let Ok((file, img)) = pics.rx.try_recv() {
            pics.pending.remove(&file);
            let tex = img.map(|i| ctx.load_texture(file.to_string_lossy(), i, egui::TextureOptions::LINEAR));
            pics.tex.insert(file, tex);
        }
        // About 100 MB at most.
        if pics.tex.len() > 250 {
            pics.tex.clear();
        }

        let top = full.top();
        let p = ui.painter().clone();
        p.text(Pos2::new(cl, top + 122.0), Align2::LEFT_CENTER, "Screenshots", disp_semi(40.0), Color32::WHITE);
        let n = pics.list.len();
        let sub = match n {
            0 => "Press F2 in the game to take one.".to_string(),
            1 => "1 picture. Click it to open it.".to_string(),
            _ => format!("{n} pictures from all your instances. Click one to open it."),
        };
        p.text(Pos2::new(cl, top + 160.0), Align2::LEFT_CENTER, sub, body(16.0), DIM);
        let open = Rect::from_min_size(Pos2::new(cr - 116.0, top + 106.0), Vec2::new(116.0, 38.0));
        if ghost_button(ctx, ui, open, Id::new("shots_folder"), "Open folder", 14.0, true) {
            // Where the newest one is.
            let newest = self.pictures.list.first().and_then(|p| p.file.parent().map(|d| d.to_path_buf()));
            let own = self.settings.instance().map(|i| paths.game_dir(i).join("screenshots"));
            if let Some(dir) = newest.or(own) {
                launch::open_folder(&dir);
            }
        }

        let panel = Rect::from_min_size(Pos2::new(cl, top + 198.0), Vec2::new(cw, (h - 198.0 - 40.0).max(140.0)));
        rect_paint(&p, panel, 16, wa(0.03), Some((1.0, wa(0.07))));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(panel.shrink(12.0)).layout(egui::Layout::top_down(egui::Align::LEFT)));
        let gap = 12.0;
        let wide = child.available_width() - 6.0;
        let cols = ((wide + gap) / 232.0).floor().max(1.0);
        let w = (wide - gap * (cols - 1.0)) / cols;
        let (pic_h, row_h) = ((w * 9.0 / 16.0).floor(), (w * 9.0 / 16.0).floor() + 34.0);
        let cols = cols as usize;
        let pics = &mut self.pictures;
        egui::ScrollArea::vertical().id_salt("shots").auto_shrink([false, false]).show_rows(&mut child, row_h, n.div_ceil(cols), |ui, rows| {
            for row in rows {
                let (line, _) = ui.allocate_exact_size(Vec2::new(wide, row_h), Sense::hover());
                for c in 0..cols {
                    let Some(shot) = pics.list.get(row * cols + c) else { break };
                    let rect = Rect::from_min_size(line.min + Vec2::new(c as f32 * (w + gap), 0.0), Vec2::new(w, pic_h));
                    let id = ui.make_persistent_id(("shot", &shot.file));
                    let resp = ui.interact(rect, id, Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Open screenshot"));
                    let hv = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.15);
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    rect_paint(ui.painter(), rect, 10, wa(0.05), None);
                    match pics.tex.get(&shot.file) {
                        Some(Some(t)) => {
                            egui::Image::new((t.id(), t.size_vec2())).uv(cover_uv(t.size(), rect)).corner_radius(rr(10)).paint_at(ui, rect);
                        }
                        Some(None) => {
                            ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Can't be read", body(12.0), DIM);
                        }
                        // Only a few at once, so what is in view comes first.
                        None if pics.pending.len() < 4 && pics.pending.insert(shot.file.clone()) => {
                            let (tx, file, ctx) = (pics.tx.clone(), shot.file.clone(), ui.ctx().clone());
                            thread::spawn(move || {
                                let img = small(&file);
                                let _ = tx.send((file, img));
                                ctx.request_repaint();
                            });
                        }
                        None => {}
                    }
                    rect_paint(ui.painter(), rect, 10, wa(0.06 * hv), Some((1.0, lerp_c(wa(0.10), Color32::from_white_alpha(200), hv))));
                    let when: chrono::DateTime<chrono::Local> = shot.taken.into();
                    let text = format!("{} · {} {}, {:02}:{:02}", shot.instance, when.day(), month_name(when.month()), when.hour(), when.minute());
                    ui.painter().text(Pos2::new(rect.left() + 2.0, rect.bottom() + 12.0), Align2::LEFT_CENTER, fit_text(ui.painter(), &text, body(11.5), w - 4.0), body(11.5), DIM);
                    if resp.clicked() {
                        launch::open_folder(&shot.file);
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_from_every_instance() {
        let root = std::env::temp_dir().join(format!("nyx-shots-test-{}", std::process::id()));
        let paths = launch::Paths::at(&root);
        let mut a = launch::load_settings().instances.remove(0);
        a.legacy = false;
        let mut b = a.clone();
        (a.id, a.name, b.id, b.name) = ("a".into(), "A".into(), "b".into(), "B".into());
        for (i, f, day) in [(&a, "1.png", 1), (&b, "2.PNG", 3), (&a, "3.png", 2), (&a, "note.txt", 4)] {
            let dir = paths.game_dir(i).join("screenshots");
            fs::create_dir_all(&dir).unwrap();
            image::RgbImage::new(1600, 900).save_with_format(dir.join(f), image::ImageFormat::Png).unwrap();
            let t = std::time::UNIX_EPOCH + Duration::from_secs(day * 86400);
            fs::File::options().write(true).open(dir.join(f)).unwrap().set_modified(t).unwrap();
        }
        let found = find(&paths, &[a, b]);
        assert_eq!(found.iter().map(|p| p.instance.as_str()).collect::<Vec<_>>(), ["B", "A", "A"]);
        assert_eq!(small(&found[0].file).unwrap().size, [420, 236]);
        fs::write(&found[0].file, "broken").unwrap();
        assert!(small(&found[0].file).is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
