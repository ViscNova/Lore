//! The Grind page's worker: AFK playtime farming in Rivals, picking a loadout each round and keeping busy in it.
//!
//! It picks one weapon from each of the four rows of the weapon menu (or the Random tile), looks down, and then
//! keeps the player moving: the Warper grind presses the secondary key and clicks both buttons, the Utility grind
//! presses the utility key, and Quick respawn presses Space. When the round's clock can be read, the end of the
//! round is waited for; otherwise the menu coming back is watched for. Every hour Auto rejoin leaves for a new
//! server, and every 15 minutes it looks for the grey screen or the memory-loss character of a server that died.
//!
//! Everything it reads off the screen is at a fixed place on a 1920 by 1080 main screen with Roblox full screen,
//! apart from the weapon grid, which the player calibrates. The page only reads `State` and hands over `Setup`:
//! the work happens on threads of its own, which keep going while the window is hidden in the tray.

use crate::look;
use crate::macros::Input;
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Keyboard, Mouse, Settings};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// How long a pick waits for the menu to be drawn before it starts, and between two picks.
const MENU_SETTLE: Duration = Duration::from_millis(1000);
const PICK_GAP: Duration = Duration::from_millis(60);
/// How far the camera is turned down, in mouse counts: far enough to be looking at the floor.
const LOOK_DOWN: i32 = 10_000;
/// From the round clock running out to the next round's weapon menu being ready to pick from.
const BETWEEN_ROUNDS: Duration = Duration::from_secs(48);
/// One whole game, from one round's start to the next one's: an 8 minute round and the time between.
pub const GAME: Duration = Duration::from_secs(8 * 60 + 48);
/// How long after a new round's pick the grinding starts, so the round has begun.
const GRIND_DELAY: Duration = Duration::from_secs(6);
/// How often Auto rejoin looks for a dead server, and how often it moves to a new one.
const CRASH_CHECK: Duration = Duration::from_secs(15 * 60);
const REJOIN: Duration = Duration::from_secs(60 * 60);
/// How long a new server gets to load before Join is pressed.
const JOIN_WAIT: Duration = Duration::from_secs(20);
/// How often the loops press their keys.
const LOOK_EVERY: Duration = Duration::from_millis(500);
const UTILITY_EVERY: Duration = Duration::from_millis(300);
const RESPAWN_EVERY: Duration = Duration::from_millis(150);
/// The Warper grind's pause after its secondary key, before the left click, and after the right click.
const WARPER_KEY_GAP: Duration = Duration::from_millis(40);
const WARPER_REST: Duration = Duration::from_millis(60);
/// The wait between the left and the right click as it starts out, and the most and least it can be set to.
pub const WARPER_DELAY_DEFAULT: u32 = 150;
pub const WARPER_DELAY_RANGE: std::ops::RangeInclusive<u32> = 50..=1500;
/// The key that always stops a grind, whichever stop key is set.
pub const PANIC_KEY: &str = "F8";

/// Where the round clock is on the screen: left, top, width, height.
const CLOCK: [i32; 4] = [909, 16, 101, 47];
/// Where the contract of the weapon in hand shows, at the left of the screen: its name over a line for each goal.
/// It stops short of the rewards at its right, whose names would otherwise be read as well.
const CONTRACT: [i32; 4] = [10, 400, 298, 200];
/// How long a weapon's contract takes to show after the weapon is taken out.
const CONTRACT_SETTLE: Duration = Duration::from_millis(900);
/// The row of the four loadout tabs at the top of the weapon menu: the tab being picked from is white.
const TAB_Y: i32 = 295;
/// The places a dead server's screen is sampled at.
const SAMPLE_X: [i32; 5] = [100, 500, 960, 1400, 1800];
const SAMPLE_Y: [i32; 5] = [100, 300, 540, 800, 1000];

/// The four rows of the weapon menu, in the order they are picked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    Primary,
    Secondary,
    Melee,
    Utility,
}

impl Category {
    pub const ALL: [Category; 4] = [Category::Primary, Category::Secondary, Category::Melee, Category::Utility];

    pub fn name(self) -> &'static str {
        match self {
            Category::Primary => "Primary",
            Category::Secondary => "Secondary",
            Category::Melee => "Melee",
            Category::Utility => "Utility",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }

    /// The category's weapons in the order the game lays them out, after the Random tile.
    pub fn weapons(self) -> &'static [&'static str] {
        match self {
            Category::Primary => &[
                "Distortion",
                "Permafrost",
                "Energy Rifle",
                "Flamethrower",
                "Grenade Launcher",
                "Minigun",
                "Paintball Gun",
                "Assault Rifle",
                "Bow",
                "Burst Rifle",
                "Crossbow",
                "Gunblade",
                "RPG",
                "Shotgun",
                "Sniper",
                "Wildcat",
            ],
            Category::Secondary => {
                &["Warper", "Energy Pistols", "Exogun", "Slingshot", "Daggers", "Flare Gun", "Handgun", "Revolver", "Shorty", "Spray", "Uzi"]
            }
            Category::Melee => &["Maul", "Spear", "Trowel", "Battle Axe", "Chainsaw", "Fists", "Katana", "Knife", "Riot Shield", "Scythe"],
            Category::Utility => &[
                "Grappler",
                "Medkit",
                "Subspace Tripmine",
                "Warpstone",
                "Flashbang",
                "Freeze Ray",
                "Grenade",
                "Holodome",
                "Jump Pad",
                "Molotov",
                "Satchel",
                "Smoke Grenade",
                "War Horn",
            ],
        }
    }

    /// Where its tab is along the top of the menu.
    fn tab_x(self) -> i32 {
        [800, 907, 1013, 1119][self.index()]
    }
}

/// The tile in front of every row of the menu, which picks one of the row for the player.
pub const RANDOM: &str = "Random";

/// Where the weapon grid is: the middle of the Random tile, and how far it is from one tile to the next across
/// and down. Calibrated by pointing at the Random tile and then at the tile diagonally below it.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Grid {
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
}

impl Default for Grid {
    fn default() -> Self {
        Grid { x: 640.0, y: 485.0, dx: 157.5, dy: 158.0 }
    }
}

impl Grid {
    /// The middle of tile `slot`, counting from the Random tile at 0, five to a row.
    pub fn spot(self, slot: usize) -> (i32, i32) {
        ((self.x + (slot % 5) as f32 * self.dx).round() as i32, (self.y + (slot / 5) as f32 * self.dy).round() as i32)
    }

    /// The grid from the middle of the Random tile and the middle of the one diagonally below it. None if the
    /// second is not clearly below and to the right of the first.
    pub fn from_points(random: (i32, i32), diagonal: (i32, i32)) -> Option<Grid> {
        let (dx, dy) = (diagonal.0 - random.0, diagonal.1 - random.1);
        (dx >= 50 && dy >= 50).then_some(Grid { x: random.0 as f32, y: random.1 as f32, dx: dx as f32, dy: dy as f32 })
    }
}

/// Everything the player sets on the Grind page. Kept with the rest of Lore's saved state.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Setup {
    /// The weapon picked in each category, or Random.
    pub picks: [String; 4],
    /// The weapons the player does not own, which the menu leaves out of the grid.
    pub unowned: Vec<String>,
    pub warper: bool,
    pub utility: bool,
    pub respawn: bool,
    /// Pick the loadout again each round.
    pub repeat: bool,
    pub rejoin: bool,
    /// Look at a tile's colour before picking it, and take Random when the weapon is banned.
    pub check_tiles: bool,
    /// Read the contracts of slot 4, and slot 2 with the Warper grind, each game and work out when they are done.
    pub contracts: bool,
    /// The Warper grind's wait between its left click and its right one, in milliseconds.
    pub warper_delay: u32,
    /// The keys, by Lore's names for them.
    pub start_key: String,
    pub stop_key: String,
    pub utility_key: String,
    pub secondary_key: String,
    pub grid: Grid,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            picks: [RANDOM; 4].map(String::from),
            unowned: Vec::new(),
            warper: false,
            utility: false,
            respawn: false,
            repeat: false,
            rejoin: false,
            check_tiles: false,
            contracts: false,
            warper_delay: WARPER_DELAY_DEFAULT,
            start_key: "F6".into(),
            stop_key: "RightBracket".into(),
            utility_key: "G".into(),
            secondary_key: "2".into(),
            grid: Grid::default(),
        }
    }
}

/// The four keys the page sets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyRole {
    Start,
    Stop,
    Utility,
    Secondary,
}

impl KeyRole {
    pub const ALL: [KeyRole; 4] = [KeyRole::Start, KeyRole::Stop, KeyRole::Utility, KeyRole::Secondary];

    pub fn name(self) -> &'static str {
        match self {
            KeyRole::Start => "Start",
            KeyRole::Stop => "Stop",
            KeyRole::Utility => "Utility",
            KeyRole::Secondary => "Secondary",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            KeyRole::Start => "Starts the grind from anywhere, Roblox included.",
            KeyRole::Stop => "Stops it from anywhere. F8 always stops it too.",
            KeyRole::Utility => "Your utility key in Rivals, pressed by Utility grind.",
            KeyRole::Secondary => "Your secondary weapon key in Rivals, pressed by Warper grind.",
        }
    }
}

impl Setup {
    pub fn key(&self, role: KeyRole) -> &str {
        match role {
            KeyRole::Start => &self.start_key,
            KeyRole::Stop => &self.stop_key,
            KeyRole::Utility => &self.utility_key,
            KeyRole::Secondary => &self.secondary_key,
        }
    }

    /// Gives `role` the key `input`, or says why it cannot have it.
    pub fn set_key(&mut self, role: KeyRole, input: Input) -> Result<(), String> {
        let name = input.name();
        match role {
            KeyRole::Start | KeyRole::Stop => {
                let other = if role == KeyRole::Start { &self.stop_key } else { &self.start_key };
                if matches!(input, Input::Mouse(0 | 1)) {
                    return Err("Left and right click are needed in the game. Pick another key.".into());
                }
                if name.eq_ignore_ascii_case(other) {
                    return Err("The start and stop keys have to be different.".into());
                }
                if role == KeyRole::Start && name.eq_ignore_ascii_case(PANIC_KEY) {
                    return Err(format!("{PANIC_KEY} always stops the grind, so it cannot start it."));
                }
            }
            KeyRole::Utility | KeyRole::Secondary if !input.presses() => return Err(format!("Lore cannot press {name}. Pick another key.")),
            _ => {}
        }
        let slot = match role {
            KeyRole::Start => &mut self.start_key,
            KeyRole::Stop => &mut self.stop_key,
            KeyRole::Utility => &mut self.utility_key,
            KeyRole::Secondary => &mut self.secondary_key,
        };
        *slot = name.into();
        Ok(())
    }

    pub fn owns(&self, weapon: &str) -> bool {
        weapon == RANDOM || !self.unowned.iter().any(|w| w == weapon)
    }

    /// The tiles of a category's grid as the menu shows them: Random, then the weapons owned, in the game's order.
    pub fn tiles(&self, category: Category) -> Vec<&'static str> {
        std::iter::once(RANDOM).chain(category.weapons().iter().copied().filter(|w| self.owns(w))).collect()
    }

    /// What the category's list offers: Random, then the weapons owned by name.
    pub fn choices(&self, category: Category) -> Vec<&'static str> {
        let mut owned: Vec<&str> = category.weapons().iter().copied().filter(|w| self.owns(w)).collect();
        owned.sort_unstable();
        std::iter::once(RANDOM).chain(owned).collect()
    }

    /// The weapon to pick in a category: the one chosen, unless it is no longer owned.
    pub fn pick(&self, category: Category) -> &str {
        let chosen = self.picks[category.index()].as_str();
        if self.tiles(category).contains(&chosen) { chosen } else { RANDOM }
    }

    /// Where `weapon`'s tile is on the screen. None if it is not in the category's grid.
    pub fn position(&self, category: Category, weapon: &str) -> Option<(i32, i32)> {
        self.tiles(category).iter().position(|w| *w == weapon).map(|slot| self.grid.spot(slot))
    }

    /// Owns or gives up a weapon. A pick that is given up goes back to Random.
    pub fn set_owned(&mut self, weapon: &str, owned: bool) {
        self.unowned.retain(|w| w != weapon);
        if !owned {
            self.unowned.push(weapon.into());
            for pick in &mut self.picks {
                if pick == weapon {
                    *pick = RANDOM.into();
                }
            }
        }
    }
}

/// The seconds left on the round clock, from what the reader saw there: "2:57", "0 : 45", "O:09".
pub fn read_clock(text: &str) -> Option<u32> {
    let text: Vec<char> = text.chars().map(|c| if c == 'O' { '0' } else { c }).collect();
    let digit = |c: Option<&char>| c.and_then(|c| c.to_digit(10));
    (0..text.len()).find_map(|start| {
        let minutes = digit(text.get(start))?;
        let mut at = start + 1;
        let skip_spaces = |at: &mut usize| {
            while text.get(*at).is_some_and(|c| c.is_whitespace()) {
                *at += 1;
            }
        };
        skip_spaces(&mut at);
        if text.get(at).is_some_and(|c| matches!(c, ':' | '.' | ';' | ',')) {
            at += 1;
        }
        skip_spaces(&mut at);
        let (tens, ones) = (digit(text.get(at))?, digit(text.get(at + 1))?);
        Some(minutes * 60 + tens * 10 + ones)
    })
}

/// What colour a tile's edge is, as far as telling tiles apart goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shade {
    Black,
    Red,
    Gold,
    Purple,
    Grey,
    Other,
}

pub fn shade([r, g, b]: [u8; 3]) -> Shade {
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    if hi < 45 {
        Shade::Black
    } else if r > 190 && g < 95 && b < 95 {
        Shade::Red
    } else if r > 170 && g > 130 && b < 100 && r >= g {
        Shade::Gold
    } else if b > 140 && b as i32 > r as i32 + 40 && g < 115 {
        Shade::Purple
    } else if hi - lo <= 24 && hi <= 190 {
        Shade::Grey
    } else {
        Shade::Other
    }
}

/// The colour a weapon's tile has.
pub fn rarity(weapon: &str) -> Shade {
    const PURPLE: [&str; 4] = ["Distortion", "Permafrost", "Warper", "Grappler"];
    const GOLD: [&str; 14] = [
        "Energy Rifle",
        "Flamethrower",
        "Grenade Launcher",
        "Minigun",
        "Paintball Gun",
        "Energy Pistols",
        "Exogun",
        "Slingshot",
        "Maul",
        "Spear",
        "Trowel",
        "Medkit",
        "Subspace Tripmine",
        "Warpstone",
    ];
    if weapon == RANDOM {
        Shade::Black
    } else if PURPLE.contains(&weapon) {
        Shade::Purple
    } else if GOLD.contains(&weapon) {
        Shade::Gold
    } else {
        Shade::Grey
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tile {
    Ok,
    Banned,
    Mismatch,
}

/// What six samples round a tile's edge say about it: red for a weapon banned this round, its own colour for
/// the weapon expected, and black for a tile not drawn yet.
pub fn tile_verdict(weapon: &str, samples: &[Shade]) -> Tile {
    let count = |shade: Shade| samples.iter().filter(|s| **s == shade).count();
    let expected = rarity(weapon);
    if count(Shade::Red) >= 3 {
        Tile::Banned
    } else if (count(Shade::Black) >= 5 && expected != Shade::Black) || count(expected) >= 3 {
        Tile::Ok
    } else {
        Tile::Mismatch
    }
}

/// Where round a tile's middle its edge is sampled.
const TILE_SAMPLES: [(i32, i32); 6] = [(-54, -30), (54, -30), (-54, 0), (54, 0), (-54, 30), (54, 30)];

fn is_white([r, g, b]: [u8; 3]) -> bool {
    r > 235 && g > 235 && b > 235
}

/// Whether the weapon menu is up: one of its tabs is lit, its dark panel is behind the grid, and the Random
/// tile's middle is not black.
pub fn menu_open(pixel: impl Fn(i32, i32) -> Option<[u8; 3]>) -> bool {
    let lit = Category::ALL.iter().any(|c| pixel(c.tab_x(), TAB_Y).is_some_and(is_white));
    let dark = [(595, 440), (690, 535)].iter().all(|&(x, y)| pixel(x, y).is_some_and(|[r, g, b]| r <= 50 && g <= 50 && b <= 50));
    let tile = pixel(640, 520).is_some_and(|[r, g, b]| r as u32 + g as u32 + b as u32 >= 120);
    lit && dark && tile
}

/// Where the health bar is along the bottom of the screen: its dark frame, and the first stretch of the bar, which
/// is coloured for as long as the player has any health.
const HEALTH_Y: i32 = 1048;
const HEALTH_FRAME_X: i32 = 770;
const HEALTH_X: [i32; 5] = [790, 800, 810, 820, 830];

/// Whether the player is already in the match with a loadout: the health bar is up at the bottom middle.
pub fn in_match(pixel: impl Fn(i32, i32) -> Option<[u8; 3]>) -> bool {
    let spread = |[r, g, b]: [u8; 3]| (r.max(g).max(b), r.min(g).min(b));
    let frame = pixel(HEALTH_FRAME_X, HEALTH_Y).is_some_and(|rgb| spread(rgb).0 < 50);
    let filled = HEALTH_X.iter().filter(|&&x| pixel(x, HEALTH_Y).map(spread).is_some_and(|(hi, lo)| hi >= 150 && hi - lo >= 100)).count();
    frame && filled >= 4
}

/// Why the server looks dead, if it does, and what was measured either way. A grey screen is one flat grey all
/// over; the memory-loss character is a lot of its gold in the bottom left quarter.
pub fn dead_server(pixel: impl Fn(i32, i32) -> Option<[u8; 3]>) -> (Option<&'static str>, String) {
    let (mut flat, mut low, mut high, mut total, mut count) = (true, 255u8, 0u8, 0u32, 0u32);
    for y in SAMPLE_Y {
        for x in SAMPLE_X {
            let Some(rgb @ [r, _, _]) = pixel(x, y) else { return (None, "no screen access".into()) };
            let (hi, lo) = (rgb.iter().max().unwrap(), rgb.iter().min().unwrap());
            if hi - lo > 14 {
                flat = false;
            }
            (low, high, total, count) = (low.min(r), high.max(r), total + r as u32, count + 1);
        }
    }
    let average = total as f32 / count as f32;
    let grey = flat && high - low <= 16 && (40.0..=215.0).contains(&average);
    let mut gold = 0;
    for y in (560..1070).step_by(16) {
        for x in (0..620).step_by(16) {
            if pixel(x, y).is_some_and(|[r, g, b]| r >= 210 && (150..=225).contains(&g) && b <= 115 && r as i32 - b as i32 >= 100) {
                gold += 1;
            }
        }
    }
    let detail = format!("grey spread {}, gold spots {gold}", high - low);
    let reason = if grey {
        Some("grey screen")
    } else if gold >= 30 {
        Some("memory-loss character")
    } else {
        None
    };
    (reason, detail)
}

/// A picture of the whole main screen, to sample many pixels from at once.
struct Screen {
    width: i32,
    height: i32,
    bgra: Vec<u8>,
}

impl Screen {
    fn take() -> Option<Screen> {
        let (width, height) = Enigo::new(&Settings::default()).ok()?.main_display().ok()?;
        Some(Screen { width, height, bgra: look::grab(0, 0, width, height)? })
    }

    fn at(&self, x: i32, y: i32) -> Option<[u8; 3]> {
        if !(0..self.width).contains(&x) || !(0..self.height).contains(&y) {
            return None;
        }
        let i = (y * self.width + x) as usize * 4;
        Some([self.bgra[i + 2], self.bgra[i + 1], self.bgra[i]])
    }
}

/// One pixel of the screen.
fn pixel(x: i32, y: i32) -> Option<[u8; 3]> {
    look::grab(x, y, 1, 1).map(|bgra| [bgra[2], bgra[1], bgra[0]])
}

/// Where the pointer is on the screen.
pub fn pointer() -> Option<(i32, i32)> {
    Enigo::new(&Settings::default()).ok()?.location().ok()
}

/// What the page shows of a grind.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Phase {
    #[default]
    Idle,
    Selecting,
    /// Picked, and waiting for the round to start before grinding.
    Starting,
    Grinding,
    MatchOver,
    Rejoining,
    /// Taking weapons out to read their contracts.
    Reading,
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub phase: Phase,
    pub text: String,
    /// Whether `text` says something went wrong.
    pub bad: bool,
    /// When the round clock runs out, when it was read.
    pub round_end: Option<Instant>,
    /// When the grind was started, and how many loadouts it has picked.
    pub since: Option<Instant>,
    pub picks: u32,
    /// Whether a test or a preview is going on.
    pub busy: bool,
    /// When the next loadout is picked, while waiting out the time between rounds.
    pub next_pick: Option<Instant>,
    /// The contracts being followed, a slot at a time.
    pub contracts: Vec<Tracked>,
}

struct Shared {
    setup: Mutex<Setup>,
    state: Mutex<State>,
    on: AtomicBool,
    /// Goes up whenever a grind is stopped, so that whatever it was doing notices and gives up.
    run: AtomicU64,
    /// Whether the start and stop keys are left alone, while the page waits for a key to be pressed.
    keys_paused: AtomicBool,
    quit: AtomicBool,
}

impl Shared {
    fn setup(&self) -> Setup {
        self.setup.lock().unwrap().clone()
    }

    fn phase(&self) -> Phase {
        self.state.lock().unwrap().phase
    }

    fn say(&self, text: impl Into<String>, bad: bool) {
        let mut state = self.state.lock().unwrap();
        state.text = text.into();
        state.bad = bad;
    }

    fn set_phase(&self, phase: Phase, text: &str) {
        let mut state = self.state.lock().unwrap();
        state.phase = phase;
        state.text = text.into();
        state.bad = false;
    }

    fn alive(&self, run: u64) -> bool {
        self.on.load(Relaxed) && self.run.load(Relaxed) == run && !self.quit.load(Relaxed)
    }

    /// Waits for `time` in short naps. False if the grind `run` was stopped meanwhile.
    fn nap(&self, time: Duration, run: u64) -> bool {
        let until = Instant::now() + time;
        while self.alive(run) {
            let Some(left) = until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else { return true };
            thread::sleep(left.min(Duration::from_millis(10)));
        }
        false
    }
}

/// The grind going on in the background, and the keys that start and stop it.
pub struct Grinder {
    shared: Arc<Shared>,
}

impl Grinder {
    pub fn new(setup: Setup) -> Grinder {
        let shared = Arc::new(Shared {
            setup: Mutex::new(setup),
            state: Mutex::new(State { text: "Ready when you are.".into(), ..State::default() }),
            on: AtomicBool::new(false),
            run: AtomicU64::new(0),
            keys_paused: AtomicBool::new(false),
            quit: AtomicBool::new(false),
        });
        for job in [hotkeys as fn(Arc<Shared>), presses, warper] {
            let shared = shared.clone();
            thread::spawn(move || job(shared));
        }
        Grinder { shared }
    }

    pub fn set_setup(&self, setup: &Setup) {
        let mut mine = self.shared.setup.lock().unwrap();
        if *mine != *setup {
            *mine = setup.clone();
        }
    }

    pub fn state(&self) -> State {
        self.shared.state.lock().unwrap().clone()
    }

    pub fn running(&self) -> bool {
        self.shared.on.load(Relaxed)
    }

    pub fn pause_keys(&self, paused: bool) {
        self.shared.keys_paused.store(paused, Relaxed);
    }

    pub fn start(&self) {
        start(&self.shared);
    }

    pub fn stop(&self) {
        stop(&self.shared);
    }

    /// Reads the round clock and shows what it says.
    pub fn test_clock(&self) {
        self.test(|shared| match read_clock_on_screen() {
            Ok(seconds) => {
                let mut state = shared.state.lock().unwrap();
                state.round_end = Some(Instant::now() + Duration::from_secs(seconds as u64));
                (format!("Clock read: {}:{:02} left in the round.", seconds / 60, seconds % 60), false)
            }
            Err(why) => (format!("Could not read the round clock: {why}"), true),
        });
    }

    /// Looks at the screen for a dead server and says what it sees.
    pub fn test_screen(&self) {
        self.test(|_| match Screen::take() {
            None => ("Lore cannot see the screen on this computer.".into(), true),
            Some(screen) => match dead_server(|x, y| screen.at(x, y)) {
                (None, detail) => (format!("The screen looks normal ({detail})."), false),
                (Some(reason), detail) => (format!("Problem: {reason} ({detail})."), true),
            },
        });
    }

    /// Puts the pointer on each of a category's tiles in turn, to see that the grid lines up.
    pub fn preview(&self, category: Category) {
        self.test(move |shared| {
            let setup = shared.setup();
            let Ok(mut enigo) = Enigo::new(&Settings::default()) else { return ("Lore cannot move the pointer here.".into(), true) };
            for (slot, weapon) in setup.tiles(category).into_iter().enumerate() {
                if shared.on.load(Relaxed) || shared.quit.load(Relaxed) {
                    break;
                }
                let (x, y) = setup.grid.spot(slot);
                let _ = enigo.move_mouse(x, y, Coordinate::Abs);
                shared.say(format!("{}: {weapon}", category.name()), false);
                thread::sleep(Duration::from_millis(900));
            }
            (format!("Shown every {} tile.", category.name().to_lowercase()), false)
        });
    }

    /// Runs a test on a thread of its own, unless a grind or another test is going, and shows what it says.
    fn test(&self, job: impl FnOnce(&Shared) -> (String, bool) + Send + 'static) {
        let shared = self.shared.clone();
        {
            let mut state = shared.state.lock().unwrap();
            if state.busy || shared.on.load(Relaxed) {
                return;
            }
            state.busy = true;
            state.text = "Working on it…".into();
            state.bad = false;
        }
        thread::spawn(move || {
            let (text, bad) = job(&shared);
            if !shared.on.load(Relaxed) {
                shared.say(text, bad);
            }
            shared.state.lock().unwrap().busy = false;
        });
    }
}

impl Drop for Grinder {
    fn drop(&mut self) {
        self.shared.quit.store(true, Relaxed);
        stop(&self.shared);
    }
}

fn start(shared: &Arc<Shared>) {
    if shared.on.swap(true, Relaxed) {
        return;
    }
    let run = shared.run.fetch_add(1, Relaxed) + 1;
    {
        let mut state = shared.state.lock().unwrap();
        *state = State { since: Some(Instant::now()), ..State::default() };
    }
    let shared = shared.clone();
    thread::spawn(move || {
        if let Err(why) = grind(&shared, run)
            && shared.alive(run)
        {
            stop(&shared);
            shared.say(format!("The grind stopped: {why}"), true);
        }
    });
}

fn stop(shared: &Shared) {
    shared.run.fetch_add(1, Relaxed);
    if shared.on.swap(false, Relaxed) {
        let mut state = shared.state.lock().unwrap();
        state.phase = Phase::Idle;
        state.round_end = None;
        state.since = None;
        state.text = "Stopped. Ready when you are.".into();
        state.bad = false;
    }
}

/// How the end of a round is found.
enum End {
    /// The clock was read: the round is over at this time.
    At(Instant),
    /// It was not: the menu coming back is watched for.
    Watch,
    /// Neither Repeat loadout nor Auto rejoin is on, so the grind goes on through every round.
    Never,
}

/// The grind itself, from the first pick until it is stopped.
fn grind(shared: &Shared, run: u64) -> Result<(), String> {
    let mut enigo = Enigo::new(&Settings::default()).map_err(|why| format!("Lore cannot press keys here ({why})"))?;
    let setup = shared.setup();
    let now = Instant::now();
    let (mut rejoin_at, mut check_at) = (setup.rejoin.then(|| now + REJOIN), setup.rejoin.then(|| now + CRASH_CHECK));
    // Whether the menu is up to pick from, and when the grinding may start, if not at once.
    let (mut pick, mut grind_from) = (true, None::<Instant>);
    'round: loop {
        let setup = shared.setup();
        shared.set_phase(Phase::Selecting, "Selecting loadout…");
        if focus_roblox() && !shared.nap(Duration::from_millis(300), run) {
            return Ok(());
        }
        // Already playing with a loadout, as when the grind is started mid-match: nothing to pick, and the
        // contracts are left until the next game, as a game cut short would throw the averages out.
        let mut mid_game = false;
        // Started (or rejoined) with no weapon menu up is taken as mid game too.
        if pick && !menu_open(pixel) && (in_match(pixel) || grind_from.is_none()) {
            shared.say("Already in a game, so picking is skipped.", false);
            (pick, mid_game) = (false, true);
        }
        if pick {
            if !shared.nap(MENU_SETTLE, run) {
                return Ok(());
            }
            for (i, category) in Category::ALL.into_iter().enumerate() {
                let weapon = setup.pick(category);
                if !wait_for_tab(shared, run, category, Duration::from_millis(1200)) {
                    return Ok(());
                }
                let mut at = setup.position(category, weapon).ok_or_else(|| format!("{weapon} is not in the {} grid", category.name()))?;
                if setup.check_tiles && weapon != RANDOM {
                    let mut verdict = check_tile(weapon, at);
                    if verdict != Tile::Ok {
                        if !shared.nap(Duration::from_millis(350), run) {
                            return Ok(());
                        }
                        verdict = check_tile(weapon, at);
                    }
                    if verdict == Tile::Banned {
                        shared.say(format!("{weapon} is banned, picking Random"), false);
                        at = setup.grid.spot(0);
                    }
                }
                for _ in 0..2 {
                    click_weapon(&mut enigo, at);
                    let next = Category::ALL.get(i + 1);
                    if next.is_none_or(|next| wait_for_tab(shared, run, *next, Duration::from_millis(700))) {
                        break;
                    }
                }
                if !shared.nap(PICK_GAP, run) {
                    return Ok(());
                }
            }
            shared.state.lock().unwrap().picks += 1;
        }
        nudge(&mut enigo, 0, LOOK_DOWN);
        if !shared.nap(Duration::from_millis(250), run) {
            return Ok(());
        }
        shared.set_phase(Phase::Starting, "Loadout picked. Waiting for the round to start…");

        // How the round's end will be found. A clock under 20 seconds just after a pick is the last round's.
        let tracking_later = setup.contracts && mid_game;
        let clock = if setup.repeat || setup.rejoin || tracking_later {
            let began = Instant::now();
            let shortest = if grind_from.is_some_and(|from| began < from) { 20 } else { 1 };
            match read_clock_on_screen() {
                Ok(seconds) if (shortest..=600).contains(&seconds) => {
                    let out = began + Duration::from_secs(seconds as u64);
                    shared.state.lock().unwrap().round_end = Some(out);
                    Some(out)
                }
                _ => None,
            }
        } else {
            None
        };
        let end = match clock {
            _ if !(setup.repeat || setup.rejoin) => End::Never,
            Some(out) => End::At(out),
            None => End::Watch,
        };
        if let Some(from) = grind_from
            && !shared.nap(from.saturating_duration_since(Instant::now()), run)
        {
            return Ok(());
        }
        // Each game's contracts are read as it starts, and a game later when no new round starts meanwhile.
        let mut read_at = Some(Instant::now() + GAME);
        // Started mid game, the clock is looked at again until it can be read, to know when the next game starts.
        let mut clock_again = None;
        if tracking_later {
            // The first reading is taken once the next game is under way, never in the middle of this one.
            read_at = clock.map(|out| out + BETWEEN_ROUNDS + GRIND_DELAY);
            if read_at.is_none() {
                clock_again = Some(Instant::now() + Duration::from_secs(10));
            }
        } else if setup.contracts && !read_contracts(shared, run, &mut enigo, &setup) {
            return Ok(());
        }
        let grinding = if tracking_later { "Grinding. Contracts start from the next game." } else { "Grinding. Press your stop key to stop." };
        shared.set_phase(Phase::Grinding, grinding);

        // Watching the menu: since when it has been shut, and since when it has been up again.
        let (mut shut_since, mut open_since) = (None::<Instant>, None::<Instant>);
        let mut looked = Instant::now();
        loop {
            if !shared.nap(Duration::from_millis(100), run) {
                return Ok(());
            }
            let now = Instant::now();
            if let Some(at) = check_at.filter(|at| now >= *at) {
                check_at = Some(at + CRASH_CHECK);
                if let Some((Some(reason), _)) = Screen::take().map(|screen| dead_server(|x, y| screen.at(x, y))) {
                    shared.say(format!("Server problem ({reason}). Leaving…"), true);
                    rejoin_at = Some(now);
                }
            }
            if rejoin_at.is_some_and(|at| now >= at) {
                let Some(seen) = rejoin(shared, run, &mut enigo) else { return Ok(()) };
                (pick, grind_from) = (seen, None);
                rejoin_at = Some(Instant::now() + REJOIN);
                continue 'round;
            }
            match end {
                End::At(at) if now >= at => {
                    // The next round's menu is ready a set time after the clock runs out, so it is waited for
                    // by the clock rather than looked for.
                    let next = at + BETWEEN_ROUNDS;
                    shared.set_phase(Phase::MatchOver, "Round over. Picking the next loadout when the menu is ready…");
                    {
                        let mut state = shared.state.lock().unwrap();
                        state.round_end = None;
                        state.next_pick = Some(next);
                    }
                    let waited = shared.nap(next.saturating_duration_since(Instant::now()), run);
                    shared.state.lock().unwrap().next_pick = None;
                    if !waited {
                        return Ok(());
                    }
                    (pick, grind_from) = (true, Some(Instant::now() + GRIND_DELAY));
                    continue 'round;
                }
                _ if clock_again.is_some_and(|at| now >= at) => {
                    clock_again = Some(now + Duration::from_secs(10));
                    if let Ok(seconds @ 1..=600) = read_clock_on_screen() {
                        let out = Instant::now() + Duration::from_secs(seconds as u64);
                        (read_at, clock_again) = (Some(out + BETWEEN_ROUNDS + GRIND_DELAY), None);
                    }
                }
                _ if setup.contracts && read_at.is_some_and(|at| now >= at) => {
                    read_at = Some(now + GAME);
                    if matches!(end, End::Never) {
                        shared.state.lock().unwrap().round_end = None;
                    }
                    if !read_contracts(shared, run, &mut enigo, &setup) {
                        return Ok(());
                    }
                    shared.set_phase(Phase::Grinding, "Grinding. Press your stop key to stop.");
                }
                End::Watch if looked.elapsed() >= Duration::from_millis(400) => {
                    looked = now;
                    if menu_open(pixel) {
                        let opened = *open_since.get_or_insert(now);
                        let back = shut_since.is_some_and(|shut| opened.duration_since(shut) >= Duration::from_secs(5));
                        if back && now.duration_since(opened) >= Duration::from_millis(2500) {
                            shared.set_phase(Phase::MatchOver, "The weapon menu is back. Picking again…");
                            if !shared.nap(Duration::from_millis(700), run) {
                                return Ok(());
                            }
                            (pick, grind_from) = (true, Some(Instant::now() + GRIND_DELAY));
                            continue 'round;
                        }
                    } else {
                        (open_since, shut_since) = (None, Some(now));
                    }
                }
                _ => {}
            }
        }
    }
}

/// Leaves the server and joins a new free-for-all one, through Roblox's menus at their places on a 1920 by 1080
/// screen. Whether the weapon menu came up once there; None if the grind was stopped on the way.
fn rejoin(shared: &Shared, run: u64, enigo: &mut Enigo) -> Option<bool> {
    shared.set_phase(Phase::Rejoining, "Rejoining a new server…");
    shared.state.lock().unwrap().round_end = None;
    focus_roblox();
    for key in ["Escape", "L", "Enter"] {
        tap(enigo, key, Duration::from_millis(40));
        shared.nap(Duration::from_millis(800), run).then_some(())?;
    }
    shared.nap(Duration::from_secs(8), run).then_some(())?;
    let steps: [((i32, i32), Duration); 3] =
        [((181, 1041), Duration::from_secs(3)), ((906, 257), Duration::from_secs(60)), ((966, 893), Duration::from_secs(2))];
    for (at, then) in steps {
        click_at(enigo, at);
        shared.nap(then, run).then_some(())?;
    }
    // Down the list of modes to free-for-all.
    let scrolling = Instant::now();
    while scrolling.elapsed() < Duration::from_secs(3) {
        let _ = enigo.scroll(1, Axis::Vertical);
        shared.nap(Duration::from_millis(100), run).then_some(())?;
    }
    click_at(enigo, (946, 778));
    shared.nap(JOIN_WAIT, run).then_some(())?;
    click_at(enigo, (1124, 756));
    shared.nap(Duration::from_secs(3), run).then_some(())?;
    shared.say("Joined. Waiting for the weapon menu…", false);
    let joined = Instant::now();
    let mut seen = false;
    while joined.elapsed() < Duration::from_secs(60) {
        if menu_open(pixel) {
            seen = true;
            break;
        }
        tap(enigo, "Space", Duration::from_millis(40));
        shared.nap(Duration::from_millis(150), run).then_some(())?;
    }
    if !seen {
        shared.say("No weapon menu (already picked?). Carrying on…", false);
    }
    shared.nap(Duration::from_millis(if seen { 1200 } else { 500 }), run).then_some(seen)
}

/// Waits up to `patience` for `category`'s tab to light up. False if the grind was stopped.
fn wait_for_tab(shared: &Shared, run: u64, category: Category, patience: Duration) -> bool {
    let from = Instant::now();
    while from.elapsed() < patience {
        if pixel(category.tab_x(), TAB_Y).is_some_and(is_white) {
            return true;
        }
        if !shared.nap(Duration::from_millis(15), run) {
            return false;
        }
    }
    shared.nap(Duration::from_millis(50), run)
}

fn check_tile(weapon: &str, (x, y): (i32, i32)) -> Tile {
    let samples: Vec<Shade> = TILE_SAMPLES.iter().filter_map(|(dx, dy)| pixel(x + dx, y + dy)).map(shade).collect();
    if samples.is_empty() { Tile::Ok } else { tile_verdict(weapon, &samples) }
}

/// Moves the mouse by `dx`, `dy` counts, as a hand moving it would. On Windows this is sent as a raw relative
/// move: enigo turns a relative move into a jump to a place on the screen, which a game that holds the pointer in
/// the middle can take as a move the other way, and the camera then looked up instead of down.
fn nudge(enigo: &mut Enigo, dx: i32, dy: i32) {
    #[cfg(windows)]
    {
        let _ = enigo;
        raw_mouse(0x0001, dx, dy);
    }
    #[cfg(not(windows))]
    let _ = enigo.move_mouse(dx, dy, Coordinate::Rel);
}

/// Presses or lets go of the left or right button. On Windows straight through `SendInput`, marked as Lore's own so
/// Lore's macros do not take it for the player's.
fn hold(enigo: &mut Enigo, button: Button, down: bool) {
    #[cfg(windows)]
    {
        let _ = enigo;
        let flags = match (button, down) {
            (Button::Right, true) => 0x0008,
            (Button::Right, false) => 0x0010,
            (_, true) => 0x0002,
            (_, false) => 0x0004,
        };
        send_mouse(flags);
    }
    #[cfg(not(windows))]
    let _ = enigo.button(button, if down { Direction::Press } else { Direction::Release });
}

/// One button event through `SendInput`, as games that read raw input see it the same as a real mouse's.
#[cfg(windows)]
fn send_mouse(flags: u32) {
    /// Windows' INPUT with its mouse half: the kind, then (aligned as a pointer is) the mouse event.
    #[repr(C)]
    struct Mouse {
        dx: i32,
        dy: i32,
        data: u32,
        flags: u32,
        time: u32,
        extra: usize,
    }
    #[repr(C)]
    struct Input {
        kind: u32,
        mouse: Mouse,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SendInput(count: u32, inputs: *const Input, size: i32) -> u32;
    }
    let input = Input { kind: 0, mouse: Mouse { dx: 0, dy: 0, data: 0, flags, time: 0, extra: enigo::EVENT_MARKER as usize } };
    let sent = unsafe { SendInput(1, &input, std::mem::size_of::<Input>() as i32) };
    // Should Windows turn it down, the older call still gets the click through.
    if sent == 0 {
        raw_mouse(flags, 0, 0);
    }
}

#[cfg(windows)]
fn raw_mouse(flags: u32, dx: i32, dy: i32) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn mouse_event(flags: u32, dx: i32, dy: i32, data: u32, extra: usize);
    }
    unsafe { mouse_event(flags, dx, dy, 0, enigo::EVENT_MARKER as usize) };
}

/// Clicks a button, held for `time`.
fn click_for(enigo: &mut Enigo, button: Button, time: Duration) {
    hold(enigo, button, true);
    thread::sleep(time);
    hold(enigo, button, false);
}

fn click(enigo: &mut Enigo, button: Button) {
    click_for(enigo, button, Duration::from_millis(45));
}

/// Clicks a weapon's tile, with the nudge Roblox needs to see the pointer arrive, then moves out of the way.
fn click_weapon(enigo: &mut Enigo, (x, y): (i32, i32)) {
    let _ = enigo.move_mouse(x, y, Coordinate::Abs);
    thread::sleep(Duration::from_millis(30));
    nudge(enigo, 2, 2);
    thread::sleep(Duration::from_millis(30));
    nudge(enigo, -2, -2);
    thread::sleep(Duration::from_millis(40));
    click(enigo, Button::Left);
    thread::sleep(Duration::from_millis(25));
    let _ = enigo.move_mouse(300, 540, Coordinate::Abs);
}

fn click_at(enigo: &mut Enigo, (x, y): (i32, i32)) {
    let _ = enigo.move_mouse(x, y, Coordinate::Abs);
    thread::sleep(Duration::from_millis(100));
    click_for(enigo, Button::Left, Duration::from_millis(80));
    thread::sleep(Duration::from_millis(200));
}

/// Presses the key or button with Lore's name `name` for `time`.
fn tap(enigo: &mut Enigo, name: &str, time: Duration) {
    let Some(input) = Input::named(name) else { return };
    let send = |enigo: &mut Enigo, direction| {
        let _ = match input {
            Input::Key(_) => enigo.raw(input.code(), direction),
            Input::Mouse(i @ (0 | 1)) => {
                hold(enigo, [Button::Left, Button::Right][i], direction == Direction::Press);
                Ok(())
            }
            Input::Mouse(i) => enigo.button([Button::Left, Button::Right, Button::Middle, Button::Back, Button::Forward][i], direction),
        };
    };
    send(enigo, Direction::Press);
    thread::sleep(time);
    send(enigo, Direction::Release);
}

/// Turns the camera to the floor, presses the utility key and presses Space, each as often as it is due.
fn presses(shared: Arc<Shared>) {
    let Ok(mut enigo) = Enigo::new(&Settings::default()) else { return };
    let mut due = [Instant::now(); 3];
    while !shared.quit.load(Relaxed) {
        thread::sleep(Duration::from_millis(10));
        let phase = shared.phase();
        if !shared.on.load(Relaxed) || matches!(phase, Phase::Idle | Phase::Selecting | Phase::Rejoining) {
            continue;
        }
        let setup = shared.setup();
        let busy = matches!(phase, Phase::Grinding | Phase::MatchOver);
        let now = Instant::now();
        if now >= due[0] {
            due[0] = now + LOOK_EVERY;
            nudge(&mut enigo, 0, LOOK_DOWN);
        }
        if busy && setup.utility && now >= due[1] {
            due[1] = now + UTILITY_EVERY;
            tap(&mut enigo, &setup.utility_key, Duration::from_millis(40));
        }
        if busy && setup.respawn && now >= due[2] {
            due[2] = now + RESPAWN_EVERY;
            tap(&mut enigo, "Space", Duration::from_millis(80));
        }
    }
}

/// Warper grind, over and over while grinding: the secondary key to have the Warper in hand, a left click, the set
/// wait, then a right click.
fn warper(shared: Arc<Shared>) {
    let Ok(mut enigo) = Enigo::new(&Settings::default()) else { return };
    let going = |shared: &Shared| shared.on.load(Relaxed) && shared.setup().warper && shared.phase() == Phase::Grinding;
    while !shared.quit.load(Relaxed) {
        if !going(&shared) {
            thread::sleep(Duration::from_millis(20));
            continue;
        }
        let setup = shared.setup();
        let delay = Duration::from_millis(setup.warper_delay.clamp(*WARPER_DELAY_RANGE.start(), *WARPER_DELAY_RANGE.end()) as u64);
        // Each step only while the grind is still on: (what to press, how long to hold it, how long to wait after).
        let steps = [
            (None, Duration::from_millis(25), WARPER_KEY_GAP),
            (Some(Button::Left), Duration::from_millis(50), delay),
            (Some(Button::Right), Duration::from_millis(50), WARPER_REST),
        ];
        for (button, time, then) in steps {
            if !going(&shared) {
                break;
            }
            match button {
                Some(button) => click_for(&mut enigo, button, time),
                None => tap(&mut enigo, &setup.secondary_key, time),
            }
            thread::sleep(then);
        }
    }
}

/// Watches the start, stop and panic keys, wherever the player is.
fn hotkeys(shared: Arc<Shared>) {
    #[cfg(not(windows))]
    let Some(device) = device_query::DeviceState::checked_new() else { return };
    let mut was = [false; 3];
    while !shared.quit.load(Relaxed) {
        thread::sleep(Duration::from_millis(15));
        let setup = shared.setup();
        let keys = [setup.start_key.as_str(), setup.stop_key.as_str(), PANIC_KEY].map(Input::named);
        #[cfg(not(windows))]
        let (held, buttons) = {
            use device_query::DeviceQuery;
            (device.get_keys(), device.get_mouse().button_pressed)
        };
        let down = keys.map(|key| {
            key.is_some_and(|key| {
                #[cfg(windows)]
                return key_down(key);
                #[cfg(not(windows))]
                key.is_down(&held, &buttons)
            })
        });
        let pressed: Vec<bool> = down.iter().zip(was).map(|(now, before)| *now && !before).collect();
        was = down;
        if shared.keys_paused.load(Relaxed) {
            continue;
        }
        if pressed[1] || pressed[2] {
            stop(&shared);
        } else if pressed[0] {
            start(&shared);
        }
    }
}

#[cfg(windows)]
fn key_down(key: Input) -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetAsyncKeyState(key: i32) -> i16;
    }
    // The top bit is set while the key is down, which makes the number negative.
    (unsafe { GetAsyncKeyState(key.vk()) }) < 0
}

/// Brings Roblox's window to the front. False if it is not open.
fn focus_roblox() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn FindWindowW(class: *const u16, title: *const u16) -> isize;
            fn SetForegroundWindow(window: isize) -> i32;
        }
        let title: Vec<u16> = "Roblox".encode_utf16().chain([0]).collect();
        let window = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        window != 0 && unsafe { SetForegroundWindow(window) } != 0
    }
    #[cfg(not(windows))]
    false
}

/// The script that reads text off the screen: it takes a piece of the screen, blows it up `S` times and hands it
/// to the text reader Windows has built in, writing what it read a line at a time (or ERROR: and why) to the file
/// named.
#[cfg(windows)]
const CLOCK_READER: &str = r#"param([string]$OutFile, [int]$X, [int]$Y, [int]$W, [int]$H, [int]$S)
try {
Add-Type -AssemblyName System.Drawing, System.Runtime.WindowsRuntime
$null = [Windows.Storage.StorageFile, Windows.Storage, ContentType=WindowsRuntime]
$null = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType=WindowsRuntime]
$null = [Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics, ContentType=WindowsRuntime]
$asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and
    $_.GetParameters()[0].ParameterType.Name -match '^IAsyncOperation.1$' })[0]
function Await($op, $type) {
    $task = $asTask.MakeGenericMethod($type).Invoke($null, @($op))
    $null = $task.Wait(5000)
    $task.Result
}
$shot = New-Object System.Drawing.Bitmap $W, $H
[System.Drawing.Graphics]::FromImage($shot).CopyFromScreen($X, $Y, 0, 0, $shot.Size)
$big = New-Object System.Drawing.Bitmap ($W * $S), ($H * $S)
$g = [System.Drawing.Graphics]::FromImage($big)
$g.InterpolationMode = 'HighQualityBicubic'
$g.DrawImage($shot, 0, 0, ($W * $S), ($H * $S))
$png = Join-Path $env:TEMP 'lore_grind_clock.png'
$big.Save($png, [System.Drawing.Imaging.ImageFormat]::Png)
$file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($png)) ([Windows.Storage.StorageFile])
$stream = Await ($file.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
$decoder = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
$bitmap = Await ($decoder.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
$engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()
$result = Await ($engine.RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])
$stream.Dispose()
Set-Content -Path $OutFile -Value (($result.Lines | ForEach-Object { $_.Text }) -join "`n")
} catch {
    Set-Content -Path $OutFile -Value ('ERROR: ' + $_.Exception.Message)
}
"#;

/// What the text reader Windows has built in reads in the piece of the screen `[left, top, width, height]`, blown
/// up `scale` times first, a line at a time; or why it could not be read.
fn read_screen(rect: [i32; 4], scale: i32) -> Result<String, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        let folder = std::env::temp_dir();
        let (script, out) = (folder.join("lore_grind_read.ps1"), folder.join("lore_grind_read.txt"));
        let _ = std::fs::remove_file(&out);
        std::fs::write(&script, CLOCK_READER).map_err(|why| format!("the reader could not be written ({why})"))?;
        let [x, y, w, h] = rect.map(|n| n.to_string());
        let ran = std::process::Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
            .arg(&out)
            .args([x, y, w, h, scale.to_string()])
            .creation_flags(NO_WINDOW)
            .status()
            .map_err(|why| format!("PowerShell could not run ({why})"))?;
        let text = std::fs::read_to_string(&out).map_err(|_| format!("the reader produced no result ({ran})"))?;
        let text = text.trim_start_matches('\u{feff}').trim();
        match text.strip_prefix("ERROR:") {
            Some(why) => Err(why.trim().into()),
            None => Ok(text.into()),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (rect, scale);
        Err("text can only be read off the screen on Windows".into())
    }
}

/// The seconds left on the round clock, or why it could not be read.
fn read_clock_on_screen() -> Result<u32, String> {
    let text = read_screen(CLOCK, 5)?;
    read_clock(&text).ok_or_else(|| format!("it saw \"{text}\" where the clock is"))
}

/// One goal of a weapon's contract: eliminations, or time played, in minutes.
#[derive(Clone, Debug, PartialEq)]
pub struct Goal {
    pub name: String,
    pub now: f64,
    pub target: f64,
    /// Whether it counts time played, in minutes, rather than a number of things done.
    pub time: bool,
}

/// What a weapon's contract said when it was read.
#[derive(Clone, Debug, PartialEq)]
pub struct Contract {
    pub weapon: String,
    pub goals: Vec<Goal>,
}

/// A time as the contracts write it, "2d 1h 15m", in minutes. None if it is not one.
pub fn read_duration(text: &str) -> Option<f64> {
    let mut minutes = 0.0;
    let mut found = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if !c.is_ascii_digit() {
            continue;
        }
        let mut number = c.to_digit(10)? as f64;
        while let Some(d) = chars.peek().and_then(|d| d.to_digit(10)) {
            number = number * 10.0 + d as f64;
            chars.next();
        }
        while chars.peek().is_some_and(|c| *c == ' ') {
            chars.next();
        }
        let unit = match chars.peek().map(|c| c.to_ascii_lowercase()) {
            Some('d') => 24.0 * 60.0,
            Some('h') => 60.0,
            Some('m') => 1.0,
            Some('s') => 1.0 / 60.0,
            _ => continue,
        };
        chars.next();
        minutes += number * unit;
        found = true;
    }
    found.then_some(minutes)
}

/// The whole number in `text`, read past the commas, dots and spaces that group its digits. None if it has none.
fn read_count(text: &str) -> Option<f64> {
    let digits: String =
        text.trim().chars().take_while(|c| c.is_ascii_digit() || matches!(c, ',' | '.' | ' ')).filter(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// A contract from what the text reader saw on its panel: the weapon's name on top, then a line such as
/// "Eliminations 296 / 1,000" or "Playtime 2d 1h 15m / 3d 0h 0m" for each goal. A goal's name the reader put on a
/// line of its own is taken from there, and what comes after the last goal (the rewards) is left alone. None if no
/// goal could be read.
pub fn read_contract(text: &str) -> Option<Contract> {
    let mut weapon = None::<String>;
    let mut goals = Vec::new();
    // Words alone on a line, waiting to be the weapon's name or the next goal's.
    let mut words = None::<String>;
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        match read_goal(line) {
            Some(mut goal) => {
                if let Some(name) = words.take()
                    && goal.name.is_empty()
                {
                    goal.name = name;
                }
                if goal.name.is_empty() {
                    goal.name = "Goal".into();
                }
                goals.push(goal);
            }
            None if line.contains('/') || line.chars().any(|c| c.is_ascii_digit()) => {}
            None if goals.is_empty() => {
                let line = line.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '.')).collect::<String>();
                let line = line.trim();
                if line.chars().filter(|c| c.is_alphabetic()).count() >= 2 {
                    if weapon.is_none() {
                        weapon = Some(line.to_owned());
                    } else {
                        words = Some(line.to_owned());
                    }
                }
            }
            None => words = Some(line.to_owned()),
        }
    }
    (!goals.is_empty()).then_some(Contract { weapon: weapon?, goals })
}

/// One goal's line, its name left empty when the line has none.
fn read_goal(line: &str) -> Option<Goal> {
    let (left, right) = line.split_once('/')?;
    if let (Some(now), Some(target)) = (read_duration(left), read_duration(right)) {
        return Some(Goal { name: "Playtime".into(), now, target, time: true });
    }
    // The count is the last number before the slash, and the name the words in front of it.
    let start = left.trim_end().rfind(|c: char| !(c.is_ascii_digit() || matches!(c, ',' | '.'))).map_or(0, |at| at + 1);
    let now = read_count(&left[start..])?;
    let target = read_count(right)?;
    let name: String = left[..start].chars().filter(|c| c.is_alphabetic() || *c == ' ').collect();
    let name = name.trim();
    Some(Goal { name: if name.len() >= 3 { name.into() } else { String::new() }, now, target, time: false })
}

/// How a goal is coming along: how much of it a game brings, and how many games and how long are left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Estimate {
    pub per_game: f64,
    pub games: u32,
    pub left: Duration,
}

/// From a goal read when the tracking began (`first`) and again `games` games later (`last`): the average over every
/// game since, which settles as more are played. None until it has moved.
pub fn estimate(first: &Goal, last: &Goal, games: u32) -> Option<Estimate> {
    let per_game = (last.now - first.now) / games as f64;
    if !(per_game > 0.0 && games > 0) {
        return None;
    }
    let games = ((last.target - last.now).max(0.0) / per_game).ceil() as u32;
    Some(Estimate { per_game, games, left: GAME * games })
}

/// A slot whose weapon's contract is being followed: the first reading since the weapon was in it, and the latest.
#[derive(Clone, Debug)]
pub struct Tracked {
    pub slot: u8,
    pub first: (Instant, Contract),
    pub last: (Instant, Contract),
    /// How many games apart the two readings are: one a game is taken.
    pub games: u32,
}

impl Tracked {
    /// Each goal with how it is coming along, once there is a second reading that shows it moving.
    pub fn goals(&self) -> Vec<(&Goal, Option<Estimate>)> {
        let first = &self.first.1.goals;
        self.last.1.goals.iter().map(|goal| (goal, first.iter().find(|g| g.name == goal.name).and_then(|g| estimate(g, goal, self.games)))).collect()
    }
}

/// Takes out the weapon in slot 4, and in slot 2 with the Warper grind, and reads each one's contract. The weapon
/// for the grind is in hand again after. False if the grind was stopped meanwhile.
fn read_contracts(shared: &Shared, run: u64, enigo: &mut Enigo, setup: &Setup) -> bool {
    shared.set_phase(Phase::Reading, "Reading your contracts…");
    let mut slots = vec![(4u8, "4".to_owned())];
    if setup.warper {
        slots.push((2, setup.secondary_key.clone()));
    }
    for (slot, key) in slots {
        tap(enigo, &key, Duration::from_millis(40));
        if !shared.nap(CONTRACT_SETTLE, run) {
            return false;
        }
        let read = read_screen(CONTRACT, 3);
        let now = Instant::now();
        match read.as_deref().map(read_contract) {
            Ok(Some(contract)) => {
                let mut state = shared.state.lock().unwrap();
                match state.contracts.iter_mut().find(|t| t.slot == slot) {
                    // The same weapon as before: a later reading. Another one starts over.
                    Some(tracked) if tracked.first.1.weapon == contract.weapon => {
                        tracked.last = (now, contract);
                        tracked.games += 1;
                    }
                    Some(tracked) => *tracked = Tracked { slot, first: (now, contract.clone()), last: (now, contract), games: 0 },
                    None => state.contracts.push(Tracked { slot, first: (now, contract.clone()), last: (now, contract), games: 0 }),
                }
                state.contracts.sort_by_key(|t| t.slot);
            }
            Ok(None) => shared.say(format!("Could not read the contract in slot {slot}."), true),
            Err(why) => shared.say(format!("Could not read the contract in slot {slot}: {why}"), true),
        }
    }
    // Back to the weapon the grind uses: the Warper's slot is already in hand, otherwise the first.
    if !setup.warper {
        tap(enigo, "1", Duration::from_millis(40));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_is_read_however_the_reader_spaces_it() {
        for (text, seconds) in [("2:57", Some(177)), ("0 : 45", Some(45)), ("O:09", Some(9)), ("Time 1.30", Some(90)), ("3 05", Some(185))] {
            assert_eq!(read_clock(text), seconds, "{text}");
        }
        assert_eq!(read_clock("ROUND"), None);
        assert_eq!(read_clock("7:"), None);
    }

    #[test]
    fn tiles_follow_the_games_order_and_skip_what_is_not_owned() {
        let mut setup = Setup::default();
        assert_eq!(setup.tiles(Category::Melee)[..3], [RANDOM, "Maul", "Spear"]);
        assert_eq!(setup.position(Category::Melee, RANDOM), Some((640, 485)));
        assert_eq!(setup.position(Category::Melee, "Spear"), Some((955, 485)));
        // The sixth tile starts the second row.
        assert_eq!(setup.position(Category::Melee, "Chainsaw"), Some((640, 643)));
        setup.picks[Category::Melee.index()] = "Fists".into();
        setup.set_owned("Maul", false);
        assert_eq!(setup.position(Category::Melee, "Spear"), Some((798, 485)));
        assert_eq!(setup.position(Category::Melee, "Maul"), None);
        assert_eq!(setup.pick(Category::Melee), "Fists");
        setup.set_owned("Fists", false);
        assert_eq!((setup.pick(Category::Melee), setup.picks[Category::Melee.index()].as_str()), (RANDOM, RANDOM));
        setup.set_owned("Maul", true);
        assert!(setup.owns("Maul") && !setup.owns("Fists"));
    }

    #[test]
    fn the_list_offers_random_then_weapons_by_name() {
        let choices = Setup::default().choices(Category::Secondary);
        assert_eq!(choices[..3], [RANDOM, "Daggers", "Energy Pistols"]);
        assert_eq!(choices.len(), Category::Secondary.weapons().len() + 1);
    }

    #[test]
    fn a_grid_is_calibrated_from_two_tiles() {
        assert_eq!(Grid::from_points((600, 400), (760, 560)), Some(Grid { x: 600.0, y: 400.0, dx: 160.0, dy: 160.0 }));
        assert_eq!(Grid::from_points((600, 400), (620, 560)), None);
        assert_eq!(Grid::from_points((600, 400), (500, 300)), None);
    }

    #[test]
    fn keys_are_checked_before_they_are_kept() {
        let mut setup = Setup::default();
        let key = |name| Input::named(name).unwrap();
        assert!(setup.set_key(KeyRole::Start, key("RightBracket")).is_err());
        assert!(setup.set_key(KeyRole::Start, key(PANIC_KEY)).is_err());
        assert!(setup.set_key(KeyRole::Stop, key("Mouse1")).is_err());
        assert!(setup.set_key(KeyRole::Start, key("F7")).is_ok());
        assert!(setup.set_key(KeyRole::Utility, key("Q")).is_ok());
        assert_eq!((setup.key(KeyRole::Start), setup.key(KeyRole::Utility)), ("F7", "Q"));
    }

    #[test]
    fn tiles_are_told_apart_by_their_edges() {
        assert_eq!(
            [shade([10, 10, 10]), shade([230, 40, 40]), shade([220, 170, 40]), shade([120, 60, 220]), shade([90, 95, 100])],
            [Shade::Black, Shade::Red, Shade::Gold, Shade::Purple, Shade::Grey]
        );
        assert_eq!(tile_verdict("Warper", &[Shade::Red; 6]), Tile::Banned);
        assert_eq!(tile_verdict("Warper", &[Shade::Purple, Shade::Purple, Shade::Purple, Shade::Other, Shade::Other, Shade::Other]), Tile::Ok);
        assert_eq!(tile_verdict("Warper", &[Shade::Black; 6]), Tile::Ok);
        assert_eq!(tile_verdict("Katana", &[Shade::Gold; 6]), Tile::Mismatch);
    }

    #[test]
    fn a_dead_server_is_seen_and_a_live_one_is_not() {
        let grey = |_, _| Some([120, 120, 120]);
        assert_eq!(dead_server(grey).0, Some("grey screen"));
        let gold = |x, y| Some(if x < 620 && y >= 560 { [230, 190, 60] } else { [20, 90, 200] });
        assert_eq!(dead_server(gold).0, Some("memory-loss character"));
        let game = |x: i32, y: i32| Some([30, (x % 200) as u8, (y % 200) as u8 + 40]);
        assert_eq!(dead_server(game).0, None);
        assert_eq!(dead_server(|_, _| None).0, None);
    }

    #[test]
    fn a_contract_is_read_off_its_panel() {
        let text = "Fists\nEliminations 296 / 1,000\n'time 2d 1h 15m / 3d 0h 0m\nGold\nChibi Fists";
        let contract = read_contract(text).unwrap();
        assert_eq!(contract.weapon, "Fists");
        assert_eq!(
            contract.goals,
            [
                Goal { name: "Eliminations".into(), now: 296.0, target: 1000.0, time: false },
                Goal { name: "Playtime".into(), now: (2.0 * 24.0 + 1.0) * 60.0 + 15.0, target: 3.0 * 24.0 * 60.0, time: true },
            ]
        );
        assert_eq!(read_contract("Gunblade\nEliminations 69/100").unwrap().goals[0].now, 69.0);
        assert_eq!(read_contract("nothing here"), None);
        // The goal's name on a line of its own, and the rewards' names after the goals, are not taken for the weapon.
        let split = read_contract("Fists\nEliminations\n296 / 1,000\nGold\nPlaytir 12h 12m / 1d 0h 0m\nChibi Fists").unwrap();
        assert_eq!(split.weapon, "Fists");
        assert_eq!(split.goals.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Eliminations", "Playtime"]);
        assert_eq!(read_duration("12h 12m"), Some(732.0));
        assert_eq!(read_duration("296"), None);
    }

    #[test]
    fn the_time_to_a_goal_is_worked_out_from_two_readings() {
        let goal = |now| Goal { name: "Eliminations".into(), now, target: 1000.0, time: false };
        let done = estimate(&goal(296.0), &goal(316.0), 2).unwrap();
        assert_eq!((done.per_game, done.games, done.left), (10.0, 69, GAME * 69));
        assert_eq!(estimate(&goal(296.0), &goal(296.0), 1), None);
        assert_eq!(estimate(&goal(296.0), &goal(300.0), 0), None);
    }

    #[test]
    fn the_health_bar_says_the_loadout_is_picked() {
        // As a screenshot of a match has it: a dark frame, then the bar, full or not.
        let bar = |left: [u8; 3]| {
            move |x, y| {
                Some(if y != HEALTH_Y {
                    [90, 90, 90]
                } else if x < 785 {
                    [19, 19, 22]
                } else {
                    left
                })
            }
        };
        assert!(in_match(bar([100, 255, 50])));
        assert!(in_match(bar([230, 60, 40])));
        assert!(!in_match(bar([90, 90, 90])));
        assert!(!in_match(|_, _| Some([100, 255, 50])));
        assert!(!in_match(|_, _| None));
    }

    #[test]
    fn the_menu_is_seen_by_its_tab_panel_and_tile() {
        let menu = |x, y| {
            Some(match (x, y) {
                (800, TAB_Y) => [255, 255, 255],
                (595, 440) | (690, 535) => [10, 10, 10],
                _ => [90, 90, 90],
            })
        };
        assert!(menu_open(menu));
        assert!(!menu_open(|_, _| Some([90, 90, 90])));
    }

    #[test]
    fn a_saved_setup_from_before_a_field_was_added_still_reads() {
        let setup: Setup = serde_json::from_str(r#"{"warper":true,"picks":["Bow","Random","Random","Random"]}"#).unwrap();
        assert!(setup.warper && setup.picks[0] == "Bow" && setup.start_key == "F6" && setup.grid == Grid::default());
    }
}
