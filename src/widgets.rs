//! What every page is built from: the colours, the one easing behind every transition, buttons, key caps, the
//! switch, the icons, the strip that draws a macro's steps, and the mark with its intro.
//!
//! Widgets that end in `_at` are drawn into a rectangle the caller has worked out; the rows and tiles place
//! their own parts, which is what lets them slide to a new place when a list changes.

use crate::lang;
use crate::logo;
use crate::macros::Step;
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontFamily, FontId, Id, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub const GROUND: Color32 = Color32::from_rgb(12, 12, 15);
pub const CHROME: Color32 = Color32::from_rgb(19, 18, 24);
pub const CARD: Color32 = Color32::from_rgb(23, 22, 27);
pub const DOCK_ACTIVE: Color32 = Color32::from_rgb(63, 46, 91);
pub const DOCK_EDGE: Color32 = Color32::from_rgb(123, 94, 175);
/// Sunk into a card: where a macro's steps are drawn.
pub const WELL: Color32 = Color32::from_gray(0x0a);
/// Buttons, key caps, and anything else that stands up from its ground.
pub const RAISED: Color32 = Color32::from_gray(0x1f);
pub const RAISED_LIT: Color32 = Color32::from_gray(0x2e);
pub const LINE: Color32 = Color32::from_rgb(46, 44, 54);
pub const INK: Color32 = Color32::from_gray(0xf2);
pub const MUTED: Color32 = Color32::from_gray(0xa3);
const BLUE: Color32 = Color32::from_rgb(0x1d, 0x9b, 0xf0);
/// The violet behind the glitching wordmark and verified Discovery cards.
pub const VIOLET: Color32 = Color32::from_rgb(0x7c, 0x3a, 0xed);

/// The intro's motion is "Easing", Motion Prompt #009 (MIT, Shohei Ohtaki), with its values kept: the pieces
/// travel 316 points along cubic-bezier(.86, 0, .14, 1) from 0.2 s to 1.75 s. Where the sample then goes back,
/// the intro holds and fades into the app.
const EASE: [f32; 4] = [0.86, 0.0, 0.14, 1.0];
const TRAVEL: f32 = 316.0;
pub const MOVE: (f32, f32) = (0.2, 1.75);
/// The side each piece comes in from: -1 is the left, 1 the right.
const FROM: [f32; 4] = [-1.0, 1.0, -1.0, 1.0];
/// How long the shutter is open for the pieces' motion blur.
const SHUTTER: f32 = 1.0 / 30.0;
/// The cracks' own motion, as keyframes: seconds after the mark lands, how open the cracks are then (0 is the pi
/// whole, 1 the pieces where they rest), and the cubic-bezier that carries them there from the keyframe before.
/// The pieces meet whole and hold for a beat; the blow throws them wide, they recoil past their places and settle.
const CRACK: [(f32, f32, [f32; 4]); 5] = [
    (0.0, 0.0, [0.0, 0.0, 1.0, 1.0]),
    (0.06, 0.0, [0.0, 0.0, 1.0, 1.0]),
    (0.2, 1.7, [0.05, 0.7, 0.1, 1.0]),
    (0.42, 0.8, [0.45, 0.0, 0.55, 1.0]),
    (0.72, 1.0, [0.25, 0.1, 0.25, 1.0]),
];
/// How long after the foot each piece gives way: the chip next, then the right half of the bar.
const LATE: [f32; 4] = [0.0, 0.1, 0.0, 0.05];
/// In the app the mark mends and breaks again this often, and the mending takes this long at the end of it.
const MEND: (f32, f32) = (10.0, 0.5);

static CALM: AtomicBool = AtomicBool::new(false);

/// Whether the system asks for less motion. Then nothing travels or flickers; colours and fades still change.
pub fn calm() -> bool {
    CALM.load(Relaxed)
}

/// The fonts for the language the interface is in. False when that language is written in letters Lore's own font
/// lacks and the system has no font for them either; the fonts are then as they were.
pub fn fonts(ctx: &egui::Context) -> bool {
    let mut fonts = egui::FontDefinitions::default();
    // All the text is Coolvetica; egui's own fonts stay behind it, for the characters it lacks.
    fonts.font_data.insert("coolvetica".into(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/Coolvetica-Regular.otf"))));
    fonts.families.get_mut(&FontFamily::Proportional).expect("egui has a proportional family").insert(0, "coolvetica".into());
    // Consolas is Microsoft's and cannot be shipped, so it is read from the system. Where it is not installed
    // the name flickers into egui's own monospace instead.
    let mut flicker = fonts.families[&FontFamily::Monospace].clone();
    let installed = [format!("{}\\Fonts\\consola.ttf", std::env::var("WINDIR").unwrap_or_default()), "/Library/Fonts/Microsoft/Consolas.ttf".into()];
    if let Some(consolas) = installed.iter().find_map(|path| std::fs::read(path).ok()) {
        fonts.font_data.insert("consolas".into(), Arc::new(egui::FontData::from_owned(consolas)));
        flicker.insert(0, "consolas".into());
    }
    fonts.families.insert(FontFamily::Name("glitch".into()), flicker);
    // Japanese, Korean and Chinese are drawn by a font of the system's, behind Coolvetica, which keeps the Latin
    // letters and the digits. Such a font is tens of megabytes, so only the one in use is read.
    let wanted = lang::now().fonts;
    if !wanted.is_empty() {
        let Some((font, index)) = wanted.iter().find_map(|(path, index)| Some((std::fs::read(path).ok()?, *index))) else { return false };
        fonts.font_data.insert("language".into(), Arc::new(egui::FontData { index, ..egui::FontData::from_owned(font) }));
        for family in fonts.families.values_mut() {
            family.insert(1, "language".into());
        }
    }
    ctx.set_fonts(fonts);
    true
}

/// Fonts, colours and spacing for egui's own widgets, and the answer `calm` gives.
pub fn style(ctx: &egui::Context) {
    CALM.store(reduced_motion(), Relaxed);
    // A language of the system's that cannot be drawn here is not one to start in.
    if !fonts(ctx) {
        lang::set("en");
        fonts(ctx);
    }

    ctx.all_styles_mut(|style| {
        use egui::TextStyle::*;
        style.text_styles = [
            (Body, FontId::proportional(15.0)),
            (Button, FontId::proportional(15.0)),
            (Small, FontId::proportional(13.0)),
            (Heading, FontId::proportional(28.0)),
            (Monospace, FontId::monospace(13.0)),
        ]
        .into();
        style.spacing.item_spacing = vec2(8.0, 8.0);

        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = GROUND;
        v.window_fill = RAISED;
        v.window_stroke = Stroke::new(1.0_f32, LINE);
        v.extreme_bg_color = WELL;
        v.hyperlink_color = INK;
        v.selection.bg_fill = DOCK_ACTIVE;
        v.selection.stroke = Stroke::new(1.0_f32, INK);
        v.widgets.noninteractive.fg_stroke.color = INK;
        v.widgets.noninteractive.bg_stroke.color = LINE;
        let states = [
            (&mut v.widgets.inactive, RAISED, LINE),
            (&mut v.widgets.hovered, RAISED_LIT, MUTED),
            (&mut v.widgets.active, RAISED_LIT, INK),
            (&mut v.widgets.open, RAISED_LIT, MUTED),
        ];
        for (state, fill, outline) in states {
            state.weak_bg_fill = fill;
            state.bg_fill = fill;
            // A widget with keyboard focus is drawn as active, so its outline is also the focus ring.
            state.bg_stroke = Stroke::new(1.0_f32, outline);
            state.fg_stroke.color = INK;
            state.corner_radius = 9.into();
            state.expansion = 0.0;
        }
    });
}

/// Moves a remembered number toward `to` a little each frame, quickly at first and slowing as it arrives, and
/// asks for another frame until it is there. The first time `id` is seen the number starts at `from`. Every
/// transition in the app is this, which is why they all feel alike and none has to finish before the next.
pub fn glide(ctx: &egui::Context, id: Id, from: f32, to: f32) -> f32 {
    // After a pause between frames the step is capped, or the number would jump the whole way at once.
    let step = 1.0 - (-ctx.input(|i| i.stable_dt).min(0.05) * 16.0).exp();
    let now = ctx.data_mut(|d| {
        let value = d.get_temp_mut_or(id, from);
        *value += (to - *value) * step;
        if (to - *value).abs() < 0.004 {
            *value = to;
        }
        *value
    });
    if now != to {
        ctx.request_repaint();
    }
    now
}

/// `glide` for something that travels across the window, which stays where it belongs when less motion is asked for.
pub fn slide(ctx: &egui::Context, id: Id, from: f32, to: f32) -> f32 {
    if calm() { to } else { glide(ctx, id, from, to) }
}

/// Sample moving type along its path and soften the trailing edges of panels. Reuse
/// the laid-out glyphs; never replay the widgets, hit tests, or large device meshes.
pub fn with_trail<R>(ui: &mut Ui, trail: Vec2, draw: impl FnOnce(&mut Ui) -> R) -> R {
    use egui::Shape;
    if calm() || trail.length_sq() < 1.0 {
        return draw(ui);
    }
    let layer = ui.layer_id();
    let first = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx());
    let result = draw(ui);
    let trail = trail * (18.0 / trail.length()).min(1.0);
    let strength = (trail.length() / 10.0).min(1.0);
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(layer);
        for i in first.0..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(i), |entry| {
                let mut samples = match &entry.shape {
                    Shape::Text(text) if text.galley.size().x >= 32.0 => (1..=5)
                        .map(|n| {
                            let mut echo = text.clone();
                            echo.pos += trail * (n as f32 / 5.0);
                            echo.opacity_factor *= strength * (6 - n) as f32 * 0.022;
                            Shape::Text(echo)
                        })
                        .collect::<Vec<_>>(),
                    Shape::Rect(panel) if panel.rect.width() >= 70.0 && panel.fill.a() > 0 && panel.blur_width == 0.0 => {
                        let tint = VIOLET.gamma_multiply(0.18 * strength * panel.fill.a() as f32 / 255.0);
                        let tail = panel.rect.union(panel.rect.translate(trail));
                        vec![egui::epaint::RectShape::filled(tail, panel.corner_radius, tint).with_blur_width(12.0).into()]
                    }
                    _ => return,
                };
                samples.push(std::mem::replace(&mut entry.shape, Shape::Noop));
                entry.shape = Shape::Vec(samples);
            });
        }
    });
    result
}

/// A soft rim in the mark's own violet and pink.
pub fn dock_glow(painter: &egui::Painter, rect: Rect, strength: f32) {
    for (offset, x) in [(-3, 0.1), (3, 0.9)] {
        let color = mark_colour(x, 0.15, 0.0).gamma_multiply(0.65 * strength);
        let glow = egui::epaint::Shadow { offset: [offset, 0], blur: 14, spread: 1, color };
        painter.add(glow.as_shape(rect, 20.0));
    }
}

/// 0 to 1, fast at first and slowing to a stop.
pub fn ease_out(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}

/// How far a widget is into being pointed at and into being pressed, each 0 to 1.
pub fn feel(ui: &Ui, response: &Response) -> (f32, f32) {
    if response.clicked() {
        // A click too quick to be seen still shows: the release starts from fully pressed.
        ui.data_mut(|d| d.insert_temp(response.id.with("press"), 1.0_f32));
    }
    let hover = glide(ui.ctx(), response.id.with("hover"), 0.0, f32::from(response.hovered() || response.has_focus()));
    let press = glide(ui.ctx(), response.id.with("press"), 0.0, f32::from(response.is_pointer_button_down_on()));
    (hover, if calm() { 0.0 } else { press })
}

/// The colour of Lore's mark at a point of the unit square, `t` seconds into its drift.
pub fn mark_colour(x: f32, y: f32, t: f32) -> Color32 {
    let [r, g, b] = logo::color(x, y, t).map(|c| (c * 255.0) as u8);
    Color32::from_rgb(r, g, b)
}

// Pull the pink stops toward violet, retaining enough light for type on graphite.
fn accent(phase: f32) -> Color32 {
    mark_colour(phase / 0.55, 0.0, 0.0).lerp_to_gamma(VIOLET, 0.30).lerp_to_gamma(INK, 0.27)
}

fn phase(ctx: &egui::Context) -> f32 {
    if calm() { 0.0 } else { ctx.input(|i| (-i.time / 8.0).rem_euclid(1.0) as f32) }
}

/// One repeating ramp for all the rounded controls. Only the UVs move each frame.
pub fn accent_fill(painter: &egui::Painter, rect: Rect, radius: impl Into<egui::CornerRadius>, strength: f32) {
    if strength <= 0.0 || !painter.is_visible() || !painter.clip_rect().intersects(rect) {
        return;
    }
    let ctx = painter.ctx();
    let id = Id::new("lore accent");
    let texture = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
        let pixels = (0..256).map(|n| accent((n as f32 + 0.5) / 256.0)).collect();
        let image = egui::ColorImage { size: [256, 1], pixels };
        let made = ctx.load_texture("lore accent", image, egui::TextureOptions::LINEAR_REPEAT);
        ctx.data_mut(|d| d.insert_temp(id, made.clone()));
        made
    });
    let uv = Rect::from_min_size(pos2(phase(ctx), 0.0), vec2(0.55, 1.0));
    painter.add(egui::epaint::RectShape::filled(rect, radius, Color32::WHITE.gamma_multiply(strength)).with_texture(texture.id(), uv));
}

/// Colour the laid-out glyphs, preserving kerning, wrapping and fallback fonts.
pub fn accent_text(ctx: &egui::Context, mut text: Arc<egui::Galley>) -> Arc<egui::Galley> {
    let start = phase(ctx);
    let width = text.size().x.max(1.0);
    for row in &mut Arc::make_mut(&mut text).rows {
        for vertex in &mut row.visuals.mesh.vertices {
            vertex.color = accent(start + 0.55 * vertex.pos.x / width);
        }
    }
    text
}

/// The outline a widget wears while the keyboard is on it.
pub fn ring(ui: &Ui, rect: Rect, radius: f32, response: &Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), radius + 2.0, Stroke::new(1.5_f32, INK), StrokeKind::Outside);
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Plain,
    /// The one thing the page most wants pressed.
    Primary,
    /// No fill until it is pointed at.
    Quiet,
}

/// How much room an icon takes in front of a button's or chip's words.
const LEAD: f32 = 20.0;

pub fn button(ui: &mut Ui, icon: Option<Icon>, text: &str, kind: Kind) -> Response {
    let words = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(15.0), INK).size().x;
    let (id, rect) = ui.allocate_space(vec2(words + 28.0 + if icon.is_some() { LEAD } else { 0.0 }, 34.0));
    button_at(ui, rect, id, icon, text, kind)
}

/// A button that lightens as the pointer arrives and shrinks a touch while it is held.
pub fn button_at(ui: &Ui, rect: Rect, id: Id, icon: Option<Icon>, text: &str, kind: Kind) -> Response {
    let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    let (hover, press) = feel(ui, &response);
    let (fill, ink) = match kind {
        Kind::Plain => (RAISED.lerp_to_gamma(RAISED_LIT, hover), INK),
        Kind::Primary => (Color32::TRANSPARENT, GROUND),
        Kind::Quiet => (RAISED.gamma_multiply(hover), MUTED.lerp_to_gamma(INK, hover)),
    };
    let rect = rect.shrink(1.5 * press);
    if kind == Kind::Primary {
        if hover > 0.0 {
            dock_glow(ui.painter(), rect, 0.52 * hover);
        }
        accent_fill(ui.painter(), rect, 9.0, 1.0);
        ui.painter().rect_filled(rect, 9.0, INK.gamma_multiply(0.18 * hover));
    } else {
        ui.painter().rect_filled(rect, 9.0, fill);
        accent_fill(ui.painter(), rect, 9.0, 0.12 * hover);
    }
    ring(ui, rect, 9.0, &response);
    labelled(ui, rect, icon, text, 15.0, ink);
    response
}

/// Paints an icon, if there is one, and then the words, the two centred together in `rect`.
fn labelled(ui: &Ui, rect: Rect, icon: Option<Icon>, text: &str, size: f32, ink: Color32) {
    let words = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(size), ink);
    let lead = if icon.is_some() { LEAD } else { 0.0 };
    let left = rect.center().x - (words.size().x + lead) / 2.0;
    if let Some(icon) = icon {
        paint_icon(ui, pos2(left + 6.5, rect.center().y), icon, ink, 1.0);
    }
    ui.painter().galley(pos2(left + lead, rect.center().y - words.size().y / 2.0), words, ink);
}

/// One of a row of choices, filled while it is the one chosen.
pub fn chip(ui: &mut Ui, icon: Option<Icon>, text: &str, chosen: bool) -> Response {
    let words = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(14.0), INK).size().x;
    let (id, rect) = ui.allocate_space(vec2(words + 26.0 + if icon.is_some() { LEAD } else { 0.0 }, 30.0));
    let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, chosen, text));
    let (hover, press) = feel(ui, &response);
    let on = glide(ui.ctx(), id.with("chosen"), f32::from(chosen), f32::from(chosen));
    let rect = rect.shrink(1.5 * press);
    ui.painter().rect(rect, 15.0, RAISED.gamma_multiply(hover), Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
    accent_fill(ui.painter(), rect, 15.0, on);
    ring(ui, rect, 15.0, &response);
    labelled(ui, rect, icon, text, 14.0, MUTED.lerp_to_gamma(INK, hover).lerp_to_gamma(GROUND, on));
    response
}

#[derive(Clone, Copy)]
pub enum Icon {
    Rows,
    Grid,
    Sliders,
    Info,
    Close,
    Check,
    Search,
    Plus,
    /// A clipboard.
    Paste,
    Warning,
    /// The three ways a macro runs: once per press, again and again while held, started and stopped.
    Once,
    Repeat,
    Switch,
    Lock,
    /// An arrow up out of a tray: save it to send to someone.
    Share,
    /// A chevron: move it back one place.
    Left,
    /// A dot: record.
    Record,
    /// A pencil: change it.
    Edit,
    /// An arrow down into a tray: how often it has been added.
    Download,
    /// Two arrows that point away from each other: snap tap, between two keys that oppose each other.
    Snap,
    /// A keyboard: show or hide the one under the library.
    Keys,
    /// A drawing pin: keep it at the top of the list. Filled in once it is pinned.
    Pin,
    Pinned,
    /// Three dots: the things done to a macro now and then, behind one button.
    More,
    /// A crosshair: the Grind page.
    Target,
    /// A triangle pointing right: start.
    Play,
    /// A square: stop.
    Stop,
}

/// Draws an icon about 13 points across, centred on `at`, all in one stroke weight. `drawn` 0 to 1 is how much
/// of a check mark is there yet: it is drawn in when something is added.
pub fn paint_icon(ui: &Ui, at: Pos2, icon: Icon, ink: Color32, drawn: f32) {
    let painter = ui.painter();
    let stroke = Stroke::new(1.6_f32, ink);
    let line = |from: (f32, f32), to: (f32, f32)| {
        painter.line_segment([at + vec2(from.0, from.1), at + vec2(to.0, to.1)], stroke);
    };
    match icon {
        Icon::Rows => [-4.5, 0.0, 4.5].into_iter().for_each(|y| line((-6.0, y), (6.0, y))),
        Icon::More => {
            for x in [-4.5, 0.0, 4.5] {
                painter.circle_filled(at + vec2(x, 0.0), 1.4, ink);
            }
        }
        Icon::Grid => {
            for (x, y) in [(-3.75, -3.75), (3.75, -3.75), (-3.75, 3.75), (3.75, 3.75)] {
                painter.rect_stroke(Rect::from_center_size(at + vec2(x, y), Vec2::splat(5.0)), 1.5, stroke, StrokeKind::Middle);
            }
        }
        Icon::Sliders => {
            for (y, knob) in [(-3.5, 2.5), (3.5, -2.5)] {
                line((-6.0, y), (6.0, y));
                painter.circle_filled(at + vec2(knob, y), 2.6, ink);
            }
        }
        Icon::Info => {
            painter.circle_stroke(at, 6.5, stroke);
            painter.circle_filled(at + vec2(0.0, -2.7), 0.9, ink);
            line((0.0, 0.0), (0.0, 3.2));
        }
        Icon::Close => {
            line((-4.0, -4.0), (4.0, 4.0));
            line((-4.0, 4.0), (4.0, -4.0));
        }
        Icon::Search => {
            painter.circle_stroke(at + vec2(-1.5, -1.5), 4.5, stroke);
            line((2.0, 2.0), (6.0, 6.0));
        }
        Icon::Plus => {
            line((-5.0, 0.0), (5.0, 0.0));
            line((0.0, -5.0), (0.0, 5.0));
        }
        Icon::Target => {
            painter.circle_stroke(at, 4.8, stroke);
            painter.circle_filled(at, 1.3, ink);
            for (x, y) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                line((x * 3.0, y * 3.0), (x * 7.0, y * 7.0));
            }
        }
        Icon::Play => {
            let points = vec![at + vec2(-3.5, -5.5), at + vec2(5.5, 0.0), at + vec2(-3.5, 5.5)];
            painter.add(egui::Shape::convex_polygon(points, ink, Stroke::NONE));
        }
        Icon::Stop => {
            painter.rect_filled(Rect::from_center_size(at, Vec2::splat(9.5)), 2.0, ink);
        }
        Icon::Paste => {
            painter.rect_stroke(Rect::from_center_size(at + vec2(0.0, 0.8), vec2(10.0, 11.5)), 2.0, stroke, StrokeKind::Middle);
            painter.rect_filled(Rect::from_center_size(at + vec2(0.0, -5.2), vec2(5.5, 3.0)), 1.0, ink);
        }
        Icon::Warning => {
            painter.add(egui::Shape::closed_line(vec![at + vec2(0.0, -5.8), at + vec2(6.3, 5.0), at + vec2(-6.3, 5.0)], stroke));
            line((0.0, -1.8), (0.0, 1.4));
            painter.circle_filled(at + vec2(0.0, 3.2), 0.9, ink);
        }
        Icon::Once => {
            // An arrow that runs into a stop.
            line((-6.0, 0.0), (2.5, 0.0));
            line((-0.5, -3.2), (2.7, 0.0));
            line((-0.5, 3.2), (2.7, 0.0));
            line((5.8, -4.2), (5.8, 4.2));
        }
        Icon::Repeat => {
            // Most of a circle, with an arrowhead where it ends.
            let around = (2..=16).map(|n| at + egui::Vec2::angled((n as f32 * 20.0).to_radians()) * 5.0).collect();
            painter.add(egui::Shape::line(around, stroke));
            line((3.83, -3.21), (3.83, -6.8));
            line((3.83, -3.21), (0.3, -3.8));
        }
        Icon::Switch => {
            painter.rect_stroke(Rect::from_center_size(at, vec2(13.0, 8.0)), 4.0, stroke, StrokeKind::Middle);
            painter.circle_filled(at + vec2(2.5, 0.0), 1.9, ink);
        }
        Icon::Snap => {
            for (y, way) in [(-3.0, 1.0), (3.0, -1.0)] {
                line((-5.5, y), (5.5, y));
                line((5.5 * way, y), (2.5 * way, y - 2.6));
                line((5.5 * way, y), (2.5 * way, y + 2.6));
            }
        }
        Icon::Pin | Icon::Pinned => {
            // Its head, the collar under that, and the point.
            let head = Rect::from_min_max(at + vec2(-2.6, -6.0), at + vec2(2.6, -2.0));
            let collar = [(-2.6, -2.0), (2.6, -2.0), (4.8, 0.8), (-4.8, 0.8)].map(|(x, y)| at + vec2(x, y));
            if matches!(icon, Icon::Pinned) {
                painter.rect_filled(head, 1.0, ink);
                painter.add(egui::Shape::convex_polygon(collar.to_vec(), ink, egui::Stroke::NONE));
            }
            painter.rect_stroke(head, 1.0, stroke, StrokeKind::Middle);
            painter.add(egui::Shape::closed_line(collar.to_vec(), stroke));
            line((0.0, 0.8), (0.0, 6.2));
        }
        Icon::Keys => {
            painter.rect_stroke(Rect::from_center_size(at, vec2(14.0, 10.0)), 2.5, stroke, StrokeKind::Middle);
            for x in [-3.6, 0.0, 3.6] {
                painter.circle_filled(at + vec2(x, -1.6), 0.9, ink);
            }
            line((-3.0, 2.0), (3.0, 2.0));
        }
        Icon::Download => {
            line((0.0, -6.0), (0.0, 2.0));
            line((-3.2, -1.2), (0.0, 2.0));
            line((3.2, -1.2), (0.0, 2.0));
            painter.add(egui::Shape::line(vec![at + vec2(-5.5, 1.0), at + vec2(-5.5, 5.5), at + vec2(5.5, 5.5), at + vec2(5.5, 1.0)], stroke));
        }
        Icon::Share => {
            line((0.0, -6.0), (0.0, 2.0));
            line((-3.2, -2.8), (0.0, -6.0));
            line((3.2, -2.8), (0.0, -6.0));
            painter.add(egui::Shape::line(vec![at + vec2(-5.5, 1.0), at + vec2(-5.5, 5.5), at + vec2(5.5, 5.5), at + vec2(5.5, 1.0)], stroke));
        }
        Icon::Record => {
            painter.circle_stroke(at, 5.8, stroke);
            painter.circle_filled(at, 3.2, ink);
        }
        Icon::Left => {
            line((2.2, -4.5), (-2.3, 0.0));
            line((-2.3, 0.0), (2.2, 4.5));
        }
        Icon::Edit => {
            // A pencil leaning right, point down at the bottom left.
            line((-5.0, 5.0), (-4.2, 1.8));
            line((-5.0, 5.0), (-1.8, 4.2));
            line((-4.2, 1.8), (2.8, -5.2));
            line((-1.8, 4.2), (5.2, -2.8));
            line((2.8, -5.2), (5.2, -2.8));
            line((1.0, -3.4), (3.4, -1.0));
        }
        Icon::Lock => {
            painter.rect_stroke(Rect::from_center_size(at + vec2(0.0, 2.3), vec2(10.0, 7.5)), 1.5, stroke, StrokeKind::Middle);
            let shackle = (0..=6).map(|n| at + vec2(0.0, -1.5) - egui::Vec2::angled((n as f32 * 30.0).to_radians()) * 3.2).collect();
            painter.add(egui::Shape::line(shackle, stroke));
        }
        Icon::Check => {
            // The short stroke, then the long one.
            let (start, turn, end) = ((-5.0, 0.5), (-1.5, 4.0), (5.5, -4.0));
            let part = |from: (f32, f32), to: (f32, f32), done: f32| (from.0 + (to.0 - from.0) * done, from.1 + (to.1 - from.1) * done);
            line(start, part(start, turn, (drawn / 0.35).min(1.0)));
            if drawn > 0.35 {
                line(turn, part(turn, end, ((drawn - 0.35) / 0.65).min(1.0)));
            }
        }
    }
}

/// The blue tick that follows the name of an author Discovery vouches for.
pub fn paint_tick(ui: &Ui, at: Pos2) {
    ui.painter().circle_filled(at, 6.5, BLUE);
    let stroke = Stroke::new(1.5_f32, Color32::WHITE);
    ui.painter().add(egui::Shape::line(vec![at + vec2(-2.9, 0.2), at + vec2(-0.9, 2.3), at + vec2(3.0, -2.2)], stroke));
}

/// A round button that is only an icon. `label` is what a screen reader calls it.
pub fn icon_button_at(ui: &Ui, rect: Rect, id: Id, icon: Icon, label: &str) -> Response {
    let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let (hover, press) = feel(ui, &response);
    let rect = rect.shrink(1.5 * press);
    ui.painter().rect_filled(rect, rect.height() / 2.0, RAISED_LIT.gamma_multiply(hover));
    ring(ui, rect, rect.height() / 2.0, &response);
    paint_icon(ui, rect.center(), icon, MUTED.lerp_to_gamma(INK, hover), 1.0);
    response
}

/// A switch. It reports a change the way a checkbox does.
pub fn toggle_at(ui: &Ui, rect: Rect, id: Id, on: &mut bool, label: &str) -> Response {
    let mut response = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, label));
    let (hover, press) = feel(ui, &response);
    let how_on = slide(ui.ctx(), id.with("on"), f32::from(*on), f32::from(*on));
    let radius = rect.height() / 2.0;
    let off = LINE.lerp_to_gamma(RAISED_LIT, hover);
    ui.painter().rect_filled(rect, radius, off);
    accent_fill(ui.painter(), rect, radius, how_on);
    ring(ui, rect, radius, &response);
    // Stretch during the slide, then pull back into a circle.
    let spread = 5.0 * press + 24.0 * how_on * (1.0 - how_on);
    let (x, half) = (egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on), radius - 3.5);
    let knob = Rect::from_min_max(
        pos2(x - half - spread * how_on, rect.center().y - half),
        pos2(x + half + spread * (1.0 - how_on), rect.center().y + half),
    );
    ui.painter().rect_filled(knob, half, INK.lerp_to_gamma(GROUND, how_on));
    response
}

/// A list that drops open under a field showing the choice made. The field sinks a touch while it is pressed and
/// its chevron turns as the list unrolls; the list fades in as it grows to its height, and rolls back up when a
/// choice is made or anything else is clicked. `picture` gives a choice's picture to draw in front of its name.
/// Returns the choice picked this frame.
pub fn dropdown_at(
    ui: &Ui,
    rect: Rect,
    id: Id,
    chosen: &str,
    choices: &[&'static str],
    picture: impl Fn(&str) -> Option<egui::TextureId>,
) -> Option<&'static str> {
    const ITEM: f32 = 36.0;
    const SHOWN: usize = 8;
    let open_id = id.with("open");
    let mut open = ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, chosen));
    if response.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id.with("press"), 1.0_f32));
    }
    // This list moves even when the system asks for less motion: it was asked for, and without it a pick looked
    // like nothing had happened.
    let hover = glide(ui.ctx(), id.with("hover"), 0.0, f32::from(response.hovered() || response.has_focus()));
    let press = glide(ui.ctx(), id.with("press"), 0.0, f32::from(response.is_pointer_button_down_on()));
    let unrolled = glide(ui.ctx(), id.with("unrolled"), 0.0, f32::from(open));
    // A flash of the accent across the field when a new choice lands in it.
    let flash = glide(ui.ctx(), id.with("flash"), 0.0, 0.0);
    let field = rect.shrink(2.5 * press);
    ui.painter().rect(field, 10.0, RAISED.lerp_to_gamma(RAISED_LIT, hover.max(0.6 * unrolled)), Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
    accent_fill(ui.painter(), field, 10.0, (0.12 * hover.max(unrolled)).max(0.55 * flash));
    ring(ui, field, 10.0, &response);
    // One choice, drawn with `painter`: the field's, or the list's own above the page.
    let row = |painter: &egui::Painter, rect: Rect, name: &str, ink: Color32| {
        let mut left = rect.left() + 12.0;
        let icon = Rect::from_center_size(pos2(left + 13.0, rect.center().y), Vec2::splat(26.0));
        match picture(name) {
            Some(texture) => {
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.image(texture, icon, uv, Color32::WHITE);
                left = icon.right() + 10.0;
            }
            None => {
                // Random, or a weapon with no picture: its first letter on a disc, so the names still line up.
                painter.circle_filled(icon.center(), 11.0, LINE);
                let letter = name.chars().next().map(String::from).unwrap_or_default();
                painter.text(
                    icon.center(),
                    Align2::CENTER_CENTER,
                    if name == "Random" { "?".into() } else { letter },
                    FontId::proportional(12.0),
                    INK,
                );
                left = icon.right() + 10.0;
            }
        }
        let words = painter.with_clip_rect(rect.with_min_x(left).with_max_x(rect.right() - 30.0).intersect(painter.clip_rect()));
        words.text(pos2(left, rect.center().y), Align2::LEFT_CENTER, name, FontId::proportional(14.5), ink);
    };
    row(ui.painter(), field, chosen, INK);
    // The chevron turns from pointing down to pointing up as the list opens.
    let tip = pos2(field.right() - 18.0, field.center().y);
    let turn = std::f32::consts::PI * unrolled;
    let arm = |x: f32, y: f32| tip + Vec2::new(x * turn.cos() - y * turn.sin(), x * turn.sin() + y * turn.cos());
    let stroke = Stroke::new(1.6_f32, MUTED.lerp_to_gamma(INK, hover.max(unrolled)));
    ui.painter().add(egui::Shape::line(vec![arm(-4.5, -2.2), arm(0.0, 2.3), arm(4.5, -2.2)], stroke));

    let mut picked = None;
    if unrolled > 0.0 {
        // Under the field when the list fits there, else over it, wherever there is more room.
        let screen = ui.ctx().screen_rect();
        let (below, above) = (screen.bottom() - rect.bottom() - 16.0, rect.top() - screen.top() - 16.0);
        let full = ITEM * choices.len().min(SHOWN) as f32 + 12.0;
        let up = below < full && above > below;
        let full = full.min(if up { above } else { below }).max(ITEM * 2.0 + 12.0);
        let height = full * ease_out(unrolled);
        // It drops a little way as it opens, and lifts back as it closes.
        let drift = 10.0 * (1.0 - unrolled);
        let (at, pivot) = if up {
            (rect.left_top() - vec2(0.0, 6.0 - drift), Align2::LEFT_BOTTOM)
        } else {
            (rect.left_bottom() + vec2(0.0, 6.0 - drift), Align2::LEFT_TOP)
        };
        let area =
            egui::Area::new(id.with("list")).order(egui::Order::Foreground).fixed_pos(at).pivot(pivot).constrain(false).interactable(open).show(
                ui.ctx(),
                |ui| {
                    ui.set_opacity(unrolled.min(1.0));
                    let frame = egui::Frame::new()
                        .fill(CHROME)
                        .stroke(Stroke::new(1.0_f32, LINE))
                        .corner_radius(12)
                        .inner_margin(egui::Margin::same(6))
                        .shadow(egui::epaint::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(140) });
                    frame.show(ui, |ui| {
                        ui.set_width(rect.width() - 12.0);
                        let inside = (height - 12.0).max(0.0);
                        let list = egui::ScrollArea::vertical().id_salt(id.with("scroll")).min_scrolled_height(inside).max_height(inside);
                        list.show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for (n, choice) in choices.iter().enumerate() {
                                let (item, _) = ui.allocate_exact_size(vec2(ui.available_width(), ITEM), Sense::hover());
                                let one = ui.interact(item, id.with(("choice", n)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                                one.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, *choice == chosen, *choice));
                                let lit = glide(ui.ctx(), one.id.with("hover"), 0.0, f32::from(one.hovered()));
                                if *choice == chosen {
                                    accent_fill(ui.painter(), item, 8.0, 0.22);
                                }
                                ui.painter().rect_filled(item, 8.0, RAISED_LIT.gamma_multiply(lit));
                                row(ui.painter(), item, choice, if *choice == chosen || lit > 0.5 { INK } else { MUTED.lerp_to_gamma(INK, 0.6) });
                                if *choice == chosen {
                                    paint_icon(ui, pos2(item.right() - 16.0, item.center().y), Icon::Check, INK, 1.0);
                                }
                                if one.clicked() {
                                    picked = Some(*choice);
                                }
                            }
                        });
                    });
                },
            );
        // Anything clicked outside the field and the list rolls it back up.
        let outside = ui.input(|i| i.pointer.any_click()) && !response.hovered() && !area.response.hovered();
        if picked.is_some() || (open && outside && !response.clicked()) {
            open = false;
        }
        if picked.is_some_and(|choice| choice != chosen) {
            ui.data_mut(|d| d.insert_temp(id.with("flash"), 1.0_f32));
            ui.ctx().request_repaint();
        }
    }
    ui.data_mut(|d| d.insert_temp(open_id, open));
    picked
}

const KEY_TEXT: f32 = 13.0;

/// How wide the cap for a key with this name is.
pub fn key_width(ui: &Ui, text: &str) -> f32 {
    (ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(KEY_TEXT), INK).size().x + 18.0).max(30.0)
}

/// A key drawn as a key: a cap sitting on a darker lip. `down` 0 to 1 sinks the cap onto the lip, and `lit`
/// 0 to 1 lights it.
fn paint_key(painter: &egui::Painter, rect: Rect, text: &str, down: f32, lit: f32) {
    painter.rect_filled(rect, 6.0, Color32::BLACK);
    let cap = Rect::from_min_max(rect.min + vec2(0.0, 2.0 * down), rect.max - vec2(0.0, 2.0 * (1.0 - down)));
    painter.rect_filled(cap, 6.0, RAISED_LIT);
    accent_fill(painter, cap, 6.0, lit);
    painter.text(cap.center(), Align2::CENTER_CENTER, text, FontId::proportional(KEY_TEXT), if lit > 0.5 { GROUND } else { INK });
}

/// Extrude a key from its socket, catching light on the bevel and on the exposed front wall.
/// `down` sinks the cap back into the socket. Returns the face for the legend and its ink.
#[allow(clippy::too_many_arguments)]
pub fn paint_cap(
    painter: &egui::Painter,
    rect: Rect,
    round: egui::CornerRadius,
    tall: f32,
    down: f32,
    lit: f32,
    hover: f32,
    glow: Color32,
) -> (Rect, Color32) {
    let face = Color32::from_rgb(43, 43, 49).lerp_to_gamma(Color32::from_rgb(78, 73, 96), hover);
    let shadow = egui::epaint::Shadow { offset: [0, 3], blur: 6, spread: 0, color: Color32::from_black_alpha(145) };
    painter.add(shadow.as_shape(rect, round));
    let shade = face.lerp_to_gamma(Color32::BLACK, 0.55).lerp_to_gamma(glow, 0.65 * lit.max(hover));
    let cap = Rect::from_min_max(rect.min + vec2(0.0, tall * down), rect.max - vec2(0.0, tall * (1.0 - down)));
    painter.rect_filled(rect.with_min_y(cap.top()), round, shade);
    if tall * (1.0 - down) > 4.5 {
        let lip = rect.with_min_y(cap.center().y).with_max_y(rect.bottom() - 2.0);
        painter.rect_filled(lip, round, shade.lerp_to_gamma(GROUND, 0.42));
    }
    let edge = face.lerp_to_gamma(Color32::WHITE, 0.14 + 0.22 * hover);
    painter.rect_filled(cap, round, edge);
    let inset = (cap.height() * 0.05).clamp(0.75, 1.25);
    let top = cap.shrink2(vec2(inset, 0.0)).with_min_y(cap.top() + 1.0);
    painter.rect_filled(top, round, face);
    accent_fill(painter, top, round, lit);
    let inset = f32::from(round.sw).min(top.width() * 0.4);
    painter.hline(top.x_range().shrink(inset), top.bottom() - 0.5, Stroke::new(1.0_f32, Color32::from_black_alpha(40)));
    (cap, if lit > 0.5 { GROUND } else { MUTED.lerp_to_gamma(INK, hover) })
}

/// A key cap that can be pressed, for the key that fires a macro. While `waiting` for the new key its outline
/// breathes.
pub fn key_button_at(ui: &Ui, rect: Rect, id: Id, text: &str, waiting: bool) -> Response {
    let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
    let (hover, press) = feel(ui, &response);
    paint_key(ui.painter(), rect, text, press, 0.14 * hover);
    if waiting {
        let breath = if calm() { 1.0 } else { 0.6 + 0.4 * (ui.input(|i| i.time) * 5.0).sin() as f32 };
        ui.painter().rect_stroke(rect.expand(2.0), 8.0, Stroke::new(1.5_f32, INK.gamma_multiply(breath)), StrokeKind::Outside);
        ui.ctx().request_repaint();
    }
    ring(ui, rect, 6.0, &response);
    response
}

/// A key cap that is only a picture.
pub fn key_at(ui: &Ui, rect: Rect, text: &str) {
    paint_key(ui.painter(), rect, text, 0.0, 0.0);
}

/// How many seconds the pointer has been over the thing called `id`, for a preview that starts when it arrives.
pub fn hover_time(ui: &Ui, id: Id, hovered: bool) -> Option<f32> {
    let now = ui.input(|i| i.time);
    if hovered && !calm() {
        ui.ctx().request_repaint();
        Some((now - ui.data_mut(|d| *d.get_temp_mut_or(id, now))) as f32)
    } else {
        ui.data_mut(|d| d.remove::<f64>(id));
        None
    }
}

/// How far apart the background marks sit, in points: two to a cell, staggered.
const TILE: f32 = 150.0;
/// Cells along each side of the texture before the pattern repeats: wide enough that which marks are in colour
/// does not show a grid.
const CELLS: usize = 4;
const SPAN: f32 = TILE * CELLS as f32;

/// Change course on navigation without resetting the pattern's position.
#[derive(Default)]
pub struct MonogramDrift {
    course: usize,
    offset: Vec2,
}

impl MonogramDrift {
    // Points per second. Diagonals travel at roughly the same speed as vertical passes.
    const COURSES: [Vec2; 7] = [Vec2::ZERO, vec2(7.0, 7.0), vec2(-7.0, 7.0), vec2(7.0, -7.0), vec2(-7.0, -7.0), vec2(0.0, 10.0), vec2(0.0, -10.0)];

    pub fn next_page(&mut self) {
        let count = Self::COURSES.len();
        let roll = RandomState::new().hash_one(0_u8) as usize;
        self.course = (self.course + 1 + roll % (count - 1)) % count;
    }

    pub fn advance(&mut self, dt: f32) -> Vec2 {
        // Wrap by the entire texture, not one cell: the coloured marks vary between cells.
        self.offset += Self::COURSES[self.course] * dt.min(0.125);
        self.offset.x %= SPAN;
        self.offset.y %= SPAN;
        self.offset
    }
}

/// One continuous texture, independent of the scrolling cards and their contents.
pub fn monogram(ctx: &egui::Context, rect: Rect, offset: Vec2) -> egui::Shape {
    let id = Id::new("monogram");
    let texture = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
        let made = ctx.load_texture("monogram", monogram_tile(), egui::TextureOptions::LINEAR_REPEAT);
        ctx.data_mut(|d| d.insert_temp(id, made.clone()));
        made
    });
    let uv = Rect::from_min_max((rect.min - offset) / SPAN, (rect.max - offset) / SPAN);
    egui::epaint::RectShape::filled(rect, 0, Color32::WHITE.gamma_multiply(0.26)).with_texture(texture.id(), uv).into()
}

/// The pattern's texture, at one and a half times the size it is shown, already as faint as it is drawn. About
/// three marks in eight take the logo's gradient; which ones is fixed, so the mix is the same every time.
fn monogram_tile() -> egui::ColorImage {
    const SCALE: f32 = 1.5;
    let n = (TILE * CELLS as f32 * SCALE) as usize;
    let (cell, mut pixels) = (TILE * SCALE, vec![Color32::TRANSPARENT; n * n]);
    let mark = cell * 0.32;
    for k in 0..CELLS * CELLS * 2 {
        let (row, column, second) = (k / 2 / CELLS, k / 2 % CELLS, k % 2 == 1);
        let at = if second { 0.75 } else { 0.25 };
        let (left, top) = ((column as f32 + at) * cell - mark / 2.0, (row as f32 + at) * cell - mark / 2.0);
        // Knuth's multiplicative hash: a spread that looks random without a random number crate.
        let coloured = (k as u32).wrapping_mul(2_654_435_761) >> 29 < 3;
        for bar in logo::bars(13, logo::BROKEN) {
            let (x0, x1) = ((left + bar.x0 * mark).round() as usize, (left + bar.x1 * mark).round() as usize);
            let (y0, y1) = ((top + bar.y0 * mark).round() as usize, (top + bar.y1 * mark).round() as usize);
            for y in y0..y1.min(n) {
                for x in x0..x1.min(n) {
                    pixels[y * n + x] = if coloured {
                        let [r, g, b] = logo::color((x as f32 - left) / mark, (y as f32 - top) / mark, 0.0);
                        // Stronger than the white ones, as purple on near black is the dimmer of the two.
                        Color32::from_rgba_unmultiplied((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8, 16)
                    } else {
                        Color32::from_white_alpha(7)
                    };
                }
            }
        }
    }
    egui::ColorImage { size: [n, n], pixels }
}

/// Points of dotted line for each millisecond of a wait: a second is 100 points, and there is a dot every 50 ms.
const PER_MS: f32 = 0.1;
/// The longest a wait's line is drawn, 1.6 seconds of it. A longer wait still says its full length above it.
const LONGEST: f32 = 160.0;
/// The break a preview takes between runs of a macro that runs once per press.
const BETWEEN: f32 = 0.6;

/// Draws a macro's steps in order inside `rect`: a key cap for each press, and for each wait its length over a
/// dotted line as long as the wait, so two waits compare at a glance. With `playing` (seconds into a preview) the
/// steps play in real time: a cap lights as its key goes down and stays lit while it is held, and each wait's line
/// fills as it passes. `again` is for a macro that repeats, whose runs follow each other with no break between.
/// Steps that do not fit are counted at the end.
pub fn paint_steps(ui: &Ui, rect: Rect, steps: &[Step], playing: Option<f32>, opacity: f32, again: bool) {
    let mut painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.multiply_opacity(opacity);
    let secs = |step: &Step| if let Step::Wait(ms) = step { *ms as f32 / 1000.0 } else { 0.0 };
    // When each step comes, in seconds from the start of a run.
    let at: Vec<f32> = steps.iter().scan(0.0, |t, step| Some(std::mem::replace(t, *t + secs(step)))).collect();
    let round = (steps.iter().map(secs).sum::<f32>() + if again { 0.0 } else { BETWEEN }).max(0.3);
    let now = playing.map(|t| t % round);
    let (mut x, mid) = (rect.left(), rect.center().y);
    for (i, step) in steps.iter().enumerate() {
        let label = match step {
            Step::Tap(key) => key.clone(),
            Step::Wait(ms) => format!("{ms} ms"),
            other => other.says(),
        };
        // A key bind no key is known for yet is shown by its name.
        let label = label.replace('@', "");
        let line = if let Step::Wait(ms) = step { (*ms as f32 * PER_MS).clamp(1.5, LONGEST) } else { 0.0 };
        let width = match step {
            Step::Wait(_) => line.max(painter.layout_no_wrap(label.clone(), FontId::proportional(12.0), MUTED).size().x) + 12.0,
            _ => key_width(ui, &label),
        };
        if x + width > rect.right() - if i + 1 < steps.len() { 26.0 } else { 0.0 } {
            painter.text(pos2(x, mid), Align2::LEFT_CENTER, format!("+{}", steps.len() - i), FontId::proportional(12.5), MUTED);
            break;
        }
        // Seconds since the preview reached this step in the run playing, if it has.
        let since = now.map(|now| now - at[i]).filter(|since| *since >= 0.0);
        if let Step::Wait(_) = step {
            let waited = since.map_or(0.0, |since| since / secs(step).max(0.001));
            painter.text(pos2(x + width / 2.0, mid - 3.0), Align2::CENTER_CENTER, &label, FontId::proportional(12.0), MUTED);
            // The line, centred under the length, cut off where the wait ends: its last dot may be a part of one.
            let (start, end) = (x + (width - line) / 2.0, x + (width + line) / 2.0);
            let mut dot = start;
            while dot < end {
                let passed = waited <= 1.0 && dot - start < line * waited;
                let ink = if passed { INK } else { LINE };
                painter.line_segment([pos2(dot, mid + 9.0), pos2((dot + 2.0).min(end), mid + 9.0)], Stroke::new(1.5_f32, ink));
                dot += 5.0;
            }
        } else {
            // A key held down stays lit until the step that lets it go; anything else flashes and fades.
            let held = match step {
                Step::Down(key) => steps[i..].iter().position(|later| *later == Step::Up(key.clone())).map_or(0.0, |n| at[i + n] - at[i]),
                _ => 0.0,
            };
            let lit = since.map_or(0.0, |since| (1.0 - (since - held).max(0.0) / 0.45).max(0.0));
            paint_key(&painter, Rect::from_min_size(pos2(x, mid - 12.0), vec2(width, 24.0)), &label, lit, lit);
        }
        x += width + 6.0;
    }
}

/// cubic-bezier(x1, y1, x2, y2) at `p`. The point on the curve whose x is `p` is found by halving; its y is the
/// answer.
pub(crate) fn bezier([x1, y1, x2, y2]: [f32; 4], p: f32) -> f32 {
    let curve = |a: f32, b: f32, s: f32| 3.0 * a * s * (1.0 - s).powi(2) + 3.0 * b * s * s * (1.0 - s) + s.powi(3);
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (low + high) / 2.0;
        if curve(x1, x2, mid) < p {
            low = mid;
        } else {
            high = mid;
        }
    }
    curve(y1, y2, (low + high) / 2.0)
}

/// The intro's curve at `p`.
fn ease(p: f32) -> f32 {
    bezier(EASE, p)
}

/// How open the cracks are `since` seconds after the mark lands, read off `CRACK`.
fn crack(since: f32) -> f32 {
    let Some(next) = CRACK.iter().position(|key| key.0 > since) else { return 1.0 };
    let Some(before) = next.checked_sub(1) else { return CRACK[0].1 };
    let ((from, was, _), (to, open, curve)) = (CRACK[before], CRACK[next]);
    was + (open - was) * bezier(curve, (since - from) / (to - from))
}

/// How open each piece's crack is `since` seconds after the mark landed. With `again` it is the mark in the app,
/// which mends at the end of every `MEND.0` seconds and then breaks as it first did.
fn cracks(since: f32, again: bool) -> [f32; 4] {
    if calm() {
        return logo::BROKEN;
    }
    let since = if again && since > 0.0 { since % MEND.0 } else { since };
    let mending = (since - (MEND.0 - MEND.1)) / MEND.1;
    LATE.map(|late| if again && mending > 0.0 { 1.0 - ease(mending) } else { crack(since - late) })
}

/// How far through its trip a piece is `u` seconds into the intro, and how fast it is going on the sample's
/// scale: the slope of the curve over 3.6, kept between 0 and 1.
fn flight(u: f32) -> (f32, f32) {
    let p = ((u - MOVE.0) / (MOVE.1 - MOVE.0)).clamp(0.0, 1.0);
    let speed = if p > 0.0 && p < 1.0 { (ease((p + 0.01).min(1.0)) - ease((p - 0.01).max(0.0))) / 0.02 / 3.6 } else { 0.0 };
    (ease(p), speed.clamp(0.0, 1.0))
}

/// `t` is local to the current intro, or the app clock for the small, periodically mending marks.
pub fn paint_mark(painter: &egui::Painter, rect: Rect, t: f32, alpha: f32, intro: Option<LogoIntro>) {
    let px = painter.ctx().pixels_per_point();
    let snap = |v: f32| (v * px).round() / px;
    // A small mark gets fewer, thicker lines, so each is still a pixel or two tall.
    let rows = if rect.height() < 80.0 { 13 } else { 26 };
    let style = intro.map(|i| i.style);
    let open = match intro {
        Some(i) if i.style == IntroStyle::V1 => logo::BROKEN,
        Some(i) => cracks(t - i.landing(), false),
        None => cracks(t - MOVE.1, true),
    };
    let bars = logo::bars(rows, open);
    let place = |x: f32, y: f32| pos2(rect.left() + x * rect.width(), rect.top() + y * rect.height());
    let colour = |x: f32, y: f32, strength: f32| {
        let [r, g, b] = logo::color(x, y, t).map(|c| (c * 255.0) as u8);
        Color32::from_rgb(r, g, b).gamma_multiply(alpha * strength)
    };
    let boxes: [Rect; 4] = std::array::from_fn(|piece| {
        bars.iter().filter(|b| b.piece == piece).fold(Rect::NOTHING, |all, b| all.union(Rect::from_min_max(place(b.x0, b.y0), place(b.x1, b.y1))))
    });
    let origins = intro.map_or([Vec2::ZERO; 4], |i| i.origins(painter.clip_rect().size()));
    let motion = |lag: f32| flight(intro.map_or(MOVE.1, |i| i.flight_time(t - lag)));
    let speed = motion(0.0).1;
    // How far each piece was from its place `lag` seconds ago.
    let away = |lag: f32| {
        let distance = 1.0 - motion(lag).0;
        intro.map_or([Vec2::ZERO; 4], |i| i.shifts(origins, distance))
    };
    let here = away(0.0);

    // Beads follow the same curved flight path as the larger fragments.
    if speed > 0.05 {
        for n in 1..=12 {
            let shifts = away(n as f32 * 0.011);
            for (piece, area) in boxes.iter().enumerate() {
                let at = (area.center() - rect.min) / rect.size();
                let seed = n * 4 + piece as u32;
                let scatter = vec2(roll(seed) - 0.5, roll(seed + 64) - 0.5) * rect.height() * 0.32;
                let fade = 1.0 - n as f32 / 14.0;
                painter.circle_filled(area.center() + shifts[piece] + scatter, rect.height() * 0.014 * fade, colour(at.x, at.y, speed * fade));
            }
        }
    }

    // (seconds behind, grown by, strength, a ghost), back to front.
    let mut layers: Vec<(f32, f32, f32, bool)> = Vec::new();
    if intro.is_some() {
        // Echo spaces the impressions further apart so they remain visible after the collision.
        let (copies, gap, gain) = if style == Some(IntroStyle::Echo) { (7, 0.055, 0.38) } else { (4, 0.035, 0.16) };
        layers.extend((1..=copies).rev().map(|g| (g as f32 * gap, 0.0, gain * (copies + 1 - g) as f32 / copies as f32 + 0.06, true)));
        // A faint glow, which is the same bars larger.
        layers.extend([(0.0, 5.0, 0.05, false), (0.0, 2.5, 0.09, false)]);
    }
    if speed > 0.0 {
        // Motion blur: the mark as it was at twelve moments while the shutter was open, each one faint. Where
        // they all land on the same spot they add up to solid; along the direction of travel they smear.
        const SAMPLES: usize = 12;
        layers.extend((0..SAMPLES).rev().map(|n| (SHUTTER * n as f32 / SAMPLES as f32, 0.0, 0.28, false)));
    } else {
        layers.push((0.0, 0.0, 1.0, false));
    }
    let mut mesh = egui::Mesh::default();
    for (lag, grow, strength, ghost) in layers {
        // The mark stretches with its speed, up to half as wide again and a fifth flatter. Its ghosts do not.
        let (wide, flat) = if ghost {
            (1.0, 1.0)
        } else if style == Some(IntroStyle::Cascade) {
            (1.0 - 0.2 * speed, 1.0 + 0.5 * speed)
        } else {
            (1.0 + 0.5 * speed, 1.0 - 0.2 * speed)
        };
        let shifts = away(lag);
        for bar in &bars {
            let mut shift = shifts[bar.piece];
            // A ghost shows only once it is more than 3 points behind.
            if ghost && (shift - here[bar.piece]).length_sq() <= 9.0 {
                continue;
            }
            // Send alternating scanlines in from opposite sides, keeping each row's gradient intact.
            if style == Some(IntroStyle::Scanline) && (bar.y0 * rows as f32).round() as usize % 2 == 1 {
                shift.x = -shift.x;
            }
            let (centre, from, to) = (boxes[bar.piece].center(), place(bar.x0, bar.y0), place(bar.x1, bar.y1));
            let (x0, x1) = (centre.x + (from.x - centre.x) * wide + shift.x - grow, centre.x + (to.x - centre.x) * wide + shift.x + grow);
            let y0 = snap(centre.y + (from.y - centre.y) * flat + shift.y) - grow;
            let y1 = y0 + snap((to.y - from.y) * flat).max(1.0 / px) + grow * 2.0;
            let i = mesh.vertices.len() as u32;
            for (x, y, at) in [(x0, y0, bar.x0), (x1, y0, bar.x1), (x1, y1, bar.x1), (x0, y1, bar.x0)] {
                mesh.colored_vertex(pos2(x, y), colour(at, bar.y0, strength));
            }
            mesh.add_triangle(i, i + 1, i + 2);
            mesh.add_triangle(i, i + 2, i + 3);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// A number from 0 to 1 that is always the same for the same `n`.
fn roll(n: u32) -> f32 {
    let n = (n ^ (n >> 16)).wrapping_mul(0x7feb_352d);
    let n = (n ^ (n >> 15)).wrapping_mul(0x846c_a68b);
    ((n ^ (n >> 16)) >> 8) as f32 / (1u32 << 24) as f32
}

/// Paints the name. It rests in Coolvetica. For the half second after `since` passes 0, which is when the mark
/// lands in the intro or the loader, it flickers between that and Consolas, jumping sideways with a violet
/// double behind it. After that it stays still.
pub fn paint_name(painter: &egui::Painter, at: Pos2, anchor: Align2, size: f32, since: f32, ink: Color32) {
    let glitching = !calm() && (0.0..0.5).contains(&since);
    let frame = (since.max(0.0) / 0.055) as u32;
    let (font, jump) = if glitching {
        let consolas = FontId::new(size * 0.92, FontFamily::Name("glitch".into()));
        (if roll(frame) < 0.5 { consolas } else { FontId::proportional(size) }, (roll(frame + 977) - 0.5) * size * 0.16)
    } else {
        (FontId::proportional(size), 0.0)
    };
    let name = painter.layout_no_wrap("Lore".to_owned(), font, INK);
    let corner = anchor.anchor_size(at, name.size()).min;
    if glitching {
        painter.galley_with_override_text_color(corner - vec2(jump * 1.6, 0.0), name.clone(), VIOLET.gamma_multiply(ink.a() as f32 / 255.0 * 0.7));
    }
    let mut main = painter.clone();
    main.multiply_opacity(ink.a() as f32 / 255.0);
    main.galley(corner + vec2(jump, 0.0), accent_text(painter.ctx(), name), ink);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IntroStyle {
    V1,
    Fracture,
    Scanline,
    Echo,
    Crossfire,
    Vortex,
    Cascade,
    Tidal,
}

impl IntroStyle {
    const ALL: [Self; 8] = [Self::V1, Self::Fracture, Self::Scanline, Self::Echo, Self::Crossfire, Self::Vortex, Self::Cascade, Self::Tidal];

    fn choose(previous: Option<Self>, roll: usize) -> Self {
        match previous {
            None => Self::ALL[roll % Self::ALL.len()],
            Some(last) => Self::ALL[(last as usize + 1 + roll % (Self::ALL.len() - 1)) % Self::ALL.len()],
        }
    }
}

/// Pick the choreography once. Trails, impact fragments and every repaint use the same seed.
#[derive(Clone, Copy)]
pub struct LogoIntro {
    style: IntroStyle,
    seed: u32,
}

impl LogoIntro {
    pub fn pick(previous: Option<Self>) -> Self {
        let random = RandomState::new().hash_one(0_u8);
        let style = IntroStyle::choose(previous.map(|i| i.style), random as usize);
        Self { style, seed: (random >> 32) as u32 }
    }

    /// Captures stay reproducible even though the live app rotates through the intros.
    pub fn for_shot() -> Self {
        let style = match std::env::var("LORE_INTRO").as_deref() {
            Ok("fracture") => IntroStyle::Fracture,
            Ok("scanline") => IntroStyle::Scanline,
            Ok("echo") => IntroStyle::Echo,
            Ok("crossfire") => IntroStyle::Crossfire,
            Ok("vortex") => IntroStyle::Vortex,
            Ok("cascade") => IntroStyle::Cascade,
            Ok("tidal") => IntroStyle::Tidal,
            _ => IntroStyle::V1,
        };
        Self { style, seed: 42 }
    }

    fn landing(self) -> f32 {
        if self.style == IntroStyle::V1 { MOVE.1 } else { MOVE.1 - 0.2 - roll(self.seed) * 0.2 }
    }

    // Compress only the flight. The crack keyframes and wordmark still play at their original speed.
    fn flight_time(self, t: f32) -> f32 {
        if self.style == IntroStyle::V1 {
            return t;
        }
        MOVE.0 + (t - MOVE.0) * (MOVE.1 - MOVE.0) / (self.landing() - MOVE.0)
    }

    fn origins(self, room: Vec2) -> [Vec2; 4] {
        if self.style == IntroStyle::V1 {
            return FROM.map(|side| vec2(side * TRAVEL, 0.0));
        }
        let mirror = if self.seed & 1 == 0 { 1.0 } else { -1.0 };
        std::array::from_fn(|piece| {
            let variation = roll(self.seed ^ (piece as u32 + 1));
            let x = FROM[piece] * (0.64 + 0.36 * variation) * (room.x * 0.46).min(TRAVEL * 1.3);
            if self.style == IntroStyle::Cascade {
                return vec2(x * 0.12, -room.y * (0.46 + 0.18 * variation)) * mirror;
            }
            if self.style == IntroStyle::Vortex {
                let angle = (piece as f32 + roll(self.seed)) * std::f32::consts::FRAC_PI_2;
                return Vec2::angled(angle) * room.min_elem() * 0.42;
            }
            let y = match self.style {
                IntroStyle::Crossfire => [-1.0, 1.0, 1.0, -1.0][piece] * (0.28 + variation * 0.15),
                IntroStyle::Echo => FROM[piece] * 0.14,
                _ => 0.0,
            };
            vec2(x * mirror, y * room.y * mirror)
        })
    }

    fn shifts(self, origins: [Vec2; 4], remaining: f32) -> [Vec2; 4] {
        use std::f32::consts::{PI, TAU};
        let mirror = if self.seed & 1 == 0 { 1.0 } else { -1.0 };
        std::array::from_fn(|piece| {
            let start = origins[piece];
            match self.style {
                IntroStyle::Vortex => {
                    let angle = (1.0 - remaining) * PI * 1.25 * mirror;
                    let (s, c) = angle.sin_cos();
                    vec2(start.x * c - start.y * s, start.x * s + start.y * c) * remaining
                }
                IntroStyle::Cascade => start * remaining.powf(0.7 + piece as f32 * 0.45),
                IntroStyle::Tidal => {
                    let wave = (TAU * remaining).sin() * start.x * 0.38;
                    start * remaining + vec2(0.0, if piece < 2 { wave } else { -wave })
                }
                _ => start * remaining,
            }
        })
    }

    // A pressure wave and two depths of glowing embers erupt from the three cracks.
    fn impact(self, painter: &egui::Painter, mark: Rect, since: f32, alpha: f32) {
        let age = since - CRACK[1].0;
        if !(0.0..CRACK[4].0).contains(&age) {
            return;
        }
        let seams = [(0.46, 0.25), (0.84, 0.20), (0.65, 0.62)];
        let size = mark.height();
        let wave = ease_out(age / 0.42);
        let ring = mark_colour(0.22, 0.04, since).gamma_multiply(alpha * 0.44 * (1.0 - wave));
        painter.circle_stroke(mark.center(), size * (0.14 + 0.96 * wave), Stroke::new(1.0 + 4.0 * (1.0 - wave), ring));
        for n in 0..108_u32 {
            let seed = self.seed.wrapping_add(n * 5 + 16);
            let (x, y) = seams[n as usize % seams.len()];
            let start = mark.min + vec2(x, y) * mark.size();
            let near = n % 4 == 0;
            let progress = (age - roll(seed) * 0.06) / (0.4 + roll(seed.wrapping_add(1)) * 0.26);
            if !(0.0..1.0).contains(&progress) {
                continue;
            }
            let angle = std::f32::consts::TAU * (n as f32 + roll(seed.wrapping_add(2))) / 108.0;
            let distance = 0.44 + roll(seed.wrapping_add(3)) * if near { 1.35 } else { 0.93 };
            let mut tip = start + Vec2::angled(angle) * vec2(1.15, 0.88) * (size * distance * ease_out(progress));
            tip.y += size * 0.19 * progress * progress;
            let radius = size * (if near { 0.018 } else { 0.007 } + roll(seed.wrapping_add(4)) * 0.008) * (1.0 - 0.68 * progress);
            let color = mark_colour(n as f32 / 108.0, y, since);
            let fade = alpha * (1.0 - progress * progress);
            painter.circle_filled(tip, radius * 2.3, color.gamma_multiply(0.14 * fade));
            painter.circle_filled(tip, radius, color.lerp_to_gamma(INK, if near { 0.36 } else { 0.12 }).gamma_multiply(fade));
        }
    }

    pub fn paint(self, painter: &egui::Painter, room: Rect, into: f32, alpha: f32, loading: Option<&str>) {
        if alpha <= 0.0 || !room.is_positive() {
            return;
        }
        let painter = painter.with_clip_rect(room.intersect(painter.clip_rect()));
        let (height, max, lift) = if loading.is_some() { (0.34, 170.0, 0.30) } else { (0.36, 240.0, 0.16) };
        let size = (room.height() * height).min(room.width() * 0.48).min(max);
        let center = room.center() - vec2(0.0, size * lift);
        let mark = Rect::from_center_size(center, Vec2::splat(size));
        let since = into - if calm() { 0.3 } else { self.landing() };
        if calm() {
            paint_mark(&painter, mark, 3.0, alpha, None);
        } else {
            self.impact(&painter, mark, since, alpha);
            paint_mark(&painter, mark, into, alpha, Some(self));
        }
        let name_y = mark.bottom() - size * 0.08;
        let ink = INK.gamma_multiply(alpha * ((since + 0.15) / 0.2).clamp(0.0, 1.0));
        paint_name(&painter, pos2(center.x, name_y), Align2::CENTER_TOP, size * 0.26, since, ink);
        if let Some(label) = loading {
            let galley = painter.layout(label.to_owned(), FontId::proportional(15.0), MUTED.gamma_multiply(alpha), room.width() * 0.88);
            let corner = Align2::CENTER_TOP.anchor_size(pos2(center.x, name_y + size * 0.33 + 6.0), galley.size()).min;
            painter.galley(corner, galley, Color32::PLACEHOLDER);
        }
    }
}

/// True when Windows is set not to show animations ("Animation effects" off). Other systems are not asked.
fn reduced_motion() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SystemParametersInfoW(action: u32, param: u32, value: *mut std::ffi::c_void, ini: u32) -> i32;
        }
        const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
        let mut on: i32 = 1;
        let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut on as *mut i32).cast(), 0) };
        ok != 0 && on == 0
    }
    #[cfg(not(windows))]
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monogram_changes_course_only_on_navigation_and_keeps_its_position() {
        let mut drift = MonogramDrift::default();
        assert_eq!(drift.advance(0.1), Vec2::ZERO);
        for _ in 0..32 {
            let (last, position) = (drift.course, drift.offset);
            drift.next_page();
            assert_ne!(drift.course, last);
            assert_eq!(drift.advance(0.0), position);
            let step = MonogramDrift::COURSES[drift.course] * 0.125;
            assert_eq!(drift.advance(0.125), position + step);
            assert_eq!(drift.advance(0.125), position + step * 2.0);
        }
    }

    #[test]
    fn monogram_wraps_at_the_full_pattern_in_both_directions() {
        let mut drift = MonogramDrift { course: 2, offset: vec2(-SPAN + 0.5, SPAN - 0.5) };
        assert_eq!(drift.advance(0.125), vec2(-0.375, 0.375));
    }

    #[test]
    fn the_intro_picker_can_choose_any_style_except_the_last_one() {
        for (index, last) in IntroStyle::ALL.into_iter().enumerate() {
            assert_eq!(IntroStyle::choose(None, index), last);
            let options = (0..IntroStyle::ALL.len() - 1).map(|n| IntroStyle::choose(Some(last), n)).collect::<Vec<_>>();
            for style in IntroStyle::ALL {
                assert_eq!(options.contains(&style), style != last);
            }
        }
    }

    #[test]
    fn v1_keeps_its_flight_and_remixes_land_earlier_without_rerolling() {
        let room = vec2(780.0, 520.0);
        for style in IntroStyle::ALL {
            let intro = LogoIntro { style, seed: 0 };
            let other = LogoIntro { style, seed: u32::MAX };
            assert_eq!(intro.origins(room), intro.origins(room));
            for motion in [intro, other] {
                let origins = motion.origins(room);
                let start = motion.shifts(origins, 1.0);
                let end = motion.shifts(origins, 0.0);
                for piece in 0..4 {
                    assert!((start[piece] - origins[piece]).length() < 0.001);
                    assert_eq!(end[piece], Vec2::ZERO);
                }
            }
            assert!(flight(intro.flight_time(MOVE.0)).0.abs() < 0.001);
            assert!((flight(intro.flight_time(intro.landing())).0 - 1.0).abs() < 0.001);
            if style == IntroStyle::V1 {
                assert_eq!(intro.landing(), MOVE.1);
                assert_eq!(intro.origins(room), FROM.map(|side| vec2(side * TRAVEL, 0.0)));
                assert_eq!(intro.origins(room), other.origins(room));
            } else {
                assert!(intro.landing() < MOVE.1);
                assert_ne!(intro.origins(room), other.origins(room));
            }
        }
    }

    /// Every text colour against every ground it is used on, at the 4.5:1 that small text needs.
    #[test]
    fn every_ink_reads_on_its_ground() {
        let light = |c: Color32| {
            let part = |v: u8| if v <= 10 { v as f32 / 255.0 / 12.92 } else { ((v as f32 / 255.0 + 0.055) / 1.055).powf(2.4) };
            0.2126 * part(c.r()) + 0.7152 * part(c.g()) + 0.0722 * part(c.b())
        };
        let pairs = [
            (INK, GROUND),
            (INK, CARD),
            (INK, CHROME),
            (INK, DOCK_ACTIVE),
            (INK, RAISED_LIT),
            (MUTED, GROUND),
            (MUTED, CARD),
            (MUTED, CHROME),
            (MUTED, DOCK_ACTIVE),
            (MUTED, WELL),
            (MUTED, RAISED),
        ];
        for (ink, ground) in pairs {
            let (a, b) = (light(ink).max(light(ground)), light(ink).min(light(ground)));
            assert!((a + 0.05) / (b + 0.05) >= 4.5, "{ink:?} on {ground:?}");
        }
        for n in 0..256 {
            let ink = accent(n as f32 / 256.0);
            assert!((light(ink) + 0.05) / (light(CHROME) + 0.05) >= 4.5);
        }
    }

    #[test]
    fn the_intro_curve_starts_slowly_and_ends_where_it_should() {
        assert!(ease(0.0).abs() < 0.001 && (ease(1.0) - 1.0).abs() < 0.001);
        assert!(ease(0.25) < 0.05 && (ease(0.5) - 0.5).abs() < 0.01 && ease(0.75) > 0.95);
        assert_eq!(flight(MOVE.1 + 1.0), (1.0, 0.0));
    }

    #[test]
    fn the_cracks_are_thrown_wide_and_settle_where_the_pieces_rest() {
        assert!(CRACK.windows(2).all(|keys| keys[0].0 < keys[1].0));
        assert_eq!((crack(-1.0), crack(0.03), crack(5.0)), (0.0, 0.0, 1.0));
        for (at, open, _) in CRACK {
            assert!((crack(at) - open).abs() < 0.001, "keyframe at {at}s");
        }
        let [first, chip, _, right] = cracks(0.18, false);
        assert!(first > right && right > chip, "the cracks should open at different times");
        // Wide enough to be seen, and never past the edge of the square (see the test in logo.rs).
        let widest = (0..100).map(|n| crack(n as f32 / 100.0)).fold(0.0, f32::max);
        assert!(widest > 1.5 && widest <= 2.0, "{widest}");
        // In the app it is at rest for most of each turn, and whole at the end of one, where the next crack starts.
        assert_eq!(cracks(MEND.0 / 2.0, true), logo::BROKEN);
        assert!(cracks(MEND.0 - 0.001, true).iter().all(|open| *open < 0.01));
        assert_eq!(cracks(MEND.0 * 3.0 + 0.03, true), [0.0; 4]);
    }
}
