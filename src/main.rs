#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(float_literal_f32_fallback)]

mod auth;
mod client;
mod crash;
mod icon_shape;
mod install;
mod instance_ui;
mod launch;
mod market;
mod pictures;
mod servers;
mod share;
mod update;
mod worlds;
mod worlds_ui;

use chrono::{Datelike, Timelike};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId,
    Id, Margin, Painter, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2, ViewportCommand,
};
use launch::{Account, Event, Instance, JavaInfo, Settings};
use market::{ModHit, Source};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const BG: Color32 = Color32::from_rgb(6, 6, 8);
const PANEL: Color32 = Color32::from_rgb(14, 14, 17);
const LINE: Color32 = Color32::from_rgb(38, 38, 43);
const DIM: Color32 = Color32::from_rgb(163, 163, 171);
const SOFT: Color32 = Color32::from_rgb(212, 212, 218);
const ERR: Color32 = Color32::from_rgb(255, 128, 128);

const SIDEBAR_W: f32 = 264.0;
const CONTENT_LEFT: f32 = 300.0;
const CONTENT_RIGHT_MARGIN: f32 = 44.0;
const TOP_BAR_H: f32 = 46.0;

const FONT_BODY: &[u8] = include_bytes!("../assets/Inter-Regular.ttf");
const FONT_BODY_MED: &[u8] = include_bytes!("../assets/Inter-Medium.ttf");
const FONT_DISPLAY: &[u8] = include_bytes!("../assets/InterDisplay-Regular.ttf");
const FONT_DISPLAY_MED: &[u8] = include_bytes!("../assets/InterDisplay-Medium.ttf");
const FONT_DISPLAY_SEMI: &[u8] = include_bytes!("../assets/InterDisplay-SemiBold.ttf");
const FONT_DISPLAY_BOLD: &[u8] = include_bytes!("../assets/InterDisplay-Bold.ttf");

const SKY_BYTES: [(&str, &[u8]); 8] = [
    ("star-river", include_bytes!("../assets/skies/sky-star-river.jpg")),
    ("black-hole", include_bytes!("../assets/skies/sky-black-hole.jpg")),
    ("eclipse", include_bytes!("../assets/skies/sky-eclipse.jpg")),
    ("ringed-world", include_bytes!("../assets/skies/sky-ringed-world.jpg")),
    ("moonlit-clouds", include_bytes!("../assets/skies/sky-moonlit-clouds.jpg")),
    ("silver-aurora", include_bytes!("../assets/skies/sky-silver-aurora.jpg")),
    ("liquid", include_bytes!("../assets/skies/sky-liquid.jpg")),
    ("contours", include_bytes!("../assets/skies/sky-contours.jpg")),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Play,
    Instances,
    Screenshots,
    Accounts,
    Settings,
    Logs,
}

enum LoginEvent {
    Code { user_code: String, url: String },
    Done(Box<Account>),
    Error(String),
}

struct Dust {
    x: f32,
    y: f32,
    r: f32,
    a: f32,
    v: f32,
}

struct NyxApp {
    ctx: egui::Context,
    settings: Settings,
    tab: Tab,
    textures: HashMap<&'static str, egui::TextureHandle>,
    dust: Vec<Dust>,
    last_frame: Instant,
    lock_started: bool,
    lock_progress: f32,
    lock_done: bool,
    java: Option<JavaInfo>,
    java_checked: bool,
    java_tx: Sender<(u64, Option<JavaInfo>)>,
    java_rx: Receiver<(u64, Option<JavaInfo>)>,
    java_gen: u64,
    // Launch job
    job_rx: Option<Receiver<Event>>,
    busy: bool,
    running: bool,
    status: String,
    frac: f32,
    log: Vec<String>,
    error: Option<String>,
    // Mod browser (shown inside an instance page)
    mod_source: Source,
    mod_query: String,
    mod_results: Vec<ModHit>,
    mod_searching: bool,
    mod_search_gen: u64,
    mod_tx: Sender<(u64, Result<Vec<ModHit>, String>)>,
    mod_rx: Receiver<(u64, Result<Vec<ModHit>, String>)>,
    search_due: Option<Instant>,
    last_search: Option<(Source, String, String)>,
    install_rx: Option<Receiver<ModStep>>,
    installing_title: String,
    install_target: String,
    mod_msg: Option<(String, bool)>,
    mod_results_gen: u64,
    icon_tx: Sender<(String, Result<Vec<u8>, String>)>,
    icon_rx: Receiver<(String, Result<Vec<u8>, String>)>,
    icon_tex: HashMap<String, Option<egui::TextureHandle>>,
    icon_pending: HashSet<String>,
    icon_fails: HashMap<String, u8>,
    // Player skins (avatar heads)
    skin_tx: Sender<(String, String)>,
    skin_rx: Receiver<(String, String)>,
    skin_inflight: HashSet<String>,
    skin_checked: HashSet<String>,
    skin_retry_at: HashMap<String, Instant>,
    // Accounts page
    login_rx: Option<Receiver<LoginEvent>>,
    login_cancel: Arc<AtomicBool>,
    login_code: Option<(String, String)>,
    login_copied_at: Option<Instant>,
    login_msg: String,
    login_busy: bool,
    // Instances page
    delete_confirm: Option<(String, Instant)>,
    running_instance: String,
    inst_name_buf: String,
    inst_name_editing: String,
    open_instance: Option<String>,
    tab_anim: f32,
    updates: update::Updates,
    crash: Option<crash::Crash>,
    /// A message about something the player just did, which a list that loads must not wipe away.
    note_until: Option<Instant>,
    worlds: worlds_ui::WorldsPage,
    pictures: pictures::Pictures,
    /// The servers on the Play page, of which instance and when they were read.
    quick: (String, Option<Instant>, Vec<servers::Server>),
    shared_at: Option<Instant>,
    /// The field for a code of a shared instance, while it is open.
    share_text: Option<String>,
}

/// From the thread that installs or updates mods.
enum ModStep {
    Say(String),
    End(Result<market::InstallOutcome, String>),
}

// ---------- Small helpers ----------

/// A quiet button that turns white under the mouse. `on` false: only shown.
fn ghost_button(ctx: &egui::Context, ui: &Ui, rect: Rect, id: Id, label: &str, size: f32, on: bool) -> bool {
    let resp = ui.interact(rect, id, if on { Sense::click() } else { Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, on, label));
    let h = ctx.animate_bool_with_time(id.with("h"), on && resp.hovered(), 0.15);
    let p = ctx.animate_bool_with_time(id.with("p"), on && resp.is_pointer_button_down_on(), 0.06);
    if on && resp.hovered() {
        ctx.set_cursor_icon(CursorIcon::PointingHand);
    }
    let radius = (rect.height() * 0.31) as u8;
    let fill = lerp_c(lerp_c(wa(0.05), Color32::WHITE, h), Color32::from_rgb(170, 170, 186), p);
    rect_paint(ui.painter(), rect, radius, fill, Some((1.0, lerp_c(wa(0.16), Color32::WHITE, h))));
    let color = if on { lerp_c(Color32::WHITE, BG, h) } else { wa(0.35) };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, body_med(size), color);
    resp.clicked() && on
}

fn body(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("body".into()))
}
fn body_med(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bodymed".into()))
}
fn disp(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}
fn disp_semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("dispsemi".into()))
}
fn disp_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("dispbold".into()))
}

fn wa(a: f32) -> Color32 {
    // egui's own from_white_alpha works in linear light, which turns 4% white into a thick grey.
    let v = (a * 255.0 * 1.6).clamp(0.0, 255.0) as u8;
    Color32::from_rgba_premultiplied(v, v, v, v)
}
fn lerp_c(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgba_premultiplied(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
        (a.a() as f32 + (b.a() as f32 - a.a() as f32) * t) as u8,
    )
}
fn with_alpha(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}

fn rr(radius: u8) -> CornerRadius {
    CornerRadius::same(radius)
}

fn rect_paint(p: &Painter, rect: Rect, radius: u8, fill: Color32, stroke: Option<(f32, Color32)>) {
    if fill.a() > 0 {
        p.rect_filled(rect, rr(radius), fill);
    }
    if let Some((w, c)) = stroke {
        p.rect_stroke(rect, rr(radius), Stroke::new(w, c), egui::StrokeKind::Inside);
    }
}

fn gradient_rect(p: &Painter, rect: Rect, tl: Color32, tr: Color32, bl: Color32, br: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), tl);
    mesh.colored_vertex(rect.right_top(), tr);
    mesh.colored_vertex(rect.left_bottom(), bl);
    mesh.colored_vertex(rect.right_bottom(), br);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    p.add(egui::Shape::mesh(mesh));
}

fn paint_lock_icon(p: &Painter, center: Pos2, s: f32, color: Color32) {
    let body_rect = Rect::from_min_max(
        Pos2::new(center.x - 6.0 * s, center.y),
        Pos2::new(center.x + 6.0 * s, center.y + 9.0 * s),
    );
    p.rect_stroke(
        body_rect,
        rr(2),
        Stroke::new(1.6 * s, color),
        egui::StrokeKind::Inside,
    );
    let r = 4.2 * s;
    let mut prev = Pos2::new(center.x - r, center.y);
    for i in 1..=10 {
        let a = std::f32::consts::PI + std::f32::consts::PI * i as f32 / 10.0;
        let cur = Pos2::new(center.x + r * a.cos(), center.y + r * a.sin());
        p.line_segment([prev, cur], Stroke::new(1.6 * s, color));
        prev = cur;
    }
}

fn paint_arrow(p: &Painter, center: Pos2, len: f32, color: Color32) {
    let w = 2.4;
    let l = center.x - len * 0.5;
    let r = center.x + len * 0.5;
    p.line_segment([Pos2::new(l, center.y), Pos2::new(r, center.y)], Stroke::new(w, color));
    let head = len * 0.36;
    p.line_segment(
        [Pos2::new(r - head, center.y - head), Pos2::new(r, center.y)],
        Stroke::new(w, color),
    );
    p.line_segment(
        [Pos2::new(r - head, center.y + head), Pos2::new(r, center.y)],
        Stroke::new(w, color),
    );
}

fn paint_arrow_left(p: &Painter, center: Pos2, len: f32, color: Color32) {
    let w = 1.9;
    let l = center.x - len * 0.5;
    let r = center.x + len * 0.5;
    p.line_segment([Pos2::new(l, center.y), Pos2::new(r, center.y)], Stroke::new(w, color));
    let head = len * 0.42;
    p.line_segment(
        [Pos2::new(l + head, center.y - head), Pos2::new(l, center.y)],
        Stroke::new(w, color),
    );
    p.line_segment(
        [Pos2::new(l + head, center.y + head), Pos2::new(l, center.y)],
        Stroke::new(w, color),
    );
}

/// A small "open in browser" mark: a box with an arrow leaving the top-right corner.
fn paint_ext_icon(p: &Painter, center: Pos2, color: Color32) {
    let w = Stroke::new(1.5, color);
    let l = center.x - 4.5;
    let r = center.x + 4.5;
    let t = center.y - 4.5;
    let b = center.y + 4.5;
    // Box with an open top-right corner.
    p.line_segment([Pos2::new(l + 3.0, t), Pos2::new(l, t)], w);
    p.line_segment([Pos2::new(l, t), Pos2::new(l, b)], w);
    p.line_segment([Pos2::new(l, b), Pos2::new(r, b)], w);
    p.line_segment([Pos2::new(r, b), Pos2::new(r, b - 3.0)], w);
    // Arrow leaving the top-right corner.
    let ax = center.x + 4.8;
    let ay = center.y - 4.8;
    p.line_segment([Pos2::new(ax - 5.2, ay + 5.2), Pos2::new(ax, ay)], Stroke::new(1.7, color));
    p.line_segment([Pos2::new(ax - 3.8, ay), Pos2::new(ax, ay)], Stroke::new(1.7, color));
    p.line_segment([Pos2::new(ax, ay), Pos2::new(ax, ay + 3.8)], Stroke::new(1.7, color));
}

fn head_color_image(img: &image::DynamicImage) -> Option<egui::ColorImage> {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w < 16 || h < 16 {
        return None;
    }
    // The face is the 8x8 area at (8,8) of a 64x64 skin (scaled up on HD skins).
    // The hat layer sits at (40,8) and is drawn over the face when it has pixels.
    let scale = (w / 64).max(1);
    let face0 = 8 * scale;
    let hat0 = 40 * scale;
    let hat_ok = w >= hat0 + face0 && h >= face0 + face0;
    let mut face = [[0u8; 4]; 64];
    for y in 0..8u32 {
        for x in 0..8u32 {
            let base = rgba
                .get_pixel(face0 + x * scale, face0 + y * scale)
                .0;
            let mut px = base;
            if hat_ok {
                let hat = rgba
                    .get_pixel(hat0 + x * scale, face0 + y * scale)
                    .0;
                let ha = hat[3] as f32 / 255.0;
                if ha > 0.0 {
                    let ba = px[3] as f32 / 255.0;
                    let oa = ha + ba * (1.0 - ha);
                    if oa > 0.0 {
                        for c in 0..3 {
                            let v = (hat[c] as f32 * ha + px[c] as f32 * ba * (1.0 - ha)) / oa;
                            px[c] = v.round().clamp(0.0, 255.0) as u8;
                        }
                        px[3] = (oa * 255.0).round() as u8;
                    }
                }
            }
            face[(y * 8 + x) as usize] = px;
        }
    }
    // Blow the face up to 64x64 with a round alpha mask for a round avatar.
    let mut out = vec![0u8; 64 * 64 * 4];
    for oy in 0..64usize {
        for ox in 0..64usize {
            let src = face[(oy / 8) * 8 + (ox / 8)];
            let dx = ox as f32 + 0.5 - 32.0;
            let dy = oy as f32 + 0.5 - 32.0;
            let mask = (32.0 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            let i = (oy * 64 + ox) * 4;
            out[i] = src[0];
            out[i + 1] = src[1];
            out[i + 2] = src[2];
            out[i + 3] = (src[3] as f32 * mask).round() as u8;
        }
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([64, 64], &out))
}

fn cover_uv(tsize: [usize; 2], rect: Rect) -> Rect {
    let ta = tsize[0] as f32 / tsize[1] as f32;
    let ra = rect.width() / rect.height().max(1.0);
    if ra > ta {
        let vh = ta / ra;
        Rect::from_min_max(
            Pos2::new(0.0, (1.0 - vh) / 2.0),
            Pos2::new(1.0, (1.0 + vh) / 2.0),
        )
    } else {
        let uw = ra / ta;
        Rect::from_min_max(
            Pos2::new((1.0 - uw) / 2.0, 0.0),
            Pos2::new((1.0 + uw) / 2.0, 1.0),
        )
    }
}

fn fit_text(p: &Painter, text: &str, font: FontId, max_w: f32) -> String {
    let width = |t: &str| {
        p.layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE)
            .size()
            .x
    };
    if width(text) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    // Binary search for the longest prefix that fits together with the ellipsis.
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let mut t: String = chars[..mid].iter().collect();
        t.push('…');
        if width(&t) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut s: String = chars[..lo].iter().collect();
    s.push('…');
    s
}

fn wrap_lines(p: &Painter, text: &str, font: FontId, max_w: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let trial = if cur.is_empty() {
            word.to_string()
        } else {
            format!("{cur} {word}")
        };
        if cur.is_empty()
            || p.layout_no_wrap(trial.clone(), font.clone(), Color32::WHITE)
                .size()
                .x
                <= max_w
        {
            cur = trial;
        } else {
            lines.push(cur);
            cur = word.to_string();
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

fn fmt_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}

fn make_icon() -> egui::IconData {
    let n = 32usize;
    let mut rgba = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            if !icon_shape::inside_bg(fx, fy) {
                continue;
            }
            let c = if icon_shape::inside_glyph(fx, fy) {
                [255u8, 255, 255, 255]
            } else {
                [6u8, 6, 8, 255]
            };
            let idx = (y * n + x) * 4;
            rgba[idx..idx + 4].copy_from_slice(&c);
        }
    }
    egui::IconData {
        rgba,
        width: n as u32,
        height: n as u32,
    }
}

impl NyxApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;

        let mut fonts = FontDefinitions::default();
        let mut add = |name: &str, bytes: &'static [u8]| {
            fonts
                .font_data
                .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
        };
        add("body", FONT_BODY);
        add("bodymed", FONT_BODY_MED);
        add("display", FONT_DISPLAY);
        add("dispmed", FONT_DISPLAY_MED);
        add("dispsemi", FONT_DISPLAY_SEMI);
        add("dispbold", FONT_DISPLAY_BOLD);
        for (family, font) in [
            ("body", "body"),
            ("bodymed", "bodymed"),
            ("display", "display"),
            ("dispmed", "dispmed"),
            ("dispsemi", "dispsemi"),
            ("dispbold", "dispbold"),
        ] {
            fonts
                .families
                .insert(FontFamily::Name(family.into()), vec![font.to_owned().into()]);
        }
        if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
            list.insert(0, "body".into());
        }
        ctx.set_fonts(fonts);

        let mut style = (*ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.panel_fill = BG;
        style.visuals.window_fill = PANEL;
        style.visuals.override_text_color = Some(Color32::WHITE);
        style.visuals.selection.bg_fill = wa(0.28);
        style.visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        style.visuals.text_cursor.stroke = Stroke::new(1.6, Color32::WHITE);
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        ctx.set_style(style);

        let settings = launch::load_settings();

        let mut seed: u32 = 0x5EED_1234;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / 16_777_216.0
        };
        let dust = (0..120)
            .map(|_| Dust {
                x: rnd(),
                y: rnd(),
                r: 0.4 + rnd() * 0.9,
                a: 0.1 + rnd() * 0.4,
                v: 0.2 + rnd(),
            })
            .collect();

        let (java_tx, java_rx) = mpsc::channel();
        let (mod_tx, mod_rx) = mpsc::channel();
        let (icon_tx, icon_rx) = mpsc::channel();
        let (skin_tx, skin_rx) = mpsc::channel();

        let mut app = NyxApp {
            ctx: cc.egui_ctx.clone(),
            settings,
            tab: Tab::Play,
            textures: HashMap::new(),
            dust,
            last_frame: Instant::now(),
            lock_started: false,
            lock_progress: 0.0,
            lock_done: false,
            java: None,
            java_checked: false,
            java_tx,
            java_rx,
            java_gen: 0,
            job_rx: None,
            busy: false,
            running: false,
            status: String::new(),
            frac: 0.0,
            log: Vec::new(),
            error: None,
            mod_source: Source::Modrinth,
            mod_query: String::new(),
            mod_results: Vec::new(),
            mod_searching: false,
            mod_search_gen: 0,
            mod_tx,
            mod_rx,
            search_due: None,
            last_search: None,
            install_rx: None,
            installing_title: String::new(),
            install_target: String::new(),
            mod_msg: None,
            mod_results_gen: 0,
            icon_tx,
            icon_rx,
            icon_tex: HashMap::new(),
            icon_pending: HashSet::new(),
            icon_fails: HashMap::new(),
            skin_tx,
            skin_rx,
            skin_inflight: HashSet::new(),
            skin_checked: HashSet::new(),
            skin_retry_at: HashMap::new(),
            login_rx: None,
            login_cancel: Arc::new(AtomicBool::new(false)),
            login_code: None,
            login_copied_at: None,
            login_msg: String::new(),
            login_busy: false,
            delete_confirm: None,
            running_instance: String::new(),
            inst_name_buf: String::new(),
            inst_name_editing: String::new(),
            open_instance: None,
            tab_anim: 1.0,
            updates: update::Updates::default(),
            crash: None,
            note_until: None,
            worlds: Default::default(),
            pictures: Default::default(),
            quick: Default::default(),
            shared_at: None,
            share_text: None,
        };
        app.spawn_java_lookup();
        app
    }

    fn spawn_java_lookup(&mut self) {
        self.java_gen += 1;
        let gen = self.java_gen;
        let tx = self.java_tx.clone();
        let pref = self.settings.java_path.clone();
        self.java_checked = false;
        thread::spawn(move || {
            let _ = tx.send((gen, launch::find_java(&pref)));
        });
    }

    fn poll_java(&mut self) {
        while let Ok((g, res)) = self.java_rx.try_recv() {
            if g == self.java_gen {
                self.java = res;
                self.java_checked = true;
            }
        }
    }

    fn poll_events(&mut self) {
        let mut end_job = false;
        let mut look = false;
        if let Some(rx) = &self.job_rx {
            loop {
                match rx.try_recv() {
                    Ok(Event::Status { text, frac }) => {
                        self.status = text;
                        if let Some(f) = frac {
                            self.frac = f;
                        }
                    }
                    Ok(Event::Log(line)) => {
                        self.log.push(line);
                        if self.log.len() > 800 {
                            let cut = self.log.len() - 600;
                            self.log.drain(0..cut);
                        }
                    }
                    Ok(Event::Prepared(_)) => {}
                    Ok(Event::AccountUpdated(acc)) => {
                        if let Some(a) = self.settings.account_mut(&acc.uuid) {
                            *a = acc;
                            launch::save_settings(&self.settings);
                        }
                    }
                    Ok(Event::Tuned(mods, complete)) => {
                        let id = self.running_instance.clone();
                        if let Some(i) = self.settings.instance_mut(&id) {
                            i.mods.extend(mods);
                            i.tuned = complete;
                        }
                        launch::save_settings(&self.settings);
                    }
                    Ok(Event::Launched) => {
                        self.running = true;
                        self.frac = 1.0;
                        look = true;
                    }
                    Ok(Event::Exited(code, crash)) => {
                        self.crash = crash;
                        launch::take_game_accounts(&mut self.settings);
                        self.running = false;
                        self.busy = false;
                        self.running_instance.clear();
                        self.frac = 0.0;
                        self.status = format!(
                            "Minecraft closed (exit code {}).",
                            code.map(|c| c.to_string())
                                .unwrap_or_else(|| "?".to_string())
                        );
                        end_job = true;
                        break;
                    }
                    Ok(Event::Failed(e)) => {
                        self.running = false;
                        self.busy = false;
                        self.running_instance.clear();
                        self.frac = 0.0;
                        self.error = Some(e.clone());
                        self.status = e;
                        end_job = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        if self.busy && !self.running {
                            self.busy = false;
                        }
                        end_job = true;
                        break;
                    }
                }
            }
        }
        if end_job {
            self.job_rx = None;
        }
        if look && self.java.is_none() {
            self.spawn_java_lookup();
        }
    }

    fn poll_mods(&mut self) {
        // Search answers. Answers from older searches are ignored.
        while let Ok((gen, res)) = self.mod_rx.try_recv() {
            if gen != self.mod_search_gen {
                continue;
            }
            self.mod_searching = false;
            // A new result set gets its own scroll position (starts at the top).
            self.mod_results_gen = gen;
            match res {
                Ok(hits) => {
                    self.mod_results = hits;
                    if self.mod_results.is_empty() {
                        self.mod_msg = Some((format!("No mods found for Fabric {}.", self.open_minecraft()), false));
                    } else if self.note_until.is_none_or(|t| t < Instant::now()) {
                        self.mod_msg = None;
                    }
                }
                Err(e) => {
                    // Do not leave the old query's cards under the new query.
                    self.mod_results.clear();
                    self.mod_msg = Some((e, true));
                }
            }
        }

        // Install answers.
        let mut install_done: Option<Result<market::InstallOutcome, String>> = None;
        let mut end_install = false;
        if let Some(rx) = &self.install_rx {
            loop {
                match rx.try_recv() {
                    Ok(ModStep::Say(text)) => self.mod_msg = Some((text, false)),
                    Ok(ModStep::End(res)) => {
                        install_done = Some(res);
                        end_install = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        end_install = true;
                        break;
                    }
                }
            }
        }
        if end_install {
            self.install_rx = None;
        }
        if let Some(res) = install_done {
            let title = self.installing_title.clone();
            match res {
                Ok(outcome) => {
                    let target = self.install_target.clone();
                    let paths = launch::Paths::new();
                    let mut added = 0usize;
                    let new_mods = outcome.mods;
                    if let Some(inst) = self.settings.instance_mut(&target) {
                        let mods_dir = paths.mods_dir(inst);
                        for m in new_mods {
                            if let Some(pos) = inst.mods.iter().position(|o| {
                                o.source == m.source && o.project_id == m.project_id
                            }) {
                                let old = inst.mods.remove(pos);
                                if old.filename != m.filename {
                                    let _ = fs::remove_file(mods_dir.join(&old.filename));
                                }
                            }
                            inst.mods.push(m);
                            added += 1;
                        }
                        if let Some((minecraft, off)) = outcome.moved {
                            inst.minecraft = minecraft;
                            for m in inst.mods.iter_mut().filter(|m| off.contains(&m.filename)) {
                                m.filename.push_str(".disabled");
                            }
                        }
                    }
                    launch::save_settings(&self.settings);
                    let extra = added.saturating_sub(1);
                    let mut text = if extra > 0 {
                        format!("Installed {title} and {extra} required dependenc{}.", if extra == 1 { "y" } else { "ies" })
                    } else {
                        format!("Installed {title}.")
                    };
                    if let Some(t) = outcome.text {
                        text = t;
                    }
                    if let Some(w) = outcome.warnings.first() {
                        text.push_str(&format!(" Note: {w}."));
                    }
                    self.mod_msg = Some((text, !outcome.warnings.is_empty()));
                }
                Err(e) => {
                    self.mod_msg = Some((format!("Could not install {title}: {e}"), true));
                }
            }
        }
    }

    fn poll_login(&mut self) {
        let mut end = false;
        if let Some(rx) = &self.login_rx {
            loop {
                match rx.try_recv() {
                    Ok(LoginEvent::Code { user_code, url }) => {
                        self.login_code = Some((user_code, url));
                        self.login_copied_at = None;
                        self.login_msg = "Waiting for you to finish signing in…".to_string();
                    }
                    Ok(LoginEvent::Done(acc)) => {
                        let acc = *acc;
                        if let Some(existing) = self.settings.account_mut(&acc.uuid) {
                            *existing = acc.clone();
                        } else {
                            self.settings.accounts.push(acc.clone());
                        }
                        self.settings.active_account = acc.uuid.clone();
                        launch::save_settings(&self.settings);
                        self.login_msg = format!("Signed in as {}.", acc.name);
                        self.login_code = None;
                        self.login_copied_at = None;
                        self.login_busy = false;
                        end = true;
                        break;
                    }
                    Ok(LoginEvent::Error(e)) => {
                        self.login_msg = e;
                        self.login_code = None;
                        self.login_copied_at = None;
                        self.login_busy = false;
                        end = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.login_busy = false;
                        self.login_code = None;
                        self.login_copied_at = None;
                        end = true;
                        break;
                    }
                }
            }
        }
        if end {
            self.login_rx = None;
        }
    }

    fn start_play(&mut self, join: Option<String>) {
        if self.busy {
            return;
        }
        // Not while its files are being changed.
        let here = self.settings.active_instance.clone();
        if self.worlds.working() || (self.install_rx.is_some() && self.install_target == here) {
            self.status = "One moment, this instance is being changed. Then press Play again.".into();
            return;
        }
        if self.settings.account().is_none() {
            let msg = "Add a Microsoft account on the Accounts page first.".to_string();
            self.error = Some(msg.clone());
            self.status = msg;
            return;
        }
        let Some(inst) = self.settings.instance().cloned() else {
            return;
        };
        self.error = None;
        self.crash = None;
        self.busy = true;
        self.running = false;
        self.running_instance = inst.id.clone();
        self.frac = 0.0;
        self.status = "Preparing…".to_string();
        self.log.clear();
        let (tx, rx) = mpsc::channel();
        self.job_rx = Some(rx);
        launch::start_job(self.settings.clone(), inst, join, tx, true);
    }

    fn start_search(&mut self, ctx: &egui::Context) {
        self.search_due = None;
        self.mod_search_gen += 1;
        let gen = self.mod_search_gen;
        self.mod_searching = true;
        if self.note_until.is_none_or(|t| t < Instant::now()) {
            self.mod_msg = None;
        }
        let source = self.mod_source;
        let query = self.mod_query.trim().to_string();
        let mc = self.open_minecraft();
        self.last_search = Some((source, query.clone(), mc.clone()));
        let tx = self.mod_tx.clone();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let res = (|| -> Result<Vec<ModHit>, String> {
                let client = market::new_client()?;
                market::search(&client, &mc, source, &query)
            })();
            let _ = tx.send((gen, res));
            ctx.request_repaint();
        });
    }

    fn start_install(&mut self, inst_id: &str, source: Source, project_id: String, title: String) {
        if self.install_rx.is_some() {
            return;
        }
        let Some(inst) = self
            .settings
            .instances
            .iter()
            .find(|i| i.id == inst_id)
            .cloned()
        else {
            return;
        };
        let mods_dir = launch::Paths::new().mods_dir(&inst);
        self.install_target = inst.id.clone();
        self.installing_title = title.clone();
        self.mod_msg = Some((format!("Installing {title}…"), false));
        let (tx, rx) = mpsc::channel();
        self.install_rx = Some(rx);
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let res = (|| -> Result<market::InstallOutcome, String> {
                let client = market::new_client()?;
                market::install(&client, &inst.minecraft, source, &project_id, &mods_dir)
            })();
            let _ = tx.send(ModStep::End(res));
            ctx.request_repaint();
        });
    }

    fn start_update_mods(&mut self, inst_id: &str) {
        let Some(inst) = self.settings.instances.iter().find(|i| i.id == inst_id).cloned() else {
            return;
        };
        if self.install_rx.is_some() || (self.busy && self.running_instance == inst.id) {
            return;
        }
        self.install_target = inst.id.clone();
        self.mod_msg = Some(("Looking for updates…".into(), false));
        let (tx, rx) = mpsc::channel();
        self.install_rx = Some(rx);
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let say = |text: String| {
                let _ = tx.send(ModStep::Say(text));
                ctx.request_repaint();
            };
            let paths = launch::Paths::new();
            let mods_dir = paths.mods_dir(&inst);
            let res = worlds::back_up_all(&paths.game_dir(&inst), &say).and_then(|_| market::new_client()).and_then(|client| market::update(&client, &inst.minecraft, &mods_dir, &inst.mods, &say));
            let _ = tx.send(ModStep::End(res));
            ctx.request_repaint();
        });
    }

    /// The Minecraft of the instance whose page is open.
    fn open_minecraft(&self) -> String {
        let open = self.open_instance.as_deref().unwrap_or_default();
        self.settings.instances.iter().find(|i| i.id == open).map_or(launch::GAMES[0].0.to_string(), |i| i.minecraft.clone())
    }

    fn change_minecraft(&mut self, inst_id: &str, version: &str) {
        let Some(inst) = self.settings.instances.iter().find(|i| i.id == inst_id).cloned() else {
            return;
        };
        if self.install_rx.is_some() || self.worlds.working() || (self.busy && self.running_instance == inst.id) {
            return;
        }
        self.install_target = inst.id.clone();
        self.installing_title = format!("Minecraft {version}");
        self.mod_msg = Some((format!("Changing to Minecraft {version}…"), false));
        let (tx, rx) = mpsc::channel();
        self.install_rx = Some(rx);
        let ctx = self.ctx.clone();
        let next = Instance { minecraft: version.to_string(), ..inst };
        thread::spawn(move || {
            let say = |text: String| {
                let _ = tx.send(ModStep::Say(text));
                ctx.request_repaint();
            };
            let paths = launch::Paths::new();
            let res = market::new_client()
                .and_then(|client| market::change_minecraft(&client, &next.minecraft, &paths.mods_dir(&next), &next.mods, &say))
                .map(|mut done| {
                    // Play tries this again, so the change itself still counts.
                    if let Err(e) = client::follow(&paths, &next) {
                        done.warnings.push(e);
                    }
                    done
                });
            let _ = tx.send(ModStep::End(res));
            ctx.request_repaint();
        });
    }

    fn new_instance(&mut self, name: String, edition: &str, minecraft: &str, tuned: bool) -> Instance {
        let millis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let inst = Instance { id: format!("inst-{millis}"), name, memory_mb: 4096, edition: edition.into(), legacy: false, mods: Vec::new(), tuned, minecraft: minecraft.into() };
        self.settings.instances.push(inst.clone());
        self.settings.active_instance = inst.id.clone();
        launch::save_settings(&self.settings);
        // Go straight into the new instance so its mods can be added at once.
        self.open_instance = Some(inst.id.clone());
        self.inst_name_editing.clear();
        self.inst_name_buf.clear();
        self.delete_confirm = None;
        self.mod_msg = None;
        self.worlds.open = false;
        self.tab_anim = 0.0;
        inst
    }

    fn add_shared(&mut self, shared: share::Shared) {
        if self.install_rx.is_some() {
            return;
        }
        let inst = self.new_instance("Shared instance".into(), if shared.plus { "nyxplus" } else { "nyx" }, &shared.minecraft, true);
        let paths = launch::Paths::new();
        if let Some(Err(e)) = shared.setup.map(|s| share::leave_setup(&paths.game_dir(&inst), &s)) {
            self.note(format!("The settings could not be saved: {e}"), true);
        }
        if shared.mods.is_empty() {
            return;
        }
        self.install_target = inst.id.clone();
        let (tx, rx) = mpsc::channel();
        self.install_rx = Some(rx);
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let say = |text: String| {
                let _ = tx.send(ModStep::Say(text));
                ctx.request_repaint();
            };
            let res = market::new_client().map(|client| market::install_all(&client, &inst.minecraft, &shared.mods, &paths.mods_dir(&inst), &say));
            let _ = tx.send(ModStep::End(res));
            ctx.request_repaint();
        });
    }

    fn copy(&self, text: String) {
        // The picture mode leaves the clipboard of the developer alone.
        #[cfg(debug_assertions)]
        if let Ok(dir) = std::env::var("NYX_SHOTS") {
            let _ = fs::write(format!("{dir}/clipboard.txt"), text);
            return;
        }
        self.ctx.copy_text(text);
    }

    fn note(&mut self, text: String, bad: bool) {
        self.mod_msg = Some((text, bad));
        self.note_until = Some(Instant::now() + Duration::from_secs(6));
    }

    fn undo_update(&mut self, inst_id: &str) {
        if self.install_rx.is_some() || (self.busy && self.running_instance == inst_id) {
            return;
        }
        let Some(inst) = self.settings.instance_mut(inst_id) else {
            return;
        };
        let (text, bad) = match market::put_back(&launch::Paths::new().mods_dir(inst)) {
            Ok((back, gone)) => {
                inst.mods.retain(|m| back.iter().chain(&gone).all(|o| o.source != m.source || o.project_id != m.project_id));
                let n = back.len();
                inst.mods.extend(back);
                launch::save_settings(&self.settings);
                (format!("{n} mod{} back to the version before.", if n == 1 { " is" } else { "s are" }), false)
            }
            Err(e) => (format!("Could not undo the update: {e}"), true),
        };
        self.note(text, bad);
    }

    /// Fabric only loads files that end with .jar.
    fn switch_mod(&mut self, inst_id: &str, file: &str, on: bool) -> Result<(), String> {
        let to = if on { file.trim_end_matches(".disabled").to_string() } else { format!("{file}.disabled") };
        let inst = self.settings.instance_mut(inst_id).ok_or("This instance is gone")?;
        let dir = launch::Paths::new().mods_dir(inst);
        fs::rename(dir.join(file), dir.join(&to)).map_err(|e| e.to_string())?;
        if let Some(m) = inst.mods.iter_mut().find(|m| m.filename == file) {
            m.filename = to;
        }
        launch::save_settings(&self.settings);
        Ok(())
    }

    fn open_page_of(&mut self, inst_id: &str) {
        self.tab = Tab::Instances;
        self.open_instance = Some(inst_id.to_string());
        self.tab_anim = 0.0;
    }

    fn fix_crash(&mut self, c: crash::Crash) {
        use crash::Fix;
        let id = c.instance;
        match c.fix {
            Fix::UpdateMods => {
                self.open_page_of(&id);
                self.start_update_mods(&id);
            }
            Fix::UndoUpdate => {
                self.open_page_of(&id);
                self.undo_update(&id);
            }
            Fix::Reinstall(file) => {
                let found = self.settings.instance_mut(&id).and_then(|i| i.mods.iter().find(|m| m.filename == file).cloned());
                if let Some(m) = found {
                    let source = Source::of(&m.source);
                    self.open_page_of(&id);
                    self.start_install(&id, source, m.project_id, m.title);
                }
            }
            Fix::TurnOff(file) => {
                let done = self.switch_mod(&id, &file, false);
                self.open_page_of(&id);
                let (text, bad) = match done {
                    Ok(()) => (format!("Turned off {file}. You can play again."), false),
                    Err(e) => (format!("Could not turn it off: {e}"), true),
                };
                self.note(text, bad);
            }
            Fix::Memory(mb) => {
                if let Some(i) = self.settings.instance_mut(&id) {
                    i.memory_mb = mb;
                }
                launch::save_settings(&self.settings);
                self.status = format!("This instance now uses {} GB. Press Play again.", mb / 1024);
            }
            Fix::Log => {
                self.tab = Tab::Logs;
                self.tab_anim = 0.0;
            }
        }
    }

    /// Returns whether the bar is there; the ones about updates wait for it.
    fn draw_crash(&mut self, ctx: &egui::Context, ui: &mut Ui, full: Rect) -> bool {
        let t = ctx.animate_bool_with_time(Id::new("crash_bar"), self.crash.is_some(), 0.25);
        let Some(c) = self.crash.clone() else {
            return false;
        };
        let (go, hide) = update::update_bar(ctx, ui, full, "crash", t, &c.title, &c.text, Some(&c.button()));
        if go || hide {
            self.crash = None;
        }
        if go {
            self.fix_crash(c);
        }
        true
    }

    /// Start a download of a mod icon once. The texture is made when the bytes arrive.
    fn want_icon(&mut self, url: &str) {
        if url.is_empty() || self.icon_tex.contains_key(url) || self.icon_pending.contains(url) {
            return;
        }
        // After two network failures, keep the letter tile and stop trying.
        if self.icon_fails.get(url).copied().unwrap_or(0) >= 2 {
            return;
        }
        self.icon_pending.insert(url.to_string());
        let tx = self.icon_tx.clone();
        let url_owned = url.to_string();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let res = (|| -> Result<Vec<u8>, String> {
                let client = market::new_client()?;
                let resp = client
                    .get(&url_owned)
                    .send()
                    .map_err(|e| format!("{e}"))?;
                if !resp.status().is_success() {
                    return Err(format!("HTTP {}", resp.status()));
                }
                let bytes = resp.bytes().map_err(|e| format!("{e}"))?;
                Ok(bytes.to_vec())
            })();
            let _ = tx.send((url_owned, res));
            ctx.request_repaint();
        });
    }

    /// Ask the Mojang session server for each account's current skin URL once per
    /// session. This fills missing skins and picks up skin changes.
    fn ensure_skins(&mut self) {
        let now = Instant::now();
        let todo: Vec<String> = self
            .settings
            .accounts
            .iter()
            .filter(|a| !self.skin_checked.contains(&a.uuid) && !self.skin_inflight.contains(&a.uuid))
            .filter(|a| self.skin_retry_at.get(&a.uuid).map(|t| now >= *t).unwrap_or(true))
            .map(|a| a.uuid.clone())
            .collect();
        for uuid in todo {
            self.skin_inflight.insert(uuid.clone());
            let tx = self.skin_tx.clone();
            let ctx = self.ctx.clone();
            thread::spawn(move || {
                let url = match market::new_client() {
                    Ok(client) => auth::fetch_session_skin(&client, &uuid),
                    Err(_) => String::new(),
                };
                let _ = tx.send((uuid, url));
                ctx.request_repaint();
            });
        }
    }

    fn poll_skins(&mut self) {
        while let Ok((uuid, url)) = self.skin_rx.try_recv() {
            self.skin_inflight.remove(&uuid);
            if url.is_empty() {
                // Network hiccup: try again after a short pause.
                self.skin_retry_at
                    .insert(uuid, Instant::now() + Duration::from_secs(20));
                continue;
            }
            self.skin_checked.insert(uuid.clone());
            self.skin_retry_at.remove(&uuid);
            let mut changed = false;
            let mut old_skin = String::new();
            if let Some(a) = self.settings.account_mut(&uuid) {
                if a.skin_url != url {
                    old_skin = std::mem::replace(&mut a.skin_url, url);
                    changed = true;
                }
            }
            if changed {
                // Drop the cached picture of the old skin.
                if !old_skin.is_empty() {
                    self.icon_tex.remove(&old_skin);
                    self.icon_fails.remove(&old_skin);
                    self.icon_pending.remove(&old_skin);
                }
                launch::save_settings(&self.settings);
            }
        }
    }

    fn poll_icons(&mut self, ctx: &egui::Context) {
        while let Ok((url, res)) = self.icon_rx.try_recv() {
            self.icon_pending.remove(&url);
            if self.icon_tex.contains_key(&url) {
                continue;
            }
            let tex = match res {
                Ok(bytes) => match image::load_from_memory(&bytes) {
                    Ok(img) => {
                        // Skin images become a round player head; other images stay as they are.
                        let color = if url.contains("textures.minecraft.net/texture/") {
                            head_color_image(&img)
                        } else {
                            None
                        }
                        .unwrap_or_else(|| {
                            let rgba = img.to_rgba8();
                            egui::ColorImage::from_rgba_unmultiplied(
                                [rgba.width() as usize, rgba.height() as usize],
                                rgba.as_raw(),
                            )
                        });
                        Some(ctx.load_texture(
                            format!("modicon-{url}"),
                            color,
                            egui::TextureOptions::LINEAR,
                        ))
                    }
                    // The bytes came through but are not an image: give up on this URL.
                    Err(_) => None,
                },
                Err(_) => {
                    // Network hiccup: try again on a later frame (the next want_icon).
                    *self.icon_fails.entry(url).or_insert(0) += 1;
                    continue;
                }
            };
            self.icon_tex.insert(url, tex);
        }
    }

    /// Draw a player avatar: the head from the skin image, or a letter circle as fallback.
    fn paint_avatar(&self, p: &Painter, center: Pos2, skin_url: &str, fallback: &str) {
        if !skin_url.is_empty() {
            if let Some(Some(tex)) = self.icon_tex.get(skin_url) {
                let rect = Rect::from_center_size(center, Vec2::splat(36.0));
                let uv = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0));
                p.image(tex.id(), rect, uv, Color32::WHITE);
                return;
            }
        }
        p.circle_filled(center, 18.0, Color32::WHITE);
        p.text(center, Align2::CENTER_CENTER, fallback, disp_semi(16.0), BG);
    }

    /// Draw a mod icon: a rounded tile with the picture, or the first letter as a fallback.
    fn paint_mod_icon(&self, p: &Painter, rect: Rect, url: &str, fallback: &str) {
        rect_paint(p, rect, 10, wa(0.07), Some((1.0, wa(0.10))));
        if !url.is_empty() {
            if let Some(Some(tex)) = self.icon_tex.get(url) {
                let inner = rect.shrink(3.0);
                let uv = cover_uv([tex.size()[0], tex.size()[1]], inner);
                p.image(tex.id(), inner, uv, Color32::WHITE);
                return;
            }
        }
        let letter = fallback
            .chars()
            .next()
            .unwrap_or('?')
            .to_ascii_uppercase()
            .to_string();
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            letter,
            disp_semi(rect.height() * 0.40),
            DIM,
        );
    }

    fn start_login(&mut self) {
        if self.login_busy {
            return;
        }
        self.login_busy = true;
        self.login_code = None;
        self.login_copied_at = None;
        self.login_msg = "Starting sign-in…".to_string();
        self.login_cancel.store(false, Ordering::SeqCst);
        let cancel = Arc::clone(&self.login_cancel);
        let client_id = if self.settings.client_id.trim().is_empty() {
            launch::DEFAULT_CLIENT_ID.to_string()
        } else {
            self.settings.client_id.trim().to_string()
        };
        let (tx, rx) = mpsc::channel();
        self.login_rx = Some(rx);
        thread::spawn(move || {
            let client = match market::new_client() {
                Ok(c) => c,
                Err(e) => {
                    let _ = tx.send(LoginEvent::Error(format!("Network error: {e}")));
                    return;
                }
            };
            let code = match auth::start_device_code(&client, &client_id) {
                Ok(c) => c,
                Err(e) => {
                    let _ = tx.send(LoginEvent::Error(e));
                    return;
                }
            };
            let _ = tx.send(LoginEvent::Code {
                user_code: code.user_code.clone(),
                url: code.verification_uri.clone(),
            });
            let mut interval = code.interval;
            let deadline = Instant::now() + Duration::from_secs(900);
            loop {
                if cancel.load(Ordering::SeqCst) {
                    return;
                }
                if Instant::now() > deadline {
                    let _ = tx.send(LoginEvent::Error(
                        "The sign-in timed out. Please try again.".to_string(),
                    ));
                    return;
                }
                match auth::poll_device_token(&client, &client_id, &code.device_code) {
                    Ok(auth::PollResult::Pending) => {}
                    Ok(auth::PollResult::SlowDown) => interval += 5,
                    Ok(auth::PollResult::Success(ms)) => {
                        match auth::account_from_ms(&client, &ms.access_token, &ms.refresh_token) {
                            Ok(acc) => {
                                let _ = tx.send(LoginEvent::Done(Box::new(acc)));
                            }
                            Err(e) => {
                                let _ = tx.send(LoginEvent::Error(e));
                            }
                        }
                        return;
                    }
                    Err(e) => {
                        let _ = tx.send(LoginEvent::Error(e));
                        return;
                    }
                }
                for _ in 0..interval {
                    if cancel.load(Ordering::SeqCst) {
                        return;
                    }
                    thread::sleep(Duration::from_secs(1));
                }
            }
        });
    }

    fn sky_texture(&mut self, ctx: &egui::Context) -> egui::TextureHandle {
        let key = SKY_BYTES
            .iter()
            .find(|(k, _)| *k == self.settings.sky.as_str())
            .map(|(k, _)| *k)
            .unwrap_or("black-hole");
        if let Some(t) = self.textures.get(key) {
            return t.clone();
        }
        let bytes = SKY_BYTES.iter().find(|(k, _)| *k == key).unwrap().1;
        let tex = match image::load_from_memory(bytes) {
            Ok(img) => {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                ctx.load_texture(format!("sky-{key}"), color, egui::TextureOptions::LINEAR)
            }
            Err(_) => ctx.load_texture(
                "sky-empty",
                egui::ColorImage::from_rgba_unmultiplied(
                    [2, 2],
                    &[14, 14, 17, 255, 14, 14, 17, 255, 14, 14, 17, 255, 14, 14, 17, 255],
                ),
                egui::TextureOptions::LINEAR,
            ),
        };
        self.textures.insert(key, tex.clone());
        tex
    }

    // ---------- Drawing ----------

    fn draw(&mut self, ctx: &egui::Context, ui: &mut Ui) {
        let full = ui.max_rect();
        let dt = (self.last_frame.elapsed().as_secs_f32()).clamp(0.0, 0.1);
        self.last_frame = Instant::now();
        // Load the active player's skin for the sidebar avatar.
        if let Some(skin) = self.settings.account().map(|a| a.skin_url.clone()) {
            self.want_icon(&skin);
        }

        if self.lock_started && !self.lock_done {
            self.lock_progress = (self.lock_progress + dt / 0.55).min(1.0);
            if self.lock_progress >= 1.0 {
                self.lock_done = true;
            }
        }
        for d in &mut self.dust {
            d.y -= d.v * 0.012 * dt;
            if d.y < 0.0 {
                d.y += 1.0;
            }
        }
        self.tab_anim = (self.tab_anim + dt / 0.24).min(1.0);

        let tex = self.sky_texture(ctx);
        let painter = ui.painter().clone();
        let uv = cover_uv([tex.size()[0], tex.size()[1]], full);
        painter.image(tex.id(), full, uv, Color32::WHITE);
        // The sky stays a backdrop: text has to win over it everywhere.
        painter.rect_filled(full, 0, Color32::from_rgba_unmultiplied(6, 6, 8, 150));
        let grad_w = full.width() * 0.72;
        gradient_rect(
            &painter,
            Rect::from_min_size(full.min, Vec2::new(grad_w, full.height())),
            Color32::from_rgba_unmultiplied(6, 6, 8, 196),
            Color32::from_rgba_unmultiplied(6, 6, 8, 0),
            Color32::from_rgba_unmultiplied(6, 6, 8, 196),
            Color32::from_rgba_unmultiplied(6, 6, 8, 0),
        );
        let fade_top = full.top() + full.height() * 0.74;
        gradient_rect(
            &painter,
            Rect::from_min_max(Pos2::new(full.left(), fade_top), full.max),
            Color32::from_rgba_unmultiplied(6, 6, 8, 0),
            Color32::from_rgba_unmultiplied(6, 6, 8, 0),
            Color32::from_rgba_unmultiplied(6, 6, 8, 255),
            Color32::from_rgba_unmultiplied(6, 6, 8, 255),
        );

        if self.lock_done {
            self.draw_dust(ui, full, 0.0);
        }
        self.draw_main(ctx, ui, full);

        let lock_alpha = if self.lock_done {
            0.0
        } else {
            let e = 1.0 - (1.0 - self.lock_progress).powi(3);
            (1.0 - e * 1.5).max(0.0)
        };
        if !self.lock_done {
            self.draw_lock(ctx, ui, full, lock_alpha);
            self.draw_dust(ui, full, lock_alpha);
        }
    }

    fn draw_dust(&self, ui: &Ui, full: Rect, lock_alpha: f32) {
        let p = ui.painter();
        let strength = if self.lock_done { 0.55 } else { 0.4 + lock_alpha * 0.6 };
        for d in &self.dust {
            let pos = Pos2::new(full.left() + d.x * full.width(), full.top() + d.y * full.height());
            let col = Color32::from_rgba_unmultiplied(255, 255, 255, (d.a * strength * 255.0) as u8);
            p.circle_filled(pos, d.r, col);
        }
    }

    fn draw_main(&mut self, ctx: &egui::Context, ui: &mut Ui, full: Rect) {
        let h = full.height();
        let cl = full.left() + CONTENT_LEFT;
        let cr = full.right() - CONTENT_RIGHT_MARGIN;
        let cw = (cr - cl).max(200.0);

        // ---- Title bar ----
        let painter = ui.painter().clone();
        let drag_rect = Rect::from_min_max(
            full.min,
            Pos2::new(full.right() - 146.0, full.top() + TOP_BAR_H),
        );
        let drag = ui.interact(drag_rect, Id::new("titlebar_drag"), Sense::click_and_drag());
        if drag.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        let tc = if drag.hovered() { Color32::WHITE } else { SOFT };
        paint_lock_icon(
            &painter,
            Pos2::new(full.left() + 28.0, full.top() + 20.0),
            0.72,
            with_alpha(tc, 0.85),
        );
        painter.text(
            Pos2::new(full.left() + 44.0, full.top() + 23.0),
            Align2::LEFT_CENTER,
            "NYX",
            disp_semi(13.0),
            tc,
        );
        painter.text(
            Pos2::new(full.left() + 78.0, full.top() + 23.0),
            Align2::LEFT_CENTER,
            "LAUNCHER",
            body(11.0),
            DIM,
        );

        // Minimize
        let min_rect = Rect::from_min_size(
            Pos2::new(full.right() - 138.0, full.top()),
            Vec2::new(46.0, TOP_BAR_H),
        );
        let min_id = Id::new("win_min");
        let min_resp = ui.interact(min_rect, min_id, Sense::click());
        let min_h = ctx.animate_bool_with_time(min_id.with("h"), min_resp.hovered(), 0.12);
        let min_p = ctx.animate_bool_with_time(min_id.with("p"), min_resp.is_pointer_button_down_on(), 0.06);
        if min_resp.hovered() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        rect_paint(&painter, min_rect.shrink(6.0), 10, wa(0.12 * min_h + 0.10 * min_p), None);
        let mc = lerp_c(SOFT, Color32::WHITE, min_h);
        painter.line_segment(
            [
                Pos2::new(min_rect.center().x - 5.0, min_rect.center().y),
                Pos2::new(min_rect.center().x + 5.0, min_rect.center().y),
            ],
            Stroke::new(1.5, mc),
        );
        if min_resp.clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }

        // Maximize / restore
        let max_rect = Rect::from_min_size(
            Pos2::new(full.right() - 92.0, full.top()),
            Vec2::new(46.0, TOP_BAR_H),
        );
        let max_id = Id::new("win_max");
        let max_resp = ui.interact(max_rect, max_id, Sense::click());
        let max_h = ctx.animate_bool_with_time(max_id.with("h"), max_resp.hovered(), 0.12);
        let max_p = ctx.animate_bool_with_time(max_id.with("p"), max_resp.is_pointer_button_down_on(), 0.06);
        if max_resp.hovered() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        rect_paint(&painter, max_rect.shrink(6.0), 10, wa(0.12 * max_h + 0.10 * max_p), None);
        let xc = lerp_c(SOFT, Color32::WHITE, max_h);
        let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let mx = max_rect.center().x;
        let my = max_rect.center().y;
        if is_max {
            // Two overlapping squares for "restore".
            painter.rect_stroke(
                Rect::from_min_max(Pos2::new(mx - 5.0, my - 3.0), Pos2::new(mx + 3.0, my + 5.0)),
                rr(1),
                Stroke::new(1.4, xc),
                egui::StrokeKind::Middle,
            );
            painter.rect_stroke(
                Rect::from_min_max(Pos2::new(mx - 3.0, my - 5.0), Pos2::new(mx + 5.0, my + 3.0)),
                rr(1),
                Stroke::new(1.4, xc),
                egui::StrokeKind::Middle,
            );
        } else {
            painter.rect_stroke(
                Rect::from_min_max(Pos2::new(mx - 4.5, my - 4.5), Pos2::new(mx + 4.5, my + 4.5)),
                rr(1),
                Stroke::new(1.4, xc),
                egui::StrokeKind::Middle,
            );
        }
        if max_resp.clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_max));
        }

        // Close
        let close_rect = Rect::from_min_size(
            Pos2::new(full.right() - 46.0, full.top()),
            Vec2::new(46.0, TOP_BAR_H),
        );
        let close_id = Id::new("win_close");
        let close_resp = ui.interact(close_rect, close_id, Sense::click());
        let close_h = ctx.animate_bool_with_time(close_id.with("h"), close_resp.hovered(), 0.12);
        let close_p = ctx.animate_bool_with_time(close_id.with("p"), close_resp.is_pointer_button_down_on(), 0.06);
        if close_resp.hovered() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        if close_h + close_p > 0.001 {
            rect_paint(
                &painter,
                close_rect.shrink(6.0),
                10,
                Color32::from_rgba_unmultiplied(255, 255, 255, ((26.0 * close_h + 30.0 * close_p).min(90.0)) as u8),
                None,
            );
        }
        let cc = lerp_c(SOFT, Color32::WHITE, close_h);
        let ccx = close_rect.center().x;
        let ccy = close_rect.center().y;
        painter.line_segment(
            [Pos2::new(ccx - 4.5, ccy - 4.5), Pos2::new(ccx + 4.5, ccy + 4.5)],
            Stroke::new(1.5, cc),
        );
        painter.line_segment(
            [Pos2::new(ccx - 4.5, ccy + 4.5), Pos2::new(ccx + 4.5, ccy - 4.5)],
            Stroke::new(1.5, cc),
        );
        if close_resp.clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }

        // ---- Sidebar ----
        painter.text(
            Pos2::new(full.left() + 34.0, full.top() + 112.0),
            Align2::LEFT_CENTER,
            "NYX",
            disp_bold(66.0),
            Color32::WHITE,
        );
        painter.text(
            Pos2::new(full.left() + 38.0, full.top() + 154.0),
            Align2::LEFT_CENTER,
            "A visual client for",
            body(14.0),
            DIM,
        );
        painter.text(
            Pos2::new(full.left() + 38.0, full.top() + 172.0),
            Align2::LEFT_CENTER,
            format!("Minecraft {} to {}", launch::GAMES[launch::GAMES.len() - 1].0, launch::GAMES[0].0),
            body(14.0),
            DIM,
        );

        let nav_items = [
            (Tab::Play, "Play"),
            (Tab::Instances, "Instances"),
            (Tab::Screenshots, "Screenshots"),
            (Tab::Accounts, "Accounts"),
            (Tab::Settings, "Settings"),
            (Tab::Logs, "Logs"),
        ];
        let mut ny = full.top() + 204.0;
        for (tab, label) in nav_items {
            let rect = Rect::from_min_size(
                Pos2::new(full.left() + 22.0, ny),
                Vec2::new(SIDEBAR_W - 48.0, 42.0),
            );
            let id = Id::new(("nav", label));
            let resp = ui.interact(rect, id, Sense::click());
            let active = self.tab == tab;
            let hv = ctx.animate_bool_with_time(id.with("h"), resp.hovered() && !active, 0.15);
            let pr = ctx.animate_bool_with_time(id.with("p"), resp.is_pointer_button_down_on() && !active, 0.06);
            if resp.hovered() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            if active {
                rect_paint(&painter, rect, 12, Color32::WHITE, None);
            } else if hv + pr > 0.001 {
                rect_paint(&painter, rect, 12, wa(0.13 * hv + 0.10 * pr), None);
            }
            let tcol = if active { BG } else { lerp_c(SOFT, Color32::WHITE, hv) };
            let slide = if active { -2.0 * (self.tab_anim) } else { 0.0 };
            painter.text(
                Pos2::new(rect.left() + 16.0 + slide, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                if active { body_med(16.0) } else { body(16.0) },
                tcol,
            );
            if active {
                paint_arrow(&painter, Pos2::new(rect.right() - 22.0 + 2.0 * self.tab_anim, rect.center().y), 14.0, BG);
            }
            if resp.clicked() {
                if self.tab != tab {
                    self.tab_anim = 0.0;
                }
                if tab == Tab::Instances {
                    self.open_instance = None;
                }
                self.tab = tab;
                self.delete_confirm = None;
            }
            ny += 48.0;
        }

        // Account card at the bottom of the sidebar.
        let acc_rect = Rect::from_min_size(
            Pos2::new(full.left() + 22.0, full.bottom() - 96.0),
            Vec2::new(SIDEBAR_W - 48.0, 64.0),
        );
        let acc_id = Id::new("sidebar_account");
        let acc_resp = ui.interact(acc_rect, acc_id, Sense::click());
        let acc_h = ctx.animate_bool_with_time(acc_id.with("h"), acc_resp.hovered(), 0.15);
        if acc_resp.hovered() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        rect_paint(
            &painter,
            acc_rect,
            16,
            wa(0.06 + 0.05 * acc_h),
            Some((1.0, wa(0.12 + 0.15 * acc_h))),
        );
        let av_center = Pos2::new(acc_rect.left() + 34.0, acc_rect.center().y);
        let active_acc = self.settings.account().cloned();
        let (initial_c, skin_url, name_line, sub_line) = match &active_acc {
            Some(a) => (
                a.name.chars().next().unwrap_or('?').to_ascii_uppercase().to_string(),
                a.skin_url.clone(),
                a.name.clone(),
                "Microsoft account".to_string(),
            ),
            None => (
                "+".to_string(),
                String::new(),
                "Not signed in".to_string(),
                "Add an account".to_string(),
            ),
        };
        self.paint_avatar(&painter, av_center, &skin_url, &initial_c);
        painter.text(
            Pos2::new(acc_rect.left() + 62.0, acc_rect.center().y - 9.0),
            Align2::LEFT_CENTER,
            fit_text(&painter, &name_line, body_med(16.0), acc_rect.width() - 74.0),
            body_med(16.0),
            Color32::WHITE,
        );
        painter.text(
            Pos2::new(acc_rect.left() + 62.0, acc_rect.center().y + 11.0),
            Align2::LEFT_CENTER,
            sub_line,
            body(12.0),
            DIM,
        );
        if acc_resp.clicked() {
            if self.tab != Tab::Accounts {
                self.tab_anim = 0.0;
            }
            self.tab = Tab::Accounts;
        }

        // ---- Content pages ----
        let ease = 1.0 - (1.0 - self.tab_anim).powi(3);
        let cl = cl + (1.0 - ease) * 16.0;
        match self.tab {
            Tab::Play => self.draw_play(ctx, ui, full, cl, cr, cw, h),
            Tab::Instances => {
                if self.open_instance.is_some() {
                    self.draw_instance_page(ctx, ui, full, cl, cr, cw, h);
                } else {
                    self.draw_instances(ctx, ui, full, cl, cr, cw, h);
                }
            }
            Tab::Screenshots => self.draw_pictures(ctx, ui, full, cl, cr, cw, h),
            Tab::Accounts => self.draw_accounts(ctx, ui, full, cl, cr, cw, h),
            Tab::Settings => self.draw_settings(ctx, ui, full, cl, cr, cw),
            Tab::Logs => self.draw_logs(ctx, ui, full, cl, cr, cw, h),
        }
        if !self.draw_crash(ctx, ui, full) {
            self.draw_update(ctx, ui, full);
        }
        // Fade the new page in when switching tabs or opening an instance.
        if ease < 0.999 {
            let cover = Rect::from_min_max(
                Pos2::new(full.left() + CONTENT_LEFT - 26.0, full.top() + TOP_BAR_H),
                full.max,
            );
            ui.painter().rect_filled(
                cover,
                0,
                Color32::from_rgba_unmultiplied(6, 6, 8, ((1.0 - ease) * 220.0) as u8),
            );
        }
    }

    fn draw_play(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        full: Rect,
        cl: f32,
        cr: f32,
        cw: f32,
        h: f32,
    ) {
        let painter = ui.painter().clone();
        let top = full.top();
        let inst = self.settings.instance().cloned();
        let account = self.settings.account().cloned();

        painter.text(
            Pos2::new(cl, top + 122.0),
            Align2::LEFT_CENTER,
            "Ready when you are",
            disp_semi(40.0),
            Color32::WHITE,
        );
        let sub = match &inst {
            Some(i) => format!(
                "{} · {} · {} mod{}",
                i.name,
                i.edition_label(),
                i.mods.len(),
                if i.mods.len() == 1 { "" } else { "s" }
            ),
            None => "Pick an instance and start Minecraft.".to_string(),
        };
        painter.text(
            Pos2::new(cl, top + 160.0),
            Align2::LEFT_CENTER,
            fit_text(&painter, &sub, body(16.0), cw - 170.0),
            body(16.0),
            DIM,
        );

        // Open folder ghost button.
        let of_rect = Rect::from_min_size(Pos2::new(cr - 156.0, top + 106.0), Vec2::new(156.0, 38.0));
        let of_id = Id::new("open_folder");
        let of_resp = ui.interact(of_rect, of_id, Sense::click());
        let of_h = ctx.animate_bool_with_time(of_id.with("h"), of_resp.hovered(), 0.15);
        if of_resp.hovered() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        rect_paint(
            &painter,
            of_rect,
            12,
            lerp_c(wa(0.05), Color32::WHITE, of_h),
            Some((1.0, lerp_c(wa(0.18), Color32::WHITE, of_h))),
        );
        painter.text(
            of_rect.center(),
            Align2::CENTER_CENTER,
            "Open game folder",
            body(14.0),
            lerp_c(Color32::WHITE, BG, of_h),
        );
        if of_resp.clicked() {
            if let Some(i) = &inst {
                launch::open_folder(&launch::Paths::new().game_dir(i));
            }
        }

        // Edition cards (edit the active instance).
        let cards_y = top + 206.0;
        // Servers to join right away share the place with the editions.
        let id_now = inst.as_ref().map(|i| i.id.clone()).unwrap_or_default();
        if self.quick.0 != id_now || self.quick.1.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            let list = inst.as_ref().map(|i| servers::quick(&launch::Paths::new().game_dir(i), 4)).unwrap_or_default();
            self.quick = (id_now, Some(Instant::now()), list);
        }
        let quick = self.quick.2.clone();
        let squeeze = if quick.is_empty() { 0.0 } else { 14.0 };
        let card_h = 148.0 - 3.0 * squeeze;
        let gap = 16.0;
        let card_w = (cw - gap) / 2.0;
        let current_edition = inst.as_ref().map(|i| i.edition.clone()).unwrap_or_default();
        let editions = [
            ("nyx", "Nyx", "VISUAL", "Clean visual client.", "No cheats, no bans."),
            ("nyxplus", "Nyx+", "PLUS", "Nyx with cheats on top.", "Servers ban for those."),
        ];
        for (i, (key, title, tag, line1, line2)) in editions.iter().enumerate() {
            let rect = Rect::from_min_size(
                Pos2::new(cl + (card_w + gap) * i as f32, cards_y),
                Vec2::new(card_w, card_h),
            );
            let id = Id::new(("edition", *key));
            let resp = ui.interact(rect, id, Sense::click());
            let selected = current_edition == *key;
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
                wa(0.10)
            } else {
                wa(0.04 + 0.035 * hv + 0.06 * pr)
            };
            let stroke = if selected {
                (1.5, Color32::from_white_alpha(230))
            } else {
                (1.0, lerp_c(wa(0.14), wa(0.30), hv))
            };
            rect_paint(&painter, rect, 18, fill, Some(stroke));
            painter.text(
                Pos2::new(rect.left() + 22.0, rect.top() + 28.0 - squeeze * 0.6),
                Align2::LEFT_CENTER,
                *tag,
                body_med(11.0),
                if selected { SOFT } else { DIM },
            );
            painter.text(
                Pos2::new(rect.left() + 22.0, rect.top() + 66.0 - squeeze * 1.6),
                Align2::LEFT_CENTER,
                *title,
                disp_bold(30.0),
                Color32::WHITE,
            );
            painter.text(
                Pos2::new(rect.left() + 22.0, rect.top() + 102.0 - squeeze * 2.4),
                Align2::LEFT_CENTER,
                *line1,
                body(14.0),
                SOFT,
            );
            painter.text(
                Pos2::new(rect.left() + 22.0, rect.top() + 122.0 - squeeze * 2.6),
                Align2::LEFT_CENTER,
                *line2,
                body(14.0),
                DIM,
            );
            let dot = Pos2::new(rect.right() - 28.0, rect.top() + 28.0);
            painter.circle_stroke(
                dot,
                8.0,
                Stroke::new(1.5, if selected { Color32::WHITE } else { wa(0.45) }),
            );
            if selected {
                painter.circle_filled(dot, 4.0, Color32::WHITE);
            }
            if resp.clicked() && !selected {
                let id_active = self.settings.active_instance.clone();
                if let Some(inst_mut) = self.settings.instance_mut(&id_active) {
                    inst_mut.edition = (*key).to_string();
                }
                launch::save_settings(&self.settings);
            }
        }

        let n = quick.len().max(1) as f32;
        for (i, s) in quick.iter().enumerate() {
            let w = (cw - 10.0 * (n - 1.0)) / n;
            let rect = Rect::from_min_size(Pos2::new(cl + (w + 10.0) * i as f32, cards_y + card_h + 14.0), Vec2::new(w, 44.0));
            let id = Id::new(("quick_join", i));
            let resp = ui.interact(rect, id, if self.busy { Sense::hover() } else { Sense::click() });
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, !self.busy, format!("Join {}", s.name)));
            let hv = ctx.animate_bool_with_time(id.with("h"), resp.hovered() && !self.busy, 0.15);
            if resp.hovered() && !self.busy {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            rect_paint(&painter, rect, 13, wa(0.045 + 0.06 * hv), Some((1.0, lerp_c(wa(0.12), wa(0.5), hv))));
            let text = |y: f32, t: &str, f: FontId, c: Color32| {
                painter.text(Pos2::new(rect.left() + 14.0, rect.top() + y), Align2::LEFT_CENTER, fit_text(&painter, t, f.clone(), w - 46.0), f, c);
            };
            text(15.0, &s.name, body_med(13.5), if self.busy { DIM } else { Color32::WHITE });
            text(31.0, &s.address, body(11.0), DIM);
            paint_arrow(&painter, Pos2::new(rect.right() - 20.0 + 3.0 * hv, rect.center().y), 11.0, lerp_c(DIM, Color32::WHITE, hv));
            if resp.clicked() && !self.busy {
                self.start_play(Some(s.address.clone()));
            }
        }

        // Play button.
        let btn_rect = Rect::from_min_size(Pos2::new(cl, top + 388.0), Vec2::new(cw, 64.0));
        let btn_id = Id::new("play_button");
        let enabled = !self.busy;
        let resp = ui.interact(
            btn_rect,
            btn_id,
            if enabled { Sense::click() } else { Sense::hover() },
        );
        let hv = ctx.animate_bool_with_time(btn_id.with("h"), enabled && resp.hovered(), 0.15);
        let pr = ctx.animate_bool_with_time(
            btn_id.with("p"),
            enabled && resp.is_pointer_button_down_on(),
            0.06,
        );
        if enabled && resp.hovered() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        let (bg_col, fg_col, label) = if self.running {
            (wa(0.16), wa(0.85), "Game running")
        } else if self.busy {
            (wa(0.92), BG, "Launching…")
        } else {
            (
                lerp_c(
                    lerp_c(Color32::WHITE, Color32::from_rgb(214, 214, 224), hv),
                    Color32::from_rgb(168, 168, 184),
                    pr,
                ),
                BG,
                "Play",
            )
        };
        rect_paint(&painter, btn_rect, 18, bg_col, None);
        let label_pos = if self.busy || self.running {
            btn_rect.center()
        } else {
            Pos2::new(btn_rect.center().x - 16.0, btn_rect.center().y)
        };
        painter.text(label_pos, Align2::CENTER_CENTER, label, disp_semi(24.0), fg_col);
        if !self.busy && !self.running {
            paint_arrow(
                &painter,
                Pos2::new(btn_rect.center().x + 46.0 + 5.0 * hv, btn_rect.center().y),
                22.0,
                fg_col,
            );
        }
        if resp.clicked() && enabled {
            self.start_play(None);
        }

        // Progress bar and status.
        let bar_y = top + 476.0;
        let track = Rect::from_min_size(Pos2::new(cl, bar_y), Vec2::new(cw, 3.0));
        painter.rect_filled(track, rr(2), LINE);
        if self.frac > 0.0 {
            let fill_w = (cw * self.frac.clamp(0.0, 1.0)).max(3.0);
            painter.rect_filled(
                Rect::from_min_size(track.min, Vec2::new(fill_w, 3.0)),
                rr(2),
                Color32::WHITE,
            );
        }
        if !self.status.is_empty() {
            let scol = if self.error.is_some() { ERR } else { DIM };
            painter.text(
                Pos2::new(cl, bar_y + 22.0),
                Align2::LEFT_CENTER,
                fit_text(&painter, &self.status, body(14.0), cw - 60.0),
                body(14.0),
                scol,
            );
            if self.busy || self.frac > 0.0 {
                painter.text(
                    Pos2::new(cr, bar_y + 22.0),
                    Align2::RIGHT_CENTER,
                    format!("{:.0}%", self.frac * 100.0),
                    body_med(14.0),
                    Color32::WHITE,
                );
            }
        }

        // Info tiles.
        let tiles_y = top + h - 130.0;
        let tile_h = 86.0;
        let tgap = 12.0;
        let tile_w = (cw - tgap * 3.0) / 4.0;
        let java_value = if let Some(j) = &self.java {
            format!("Java {}", j.major)
        } else if self.java_checked {
            "Not yet".to_string()
        } else {
            "…".to_string()
        };
        let inst_value = inst
            .as_ref()
            .map(|i| i.name.clone())
            .unwrap_or_else(|| "None".to_string());
        let (acc_value, acc_bad) = match &account {
            Some(a) => (a.name.clone(), false),
            None => ("Not signed in".to_string(), true),
        };
        let tiles: [(&str, String, bool); 4] = [
            ("MINECRAFT", inst.as_ref().map_or(launch::GAMES[0].0.to_string(), |i| i.minecraft.clone()), false),
            ("INSTANCE", inst_value, false),
            ("JAVA", java_value, false),
            ("ACCOUNT", acc_value, acc_bad),
        ];
        for (i, (cap, val, bad)) in tiles.iter().enumerate() {
            let rect = Rect::from_min_size(
                Pos2::new(cl + (tile_w + tgap) * i as f32, tiles_y),
                Vec2::new(tile_w, tile_h),
            );
            let id = Id::new(("play_tile", i));
            let goes = [None, Some(Tab::Instances), Some(Tab::Settings), Some(Tab::Accounts)][i];
            let resp = ui.interact(rect, id, if goes.is_some() { Sense::click() } else { Sense::hover() });
            let hv = ctx.animate_bool_with_time(id.with("h"), resp.hovered() && goes.is_some(), 0.15);
            if resp.hovered() && goes.is_some() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            if let (true, Some(tab)) = (resp.clicked(), goes) {
                self.open_instance = None;
                self.tab_anim = 0.0;
                self.tab = tab;
            }
            rect_paint(&painter, rect, 15, wa(0.045 + 0.05 * hv), Some((1.0, wa(0.08 + 0.2 * hv))));
            painter.text(
                Pos2::new(rect.left() + 16.0, rect.top() + 28.0),
                Align2::LEFT_CENTER,
                *cap,
                body_med(11.0),
                DIM,
            );
            painter.text(
                Pos2::new(rect.left() + 16.0, rect.top() + 56.0),
                Align2::LEFT_CENTER,
                fit_text(&painter, val, body_med(17.0), tile_w - 30.0),
                body_med(17.0),
                if *bad { ERR } else { Color32::WHITE },
            );
        }
    }

    fn draw_accounts(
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
        let skin_urls: Vec<String> = self
            .settings
            .accounts
            .iter()
            .map(|a| a.skin_url.clone())
            .collect();
        for u in &skin_urls {
            self.want_icon(u);
        }
        let painter = ui.painter().clone();
        painter.text(
            Pos2::new(cl, top + 122.0),
            Align2::LEFT_CENTER,
            "Accounts",
            disp_semi(40.0),
            Color32::WHITE,
        );
        painter.text(
            Pos2::new(cl, top + 160.0),
            Align2::LEFT_CENTER,
            "Sign in with Microsoft. Switch accounts whenever you like.",
            body(16.0),
            DIM,
        );

        let left_w = 400.0f32.min(cw - 250.0).max(260.0);
        let list_top = top + 198.0;
        let list_h = (h - 198.0 - 40.0 - 62.0).max(140.0).min(4.0 * 88.0 + 12.0);

        // ---- Account list ----
        let list_panel = Rect::from_min_size(Pos2::new(cl, list_top), Vec2::new(left_w, list_h));
        rect_paint(&painter, list_panel, 16, wa(0.035), Some((1.0, wa(0.08))));
        let inner = Rect::from_min_max(
            Pos2::new(list_panel.left() + 10.0, list_panel.top() + 10.0),
            Pos2::new(list_panel.right() - 6.0, list_panel.bottom() - 10.0),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::top_down(egui::Align::LEFT)),
        );
        let mut use_acc: Option<String> = None;
        let mut remove_acc: Option<String> = None;
        egui::ScrollArea::vertical()
            .id_salt("accounts_list")
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                let row_w = ui.available_width();
                if self.settings.accounts.is_empty() {
                    ui.add_space(10.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("No accounts yet. Use the panel on the right to add your Microsoft account.")
                                .font(body(14.0))
                                .color(DIM),
                        )
                        .wrap(),
                    );
                    return;
                }
                for acc in &self.settings.accounts {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(row_w, 84.0), Sense::hover());
                    let p = ui.painter();
                    let card = Rect::from_min_max(rect.min, Pos2::new(rect.right() - 4.0, rect.bottom() - 8.0));
                    let active = acc.uuid == self.settings.active_account
                        || (self.settings.account().map(|a| a.uuid.as_str()) == Some(acc.uuid.as_str()));
                    if active {
                        rect_paint(p, card, 14, wa(0.10), Some((1.5, Color32::from_white_alpha(230))));
                    } else {
                        rect_paint(p, card, 14, wa(0.05), Some((1.0, wa(0.10))));
                    }
                    let av = Pos2::new(card.left() + 34.0, card.center().y);
                    let letter = acc
                        .name
                        .chars()
                        .next()
                        .unwrap_or('?')
                        .to_ascii_uppercase()
                        .to_string();
                    self.paint_avatar(p, av, &acc.skin_url, &letter);
                    p.text(
                        Pos2::new(card.left() + 62.0, card.center().y - 10.0),
                        Align2::LEFT_CENTER,
                        fit_text(p, &acc.name, body_med(17.0), card.width() - 160.0),
                        body_med(17.0),
                        Color32::WHITE,
                    );
                    let uuid_short: String = acc.uuid.chars().take(8).collect();
                    p.text(
                        Pos2::new(card.left() + 62.0, card.center().y + 11.0),
                        Align2::LEFT_CENTER,
                        format!("{uuid_short}… · Microsoft"),
                        body(12.0),
                        DIM,
                    );
                    // Remove button.
                    let rrect = Rect::from_min_size(
                        Pos2::new(card.right() - 66.0, card.center().y - 14.0),
                        Vec2::new(56.0, 28.0),
                    );
                    let rid = ui.make_persistent_id(("acc_remove", acc.uuid.as_str()));
                    let rresp = ui.interact(rrect, rid, Sense::click());
                    let rhv = ui.ctx().animate_bool_with_time(rid.with("h"), rresp.hovered(), 0.15);
                    if rresp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let p = ui.painter();
                    rect_paint(
                        p,
                        rrect,
                        8,
                        lerp_c(wa(0.04), Color32::from_rgba_unmultiplied(255, 110, 110, 55), rhv),
                        Some((1.0, lerp_c(wa(0.14), ERR, rhv))),
                    );
                    p.text(rrect.center(), Align2::CENTER_CENTER, "Remove", body(11.5), lerp_c(DIM, ERR, rhv));
                    if rresp.clicked() {
                        remove_acc = Some(acc.uuid.clone());
                    }
                    // Use / Active button.
                    if active {
                        p.text(
                            Pos2::new(card.right() - 80.0, card.center().y),
                            Align2::RIGHT_CENTER,
                            "Active",
                            body_med(12.0),
                            Color32::WHITE,
                        );
                    } else {
                        let urect = Rect::from_min_size(
                            Pos2::new(card.right() - 136.0, card.center().y - 14.0),
                            Vec2::new(62.0, 28.0),
                        );
                        let uid = ui.make_persistent_id(("acc_use", acc.uuid.as_str()));
                        let uresp = ui.interact(urect, uid, Sense::click());
                        let uhv = ui.ctx().animate_bool_with_time(uid.with("h"), uresp.hovered(), 0.15);
                        if uresp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let p = ui.painter();
                        rect_paint(
                            p,
                            urect,
                            8,
                            lerp_c(wa(0.08), Color32::WHITE, uhv),
                            Some((1.0, lerp_c(wa(0.2), Color32::WHITE, uhv))),
                        );
                        p.text(
                            urect.center(),
                            Align2::CENTER_CENTER,
                            "Use",
                            body_med(12.0),
                            lerp_c(Color32::WHITE, BG, uhv),
                        );
                        if uresp.clicked() {
                            use_acc = Some(acc.uuid.clone());
                        }
                    }
                }
            });
        if let Some(uuid) = use_acc {
            self.settings.active_account = uuid;
            launch::save_settings(&self.settings);
        }
        if let Some(uuid) = remove_acc {
            self.settings.accounts.retain(|a| a.uuid != uuid);
            if self.settings.active_account == uuid {
                self.settings.active_account = self
                    .settings
                    .accounts
                    .first()
                    .map(|a| a.uuid.clone())
                    .unwrap_or_default();
            }
            launch::save_settings(&self.settings);
        }

        // ---- Add account button ----
        let add_rect = Rect::from_min_size(
            Pos2::new(cl, list_top + list_h + 14.0),
            Vec2::new(left_w, 46.0),
        );
        let add_id = Id::new("add_account");
        let add_resp = ui.interact(add_rect, add_id, if self.login_busy { Sense::hover() } else { Sense::click() });
        let add_hv = ctx.animate_bool_with_time(add_id.with("h"), add_resp.hovered() && !self.login_busy, 0.15);
        if add_resp.hovered() && !self.login_busy {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        rect_paint(
            &painter,
            add_rect,
            14,
            if self.login_busy {
                wa(0.4)
            } else {
                lerp_c(Color32::WHITE, Color32::from_rgb(214, 214, 224), add_hv)
            },
            None,
        );
        painter.text(
            add_rect.center(),
            Align2::CENTER_CENTER,
            if self.login_busy { "Sign-in in progress…" } else { "Add Microsoft account" },
            body_med(15.0),
            BG,
        );
        if add_resp.clicked() && !self.login_busy {
            self.start_login();
        }

        // ---- Sign-in panel ----
        let pan_x = cl + left_w + 20.0;
        let pan_w = (cr - pan_x).max(200.0);
        let pan_rect = Rect::from_min_size(Pos2::new(pan_x, list_top), Vec2::new(pan_w, list_h + 60.0));
        rect_paint(&painter, pan_rect, 16, wa(0.035), Some((1.0, wa(0.08))));
        let px = pan_rect.left() + 22.0;
        let pw = pan_w - 44.0;
        painter.text(
            Pos2::new(px, pan_rect.top() + 28.0),
            Align2::LEFT_CENTER,
            "MICROSOFT SIGN-IN",
            body_med(11.0),
            DIM,
        );
        if let Some((code, url)) = self.login_code.clone() {
            painter.text(
                Pos2::new(px, pan_rect.top() + 62.0),
                Align2::LEFT_CENTER,
                "Open this page and enter the code:",
                body(13.5),
                SOFT,
            );
            painter.text(
                Pos2::new(px, pan_rect.top() + 86.0),
                Align2::LEFT_CENTER,
                fit_text(&painter, &url, body_med(15.0), pw),
                body_med(15.0),
                Color32::WHITE,
            );
            // The code sits in a clickable tile: a click copies it to the clipboard.
            let copied = self
                .login_copied_at
                .map(|t| t.elapsed() < Duration::from_secs(2))
                .unwrap_or(false);
            if self.login_copied_at.is_some() && !copied {
                self.login_copied_at = None;
            }
            if copied {
                if let Some(t) = self.login_copied_at {
                    let left = Duration::from_secs(2).saturating_sub(t.elapsed());
                    ctx.request_repaint_after(left);
                }
            }
            let code_rect = Rect::from_min_size(
                Pos2::new(px, pan_rect.top() + 106.0),
                Vec2::new(pw, 60.0),
            );
            let code_id = Id::new("login_code_copy");
            let code_resp = ui.interact(code_rect, code_id, Sense::click());
            let code_hv = ctx.animate_bool_with_time(
                code_id.with("h"),
                code_resp.hovered() || copied,
                0.15,
            );
            if code_resp.hovered() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            rect_paint(
                &painter,
                code_rect,
                12,
                lerp_c(wa(0.05), wa(0.14), code_hv),
                Some((1.0, lerp_c(wa(0.12), Color32::from_white_alpha(210), code_hv))),
            );
            let code_font = disp_bold(38.0);
            painter.text(
                code_rect.center(),
                Align2::CENTER_CENTER,
                fit_text(&painter, &code, code_font.clone(), code_rect.width() - 24.0),
                code_font,
                Color32::WHITE,
            );
            if code_resp.clicked() {
                ctx.copy_text(code.clone());
                self.login_copied_at = Some(Instant::now());
                ctx.request_repaint();
            }
            painter.text(
                Pos2::new(px, pan_rect.top() + 182.0),
                Align2::LEFT_CENTER,
                fit_text(
                    &painter,
                    if copied {
                        "Copied! Paste it on the page."
                    } else {
                        "Click the code to copy it."
                    },
                    body(13.0),
                    pw,
                ),
                body(13.0),
                if copied { Color32::WHITE } else { DIM },
            );
            let open_rect = Rect::from_min_size(Pos2::new(px, pan_rect.top() + 196.0), Vec2::new(pw.min(190.0), 42.0));
            let oid = Id::new("login_open");
            let oresp = ui.interact(open_rect, oid, Sense::click());
            let ohv = ctx.animate_bool_with_time(oid.with("h"), oresp.hovered(), 0.15);
            if oresp.hovered() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            rect_paint(
                &painter,
                open_rect,
                12,
                lerp_c(Color32::WHITE, Color32::from_rgb(214, 214, 224), ohv),
                None,
            );
            painter.text(
                open_rect.center(),
                Align2::CENTER_CENTER,
                "Open sign-in page",
                body_med(14.0),
                BG,
            );
            if oresp.clicked() {
                // Microsoft's page does not take a prefill parameter, so put the
                // code on the clipboard ready to paste, then open the page.
                ctx.copy_text(code.clone());
                self.login_copied_at = Some(Instant::now());
                ctx.request_repaint();
                launch::open_url(&url);
            }
            // Cancel.
            let crect = Rect::from_min_size(
                Pos2::new(open_rect.right() + 10.0, pan_rect.top() + 196.0),
                Vec2::new(84.0, 42.0),
            );
            let cid = Id::new("login_cancel");
            let cresp = ui.interact(crect, cid, Sense::click());
            let chv = ctx.animate_bool_with_time(cid.with("h"), cresp.hovered(), 0.15);
            if cresp.hovered() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            rect_paint(
                &painter,
                crect,
                12,
                lerp_c(wa(0.05), Color32::WHITE, chv),
                Some((1.0, lerp_c(wa(0.18), Color32::WHITE, chv))),
            );
            painter.text(
                crect.center(),
                Align2::CENTER_CENTER,
                "Cancel",
                body(14.0),
                lerp_c(Color32::WHITE, BG, chv),
            );
            if cresp.clicked() {
                self.login_cancel.store(true, Ordering::SeqCst);
                self.login_rx = None;
                self.login_busy = false;
                self.login_code = None;
                self.login_copied_at = None;
                self.login_msg.clear();
            }
            painter.text(
                Pos2::new(px, pan_rect.top() + 262.0),
                Align2::LEFT_CENTER,
                fit_text(&painter, &self.login_msg, body(13.0), pw),
                body(13.0),
                DIM,
            );
        } else if self.login_busy {
            painter.text(
                Pos2::new(px, pan_rect.top() + 66.0),
                Align2::LEFT_CENTER,
                fit_text(&painter, &self.login_msg, body(14.0), pw),
                body(14.0),
                DIM,
            );
        } else {
            painter.text(
                Pos2::new(px, pan_rect.top() + 66.0),
                Align2::LEFT_CENTER,
                "Sign in with your Microsoft account.",
                body_med(16.0),
                Color32::WHITE,
            );
            let lines = [
                "You get a short code. Type it on Microsoft's own page at microsoft.com/link.",
                "Your password is never typed into the launcher, and Nyx Launcher never sees it.",
                "You need a Microsoft account that owns Minecraft: Java Edition.",
                "You can save more than one account and switch between them with the Use button.",
            ];
            let mut ly = pan_rect.top() + 96.0;
            for para in lines {
                for line in wrap_lines(&painter, para, body(13.0), pw) {
                    painter.text(Pos2::new(px, ly), Align2::LEFT_CENTER, line, body(13.0), DIM);
                    ly += 20.0;
                }
                ly += 8.0;
            }
            if !self.login_msg.is_empty() {
                let bad = self.login_msg.contains("Could not")
                    || self.login_msg.contains("refused")
                    || self.login_msg.contains("failed")
                    || self.login_msg.contains("expired")
                    || self.login_msg.contains("declined")
                    || self.login_msg.contains("does not own")
                    || self.login_msg.contains("no Xbox")
                    || self.login_msg.contains("child account");
                let col = if bad { ERR } else { SOFT };
                for line in wrap_lines(&painter, &self.login_msg, body(13.0), pw) {
                    painter.text(Pos2::new(px, ly), Align2::LEFT_CENTER, line, body(13.0), col);
                    ly += 19.0;
                }
            }
        }
    }

    fn draw_settings(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        full: Rect,
        cl: f32,
        cr: f32,
        cw: f32,
    ) {
        let painter = ui.painter().clone();
        let top = full.top();
        let _ = cr;

        painter.text(
            Pos2::new(cl, top + 122.0),
            Align2::LEFT_CENTER,
            "Settings",
            disp_semi(40.0),
            Color32::WHITE,
        );
        painter.text(
            Pos2::new(cl, top + 160.0),
            Align2::LEFT_CENTER,
            "Launcher-wide options. Memory and the client edition live in each instance.",
            body(16.0),
            DIM,
        );

        // ---- Background sky chips ----
        let y = top + 214.0;
        painter.text(Pos2::new(cl, y), Align2::LEFT_CENTER, "BACKGROUND", body_med(11.0), DIM);
        let mut x = cl;
        let mut cy = y + 18.0;
        let chip_h = 38.0;
        for (key, label) in launch::PUBLIC_SKIES {
            let text_w = ui
                .painter()
                .layout_no_wrap(label.to_string(), body_med(14.0), Color32::WHITE)
                .size()
                .x;
            let chip_w = text_w + 32.0;
            if x + chip_w > cl + cw {
                x = cl;
                cy += chip_h + 8.0;
            }
            let rect = Rect::from_min_size(Pos2::new(x, cy), Vec2::new(chip_w, chip_h));
            let id = Id::new(("sky", key));
            let resp = ui.interact(rect, id, Sense::click());
            let selected = self.settings.sky == key;
            let hv = ctx.animate_bool_with_time(id.with("h"), resp.hovered() && !selected, 0.15);
            if resp.hovered() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            rect_paint(
                &painter,
                rect,
                12,
                if selected { Color32::WHITE } else { wa(0.06 + 0.06 * hv) },
                None,
            );
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                body_med(14.0),
                if selected { BG } else { lerp_c(SOFT, Color32::WHITE, hv) },
            );
            if resp.clicked() && !selected {
                self.settings.sky = key.to_string();
                launch::save_settings(&self.settings);
            }
            x += chip_w + 8.0;
        }

        // ---- Java path ----
        let y = cy + chip_h + 36.0;
        painter.text(Pos2::new(cl, y), Align2::LEFT_CENTER, "JAVA 25", body_med(11.0), DIM);
        let jrect = Rect::from_min_size(Pos2::new(cl, y + 16.0), Vec2::new(cw - 12.0, 44.0));
        rect_paint(&painter, jrect, 12, wa(0.05), None);
        let jre = ui.put(
            jrect.shrink2(Vec2::new(14.0, 0.0)),
            egui::TextEdit::singleline(&mut self.settings.java_path)
                .frame(false)
                .font(body(14.0))
                .vertical_align(egui::Align::Center)
                .text_color(Color32::WHITE)
                .hint_text(RichText::new("Leave empty to find Java 25 by itself").color(DIM))
                .desired_width(f32::INFINITY),
        );
        let jh = ctx.animate_bool_with_time(Id::new("java_focus"), jre.has_focus(), 0.15);
        rect_paint(
            &painter,
            jrect,
            12,
            Color32::TRANSPARENT,
            Some((1.0, lerp_c(wa(0.16), Color32::WHITE, jh))),
        );
        if jre.changed() {
            launch::save_settings(&self.settings);
        }
        if jre.lost_focus() {
            self.spawn_java_lookup();
        }
        let hint = if let Some(j) = &self.java {
            format!("Found Java {} at {}", j.version, j.path)
        } else if self.java_checked {
            "No Java 25 on this PC. It is downloaded when you press Play.".to_string()
        } else {
            "Looking for Java 25…".to_string()
        };
        painter.text(
            Pos2::new(cl, jrect.bottom() + 15.0),
            Align2::LEFT_CENTER,
            fit_text(&painter, &hint, body(13.0), cw),
            body(13.0),
            DIM,
        );

        // ---- Microsoft client ID ----
        let y = y + 116.0;
        painter.text(Pos2::new(cl, y), Align2::LEFT_CENTER, "MICROSOFT CLIENT ID", body_med(11.0), DIM);
        let cid_rect = Rect::from_min_size(Pos2::new(cl, y + 16.0), Vec2::new(cw - 12.0, 44.0));
        rect_paint(&painter, cid_rect, 12, wa(0.05), None);
        let cre = ui.put(
            cid_rect.shrink2(Vec2::new(14.0, 0.0)),
            egui::TextEdit::singleline(&mut self.settings.client_id)
                .frame(false)
                .font(body(14.0))
                .vertical_align(egui::Align::Center)
                .text_color(Color32::WHITE)
                .hint_text(RichText::new(launch::DEFAULT_CLIENT_ID).color(DIM))
                .desired_width(f32::INFINITY),
        );
        let ch = ctx.animate_bool_with_time(Id::new("cid_focus"), cre.has_focus(), 0.15);
        rect_paint(
            &painter,
            cid_rect,
            12,
            Color32::TRANSPARENT,
            Some((1.0, lerp_c(wa(0.16), Color32::WHITE, ch))),
        );
        if cre.changed() {
            launch::save_settings(&self.settings);
        }
        painter.text(
            Pos2::new(cl, cid_rect.bottom() + 15.0),
            Align2::LEFT_CENTER,
            "Used for Microsoft sign-in. Keep the default unless you have your own Azure app.",
            body(13.0),
            DIM,
        );
    }

    fn draw_logs(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        full: Rect,
        cl: f32,
        cr: f32,
        cw: f32,
        h: f32,
    ) {
        let painter = ui.painter().clone();
        let top = full.top();
        painter.text(
            Pos2::new(cl, top + 122.0),
            Align2::LEFT_CENTER,
            "Logs",
            disp_semi(40.0),
            Color32::WHITE,
        );
        painter.text(
            Pos2::new(cl, top + 160.0),
            Align2::LEFT_CENTER,
            "Output from the last launch.",
            body(16.0),
            DIM,
        );

        let open_rect = Rect::from_min_size(Pos2::new(cr - 236.0, top + 106.0), Vec2::new(116.0, 38.0));
        let clear_rect = Rect::from_min_size(Pos2::new(cr - 108.0, top + 106.0), Vec2::new(108.0, 38.0));
        for (rect, label, idn) in [
            (open_rect, "Open log", "log_open"),
            (clear_rect, "Clear", "log_clear"),
        ] {
            let id = Id::new(idn);
            let resp = ui.interact(rect, id, Sense::click());
            let hv = ctx.animate_bool_with_time(id.with("h"), resp.hovered(), 0.15);
            if resp.hovered() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            rect_paint(
                &painter,
                rect,
                12,
                lerp_c(wa(0.05), Color32::WHITE, hv),
                Some((1.0, lerp_c(wa(0.18), Color32::WHITE, hv))),
            );
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                body(14.0),
                lerp_c(Color32::WHITE, BG, hv),
            );
            if resp.clicked() {
                if idn == "log_open" {
                    launch::open_folder(&launch::Paths::new().logs);
                } else {
                    self.log.clear();
                }
            }
        }

        let panel = Rect::from_min_size(Pos2::new(cl, top + 198.0), Vec2::new(cw, (h - 198.0 - 40.0).max(120.0)));
        rect_paint(&painter, panel, 16, Color32::from_rgba_unmultiplied(0, 0, 0, 130), Some((1.0, wa(0.08))));

        let inner = panel.shrink(16.0);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::top_down(egui::Align::LEFT)),
        );
        egui::ScrollArea::vertical()
            .id_salt("log_scroll")
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                if self.log.is_empty() {
                    ui.add(
                        egui::Label::new(
                            RichText::new("Nothing here yet. Press Play and the log fills up.")
                                .font(body(14.0))
                                .color(DIM),
                        )
                        .wrap(),
                    );
                }
                for line in &self.log {
                    let lower = line.to_lowercase();
                    let color = if lower.contains("error") || lower.contains("exception") || lower.contains("failed") {
                        ERR
                    } else if lower.contains("warn") {
                        Color32::from_rgb(230, 200, 140)
                    } else if line.starts_with("Minecraft") || line.starts_with("Nyx") || line.starts_with("Installed") || line.starts_with("Java") || line.starts_with("Account") {
                        SOFT
                    } else {
                        DIM
                    };
                    ui.add(egui::Label::new(RichText::new(line).font(body(13.0)).color(color)).wrap());
                }
            });
    }

    fn draw_lock(&mut self, ctx: &egui::Context, ui: &mut Ui, full: Rect, alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        let e = 1.0 - (1.0 - self.lock_progress).powi(3);
        let dy = -0.45 * e * full.height();
        let painter = ui.painter().clone();
        let cx = full.center().x;
        let cy = full.center().y + dy;
        let top = full.top() + dy;

        let layer_rect = Rect::from_min_size(Pos2::new(full.left(), top), full.size());
        painter.rect_filled(layer_rect, 0, with_alpha(BG, alpha));

        paint_lock_icon(&painter, Pos2::new(cx, top + 66.0), 1.35, with_alpha(SOFT, alpha));
        painter.text(
            Pos2::new(cx, top + 98.0),
            Align2::CENTER_CENTER,
            "NYX",
            disp_semi(15.0),
            with_alpha(SOFT, alpha),
        );

        let now = chrono::Local::now();
        let date = format!(
            "{}, {} {}",
            weekday_name(now.weekday()),
            now.day(),
            month_name(now.month())
        );
        painter.text(
            Pos2::new(cx, cy - 128.0),
            Align2::CENTER_CENTER,
            date,
            body(19.0),
            with_alpha(SOFT, alpha),
        );
        let clock = format!("{:02}:{:02}", now.hour(), now.minute());
        painter.text(
            Pos2::new(cx, cy - 4.0),
            Align2::CENTER_CENTER,
            clock,
            disp(188.0),
            with_alpha(Color32::WHITE, alpha),
        );

        let bar_w = 150.0;
        let bar_rect = Rect::from_min_size(Pos2::new(cx - bar_w / 2.0, cy + 104.0), Vec2::new(bar_w, 2.0));
        painter.rect_filled(bar_rect, rr(1), with_alpha(LINE, alpha));
        let sec_frac = (now.second() as f32 + now.nanosecond() as f32 / 1e9) / 60.0;
        painter.rect_filled(
            Rect::from_min_size(bar_rect.min, Vec2::new(bar_w * sec_frac, 2.0)),
            rr(1),
            with_alpha(Color32::WHITE, alpha),
        );

        let phase = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f32())
            .unwrap_or(0.0);
        let bob = (phase * 2.4).sin() * 3.5;
        let chev_len = 7.5;
        let chev_y = full.bottom() - 84.0 + dy;
        let cc = with_alpha(DIM, alpha);
        painter.line_segment(
            [Pos2::new(cx - chev_len, chev_y + 4.0 + bob), Pos2::new(cx, chev_y - 4.0 + bob)],
            Stroke::new(1.6, cc),
        );
        painter.line_segment(
            [Pos2::new(cx + chev_len, chev_y + 4.0 + bob), Pos2::new(cx, chev_y - 4.0 + bob)],
            Stroke::new(1.6, cc),
        );
        painter.text(
            Pos2::new(cx, full.bottom() - 54.0 + dy),
            Align2::CENTER_CENTER,
            "Click or scroll to unlock",
            body(15.0),
            with_alpha(DIM, alpha),
        );

        let hit_rect = Rect::from_min_size(Pos2::new(full.left(), full.top() + dy), full.size());
        let resp = ui.interact(hit_rect, Id::new("lock_screen"), Sense::click());
        if resp.hovered() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        let scrolled = ctx.input(|i| i.raw_scroll_delta.y.abs() > 0.1 || i.smooth_scroll_delta.y.abs() > 0.1);
        if !self.lock_started && (resp.clicked() || scrolled) {
            self.lock_started = true;
        }
    }
}

fn weekday_name(d: chrono::Weekday) -> &'static str {
    use chrono::Weekday::*;
    match d {
        Mon => "Monday",
        Tue => "Tuesday",
        Wed => "Wednesday",
        Thu => "Thursday",
        Fri => "Friday",
        Sat => "Saturday",
        Sun => "Sunday",
    }
}

fn month_name(m: u32) -> &'static str {
    match m {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        _ => "December",
    }
}

impl eframe::App for NyxApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [6.0 / 255.0, 6.0 / 255.0, 8.0 / 255.0, 1.0]
    }

    /// Development only: with NYX_SHOTS_CLOSE set, picture mode presses the X of the update bar after the first page, or its button when that is "go".
    #[cfg(debug_assertions)]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // NYX_SHOTS_CLICKS: frame:x:y,... presses there. Every page of the picture mode lasts 150 frames.
        for click in std::env::var("NYX_SHOTS_CLICKS").unwrap_or_default().split(',') {
            let n: Vec<u64> = click.split(':').filter_map(|v| v.parse().ok()).collect();
            let [at, x, y] = n[..] else { continue };
            let pos = Pos2::new(x as f32, y as f32);
            let now = ctx.cumulative_pass_nr();
            if now == at {
                raw.events.push(egui::Event::PointerMoved(pos));
            } else if now == at + 3 || now == at + 5 {
                raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: now == at + 3, modifiers: Default::default() });
            }
        }
        // NYX_SHOTS_PASTE: frame:text
        if let Some((at, text)) = std::env::var("NYX_SHOTS_PASTE").unwrap_or_default().split_once(':') {
            if at.parse() == Ok(ctx.cumulative_pass_nr()) {
                raw.events.push(egui::Event::Paste(text.to_string()));
            }
        }
        let Ok(what) = std::env::var("NYX_SHOTS_CLOSE") else {
            return;
        };
        let from_right = if what == "go" { 96.0 } else { 22.0 };
        let pos = Pos2::new(ctx.screen_rect().right() - CONTENT_RIGHT_MARGIN - from_right, TOP_BAR_H + 24.0);
        let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        match ctx.cumulative_pass_nr() {
            285 => raw.events.push(egui::Event::PointerMoved(pos)),
            288 => raw.events.push(press(true)),
            290 => raw.events.push(press(false)),
            _ => {}
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_java();
        self.poll_events();
        self.poll_mods();
        self.poll_icons(ctx);
        self.poll_skins();
        self.ensure_skins();
        self.poll_login();
        self.poll_update(ctx);
        // Instant search: load top mods when the instance page opens, and search
        // a short moment after the player stops typing.
        if self.lock_done && self.tab == Tab::Instances && self.open_instance.is_some() {
            let key = (self.mod_source, self.mod_query.trim().to_string(), self.open_minecraft());
            if self.last_search.as_ref() != Some(&key) && self.search_due.is_none() {
                self.search_due = Some(Instant::now());
            }
            if let Some(due) = self.search_due {
                if Instant::now() >= due {
                    self.start_search(ctx);
                }
            }
        } else {
            self.search_due = None;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame {
                fill: BG,
                inner_margin: Margin::same(0),
                outer_margin: Margin::same(0),
                ..Default::default()
            })
            .show(ctx, |ui| {
                self.draw(ctx, ui);
            });
        #[cfg(debug_assertions)]
        self.shots(ctx);
        // Clicks, hovers and running animations draw at full speed by themselves.
        // Everything else only moves the stars, and nothing needs to be smooth behind the game.
        let (focused, minimized) = ctx.input(|i| (i.focused, i.viewport().minimized.unwrap_or(false)));
        let moving = self.tab_anim < 1.0 || (self.lock_started && !self.lock_done);
        ctx.request_repaint_after(Duration::from_millis(match (focused && !minimized, moving) {
            (false, _) => 250,
            (true, true) => 0,
            (true, false) => 33,
        }));
    }
}

/// Development only: with NYX_SHOTS set to a folder, saves a picture of every page and quits.
#[cfg(debug_assertions)]
impl NyxApp {
    fn shots(&mut self, ctx: &egui::Context) {
        let Ok(dir) = std::env::var("NYX_SHOTS") else {
            return;
        };
        for e in ctx.input(|i| i.events.clone()) {
            if let egui::Event::Screenshot { image, user_data, .. } = e {
                let name = user_data
                    .data
                    .and_then(|d| d.downcast_ref::<String>().cloned())
                    .unwrap_or_default();
                let bytes: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                let _ = image::save_buffer(
                    format!("{dir}/{name}.png"),
                    &bytes,
                    image.size[0] as u32,
                    image.size[1] as u32,
                    image::ColorType::Rgba8,
                );
            }
        }
        ctx.request_repaint();
        let n = ctx.cumulative_pass_nr();
        let wanted = std::env::var("NYX_SHOTS_PAGES").unwrap_or("lock,play,instances,instance,accounts,settings,logs".into());
        let pages: Vec<&str> = wanted.split(',').collect();
        let (page, at) = ((n / 150) as usize, n % 150);
        if page >= pages.len() {
            std::process::exit(0);
        }
        // "same" stays where the clicks went.
        if at == 0 && pages[page] != "lock" && pages[page] != "same" {
            if std::env::var_os("NYX_SHOTS_CRASH").is_some() {
                let inst = self.settings.instances[0].clone();
                self.crash = Some(crash::look(&launch::Paths::new(), &inst));
            }
            if let Ok(version) = std::env::var("NYX_SHOTS_UPDATE") {
                self.updates.found = Some(version);
            }
            self.lock_started = true;
            self.lock_done = true;
            self.tab_anim = 0.0;
            self.open_instance = None;
            self.tab = match pages[page] {
                "play" => Tab::Play,
                "instances" | "instance" => Tab::Instances,
                "accounts" => Tab::Accounts,
                "settings" => Tab::Settings,
                "screenshots" => Tab::Screenshots,
                _ => Tab::Logs,
            };
            if pages[page] == "instance" {
                self.open_instance = self.settings.instances.first().map(|i| i.id.clone());
            }
        }
        if at == 130 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(
                format!("{page}-{}", pages[page]),
            )));
        }
    }
}

// ---------- Developer test modes (hidden flags, no window) ----------

fn run_prepare() -> ! {
    let settings = launch::load_settings();
    let Some(instance) = settings.instance().cloned() else {
        eprintln!("FAILED: no instance");
        std::process::exit(1);
    };
    let (tx, rx) = mpsc::channel();
    launch::start_job(settings, instance, std::env::args().skip_while(|a| a != "--join").nth(1), tx.clone(), false);
    drop(tx);
    let mut failed = false;
    for ev in rx {
        match ev {
            Event::Status { text, frac } => {
                println!(
                    "[{:>5}] {}",
                    frac.map(|f| format!("{:.0}%", f * 100.0)).unwrap_or_default(),
                    text
                );
            }
            Event::Log(line) => println!("  {line}"),
            Event::Prepared(cmd) => println!("COMMAND: {cmd}"),
            Event::AccountUpdated(_) => println!("  (account token renewed)"),
            Event::Tuned(mods, all) => println!("  ({} optimisation mods added, complete: {all})", mods.len()),
            Event::Failed(e) => {
                eprintln!("FAILED: {e}");
                failed = true;
            }
            _ => {}
        }
    }
    std::process::exit(if failed { 1 } else { 0 });
}

fn run_market_test() -> ! {
    let client = match market::new_client() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("FAILED: {e}");
            std::process::exit(1);
        }
    };
    let dir = std::env::temp_dir().join("nyx-market-test");
    let mut failed = false;
    for src in [Source::Modrinth, Source::CurseForge] {
        println!("== {} ==", src.label());
        match market::search(&client, launch::GAMES[0].0, src, "sodium") {
            Ok(hits) => {
                println!("search: {} hits", hits.len());
                for h in hits.iter().take(3) {
                    println!(
                        "  {} | {} | {} dl | page {} | icon {}",
                        h.project_id,
                        h.title,
                        h.downloads,
                        h.page_url,
                        h.icon_url.is_some()
                    );
                }
                // Browse check: an empty query must give the top mods, with icons.
                match market::search(&client, launch::GAMES[0].0, src, "") {
                    Ok(top) => {
                        let first = top.first();
                        println!(
                            "top mods (empty query): {} hits, first: {} ({} dl) page={}",
                            top.len(),
                            first.map(|h| h.title.as_str()).unwrap_or(""),
                            first.map(|h| h.downloads).unwrap_or(0),
                            first.map(|h| h.page_url.as_str()).unwrap_or("")
                        );
                        if top.is_empty() || first.map(|h| h.page_url.is_empty()).unwrap_or(true) {
                            println!("  top mods check FAILED");
                            failed = true;
                        }
                        if let Some(icon) = first.and_then(|h| h.icon_url.as_ref()) {
                            match client.get(icon).send() {
                                Ok(r) if r.status().is_success() => {
                                    let bytes = r.bytes().map(|b| b.to_vec()).unwrap_or_default();
                                    match image::load_from_memory(&bytes) {
                                        Ok(img) => println!(
                                            "  icon download: OK ({} bytes, {}x{})",
                                            bytes.len(),
                                            img.width(),
                                            img.height()
                                        ),
                                        Err(e) => {
                                            println!("  icon decode FAILED: {e}");
                                            failed = true;
                                        }
                                    }
                                }
                                other => {
                                    println!("  icon download FAILED: {:?}", other.err().map(|e| e.to_string()));
                                    failed = true;
                                }
                            }
                        } else {
                            println!("  first top mod has no icon URL");
                        }
                    }
                    Err(e) => {
                        println!("  top mods search FAILED: {e}");
                        failed = true;
                    }
                }
                let pick = hits.iter().find(|h| {
                    let t = h.title.to_lowercase();
                    t.contains("sodium") && !t.contains("extra") && !t.contains("options")
                });
                if let Some(h) = pick {
                    match market::install(&client, launch::GAMES[0].0, src, &h.project_id, &dir) {
                        Ok(outcome) => {
                            println!("install {}:", h.title);
                            for m in &outcome.mods {
                                let p = dir.join(&m.filename);
                                println!(
                                    "  {} <- {} ({} bytes, exists={})",
                                    m.title,
                                    m.filename,
                                    fs::metadata(&p).map(|x| x.len()).unwrap_or(0),
                                    p.exists()
                                );
                            }
                            for w in &outcome.warnings {
                                println!("  warning: {w}");
                            }
                        }
                        Err(e) => {
                            println!("  install FAILED: {e}");
                            failed = true;
                        }
                    }
                }
                // Version filter test: every hit must really have a build for this Minecraft.
                if src == Source::Modrinth {
                    if let Ok(jei) = market::search(&client, launch::GAMES[0].0, src, "jei") {
                        println!("search 'jei': {} hits, first: {}", jei.len(), jei.first().map(|h| h.title.clone()).unwrap_or_default());
                        if let Some(h) = jei.first() {
                            match market::install(&client, launch::GAMES[0].0, src, &h.project_id, &dir) {
                                Ok(_) => println!("  first 'jei' hit installs: OK"),
                                Err(e) => { println!("  first 'jei' hit install FAILED: {e}"); failed = true; }
                            }
                        }
                    }
                }
                // Dependency test: Sodium Extra needs Sodium on Modrinth.
                if src == Source::Modrinth {
                    if let Some(h) = hits.iter().find(|h| h.title == "Sodium Extra") {
                        let dep_dir = std::env::temp_dir().join("nyx-market-dep-test");
                        let _ = fs::remove_dir_all(&dep_dir);
                        match market::install(&client, launch::GAMES[0].0, src, &h.project_id, &dep_dir) {
                            Ok(outcome) => {
                                println!("install {} (with dependency):", h.title);
                                for m in &outcome.mods {
                                    println!("  {} <- {}", m.title, m.filename);
                                }
                                for w in &outcome.warnings {
                                    println!("  warning: {w}");
                                }
                            }
                            Err(e) => {
                                println!("  dependency install FAILED: {e}");
                                failed = true;
                            }
                        }
                        let _ = fs::remove_dir_all(&dep_dir);
                    }
                }
            }
            Err(e) => {
                println!("  search FAILED: {e}");
                failed = true;
            }
        }
    }
    let _ = fs::remove_dir_all(&dir);
    std::process::exit(if failed { 1 } else { 0 });
}

fn run_auth_test() -> ! {
    let client = match market::new_client() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("FAILED: {e}");
            std::process::exit(1);
        }
    };
    match auth::start_device_code(&client, launch::DEFAULT_CLIENT_ID) {
        Ok(code) => {
            println!(
                "OK: device code flow started (code {} at {})",
                code.user_code, code.verification_uri
            );
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("FAILED: {e}");
            std::process::exit(1);
        }
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--prepare") {
        run_prepare();
    }
    if args.iter().any(|a| a == "--market-test") {
        run_market_test();
    }
    if args.iter().any(|a| a == "--auth-test") {
        run_auth_test();
    }
    if let Some(at) = args.iter().position(|a| a == "--update-test") {
        let from = args.get(at + 1).map_or(launch::LAUNCHER_VERSION, String::as_str);
        println!("{from} -> {:?}", update::check(from));
        std::process::exit(0);
    }
    if args.iter().any(|a| a == "--uninstall") {
        install::uninstall();
    }
    // First run from anywhere else installs the app and opens the installed copy.
    if let install::Flow::Relaunch(target) = install::bootstrap() {
        if install::relaunch(&target) {
            std::process::exit(0);
        }
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Nyx Launcher")
            .with_inner_size([1080.0, 680.0])
            .with_min_inner_size([940.0, 620.0])
            .with_resizable(true)
            .with_decorations(false)
            .with_icon(Arc::new(make_icon())),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Nyx Launcher",
        options,
        Box::new(|cc| Ok(Box::new(NyxApp::new(cc)))),
    )
}
