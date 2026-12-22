//! The Grind page: AFK playtime farming in Rivals, set up and started here and run by `grinder`.
//!
//! Its words are in English only for now: they are not yet in the translation files.
// shortcut: put the page's texts in `tr!` and the translation files when someone asks for it in their language.

use super::*;
use crate::grinder::{Category, Grid, Phase, State};

/// How long the player has to put the pointer on a tile while the grid is calibrated.
const CALIBRATE_WAIT: Duration = Duration::from_secs(3);
const ROW: f32 = 52.0;

/// The weapon grid being calibrated: the Random tile once it has been pointed at, and when the pointer is read next.
pub(super) struct Calibrating {
    random: Option<(i32, i32)>,
    until: Instant,
}

/// Row `n` of a card: its name over what it does, clear of the `room` its control takes at the right.
fn line(ui: &Ui, card: Rect, n: usize, title: &str, about: &str, room: f32) -> Rect {
    let rect = Rect::from_min_size(card.min + vec2(0.0, n as f32 * ROW), vec2(card.width(), ROW));
    if n > 0 {
        ui.painter().hline(card.x_range().shrink(18.0), rect.top(), Stroke::new(1.0_f32, LINE));
    }
    let words = ui.painter().with_clip_rect(rect.with_max_x(rect.right() - room).intersect(ui.clip_rect()));
    if about.is_empty() {
        words.text(rect.left_center() + vec2(18.0, 0.0), Align2::LEFT_CENTER, title, FontId::proportional(15.0), INK);
    } else {
        words.text(rect.min + vec2(18.0, 6.0), Align2::LEFT_TOP, title, FontId::proportional(15.0), INK);
        let description = words.layout(about.into(), FontId::proportional(13.0), MUTED, (rect.width() - room - 24.0).max(0.0));
        words.galley(rect.min + vec2(18.0, 22.0), description, MUTED);
    }
    rect
}

/// A card of `rows` rows, as wide as there is room.
fn panel(ui: &mut Ui, rows: usize) -> Rect {
    let (card, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW * rows as f32), Sense::hover());
    ui.painter().rect(card, 14.0, CARD, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
    card
}

/// The space at the right of a row where its controls go, laid out from the right.
fn controls<R>(ui: &mut Ui, rect: Rect, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let spot = Rect::from_min_max(pos2(rect.right() - 18.0 - width, rect.top()), pos2(rect.right() - 18.0, rect.bottom()));
    ui.scope_builder(UiBuilder::new().max_rect(spot).layout(Layout::right_to_left(Align::Center)), add).inner
}

/// A section's name over its card, with room for a control at the right.
fn section(ui: &mut Ui, title: &str, right: impl FnOnce(&mut Ui)) {
    ui.add_space(10.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::left_to_right(Align::Center), |ui| {
        ui.label(RichText::new(title).size(17.0).color(INK));
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
    ui.add_space(4.0);
}

/// Minutes as the contracts write them: "2d 1h 15m".
fn minutes(value: f64) -> String {
    let total = value.round().max(0.0) as u64;
    let (days, hours, mins) = (total / (24 * 60), total / 60 % 24, total % 60);
    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

/// A stretch of time in words, to the minute.
fn clock_words(time: Duration) -> String {
    minutes(time.as_secs_f64() / 60.0)
}

fn clock(time: Duration) -> String {
    let seconds = time.as_secs();
    if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

/// Each weapon's picture from the Roblox Rivals Wiki (robloxrivals.fandom.com), cut to its shape and made 64 pixels square.
const ICONS: &[(&str, &[u8])] = &[
    ("Assault Rifle", include_bytes!("../../assets/weapons/AssaultRifle.png")),
    ("Battle Axe", include_bytes!("../../assets/weapons/BattleAxe.png")),
    ("Bow", include_bytes!("../../assets/weapons/Bow.png")),
    ("Burst Rifle", include_bytes!("../../assets/weapons/BurstRifle.png")),
    ("Chainsaw", include_bytes!("../../assets/weapons/Chainsaw.png")),
    ("Crossbow", include_bytes!("../../assets/weapons/Crossbow.png")),
    ("Daggers", include_bytes!("../../assets/weapons/Daggers.png")),
    ("Distortion", include_bytes!("../../assets/weapons/Distortion.png")),
    ("Energy Pistols", include_bytes!("../../assets/weapons/EnergyPistols.png")),
    ("Energy Rifle", include_bytes!("../../assets/weapons/EnergyRifle.png")),
    ("Exogun", include_bytes!("../../assets/weapons/Exogun.png")),
    ("Fists", include_bytes!("../../assets/weapons/Fists.png")),
    ("Flamethrower", include_bytes!("../../assets/weapons/Flamethrower.png")),
    ("Flare Gun", include_bytes!("../../assets/weapons/FlareGun.png")),
    ("Flashbang", include_bytes!("../../assets/weapons/Flashbang.png")),
    ("Freeze Ray", include_bytes!("../../assets/weapons/FreezeRay.png")),
    ("Grappler", include_bytes!("../../assets/weapons/Grappler.png")),
    ("Grenade", include_bytes!("../../assets/weapons/Grenade.png")),
    ("Grenade Launcher", include_bytes!("../../assets/weapons/GrenadeLauncher.png")),
    ("Gunblade", include_bytes!("../../assets/weapons/Gunblade.png")),
    ("Handgun", include_bytes!("../../assets/weapons/Handgun.png")),
    ("Holodome", include_bytes!("../../assets/weapons/Holodome.png")),
    ("Jump Pad", include_bytes!("../../assets/weapons/JumpPad.png")),
    ("Katana", include_bytes!("../../assets/weapons/Katana.png")),
    ("Knife", include_bytes!("../../assets/weapons/Knife.png")),
    ("Maul", include_bytes!("../../assets/weapons/Maul.png")),
    ("Medkit", include_bytes!("../../assets/weapons/Medkit.png")),
    ("Minigun", include_bytes!("../../assets/weapons/Minigun.png")),
    ("Molotov", include_bytes!("../../assets/weapons/Molotov.png")),
    ("Paintball Gun", include_bytes!("../../assets/weapons/PaintballGun.png")),
    ("Permafrost", include_bytes!("../../assets/weapons/Permafrost.png")),
    ("RPG", include_bytes!("../../assets/weapons/RPG.png")),
    ("Revolver", include_bytes!("../../assets/weapons/Revolver.png")),
    ("Riot Shield", include_bytes!("../../assets/weapons/RiotShield.png")),
    ("Satchel", include_bytes!("../../assets/weapons/Satchel.png")),
    ("Scythe", include_bytes!("../../assets/weapons/Scythe.png")),
    ("Shorty", include_bytes!("../../assets/weapons/Shorty.png")),
    ("Shotgun", include_bytes!("../../assets/weapons/Shotgun.png")),
    ("Slingshot", include_bytes!("../../assets/weapons/Slingshot.png")),
    ("Smoke Grenade", include_bytes!("../../assets/weapons/SmokeGrenade.png")),
    ("Sniper", include_bytes!("../../assets/weapons/Sniper.png")),
    ("Spear", include_bytes!("../../assets/weapons/Spear.png")),
    ("Spray", include_bytes!("../../assets/weapons/Spray.png")),
    ("Subspace Tripmine", include_bytes!("../../assets/weapons/SubspaceTripmine.png")),
    ("Trowel", include_bytes!("../../assets/weapons/Trowel.png")),
    ("Uzi", include_bytes!("../../assets/weapons/Uzi.png")),
    ("War Horn", include_bytes!("../../assets/weapons/WarHorn.png")),
    ("Warper", include_bytes!("../../assets/weapons/Warper.png")),
    ("Warpstone", include_bytes!("../../assets/weapons/Warpstone.png")),
    ("Wildcat", include_bytes!("../../assets/weapons/Wildcat.png")),
];

/// The picture of the weapon called `name`, read the first time it is asked for. None for Random.
fn weapon_icon(ctx: &egui::Context, name: &str) -> Option<egui::TextureId> {
    let (_, png) = ICONS.iter().find(|(weapon, _)| *weapon == name)?;
    let id = Id::new(("weapon icon", name));
    if let Some(known) = ctx.data(|data| data.get_temp::<Option<egui::TextureHandle>>(id)) {
        return known.map(|texture| texture.id());
    }
    let texture = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok().map(|picture| {
        let picture = picture.into_rgba8();
        let size = [picture.width() as usize, picture.height() as usize];
        ctx.load_texture(format!("weapon {name}"), egui::ColorImage::from_rgba_unmultiplied(size, picture.as_raw()), egui::TextureOptions::LINEAR)
    });
    ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
    texture.map(|texture| texture.id())
}

impl App {
    pub(super) fn grind(&mut self, ui: &mut Ui) {
        self.take_calibration(ui.ctx());
        let state = self.grinder.state();
        let running = self.grinder.running();
        let start = self.saved.grind.start_key.clone();
        head(ui, "Grind", "", 520.0, |ui| {
            let (icon, label, kind) = if running { (Icon::Stop, "Stop", Kind::Plain) } else { (Icon::Play, "Start", Kind::Primary) };
            if button(ui, Some(icon), label, kind).on_hover_text(format!("Or press {start} anywhere. {} always stops.", grinder::PANIC_KEY)).clicked()
            {
                if running {
                    self.grinder.stop();
                } else {
                    self.grinder.set_setup(&self.saved.grind);
                    self.grinder.start();
                }
            }
        });
        egui::ScrollArea::vertical().id_salt("grind").auto_shrink(false).show(ui, |ui| {
            self.grind_status(ui, &state, running);
            self.grind_contracts(ui, &state);
            note(
                ui,
                Icon::Info,
                "Made for Roblox full screen on a 1920 × 1080 main screen. Open the weapon menu in Rivals, then press Start.",
                MUTED,
            );
            self.grind_loadout(ui);
            self.grind_options(ui);
            self.grind_keys(ui);
            self.grind_screen(ui, &state);
            ui.add_space(12.0);
        });
        self.weapons_dialog(ui.ctx());
        self.grinder.set_setup(&self.saved.grind);
    }

    /// The card at the top: what the grind is doing, how long it has gone on and when the round ends.
    fn grind_status(&mut self, ui: &mut Ui, state: &State, running: bool) {
        let (card, _) = ui.allocate_exact_size(vec2(ui.available_width(), 104.0), Sense::hover());
        let painter = ui.painter();
        painter.rect(card, 14.0, CARD, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
        if running {
            accent_fill(painter, Rect::from_min_size(card.min + vec2(0.0, 18.0), vec2(4.0, card.height() - 36.0)), 2.0, 1.0);
        }
        let title = match state.phase {
            Phase::Idle => "Not grinding",
            Phase::Selecting => "Picking your loadout",
            Phase::Starting => "Loadout picked",
            Phase::Grinding => "Grinding",
            Phase::MatchOver => "Match over",
            Phase::Rejoining => "Rejoining",
            Phase::Reading => "Reading contracts",
        };
        let now = Instant::now();
        // To the end of the round, or between rounds to the next pick.
        let (countdown, counting) = match (state.round_end, state.next_pick) {
            (_, Some(next)) if next > now => (Some(next - now), "NEXT LOADOUT IN"),
            (Some(end), _) if end > now => (Some(end - now), "ROUND ENDS IN"),
            _ => (None, ""),
        };
        let room = if countdown.is_some() { 170.0 } else { 0.0 };
        let words = painter.with_clip_rect(card.shrink2(vec2(18.0, 4.0)).with_max_x(card.right() - 18.0 - room).intersect(ui.clip_rect()));
        words.text(card.min + vec2(22.0, 18.0), Align2::LEFT_TOP, title, FontId::proportional(20.0), INK);
        let ink = if state.bad { INK } else { MUTED };
        let said = words.layout(state.text.clone(), FontId::proportional(13.5), ink, (card.width() - room - 44.0).max(0.0));
        words.galley(card.min + vec2(22.0, 46.0), said, ink);
        if let Some(since) = state.since {
            let picks = if state.picks == 1 { "1 loadout".to_owned() } else { format!("{} loadouts", state.picks) };
            words.text(
                card.left_bottom() + vec2(22.0, -14.0),
                Align2::LEFT_BOTTOM,
                format!("Running {} · {picks}", clock(since.elapsed())),
                FontId::proportional(12.0),
                MUTED,
            );
        }
        if let Some(left) = countdown {
            let middle = pos2(card.right() - 18.0 - room / 2.0, card.center().y);
            painter.text(middle - vec2(0.0, 22.0), Align2::CENTER_CENTER, counting, FontId::proportional(11.0), MUTED);
            let shown = painter.layout_no_wrap(clock(left + Duration::from_millis(999)), FontId::proportional(34.0), INK);
            let shown = accent_text(ui.ctx(), shown);
            painter.galley(middle - shown.size() / 2.0 + vec2(0.0, 8.0), shown, INK);
        }
        let all = ui.interact(card, Id::new("grind status"), Sense::hover());
        all.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, format!("{title}. {}", state.text)));
        ui.add_space(10.0);
    }

    /// Under the status: each contract followed, with how many games and how long until each of its goals is met.
    fn grind_contracts(&mut self, ui: &mut Ui, state: &State) {
        if !self.saved.grind.contracts && state.contracts.is_empty() {
            return;
        }
        let rows: usize = state.contracts.iter().map(|t| 1 + t.last.1.goals.len()).sum::<usize>().max(1);
        let (card, _) = ui.allocate_exact_size(vec2(ui.available_width(), rows as f32 * 34.0 + 20.0), Sense::hover());
        let painter = ui.painter().with_clip_rect(card.intersect(ui.clip_rect()));
        painter.rect(card, 14.0, CARD, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
        let line = |n: usize| Rect::from_min_size(card.min + vec2(22.0, 10.0 + n as f32 * 34.0), vec2(card.width() - 44.0, 34.0));
        if state.contracts.is_empty() {
            let text = "Contracts are read when the next game starts.";
            painter.text(line(0).left_center(), Align2::LEFT_CENTER, text, FontId::proportional(13.5), MUTED);
        }
        let mut n = 0;
        for tracked in &state.contracts {
            let at = line(n);
            let weapon = &tracked.last.1.weapon;
            let mut left = at.left();
            if let Some(texture) = weapon_icon(ui.ctx(), weapon) {
                let icon = Rect::from_center_size(pos2(left + 13.0, at.center().y), Vec2::splat(28.0));
                painter.image(texture, icon, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                left += 36.0;
            }
            painter.text(pos2(left, at.center().y), Align2::LEFT_CENTER, weapon, FontId::proportional(16.0), INK);
            let games = tracked.games;
            let since = match games {
                0 => "first reading".to_owned(),
                1 => "average of 1 game".to_owned(),
                n => format!("average of {n} games"),
            };
            painter.text(at.right_center(), Align2::RIGHT_CENTER, format!("Slot {} · {since}", tracked.slot), FontId::proportional(12.0), MUTED);
            n += 1;
            for (goal, estimate) in tracked.goals() {
                let at = line(n);
                let amount = |value: f64| if goal.time { minutes(value) } else { format!("{value:.0}") };
                let said = format!("{}  {} / {}", goal.name, amount(goal.now), amount(goal.target));
                painter.text(at.left_center() + vec2(36.0, 0.0), Align2::LEFT_CENTER, said, FontId::proportional(13.5), INK);
                let guess = match estimate {
                    _ if goal.now >= goal.target => "Done".to_owned(),
                    Some(e) => format!("+{} a game  ·  {} games  ·  {}", amount(e.per_game), e.games, clock_words(e.left)),
                    None if games == 0 => "Needs one more game to work out".to_owned(),
                    None => "No progress yet".to_owned(),
                };
                let ink = if estimate.is_some() { INK } else { MUTED };
                painter.text(at.right_center(), Align2::RIGHT_CENTER, guess, FontId::proportional(13.5), ink);
                n += 1;
            }
        }
        ui.add_space(10.0);
    }

    fn grind_loadout(&mut self, ui: &mut Ui) {
        let mut manage = false;
        section(ui, "Loadout", |ui| manage = button(ui, Some(Icon::Edit), "Your weapons", Kind::Quiet).clicked());
        if manage {
            self.weapons = Some(Category::Primary);
        }
        let card = panel(ui, 4);
        let about = "Random picks the menu's own Random tile.";
        for (n, category) in Category::ALL.into_iter().enumerate() {
            let rect = line(ui, card, n, category.name(), if n == 0 { about } else { "" }, 250.0);
            let choices = self.saved.grind.choices(category);
            let field = Rect::from_min_size(pos2(rect.right() - 18.0 - 260.0, rect.center().y - 20.0), vec2(260.0, 40.0));
            let chosen = self.saved.grind.picks[category.index()].clone();
            let ctx = ui.ctx().clone();
            if let Some(choice) = dropdown_at(ui, field, Id::new(("grind pick", n)), &chosen, &choices, |name| weapon_icon(&ctx, name)) {
                self.saved.grind.picks[category.index()] = choice.into();
            }
        }
    }

    fn grind_options(&mut self, ui: &mut Ui) {
        section(ui, "Grind options", |_| {});
        let setup = &mut self.saved.grind;
        let options: [(&mut bool, &str, &str); 7] = [
            (
                &mut setup.warper,
                "Warper grind",
                "Presses your secondary key, then left click and, after the delay below, right click, over and over.",
            ),
            (&mut setup.utility, "Utility grind", "Presses your utility key over and over."),
            (&mut setup.respawn, "Quick respawn", "Presses Space over and over, so you are straight back in."),
            (&mut setup.repeat, "Repeat loadout", "Picks your loadout again when each round ends."),
            (&mut setup.rejoin, "Auto rejoin", "Joins a new server every hour, and leaves one that shows the grey or memory-loss screen."),
            (&mut setup.check_tiles, "Skip banned weapons", "Looks at a tile before picking it, and picks Random if the weapon is banned."),
            (
                &mut setup.contracts,
                "Contract tracker",
                "Reads the contracts in slot 4, and slot 2 with Warper grind, each game, and works out how long until they are done.",
            ),
        ];
        let card = panel(ui, options.len() + 1);
        // The Warper's delay has the row under the Warper grind.
        let row = |n: usize| if n == 0 { 0 } else { n + 1 };
        for (n, (on, title, about)) in options.into_iter().enumerate() {
            let rect = line(ui, card, row(n), title, about, 76.0);
            let switch = Rect::from_min_size(pos2(rect.right() - 56.0, rect.center().y - 11.0), vec2(38.0, 22.0));
            toggle_at(ui, switch, Id::new(("grind option", n)), on, title);
        }
        // The Warper's wait between its left and right click, in steps of 50 ms.
        let about = "The wait from left click to right click. Raise it if right clicks are missed.";
        let rect = line(ui, card, 1, "Warper right-click delay", about, 190.0);
        let delay = &mut setup.warper_delay;
        let size = vec2(32.0, 28.0);
        let plus = Rect::from_min_size(pos2(rect.right() - 18.0 - size.x, rect.center().y - 14.0), size);
        let value = Rect::from_min_size(pos2(plus.left() - 82.0, plus.top()), vec2(82.0, 28.0));
        let minus = Rect::from_min_size(pos2(value.left() - size.x, plus.top()), size);
        if button_at(ui, minus, Id::new("warper delay less"), None, "-", Kind::Plain).clicked() {
            *delay = delay.saturating_sub(50).max(*grinder::WARPER_DELAY_RANGE.start());
        }
        if button_at(ui, plus, Id::new("warper delay more"), None, "+", Kind::Plain).clicked() {
            *delay = (*delay + 50).min(*grinder::WARPER_DELAY_RANGE.end());
        }
        ui.painter().text(value.center(), Align2::CENTER_CENTER, format!("{delay} ms"), FontId::proportional(15.0), INK);
    }

    fn grind_keys(&mut self, ui: &mut Ui) {
        section(ui, "Keys", |_| {});
        let card = panel(ui, KeyRole::ALL.len());
        for (n, role) in KeyRole::ALL.into_iter().enumerate() {
            let rect = line(ui, card, n, role.name(), role.about(), 140.0);
            let waiting = self.binding == Some(Target::Grind(role));
            let text = if waiting { "Press a key" } else { self.saved.grind.key(role) };
            let width = key_width(ui, text).max(54.0);
            let cap = Rect::from_min_size(pos2(rect.right() - 18.0 - width, rect.center().y - 14.0), vec2(width, 28.0));
            let pressed = key_button_at(ui, cap, Id::new(("grind key", n)), text, waiting);
            if pressed.on_hover_text("Click, then press the key. Escape cancels.").clicked() {
                if waiting {
                    self.engine.end_capture();
                    self.binding = None;
                } else {
                    self.binding = Some(Target::Grind(role));
                    self.engine.capture();
                }
            }
        }
    }

    fn grind_screen(&mut self, ui: &mut Ui, state: &State) {
        section(ui, "Screen", |_| {});
        let card = panel(ui, 4);
        let grid = self.saved.grind.grid;
        let about = match &self.calibrating {
            Some(calibrating) => {
                let left = calibrating.until.saturating_duration_since(Instant::now()).as_secs() + 1;
                if calibrating.random.is_none() {
                    format!("Put the pointer on the middle of the Random tile… {left}")
                } else {
                    format!("Now on the tile diagonally below and right of it… {left}")
                }
            }
            None => format!("Random tile at {:.0}, {:.0}, tiles {:.1} × {:.1} apart.", grid.x, grid.y, grid.dx, grid.dy),
        };
        let rect = line(ui, card, 0, "Weapon grid", &about, 230.0);
        let running = self.grinder.running();
        let idle = !running && !state.busy;
        controls(ui, rect, 230.0, |ui| {
            if grid != Grid::default() && button(ui, None, "Reset", Kind::Quiet).clicked() {
                self.saved.grind.grid = Grid::default();
                self.calibrating = None;
            }
            let label = if self.calibrating.is_some() { "Cancel" } else { "Calibrate" };
            if button(ui, Some(Icon::Target), label, Kind::Plain)
                .on_hover_text("Point at the Random tile, then at the tile diagonally below it.")
                .clicked()
            {
                self.calibrating = match self.calibrating {
                    Some(_) => None,
                    None => Some(Calibrating { random: None, until: Instant::now() + CALIBRATE_WAIT }),
                };
            }
        });
        let rect = line(ui, card, 1, "Preview the grid", "Puts the pointer on each tile you own, to check it lines up.", 330.0);
        controls(ui, rect, 330.0, |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for category in Category::ALL.into_iter().rev() {
                if ui.add_enabled_ui(idle, |ui| chip(ui, None, category.name(), false)).inner.clicked() {
                    self.grinder.preview(category);
                }
            }
        });
        let rect = line(ui, card, 2, "Round clock", "Reads the clock at the top of the screen with Windows' own text reader.", 160.0);
        controls(ui, rect, 160.0, |ui| {
            if ui.add_enabled_ui(idle, |ui| button(ui, None, "Read clock", Kind::Plain)).inner.clicked() {
                self.grinder.test_clock();
            }
        });
        let rect = line(ui, card, 3, "Server check", "Looks for the grey screen or the memory-loss character, as Auto rejoin does.", 160.0);
        controls(ui, rect, 160.0, |ui| {
            if ui.add_enabled_ui(idle, |ui| button(ui, None, "Check screen", Kind::Plain)).inner.clicked() {
                self.grinder.test_screen();
            }
        });
    }

    /// Reads the pointer for the calibration once its countdown is up.
    fn take_calibration(&mut self, ctx: &egui::Context) {
        let Some(calibrating) = &mut self.calibrating else { return };
        ctx.request_repaint_after(Duration::from_millis(200));
        if Instant::now() < calibrating.until {
            return;
        }
        let Some(at) = grinder::pointer() else {
            self.calibrating = None;
            return self.say(ctx, "Lore cannot read where the pointer is.", true);
        };
        match calibrating.random {
            None => {
                calibrating.random = Some(at);
                calibrating.until = Instant::now() + CALIBRATE_WAIT;
            }
            Some(random) => {
                self.calibrating = None;
                match Grid::from_points(random, at) {
                    Some(grid) => {
                        self.saved.grind.grid = grid;
                        self.say(ctx, "Weapon grid saved.", false);
                    }
                    None => self.say(ctx, "That didn't look right: the second tile has to be below and to the right of Random. Try again.", true),
                }
            }
        }
    }

    /// The weapons the player owns, a category at a time: the menu leaves the others out of its grid.
    fn weapons_dialog(&mut self, ctx: &egui::Context) {
        let Some(open) = self.weapons else { return };
        let setup = &mut self.saved.grind;
        let mut picked = open;
        let dialog = egui::Modal::new(Id::new("grind weapons"))
            .frame(Frame::new().fill(CARD).stroke(Stroke::new(1.0_f32, LINE)).corner_radius(16).inner_margin(Margin::same(22)))
            .show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 72.0).min(520.0));
                ui.heading("Your weapons");
                ui.label(RichText::new("Switch off the weapons you do not own, so the grid matches the game's.").color(MUTED));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    for category in Category::ALL {
                        if chip(ui, None, category.name(), category == open).clicked() {
                            picked = category;
                        }
                    }
                });
                ui.add_space(8.0);
                let weapons = open.weapons();
                let rows = weapons.len().div_ceil(2);
                let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), rows as f32 * 38.0), Sense::hover());
                for (n, weapon) in weapons.iter().enumerate() {
                    let cell = Rect::from_min_size(
                        area.min + vec2((n / rows) as f32 * area.width() / 2.0, (n % rows) as f32 * 38.0),
                        vec2(area.width() / 2.0, 38.0),
                    );
                    let cell = cell.shrink2(vec2(6.0, 0.0));
                    let mut owned = setup.owns(weapon);
                    let switch = Rect::from_min_size(pos2(cell.right() - 38.0, cell.center().y - 11.0), vec2(38.0, 22.0));
                    if toggle_at(ui, switch, Id::new(("owned", *weapon)), &mut owned, weapon).changed() {
                        setup.set_owned(weapon, owned);
                    }
                    let tint = if owned { Color32::WHITE } else { Color32::from_white_alpha(90) };
                    if let Some(texture) = weapon_icon(ctx, weapon) {
                        let icon = Rect::from_center_size(cell.left_center() + vec2(13.0, 0.0), Vec2::splat(26.0));
                        ui.painter().image(texture, icon, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
                    }
                    let words = ui.painter().with_clip_rect(cell.with_max_x(switch.left() - 8.0).intersect(ui.clip_rect()));
                    let at = cell.left_center() + vec2(36.0, 0.0);
                    words.text(at, Align2::LEFT_CENTER, *weapon, FontId::proportional(14.5), if owned { INK } else { MUTED });
                }
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| button(ui, Some(Icon::Check), "Done", Kind::Primary).clicked()).inner
            });
        self.weapons = if dialog.inner || dialog.should_close() { None } else { Some(picked) };
    }
}
