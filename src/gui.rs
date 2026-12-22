//! The window: the intro, the workspace and dock, and what is kept between sessions.
//!
//! The library, the master switch and the pasted settings are saved through eframe's own storage (a file in the
//! system's app-data folder). Everything that changes which macros can fire ends in `App::sync`, which hands
//! the engine the new list. The parts the pages are drawn with live in `widgets`.

mod about;
mod grind;
mod mouse;

use crate::api::{self, Failed, Login};
use crate::changelog::{self, CURRENT as VERSION};
use crate::discord::Discord;
use crate::engine::{Capture, Engine, Event, Recording};
use crate::grinder::{self, Grinder, KeyRole};
use crate::instance::{self, Claim};
use crate::lang::{self, tr};
use crate::liquid;
use crate::logo;
use crate::look;
use crate::macros::{self, Input, Macro, Mode, Sight, Spot, Step};
use crate::settings::{self, Bind};
use crate::tray;
use crate::widgets::*;
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Frame, Id, Layout, Margin, Rect, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// How long the intro stays up once the pieces have landed, and how long it takes to fade into the app.
const INTRO: f32 = MOVE.1 + 0.8;
const INTRO_FADE: f32 = 0.45;
/// The pieces have time to arrive and break before the workspace appears.
const PAGE_INTRO: f32 = MOVE.1 + 0.55;
const WORKSPACE_WIDTH: f32 = 1120.0;
const DOCK_HEIGHT: f32 = 68.0;
const SIDEBAR_WIDTH: f32 = 192.0;
const SIMPLE_GROUND: Color32 = Color32::from_gray(9);
const SIMPLE_SIDEBAR: Color32 = Color32::from_gray(15);
/// How long a notice stays, and how long a removed row takes to fade.
const NOTICE: f64 = 5.0;
/// The notice shown on a first launch and after each update (`not_for_sale`): the author's words from rbxcache,
/// word for word, each with the size it is set in.
fn not_for_sale_words() -> [(&'static str, f32); 2] {
    [
        (tr!("THIS SOFTWARE MUST NOT BE SOLD.\nNEITHER ALONE NOR AS PART OF A BUNDLE."), 38.0),
        (
            tr!("IF YOU PAID FOR THIS SOFTWARE OR RECEIVED IT AS PART OF A BUNDLE FOLLOWING PAYMENT,\nYOU HAVE BEEN SCAMMED AND SHOULD DEMAND YOUR \
                 MONEY BACK IMMEDIATELY."),
            20.0,
        ),
    ]
}
const STATUS_INTERVAL: Duration = Duration::from_secs(60);
/// Seconds the notice stays up before its Continue button comes in.
const NOTICE_WAIT: f64 = 3.0;
/// The one red in Lore: the notice's, as rbxcache has it.
const WARNING: Color32 = Color32::from_rgb(255, 40, 40);
const LEAVE: f64 = 0.16;
/// A picture of the window to take and then exit: `lore shot`.
pub struct Shot {
    pub path: std::path::PathBuf,
    pub page: String,
    pub seconds: f32,
    /// Where to pretend the pointer is, so a picture can show something pointed at.
    pub hover: Option<egui::Pos2>,
    /// Where to pretend it drags to from there, pressed, over the second that ends half a second before the
    /// picture; and whether it lets go once there, or is still holding on in the picture. To the same place and
    /// letting go, it is a click.
    pub drag: Option<(egui::Pos2, bool)>,
    /// Whether the pretended button is down.
    pub held: bool,
}

/// Opens the window, with `open` (a `.lore` file) added to the library, unless a window is open already: then
/// that one is brought forward and given the file, and this returns at once.
pub fn run(shot: Option<Shot>, open: Option<PathBuf>) -> eframe::Result {
    // A second copy would fire every macro a second time. A copy that is only taking a picture is not one.
    let listener = match shot.is_none().then(|| instance::claim(open.as_deref())) {
        Some(Claim::Second) => return Ok(()),
        Some(Claim::First(listener)) => Some(listener),
        _ => None,
    };
    let icon = egui::IconData { rgba: logo::icon(256), width: 256, height: 256 };
    let viewport =
        egui::ViewportBuilder::default().with_title("Lore").with_inner_size([980.0, 660.0]).with_min_inner_size([780.0, 520.0]).with_icon(icon);
    // A window that only poses for a picture must not take the keyboard from whatever the player is doing.
    let viewport = viewport.with_active(shot.is_none());
    // LORE_DATA names another file to keep everything in, so a test run leaves the real library alone.
    let persistence_path = std::env::var_os("LORE_DATA").map(Into::into);
    eframe::run_native(
        "Lore",
        eframe::NativeOptions { viewport, persistence_path, ..Default::default() },
        Box::new(|cc| Ok(Box::new(App::new(cc, shot, open, listener)))),
    )
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    macros: Vec<Macro>,
    on: bool,
    settings: String,
    /// Whether Lore shows on the player's Discord profile.
    discord: bool,
    /// The macro being made, kept as it is until it is done.
    draft: Macro,
    /// The version whose not-for-sale notice was last acknowledged; another (a first launch, or an update) shows it.
    seen: String,
    /// None in saves from before the news dialog. Use the old notice version once when upgrading.
    seen_news: Option<String>,
    /// Who is logged in to Lore's API. Only they can publish.
    login: Option<Login>,
    /// Whether closing the window keeps Lore in the system tray, with its macros on.
    tray: bool,
    /// Whether macros stop while the player types in Roblox's chat.
    chat: bool,
    /// Whether the keyboard is drawn under the library.
    keyboard: bool,
    /// The language picked in Settings, as its code. Empty until one is picked: then Lore is in the system's.
    language: String,
    appearance: Appearance,
    /// What the Grind page is set to.
    grind: grinder::Setup,
}

impl Default for Saved {
    fn default() -> Self {
        Saved {
            macros: Vec::new(),
            on: true,
            settings: String::new(),
            discord: true,
            draft: Macro::default(),
            seen: String::new(),
            seen_news: None,
            login: None,
            tray: false,
            chat: false,
            keyboard: true,
            language: String::new(),
            appearance: Appearance::default(),
            grind: grinder::Setup::default(),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Appearance {
    #[default]
    Simple,
    Modern,
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Library,
    Maker,
    Market,
    Grind,
    Settings,
    About,
}

impl Page {
    const COUNT: usize = 6;

    fn index(self) -> usize {
        Self::tabs().iter().position(|&(page, _, _)| page == self).unwrap()
    }

    fn tabs() -> [(Self, Icon, &'static str); Self::COUNT] {
        [
            (Self::Library, Icon::Rows, tr!("Your macros")),
            (Self::Market, Icon::Grid, tr!("Discovery")),
            (Self::Maker, Icon::Plus, tr!("Make a macro")),
            (Self::Grind, Icon::Target, tr!("Grind")),
            (Self::Settings, Icon::Sliders, tr!("Settings")),
            (Self::About, Icon::Info, tr!("About")),
        ]
    }

    fn loading_label(self) -> Option<&'static str> {
        match self {
            Self::Maker => Some(tr!("Loading the macro maker")),
            Self::Market => Some(tr!("Loading Discovery")),
            Self::Library | Self::Grind | Self::Settings | Self::About => None,
        }
    }
}

#[derive(Clone, Copy)]
struct PageSlide {
    since: f64,
    axis: Vec2,
}

impl PageSlide {
    fn new(from: Page, to: Page, layout: Appearance, since: f64) -> Self {
        let forward = if layout == Appearance::Simple { Vec2::Y } else { Vec2::X };
        Self { since, axis: if to.index() > from.index() { forward } else { -forward } }
    }

    // The next page enters from the direction of its tab. Sample the same easing
    // a shutter-width earlier so the trail disappears as the page slows down.
    fn sample(self, now: f64, size: Vec2) -> (Vec2, Vec2, f32) {
        let elapsed = (now - self.since) as f32;
        let progress = |age| ease_out(age / 0.25);
        let shown = progress(elapsed);
        let distance = self.axis * size * 0.16;
        let trail = distance * (shown - progress(elapsed - 1.0 / 60.0));
        (distance * (1.0 - shown), trail, shown)
    }
}

struct App {
    /// Where each macro last handed to the engine is in the library.
    sent: std::cell::RefCell<Vec<usize>>,
    saved: Saved,
    directory: Vec<Macro>,
    engine: Engine,
    discord: Discord,
    page: Page,
    drift: MonogramDrift,
    page_slide: Option<PageSlide>,
    /// Time on egui's clock when a page's loading animation began.
    opening_since: Option<f64>,
    started: Instant,
    intro: bool,
    intro_style: LogoIntro,
    /// The macro whose trigger is waiting for a key.
    binding: Option<Target>,
    /// What just happened, whether it went wrong, and when.
    notice: Option<(String, bool, f64)>,
    /// The row fading out before it is removed, and since when.
    leaving: Option<(usize, f64)>,
    search: String,
    filter: Option<Mode>,
    sort: Sort,
    /// How many settings the pasted code holds, or why it could not be read; and the key binds in it.
    read: Result<usize, String>,
    binds: Vec<Bind>,
    /// Whether the player has Easy Slide on in Rivals, when their code says.
    easy_slide: Option<bool>,
    /// A Discovery macro that slides, waiting for the player to say which key it slides on, and since when.
    asking: Option<(Macro, f64)>,
    /// The file this copy was started to open, then one message for each later start of Lore, with its file.
    opened: mpsc::Receiver<Option<PathBuf>>,
    shot: Option<Shot>,
    /// Answers from Lore's API, which is called on threads of its own, and where those threads send them.
    replies: mpsc::Receiver<Reply>,
    reply: mpsc::Sender<Reply>,
    client_status: Arc<Mutex<api::ClientStatus>>,
    dismissed_announcement: Option<String>,
    changelog: Vec<changelog::Version>,
    news: Vec<changelog::Version>,
    checking_update: bool,
    available_update: Option<changelog::Update>,
    /// A login waiting on the browser: setting it calls the login off.
    logging_in: Option<Arc<AtomicBool>>,
    /// Whether Discovery's online list is on its way.
    fetching: bool,
    /// Whether the settings code, once read, is out to be changed. It is kept out of sight otherwise.
    code_open: bool,
    /// When Remove from Discovery was first pressed: a second press within a few seconds takes the macro down.
    removing: Option<f64>,
    /// A macro from the library open in the maker: where it is in the library, and the copy being changed. The
    /// maker's own unfinished macro waits untouched meanwhile.
    editing: Option<(usize, Macro)>,
    /// A Discovery macro open in the maker, to change it there: the player's own, or anyone's for an admin.
    listing: Option<Macro>,
    faces: Faces,
    /// How many presses and releases a recording going on has caught so far.
    recorded: Option<usize>,
    /// When the not-for-sale notice could first be seen, for the wait before its button.
    notice_from: Option<f64>,
    /// The Discovery macro open in the overlay, and when it opened.
    detail: Option<(Macro, f64)>,
    /// The step being dragged to another place in the maker: where it is now, and how far into it it was taken hold of.
    carrying: Option<(usize, f32)>,
    /// Where each step in the maker is drawn, from the left of their row: a step travels to its place from here.
    step_at: Vec<f32>,
    pointing: Option<Pointing>,
    /// The grind run from the Grind page, which goes on whatever page is open.
    grinder: Grinder,
    /// The weapon grid being calibrated on the Grind page.
    calibrating: Option<grind::Calibrating>,
    /// The category open in the Grind page's list of owned weapons, while it is open.
    weapons: Option<grinder::Category>,
}

/// A point being taken in the maker.
struct Pointing {
    /// The step it is for; none for a new step at the end.
    at: Option<usize>,
    since: Instant,
    /// Where the thread that waits out the countdown sends what it read.
    taken: mpsc::Receiver<Option<(Spot, bool)>>,
}

/// How long the player has to put the pointer where a point is to be taken.
const POINTING: Duration = Duration::from_secs(3);

/// The order Discovery's macros are in.
#[derive(Clone, Copy, PartialEq)]
enum Sort {
    /// As the list comes: the ones that ship with Lore, then verified authors, then the newest.
    Featured,
    Downloads,
    Newest,
    Name,
}

impl Sort {
    fn all() -> [(Sort, &'static str); 4] {
        [(Sort::Featured, tr!("Featured")), (Sort::Downloads, tr!("Most downloaded")), (Sort::Newest, tr!("Newest")), (Sort::Name, tr!("A to Z"))]
    }
}

/// A count in little room: 950, 1.2k, 3.4m.
fn short(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.1}m", n as f64 / 1e6),
    }
}

/// What came back from Lore's API.
enum Reply {
    Listed(Result<Vec<Macro>, Failed>),
    CheckedUpdate {
        manual: bool,
        result: Result<Option<changelog::Update>, String>,
    },
    LoggedIn(Result<Login, Failed>),
    Published(Result<Macro, Failed>),
    /// A Discovery macro changed in place, as the API now lists it.
    Changed(Result<Macro, Failed>),
    /// The logged-in player's name and picture now, checked when Lore starts.
    Named(Result<Login, Failed>),
    /// One of the player's own macros taken out of Discovery: its number there and its name.
    Removed(u64, String, Result<(), Failed>),
    /// A macro's number in Discovery and its count, now that it has been added here.
    Downloaded(u64, Result<u64, Failed>),
    /// A profile picture, from its address: round RGBA pixels `FACE` across, or None if it couldn't be had.
    Picture(String, Option<Vec<u8>>),
}

/// How many pixels across a profile picture is fetched at: enough for the largest it is drawn, on a 2x screen.
const FACE: u32 = 64;

/// Profile pictures, each fetched once by its address and then kept for as long as Lore is open.
struct Faces {
    /// None while it is on its way, and for good if it couldn't be had.
    known: HashMap<String, Option<egui::TextureHandle>>,
    /// The mark, for the macros that ship with Lore.
    lore: Option<egui::TextureHandle>,
}

impl Faces {
    /// The picture for an author with the picture at `url`: Lore's mark for its own macros, and none (yet) for
    /// one that is still on its way.
    fn of(&mut self, ctx: &egui::Context, reply: &mpsc::Sender<Reply>, author: &str, url: &str) -> Option<egui::TextureId> {
        if url.is_empty() {
            if author != "Lore" {
                return None;
            }
            let mark = || ctx.load_texture("lore face", image(logo::icon(FACE)), egui::TextureOptions::LINEAR);
            return Some(self.lore.get_or_insert_with(mark).id());
        }
        if let Some(known) = self.known.get(url) {
            return known.as_ref().map(egui::TextureHandle::id);
        }
        self.known.insert(url.into(), None);
        let (reply, ctx, url) = (reply.clone(), ctx.clone(), url.to_owned());
        std::thread::spawn(move || {
            let _ = reply.send(Reply::Picture(url.clone(), api::picture(&url, FACE)));
            ctx.request_repaint();
        });
        None
    }

    fn take(&mut self, ctx: &egui::Context, url: String, rgba: Option<Vec<u8>>) {
        let texture = rgba.map(|rgba| ctx.load_texture(url.as_str(), image(rgba), egui::TextureOptions::LINEAR));
        self.known.insert(url, texture);
    }
}

fn image(rgba: Vec<u8>) -> egui::ColorImage {
    egui::ColorImage::from_rgba_unmultiplied([FACE as usize; 2], &rgba)
}

/// A profile picture in a circle `size` across, or a plain circle while there is none.
fn paint_face(ui: &Ui, center: egui::Pos2, size: f32, face: Option<egui::TextureId>) {
    let rect = Rect::from_center_size(center, Vec2::splat(size));
    match face {
        Some(face) => {
            ui.painter().image(face, rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        None => {
            ui.painter().circle_filled(center, size / 2.0, Color32::from_gray(0x2e));
        }
    }
}

/// What a key pressed for "press a key" is for: a macro in the library, or the one being made.
#[derive(Clone, Copy, PartialEq)]
enum Target {
    Row(usize),
    Draft,
    /// The on/off key of the macro in the maker.
    Switch,
    /// One of the Grind page's keys.
    Grind(KeyRole),
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, shot: Option<Shot>, open: Option<PathBuf>, listener: Option<TcpListener>) -> App {
        let directory = macros::bundled();
        let mut saved: Saved = match (&shot, cc.storage) {
            (None, Some(storage)) => eframe::get_value(storage, eframe::APP_KEY).unwrap_or_default(),
            // A picture shows a library with something in it, and leaves the real one alone.
            _ => {
                let given = |name: &str| std::env::var(name).unwrap_or_default();
                // Every picture but the notice's own is taken as if the notice had been seen.
                let notice = shot.as_ref().is_some_and(|s| s.page == "notice");
                // The two halves of a hyperslide, on the side mouse buttons, as a player would have them.
                let keys = ["Mouse5", "Mouse4"].map(String::from);
                let mut macros: Vec<Macro> = directory.iter().zip(keys).map(|(m, trigger)| Macro { enabled: true, trigger, ..m.clone() }).collect();
                macros.extend(macros::parse(&given("LORE_MACRO")).unwrap_or_default().into_iter().map(|m| Macro { enabled: true, ..m }));
                // The macro in the maker: one handed in, or else one of Lore's own.
                let draft = macros::parse(&given("LORE_DRAFT")).ok().and_then(|given| given.into_iter().next());
                let draft = draft.or_else(|| directory.iter().find(|m| m.name == "Hyperslide: double jump").cloned()).unwrap_or_default();
                Saved {
                    macros,
                    settings: given("LORE_SETTINGS"),
                    draft,
                    appearance: if given("LORE_APPEARANCE") == "modern" { Appearance::Modern } else { Appearance::Simple },
                    seen: if notice { String::new() } else { VERSION.into() },
                    seen_news: Some(if shot.as_ref().is_some_and(|s| s.page == "news") { String::new() } else { VERSION.into() }),
                    // A picture can be taken as if someone were logged in.
                    login: std::env::var("LORE_ACCOUNT").ok().map(|name| Login {
                        token: String::new(),
                        name,
                        avatar: std::env::var("LORE_AVATAR").unwrap_or_default(),
                        id: "shot".into(),
                        admin: false,
                    }),
                    ..Default::default()
                }
            }
        };
        // The language asked for by name, else the one picked in Settings, else the system's. A picture is in
        // English unless it asks, so it comes out the same on any computer.
        let system = || shot.is_none().then(lang::system).flatten().map(str::to_owned);
        let language = std::env::var("LORE_LANG").ok().or_else(|| Some(saved.language.clone()).filter(|code| !code.is_empty())).or_else(system);
        lang::set(&language.unwrap_or_default());
        style(&cc.egui_ctx);
        // The file may have been edited, or written by a version with other rules.
        saved.macros.retain(|m| m.check().is_ok());
        let page = match shot.as_ref().map(|s| s.page.as_str()) {
            Some("market" | "loading" | "detail" | "slide") => Page::Market,
            Some("settings") => Page::Settings,
            Some("maker" | "edit") => Page::Maker,
            Some("about" | "news") => Page::About,
            Some("grind") => Page::Grind,
            _ => Page::Library,
        };
        // A picture of Discovery loading is taken without the intro over it.
        let intro = shot.as_ref().is_none_or(|s| s.page != "loading");
        // A picture of the maker changing the first macro in the library.
        let editing = shot.as_ref().filter(|s| s.page == "edit").and_then(|_| saved.macros.first()).map(|m| (0, m.clone()));
        let (files, opened) = mpsc::channel();
        let (reply, replies) = mpsc::channel();
        if open.is_some() {
            let _ = files.send(open);
        }
        if let Some(listener) = listener {
            let ctx = cc.egui_ctx.clone();
            // Started again while in the tray, Lore comes back out of it.
            instance::listen(listener, files, move || {
                tray::show();
                ctx.request_repaint();
            });
        }
        // A picture of the overlay opens it on the hyperslide macro.
        let detail = shot.as_ref().filter(|s| s.page == "detail").and_then(|_| directory.iter().find(|m| m.name == "Hyperslide: double jump"));
        // Logged in, it is shown as the player's own, with the way to take it down.
        let own = |m: Macro| match &saved.login {
            Some(login) => Macro { id: Some(1), author_id: login.id.clone(), author: login.name.clone(), avatar: login.avatar.clone(), ..m },
            None => m,
        };
        let detail = detail.cloned().map(|m| (own(m), 0.0));
        // A picture of the slide question asks it about Infinite Slides.
        let asking = shot.as_ref().filter(|s| s.page == "slide").and_then(|_| directory.iter().find(|m| m.name == "Infinite Slides"));
        let asking = asking.cloned().map(|m| (m, 0.0));
        let changelog = changelog::bundled();
        let seen_news = saved.seen_news.get_or_insert_with(|| saved.seen.clone());
        let news = changelog::since(seen_news, &changelog);
        let grinder = Grinder::new(saved.grind.clone());
        let mut app = App {
            sent: Default::default(),
            saved,
            directory,
            engine: Engine::start(),
            grinder,
            calibrating: None,
            weapons: None,
            discord: Discord::start(),
            page,
            drift: MonogramDrift::default(),
            page_slide: None,
            opening_since: (!intro).then_some(0.0),
            started: Instant::now(),
            intro,
            intro_style: if shot.is_some() { LogoIntro::for_shot() } else { LogoIntro::pick(None) },
            binding: None,
            replies,
            reply,
            client_status: Arc::default(),
            dismissed_announcement: None,
            changelog,
            news,
            checking_update: false,
            available_update: None,
            logging_in: None,
            fetching: !intro,
            code_open: false,
            removing: None,
            editing,
            listing: None,
            faces: Faces { known: HashMap::new(), lore: None },
            recorded: None,
            detail,
            notice: None,
            leaving: None,
            search: String::new(),
            filter: None,
            sort: Sort::Featured,
            read: Ok(0),
            binds: Vec::new(),
            easy_slide: None,
            carrying: None,
            step_at: Vec::new(),
            pointing: None,
            notice_from: None,
            asking,
            opened,
            shot,
        };
        app.read_settings();
        // A library from before one key started one macro: the later of two on the same key stays on.
        let off: Vec<String> = (0..app.saved.macros.len()).rev().filter_map(|i| one_per_key(&mut app.saved.macros, i)).collect();
        if !off.is_empty() {
            app.say(&cc.egui_ctx, off.join(" "), false);
        }
        if app.shot.is_none() || std::env::var_os("LORE_API").is_some() {
            app.watch_client_status(&cc.egui_ctx);
        }
        if app.shot.is_none() {
            app.check_update(&cc.egui_ctx, false);
            let ctx = cc.egui_ctx.clone();
            tray::start(cc, move || ctx.request_repaint());
            if let Some(token) = app.saved.login.as_ref().map(|login| login.token.clone()) {
                app.call(&cc.egui_ctx, move || Reply::Named(api::me(&token)));
            }
            if !app.ready() {
                app.page = Page::Settings;
            }
            app.drift.next_page();
            app.sync();
        } else if app.page == Page::Market && std::env::var_os("LORE_API").is_some() {
            // A picture of Discovery leaves the network alone, unless it was pointed at an API of its own.
            app.fetching = true;
            app.call(&cc.egui_ctx, || Reply::Listed(api::list()));
        }
        app
    }

    /// Whether Lore has the player's key binds. Until it does, nothing can be added and nothing runs.
    fn ready(&self) -> bool {
        !self.binds.is_empty()
    }

    /// Hands the engine the macros that are on, each with the player's own keys in place of its key binds. One
    /// whose keys cannot be worked out is left out; its row says why.
    fn sync(&self) {
        self.engine.set_on(self.saved.on);
        self.engine.set_chat(self.saved.chat);
        // Those off go too when they have an on/off key, for the engine to watch it.
        let run = self.saved.macros.iter().enumerate().filter(|(_, m)| (m.enabled || !m.switch.is_empty()) && self.ready());
        let (sent, run): (Vec<usize>, Vec<Macro>) = run.filter_map(|(i, m)| Some((i, m.runnable(&self.binds).ok()?))).unzip();
        *self.sent.borrow_mut() = sent;
        self.engine.set_macros(run);
        self.show_status();
    }

    fn show_status(&self) {
        let on = self.saved.macros.iter().filter(|m| m.enabled).count();
        self.discord.show(self.saved.discord.then_some((on, self.saved.macros.len())));
    }

    /// Takes in the macros switched on or off with their on/off keys. The engine has already done it, so it is
    /// told again only if that switched another macro off.
    fn take_switched(&mut self, ctx: &egui::Context) {
        let switched = self.engine.switched();
        for &(n, on) in &switched {
            let Some(i) = self.sent.borrow().get(n).copied() else { continue };
            let Some(m) = self.saved.macros.get_mut(i) else { continue };
            m.enabled = on;
            let said = if on { tr!("{name} is on.", name = m.name) } else { tr!("{name} is off.", name = m.name) };
            match on.then(|| one_per_key(&mut self.saved.macros, i)).flatten() {
                Some(off) => {
                    self.say(ctx, format!("{said} {off}"), false);
                    self.sync();
                }
                None => self.say(ctx, said, false),
            }
        }
        if !switched.is_empty() {
            self.show_status();
        }
    }

    fn read_settings(&mut self) {
        let read = if self.saved.settings.trim().is_empty() { Ok((0, Vec::new(), None)) } else { settings::read(&self.saved.settings) };
        (self.read, self.binds, self.easy_slide) = match read {
            Ok((count, binds, easy_slide)) => (Ok(count), binds, easy_slide),
            Err(why) => (Err(why), Vec::new(), None),
        };
    }

    fn say(&mut self, ctx: &egui::Context, what: impl Into<String>, bad: bool) {
        self.notice = Some((what.into(), bad, ctx.input(|i| i.time)));
    }

    /// The macro the maker is working on: one from the library being changed, or the maker's own.
    fn draft(&mut self) -> &mut Macro {
        if let Some(m) = &mut self.listing {
            return m;
        }
        match &mut self.editing {
            Some((_, m)) => m,
            None => &mut self.saved.draft,
        }
    }

    /// Opens a macro from the library in the maker, to change it there.
    fn edit(&mut self, ctx: &egui::Context, i: usize) {
        let Some(m) = self.saved.macros.get(i) else { return };
        self.editing = Some((i, m.clone()));
        self.listing = None;
        if self.binding.take_if(|target| matches!(target, Target::Draft | Target::Switch)).is_some() {
            self.engine.end_capture();
        }
        self.open(ctx, Page::Maker);
    }

    /// Sends a macro to Discovery under the logged-in player's name, logging them in first if need be.
    fn publish(&mut self, ctx: &egui::Context, m: &Macro) {
        let Some(login) = &self.saved.login else { return self.log_in(ctx) };
        // The API can't know what ships with Lore, so a copy of one of those is caught here.
        if let Some(own) = macros::bundled().into_iter().find(|own| own.plays_like(m)) {
            return self.say(
                ctx,
                tr!("This plays the same as \"{name}\", which comes with Lore and is already in Discovery.", name = own.name),
                true,
            );
        }
        let m = Macro { author: login.name.clone(), verified: false, avatar: String::new(), ..m.clone() };
        let token = login.token.clone();
        self.say(ctx, tr!("Publishing {name}...", name = m.name), false);
        self.call(ctx, move || Reply::Published(api::publish(&token, &m)));
    }

    /// Asks for a PNG file and makes it the picture step `at` clicks, or that of a new step at the end.
    fn pick_image(&mut self, ctx: &egui::Context, at: Option<usize>) {
        let dialog = rfd::FileDialog::new().set_title(tr!("Pick the image to click")).add_filter(tr!("PNG image"), &["png"]);
        let Some(file) = dialog.pick_file() else { return };
        match std::fs::read(&file).map_err(|why| why.to_string()).and_then(|png| look::text(&png)) {
            Ok(png) => {
                let steps = &mut self.draft().steps;
                match at.and_then(|i| steps.get_mut(i)) {
                    // Another picture for a step that has one keeps how that step clicks.
                    Some(Step::Image(sight)) => sight.png = png,
                    Some(step) => *step = Step::Image(Sight::of(png)),
                    None => steps.push(Step::Image(Sight::of(png))),
                }
            }
            Err(why) => self.say(ctx, tr!("Could not use {file}: {why}.", file = file.display(), why), true),
        }
    }

    /// Starts the countdown to taking a point for step `at`, or for a new step at the end.
    fn point(&mut self, ctx: &egui::Context, at: Option<usize>) {
        let (answer, taken) = mpsc::channel();
        let ctx = ctx.clone();
        // Counted on a thread of its own: the window is not drawn while it is minimised or covered by the game, and
        // the point has to be read on time all the same.
        std::thread::spawn(move || {
            std::thread::sleep(POINTING);
            let _ = answer.send(crate::engine::pointed());
            ctx.request_repaint();
        });
        self.carrying = None;
        self.pointing = Some(Pointing { at, since: Instant::now(), taken });
    }

    /// Puts the point that was read into the step it was taken for, or into a new step at the end.
    fn take_point(&mut self, ctx: &egui::Context, at: Option<usize>, read: Option<(Spot, bool)>) {
        let Some((spot, in_game)) = read else {
            return self.say(ctx, tr!("Could not tell where the pointer is. Hold it on the Roblox window, or on your main screen."), true);
        };
        let said = match in_game {
            true => tr!("Took {x}, {y} in the Roblox window.", x = spot.x, y = spot.y),
            false if crate::engine::ONLY_IN_ROBLOX => {
                tr!("Took {x}, {y} on the screen: the pointer was not on the Roblox window.", x = spot.x, y = spot.y)
            }
            false => tr!("Took {x}, {y} on the screen.", x = spot.x, y = spot.y),
        };
        let steps = &mut self.draft().steps;
        if let Some(i) = at {
            let Some(Step::Point(old)) = steps.get_mut(i) else { return };
            // Taken again, a step keeps how the pointer gets there and whether it clicks.
            *old = Spot { click: old.click, glide: old.glide, rest: old.rest, ..spot };
        } else {
            steps.push(Step::Point(spot));
        }
        self.say(ctx, said, false);
    }

    /// Runs `job` (a call to Lore's API) on a thread of its own; its answer is taken in `take_replies`.
    fn call(&self, ctx: &egui::Context, job: impl FnOnce() -> Reply + Send + 'static) {
        let (reply, ctx) = (self.reply.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = reply.send(job());
            ctx.request_repaint();
        });
    }

    fn watch_client_status(&self, ctx: &egui::Context) {
        let (status, pause, ctx) = (Arc::downgrade(&self.client_status), self.engine.remote_pause(), ctx.clone());
        std::thread::spawn(move || {
            while let Some(shared) = status.upgrade() {
                if let Some(new) = api::client_status() {
                    pause.store(new.macros_disabled, Ordering::Relaxed);
                    let mut current = shared.lock().unwrap();
                    if new != *current {
                        *current = new;
                        ctx.request_repaint();
                    }
                }
                drop(shared);
                std::thread::sleep(STATUS_INTERVAL);
            }
        });
    }

    fn client_banner(&mut self, ui: &mut Ui, status: &api::ClientStatus) {
        if status.announcement != self.dismissed_announcement {
            self.dismissed_announcement = None;
        }
        let announcement = status.announcement.as_deref().filter(|_| self.dismissed_announcement.is_none());
        let update = status.update_for(VERSION);
        if !status.macros_disabled && announcement.is_none() && update.is_none() {
            return;
        }
        Frame::new().fill(CARD).stroke(Stroke::new(1.0_f32, LINE)).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if status.macros_disabled {
                note(ui, Icon::Lock, tr!("Macro playback is paused by Lore."), INK);
            }
            if let Some(announcement) = announcement {
                ui.horizontal(|ui| {
                    ui.label(tr!("Announcement"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, Some(Icon::Close), tr!("Dismiss"), Kind::Quiet).clicked() {
                            self.dismissed_announcement = Some(announcement.into());
                        }
                    });
                });
                egui::ScrollArea::vertical().id_salt("announcement").max_height(72.0).show(ui, |ui| {
                    ui.add(egui::Label::new(announcement).wrap());
                });
            }
            if let Some(version) = update {
                ui.hyperlink_to(tr!("Update to Lore {version}", version), format!("{}/tag/v{version}", api::RELEASES));
            }
        });
        ui.add_space(12.0);
    }

    /// Starts a login through the browser, or calls off one that is waiting.
    fn log_in(&mut self, ctx: &egui::Context) {
        if let Some(cancel) = self.logging_in.take() {
            return cancel.store(true, Ordering::Relaxed);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.logging_in = Some(cancel.clone());
        self.say(ctx, tr!("Log in with Discord in your browser, then come back here."), false);
        self.call(ctx, move || Reply::LoggedIn(api::log_in(api::open_in_browser, &cancel)));
    }

    fn log_out(&mut self, ctx: &egui::Context) {
        if let Some(login) = self.saved.login.take() {
            std::thread::spawn(move || api::log_out(&login.token));
            self.say(ctx, tr!("Logged out."), false);
        }
    }

    fn take_replies(&mut self, ctx: &egui::Context) {
        for reply in self.replies.try_iter().collect::<Vec<_>>() {
            match reply {
                Reply::CheckedUpdate { manual, result } => {
                    self.checking_update = false;
                    match result {
                        Ok(update) => {
                            if manual && update.is_none() {
                                self.say(ctx, tr!("Lore is up to date."), false);
                            }
                            self.available_update = update;
                        }
                        Err(why) if manual => self.say(ctx, why, true),
                        Err(_) => {}
                    }
                }
                Reply::Listed(listed) => {
                    self.fetching = false;
                    match listed {
                        Ok(online) => self.directory = macros::listed(online),
                        Err(Failed::LoggedOut) => {}
                        Err(Failed::Said(why)) => self.say(ctx, tr!("Only the macros that ship with Lore are here. {why}", why), true),
                    }
                }
                Reply::LoggedIn(Ok(login)) => {
                    self.logging_in = None;
                    self.say(ctx, tr!("Logged in as {name}.", name = login.name), false);
                    self.saved.login = Some(login);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                Reply::LoggedIn(Err(why)) => {
                    self.logging_in = None;
                    self.say(ctx, failed(why), true);
                }
                Reply::Published(Ok(m)) => {
                    self.say(ctx, tr!("Published {name}. It is in Discovery for everyone now.", name = m.name), false);
                }
                Reply::Published(Err(Failed::LoggedOut)) | Reply::Changed(Err(Failed::LoggedOut)) | Reply::Named(Err(Failed::LoggedOut)) => {
                    if self.saved.login.take().is_some() {
                        self.say(ctx, tr!("Your login ran out. Log in again to publish."), true);
                    }
                }
                Reply::Published(Err(why)) | Reply::Changed(Err(why)) => self.say(ctx, failed(why), true),
                Reply::Changed(Ok(m)) => {
                    self.listing = None;
                    self.say(ctx, tr!("Saved {name} to Discovery.", name = m.name), false);
                    // Back to Discovery, which fetches the list afresh with the change in it.
                    if self.page == Page::Maker {
                        self.open(ctx, Page::Market);
                    }
                }
                Reply::Named(Ok(now)) => {
                    if let Some(login) = &mut self.saved.login {
                        *login = Login { token: std::mem::take(&mut login.token), ..now };
                    }
                }
                Reply::Removed(id, name, Ok(())) => {
                    self.directory.retain(|m| m.id != Some(id));
                    self.say(ctx, tr!("Took {name} out of Discovery.", name), false);
                }
                Reply::Removed(_, _, Err(Failed::LoggedOut)) => {
                    self.saved.login = None;
                    self.say(ctx, tr!("Your login ran out. Log in again to take it down."), true);
                }
                Reply::Removed(_, _, Err(why)) => self.say(ctx, failed(why), true),
                Reply::Downloaded(id, Ok(count)) => {
                    if let Some(m) = self.directory.iter_mut().find(|m| m.id == Some(id)) {
                        m.downloads = count;
                    }
                }
                // The macro was added all the same; only its count is behind.
                Reply::Downloaded(_, Err(_)) => {}
                Reply::Picture(url, rgba) => self.faces.take(ctx, url, rgba),
                // Offline, say: the login is kept for when the API can be reached.
                Reply::Named(Err(_)) => {}
            }
        }
    }

    fn open(&mut self, ctx: &egui::Context, page: Page) {
        if self.page != page {
            let now = ctx.input(|i| i.time);
            self.page_slide = (!calm()).then(|| PageSlide::new(self.page, page, self.saved.appearance, now));
            self.page = page;
            self.drift.next_page();
            self.opening_since = (self.ready() && page.loading_label().is_some() && !calm()).then_some(now);
            ctx.request_repaint();
            if self.opening_since.is_some() && self.shot.is_none() {
                self.intro = false;
                self.intro_style = LogoIntro::pick(Some(self.intro_style));
            }
            // A point being taken was for the macro the maker had open; another may be open by the time it is read.
            self.pointing = None;
            // Fetch in parallel. After the animation, the existing catalog is usable even if Discovery is still fetching.
            if page == Page::Market && self.shot.is_none() && !self.fetching {
                self.fetching = true;
                self.call(ctx, || Reply::Listed(api::list()));
            }
            self.detail = None;
        }
    }

    fn import(&mut self, ctx: &egui::Context, text: &str) {
        if !self.ready() {
            self.open(ctx, Page::Settings);
            return self.say(ctx, tr!("Paste your Rivals settings code first, then add the macro again."), true);
        }
        if text.len() > 1_000_000 {
            return self.say(ctx, tr!("That is too long to be a macro"), true);
        }
        match macros::parse(text) {
            Ok(new) => {
                let added = match &new[..] {
                    [one] => tr!("Added {name}. Switch it on to use it.", name = one.name),
                    many => tr!("Added {n} macros. Switch them on to use them.", n = many.len()),
                };
                // Off until its steps have been looked at: pasted text can come from anywhere.
                self.saved.macros.extend(new.into_iter().map(|m| Macro { enabled: false, ..m.unlisted() }));
                self.say(ctx, added, false);
            }
            Err(why) => self.say(ctx, why, true),
        }
    }

    /// Takes a settings code from the clipboard in place of the one held. One that cannot be used is refused, so
    /// a stray paste never costs the player the code that works.
    fn paste_code(&mut self, ctx: &egui::Context, text: String) {
        let read = if text.len() > 200_000 { Err(tr!("That is too long to be a settings code").into()) } else { settings::read(&text) };
        match read {
            Err(why) => self.say(ctx, why, true),
            Ok((_, binds, _)) if binds.is_empty() => self.say(ctx, tr!("That code has no keyboard binds in it"), true),
            Ok(_) => {
                let was = self.ready();
                self.saved.settings = text;
                self.read_settings();
                self.sync();
                self.say(ctx, if was { tr!("Key binds read again.") } else { tr!("Key binds read. You can add macros now.") }, false);
            }
        }
    }

    /// Adds the macros in a `.lore` file: one opened with Lore, or dropped on the window.
    fn import_file(&mut self, ctx: &egui::Context, file: &Path) {
        self.open(ctx, Page::Library);
        if std::fs::metadata(file).is_ok_and(|about| about.len() > 1_000_000) {
            return self.say(ctx, tr!("That file is too big to be a macro"), true);
        }
        match std::fs::read_to_string(file) {
            Ok(text) => self.import(ctx, &text),
            Err(why) => self.say(ctx, tr!("Could not read {file}: {why}", file = file.display(), why), true),
        }
    }

    /// Moves a finished "press a key" into the macro it was for.
    fn take_capture(&mut self, ctx: &egui::Context) {
        let Some(target) = self.binding else { return };
        match self.engine.captured() {
            Capture::Waiting => {}
            Capture::Idle => self.binding = None,
            Capture::Got(input) => {
                self.engine.end_capture();
                self.binding = None;
                // The new macro's keys are checked with the rest of it, when it is kept.
                match target {
                    Target::Row(i) => self.set_key(ctx, i, input),
                    Target::Draft => self.draft().trigger = input.name().into(),
                    Target::Switch => self.draft().switch = input.name().into(),
                    Target::Grind(role) => match self.saved.grind.set_key(role, input) {
                        Ok(()) => self.say(ctx, format!("{} key set to {}.", role.name(), input.name()), false),
                        Err(why) => self.say(ctx, why, true),
                    },
                }
            }
        }
    }

    /// Pins macro `i` to the top of the library, or lets it go from there. The pinned ones come first, each group in
    /// the order it had; the rows travel to their new places on their own.
    fn pin(&mut self, i: usize) {
        let Some(m) = self.saved.macros.get_mut(i) else { return };
        m.pinned = !m.pinned;
        // Whatever holds a place in the library keeps hold of the same macro.
        let order = pinned_first(&self.saved.macros);
        let now = |old: usize| order.iter().position(|&at| at == old).unwrap_or(old);
        if let Some((at, _)) = &mut self.editing {
            *at = now(*at);
        }
        if let Some(Target::Row(at)) = &mut self.binding {
            *at = now(*at);
        }
        self.saved.macros = order.iter().map(|&at| self.saved.macros[at].clone()).collect();
        self.sync();
    }

    /// Gives macro `i` in the library the key that starts it: one pressed when asked for, or one the macro was
    /// dragged onto.
    fn set_key(&mut self, ctx: &egui::Context, i: usize, input: Input) {
        let Some(m) = self.saved.macros.get_mut(i) else { return };
        let before = std::mem::replace(&mut m.trigger, input.name().into());
        match m.check() {
            // Its first key: it was asked for as it was added or switched on, so on it goes.
            Ok(()) if before.is_empty() => {
                m.enabled = true;
                let said = tr!("{name} is on, and starts with {trigger}.", name = m.name, trigger = m.trigger);
                let off = one_per_key(&mut self.saved.macros, i);
                self.say(ctx, off.map_or(said.clone(), |off| format!("{said} {off}")), false);
                self.sync();
            }
            Ok(()) => {
                let said = tr!("{name} starts with {trigger} now.", name = m.name, trigger = m.trigger);
                let off = one_per_key(&mut self.saved.macros, i);
                self.say(ctx, off.map_or(said.clone(), |off| format!("{said} {off}")), false);
                self.sync();
            }
            Err(why) => {
                m.trigger = before;
                self.say(ctx, why, true);
            }
        }
    }

    fn masthead(&mut self, ui: &mut Ui, t: f32, paused: bool) {
        let (_, row) = ui.allocate_space(vec2(ui.available_width(), 42.0));
        let head = workspace(row);
        brand(ui, head, t);
        let mut right = head.right();
        if self.saved.login.is_some() {
            let rect = Rect::from_center_size(pos2(right - 20.0, head.center().y), Vec2::splat(40.0));
            self.account_at(ui, rect, false);
            right -= 52.0;
        }
        let room = Rect::from_min_max(pos2(head.left() + 120.0, head.top()), pos2(right, head.bottom()));
        self.master(ui, room, paused, true);
    }

    fn sidebar(&mut self, ui: &mut Ui, t: f32, paused: bool) {
        let (_, row) = ui.allocate_space(vec2(ui.available_width(), 42.0));
        brand(ui, row, t);
        ui.add_space(16.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        let pages = Page::tabs();
        let start = ui.next_widget_position();
        let step = 38.0 + ui.spacing().item_spacing.y;
        let size = vec2(ui.available_width(), 38.0);
        let slot = |i: f32| Rect::from_min_size(start + vec2(0.0, step * i), size);
        let responses: [_; Page::COUNT] = std::array::from_fn(|i| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let response = ui.interact(rect, Id::new(("simple tab", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                self.open(ui.ctx(), pages[i].0);
            }
            response
        });
        let id = Id::new("sidebar liquid");
        let (lead, drops) = liquid::selection(ui.ctx(), id, self.page.index(), |i| slot(i).shrink2(vec2(4.0, 1.0)), 10.0, vec2(5.0, 0.0));
        let room = slot(0.0).union(slot((Page::COUNT - 1) as f32)).expand(8.0);
        dock_glow(ui.painter(), lead, 0.42);
        liquid::paint(ui.painter(), id.with("mask"), room, &drops, |u, v| liquid::tint(u, v, t));
        if !calm() {
            liquid::shine(ui.painter(), lead);
        }
        for (i, (response, (page, icon, label))) in responses.into_iter().zip(pages).enumerate() {
            let rect = slot(i as f32);
            let selected = self.page == page;
            response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label));
            let lit = slide(ui.ctx(), response.id.with("highlight"), 0.0, f32::from(response.hovered() || response.has_focus()));
            accent_fill(ui.painter(), rect, 9.0, 0.09 * lit);
            let ink = if selected { INK } else { MUTED.lerp_to_gamma(INK, lit) };
            paint_icon(ui, rect.left_center() + vec2(19.0, 0.0), icon, ink, 1.0);
            ui.painter().with_clip_rect(rect.shrink(8.0).intersect(ui.clip_rect())).text(
                rect.left_center() + vec2(36.0, 0.0),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(15.0),
                ink,
            );
            if response.has_focus() {
                ui.painter().rect_stroke(rect, 9.0, Stroke::new(1.5_f32, INK), StrokeKind::Inside);
            }
            response.on_hover_text(label);
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            let (_, row) = ui.allocate_space(vec2(ui.available_width(), 44.0));
            self.master(ui, row, paused, false);
            if self.saved.login.is_some() {
                ui.add_space(6.0);
                let (_, row) = ui.allocate_space(vec2(ui.available_width(), 40.0));
                self.account_at(ui, row, true);
            }
        });
    }

    fn account_at(&mut self, ui: &Ui, rect: Rect, named: bool) {
        let Some(login) = &self.saved.login else { return };
        let said = tr!("Logged in as {name}", name = login.name);
        let response =
            ui.interact(rect, Id::new("account shortcut"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&said);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &said));
        let face = self.faces.of(ui.ctx(), &self.reply, &login.name, &login.avatar);
        let at = rect.left_center() + vec2(20.0, 0.0);
        ui.painter().rect(
            rect,
            if named { 9.0 } else { 20.0 },
            if response.hovered() { RAISED } else { CARD },
            Stroke::new(1.0_f32, if response.has_focus() { INK } else { LINE }),
            StrokeKind::Inside,
        );
        paint_face(ui, at, 28.0, face);
        if named {
            ui.painter().with_clip_rect(rect.shrink(8.0).intersect(ui.clip_rect())).text(
                at + vec2(22.0, 0.0),
                Align2::LEFT_CENTER,
                &login.name,
                FontId::proportional(14.0),
                INK,
            );
        }
        if response.clicked() {
            self.open(ui.ctx(), Page::Settings);
        }
    }

    fn master(&mut self, ui: &Ui, room: Rect, paused: bool, modern: bool) {
        let (title, hint) = if paused {
            (tr!("Macros paused"), "")
        } else if self.engine.blocked() {
            let why = if cfg!(target_os = "macos") {
                tr!("Allow Lore under Accessibility in System Settings, then open it again.")
            } else {
                tr!("Lore needs an X11 session to read the keyboard.")
            };
            (tr!("Macros cannot run"), why)
        } else if !self.ready() {
            (tr!("Macros waiting"), tr!("Paste your settings code first."))
        } else if self.saved.on && self.engine.chatting() {
            (tr!("Macros paused"), tr!("You are typing in chat. Enter or Esc brings them back."))
        } else if self.saved.on {
            (tr!("Macros on"), "")
        } else {
            (tr!("Macros off"), "")
        };
        let painter = ui.painter();
        let heading = painter.layout(title.into(), FontId::proportional(14.0), INK, (room.width() - 70.0).max(1.0));
        let hint_line = painter.layout_no_wrap(if modern { hint } else { "" }.into(), FontId::proportional(12.0), MUTED);
        let text_width = heading.size().x.max(hint_line.size().x);
        let readout = if modern { room.with_min_x((room.right() - text_width - 74.0).max(room.left())).shrink2(vec2(0.0, 1.0)) } else { room };
        painter.rect(readout, if modern { 20.0 } else { 10.0 }, CARD, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
        let words = readout.shrink2(vec2(if modern { 14.0 } else { 10.0 }, 0.0)).with_max_x(readout.right() - 52.0);
        let clipped = painter.with_clip_rect(words.intersect(ui.clip_rect()));
        let show_hint = modern && !hint.is_empty();
        let both = heading.size().y + if show_hint { hint_line.size().y } else { 0.0 };
        let origin = words.left_center() - vec2(0.0, both / 2.0);
        let heading_height = heading.size().y;
        clipped.galley(origin, heading, INK);
        if show_hint {
            clipped.galley(origin + vec2(0.0, heading_height), hint_line, MUTED);
        }
        let label = ui.interact(words, Id::new("master status"), Sense::hover());
        label.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, format!("{title}. {hint}")));
        if !hint.is_empty() {
            label.on_hover_text(hint);
        } else if !paused && self.saved.on && crate::engine::ONLY_IN_ROBLOX && self.ready() {
            label.on_hover_text(tr!("They fire while Roblox is the window in front."));
        }
        let switch = Rect::from_center_size(readout.right_center() - vec2(if modern { 30.0 } else { 27.0 }, 0.0), vec2(38.0, 22.0));
        if paused {
            paint_icon(ui, switch.center(), Icon::Lock, MUTED, 1.0);
        } else if toggle_at(ui, switch, Id::new("master"), &mut self.saved.on, tr!("Macros")).changed() {
            self.sync();
        }
    }

    fn dock(&mut self, ui: &mut Ui) {
        const PAD: f32 = 6.0;
        const TAB: Vec2 = vec2(48.0, 40.0);
        let pages = Page::tabs();
        let (_, row) = ui.allocate_space(vec2(ui.available_width(), DOCK_HEIGHT));
        let rail = Rect::from_center_size(row.center() - vec2(0.0, 2.0), vec2(TAB.x * pages.len() as f32, TAB.y)).expand(PAD);
        let tabs = rail.shrink(PAD);
        let slot = |i: usize| Rect::from_min_size(tabs.min + vec2(TAB.x * i as f32, 0.0), TAB);

        let responses: [_; Page::COUNT] = std::array::from_fn(|i| {
            let response = ui.interact(slot(i), Id::new(("dock tab", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                self.open(ui.ctx(), pages[i].0);
            }
            response
        });
        let chosen = self.page.index();

        let painter = ui.painter();
        let shadow = egui::epaint::Shadow { offset: [0, 3], blur: 14, spread: 0, color: Color32::from_black_alpha(112) };
        painter.add(shadow.as_shape(rail, 26.0));
        painter.rect(rail, 26.0, CHROME, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
        for (i, response) in responses.iter().enumerate() {
            let target = f32::from(i != chosen && (response.hovered() || response.has_focus()));
            let lit = if calm() { target } else { glide(ui.ctx(), response.id.with("highlight"), 0.0, target) };
            if lit > 0.0 {
                let rect = slot(i).shrink2(vec2(3.0, 0.0));
                dock_glow(painter, rect, 0.43 * lit);
                painter.rect(
                    rect,
                    20.0,
                    DOCK_ACTIVE.gamma_multiply(0.6 * lit),
                    Stroke::new(1.0_f32, DOCK_EDGE.gamma_multiply(lit)),
                    StrokeKind::Inside,
                );
            }
        }
        // The selection flows along the rail; the icons and their hit targets stay put.
        let id = Id::new("dock liquid");
        let flow_slot = |i| Rect::from_min_size(tabs.min + vec2(TAB.x * i, 0.0), TAB).shrink2(vec2(3.0, 2.0));
        let (lead, drops) = liquid::selection(ui.ctx(), id, chosen, flow_slot, 18.0, vec2(0.0, -8.0));
        dock_glow(painter, lead, 1.0);
        let t = self.started.elapsed().as_secs_f32();
        liquid::paint(painter, id.with("mask"), rail.expand(4.0), &drops, |u, v| liquid::tint(u, v, t));
        if !calm() {
            liquid::shine(painter, lead);
        }
        for (i, (response, (_, icon, label))) in responses.into_iter().zip(pages).enumerate() {
            let selected = i == chosen;
            response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label));
            let rect = slot(i).shrink2(vec2(3.0, 0.0));
            let ink = if selected || response.hovered() || response.has_focus() { INK } else { MUTED };
            paint_icon(ui, rect.center(), icon, ink, 1.0);
            if response.has_focus() {
                painter.rect_stroke(rect.shrink(2.0), 18.0, Stroke::new(1.5_f32, INK), StrokeKind::Inside);
            }
            response.on_hover_text(label);
        }
    }

    /// What the library and Discovery show until a settings code has given Lore the player's keys.
    fn gate(&mut self, ui: &mut Ui, title: &str) {
        head(ui, title, "", 0.0, |_| {});
        Frame::new().fill(CARD).stroke(Stroke::new(1.0_f32, LINE)).corner_radius(14).inner_margin(Margin::same(22)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(tr!("Your key binds come first")).size(19.0));
            let why = tr!("A macro presses the keys you play with, so Lore reads them from your Rivals settings before it adds or runs one.");
            ui.label(RichText::new(why).color(MUTED));
            ui.add_space(8.0);
            if button(ui, Some(Icon::Sliders), tr!("Open Settings"), Kind::Primary).clicked() {
                self.open(ui.ctx(), Page::Settings);
            }
        });
    }

    fn library(&mut self, ui: &mut Ui, paused: bool) {
        let now = ui.input(|i| i.time);
        let about = match self.saved.macros.iter().filter(|m| m.enabled).count() {
            // The card under an empty list says what to do about it.
            _ if self.saved.macros.is_empty() => String::new(),
            _ if paused => tr!("Macros paused").into(),
            on if !self.saved.on => tr!("All off. {on} of {macros} will come back on.", macros = self.saved.macros.len(), on),
            on => tr!("{on} of {macros} on", macros = self.saved.macros.len(), on),
        };
        let (mut paste, mut rest) = (false, false);
        let (some, on, keyboard) = (!self.saved.macros.is_empty(), self.saved.on, &mut self.saved.keyboard);
        head(ui, tr!("Your macros"), &about, 560.0, |ui| {
            paste = button(ui, Some(Icon::Paste), tr!("Paste a macro"), Kind::Quiet).clicked();
            if !some {
                return;
            }
            // One press stops every macro, and the next brings back the ones that were on.
            if !paused {
                let (label, kind) = if on { (tr!("Turn all off"), Kind::Plain) } else { (tr!("Turn back on"), Kind::Primary) };
                rest = button(ui, Some(Icon::Switch), label, kind).clicked();
            }
            let (spot, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
            let what = if *keyboard { tr!("Hide the keyboard") } else { tr!("Show the keyboard") };
            if icon_button_at(ui, spot, Id::new("keyboard switch"), Icon::Keys, what).on_hover_text(what).clicked() {
                *keyboard = !*keyboard;
            }
        });
        if rest {
            self.saved.on = !self.saved.on;
            self.sync();
        }
        if self.saved.macros.is_empty() {
            Frame::new().fill(CARD).stroke(Stroke::new(1.0_f32, LINE)).corner_radius(14).inner_margin(Margin::same(22)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(tr!("No macros yet")).size(19.0));
                ui.label(
                    RichText::new(tr!("Pick some from Discovery, open a .lore file someone sent you, or copy a macro and paste it here."))
                        .color(MUTED),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if button(ui, Some(Icon::Grid), tr!("Open Discovery"), Kind::Primary).clicked() {
                        self.open(ui.ctx(), Page::Market);
                    }
                    paste |= button(ui, Some(Icon::Paste), tr!("Paste a macro"), Kind::Quiet).clicked();
                });
            });
        }
        if paste {
            // The clipboard comes back as a paste event, the same as Ctrl+V.
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        }
        if self.saved.macros.is_empty() {
            return;
        }

        const ROW: f32 = 62.0;
        let keys = keys(&self.saved.macros);
        let (mut changed, mut bind, mut share, mut remove, mut on) = (false, None, None, None, None);
        let (mut edit, mut publish, mut pin) = (None, None, None);
        // A macro taken hold of in the list is carried to a key on the keyboard under it.
        let carried = egui::DragAndDrop::payload::<usize>(ui.ctx()).map(|i| *i);
        let mut dropped = None;
        let playing = self.saved.on && !paused;
        let t = self.started.elapsed().as_secs_f32();
        let room = ui.available_height();
        // Keep the keyboard in reach under the rows; scroll it with the list when a short window or banner leaves too little room to pin it.
        let pinned = room >= ROW + 192.0;
        if self.saved.keyboard && pinned {
            let max_key = ((room - 2.0 * ROW - 78.0) / 6.3).clamp(18.0, 30.0);
            egui::TopBottomPanel::bottom("keyboard").frame(Frame::new()).show_separator_line(false).show_inside(ui, |ui| {
                ui.add_space(12.0);
                dropped = keyboard_card(ui, &self.saved.macros, playing, carried.is_some(), t, max_key);
            });
        }
        // With all of them off, the list steps back.
        let awake = 0.5 + 0.5 * glide(ui.ctx(), Id::new("awake"), f32::from(playing), f32::from(playing));
        let draggable = self.saved.keyboard;
        // The key of the macro pointed at, for the keyboard to ring.
        let mut pointed = String::new();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let (_, area) = ui.allocate_space(vec2(ui.available_width(), ROW * keys.len() as f32));
            // One panel holds every row, with a line between each two.
            ui.painter().rect(area, 14.0, CARD, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
            for (i, m) in self.saved.macros.iter_mut().enumerate() {
                let home = i as f32 * ROW;
                if i > 0 {
                    ui.painter().hline(area.x_range().shrink(18.0), area.top() + home, Stroke::new(1.0_f32, LINE));
                }
                // A row travels to its place: when one above it goes, the rest slide up.
                let top = slide(ui.ctx(), keys[i].with("top"), home, home);
                let rect = Rect::from_min_size(area.min + vec2(0.0, top), vec2(area.width(), ROW));
                let gone = self.leaving.filter(|l| l.0 == i).map_or(0.0, |l| ((now - l.1) / LEAVE) as f32);
                let shown = glide(ui.ctx(), keys[i].with("shown"), 0.0, 1.0) * (1.0 - gone).max(0.0) * awake;
                if ui.rect_contains_pointer(rect) {
                    pointed.clone_from(&m.trigger);
                }
                let acted = with_trail(ui, vec2(0.0, (top - home) * 0.25), |ui| {
                    row(ui, rect, keys[i], m, &self.binds, shown, self.binding == Some(Target::Row(i)), draggable)
                });
                changed |= acted.changed;
                if acted.drag {
                    egui::DragAndDrop::set_payload(ui.ctx(), i);
                }
                if acted.pin {
                    pin = Some(i);
                }
                // Switched on with no key to start it: it stays off and asks for one, and comes on once it has it.
                if acted.changed && m.enabled && m.trigger.is_empty() && m.mode.needs_trigger() {
                    m.enabled = false;
                    bind = Some(i);
                } else if acted.changed && m.enabled {
                    on = Some(i);
                }
                if acted.bind {
                    bind = Some(i);
                }
                if acted.share {
                    share = Some(i);
                }
                if acted.edit {
                    edit = Some(i);
                }
                if acted.publish {
                    publish = Some(i);
                }
                if acted.remove {
                    remove = Some(i);
                }
            }
            if self.saved.keyboard && !pinned {
                ui.add_space(12.0);
                dropped = keyboard_card(ui, &self.saved.macros, playing, carried.is_some(), t, 24.0);
            }
        });
        ui.data_mut(|d| d.insert_temp(Id::new("pointed macro key"), pointed));
        if let Some(m) = share.and_then(|i| self.saved.macros.get(i)).cloned() {
            self.share(ui.ctx(), &m);
        }
        if let Some(m) = publish.and_then(|i| self.saved.macros.get(i)).cloned() {
            self.publish(ui.ctx(), &m);
        }
        if let Some(i) = edit {
            self.edit(ui.ctx(), i);
        }
        if let Some(i) = bind {
            self.binding = Some(Target::Row(i));
            self.engine.capture();
        }
        if let Some(i) = remove.filter(|_| self.leaving.is_none()) {
            // It fades first; `update` takes it out of the list once it has.
            self.leaving = Some((i, now));
            self.binding = None;
            self.engine.end_capture();
        }
        if let Some(off) = on.and_then(|i| one_per_key(&mut self.saved.macros, i)) {
            self.say(ui.ctx(), off, false);
        }
        if changed {
            self.sync();
        }
        if let Some((i, input)) = dropped {
            self.set_key(ui.ctx(), i, input);
        }
        if let Some(i) = pin.filter(|_| self.leaving.is_none()) {
            self.pin(i);
        }
        // Its name goes with the pointer while it is carried.
        if let (Some(m), Some(at)) = (carried.and_then(|i| self.saved.macros.get(i)), ui.input(|i| i.pointer.interact_pos())) {
            let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("carried macro")));
            let words = painter.layout_no_wrap(m.name.clone(), FontId::proportional(14.0), INK);
            // Clear of the key under the pointer, which shows where it would land.
            let plate = Rect::from_min_size(at + vec2(18.0, 22.0), words.size() + vec2(24.0, 14.0));
            painter.rect(plate, 9.0, RAISED, Stroke::new(1.0_f32, MUTED), StrokeKind::Inside);
            painter.galley(plate.min + vec2(12.0, 7.0), words, INK);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
    }

    /// Turns a finished recording into steps at the end of the macro being made.
    fn take_recording(&mut self, ctx: &egui::Context, events: &[Event]) {
        self.recorded = None;
        let start = events.first().map(|event| event.2);
        let timed: Vec<_> = events.iter().map(|&(input, down, at)| (input, down, start.map_or_else(Default::default, |start| at - start))).collect();
        let steps = macros::recorded(&timed, &self.binds);
        if steps.is_empty() {
            return self.say(ctx, tr!("Nothing was recorded. Press Record keys, play the keys, then Stop."), true);
        }
        let room = 500usize.saturating_sub(self.draft().steps.len());
        let kept = steps.len().min(room);
        self.draft().steps.extend(steps.into_iter().take(room));
        self.say(ctx, tr!("Recorded {kept} steps.", kept), false);
    }

    /// Saves a macro as a `.lore` file, where the player picks in the system's own save dialog. The window waits
    /// behind it; macros go on firing.
    fn share(&mut self, ctx: &egui::Context, m: &Macro) {
        let name: String = m.name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).collect();
        let dialog = rfd::FileDialog::new().set_title(tr!("Share this macro")).set_file_name(format!("{name}.lore"));
        if let Some(file) = dialog.add_filter(tr!("Lore macro"), &["lore"]).save_file() {
            match std::fs::write(&file, m.shared()) {
                Ok(()) => self.say(ctx, tr!("Saved {file}. Anyone with Lore can open it.", file = file.display()), false),
                Err(why) => self.say(ctx, tr!("Could not save {file}: {why}", file = file.display(), why), true),
            }
        }
    }

    /// A macro built step by step: kept in the library, saved as a file, or published by someone logged in.
    fn maker(&mut self, ui: &mut Ui) {
        /// A change to the steps, made once they have all been drawn.
        enum Edit {
            Back(usize),
            Drop(usize),
            Wait(usize),
        }
        #[derive(PartialEq)]
        enum Made {
            Keep,
            Share,
            Publish,
            Change,
        }
        let mut fresh = false;
        let editing = self.editing.as_ref().map(|(i, _)| self.saved.macros.get(*i).map_or(String::new(), |m| m.name.clone()));
        let listing = self.listing.as_ref().map(|m| (m.name.clone(), m.author.clone()));
        let online = listing.is_some();
        match (&listing, &editing) {
            (Some((name, author)), _) => {
                let about = tr!("Changing {name} by {author} in Discovery.", name, author);
                head(ui, tr!("Edit a Discovery macro"), &about, 0.0, |ui| fresh = button(ui, None, tr!("Cancel"), Kind::Quiet).clicked());
            }
            (None, Some(name)) => {
                let about = tr!("Changing {name} in your macros.", name);
                head(ui, tr!("Edit a macro"), &about, 0.0, |ui| fresh = button(ui, None, tr!("Cancel"), Kind::Quiet).clicked());
            }
            (None, None) => {
                head(ui, tr!("Make a macro"), "", 0.0, |ui| fresh = button(ui, None, tr!("Start again"), Kind::Quiet).clicked());
            }
        }
        if fresh {
            // Cancelling an edit goes back to the maker's own macro, which was left as it was.
            if self.listing.take().is_some() {
                self.open(ui.ctx(), Page::Market);
            } else if self.editing.take().is_none() {
                self.saved.draft = Macro::default();
            }
            if self.binding.take_if(|target| matches!(target, Target::Draft | Target::Switch)).is_some() {
                self.engine.end_capture();
            }
            self.pointing = None;
        }
        if self.pointing.is_some() && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.pointing = None;
        }
        if let Some(Pointing { at, taken, .. }) = &self.pointing
            && let Ok(read) = taken.try_recv()
        {
            let at = *at;
            self.pointing = None;
            self.take_point(ui.ctx(), at, read);
        }
        // The step a point is being taken for, and the seconds left to put the pointer there.
        let pointing = self.pointing.as_ref().map(|p| (p.at, POINTING.saturating_sub(p.since.elapsed()).as_secs_f32().ceil().max(1.0)));
        let waiting = self.binding == Some(Target::Draft);
        let waiting_switch = self.binding == Some(Target::Switch);
        let split = self.saved.appearance == Appearance::Modern;
        let draft = match (&mut self.listing, &mut self.editing) {
            (Some(m), _) | (None, Some((_, m))) => m,
            (None, None) => &mut self.saved.draft,
        };
        let (binds, account) = (&self.binds, self.saved.login.as_ref().map(|login| &login.name));
        let (carrying, step_at) = (&mut self.carrying, &mut self.step_at);
        // The player's own binds first, as those are what a macro for anyone should press.
        let own = binds.iter().filter_map(|b| {
            b.input.map(|input| (format!("@{}", b.action), tr!("Your {action} key ({name})", action = b.action, name = input.name())))
        });
        let mut options: Vec<(String, String)> = own.collect();
        let own = options.len();
        options.extend(Input::every().map(|input| (input.name().to_owned(), input.name().to_owned())));
        let (mut bind, mut made, mut record, mut stop, recorded) = (false, None, false, false, self.recorded);
        let mut bind_switch = false;
        // An image step that wants a picture picked: one that is there, or a new one at the end.
        let mut image: Option<Option<usize>> = None;
        // The same for a point that wants taking.
        let mut point: Option<Option<usize>> = None;
        let mut cancel_point = false;
        let waiting_login = self.logging_in.is_some();
        // The verdict and the ways out stay in reach under the steps, however many there are.
        egui::TopBottomPanel::bottom("maker actions").frame(Frame::new()).show_separator_line(false).show_inside(ui, |ui| {
            ui.add_space(12.0);
            if let Some((_, left)) = pointing {
                note(ui, Icon::Record, &tr!("Hold the pointer where you want it. Taking the point in {left}...", left), INK);
                ui.add_space(8.0);
                cancel_point = button(ui, Some(Icon::Close), tr!("Cancel"), Kind::Quiet).clicked();
                ui.add_space(8.0);
                ui.ctx().request_repaint();
                return;
            }
            if let Some(why) = draft_problem(draft, binds, !online) {
                note(ui, Icon::Warning, &why, MUTED);
                ui.add_space(6.0);
            }
            ui.horizontal_wrapped(|ui| {
                if online {
                    if button(ui, Some(Icon::Check), tr!("Save to Discovery"), Kind::Primary).clicked() {
                        made = Some(Made::Change);
                    }
                    return;
                }
                let keep = if editing.is_some() { (Icon::Check, tr!("Save changes")) } else { (Icon::Plus, tr!("Add to my macros")) };
                if button(ui, Some(keep.0), keep.1, Kind::Primary).clicked() {
                    made = Some(Made::Keep);
                }
                if button(ui, Some(Icon::Share), tr!("Save as a file"), Kind::Plain).clicked() {
                    made = Some(Made::Share);
                }
                let publish = match (account, waiting_login) {
                    (Some(_), _) => (Icon::Grid, tr!("Publish")),
                    (None, false) => (Icon::Lock, tr!("Log in to publish")),
                    (None, true) => (Icon::Close, tr!("Cancel login")),
                };
                if button(ui, Some(publish.0), publish.1, Kind::Plain).clicked() {
                    made = Some(Made::Publish);
                }
            });
            ui.add_space(8.0);
        });
        let page = egui::ScrollArea::vertical().auto_shrink(false);
        page.show(ui, |ui| {
            if pointing.is_some() {
                ui.disable();
            }
            let room = ui.available_rect_before_wrap();
            let divide = room.left() + (room.width() * 0.37).clamp(264.0, 375.0);
            let setup_rect = if split { room.with_max_x(divide) } else { room };
            let mut setup = ui.new_child(UiBuilder::new().id_salt("studio setup").max_rect(setup_rect));
            if !split {
                setup.spacing_mut().item_spacing.y = 5.0;
            }
            card(&mut setup, |ui| {
                let field = |ui: &mut Ui, text: &mut String, title: &str, hint: &str, limit| {
                    let label = ui.label(RichText::new(title).color(MUTED));
                    let edit = egui::TextEdit::singleline(text).hint_text(hint).margin(Margin::symmetric(10, 7));
                    ui.add(edit.char_limit(limit).desired_width(f32::INFINITY)).labelled_by(label.id);
                };
                let name = |ui: &mut Ui| field(ui, &mut draft.name, tr!("Name"), tr!("What to call it"), 60);
                let description = |ui: &mut Ui| field(ui, &mut draft.description, tr!("Description"), tr!("What it does, in a line"), 200);
                let (mut name, mut description) = (name, description);
                if split {
                    name(ui);
                    description(ui);
                } else {
                    ui.columns(2, |cols| {
                        name(&mut cols[0]);
                        description(&mut cols[1]);
                    });
                }
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    // A Discovery macro has no key of its own: each player picks one when they add it. Snap tap and
                    // loop have none at all: they are at work whenever they are on.
                    if !online && draft.mode.needs_trigger() {
                        ui.label(RichText::new(tr!("Fires on")).color(MUTED));
                        let label = if waiting {
                            tr!("Press a key")
                        } else if draft.trigger.is_empty() {
                            tr!("Pick a key")
                        } else {
                            draft.trigger.as_str()
                        };
                        let (cap, _) = ui.allocate_exact_size(vec2(key_width(ui, label), 26.0), Sense::hover());
                        bind = key_button_at(ui, cap, Id::new("draft key"), label, waiting).clicked();
                        ui.add_space(16.0);
                    }
                    for mode in [Mode::Press, Mode::Hold, Mode::Toggle, Mode::Snap, Mode::Loop] {
                        if chip(ui, Some(mode_icon(mode)), mode.name(), draft.mode == mode).on_hover_text(mode.says()).clicked() {
                            draft.mode = mode;
                            // Snap tap starts from the two keys most players want it on.
                            if mode == Mode::Snap && draft.steps.is_empty() {
                                draft.steps = vec![Step::Tap("A".into()), Step::Tap("D".into())];
                            }
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if !online {
                        let about = ui.label(RichText::new(tr!("On/off key")).color(MUTED));
                        about.on_hover_text(tr!("A key that switches this macro on and off while you play, so you need not come back to Lore"));
                        let label = if waiting_switch {
                            tr!("Press a key")
                        } else if draft.switch.is_empty() {
                            tr!("None")
                        } else {
                            draft.switch.as_str()
                        };
                        let (cap, _) = ui.allocate_exact_size(vec2(key_width(ui, label), 26.0), Sense::hover());
                        bind_switch = key_button_at(ui, cap, Id::new("draft switch"), label, waiting_switch)
                            .on_hover_text(tr!("Pick the on/off key"))
                            .clicked();
                        if !draft.switch.is_empty() {
                            let clear = Rect::from_center_size(pos2(cap.right() + 18.0, cap.center().y), vec2(26.0, 26.0));
                            ui.allocate_rect(Rect::from_min_max(cap.right_top(), clear.right_bottom()), Sense::hover());
                            if icon_button_at(ui, clear, Id::new("clear switch"), Icon::Close, tr!("Clear the on/off key")).clicked() {
                                draft.switch.clear();
                            }
                        }
                        ui.add_space(16.0);
                    }
                    // Snap tap presses nothing on its own, so it has no pace to keep.
                    if draft.mode == Mode::Snap {
                        return;
                    }
                    let about = ui.label(RichText::new(tr!("Input limit")).color(MUTED));
                    let about = about
                        .on_hover_text(tr!("The most keys it presses a second. It holds back a macro that is faster than the game can follow, \
                         and paces one that repeats with no waits of its own."));
                    let limit = egui::DragValue::new(&mut draft.limit)
                        .range(0..=macros::LIMIT)
                        .speed(0.5)
                        .custom_formatter(|n, _| if n == 0.0 { tr!("None").into() } else { tr!("{n} a second", n) })
                        .custom_parser(|text| parse_rate(text, tr!("None"), tr!("{n} a second")));
                    ui.add(limit).labelled_by(about.id);
                });
            });
            let steps_min = if split { pos2(divide + 14.0, room.top()) } else { pos2(room.left(), setup.min_rect().bottom() + 14.0) };
            let steps_rect = Rect::from_min_max(steps_min, room.max.max(steps_min));
            let mut steps = ui.new_child(UiBuilder::new().id_salt("studio steps").max_rect(steps_rect));
            card(&mut steps, |ui| {
                let snap = draft.mode == Mode::Snap;
                // Capture commands stay above the strip when it has lots of steps.
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(if snap { tr!("Keys") } else { tr!("Steps") }).size(17.0));
                    if snap {
                        return;
                    }
                    ui.add_space(6.0);
                    if recorded.is_some() {
                        stop = button(ui, Some(Icon::Record), tr!("Stop recording"), Kind::Primary).clicked();
                    } else {
                        record = button(ui, Some(Icon::Record), tr!("Record keys"), Kind::Plain)
                            .on_hover_text(tr!("Play the keys, in Rivals or here, and they become steps with their timing"))
                            .clicked();
                    }
                    let add = button(ui, Some(Icon::Plus), tr!("Take a point"), Kind::Plain);
                    if add.on_hover_text(tr!("Puts the pointer on a spot and clicks it. You get 3 seconds to hold the pointer there")).clicked() {
                        point = Some(None);
                    }
                });
                // Said only while it is news: once there are steps, the row of them shows how it works.
                let about = if snap {
                    tr!("Two keys that oppose each other, such as A and D. While both are held, the one pressed last wins.")
                } else if draft.steps.is_empty() {
                    tr!("No steps yet. Add one below, or record your keys.")
                } else {
                    ""
                };
                if !about.is_empty() {
                    ui.label(RichText::new(about).color(MUTED));
                }
                ui.add_space(8.0);
                let waits: Vec<bool> = draft.steps.iter().map(|step| matches!(step, Step::Wait(_))).collect();
                let mut edit = None;
                let strip = egui::ScrollArea::horizontal().id_salt("steps").show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        // Where the row starts, and the pointer while its button is down: a step taken hold of goes with it.
                        let origin = ui.cursor().left();
                        let pointer = ui.input(|i| i.pointer.interact_pos().filter(|_| i.pointer.primary_down()));
                        if pointer.is_none() {
                            *carrying = None;
                        }
                        if step_at.len() != waits.len() {
                            step_at.clear();
                        }
                        let chase = if calm() { 1.0 } else { 1.0 - (-ui.input(|i| i.stable_dt).min(0.05) * 18.0).exp() };
                        let mut homes: Vec<Rect> = Vec::new();
                        for (i, step) in draft.steps.iter_mut().enumerate() {
                            // Two steps with nothing between them meet at a gap that can take a wait.
                            if i > 0 && !waits[i] && !waits[i - 1] {
                                let (gap, _) = ui.allocate_exact_size(vec2(36.0, NODE), Sense::hover());
                                dotted(ui, gap.shrink2(vec2(3.0, 0.0)));
                                let plus = Rect::from_center_size(gap.center(), Vec2::splat(22.0));
                                let named = tr!("Add a wait before step {n}", n = i + 1);
                                if icon_button_at(ui, plus, Id::new(("wait before", i)), Icon::Plus, &named)
                                    .on_hover_text(tr!("Add a wait here"))
                                    .clicked()
                                {
                                    edit = Some(Edit::Wait(i));
                                }
                            }
                            let node = if waits[i] { vec2(112.0, NODE) } else { vec2(176.0, NODE) };
                            let (home, all) = ui.allocate_exact_size(node, Sense::hover());
                            homes.push(home);
                            // It is drawn where it has got to on the way to its place, or where it is being carried.
                            let slot = home.left() - origin;
                            if step_at.len() <= i {
                                step_at.push(slot);
                            }
                            let held = carrying.filter(|carried| carried.0 == i).zip(pointer);
                            step_at[i] = match held {
                                Some(((_, grip), at)) => at.x - grip - origin,
                                None if (slot - step_at[i]).abs() < 0.5 => slot,
                                None => step_at[i] + (slot - step_at[i]) * chase,
                            };
                            if step_at[i] != slot {
                                ui.ctx().request_repaint();
                            }
                            let rect = home.translate(vec2(step_at[i] - slot, 0.0));
                            // The whole step is the handle. Its own controls are laid over it after this, and keep their clicks.
                            let grab = ui.interact(rect, Id::new(("grab step", i)), Sense::drag()).on_hover_cursor(egui::CursorIcon::Grab);
                            if grab.drag_started()
                                && let Some(at) = pointer
                            {
                                *carrying = Some((i, at.x - rect.left()));
                            }
                            let held = held.is_some();
                            let lit = glide(ui.ctx(), Id::new(("node", i)), 0.0, f32::from(held || ui.rect_contains_pointer(rect)));
                            let mut build = UiBuilder::new().max_rect(rect).id_salt(("node", i)).layout(Layout::top_down(Align::Min));
                            if held {
                                // Over its neighbours while it is carried, and the row follows it to either end.
                                build = build.layer_id(egui::LayerId::new(egui::Order::Tooltip, Id::new("carried step")));
                                ui.scroll_to_rect(rect, None);
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                            }
                            let mut inside = ui.new_child(build);
                            if held {
                                // Lifted off the row: a shadow under it, and a plate for a wait, which has none of its own.
                                inside.painter().rect_filled(rect.translate(vec2(0.0, 5.0)), 12.0, Color32::from_black_alpha(120));
                                inside.painter().rect(rect, 12.0, CARD, Stroke::new(1.0_f32, MUTED), StrokeKind::Inside);
                            }
                            // A wait's buttons sit under its length; a step's in its top corner, out of the way of its key.
                            let corner =
                                if waits[i] { pos2(rect.center().x + 13.0, rect.bottom() - 15.0) } else { rect.right_top() + vec2(-19.0, 19.0) };
                            if let Step::Wait(ms) = step {
                                // A wait is the gap itself: its length sits on the line from one step to the next.
                                all.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::WidgetType::Label, true, tr!("Step {n}: Wait {ms} ms", n = i + 1, ms))
                                });
                                dotted(&inside, rect.shrink2(vec2(3.0, 0.0)));
                                let field = Rect::from_center_size(rect.center(), vec2(76.0, 24.0));
                                inside.put(field, egui::DragValue::new(ms).range(0..=60_000).suffix(" ms"));
                            } else {
                                let edge = if held { INK } else { LINE.lerp_to_gamma(MUTED, 0.6 * lit) };
                                inside.painter().rect(rect, 12.0, WELL.lerp_to_gamma(CARD, lit), Stroke::new(1.0_f32, edge), StrokeKind::Inside);
                                // Its place in the run, and what it does, small along the top.
                                let number = (i + 1).to_string();
                                inside.painter().text(
                                    rect.left_top() + vec2(12.0, 19.0),
                                    Align2::LEFT_CENTER,
                                    number,
                                    FontId::proportional(12.0),
                                    MUTED,
                                );
                                let mut kind = kind_of(step);
                                let named = tr!("Step {n}: {kind}", n = i + 1, kind = kinds()[kind]);
                                let head = Rect::from_min_size(rect.left_top() + vec2(28.0, 8.0), vec2(rect.width() - 90.0, 22.0));
                                let mut top = inside.new_child(UiBuilder::new().max_rect(head).layout(Layout::top_down(Align::Min)));
                                let pick =
                                    egui::ComboBox::from_id_salt(("kind", i)).width(head.width()).selected_text(RichText::new(kinds()[kind]).small());
                                let pick = pick.show_ui(&mut top, |ui| {
                                    for (n, name) in kinds().iter().enumerate() {
                                        ui.selectable_value(&mut kind, n, *name);
                                    }
                                });
                                pick.response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, &named));
                                if kind != kind_of(step) {
                                    *step = with_kind(step, kind);
                                }
                                let body = Rect::from_min_max(rect.left_top() + vec2(10.0, 36.0), rect.right_bottom() - vec2(10.0, 10.0));
                                match step {
                                    Step::Tap(k) | Step::Down(k) | Step::Up(k) => {
                                        // The key as a key: a bind shows the action, with the key it is on for this player under it.
                                        let bind = k.strip_prefix('@').map(|action| settings::find(binds, action));
                                        let (cap, under) = match bind {
                                            Some(Some(Bind { action, input: Some(input), .. })) => {
                                                (action.as_str(), tr!("Your key: {name}", name = input.name()))
                                            }
                                            Some(_) => (k.trim_start_matches('@'), tr!("Not in your settings").to_owned()),
                                            None => (k.as_str(), tr!("Same key for everyone").to_owned()),
                                        };
                                        let shown = options.iter().find(|o| o.0 == *k).map_or(k.trim_start_matches('@'), |o| o.1.as_str());
                                        let named = tr!("Step {n} key: {shown}", n = i + 1, shown);
                                        let width = (key_width(&inside, cap) + 12.0).clamp(84.0, body.width());
                                        let place = Rect::from_center_size(body.center() - vec2(0.0, 9.0), vec2(width, 32.0));
                                        let cap = key_button_at(&inside, place, Id::new(("key", i)), cap, false).on_hover_text(tr!("Pick the key"));
                                        cap.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, &named));
                                        let painter = inside.painter();
                                        painter.text(
                                            pos2(body.center().x, place.bottom() + 13.0),
                                            Align2::CENTER_CENTER,
                                            under,
                                            FontId::proportional(11.5),
                                            MUTED,
                                        );
                                        // The list of keys opens under the cap: the player's binds first, then every key.
                                        let list = Id::new(("key list", i));
                                        if cap.clicked() {
                                            inside.memory_mut(|memory| memory.toggle_popup(list));
                                        }
                                        let close = egui::PopupCloseBehavior::CloseOnClickOutside;
                                        egui::popup_below_widget(&inside, list, &cap, close, |ui| {
                                            ui.set_min_width(230.0);
                                            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                                                for (n, (value, label)) in options.iter().enumerate() {
                                                    if n == 0 && own > 0 {
                                                        ui.label(RichText::new(tr!("Your binds")).small().color(MUTED));
                                                    }
                                                    if n == own {
                                                        ui.label(RichText::new(tr!("Every key")).small().color(MUTED));
                                                    }
                                                    if ui.selectable_label(k == value, label).clicked() {
                                                        *k = value.clone();
                                                        ui.memory_mut(|memory| memory.close_popup());
                                                    }
                                                }
                                            });
                                        });
                                    }
                                    Step::Move(x, y) => {
                                        let fields = Rect::from_center_size(body.center() - vec2(0.0, 9.0), vec2(body.width(), 24.0));
                                        inside.scope_builder(UiBuilder::new().max_rect(fields).layout(Layout::left_to_right(Align::Center)), |ui| {
                                            ui.add(egui::DragValue::new(x).range(-2000..=2000).prefix(format!("{} ", tr!("right"))));
                                            ui.add(egui::DragValue::new(y).range(-2000..=2000).prefix(format!("{} ", tr!("down"))));
                                        });
                                    }
                                    Step::Scroll(notches) => {
                                        // Which way, as a key that flips it, and how far beside it.
                                        let row = Rect::from_center_size(body.center() - vec2(0.0, 9.0), vec2(body.width(), 28.0));
                                        let way = if *notches < 0 { tr!("Up") } else { tr!("Down") };
                                        let cap = Rect::from_min_size(row.left_top() + vec2(14.0, 0.0), vec2(58.0, 28.0));
                                        let flip = key_button_at(&inside, cap, Id::new(("scroll way", i)), way, false);
                                        if flip.on_hover_text(tr!("Scroll the other way")).clicked() {
                                            *notches = -*notches;
                                        }
                                        let mut far = notches.abs();
                                        let field =
                                            Rect::from_min_max(pos2(cap.right() + 8.0, row.top() + 2.0), pos2(row.right() - 8.0, row.bottom() - 2.0));
                                        let most = macros::SCROLL as i32;
                                        let dragged = inside.put(
                                            field,
                                            egui::DragValue::new(&mut far).range(1..=most).speed(0.1).suffix(format!(" {}", tr!("notches"))),
                                        );
                                        dragged.widget_info(|| {
                                            egui::WidgetInfo::labeled(egui::WidgetType::DragValue, true, tr!("Step {n} notches", n = i + 1))
                                        });
                                        *notches = if *notches < 0 { -far } else { far };
                                    }
                                    Step::Image(sight) => {
                                        let place = Rect::from_center_size(body.center() - vec2(0.0, 9.0), vec2(body.width(), 32.0));
                                        let picked = match thumb(inside.ctx(), &sight.png) {
                                            // The picture itself, as large as fits, is the button that picks another.
                                            Some(texture) => {
                                                let size = texture.size_vec2();
                                                let fit = size * (place.width() / size.x).min(place.height() / size.y).min(1.0);
                                                let named = tr!("Step {n} image, {x} by {y} pixels. Pick another", n = i + 1, x = size.x, y = size.y);
                                                let button = inside.interact(place, Id::new(("image", i)), Sense::click());
                                                button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &named));
                                                let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                                                inside.painter().image(
                                                    texture.id(),
                                                    Rect::from_center_size(place.center(), fit),
                                                    whole,
                                                    Color32::WHITE,
                                                );
                                                button.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tr!("Pick another image"))
                                            }
                                            None => key_button_at(&inside, place, Id::new(("image", i)), tr!("Pick an image"), false),
                                        };
                                        if picked.clicked() {
                                            image = Some(Some(i));
                                        }
                                        // How it is clicked, in a few words that open the times to change.
                                        let moves = if sight.glide == 0 {
                                            tr!("Snaps to it").to_owned()
                                        } else {
                                            tr!("Glides {glide} ms", glide = sight.glide)
                                        };
                                        let waits = if sight.timeout == 0 {
                                            tr!("no time limit").to_owned()
                                        } else {
                                            tr!("{timeout} s limit", timeout = sight.timeout / 1000)
                                        };
                                        let (about, named) = (
                                            format!("{moves} \u{b7} {waits}"),
                                            tr!("Step {n} image options: {moves}, {waits}", n = i + 1, moves, waits),
                                        );
                                        let under = Rect::from_center_size(pos2(body.center().x, place.bottom() + 13.0), vec2(body.width(), 18.0));
                                        let how = options_line(&inside, under, Id::new(("image how", i)), about, &named);
                                        let list = Id::new(("image options", i));
                                        if how.clicked() {
                                            inside.memory_mut(|memory| memory.toggle_popup(list));
                                        }
                                        let how = how.on_hover_text(tr!("Change how it is clicked"));
                                        egui::popup_below_widget(&inside, list, &how, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
                                            ui.set_min_width(250.0);
                                            let small = |text: &str| RichText::new(text).small().color(MUTED);
                                            pointer_options(ui, &mut sight.glide, &mut sight.rest, tr!("Rest on it before the click"));
                                            ui.add_space(6.0);
                                            ui.label(small(tr!("Give up if it is not found in")));
                                            let mut seconds = sight.timeout / 1000;
                                            let never = |n: f64, _| if n < 1.0 { tr!("No limit").to_owned() } else { format!("{n:.0} s") };
                                            let field = egui::DragValue::new(&mut seconds)
                                                .range(0..=Sight::PATIENCE / 1000)
                                                .speed(0.2)
                                                .custom_formatter(never);
                                            if ui.add(field).changed() {
                                                sight.timeout = seconds * 1000;
                                            }
                                            ui.label(small(tr!(
                                                "A run that gives up ends there. A macro that repeats starts again from its first step."
                                            )));
                                        });
                                    }
                                    Step::Point(spot) => {
                                        // Where it is, as a key that takes it again; a number while one is being taken.
                                        let counting = pointing.filter(|(at, _)| *at == Some(i)).map(|(_, left)| left);
                                        let label = match counting {
                                            Some(left) => format!("{left}"),
                                            None if spot.w == 0 => tr!("Take a point").to_owned(),
                                            None => format!("{}, {}", spot.x, spot.y),
                                        };
                                        let width = (key_width(&inside, &label) + 12.0).clamp(84.0, body.width());
                                        let place = Rect::from_center_size(body.center() - vec2(0.0, 9.0), vec2(width, 32.0));
                                        let named = tr!("Step {n} point: {label}. Take it again", n = i + 1, label);
                                        let cap = key_button_at(&inside, place, Id::new(("point", i)), &label, counting.is_some());
                                        cap.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &named));
                                        if cap.on_hover_text(tr!("Take it again: you get 3 seconds to put the pointer there")).clicked() {
                                            point = Some(Some(i));
                                        }
                                        let does = if spot.click { tr!("Clicks") } else { tr!("Only moves") };
                                        let moves = if spot.glide == 0 {
                                            tr!("snaps to it").to_owned()
                                        } else {
                                            tr!("glides {glide} ms", glide = spot.glide)
                                        };
                                        let (about, named) = (
                                            format!("{does} \u{b7} {moves}"),
                                            tr!("Step {n} point options: {does}, {moves}", n = i + 1, does, moves),
                                        );
                                        let under = Rect::from_center_size(pos2(body.center().x, place.bottom() + 13.0), vec2(body.width(), 18.0));
                                        let how = options_line(&inside, under, Id::new(("point how", i)), about, &named);
                                        let list = Id::new(("point options", i));
                                        if how.clicked() {
                                            inside.memory_mut(|memory| memory.toggle_popup(list));
                                        }
                                        let how = how.on_hover_text(tr!("Change where it is and what happens there"));
                                        egui::popup_below_widget(&inside, list, &how, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
                                            ui.set_min_width(250.0);
                                            let small = |text: &str| RichText::new(text).small().color(MUTED);
                                            if spot.w > 0 && spot.h > 0 {
                                                ui.label(small(tr!("Where, from the top left of the game")));
                                                ui.horizontal(|ui| {
                                                    ui.add(egui::DragValue::new(&mut spot.x).range(0..=spot.w as i32 - 1).prefix("x "));
                                                    ui.add(egui::DragValue::new(&mut spot.y).range(0..=spot.h as i32 - 1).prefix("y "));
                                                });
                                                ui.add_space(6.0);
                                            }
                                            ui.label(small(tr!("Once the pointer is there")));
                                            ui.horizontal(|ui| {
                                                if chip(ui, None, tr!("Click"), spot.click).clicked() {
                                                    spot.click = true;
                                                }
                                                if chip(ui, None, tr!("Only move"), !spot.click).clicked() {
                                                    spot.click = false;
                                                }
                                            });
                                            ui.add_space(6.0);
                                            let rests =
                                                if spot.click { tr!("Rest on it before the click") } else { tr!("Rest on it before the next step") };
                                            pointer_options(ui, &mut spot.glide, &mut spot.rest, rests);
                                            if spot.w > 0 && spot.h > 0 {
                                                ui.add_space(6.0);
                                                let taken = tr!(
                                                    "Taken at {w} by {h}. In a window of another size it keeps its share of the way.",
                                                    w = spot.w,
                                                    h = spot.h
                                                );
                                                ui.label(small(&taken));
                                            }
                                        });
                                    }
                                    Step::Wait(_) => {}
                                }
                            }
                            // Every step can go, and every one but the first can move back a place.
                            let drop = Rect::from_center_size(corner, Vec2::splat(22.0));
                            if icon_button_at(&inside, drop, Id::new(("drop step", i)), Icon::Close, &tr!("Remove step {n}", n = i + 1)).clicked() {
                                edit = Some(Edit::Drop(i));
                            }
                            let left = drop.translate(vec2(-26.0, 0.0));
                            if i > 0
                                && icon_button_at(&inside, left, Id::new(("back step", i)), Icon::Left, &tr!("Move step {n} left", n = i + 1))
                                    .clicked()
                            {
                                edit = Some(Edit::Back(i));
                            }
                        }
                        // Carried past the middle of a neighbour, it takes the neighbour's place, and the neighbour
                        // travels to the one it left.
                        if let Some((from, _)) = carrying.as_mut().filter(|carried| carried.0 < homes.len()) {
                            let middles: Vec<f32> = homes.iter().map(|home| home.center().x).collect();
                            let to = place(origin + step_at[*from] + homes[*from].width() / 2.0, *from, &middles);
                            draft.steps.swap(*from, to);
                            step_at.swap(*from, to);
                            *from = to;
                        }
                    });
                });
                // The wheel goes through the steps while the pointer is over them, as few mice have one that turns
                // sideways. It is taken here, before the page gets it, so the page stays where it is meanwhile.
                let room = strip.content_size.x - strip.inner_rect.width();
                if room > 0.0 && ui.rect_contains_pointer(strip.inner_rect) {
                    let turned = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y));
                    if turned != 0.0 {
                        let mut state = strip.state;
                        state.offset.x = (state.offset.x - turned).clamp(0.0, room);
                        state.store(ui.ctx(), strip.id);
                    }
                }
                match edit {
                    Some(Edit::Back(i)) => {
                        draft.steps.swap(i - 1, i);
                        step_at.swap(i - 1, i);
                    }
                    Some(Edit::Drop(i)) => drop(draft.steps.remove(i)),
                    Some(Edit::Wait(i)) => draft.steps.insert(i, Step::Wait(20)),
                    None => {}
                }
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    // The plus says "add"; the word says what.
                    if button(ui, Some(Icon::Plus), tr!("Key"), Kind::Plain).on_hover_text(tr!("Presses a key or a mouse button")).clicked() {
                        draft.steps.push(Step::Tap("Space".into()));
                    }
                    if button(ui, Some(Icon::Plus), tr!("Wait"), Kind::Plain).clicked() {
                        draft.steps.push(Step::Wait(20));
                    }
                    if button(ui, Some(Icon::Plus), tr!("Move"), Kind::Quiet).on_hover_text(tr!("Moves the mouse by so much")).clicked() {
                        draft.steps.push(Step::Move(0, 0));
                    }
                    if button(ui, Some(Icon::Plus), tr!("Scroll"), Kind::Quiet).on_hover_text(tr!("Turns the mouse wheel up or down")).clicked() {
                        draft.steps.push(Step::Scroll(1));
                    }
                    let add = button(ui, Some(Icon::Plus), tr!("Image"), Kind::Quiet);
                    if add
                        .on_hover_text(tr!("Clicks a picture once it shows. Snip it off your screen with Win+Shift+S, then pick the file here"))
                        .clicked()
                    {
                        image = Some(None);
                    }
                });
                if let Some(count) = recorded {
                    // A dot that breathes while it listens.
                    let breath = if calm() { 1.0 } else { 0.55 + 0.45 * (ui.input(|i| i.time) * 4.0).sin() as f32 };
                    let what = tr!(
                        "Recording, {count} presses and releases so far. Play it in Rivals or here, then press Stop or Esc. Clicks of the left \
                         and right mouse buttons are left out.",
                        count
                    );
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        paint_icon(ui, dot.center(), Icon::Record, INK.gamma_multiply(breath), 1.0);
                        ui.label(RichText::new(what).color(MUTED));
                    });
                    ui.ctx().request_repaint();
                }
                if !draft.steps.is_empty() && !snap {
                    // The steps as they will play, for as long as the pointer is on them.
                    ui.add_space(10.0);
                    let (rect, strip) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
                    strip.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, tr!("Preview")));
                    ui.painter().rect_filled(rect, 10.0, WELL);
                    let again = draft.mode != Mode::Press;
                    paint_steps(ui, rect.shrink2(vec2(12.0, 8.0)), &draft.steps, hover_time(ui, strip.id, strip.hovered()), 1.0, again);
                }
            });
            ui.advance_cursor_after_rect(setup.min_rect().union(steps.min_rect()));
        });

        if cancel_point {
            self.pointing = None;
        }
        if bind {
            self.binding = Some(Target::Draft);
            self.engine.capture();
        }
        if bind_switch {
            self.binding = Some(Target::Switch);
            self.engine.capture();
        }
        if let Some(at) = image {
            self.pick_image(ui.ctx(), at);
        }
        if let Some(at) = point {
            self.point(ui.ctx(), at);
        }
        if record {
            self.engine.record();
            self.recorded = Some(0);
        }
        if stop && let Recording::Done(events) = self.engine.recording(true) {
            self.take_recording(ui.ctx(), &events);
        }
        let Some(made) = made else { return };
        let ctx = ui.ctx();
        if matches!(made, Made::Publish | Made::Change) && self.saved.login.is_none() {
            return self.log_in(ctx);
        }
        let draft = self.draft().clone();
        if let Some(why) = draft_problem(&draft, &self.binds, made != Made::Change) {
            return self.say(ctx, why, true);
        }
        // It stays open until the API takes it, so a refusal can be put right.
        if made == Made::Change
            && let (Some(id), Some(login)) = (draft.id, &self.saved.login)
        {
            let (token, m) = (login.token.clone(), Macro { trigger: String::new(), switch: String::new(), ..draft });
            self.say(ctx, tr!("Saving {name} to Discovery...", name = m.name), false);
            return self.call(ctx, move || Reply::Changed(api::change(&token, id, &m)));
        }
        if made == Made::Keep
            && let Some((i, _)) = self.editing.take()
            && i < self.saved.macros.len()
        {
            self.saved.macros[i] = draft;
            let said = tr!("Saved the changes to {name}.", name = self.saved.macros[i].name);
            let off = one_per_key(&mut self.saved.macros, i);
            self.say(ctx, off.map_or(said.clone(), |off| format!("{said} {off}")), false);
            self.sync();
            return self.open(ctx, Page::Library);
        }
        let author = self.saved.login.as_ref().map(|login| login.name.clone()).unwrap_or_default();
        let m = Macro { author, enabled: true, verified: false, avatar: String::new(), ..draft };
        match made {
            Made::Keep => {
                let said = if m.trigger.is_empty() {
                    tr!("Added {name}. It is on.", name = m.name)
                } else {
                    tr!("Added {name}. It is on, and fires on {trigger}.", name = m.name, trigger = m.trigger)
                };
                self.saved.macros.push(m);
                let last = self.saved.macros.len() - 1;
                let off = one_per_key(&mut self.saved.macros, last);
                self.say(ctx, off.map_or(said.clone(), |off| format!("{said} {off}")), false);
                self.sync();
            }
            Made::Share => self.share(ctx, &m),
            Made::Publish => self.publish(ctx, &m),
            Made::Change => {}
        }
    }

    fn market(&mut self, ui: &mut Ui) {
        let now = ui.input(|i| i.time);
        head(ui, tr!("Discovery"), "", 600.0, |ui| {
            let field = egui::TextEdit::singleline(&mut self.search).hint_text(tr!("Search macros")).desired_width(200.0);
            let field = ui.add(field.margin(Margin { left: 34, right: 10, top: 8, bottom: 8 }));
            // The field's own rectangle is where its text goes; the icon sits in the margin to its left.
            paint_icon(ui, field.rect.left_center() - vec2(17.0, 0.0), Icon::Search, MUTED, 1.0);
            let chosen = Sort::all().iter().find(|(sort, _)| *sort == self.sort).map_or("", |(_, name)| name);
            // As tall as the search field beside it.
            ui.spacing_mut().button_padding = vec2(12.0, 8.0);
            ui.spacing_mut().interact_size.y = 34.0;
            let pick = egui::ComboBox::from_id_salt("sort").width(150.0).selected_text(chosen).show_ui(ui, |ui| {
                for (sort, name) in Sort::all() {
                    ui.selectable_value(&mut self.sort, sort, name);
                }
            });
            pick.response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, tr!("Sort by: {chosen}", chosen)));
        });
        ui.horizontal_wrapped(|ui| {
            for filter in [None, Some(Mode::Press), Some(Mode::Hold), Some(Mode::Toggle), Some(Mode::Snap), Some(Mode::Loop)] {
                if chip(ui, filter.map(mode_icon), filter.map_or(tr!("All"), Mode::name), self.filter == filter).clicked() {
                    self.filter = filter;
                }
            }
            if self.fetching {
                if !calm() {
                    ui.spinner();
                }
                ui.label(RichText::new(tr!("Loading Discovery")).color(MUTED));
            }
        });
        ui.add_space(8.0);

        let wanted = self.search.trim().to_lowercase();
        let fits = |m: &&Macro| {
            let said = [&m.name, &m.author, &m.description].iter().any(|text| text.to_lowercase().contains(&wanted));
            self.filter.is_none_or(|mode| m.mode == mode) && said
        };
        let mut found: Vec<&Macro> = self.directory.iter().filter(fits).collect();
        // Each keeps the list's own order among equals; the macros that ship with Lore have no count or date.
        match self.sort {
            Sort::Featured => {}
            Sort::Downloads => found.sort_by_key(|m| std::cmp::Reverse(m.downloads)),
            Sort::Newest => found.sort_by_key(|m| std::cmp::Reverse(m.updated)),
            Sort::Name => found.sort_by_key(|m| m.name.to_lowercase()),
        }
        if found.is_empty() {
            ui.add_space(28.0);
            let mut clear = false;
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(tr!("Nothing matches")).size(19.0));
                ui.label(RichText::new(tr!("No macro here fits that search and filter.")).color(MUTED));
                ui.add_space(6.0);
                clear = button(ui, None, tr!("Show them all"), Kind::Plain).clicked();
            });
            if clear {
                self.search.clear();
                self.filter = None;
            }
            return;
        }

        const GAP: f32 = 14.0;
        let (mut add, mut open) = (None, None);
        // Let the first row lift and cast its glow into the gap below the filters.
        ui.visuals_mut().clip_rect_margin = 11.0;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let width = ui.available_width();
            let columns = ((width + GAP) / (310.0 + GAP)).floor().max(1.0) as usize;
            let tile_size = vec2((width - GAP * (columns - 1) as f32) / columns as f32, 76.0);
            let (_, area) = ui.allocate_space(vec2(width, found.len().div_ceil(columns) as f32 * (tile_size.y + GAP) - GAP));
            for (n, m) in found.iter().enumerate() {
                let key = Id::new(("tile", &m.name, &m.author));
                // A tile travels to its place: when the search or the window changes, the grid rearranges itself.
                let home = vec2((n % columns) as f32 * (tile_size.x + GAP), (n / columns) as f32 * (tile_size.y + GAP));
                let at = vec2(slide(ui.ctx(), key.with("x"), home.x, home.x), slide(ui.ctx(), key.with("y"), home.y, home.y));
                let added = self.saved.macros.iter().any(|mine| mine.name == m.name && mine.author == m.author);
                let face = self.faces.of(ui.ctx(), &self.reply, &m.author, &m.avatar);
                let (added_now, opened) =
                    with_trail(ui, (at - home) * 0.25, |ui| tile(ui, Rect::from_min_size(area.min + at, tile_size), key, m, added, face));
                if added_now {
                    add = Some((*m).clone());
                }
                if opened {
                    open = Some((*m).clone());
                }
            }
        });
        if let Some(m) = open {
            self.detail = Some((m, now));
        }
        if let Some((m, since)) = self.detail.clone()
            && self.overlay(ui.ctx(), &m, since)
        {
            add = Some(m);
        }
        if let Some(m) = add {
            match (m.sliding_on("Slide"), self.easy_slide) {
                // Without Easy Slide, crouching does not slide: only the slide key will do.
                (Some(slid), Some(false)) => self.add(ui.ctx(), slid),
                // With it, either key slides, so the player picks. A code that does not say is asked too.
                (Some(_), _) => self.asking = Some((m, now)),
                (None, _) => self.add(ui.ctx(), m),
            }
        }
        if let Some((m, since)) = self.asking.clone()
            && let Some(picked) = self.slide_question(ui.ctx(), &m, since)
        {
            self.asking = None;
            if let Some(action) = picked {
                self.add(ui.ctx(), m.sliding_on(action).unwrap_or(m));
            }
        }
    }

    /// Puts a Discovery macro in the library. It comes without a key to start it: the player is asked for one
    /// straight away, and it stays off until they press it. Escape leaves it in the library to pick one later.
    fn add(&mut self, ctx: &egui::Context, m: Macro) {
        if let Some(id) = m.id {
            self.call(ctx, move || Reply::Downloaded(id, api::downloaded(id)));
        }
        // Its author's picture stays with it; what Discovery counts and lists does not.
        let avatar = m.avatar.clone();
        // Snap tap has no key to ask for, so it is on from the start.
        let snap = m.mode == Mode::Snap;
        self.saved.macros.push(Macro { enabled: snap, trigger: String::new(), avatar, ..m.unlisted() });
        if snap {
            self.say(ctx, tr!("Added {name}. It is on.", name = m.name), false);
        } else {
            self.binding = Some(Target::Row(self.saved.macros.len() - 1));
            self.engine.capture();
        }
        self.sync();
    }

    /// Asks which key a macro that slides should slide on, as Easy Slide lets the crouch key slide too. Returns
    /// None while it is still asking, then the bind picked, or None inside when the player backs out.
    fn slide_question(&mut self, ctx: &egui::Context, m: &Macro, since: f64) -> Option<Option<&'static str>> {
        let now = ctx.input(|i| i.time);
        let shown = if calm() { 1.0 } else { ease_out(((now - since) / 0.22) as f32) };
        let id = Id::new("slide question");
        let rise = 42.0 * (1.0 - shown);
        let area = egui::Modal::default_area(id).anchor(Align2::CENTER_CENTER, vec2(self.sidebar_offset(), rise));
        let frame = Frame::new().fill(CARD).stroke(Stroke::new(1.0_f32, LINE)).corner_radius(16).inner_margin(Margin::same(24));
        let backdrop = Color32::from_black_alpha((170.0 * shown) as u8);
        let mut picked = None;
        let body = |ui: &mut Ui| {
            ui.multiply_opacity(shown);
            ui.set_width(460.0);
            if shown < 1.0 {
                ui.ctx().request_repaint();
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr!("Which key should {name} slide on?", name = m.name)).size(20.0).color(INK));
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    let (spot, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                    if icon_button_at(ui, spot, Id::new("close slide question"), Icon::Close, tr!("Close")).clicked() {
                        picked = Some(None);
                    }
                });
            });
            ui.add_space(8.0);
            let why = match self.easy_slide {
                Some(true) => tr!("Easy Slide is on in your Rivals settings, so your crouch key slides as well as your slide key."),
                _ => tr!(
                    "Your settings code does not say whether Easy Slide is on. With it on, your crouch key slides too; with it off, only your slide key does."
                ),
            };
            ui.label(RichText::new(why).color(MUTED));
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                for (n, action) in ["Crouch", "Slide"].into_iter().enumerate() {
                    let bind = settings::find(&self.binds, action);
                    let key = match bind {
                        Some(Bind { input: Some(input), .. }) => input.name().to_owned(),
                        Some(bind) if bind.key != "nil" => tr!("{key}, which Lore cannot press yet", key = bind.key),
                        _ => tr!("not set").to_owned(),
                    };
                    let kind = if n == 0 { Kind::Primary } else { Kind::Plain };
                    if button(ui, None, &tr!("{action} key: {key}", action, key), kind).clicked() {
                        picked = Some(Some(action));
                    }
                }
            });
        };
        let modal = egui::Modal::new(id).area(area).frame(frame).backdrop_color(backdrop);
        let response = modal.show(ctx, |ui| with_trail(ui, vec2(0.0, rise * 0.35), body));
        if response.should_close() && picked.is_none() {
            picked = Some(None);
        }
        picked
    }

    /// One Discovery macro, larger, over the page: all there is to know about it, with its steps playing over
    /// and over. Returns whether it is to be added; a click outside it, Escape or Close puts it away.
    fn overlay(&mut self, ctx: &egui::Context, m: &Macro, since: f64) -> bool {
        let now = ctx.input(|i| i.time);
        let shown = if calm() { 1.0 } else { ease_out(((now - since) / 0.22) as f32) };
        let added = self.saved.macros.iter().any(|mine| mine.name == m.name && mine.author == m.author);
        let face = self.faces.of(ctx, &self.reply, &m.author, &m.avatar);
        // The player's own, by their Discord ID: names aren't unique.
        let own = m.id.is_some() && self.saved.login.as_ref().is_some_and(|login| !login.id.is_empty() && login.id == m.author_id);
        // An admin can change or take down anyone's; the API checks it again.
        let admin = m.id.is_some() && self.saved.login.as_ref().is_some_and(|login| login.admin);
        let (mut remove, mut change) = (false, false);
        let id = Id::new("detail");
        // It rises into place as it fades in.
        let rise = 42.0 * (1.0 - shown);
        let area = egui::Modal::default_area(id).anchor(Align2::CENTER_CENTER, vec2(self.sidebar_offset(), rise));
        let frame = Frame::new().fill(CARD).stroke(Stroke::new(1.0_f32, LINE)).corner_radius(16).inner_margin(Margin::same(24));
        let backdrop = Color32::from_black_alpha((170.0 * shown) as u8);
        let (mut add, mut close) = (false, false);
        let real = m.resolved(&self.binds);
        let body = |ui: &mut Ui| {
            ui.multiply_opacity(shown);
            ui.set_width(540.0);
            ui.horizontal(|ui| {
                let (badge, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
                ui.painter().rect_filled(badge, 12.0, RAISED);
                paint_icon(ui, badge.center(), mode_icon(m.mode), INK, 1.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(&m.name).size(22.0).color(INK));
                    ui.horizontal(|ui| {
                        let (spot, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                        paint_face(ui, spot.center(), 20.0, face);
                        ui.label(RichText::new(&m.author).color(MUTED));
                        if m.verified {
                            let (tick, about) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                            paint_tick(ui, tick.center());
                            about.on_hover_text(tr!("A verified author"));
                        }
                    });
                });
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    let (spot, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                    close = icon_button_at(ui, spot, Id::new("close detail"), Icon::Close, tr!("Close")).clicked();
                });
            });
            ui.add_space(12.0);
            if !m.description.is_empty() {
                ui.label(RichText::new(&m.description).color(MUTED));
                ui.add_space(14.0);
            }
            // The steps, over and over, with the player's keys in where they are known.
            let steps = real.as_ref().map_or_else(|_| m.steps.clone(), |real| real.steps.clone());
            let (well, strip) = ui.allocate_exact_size(vec2(ui.available_width(), 68.0), Sense::hover());
            let said: Vec<String> = steps.iter().map(Step::says).collect();
            strip.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, tr!("Sequence: {said}", said = said.join(", "))));
            ui.painter().rect_filled(well, 12.0, WELL);
            paint_steps(ui, well.shrink2(vec2(18.0, 16.0)), &steps, (!calm()).then_some((now - since) as f32), 1.0, m.mode != Mode::Press);
            ui.ctx().request_repaint();
            ui.add_space(16.0);
            egui::Grid::new("detail facts").num_columns(2).spacing([22.0, 10.0]).show(ui, |ui| {
                fact(ui, tr!("Runs"));
                ui.label(m.mode.name());
                ui.end_row();
                if m.id.is_some() {
                    fact(ui, tr!("Downloads"));
                    ui.label(m.downloads.to_string());
                    ui.end_row();
                }
                // Each key bind it uses, and the key it is on for this player.
                let mut actions: Vec<&str> = Vec::new();
                for step in &m.steps {
                    if let Step::Tap(k) | Step::Down(k) | Step::Up(k) = step
                        && let Some(action) = k.strip_prefix('@')
                        && !actions.contains(&action)
                    {
                        actions.push(action);
                    }
                }
                for (n, action) in actions.iter().enumerate() {
                    fact(ui, if n == 0 { tr!("Your keys") } else { "" });
                    let key = settings::find(&self.binds, action).and_then(|b| b.input);
                    ui.label(key.map_or_else(|| tr!("{action}: not in your settings", action), |input| format!("{action}: {}", input.name())));
                    ui.end_row();
                }
            });
            if let Err(why) = &real {
                ui.add_space(10.0);
                note(ui, Icon::Warning, &tr!("Cannot run yet. {why}.", why = why.strip_prefix(&format!("{}: ", m.name)).unwrap_or(why)), INK);
            }
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                if added {
                    note(ui, Icon::Check, tr!("In your macros"), MUTED);
                } else {
                    add = button(ui, Some(Icon::Plus), tr!("Add to my macros"), Kind::Primary).clicked();
                }
                // Its author, or an admin, can change it or take it down. The first press of Remove asks, a second
                // one within a few seconds does it.
                if own || admin {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let asked = self.removing.is_some_and(|at| now - at < 4.0);
                        let label = if asked { tr!("Press again to take it down") } else { tr!("Remove from Discovery") };
                        if button(ui, Some(Icon::Close), label, Kind::Plain).clicked() {
                            remove = asked;
                            self.removing = (!asked).then_some(now);
                        }
                        change = button(ui, Some(Icon::Edit), tr!("Edit"), Kind::Plain).clicked();
                        if asked {
                            ui.ctx().request_repaint();
                        }
                    });
                }
            });
        };
        let modal = egui::Modal::new(id).area(area).frame(frame).backdrop_color(backdrop);
        let response = modal.show(ctx, |ui| with_trail(ui, vec2(0.0, rise * 0.35), body));
        if remove && let (Some(id), Some(login)) = (m.id, &self.saved.login) {
            let (token, name) = (login.token.clone(), m.name.clone());
            self.say(ctx, tr!("Taking {name} out of Discovery...", name), false);
            self.call(ctx, move || {
                let removed = api::remove(&token, id);
                Reply::Removed(id, name, removed)
            });
        }
        if change {
            self.editing = None;
            if self.binding.take_if(|target| matches!(target, Target::Draft | Target::Switch)).is_some() {
                self.engine.end_capture();
            }
            self.listing = Some(m.clone());
            self.open(ctx, Page::Maker);
        }
        if close || add || remove || change || response.should_close() {
            self.detail = None;
            self.removing = None;
        }
        add
    }

    fn preferences(&mut self, ui: &mut Ui) {
        let (mut log_in, mut log_out, mut language) = (false, false, None);
        ui.scope(|ui| {
            // One card with a row for each thing there is to set, and a line between each two.
            const ROW: f32 = 52.0;
            /// Row `n` of the card: its name over what it does, clear of the `room` its control takes at the right.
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
            let switch = |rect: Rect| Rect::from_min_size(pos2(rect.right() - 56.0, rect.center().y - 11.0), vec2(38.0, 22.0));
            let rows = 5 + usize::from(tray::AVAILABLE);
            let (card, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW * rows as f32), Sense::hover());
            ui.painter().rect(card, 14.0, CARD, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
            let rect = line(ui, card, 0, tr!("Appearance"), "", 240.0);
            let spot = rect.shrink2(vec2(18.0, 0.0));
            ui.scope_builder(UiBuilder::new().max_rect(spot).layout(Layout::right_to_left(Align::Center)), |ui| {
                for (look, label) in [(Appearance::Modern, tr!("Modern")), (Appearance::Simple, tr!("Simple"))] {
                    if chip(ui, None, label, self.saved.appearance == look).clicked() {
                        self.saved.appearance = look;
                        ui.ctx().request_repaint();
                    }
                }
            });
            let (title, about) = match (&self.saved.login, &self.logging_in) {
                (Some(login), _) => (tr!("Logged in as {name}", name = login.name), tr!("Your name on the macros you publish.")),
                (None, Some(_)) => (tr!("Logging in").into(), tr!("Finish in your browser.")),
                (None, None) => (tr!("Not logged in").into(), tr!("Only needed to publish macros.")),
            };
            let rect = line(ui, card, 1, &title, about, 200.0);
            let spot = Rect::from_min_max(pos2(rect.right() - 260.0, rect.top()), pos2(rect.right() - 18.0, rect.bottom()));
            ui.scope_builder(UiBuilder::new().max_rect(spot).layout(Layout::right_to_left(Align::Center)), |ui| {
                match (&self.saved.login, &self.logging_in) {
                    (Some(_), _) => log_out = button(ui, None, tr!("Log out"), Kind::Plain).clicked(),
                    (None, Some(_)) => log_in = button(ui, None, tr!("Cancel"), Kind::Plain).clicked(),
                    (None, None) => log_in = button(ui, None, tr!("Log in with Discord"), Kind::Primary).clicked(),
                }
            });
            let rect = line(ui, card, 2, tr!("Discord status"), tr!("Shows Lore on your Discord profile, with how many macros are on."), 76.0);
            if toggle_at(ui, switch(rect), Id::new("discord"), &mut self.saved.discord, tr!("Discord status")).changed() {
                self.sync();
            }
            let rect = line(ui, card, 3, tr!("Roblox Chat detection"), tr!("Pauses every macro while you type in chat."), 76.0);
            if toggle_at(ui, switch(rect), Id::new("chat"), &mut self.saved.chat, tr!("Roblox Chat detection")).changed() {
                self.sync();
            }
            if tray::AVAILABLE {
                let rect = line(ui, card, 4, tr!("Close to system tray"), tr!("Keeps your macros on after the window is closed."), 76.0);
                toggle_at(ui, switch(rect), Id::new("tray"), &mut self.saved.tray, tr!("Close to system tray"));
            }
            let rect = line(ui, card, rows - 1, tr!("Language"), tr!("Lore starts in your system's language."), 230.0);
            let spot = Rect::from_min_max(pos2(rect.right() - 230.0, rect.top()), pos2(rect.right() - 18.0, rect.bottom()));
            ui.scope_builder(UiBuilder::new().max_rect(spot).layout(Layout::right_to_left(Align::Center)), |ui| {
                let now = lang::now();
                let pick = egui::ComboBox::from_id_salt("language").width(180.0).selected_text(now.name).show_ui(ui, |ui| {
                    for one in lang::LANGS {
                        // One written in letters only its own font has goes by its English name until it is picked.
                        let name = if one.fonts.is_empty() || one.code == now.code { one.name } else { one.english };
                        if ui.selectable_label(one.code == now.code, name).clicked() {
                            language = Some(one);
                        }
                    }
                });
                pick.response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, tr!("Language: {name}", name = now.name)));
            });
        });
        if let Some(picked) = language {
            let before = lang::now().code;
            lang::set(picked.code);
            if fonts(ui.ctx()) {
                self.saved.language = picked.code.into();
                // The status on Discord is in words too.
                self.sync();
            } else {
                lang::set(before);
                fonts(ui.ctx());
                self.say(ui.ctx(), tr!("This computer has no font that can draw {language}.", language = picked.english), true);
            }
        }
        if log_in {
            self.log_in(ui.ctx());
        }
        if log_out {
            self.log_out(ui.ctx());
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        let about = tr!("Paste the settings code you copy out of Rivals. Lore reads your key binds from it, so a macro presses your keys.");
        let was = self.ready();
        head(ui, tr!("Settings"), if was { "" } else { about }, 600.0, |ui| {
            // The one thing to do here until it is done; after that, a way to swap the code for a newer one.
            if button(ui, Some(Icon::Paste), tr!("Paste your code"), if was { Kind::Plain } else { Kind::Primary }).clicked() {
                // The clipboard comes back as a paste event, which replaces the code unless the box below has the caret.
                ui.memory_mut(|memory| memory.surrender_focus(code_id()));
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            }
            // A code that has been read is kept out of sight, as it is long and nobody else's to see.
            if was && button(ui, Some(Icon::Edit), if self.code_open { tr!("Hide code") } else { tr!("Edit code") }, Kind::Quiet).clicked() {
                self.code_open = !self.code_open;
            }
            ui.label(RichText::new(concat!("Lore ", env!("CARGO_PKG_VERSION"))).small().color(MUTED));
        });
        egui::ScrollArea::vertical().id_salt("settings fields").auto_shrink(false).show(ui, |ui| self.settings_fields(ui, was));
    }

    fn settings_fields(&mut self, ui: &mut Ui, was: bool) {
        if !was || self.code_open {
            let code = egui::ScrollArea::vertical().id_salt("code").max_height(96.0).show(ui, |ui| {
                let edit = egui::TextEdit::multiline(&mut self.saved.settings).id(code_id()).font(egui::TextStyle::Monospace);
                // A code is a few thousand characters; this is room for a far longer one.
                let edit = edit.desired_rows(4).desired_width(f32::INFINITY).char_limit(200_000);
                ui.add(edit.hint_text(tr!("Paste your settings code here")).margin(Margin::same(12)))
            });
            if code.inner.changed() {
                self.read_settings();
                self.sync();
                if !was && self.ready() {
                    self.say(ui.ctx(), tr!("Key binds read. You can add macros now."), false);
                }
            }
            ui.add_space(2.0);
        }
        match &self.read {
            Err(why) => note(ui, Icon::Warning, why, INK),
            Ok(_) if self.saved.settings.trim().is_empty() => {
                note(ui, Icon::Lock, tr!("Lore needs this before it can add or run a macro. Your settings stay on this computer."), MUTED);
            }
            Ok(count) if self.binds.is_empty() => {
                note(ui, Icon::Warning, &tr!("Read {count} settings, but none is a keyboard bind. Lore stays locked until it has some.", count), INK);
            }
            Ok(_) => note(ui, Icon::Check, &tr!("{binds} key binds read.", binds = self.binds.len()), MUTED),
        }
        ui.add_space(8.0);
        self.preferences(ui);
        if self.binds.is_empty() {
            return;
        }
        ui.add_space(12.0);
        ui.scope(|ui| {
            let width = ui.available_width();
            let columns = (width / 250.0).floor().max(1.0) as usize;
            let rows = self.binds.len().div_ceil(columns);
            let (_, area) = ui.allocate_space(vec2(width, rows as f32 * 40.0 + 12.0));
            ui.painter().rect(area, 14.0, CARD, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
            for (n, bind) in self.binds.iter().enumerate() {
                // Down each column in turn, so the list keeps the order the game gives it.
                let cell = Rect::from_min_size(
                    area.min + vec2((n / rows) as f32 * width / columns as f32, (n % rows) as f32 * 40.0 + 6.0),
                    vec2(width / columns as f32, 40.0),
                );
                let cell = cell.shrink2(vec2(18.0, 0.0));
                let key = bind.input.map_or(bind.key.as_str(), |input| input.name());
                let all = ui.interact(cell, Id::new(("bind", n)), Sense::hover());
                all.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, format!("{}: {key}", bind.action)));
                let left = if bind.input.is_some() {
                    let cap = Rect::from_min_size(pos2(cell.right() - key_width(ui, key), cell.center().y - 13.0), vec2(key_width(ui, key), 26.0));
                    key_at(ui, cap, key);
                    cap.left()
                } else {
                    // Nothing on it, or a key Lore has no way to press.
                    all.on_hover_text(if key == "nil" { tr!("No key is set for this in Rivals") } else { tr!("Lore cannot press this key") });
                    let text = if key == "nil" { tr!("Not set") } else { key };
                    let left = ui.painter().text(cell.right_center(), Align2::RIGHT_CENTER, text, FontId::proportional(13.0), MUTED).left();
                    if key == "nil" {
                        left
                    } else {
                        paint_icon(ui, pos2(left - 13.0, cell.center().y), Icon::Warning, INK, 1.0);
                        left - 20.0
                    }
                };
                let words = ui.painter().with_clip_rect(cell.with_max_x(left - 10.0).intersect(ui.clip_rect()));
                words.text(cell.left_center(), Align2::LEFT_CENTER, &bind.action, FontId::proportional(14.5), INK);
            }
        });
    }

    /// Shown on a first launch and after every update, once the intro is over, until its button is pressed: Lore
    /// is free, so anyone who was charged for it was scammed. A black screen with the mark and the author's words
    /// in red; Escape and clicks outside do not close it, and the button comes after a short wait.
    fn not_for_sale(&mut self, ctx: &egui::Context, t: f32) {
        if self.saved.seen == VERSION || self.intro {
            return;
        }
        let now = ctx.input(|i| i.time);
        let left = (NOTICE_WAIT - (now - *self.notice_from.get_or_insert(now))).max(0.0);
        let shown = if left > 0.0 || calm() { f32::from(left <= 0.0) } else { glide(ctx, Id::new("notice button"), 0.0, 1.0) };
        if left > 0.0 {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let mut close = false;
        egui::Modal::new(Id::new("not for sale"))
            .backdrop_color(Color32::BLACK)
            .frame(Frame::new().fill(Color32::BLACK).inner_margin(Margin::same(36)))
            .show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 100.0).clamp(320.0, 900.0));
                ui.vertical_centered(|ui| {
                    let (mark, _) = ui.allocate_exact_size(Vec2::splat(128.0), Sense::hover());
                    paint_mark(ui.painter(), mark, t, 1.0, None);
                    ui.add_space(26.0);
                    for (text, size) in not_for_sale_words() {
                        ui.add(egui::Label::new(RichText::new(text).size(size).color(WARNING)).wrap());
                        ui.add_space(26.0);
                    }
                    // The seconds left, then the button in their place, rising a little as it fades in; the row
                    // keeps its height so nothing above it moves.
                    ui.scope(|ui| {
                        ui.set_min_height(40.0);
                        if left > 0.0 {
                            ui.label(RichText::new((left.ceil() as u32).to_string()).size(24.0).color(MUTED));
                        } else {
                            ui.add_space((1.0 - shown) * 10.0);
                            ui.set_opacity(shown);
                            close = button(ui, None, tr!("Continue"), Kind::Primary).clicked();
                        }
                    });
                });
            });
        if close {
            self.saved.seen = VERSION.into();
        }
    }

    fn sidebar_offset(&self) -> f32 {
        if self.saved.appearance == Appearance::Simple { SIDEBAR_WIDTH / 2.0 } else { 0.0 }
    }

    fn toast(&self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let waiting = match self.binding {
            Some(Target::Row(i)) => self.saved.macros.get(i).map(|m| tr!("Press the key or mouse button for {name}.", name = m.name)),
            Some(Target::Draft) => Some(tr!("Press the key or mouse button for the new macro.").to_owned()),
            Some(Target::Switch) => Some(tr!("Press the key or mouse button for switching the macro on and off.").to_owned()),
            Some(Target::Grind(role)) => Some(format!("Press the key or mouse button for the grind's {} key.", role.name().to_lowercase())),
            None => None,
        };
        let waiting = waiting.map(|which| (format!("{which} {}", tr!("For left or right click, hold it down. Esc cancels.")), false, 1.0));
        let said = self.notice.as_ref().map(|(what, bad, since)| {
            let age = now - since;
            (what.clone(), *bad, (age / 0.18).min((NOTICE - age) / 0.3).clamp(0.0, 1.0) as f32)
        });
        let Some((what, bad, shown)) = waiting.or(said) else { return };
        let rise = if calm() { 0.0 } else { 12.0 * (1.0 - ease_out(shown)) };
        let dock = if self.saved.appearance == Appearance::Modern { DOCK_HEIGHT } else { 0.0 };
        let area = egui::Area::new("toast".into())
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_BOTTOM, vec2(self.sidebar_offset(), rise - dock - 16.0));
        area.interactable(false).show(ctx, |ui| {
            ui.set_opacity(shown);
            // Something that went wrong is told apart by its outline and its icon, not by a colour.
            let edge = if bad { INK } else { LINE };
            Frame::new().fill(RAISED).stroke(Stroke::new(1.0_f32, edge)).corner_radius(10).inner_margin(Margin::symmetric(14, 9)).show(ui, |ui| {
                ui.set_max_width((ctx.screen_rect().width() - 2.0 * self.sidebar_offset() - 80.0).min(560.0));
                note(ui, if bad { Icon::Warning } else { Icon::Check }, &what, INK);
            });
        });
        ctx.request_repaint();
    }

    /// Keep the page hidden just long enough for Lore's mark to come together. Navigation remains interactive.
    fn page_intro(&mut self, ctx: &egui::Context, now: f64) -> Option<(f32, &'static str)> {
        let into = (now - self.opening_since?).max(0.0) as f32;
        if into < PAGE_INTRO
            && !calm()
            && self.ready()
            && !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            && let Some(label) = self.page.loading_label()
        {
            ctx.request_repaint();
            return Some((into, label));
        }
        self.opening_since = None;
        if let Some(slide) = &mut self.page_slide {
            slide.since = now;
        }
        None
    }

    /// The Lore mark and name, then a fade into the app. A click or a key skips it.
    fn intro(&mut self, ctx: &egui::Context, t: f32) {
        let end = if calm() { 1.2 } else { INTRO } + INTRO_FADE;
        let screen = ctx.screen_rect();
        let skipped = egui::Area::new("intro".into()).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            let alpha = ((end - t) / INTRO_FADE).clamp(0.0, 1.0);
            ui.painter().rect_filled(screen, 0.0, GROUND.gamma_multiply(alpha));
            self.intro_style.paint(ui.painter(), screen, t, alpha * (t / MOVE.0).min(1.0), None);
            ui.allocate_rect(screen, Sense::click()).clicked()
        });
        let skipped = skipped.inner || ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. })));
        self.intro = !skipped && t < end;
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let (t, now) = (self.started.elapsed().as_secs_f32(), ctx.input(|i| i.time));
        // Closed with "Close to system tray" on: the window goes to the tray and the macros stay on. Quit from
        // the tray icon's menu is a close like any other, and so is one that comes while Lore is in the tray
        // (the system shutting down, say).
        // First, before anything this frame hands the engine its macros again.
        self.take_switched(ctx);
        let to_tray = self.saved.tray && self.shot.is_none() && !tray::quitting() && !tray::hidden();
        if to_tray && ctx.input(|i| i.viewport().close_requested()) && tray::hide() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // Nothing is saved while the window is hidden, so it is saved now.
            if let Some(storage) = frame.storage_mut() {
                eframe::App::save(self, storage);
                storage.flush();
            }
        }
        // In the tray nothing is drawn and nothing asks for another frame, so Lore rests until it is brought back,
        // which asks for one.
        if tray::hidden() {
            if ctx.input(|i| i.viewport().close_requested()) {
                tray::leave();
            }
            return;
        }
        self.take_capture(ctx);
        // The grind's start and stop keys are left alone while a key is being picked, or for a picture.
        self.grinder.pause_keys(self.binding.is_some() || self.shot.is_some());
        self.take_replies(ctx);
        match self.engine.recording(false) {
            Recording::On(count) => self.recorded = Some(count),
            Recording::Done(events) => self.take_recording(ctx, &events),
            Recording::Off => self.recorded = None,
        }
        self.notice.take_if(|(_, _, since)| now - *since > NOTICE);
        if let Some((i, _)) = self.leaving.take_if(|(_, since)| now - *since > LEAVE) {
            self.saved.macros.remove(i);
            // The one open in the maker keeps its place in the library, or stops being edited if it went.
            match &mut self.editing {
                Some((at, _)) if *at == i => self.editing = None,
                Some((at, _)) if *at > i => *at -= 1,
                _ => {}
            }
            self.sync();
        }
        for file in self.opened.try_iter().collect::<Vec<_>>() {
            // Lore was started again, perhaps to open a file: this window comes forward and takes the file.
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            if let Some(file) = file {
                self.import_file(ctx, &file);
            }
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|file| file.path.clone()).collect());
        for file in dropped {
            self.import_file(ctx, &file);
        }
        let pasted = ctx.input(|i| i.events.iter().find_map(|e| if let egui::Event::Paste(text) = e { Some(text.clone()) } else { None }));
        if let Some(text) = pasted.filter(|_| !self.intro) {
            match self.page {
                // With no text box on the page, a paste can only mean a macro.
                Page::Library => self.import(ctx, &text),
                // With the caret in the code box the paste goes in at the caret, as typing would.
                Page::Settings if !ctx.memory(|memory| memory.has_focus(code_id())) => self.paste_code(ctx, text),
                _ => {}
            }
        }

        let status = self.client_status.lock().unwrap().clone();
        let modern = self.saved.appearance == Appearance::Modern;
        let background = ctx.layer_painter(egui::LayerId::background());
        background.rect_filled(ctx.screen_rect(), 0.0, if modern { GROUND } else { SIMPLE_GROUND });
        if self.opening_since.is_none() {
            let dt = if calm() { 0.0 } else { ctx.input(|i| i.unstable_dt) };
            background.add(monogram(ctx, ctx.screen_rect(), self.drift.advance(dt)));
        }
        if modern {
            egui::TopBottomPanel::top("masthead")
                .exact_height(60.0)
                .frame(Frame::new().fill(CHROME).stroke(Stroke::new(1.0_f32, LINE)).inner_margin(Margin::symmetric(25, 8)))
                .show(ctx, |ui| self.masthead(ui, t, status.macros_disabled));
            egui::TopBottomPanel::bottom("dock")
                .exact_height(DOCK_HEIGHT)
                .show_separator_line(false)
                .frame(Frame::new().inner_margin(Margin::symmetric(20, 0)))
                .show(ctx, |ui| self.dock(ui));
        } else {
            egui::SidePanel::left("simple sidebar")
                .exact_width(SIDEBAR_WIDTH)
                .resizable(false)
                .frame(Frame::new().fill(SIMPLE_SIDEBAR).stroke(Stroke::new(1.0_f32, LINE)).inner_margin(Margin::symmetric(13, 14)))
                .show(ctx, |ui| self.sidebar(ui, t, status.macros_disabled));
        }
        let margin = if modern { Margin::symmetric(26, 14) } else { Margin::symmetric(22, 18) };
        egui::CentralPanel::default().frame(Frame::new().inner_margin(margin)).show(ctx, |ui| {
            let rect = workspace(ui.available_rect_before_wrap());
            let loader = self.page_intro(ctx, now);
            let (offset, trail, shown) =
                self.page_slide.filter(|_| !calm() && loader.is_none()).map_or((Vec2::ZERO, Vec2::ZERO, 1.0), |slide| slide.sample(now, rect.size()));
            if shown < 1.0 {
                ctx.request_repaint();
            } else if loader.is_none() {
                self.page_slide = None;
            }
            // Move layout and hit regions together. The navigation and monogram stay on their own layers.
            ui.scope_builder(UiBuilder::new().max_rect(rect.translate(offset)), |ui| {
                ui.shrink_clip_rect(rect.expand(8.0));
                ui.multiply_opacity(shown);
                with_trail(ui, trail, |ui| {
                    self.client_banner(ui, &status);
                    if let Some((into, loading)) = loader {
                        let (room, response) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
                        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, loading));
                        let alpha = (into / MOVE.0).min((PAGE_INTRO - into) / 0.2).clamp(0.0, 1.0);
                        self.intro_style.paint(ui.painter(), room, into, alpha, Some(loading));
                        return;
                    }
                    match self.page {
                        Page::Library if !self.ready() => self.gate(ui, tr!("Your macros")),
                        Page::Market if !self.ready() => self.gate(ui, tr!("Discovery")),
                        Page::Maker if !self.ready() => self.gate(ui, tr!("Make a macro")),
                        Page::Maker => self.maker(ui),
                        Page::Library => self.library(ui, status.macros_disabled),
                        Page::Market => self.market(ui),
                        Page::Grind => self.grind(ui),
                        Page::Settings => self.settings(ui),
                        Page::About => self.about(ui),
                    }
                });
            });
        });
        self.toast(ctx);
        if self.intro {
            self.intro(ctx, t);
        } else if self.saved.seen != VERSION {
            self.not_for_sale(ctx, t);
        } else if self.news_dialog(ctx)
            && let Some(storage) = frame.storage_mut()
        {
            eframe::App::save(self, storage);
            storage.flush();
        }

        if let Some(shot) = &mut self.shot {
            if t >= shot.seconds && !std::mem::replace(&mut shot.page, "asked".into()).eq("asked") {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
            let taken =
                ctx.input(|i| i.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }));
            if let Some(image) = taken {
                let saved = image::save_buffer(&shot.path, image.as_raw(), image.size[0] as u32, image.size[1] as u32, image::ColorType::Rgba8);
                saved.unwrap_or_else(|e| eprintln!("could not save the picture: {e}"));
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }

        if self.intro || self.shot.is_some() {
            ctx.request_repaint();
        } else if !ctx.input(|i| i.viewport().minimized.unwrap_or(false)) {
            // The mark's gradient keeps drifting for as long as the mark can be seen. Behind another window it is
            // drawn 10 times a second instead of 30: a frame was measured at about 2 ms of processor time, and
            // behind a game that time is the game's.
            ctx.request_repaint_after(Duration::from_millis(if ctx.input(|i| i.focused) { 33 } else { 100 }));
        }
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        let Some(shot) = &mut self.shot else { return };
        let Some(from) = shot.hover else { return };
        let Some((to, lets_go)) = shot.drag else { return input.events.push(egui::Event::PointerMoved(from)) };
        let into = self.started.elapsed().as_secs_f32() - (shot.seconds - 1.5);
        let at = from + (to - from) * into.clamp(0.0, 1.0);
        input.events.push(egui::Event::PointerMoved(at));
        // Going nowhere, it is a click, which has to be let go sooner to count as one.
        let down = into >= 0.0 && !(lets_go && into > if from == to { 0.2 } else { 1.15 });
        if std::mem::replace(&mut shot.held, down) != down {
            input.events.push(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: down,
                modifiers: Default::default(),
            });
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.shot.is_none() {
            eframe::set_value(storage, eframe::APP_KEY, &self.saved);
        }
    }
}

/// A name for each macro that stays the same while the list around it changes: what it is called and by whom,
/// and which copy it is when two are alike.
fn keys(macros: &[Macro]) -> Vec<Id> {
    let alike = |a: &Macro, b: &Macro| a.name == b.name && a.author == b.author;
    macros
        .iter()
        .enumerate()
        .map(|(i, m)| Id::new(("row", &m.name, &m.author, macros[..i].iter().filter(|earlier| alike(earlier, m)).count())))
        .collect()
}

/// How tall each step is in the maker's row of them.
const NODE: f32 = 112.0;

/// The line a wait sits on, across the middle of `rect`: it runs from one step to the next.
fn dotted(ui: &Ui, rect: Rect) {
    let mut x = rect.left();
    while x < rect.right() {
        ui.painter().line_segment([pos2(x, rect.center().y), pos2((x + 3.0).min(rect.right()), rect.center().y)], Stroke::new(1.5_f32, LINE));
        x += 6.0;
    }
}

/// A panel the maker's parts sit in.
fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new().fill(CARD).stroke(Stroke::new(1.0_f32, LINE)).corner_radius(14).inner_margin(Margin::same(18)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// What each kind of step is called in the maker, in the order `kind_of` numbers them.
fn kinds() -> [&'static str; 8] {
    [tr!("Tap"), tr!("Hold down"), tr!("Let go"), tr!("Wait"), tr!("Move the mouse"), tr!("Click image"), tr!("Scroll"), tr!("Point")]
}

/// The line under a step that opens its options: a few words, underlined as the one line there that can be pressed.
fn options_line(ui: &Ui, at: Rect, id: Id, words: String, named: &str) -> egui::Response {
    let how = ui.interact(at, id, Sense::click());
    how.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, named));
    let lit = glide(ui.ctx(), how.id.with("hover"), 0.0, f32::from(how.hovered() || how.has_focus()));
    let mut job = egui::text::LayoutJob::simple_singleline(words, FontId::proportional(11.5), MUTED.lerp_to_gamma(INK, lit));
    job.wrap.max_width = at.width();
    job.wrap.max_rows = 1;
    let galley = ui.painter().layout_job(job);
    let words = Rect::from_center_size(at.center(), galley.size());
    ui.painter().galley(words.min, galley, INK);
    ui.painter().hline(words.x_range(), words.bottom() + 1.0, Stroke::new(1.0_f32, MUTED.gamma_multiply(0.5 + 0.5 * lit)));
    how.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// How the pointer gets to a picture or a point (over `over` milliseconds, or in one jump at 0), and how long it
/// rests there, which `rests` puts into words.
fn pointer_options(ui: &mut Ui, over: &mut u32, rest: &mut u32, rests: &str) {
    let small = |text: &str| RichText::new(text).small().color(MUTED);
    ui.label(small(tr!("How the pointer gets to it")));
    ui.horizontal(|ui| {
        if chip(ui, None, tr!("Glide"), *over > 0).clicked() && *over == 0 {
            *over = Sight::GLIDE;
        }
        if chip(ui, None, tr!("Snap"), *over == 0).on_hover_text(tr!("It is there at once, in one jump")).clicked() {
            *over = 0;
        }
        if *over > 0 {
            ui.add(egui::DragValue::new(over).range(10..=Sight::SLOWEST).prefix(format!("{} ", tr!("over"))).suffix(" ms"));
        }
    });
    ui.add_space(6.0);
    ui.label(small(rests));
    ui.add(egui::DragValue::new(rest).range(0..=Sight::SLOWEST).suffix(" ms"));
}

/// The picture of an image step, to draw in the maker. None if there is none yet.
// shortcut: a picture stays in memory until Lore closes, even once its step is gone; they are small and few.
fn thumb(ctx: &egui::Context, png: &str) -> Option<egui::TextureHandle> {
    let id = Id::new(("image step", png));
    if let Some(known) = ctx.data(|data| data.get_temp::<Option<egui::TextureHandle>>(id)) {
        return known;
    }
    let made = look::Picture::read(png).ok().map(|picture| {
        let pixels = egui::ColorImage::from_rgba_unmultiplied([picture.width, picture.height], &picture.rgba);
        ctx.load_texture("image step", pixels, egui::TextureOptions::LINEAR)
    });
    ctx.data_mut(|data| data.insert_temp(id, made.clone()));
    made
}

fn kind_of(step: &Step) -> usize {
    match step {
        Step::Tap(_) => 0,
        Step::Down(_) => 1,
        Step::Up(_) => 2,
        Step::Wait(_) => 3,
        Step::Move(..) => 4,
        Step::Image(_) => 5,
        Step::Scroll(_) => 6,
        Step::Point(_) => 7,
    }
}

/// The step made into another kind, keeping its key when both have one.
fn with_kind(step: &Step, kind: usize) -> Step {
    let key = match step {
        Step::Tap(k) | Step::Down(k) | Step::Up(k) => k.clone(),
        _ => "Space".into(),
    };
    match kind {
        0 => Step::Tap(key),
        1 => Step::Down(key),
        2 => Step::Up(key),
        3 => Step::Wait(20),
        4 => Step::Move(0, 0),
        5 => Step::Image(Sight::of(String::new())),
        6 => Step::Scroll(1),
        // Not taken yet: its own button takes it.
        _ => Step::Point(Spot::at(0, 0, 0, 0)),
    }
}

/// What stops the macro being made from being kept, in words, or nothing when it can be.
/// Switches off every other macro that is on with the same start key as macro `keep`, if it is on: one key starts
/// one macro, so a press never sets off two that fight over the same keys. What it switched off, as a sentence.
/// What to tell the player when a call to Lore's API came to nothing.
fn failed(why: Failed) -> String {
    match why {
        Failed::LoggedOut => tr!("Your login ran out. Log in again.").into(),
        Failed::Said(why) => why,
    }
}

fn one_per_key(macros: &mut [Macro], keep: usize) -> Option<String> {
    let kept = macros.get(keep).filter(|m| m.enabled && !m.trigger.is_empty())?;
    let (key, name) = (kept.trigger.clone(), kept.name.clone());
    let mut off = Vec::new();
    for (i, m) in macros.iter_mut().enumerate() {
        if i != keep && m.enabled && m.trigger.eq_ignore_ascii_case(&key) {
            m.enabled = false;
            off.push(m.name.clone());
        }
    }
    (!off.is_empty()).then(|| tr!("{others} switched off: {key} starts {name} now.", others = off.join(tr!(" and ")), key, name))
}

/// What is wrong with a macro in the maker. A Discovery macro being changed has no key of its own, and is not run
/// here, so it needs only to keep Lore's rules, not to have the admin's own binds.
fn draft_problem(m: &Macro, binds: &[Bind], runs_here: bool) -> Option<String> {
    if m.name.trim().is_empty() {
        return Some(tr!("Give it a name.").into());
    }
    if runs_here && m.trigger.is_empty() && m.mode.needs_trigger() {
        return Some(tr!("Pick the key that fires it.").into());
    }
    if m.steps.is_empty() {
        return Some(tr!("Add a step.").into());
    }
    let why = if runs_here { m.runnable(binds).err()? } else { m.check().err()? };
    let why = why.strip_prefix(&format!("{}: ", m.name)).unwrap_or(&why);
    let mut letters = why.chars();
    let why: String = letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default();
    // The full stop is the language's own: not every one ends a sentence with a dot.
    Some(tr!("{why}.", why))
}

/// The box the settings code is kept in: a paste lands in it at the caret only while it has the caret.
fn code_id() -> Id {
    Id::new("settings code")
}

/// Keep the content and brand aligned and limit line length on wide windows.
fn workspace(rect: Rect) -> Rect {
    rect.shrink2(vec2((rect.width() - WORKSPACE_WIDTH).max(0.0) / 2.0, 0.0))
}

fn brand(ui: &Ui, row: Rect, t: f32) {
    let area = Rect::from_min_size(row.min, vec2(108.0, row.height()));
    ui.interact(area, Id::new("brand"), Sense::hover()).widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, "Lore"));
    paint_mark(ui.painter(), Rect::from_center_size(area.left_center() + vec2(19.0, 0.0), Vec2::splat(38.0)), t, 1.0, None);
    paint_name(ui.painter(), area.left_center() + vec2(46.0, 0.0), Align2::LEFT_CENTER, 26.0, t - MOVE.1, INK);
}

/// The page's title, with room on the right for the page's own controls. Under it goes `about`, when the page has
/// something to say that changes: how many macros are on, which one is being changed, what is still to do.
fn head(ui: &mut Ui, title: &str, about: &str, min_inline: f32, controls: impl FnOnce(&mut Ui)) {
    let heading = accent_text(ui.ctx(), ui.painter().layout(title.into(), FontId::proportional(30.0), INK, ui.available_width()));
    if ui.available_width() < min_inline {
        ui.label(heading);
        ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), controls));
    } else {
        ui.horizontal(|ui| {
            ui.label(heading);
            ui.with_layout(Layout::right_to_left(Align::Center), controls);
        });
    }
    if !about.is_empty() {
        ui.label(RichText::new(about).color(MUTED));
    }
    ui.add_space(12.0);
}

/// Reads both a typed number and the localized label that the edit field starts with.
fn parse_rate(text: &str, none: &str, rate: &str) -> Option<f64> {
    let text = text.trim();
    if text.eq_ignore_ascii_case(none) || text.eq_ignore_ascii_case("none") {
        return Some(0.0);
    }
    let parse = |text: &str| text.trim().parse::<f64>().ok().filter(|n| n.is_finite());
    parse(text).or_else(|| {
        let (before, after) = rate.split_once("{n}")?;
        parse(text.strip_prefix(before)?.strip_suffix(after)?)
    })
}

/// A line of words behind an icon.
fn note(ui: &mut Ui, icon: Icon, text: &str, ink: egui::Color32) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
        paint_icon(ui, rect.center(), icon, ink, 1.0);
        ui.add(egui::Label::new(RichText::new(text).color(ink)).wrap());
    });
}

fn mode_icon(mode: Mode) -> Icon {
    match mode {
        Mode::Press => Icon::Once,
        Mode::Hold => Icon::Repeat,
        Mode::Toggle => Icon::Switch,
        Mode::Snap => Icon::Snap,
        Mode::Loop => Icon::Repeat,
    }
}

/// The library's macros in the order it shows them, by where each is now: the pinned ones first, each group in
/// the order it had.
fn pinned_first(macros: &[Macro]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..macros.len()).collect();
    order.sort_by_key(|&at| !macros[at].pinned);
    order
}

/// Where a step carried along the maker's row belongs: a neighbour's place, once its middle has passed that
/// neighbour's, or its own.
fn place(middle: f32, from: usize, middles: &[f32]) -> usize {
    if from > 0 && middle < middles[from - 1] {
        from - 1
    } else if middles.get(from + 1).is_some_and(|next| middle > *next) {
        from + 1
    } else {
        from
    }
}

/// The keyboard a row at a time: each key by the name Lore knows it by (none for a gap), what is written on it
/// where that is something else, and how wide it is in keys. The arrows and the keys over them end each row.
#[rustfmt::skip]
const BOARD: [&[(&str, &str, f32)]; 6] = [
    &[("Escape", "Esc", 1.0), ("", "", 1.0), ("F1", "", 1.0), ("F2", "", 1.0), ("F3", "", 1.0), ("F4", "", 1.0), ("", "", 0.5),
      ("F5", "", 1.0), ("F6", "", 1.0), ("F7", "", 1.0), ("F8", "", 1.0), ("", "", 0.5), ("F9", "", 1.0), ("F10", "", 1.0), ("F11", "", 1.0),
      ("F12", "", 1.0), ("", "", 0.5), ("PrintScreen", "PrtSc", 1.0), ("ScrollLock", "ScrLk", 1.0), ("Pause", "", 1.0)],
    &[("Grave", "`", 1.0), ("1", "", 1.0), ("2", "", 1.0), ("3", "", 1.0), ("4", "", 1.0), ("5", "", 1.0), ("6", "", 1.0), ("7", "", 1.0),
      ("8", "", 1.0), ("9", "", 1.0), ("0", "", 1.0), ("Minus", "-", 1.0), ("Equals", "=", 1.0), ("Backspace", "Back", 2.0), ("", "", 0.5),
      ("Insert", "Ins", 1.0), ("Home", "", 1.0), ("PageUp", "PgUp", 1.0)],
    &[("Tab", "", 1.5), ("Q", "", 1.0), ("W", "", 1.0), ("E", "", 1.0), ("R", "", 1.0), ("T", "", 1.0), ("Y", "", 1.0), ("U", "", 1.0),
      ("I", "", 1.0), ("O", "", 1.0), ("P", "", 1.0), ("LeftBracket", "[", 1.0), ("RightBracket", "]", 1.0), ("Backslash", "\\", 1.5),
      ("", "", 0.5), ("Delete", "Del", 1.0), ("End", "", 1.0), ("PageDown", "PgDn", 1.0)],
    &[("CapsLock", "Caps", 1.75), ("A", "", 1.0), ("S", "", 1.0), ("D", "", 1.0), ("F", "", 1.0), ("G", "", 1.0), ("H", "", 1.0),
      ("J", "", 1.0), ("K", "", 1.0), ("L", "", 1.0), ("Semicolon", ";", 1.0), ("Apostrophe", "'", 1.0), ("Enter", "", 2.25)],
    &[("LShift", "Shift", 2.25), ("Z", "", 1.0), ("X", "", 1.0), ("C", "", 1.0), ("V", "", 1.0), ("B", "", 1.0), ("N", "", 1.0),
      ("M", "", 1.0), ("Comma", ",", 1.0), ("Period", ".", 1.0), ("Slash", "/", 1.0), ("RShift", "Shift", 2.75), ("", "", 1.5),
      ("Up", "", 1.0)],
    &[("LControl", "Ctrl", 1.25), ("LWin", "Win", 1.25), ("LAlt", "Alt", 1.25), ("Space", "", 6.25), ("RAlt", "Alt", 1.25),
      ("RWin", "Win", 1.25), ("Menu", "", 1.25), ("RControl", "Ctrl", 1.25), ("", "", 0.5), ("Left", "", 1.0), ("Down", "", 1.0),
      ("Right", "", 1.0)],
];

fn keyboard_card(ui: &mut Ui, macros: &[Macro], awake: bool, carried: bool, t: f32, max_key: f32) -> Option<(usize, Input)> {
    Frame::new()
        .fill(CARD.gamma_multiply(0.70))
        .stroke(Stroke::new(1.0_f32, LINE))
        .corner_radius(14)
        .inner_margin(Margin::same(14))
        .show(ui, |ui| board(ui, macros, awake, carried, t, max_key))
        .inner
}

#[derive(Clone, Copy)]
struct KeyLight {
    available: bool,
    lit: f32,
    has: f32,
    hover: f32,
    down: f32,
    ring: f32,
    zoom: f32,
    glow: Color32,
}

/// The physical key positions are fixed. Only the caps move: up on hover and down on a press or drop.
fn board(ui: &mut Ui, macros: &[Macro], awake: bool, carried: bool, t: f32, max_key: f32) -> Option<(usize, Input)> {
    /// How wide the keyboard, the gap and the mouse are together, in keys; and the tray's rim, in points.
    const WIDE: f32 = 22.5;
    const RIM: f32 = 8.0;
    // Keep hover help above the devices so it never covers the adjacent switch.
    let hint_size = vec2(ui.available_width(), ui.text_style_height(&egui::TextStyle::Small));
    let (hint, hint_response) = ui.allocate_exact_size(hint_size, Sense::hover());
    let mut help = None;
    ui.add_space(8.0);
    let unit = ((ui.available_width() - 2.0 * RIM) / WIDE).clamp(18.0, max_key).floor();
    // The row of F keys stands a little apart from the rest, as on a keyboard.
    let apart = (0.3 * unit).round();
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), unit * 6.0 + apart + 2.0 * RIM), Sense::hover());
    let left = (area.center().x - unit * WIDE / 2.0 - RIM).round();
    let tray = Rect::from_min_size(pos2(left, area.top()), vec2(18.5 * unit + 2.0 * RIM, area.height()));
    let clip = ui.clip_rect();
    let (at, released) = ui.input(|i| (i.pointer.interact_pos().filter(|p| clip.contains(*p)), i.pointer.any_released()));
    // The key of the macro pointed at in the list above, as of the last frame.
    let shown: String = ui.data(|d| d.get_temp(Id::new("pointed macro key"))).unwrap_or_default();
    let mouse = mouse::Mouse::new(ui, pos2(tray.right() + 2.4 * unit, area.center().y), unit, &shown);
    let wheel = mouse.wheel();
    let (letters, words) = ((unit * 0.34).clamp(8.5, 12.5), (unit * 0.27).clamp(7.5, 10.0));
    let mut dropped = None;
    let mut key = |rect: Rect, name: &str| {
        let input = Input::named(name);
        // Escape calls off the choice of a key, so it starts nothing.
        let takes = input.filter(|_| name != "Escape");
        let starts: Vec<&Macro> = macros.iter().filter(|m| m.mode.needs_trigger() && m.trigger.eq_ignore_ascii_case(name)).collect();
        // With every macro turned off for now, none of the keys is live.
        let on = awake && starts.iter().any(|m| m.enabled);
        let names: Vec<String> = starts.iter().map(|m| if m.enabled { m.name.clone() } else { tr!("{name} (off)", name = m.name) }).collect();
        let said = match (takes, names.is_empty()) {
            (None, _) => tr!("{key}: a macro cannot start with this key.", key = name),
            (Some(_), true) => tr!("{key}: no macro. Click to pick one, or drag one here.", key = name),
            (Some(_), false) => tr!("{key} starts {macros}. Click to pick another.", key = name, macros = names.join(tr!(" and "))),
        };
        let id = Id::new(("board", name));
        let mut response = ui.interact(rect, id, if takes.is_some() { Sense::click() } else { Sense::hover() });
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, takes.is_some(), &said));
        let primary = matches!(name, "Mouse1" | "Mouse2");
        let pointed = at.is_some_and(|at| rect.contains(at) && !(primary && wheel.contains(at)));
        let over = carried && takes.is_some() && pointed;
        let pressed = response.is_pointer_button_down_on();
        let focused = response.has_focus();
        let preview = !shown.is_empty() && shown.eq_ignore_ascii_case(name);
        let highlighted = focused || preview || (pointed && response.hovered()) || ui.memory(|m| m.is_popup_open(id.with("list")));
        // A click on a key opens the list of macros over it, to pick the one this key starts.
        if let Some(input) = takes {
            response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            let list = id.with("list");
            if response.clicked() {
                ui.memory_mut(|memory| memory.toggle_popup(list));
            }
            let close = egui::PopupCloseBehavior::CloseOnClickOutside;
            egui::popup_above_or_below_widget(ui, list, &response, egui::AboveOrBelow::Above, close, |ui| {
                ui.set_min_width(210.0);
                ui.label(RichText::new(tr!("Start with {name}", name)).small().color(MUTED));
                let font = |size: f32, color: Color32| egui::TextFormat { font_id: FontId::proportional(size), color, ..Default::default() };
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    // Snap tap and loop have no key to start them, so they are not among the choices.
                    for (i, m) in macros.iter().enumerate().filter(|(_, m)| m.mode.needs_trigger()) {
                        let mut line = egui::text::LayoutJob::default();
                        line.append(&m.name, 0.0, font(14.0, INK));
                        line.append(&m.trigger, 10.0, font(11.5, MUTED));
                        let here = m.trigger.eq_ignore_ascii_case(name);
                        let choice = ui.selectable_label(here, line);
                        // Read out as what it does, not as the name run into the key it has now.
                        let says = tr!("Put {name} on {key}", name = m.name, key = name);
                        choice.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, here, &says));
                        if choice.clicked() {
                            dropped = Some((i, input));
                            ui.memory_mut(|memory| memory.close_popup());
                        }
                    }
                });
                if macros.iter().all(|m| !m.mode.needs_trigger()) {
                    ui.label(RichText::new(tr!("No macro to put here yet.")).color(MUTED));
                }
            });
        }
        if !carried && ((focused && help.is_none()) || (pointed && response.hovered())) {
            help = Some((said, response));
        }
        let ctx = ui.ctx();
        let lit = glide(ctx, id.with("lit"), f32::from(on), f32::from(on));
        let has = glide(ctx, id.with("has"), 0.0, f32::from(!starts.is_empty()));
        let down = if calm() { 0.0 } else { glide(ctx, id.with("down"), 0.0, f32::from(over || pressed)) };
        let hover = glide(ctx, id.with("hover"), 0.0, f32::from(highlighted || over));
        let ring = glide(ctx, id.with("ring"), 0.0, f32::from(over || preview || focused));
        let zoom = if calm() { 0.0 } else { hover * (1.0 - 0.4 * down) };
        let middle = rect.center();
        let glow = mark_colour((middle.x - left) / (WIDE * unit), (middle.y - area.top()) / area.height(), t);
        if over
            && released
            && let Some(input) = takes
            && let Some(i) = egui::DragAndDrop::payload::<usize>(ctx)
        {
            dropped = Some((*i, input));
        }
        KeyLight { available: takes.is_some(), lit, has, down, hover, ring, zoom, glow }
    };

    let painter = ui.painter().clone();
    let shadow = egui::epaint::Shadow { offset: [0, 4], blur: 9, spread: 0, color: Color32::from_black_alpha(150) };
    painter.add(shadow.as_shape(tray, 12.0));
    dock_glow(&painter, tray, 0.22);
    painter.rect_filled(tray.translate(vec2(0.0, 3.0)), 12.0, Color32::from_gray(5));
    painter.rect(tray, 12.0, Color32::from_rgb(32, 32, 38), Stroke::new(1.0_f32, Color32::from_gray(63)), StrokeKind::Inside);
    painter.rect_filled(tray.shrink(4.0), 9.0, WELL.lerp_to_gamma(mark_colour(0.32, 0.35, t), 0.065));
    let under = painter.add(egui::Shape::Noop);
    let mut glows = Vec::new();
    // Keep hit testing and tab order in the original grid. Only the paint order follows the lift.
    let mut keys = Vec::with_capacity(90);
    for (row, cells) in BOARD.iter().enumerate() {
        let mut x = tray.left() + RIM;
        let y = tray.top() + RIM + row as f32 * unit + if row > 0 { apart } else { 0.0 };
        for &(name, label, wide) in *cells {
            let cell = Rect::from_min_size(pos2(x, y), vec2(wide * unit, unit)).shrink(1.5);
            x += wide * unit;
            if !name.is_empty() {
                keys.push((cell, name, if label.is_empty() { name } else { label }, key(cell, name)));
            }
        }
    }
    keys.sort_by(|a, b| a.3.zoom.total_cmp(&b.3.zoom));
    for (cell, name, label, KeyLight { available, lit, has, down, hover, ring, zoom, glow }) in keys {
        let mut painter = painter.clone();
        if !available {
            painter.multiply_opacity(0.4);
        }
        // Wide keys like Space need the same extra border as a letter, not a proportion of their width.
        let scale = 1.0 + 0.48 * zoom;
        let rise = 2.0 * has + unit * 0.20 * zoom;
        let rect = cell.expand2(vec2(0.23, 0.17) * (unit * zoom));
        let rect = rect.with_min_y(rect.top() - rise);
        let round: egui::CornerRadius = ((unit * 0.17 * scale).round() as u8).into();
        let illumination = lit.max(hover * 0.9);
        if illumination > 0.0 {
            let light =
                egui::epaint::Shadow { offset: [0, 0], blur: (unit * 0.36) as u8, spread: 1, color: glow.gamma_multiply(0.48 * illumination) };
            glows.push(light.as_shape(rect, round).into());
        }
        let (cap, ink) = paint_cap(&painter, rect, round, unit * 0.14 + rise, down, lit, hover, glow);
        if has > 0.0 && lit < 1.0 {
            painter.rect_stroke(cap, round, Stroke::new(1.0_f32, MUTED.gamma_multiply(has * (1.0 - lit))), StrokeKind::Inside);
        }
        if ring > 0.0 {
            painter.rect_stroke(rect.expand(2.0), round + 2, Stroke::new(1.5_f32, INK.gamma_multiply(ring)), StrokeKind::Outside);
        }
        // What is on the cap: a drawn sign for the keys that have one, or else its letters.
        let (mid, s, stroke) = (cap.center(), unit * scale / 36.0, Stroke::new(1.4 * scale, ink));
        let line = |points: [(f32, f32); 3]| {
            painter.add(egui::Shape::line(points.into_iter().map(|(x, y)| mid + vec2(x, y) * s).collect(), stroke));
        };
        match name {
            "Up" => line([(-3.5, 1.8), (0.0, -1.8), (3.5, 1.8)]),
            "Down" => line([(-3.5, -1.8), (0.0, 1.8), (3.5, -1.8)]),
            "Left" => line([(1.8, -3.5), (-1.8, 0.0), (1.8, 3.5)]),
            "Right" => line([(-1.8, -3.5), (1.8, 0.0), (-1.8, 3.5)]),
            "LWin" | "RWin" => {
                for (x, y) in [(-2.2, -2.2), (2.2, -2.2), (-2.2, 2.2), (2.2, 2.2)] {
                    painter.rect_filled(Rect::from_center_size(mid + vec2(x, y) * s, Vec2::splat(3.2 * s)), 0.5, ink);
                }
            }
            "Menu" => [-3.0, 0.0, 3.0].into_iter().for_each(|y| line([(-3.5, y), (0.0, y), (3.5, y)])),
            _ => {
                let size = if label.chars().count() == 1 { letters * scale } else { words * (1.0 + 0.32 * zoom) };
                painter.with_clip_rect(cap.intersect(painter.clip_rect())).text(
                    mid,
                    Align2::CENTER_CENTER,
                    label,
                    FontId::proportional((size * 2.0).round() * 0.5),
                    ink,
                );
            }
        }
    }
    painter.set(under, egui::Shape::Vec(glows));
    let buttons = [
        key(mouse.button(true), "Mouse1"),
        key(mouse.button(false), "Mouse2"),
        key(wheel, "Mouse3"),
        key(mouse.side(true), "Mouse5"),
        key(mouse.side(false), "Mouse4"),
    ];
    mouse.paint(&painter, t, buttons);
    let ink = if help.is_some() { INK } else { MUTED };
    let text = help.as_ref().map_or_else(|| tr!("Click a key, or drag a macro onto it."), |(said, _)| said.as_str());
    hint_response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text));
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), egui::TextStyle::Small.resolve(ui.style()), ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(hint.width());
    let galley = painter.layout_job(job);
    if galley.elided {
        if let Some((said, response)) = help {
            response.on_hover_text(said);
        } else {
            hint_response.on_hover_text(tr!("Click a key, or drag a macro onto it."));
        }
    }
    painter.galley(hint.min, galley, ink);
    dropped
}

/// What was done to a row this frame: its switch changed, a new key was asked for, it is to be saved as a file,
/// changed in the maker, published, or removed; or it was taken hold of, to be carried to a key.
struct Acted {
    drag: bool,
    /// Its pin was pressed, to keep it at the top of the list or let it go from there.
    pin: bool,
    changed: bool,
    bind: bool,
    share: bool,
    edit: bool,
    publish: bool,
    remove: bool,
}

/// One macro in the library: its switch, its name, its steps, the key that fires it, and ways to share and
/// remove it.
#[allow(clippy::too_many_arguments)]
fn row(ui: &mut Ui, rect: Rect, key: Id, m: &mut Macro, binds: &[Bind], shown: f32, waiting: bool, draggable: bool) -> Acted {
    let mut ui = ui.new_child(UiBuilder::new().max_rect(rect));
    ui.multiply_opacity(shown);
    let pointed = ui.rect_contains_pointer(rect);
    let snap = m.mode == Mode::Snap;
    let keyless = !m.mode.needs_trigger();
    // The row is the handle; its switch and buttons are laid over it after this, and keep their clicks.
    let drag = draggable && !keyless && ui.interact(rect, key.with("drag"), Sense::drag()).on_hover_cursor(egui::CursorIcon::Grab).drag_started();
    let hover = glide(ui.ctx(), key.with("hover"), 0.0, f32::from(pointed));
    ui.painter().rect_filled(rect.shrink2(vec2(6.0, 5.0)), 9.0, RAISED.gamma_multiply(0.55 * hover));
    let mid = rect.center().y;

    let switch = Rect::from_min_size(pos2(rect.left() + 18.0, mid - 11.0), vec2(38.0, 22.0));
    let changed = toggle_at(&ui, switch, key.with("switch"), &mut m.enabled, &m.name).changed();
    // A macro that is off steps back.
    let live = glide(ui.ctx(), key.with("live"), f32::from(m.enabled), f32::from(m.enabled));

    // What is done to a macro now and then sits behind one button, each with its name once that is open.
    let more = Rect::from_center_size(pos2(rect.right() - 30.0, mid), Vec2::splat(28.0));
    let opens = icon_button_at(&ui, more, key.with("more"), Icon::More, &tr!("More for {name}", name = m.name));
    let menu = key.with("menu");
    if opens.clicked() {
        ui.memory_mut(|memory| memory.toggle_popup(menu));
    }
    let (mut edited, mut shared, mut published, mut removed) = (false, false, false, false);
    // A list opens from its button's left edge, which here would run off the window: it hangs from a place as wide
    // as itself that ends where the button does.
    let hung = opens.clone().with_new_rect(more.with_min_x(more.right() - 184.0));
    egui::popup_below_widget(&ui, menu, &hung, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(170.0);
        edited = ui.selectable_label(false, tr!("Edit")).on_hover_text(tr!("Change it in the macro maker")).clicked();
        shared = ui.selectable_label(false, tr!("Save as a file")).on_hover_text(tr!("A .lore file to send to someone")).clicked();
        published = ui.selectable_label(false, tr!("Publish")).on_hover_text(tr!("Publish it to Discovery")).clicked();
        ui.separator();
        removed = ui.selectable_label(false, tr!("Remove")).clicked();
    });
    let pin = more.translate(vec2(-30.0, 0.0));
    let (icon, what, about) = if m.pinned {
        (Icon::Pinned, tr!("Unpin"), tr!("Let it go from the top of the list"))
    } else {
        (Icon::Pin, tr!("Pin"), tr!("Keep it at the top of the list"))
    };
    let pinned = icon_button_at(&ui, pin, key.with("pin"), icon, &format!("{what} {}", m.name)).on_hover_text(about).clicked();
    if m.pinned {
        // A pin that is in stays lit.
        paint_icon(&ui, pin.center(), Icon::Pinned, INK, 1.0);
    }
    let label = if waiting {
        tr!("Press a key")
    } else if m.trigger.is_empty() {
        tr!("Pick a key")
    } else {
        m.trigger.as_str()
    };
    let width = if keyless { 0.0 } else { key_width(&ui, label) };
    let cap = Rect::from_min_size(pos2(pin.left() - 10.0 - width, mid - 13.0), vec2(width, 26.0));
    let bind =
        !keyless && key_button_at(&ui, cap, key.with("key"), label, waiting).on_hover_text(tr!("Change the key that fires this macro")).clicked();

    let name = Rect::from_min_max(pos2(switch.right() + 14.0, rect.top()), pos2((switch.right() + 204.0).min(cap.left() - 12.0), rect.bottom()));
    let words = ui.painter().with_clip_rect(name.intersect(ui.clip_rect()));
    words.text(pos2(name.left(), mid - 9.0), Align2::LEFT_CENTER, &m.name, FontId::proportional(16.0), MUTED.lerp_to_gamma(INK, live));
    if !m.description.is_empty() {
        ui.interact(name, key.with("name"), Sense::hover()).on_hover_text(&m.description);
    }
    // The macro as the engine would run it, with the player's keys in.
    match m.runnable(binds) {
        Ok(real) => {
            paint_icon(&ui, pos2(name.left() + 6.5, mid + 10.0), mode_icon(m.mode), MUTED, 1.0);
            let says = if m.switch.is_empty() {
                m.mode.name().to_owned()
            } else {
                tr!("{name} · {switch} on/off", name = m.mode.name(), switch = m.switch)
            };
            words.text(pos2(name.left() + 20.0, mid + 10.0), Align2::LEFT_CENTER, says, FontId::proportional(12.5), MUTED);
            // The steps take whatever room is left, and play while the row is pointed at.
            let steps = Rect::from_min_max(pos2(name.right() + 12.0, mid - 14.0), pos2(cap.left() - 16.0, mid + 14.0));
            if steps.width() > 70.0 {
                // Snap tap's two keys are not played: neither is pressed until the player holds both.
                let playing = hover_time(&ui, key.with("play"), pointed && !snap);
                paint_steps(&ui, steps, &real.steps, playing, 0.45 + 0.55 * live, m.mode != Mode::Press);
            }
        }
        Err(why) => {
            // It cannot run, and the reason takes the place of its steps.
            let why = why.strip_prefix(&format!("{}: ", m.name)).unwrap_or(&why);
            let why = tr!("Cannot run: {why}.", why);
            let line = Rect::from_min_max(pos2(name.left(), mid + 1.0), pos2(cap.left() - 16.0, mid + 19.0));
            ui.interact(line, key.with("why"), Sense::hover())
                .on_hover_text(&why)
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &why));
            paint_icon(&ui, pos2(line.left() + 6.5, line.center().y), Icon::Warning, INK, 1.0);
            let words = ui.painter().with_clip_rect(line.intersect(ui.clip_rect()));
            words.text(line.left_center() + vec2(20.0, 0.0), Align2::LEFT_CENTER, &why, FontId::proportional(12.5), INK);
        }
    }
    Acted { drag, changed, bind, pin: pinned, share: shared, edit: edited, publish: published, remove: removed }
}

/// One macro in Discovery: its badge, what it is called and who made it. Returns whether Add was
/// pressed, and whether the rest of the tile was, which opens the macro over the page.
fn tile(ui: &mut Ui, rect: Rect, key: Id, m: &Macro, added: bool, face: Option<egui::TextureId>) -> (bool, bool) {
    let ui = ui.new_child(UiBuilder::new().max_rect(rect));
    // Keep both positions clickable so the lower edge can't flicker under a stationary pointer.
    let lift = if calm() { 0.0 } else { 3.0 };
    let target = rect.with_min_y(rect.top() - lift);
    let all = ui.interact(target, key, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let by = if m.verified { tr!("{author}, a verified author", author = m.author) } else { m.author.clone() };
    let by = if m.id.is_some() { tr!("{by}, {downloads} downloads", downloads = m.downloads, by) } else { by };
    all.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tr!("Open {name}, by {by}", name = m.name, by)));
    let pointed = ui.rect_contains_pointer(target);
    let hover = glide(ui.ctx(), key.with("hover"), 0.0, f32::from(pointed));
    let rect = rect.translate(vec2(0.0, -lift * hover));
    if m.verified && hover > 0.0 {
        let glow = egui::epaint::Shadow { offset: [0, 1], blur: 14, spread: 1, color: VIOLET.gamma_multiply(0.75 * hover) };
        ui.painter().add(glow.as_shape(rect, 14.0));
    }
    // 0 until it is added, 1 after; on the way its edge lights and the check is drawn.
    let have = glide(ui.ctx(), key.with("have"), f32::from(added), f32::from(added));
    let edge = if m.verified { LINE.lerp_to_gamma(VIOLET, hover) } else { LINE.lerp_to_gamma(MUTED, 0.6 * hover) };
    let edge = edge.lerp_to_gamma(MUTED, 4.0 * have * (1.0 - have));
    ui.painter().rect(rect, 14.0, CARD.lerp_to_gamma(RAISED, 0.35 * hover), Stroke::new(1.0_f32, edge), StrokeKind::Inside);
    if all.has_focus() {
        ui.painter().rect_stroke(rect, 14.0, Stroke::new(1.5_f32, INK), StrokeKind::Inside);
    }

    // A badge for how the macro runs, then its name over its author, who has a blue tick if verified.
    let inner = rect.shrink2(vec2(16.0, 0.0));
    let badge = Rect::from_center_size(pos2(inner.left() + 20.0, rect.center().y), Vec2::splat(40.0));
    ui.painter().rect_filled(badge, 10.0, RAISED.lerp_to_gamma(Color32::from_gray(0x2e), hover));
    paint_icon(&ui, badge.center(), mode_icon(m.mode), INK, 1.0);
    let corner = Rect::from_center_size(pos2(inner.right() - 37.0, rect.center().y), vec2(74.0, 30.0));
    let words = ui.painter().with_clip_rect(Rect::from_min_max(rect.min, pos2(corner.left() - 8.0, rect.bottom())).intersect(ui.clip_rect()));
    words.text(badge.right_center() + vec2(12.0, -1.0), Align2::LEFT_BOTTOM, &m.name, FontId::proportional(17.0), INK);
    // The author's picture, then their name.
    paint_face(&ui, badge.right_center() + vec2(20.0, 11.0), 16.0, face);
    let author = words.text(badge.right_center() + vec2(32.0, 3.0), Align2::LEFT_TOP, &m.author, FontId::proportional(12.5), MUTED);
    if m.verified {
        paint_tick(&ui, author.right_center() + vec2(11.0, 0.0));
    }
    // How many players have added it, for one that players published.
    if m.id.is_some() {
        let at = author.right_center() + vec2(if m.verified { 34.0 } else { 16.0 }, 0.0);
        if words.clip_rect().contains(at + vec2(8.0, 0.0)) {
            paint_icon(&ui, at, Icon::Download, MUTED, 1.0);
        }
        words.text(at + vec2(11.0, 0.0), Align2::LEFT_CENTER, short(m.downloads), FontId::proportional(12.5), MUTED);
    }

    let mut add = false;
    if added {
        ui.interact(corner, key.with("added"), Sense::hover()).widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, tr!("Added")));
        paint_icon(&ui, corner.left_center() + vec2(14.0, 0.0), Icon::Check, INK, have);
        ui.painter().text(corner.right_center(), Align2::RIGHT_CENTER, tr!("Added"), FontId::proportional(14.0), MUTED.gamma_multiply(have));
    } else {
        add = button_at(&ui, corner, key.with("add"), Some(Icon::Plus), tr!("Add"), Kind::Primary).clicked();
    }
    (add, all.clicked() && !add)
}

/// A name in the overlay's list of facts.
fn fact(ui: &mut Ui, name: &str) {
    ui.label(RichText::new(name).color(MUTED));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_motion_follows_the_visible_tab_order_and_stops_at_home() {
        let size = vec2(940.0, 500.0);
        for (layout, axis) in [(Appearance::Simple, Vec2::Y), (Appearance::Modern, Vec2::X)] {
            for pair in Page::tabs().windows(2) {
                let (a, b) = (pair[0].0, pair[1].0);
                for (from, to, direction) in [(a, b, axis), (b, a, -axis)] {
                    let slide = PageSlide::new(from, to, layout, 5.0);
                    let (offset, trail, shown) = slide.sample(5.08, size);
                    assert!(offset.dot(direction) > 0.0 && trail.dot(direction) > 0.0);
                    assert_eq!(offset.x * offset.y, 0.0);
                    assert!((0.0..1.0).contains(&shown));
                    assert_eq!(slide.sample(5.3, size), (Vec2::ZERO, Vec2::ZERO, 1.0));
                }
            }
        }
    }

    #[test]
    fn clicking_the_zoomed_side_view_wheel_opens_the_middle_button_picker() {
        let ctx = egui::Context::default();
        let frame = |events| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(980.0, 660.0))), events, ..Default::default() };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    board(ui, &[], true, false, 0.0, 30.0);
                });
            });
        };
        frame(vec![]);
        let thumb = Id::new(("board", "Mouse5"));
        let wheel = Id::new(("board", "Mouse3"));
        let center = |id| ctx.read_response(id).unwrap().rect.center();
        let rest = center(wheel);
        let side = center(thumb);
        for _ in 0..30 {
            frame(vec![egui::Event::PointerMoved(side)]);
        }
        let pos = center(wheel);
        assert!(pos.x > rest.x);
        for _ in 0..30 {
            frame(vec![egui::Event::PointerMoved(pos)]);
        }
        assert_eq!(center(wheel), pos);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
        }
        assert!(ctx.memory(|m| m.is_popup_open(wheel.with("list"))));
    }

    #[test]
    fn saved_state_ignores_the_retired_sidebar_preference() {
        let saved: Saved = serde_json::from_str(r#"{"narrow":true,"on":false,"language":"uk"}"#).unwrap();
        assert!(!saved.on);
        assert_eq!(saved.language, "uk");
        assert!(saved.keyboard);
        assert_eq!(saved.appearance, Appearance::Simple);
    }

    #[test]
    fn both_appearances_are_saved_without_changing_other_settings() {
        for appearance in [Appearance::Simple, Appearance::Modern] {
            let saved = Saved { appearance, on: false, language: "uk".into(), ..Default::default() };
            let read: Saved = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
            assert_eq!(read.appearance, appearance);
            assert!(!read.on);
            assert_eq!(read.language, "uk");
        }
    }

    #[test]
    fn a_localized_rate_accepts_its_display_text_and_a_plain_number() {
        let parse = |text| parse_rate(text, "無制限", "毎秒{n}回");
        assert_eq!(parse("毎秒12回"), Some(12.0));
        assert_eq!(parse("20"), Some(20.0));
        assert_eq!(parse("無制限"), Some(0.0));
        assert_eq!(parse("毎秒NaN回"), None);
        assert_eq!(parse_rate("15 a second", "None", "{n} a second"), Some(15.0));
    }

    #[test]
    fn a_saved_picture_step_is_read_back_whether_or_not_it_has_times() {
        struct Kept(std::collections::HashMap<String, String>);
        impl eframe::Storage for Kept {
            fn get_string(&self, key: &str) -> Option<String> {
                self.0.get(key).cloned()
            }
            fn set_string(&mut self, key: &str, value: String) {
                self.0.insert(key.into(), value);
            }
            fn flush(&mut self) {}
        }
        let mut kept = Kept(Default::default());
        let timed = Sight { glide: 0, timeout: 5000, ..Sight::of("abc".into()) };
        let steps = vec![Step::Image(Sight::of("abc".into())), Step::Image(timed), Step::Wait(40)];
        eframe::set_value(&mut kept, "steps", &steps);
        assert_eq!(eframe::get_value::<Vec<Step>>(&kept, "steps"), Some(steps), "{:?}", kept.0);
        // As a library from before a picture step had times holds one: were it not read, the library would be lost.
        kept.0.insert("old".into(), r#"[image("abc"),wait(40)]"#.into());
        assert_eq!(eframe::get_value::<Vec<Step>>(&kept, "old"), Some(vec![Step::Image(Sight::of("abc".into())), Step::Wait(40)]));
    }

    #[test]
    fn a_key_starts_one_macro_at_a_time() {
        let make = |name: &str, trigger: &str, enabled| Macro { name: name.into(), trigger: trigger.into(), enabled, ..Macro::default() };
        let mut macros = vec![make("Infinite Slides", "Mouse4", true), make("Crouch", "Mouse5", true), make("Double jump", "Mouse4", true)];
        let said = one_per_key(&mut macros, 2);
        assert_eq!(said.as_deref(), Some("Infinite Slides switched off: Mouse4 starts Double jump now."));
        assert_eq!(macros.iter().map(|m| m.enabled).collect::<Vec<_>>(), [false, true, true]);
        // Nothing to say when the key is its own, or the macro is off.
        assert_eq!(one_per_key(&mut macros, 1), None);
        assert_eq!(one_per_key(&mut macros, 0), None);
    }

    #[test]
    fn the_maker_says_what_is_missing() {
        let crouch = [Bind { action: "Crouch".into(), key: "LeftControl".into(), input: Input::named("LControl") }];
        let mut m = Macro::default();
        assert_eq!(draft_problem(&m, &crouch, true).as_deref(), Some("Give it a name."));
        m.name = "Slide".into();
        assert_eq!(draft_problem(&m, &crouch, true).as_deref(), Some("Pick the key that fires it."));
        m.trigger = "Mouse5".into();
        assert_eq!(draft_problem(&m, &crouch, true).as_deref(), Some("Add a step."));
        m.steps = vec![Step::Tap("@Crouch".into()), Step::Wait(20)];
        assert_eq!(draft_problem(&m, &crouch, true), None);
        assert!(draft_problem(&m, &[], true).is_some_and(|why| why.starts_with("Needs your Crouch key")));
        // Snap tap needs two keys, and no key to start it.
        let snap = Macro { name: "Snap".into(), mode: Mode::Snap, steps: vec![Step::Tap("A".into())], ..Macro::default() };
        assert!(draft_problem(&snap, &crouch, true).is_some_and(|why| why.starts_with("Snap tap takes two keys")));
        assert_eq!(draft_problem(&Macro { steps: vec![Step::Tap("A".into()), Step::Tap("D".into())], ..snap }, &crouch, true), None);
        // A Discovery macro being changed needs neither a key of its own nor the admin's binds.
        let listed = Macro { trigger: String::new(), ..m.clone() };
        assert_eq!(draft_problem(&listed, &[], false), None);
        m.mode = Mode::Hold;
        m.steps.pop();
        assert_eq!(draft_problem(&m, &crouch, true).as_deref(), Some("A repeating macro needs waits adding up to 5 ms or more, or an input limit."));
        assert!(draft_problem(&Macro { trigger: String::new(), ..m }, &[], false).is_some_and(|why| why.starts_with("A repeating macro")));
    }

    #[test]
    fn pinned_macros_come_first_in_the_order_they_had() {
        let make = |pinned| Macro { pinned, ..Macro::default() };
        assert_eq!(pinned_first(&[make(false), make(true), make(false), make(true)]), [1, 3, 0, 2]);
        assert_eq!(pinned_first(&[make(false), make(false)]), [0, 1]);
    }

    #[test]
    fn a_carried_step_takes_the_place_it_has_passed() {
        let middles = [50.0, 150.0, 250.0];
        assert_eq!([place(120.0, 1, &middles), place(49.0, 1, &middles), place(251.0, 1, &middles)], [1, 0, 2]);
        // There is nowhere past either end.
        assert_eq!([place(-40.0, 0, &middles), place(900.0, 2, &middles), place(10.0, 0, &[50.0])], [0, 2, 0]);
        // Every key drawn on the keyboard is one Lore knows.
        let drawn = BOARD.iter().flat_map(|row| row.iter()).map(|key| key.0);
        assert_eq!(drawn.filter(|name| !name.is_empty() && Input::named(name).is_none()).collect::<Vec<_>>(), Vec::<&str>::new());
        // No row is wider than the 15 keys of the main block, a gap, and the 3 beside it.
        assert!(BOARD.iter().all(|row| (15.0..=18.5).contains(&row.iter().map(|key| key.2).sum::<f32>())));
    }

    #[test]
    fn a_step_keeps_its_key_when_it_changes_kind() {
        assert_eq!(with_kind(&Step::Tap("@Jump".into()), 1), Step::Down("@Jump".into()));
        assert_eq!(with_kind(&Step::Wait(40), 0), Step::Tap("Space".into()));
        assert!((0..kinds().len()).all(|n| kind_of(&with_kind(&Step::Wait(1), n)) == n));
    }
}
