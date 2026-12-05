//! The front end: the title, the main menu and the level select, and the flow between them
//! and the levels (0x49D910).
//!
//! - **Flow** (0x49D910): the title and menus run in scene 0 (`level00\level.ngn`), whose
//!   textures `bgr40`–`bgr44` are their full-screen pictures (0x48F1B0: picture `n` is texture
//!   number 0x28 + n, drawn 320 × 256). "Start game" (0x830C88 = 1) goes to the level select
//!   (0x453CF0), which loads scene 16 (`level06\level1.ngn`), a map of the levels. Picking a
//!   level plays it; finishing one (0x52B7DC = 1 or 5) returns to the level select.
//! - **Title** (0x437FB0): picture 0 (`bgr40`), music `titlescr`, "press jump" pulsing at
//!   y 0xCC. Jump (after 0x1E ticks) plays sound 0 and fades to the menu.
//! - **Main menu** (0x437C40): picture 4 (`bgr44`), music `ygafim`; start game (continue game
//!   once one is under way, 0x830D58), options, load game, movie viewer, exit, at y 0x78 + 0x14k.
//!   Two arrows (sprite 0x3E) slide 2 a tick to the chosen row; up / down move it (sound 1),
//!   jump picks (sound 0, after 0x1F ticks). Exit quits at once (0x4CF359).
//! - **Level select** (0x438A50): see [`Select`].
//! - Text: 0x49B580 draws the menus in sprite 0x32 (letters a–z, `'` as cell 0x2F), 12 pixels
//!   apart, centred on x 0xA0 of 320; 0x49D390 draws the level select's in texture 31 (32-pixel
//!   cells, eight a row), 13 apart, 16 pixels high, centred on x.
//! - Fades (0x4A1BB0 / 0x4A1BE0): the brightness (0–0x80) moves speed / 2 a tick to its target.
//!   Screens start black, fade in at speed 0xC (the level select 6), and leave by fading to
//!   black over 0x17 ticks (0x53CA60).
//!
//! - **Options** (0x4371B0): scene 0 variant 2; volumes, the graphics settings and the
//!   controller list. **Movie viewer** (0x43A600 from 0x453FA0): scene 16 variant 2, the movies
//!   seen so far. **Credits** (0x43A380): scene 0 variant 3, scrolling text over pictures 0x30+.
//!   **Loading pictures** (0x414720 / 0x4500A0): `gfx\levelNx`, 0x1C ticks before a level.
//!   **Attract demo** (0x49D910): after 900 ticks on the title, levels 0, 3, 7, 10, 13 of the
//!   campaign in turn played from `data\PAD\PATHnn.BIN`, two ticks a frame, until a button.
//!
//! Not ported yet: the level select's sound at each level (0x4A3B90).

use crate::formats::exe::Exe;
use crate::formats::leveldat::PointList;
use crate::hud::Quad;
use crate::pickups::SpriteDef;

/// Level names by campaign number (0x4F6BE4; entry 0 unused).
const NAMES: u32 = 0x4F6BE4;
/// Tokens needed for the next level, by levels done (i16, 0x503840).
const NEEDED: u32 = 0x503840;
/// Campaign order: internal level ids (0x50268C).
const ORDER: u32 = 0x50268C;

/// The exe tables the front end reads.
#[derive(Debug, Clone, Default)]
pub struct Tables {
    /// Internal level id of each campaign level, in order.
    pub order: Vec<usize>,
    /// Level names by campaign number (index 0 empty).
    pub names: Vec<String>,
    /// Tokens needed, by levels done.
    pub needed: Vec<i32>,
    /// The level-select map's models by level (0x4F6DC4): specials to hide (the level's
    /// blueprint) and to show (its finished model) once the level can be chosen.
    pub models: Vec<(Vec<usize>, Vec<usize>)>,
    /// The level select's Etch A Sketch frame (0x494130): 14 rectangles (x0, y0, x1, y1 in a
    /// 512 × 384 screen; the first seven from picture 0x20, the rest from 0x21) and the seven
    /// uv rectangles both halves share.
    pub etch: Vec<([f32; 4], [f32; 4])>,
    /// 0x4F6E8C: the movie viewer's order, and 0x4F6E3C: each movie's still (sprite, cell).
    pub movie_order: Vec<u8>,
    pub movie_art: Vec<[u8; 2]>,
    /// 0x4F5F54: the credits, lines ending in `~`.
    pub credits: String,
}

/// Pairs of i16 special lists (ending −1) per level, as 0x438A50 reads them.
const MODELS: u32 = 0x4F6DC4;
/// 0x494130's rectangles (14 × 4 f32) and uvs (7 × 4 f32).
const ETCH_RECTS: u32 = 0x500B20;
const ETCH_UVS: u32 = 0x500AB0;
const MOVIE_ORDER: u32 = 0x4F6E8C;
const MOVIE_ART: u32 = 0x4F6E3C;
const CREDITS: u32 = 0x4F5F54;

impl Tables {
    pub fn read(exe: &Exe) -> Tables {
        let u32_at = |va: u32| exe.at(va, 4).ok().map(|b| u32::from_le_bytes(b.try_into().unwrap()));
        let cstr = |va: u32| -> String { (0..64).map_while(|k| exe.at(va + k, 1).ok().map(|b| b[0])).take_while(|&b| b != 0).map(char::from).collect() };
        let order = (0..15).filter_map(|k| u32_at(ORDER + 4 * k)).map(|v| v as usize).collect();
        let names = (0..16).map(|k| u32_at(NAMES + 4 * k).filter(|&p| p > 0x400000).map(cstr).unwrap_or_default()).collect();
        let needed = (0..16).filter_map(|k| exe.at(NEEDED + 2 * k, 2).ok()).map(|b| i16::from_le_bytes([b[0], b[1]]) as i32).collect();
        let ids = |p: Option<u32>| -> Vec<usize> {
            let Some(p) = p else { return Vec::new() };
            (0..64).map_while(|k| exe.at(p + 2 * k, 2).ok().map(|b| i16::from_le_bytes([b[0], b[1]]))).take_while(|&v| v >= 0).map(|v| v as usize).collect()
        };
        let models = (0..15).map(|k| (ids(u32_at(MODELS + 8 * k)), ids(u32_at(MODELS + 8 * k + 4)))).collect();
        let f4 = |va: u32| -> Option<[f32; 4]> {
            let v = [0, 1, 2, 3].map(|k| u32_at(va + 4 * k).map(f32::from_bits));
            v.iter().all(Option::is_some).then(|| v.map(Option::unwrap_or_default))
        };
        let etch = (0..14).filter_map(|k| Some((f4(ETCH_RECTS + 16 * k)?, f4(ETCH_UVS + 16 * (k % 7))?))).collect();
        let movie_order = (0..32).map_while(|k| exe.at(MOVIE_ORDER + k, 1).ok().map(|b| b[0])).take_while(|&b| b != 0xFF).collect();
        let movie_art = (0..32).map_while(|k| exe.at(MOVIE_ART + 4 * k, 2).ok().map(|b| [b[0], b[1]])).take_while(|b| b[0] != 0xFF).collect();
        let credits = (0..8192).map_while(|k| exe.at(CREDITS + k, 1).ok().map(|b| b[0])).take_while(|&b| b != 0).map(char::from).collect();
        Tables { order, names, needed, models, etch, movie_order, movie_art, credits }
    }
}

/// The player's progress through the campaign.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// 0x52F0D7[internal id]: collected tokens (bits 0–4); 0x80 once a boss is beaten.
    pub tokens: [u8; 17],
    /// Lives (0x52F39A) and abilities (0x52F2D8), carried from level to level.
    pub lives: i32,
    pub abilities: u8,
    /// 0x52F0E7[n]: movie n + 10 seen (0x49EB20), bit n.
    pub movies: u32,
}

impl Default for Progress {
    /// A new game (0x4A2C20): five lives, nothing done.
    fn default() -> Progress {
        Progress { tokens: [0; 17], lives: 5, abilities: 0, movies: 0 }
    }
}

/// What 0x49EB50 packs: levels done in a row from the first, tokens in them, and tokens needed
/// for the level after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub levels: usize,
    pub tokens: i32,
    pub needed: i32,
}

impl Progress {
    /// 0x49EB50: counts campaign levels in order while each has any progress.
    pub fn summary(&self, t: &Tables) -> Summary {
        let mut s = Summary { levels: 0, tokens: 0, needed: 0 };
        for &id in &t.order {
            let bits = self.tokens.get(id).copied().unwrap_or(0);
            if bits == 0 {
                break;
            }
            s.tokens += (bits & 0x1F).count_ones() as i32;
            s.levels += 1;
        }
        s.needed = t.needed.get(s.levels).copied().unwrap_or(0);
        s
    }
}

/// The pad as the menus read it (0x88279C), one bit per button.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pad(pub u32);

impl Pad {
    pub const UP: u32 = 0x10;
    pub const RIGHT: u32 = 0x20;
    pub const DOWN: u32 = 0x40;
    pub const LEFT: u32 = 0x80;
    pub const START: u32 = 8;
    pub const CANCEL: u32 = 0x1000;
    /// Return, as distinct from jump: 0x49C420 reads the keys themselves.
    pub const ENTER: u32 = 2;
    pub const JUMP: u32 = 0x4000;
}

/// Where the front end is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// A still at startup (0x438520): picture 2 (the trademarks) or 3 (the rating).
    Logo(u8),
    Title,
    Menu,
    Select,
    /// Playing campaign level `n` (1–15).
    Play(usize),
    /// How the level went (0x4398B0), after a normal level.
    Results,
    /// Out of lives (0x437B20): back to the title, and a new game.
    GameOver,
    /// A boss beaten (0x453D90).
    BossDone,
    /// "SAVE GAME?" after a level (0x43A130).
    SavePrompt,
    /// The load and save screens (0x49B9E0).
    Saves,
    /// 0x4371B0.
    Options,
    /// 0x43A600.
    Movies,
    /// 0x43A380, after the last level.
    Credits,
    /// A level's picture before it loads (0x414720); 0 for the demo's.
    Loading(usize),
    /// The attract demo playing campaign level `n` (1–15) from its recorded pad file.
    Demo(usize),
    Quit,
}

/// What the results screen shows of the level just played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelResult {
    /// The level's token bits before it was played (0x830CA8) and now (0x52F0D7[level]).
    pub before: u8,
    pub now: u8,
    /// Coins collected (0x52F39E), and the abilities held (0x52F2D8 bits).
    pub coins: i32,
    pub abilities: u8,
}

impl Screen {
    /// The scene's variant (`campaign::variant_path`): the results screen loads scene 0 with
    /// flags 0x47C, variant 1 (`levelt1.ngn`: picture 40 is `token256`, Slinky's `levcomp`); the
    /// save screens the map with 0xF8, variant 3 (`level1t3.ngn`: picture 40 `save_load256`).
    pub fn variant(self) -> u8 {
        match self {
            // Scene ids over 10 load variant 1 unless one is asked for (0x452FC0): the map's
            // `level1t1.ngn` has the Etch A Sketch frame (`etch_lh` / `etch_rh`, 32 / 33).
            Screen::Results | Screen::GameOver | Screen::Select => 1,
            Screen::SavePrompt | Screen::Saves | Screen::Credits => 3,
            Screen::Options | Screen::Movies => 2,
            _ => 0,
        }
    }

    /// The internal id of the scene this screen runs in.
    pub fn scene(self, t: &Tables) -> usize {
        match self {
            Screen::Logo(_) | Screen::Title | Screen::Menu | Screen::Results | Screen::GameOver | Screen::Quit | Screen::Options | Screen::Credits => crate::campaign::FRONT,
            Screen::Movies => crate::campaign::HUB,
            Screen::Loading(0) => crate::campaign::LOADING,
            Screen::Loading(n) => crate::campaign::LOADING + t.order.get(n - 1).copied().unwrap_or(1),
            Screen::Demo(n) => t.order.get(n - 1).copied().unwrap_or(1),
            Screen::BossDone => crate::campaign::BOSS_DONE,
            Screen::SavePrompt | Screen::Saves => crate::campaign::HUB,
            Screen::Select => crate::campaign::HUB,
            Screen::Play(n) => t.order.get(n - 1).copied().unwrap_or(1),
        }
    }
}

/// Something for the caller to play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A sound with no position (0x4A37E0).
    Sound(u16),
    /// Music track (index into 0x4ECCD8, see `music`); `repeat` as 0x47D880 plays it.
    Music { track: usize, repeat: bool },
    /// Movie `n` (see `fmv::name`).
    Movie(usize),
    /// 0x49E8D0: the music and sound levels (0–10).
    Volumes { music: i32, sfx: i32 },
    /// The lens flare option changed (0x508D70 bit 0).
    LensFlare(bool),
    /// 0x52AD94 = 1: start the recorded pad for this level (internal id).
    Demo(usize),
    /// The graphics page's settings.
    Graphics { detail: i32, gamma: i32, animated_textures: bool },
    /// The controller page: back to the saved keys, or save them, or the defaults.
    ControlsReset,
    ControlsSave,
    ControlsDefault,
    /// Deviation (owner's request): the graphics page's display rows. `resolution` [0, 0] is
    /// the monitor's own size.
    Display { fullscreen: bool, resolution: [u32; 2] },
}

/// A character of 0x49D390's font: texture 31, a 32-pixel cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glyph {
    /// Top-left and size in a `width` × 256 screen.
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub width: f32,
    /// Cell's top-left in the 256 × 256 texture.
    pub cell: [u8; 2],
}

/// One frame of the front end.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    /// Full-screen picture: texture number (`bgrNN`).
    pub picture: Option<u32>,
    pub quads: Vec<Quad>,
    /// Screen-space pictures (0x4B8CC0) under the sprites: picture number (`texNN`), the
    /// rectangle (x0, y0, x1, y1, 0..1 of the screen) and uv rectangle.
    pub panels: Vec<(u32, [f32; 4], [f32; 4])>,
    pub glyphs: Vec<Glyph>,
    /// Brightness, 0 (black) to 0x80.
    pub brightness: i32,
    /// 0x49D7A0's cross-fade: black over the picture, 0–0xFF.
    pub veil: u8,
    /// `picture` is to be found by 0x44FF50's search of the scene (loading pictures).
    pub search_picture: bool,
    /// The level select's camera: position (object units) and pitch, yaw (12-bit).
    pub camera: Option<([i32; 3], i32, i32)>,
    /// The map's moving pieces: special id, position (level units), yaw (12-bit).
    pub pieces: Vec<(usize, [i32; 3], i32)>,
    /// The map's specials shown (scale 0x1000) or hidden (0), as 0x438A50 sets them up.
    pub shown: Vec<(usize, bool)>,
}

/// The fade (0x4A1BB0 sets the target and speed, 0x4A1BE0 steps it).
#[derive(Debug, Clone, Copy, Default)]
struct Fade {
    level: i32,
    target: i32,
    speed: i32,
}

impl Fade {
    fn to(&mut self, target: i32, speed: i32) {
        self.target = target;
        self.speed = speed;
    }

    fn step(&mut self) {
        let d = self.speed / 2;
        if self.level < self.target {
            self.level = (self.level + d).min(self.target);
        } else {
            self.level = (self.level - d).max(self.target);
        }
    }
}

/// The front end's state.
pub struct FrontEnd {
    pub screen: Screen,
    pub progress: Progress,
    pub tables: Tables,
    /// 0x830D58: a game is under way ("continue game").
    pub started: bool,
    /// 0x52AD8A + 1: the campaign level last chosen.
    pub level: usize,
    /// 0x55A0E4: the level the select's camera starts at (0: the overview).
    pub shown: usize,
    /// Whether the level just played was finished for the first time (moves the select on).
    pub first_clear: bool,
    pub events: Vec<Event>,
    pub select: Option<Select>,
    pub results: Option<Results>,
    pub saves: Option<SaveScreen>,
    pub options: Options,
    /// The keys on the controller page, row by row (set by the viewer).
    pub key_names: Vec<String>,
    /// The controller's buttons beside them, and the hints while a controller is in use: the
    /// names of its change, accept and cancel buttons (deviation).
    pub pad_names: Vec<String>,
    pub pad_hints: Option<[&'static str; 3]>,
    /// The sizes the graphics page offers, windowed and fullscreen (set by the viewer from
    /// the monitor; [0, 0] in the fullscreen list is the monitor's own size).
    pub display_sizes: [Vec<[u32; 2]>; 2],
    option_screen: OptionScreen,
    movies: Option<MovieList>,
    credits: Option<Credits>,
    /// 0x52C83C: which demo level is next.
    demo_next: usize,
    /// Where saves are written and read, and the controls a new save starts with (`Toy200.sav`).
    pub save_dir: std::path::PathBuf,
    pub defaults: Vec<u8>,
    /// 0x731F18: something worth saving happened (new tokens, a boss beaten).
    pub dirty: bool,
    prompt_yes: bool,
    /// Random bytes (`rand.dat`) for the results screen's sparkles.
    pub random: Vec<u8>,
    fade: Fade,
    /// Ticks on this screen; 0x53E4A8 (the choice) and 0x53CA60 (ticks left while leaving).
    clock: i32,
    choice: i32,
    leaving: i32,
    /// Menu arrows: the chosen row's y and where they are.
    row: i32,
    arrows: i32,
    prev: Pad,
}

const MENU: [&str; 5] = ["start game", "options", "load game", "movie viewer", "exit"];

impl FrontEnd {
    pub fn new(tables: Tables) -> FrontEnd {
        let mut f = FrontEnd {
            screen: Screen::Title,
            progress: Progress::default(),
            tables,
            started: false,
            level: 1,
            shown: 0,
            first_clear: false,
            events: Vec::new(),
            select: None,
            results: None,
            saves: None,
            options: Options::default(),
            key_names: Vec::new(),
            pad_names: Vec::new(),
            pad_hints: None,
            display_sizes: [Vec::new(), Vec::new()],
            option_screen: OptionScreen::default(),
            movies: None,
            credits: None,
            demo_next: 0,
            save_dir: crate::save::dir(),
            defaults: Vec::new(),
            dirty: false,
            prompt_yes: true,
            random: Vec::new(),
            fade: Fade::default(),
            clock: 0,
            choice: 0,
            leaving: 0,
            row: 0x78,
            arrows: 0x78,
            prev: Pad::default(),
        };
        // First the legal notice and rating (screen 10: pictures 2 and 3).
        f.enter(Screen::Logo(2));
        f
    }

    fn enter(&mut self, s: Screen) {
        self.screen = s;
        self.clock = 0;
        self.choice = 0;
        self.leaving = 0;
        self.fade = Fade { level: 0, target: 0x80, speed: 0xC };
        match s {
            Screen::Title => self.events.push(Event::Music { track: crate::music::TITLE, repeat: false }),
            Screen::Menu => {
                self.row = 0x78;
                self.arrows = 0x78;
                self.events.push(Event::Music { track: crate::music::MENU, repeat: false });
            }
            Screen::Select => {
                self.fade.speed = 6;
                self.events.push(Event::Music { track: crate::music::MENU, repeat: true });
            }
            Screen::Results => {
                self.fade.speed = 6;
                self.events.push(Event::Music { track: crate::music::LEVEL_DONE, repeat: false });
            }
            Screen::GameOver => {
                self.clock = 0x4B0;
                self.events.push(Event::Music { track: crate::music::GAME_OVER, repeat: false });
            }
            Screen::BossDone => self.events.push(Event::Music { track: crate::music::LEVEL_DONE, repeat: false }),
            Screen::SavePrompt => {
                self.clock = 4000;
                self.prompt_yes = true;
                self.fade.speed = 6;
                self.events.push(Event::Music { track: crate::music::MENU, repeat: true });
            }
            Screen::Saves => self.fade.speed = 6,
            Screen::Options => {
                self.option_screen = OptionScreen::new();
                self.events.push(Event::Music { track: crate::music::MENU, repeat: true });
            }
            Screen::Movies => {
                self.fade.speed = 6;
                self.events.push(Event::Music { track: crate::music::MENU, repeat: true });
            }
            Screen::Credits => {
                self.credits = Some(Credits::new(self.tables.credits.clone()));
                self.fade.speed = 6;
                self.events.push(Event::Music { track: 0x12, repeat: true });
            }
            _ => {}
        }
    }

    /// 0x453D90, after a boss level: picture 0x25 (`bossdefeated`) and music 0x15, fading in over
    /// 0x1C ticks; jump plays sound 7 and fades out over 0x1C. Then the level select, or after
    /// the last level the title (the credits, FMV 0x12 and screen 0xB, aren't ported). Not drawn:
    /// its blinking prompt, sprite 0x80, past the 128-entry sprite table as we read it.
    fn boss_done_tick(&mut self, pressed: Pad) {
        self.clock += 1;
        if self.leaving > 0 {
            self.leaving -= 1;
            if self.leaving == 0 {
                // A boss beaten for the first time: its movie; the last one, the ending too.
                if self.first_clear {
                    self.movie_once(self.level, true);
                }
                if self.level >= 15 {
                    self.movie_once(0x12, true);
                }
                self.dirty = true;
                self.after_level();
            }
        } else if self.clock > 0x1C && pressed.0 & Pad::JUMP != 0 {
            self.leaving = 0x1C;
            self.fade.to(0, 0xC);
            self.events.push(Event::Sound(7));
        }
    }

    /// After the results or a boss's screen: if something worth saving happened (0x731F18),
    /// "SAVE GAME?" (0x454020); then the level select, or the title after the last level.
    fn after_level(&mut self) {
        if std::mem::take(&mut self.dirty) {
            self.enter(Screen::SavePrompt);
        } else {
            self.leave_saving();
        }
    }

    fn leave_saving(&mut self) {
        self.enter(if self.level >= 15 { Screen::Credits } else { Screen::Select });
    }

    /// Picks a level to play: its picture first (0x414720).
    fn start_level(&mut self, n: usize) {
        self.screen = Screen::Loading(n);
        self.clock = 0x1C;
        self.leaving = 0;
        self.choice = 0;
        self.fade = Fade { level: 0, target: 0x80, speed: 0xC };
    }

    /// 0x414720's wait, then the level: its music starts from the level's own code.
    fn loading_tick(&mut self, n: usize) {
        self.clock -= 1;
        if self.clock > 0 {
            return;
        }
        if n == 0 {
            let level = self.demo_level();
            self.level = level;
            self.events.push(Event::Demo(self.tables.order.get(level - 1).copied().unwrap_or(1)));
            self.screen = Screen::Demo(level);
        } else {
            self.screen = Screen::Play(n);
        }
    }

    /// 0x49D910: campaign levels 1, 4, 8, 11, 14 in turn (0x52C83C).
    fn demo_level(&mut self) -> usize {
        const LEVELS: [usize; 5] = [1, 4, 8, 11, 14];
        let n = LEVELS[self.demo_next];
        self.demo_next = (self.demo_next + 1) % LEVELS.len();
        n
    }

    /// The demo was stopped by a button (0x52B7DC = 3 or 4): the title again.
    pub fn demo_done(&mut self) {
        self.enter(Screen::Title);
    }

    /// The load and save screens (0x49B9E0): from the main menu (0x453F20) at the "load / save
    /// options" list, or after a level (0x454020) straight to the save slots.
    fn open_saves(&mut self, after_level: bool) {
        self.saves = Some(SaveScreen::new(&self.save_dir, after_level));
        self.enter(Screen::Saves);
    }

    /// 0x43A130: "SAVE GAME?", yes or no by left / right (arrow sprite 0x39), jump picks once
    /// the screen has faded in (sound 0), fading out over 0x35 ticks.
    fn prompt_tick(&mut self, pressed: Pad) {
        if self.clock > 1000 {
            if pressed.0 & Pad::LEFT != 0 && !self.prompt_yes {
                self.prompt_yes = true;
                self.events.push(Event::Sound(1));
            }
            if pressed.0 & Pad::RIGHT != 0 && self.prompt_yes {
                self.prompt_yes = false;
                self.events.push(Event::Sound(1));
            }
            if pressed.0 & Pad::JUMP != 0 && self.fade.level == 0x80 {
                self.fade.to(0, 6);
                self.clock = 0x35;
                self.events.push(Event::Sound(0));
            }
        } else if self.clock > 0 {
            self.clock -= 1;
            if self.clock == 0 {
                if self.prompt_yes {
                    self.open_saves(true);
                } else {
                    self.leave_saving();
                }
            }
        }
    }

    fn draw_prompt(&self, f: &mut Frame, sprites: &[Option<SpriteDef>]) {
        f.picture = Some(0x28);
        let (x, cell) = if self.prompt_yes { (0x1C0, 1) } else { (0x20, 0) };
        put(&mut f.quads, sprites, 512.0, x, 0x70, 0x39, cell, [0x80; 3], 0xFF, 0x1000, 0x1000);
        font_text(&mut f.glyphs, 200, 0x100, "jump to select");
        font_text(&mut f.glyphs, 0x30, 0x100, "SAVE GAME?");
        font_text(&mut f.glyphs, 0x80, 0x100, if self.prompt_yes { "YES" } else { "NO" });
    }

    fn saves_tick(&mut self, pressed: Pad) {
        let Some(s) = self.saves.as_mut() else { return };
        let Some(out) = s.tick(pressed, &mut self.fade, &mut self.events, &self.progress, self.level, &self.tables, &self.defaults) else { return };
        let after_level = s.after_level;
        self.saves = None;
        if let Some(save) = out {
            self.progress = save.progress();
            self.level = save.level() + 1;
            self.shown = self.level;
            self.started = true;
        }
        if after_level {
            self.leave_saving();
        } else {
            self.enter(Screen::Menu);
        }
    }

    /// 0x49EB20(n, …, force): movie n + 10, unless seen this game (0x52F0E7[n]) and not forced.
    fn movie_once(&mut self, n: usize, force: bool) {
        let bit = 1u32 << n.min(31);
        if self.progress.movies & bit == 0 || force {
            self.progress.movies |= bit;
            self.events.push(Event::Movie(n + 10));
        }
    }

    /// 0x438520: a still for 600 ticks; a button from 300 down (the first time) cuts to the
    /// last 0x18, which fade out. After picture 3: the logo movies (2, 0, 1) and the trailer
    /// (0x49EB20(0)), then the title.
    fn logo_tick(&mut self, n: u8, pressed: Pad) {
        if self.clock == 0 {
            self.clock = 600;
        }
        self.clock -= 1;
        if pressed.0 & (Pad::JUMP | Pad::CANCEL) != 0 && (0x18..300).contains(&self.clock) {
            self.clock = 0x18;
        }
        if self.clock < 0x18 && self.fade.target != 0 {
            self.fade.to(0, 0xC);
        }
        if self.clock == 0 {
            if n == 2 {
                self.enter(Screen::Logo(3));
            } else {
                self.events.extend([Event::Movie(2), Event::Movie(0), Event::Movie(1)]);
                self.movie_once(0, true);
                self.enter(Screen::Title);
            }
        }
    }

    /// Buzz died with no lives left (0x52B7DC = 2, 0x52F39A = 0): the game-over screen.
    pub fn game_over(&mut self) {
        self.enter(Screen::GameOver);
    }

    /// 0x437B20: picture 1 (`game_over256`) for 0x4B0 ticks, or until a button after the first
    /// 60; it fades over the last 0x18. Then the title, and a new game (0x4A2C20).
    fn game_over_tick(&mut self, pressed: Pad) {
        self.clock = (self.clock - 1).max(0);
        if pressed.0 & (Pad::JUMP | Pad::CANCEL) != 0 && (0x18..0x474).contains(&self.clock) {
            self.clock = 0x18;
        }
        if self.clock < 0x18 && self.fade.target != 0 {
            self.fade.to(0, 0xC);
        }
        if self.clock == 0 {
            self.progress = Progress::default();
            self.started = false;
            self.level = 1;
            self.shown = 0;
            self.enter(Screen::Title);
        }
    }

    /// Starts the level select once its scene's lists are loaded (lists 1–3 and 7–9 of the
    /// map's level.dat) with the random table (`rand.dat`).
    pub fn begin_select(&mut self, lists: &[PointList], random: Vec<u8>) {
        let s = self.progress.summary(&self.tables);
        self.select = Some(Select::new(lists, random, self, s));
    }

    /// The level just played ended (0x52B7DC = 1 or 5): a normal level shows how it went
    /// (`result`), then the level select; a boss level shows its victory screen (0x453D90).
    pub fn level_done(&mut self, result: Option<LevelResult>) {
        match result {
            Some(r) => {
                self.dirty = r.now & !r.before & 0x1F != 0;
                let level = self.level.saturating_sub(1);
                self.results = Some(Results::new(r, level));
                self.enter(Screen::Results);
            }
            None => self.enter(Screen::BossDone),
        }
    }

    /// The level was quit (0x52B7DC = 4): back to the main menu.
    pub fn level_quit(&mut self) {
        self.enter(Screen::Menu);
    }

    /// One tick (60 Hz) with the buttons held.
    pub fn tick(&mut self, pad: Pad) {
        let pressed = Pad(pad.0 & !self.prev.0);
        self.fade.step();
        match self.screen {
            Screen::Logo(n) => self.logo_tick(n, pressed),
            Screen::Title => self.title(pressed),
            Screen::Menu => self.menu(pressed),
            Screen::GameOver => self.game_over_tick(pressed),
            Screen::BossDone => self.boss_done_tick(pressed),
            Screen::SavePrompt => self.prompt_tick(pressed),
            Screen::Saves => self.saves_tick(pressed),
            Screen::Options => self.options_tick(pad, pressed),
            Screen::Movies => self.movies_tick(pressed),
            Screen::Credits => self.credits_tick(pad, pressed),
            Screen::Loading(n) => self.loading_tick(n),
            Screen::Results => {
                if let Some(r) = self.results.as_mut()
                    && r.tick(pressed, &mut self.fade, &mut self.events, &self.random)
                {
                    self.results = None;
                    // All 50 tokens: the bonus ending (0x52F0F8), once.
                    if self.progress.summary(&self.tables).tokens >= 50 {
                        self.movie_once(0x11, false);
                    }
                    self.after_level();
                }
            }
            Screen::Select => {
                let s = self.progress.summary(&self.tables);
                let Some(mut sel) = self.select.take() else { return };
                let out = sel.tick(pad, &mut self.prev, s, &mut self.fade, &mut self.events);
                self.select = Some(sel);
                if let Some(cancelled) = out {
                    let sel = self.select.take().unwrap();
                    self.level = sel.level as usize;
                    self.shown = sel.level as usize;
                    if cancelled {
                        self.enter(Screen::Menu);
                    } else {
                        self.started = true;
                        self.first_clear = false;
                        self.start_level(self.level);
                        // A normal level's intro (level 12's is movie 16), the first time.
                        let n = self.level;
                        if n % 3 != 0 {
                            self.movie_once(n, false);
                        } else if n == 12 {
                            self.movie_once(0x10, false);
                        }
                    }
                }
                return;
            }
            _ => {}
        }
        self.prev = pad;
    }

    /// Ticks the leaving countdown; true once it's done.
    fn left(&mut self) -> bool {
        if self.leaving > 0 {
            self.leaving -= 1;
            return self.leaving == 0;
        }
        false
    }

    fn leave(&mut self, choice: i32) {
        self.choice = choice;
        self.leaving = 0x17;
        self.fade.to(0, 0xC);
        self.events.push(Event::Sound(0));
    }

    /// 0x437FB0.
    fn title(&mut self, pressed: Pad) {
        self.clock += 1;
        if self.choice != 0 {
            if self.left() {
                if self.choice == 1 {
                    self.start_level(0);
                } else {
                    self.enter(Screen::Menu);
                }
            }
            return;
        }
        // 900 ticks untouched: the attract demo (no sound, unlike the jump).
        if self.clock > 900 {
            self.choice = 1;
            self.leaving = 0x17;
            self.fade.to(0, 0xC);
            return;
        }
        if pressed.0 & Pad::JUMP != 0 && self.clock > 0x1E {
            self.leave(2);
        }
    }

    /// 0x437C40.
    fn menu(&mut self, pressed: Pad) {
        self.clock += 1;
        if self.choice != 0 {
            if self.left() {
                match self.choice {
                    2 => self.enter(Screen::Select),
                    3 => self.enter(Screen::Options),
                    4 => self.open_saves(false),
                    5 => self.open_movies(0),
                    _ => self.enter(Screen::Menu),
                }
            }
        } else if self.arrows == self.row {
            if pressed.0 & Pad::JUMP != 0 && self.clock >= 0x1F {
                if self.row == 200 {
                    self.screen = Screen::Quit;
                    return;
                }
                self.leave((self.row - 0x78) / 0x14 + 2);
            } else {
                if pressed.0 & Pad::DOWN != 0 && self.row < 200 {
                    self.row += 0x14;
                    self.events.push(Event::Sound(1));
                }
                if pressed.0 & Pad::UP != 0 && self.row > 0x78 {
                    self.row -= 0x14;
                    self.events.push(Event::Sound(1));
                }
            }
        }
        if self.arrows < self.row {
            self.arrows = (self.arrows + 2).min(self.row);
        } else if self.arrows > self.row {
            self.arrows = (self.arrows - 2).max(self.row);
        }
    }

    /// What to draw this frame.
    pub fn frame(&self, sprites: &[Option<SpriteDef>]) -> Frame {
        let mut f = Frame { brightness: self.fade.level, ..Frame::default() };
        let pulse = |t: i32| {
            let u = t & 0x3F;
            if u > 0x1F { 0x3F - u } else { u }
        };
        match self.screen {
            Screen::Logo(n) => f.picture = Some(0x28 + n as u32),
            Screen::Title => {
                f.picture = Some(0x28);
                let a = pulse(self.clock) * 4;
                menu_text(&mut f.quads, sprites, 0xCC, "press jump", a);
            }
            Screen::Menu => {
                f.picture = Some(0x2C);
                let a = (pulse(self.clock) * 4) as u8;
                for (x, cell) in [(0x40, 0), (0xF0, 1)] {
                    put(&mut f.quads, sprites, 320.0, x, self.arrows, 0x3E, cell, [a, a, 0x80], 0xFF, 0x800, 0x800);
                }
                for (k, item) in MENU.iter().enumerate() {
                    let item = if k == 0 && self.started { "continue game" } else { item };
                    menu_text(&mut f.quads, sprites, 0x78 + 0x14 * k as i32, item, 0x80);
                }
            }
            Screen::Select => {
                if let Some(s) = &self.select {
                    s.draw(&mut f, sprites, &self.progress, &self.tables);
                }
            }
            Screen::Results => {
                if let Some(r) = &self.results {
                    r.draw(&mut f, sprites);
                }
            }
            Screen::GameOver => f.picture = Some(0x29),
            Screen::BossDone => f.picture = Some(0x25),
            Screen::SavePrompt => self.draw_prompt(&mut f, sprites),
            Screen::Saves => {
                if let Some(s) = &self.saves {
                    s.draw(&mut f);
                }
            }
            Screen::Options => self.option_screen.draw(&mut f, sprites, &self.options, [&self.key_names, &self.pad_names], self.pad_hints),
            Screen::Movies => {
                if let Some(m) = &self.movies {
                    m.draw(&mut f, sprites);
                }
            }
            Screen::Credits => {
                if let Some(c) = &self.credits {
                    c.draw(&mut f);
                }
            }
            Screen::Loading(_) => f.search_picture = true,
            _ => {}
        }
        f
    }
}

/// The settings the options screen edits (0x52F0CD, 0x52F0CE, 0x508D70, 0x508D74, 0x508D78).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub music: i32,
    pub sfx: i32,
    pub lens_flare: bool,
    pub detail: i32,
    /// 0x508D78 (gamma), in steps of 0x4DC01C from its default.
    pub gamma: i32,
    pub animated_textures: bool,
    /// Deviation (owner's request): windowed or fullscreen, and the size ([0, 0]: the
    /// monitor's own, in fullscreen).
    pub fullscreen: bool,
    pub resolution: [u32; 2],
}

impl Default for Options {
    fn default() -> Options {
        // 0x49D910's start-up levels; 0x508D70 = 7, detail level 2.
        Options { music: 8, sfx: 8, lens_flare: true, detail: 2, gamma: 0, animated_textures: true, fullscreen: false, resolution: [1280, 720] }
    }
}

/// The graphics page's rows: the original's four, then display mode and resolution.
const GFX_ROWS: i32 = 6;

/// The resolution row's words.
fn resolution_text(r: [u32; 2]) -> String {
    if r == [0, 0] { "resolution native".to_string() } else { format!("resolution {} x {}", r[0], r[1]) }
}

/// `r` stepped `by` through `sizes` (from the nearest there, by area, when it isn't one).
pub fn step_size(sizes: &[[u32; 2]], r: [u32; 2], by: i32) -> [u32; 2] {
    if sizes.is_empty() {
        return r;
    }
    let area = |s: [u32; 2]| if s == [0, 0] { u64::MAX } else { s[0] as u64 * s[1] as u64 };
    let at = sizes.iter().position(|&s| s == r).unwrap_or_else(|| (0..sizes.len()).min_by_key(|&k| area(sizes[k]).abs_diff(area(r))).unwrap_or(0));
    sizes[(at as i32 + by).clamp(0, sizes.len() as i32 - 1) as usize]
}

/// 0x4F6BD4: the options' rows (y), the entries around them for the arrows' travel.
const OPTION_ROWS: [i32; 6] = [-1, 65, 85, 105, 125, 145];

/// 0x4371B0's state.
#[derive(Debug, Clone, Copy, Default)]
struct OptionScreen {
    /// Row (1–4 in `OPTION_ROWS`), the arrows' y × 256, and the arrows' turning.
    row: usize,
    y: i32,
    turn: i32,
    /// 0x53E4A8 (leaving) and its countdown.
    done: bool,
    /// A page open: 0 controller, 1 music, 2 sfx, 3 graphics.
    page: Option<usize>,
    /// What cancelling puts back.
    saved: Option<Options>,
    clock: i32,
    frame: i32,
    frame_acc: i32,
    /// The graphics page's chosen line and repeat delay.
    gfx_row: i32,
    gfx_wait: i32,
    /// The controller page (0x830C6C row, 0x830C70 first row shown, 0x830C74 waiting for a
    /// key, 0x500EC8 ticks ignoring the keys).
    key_row: usize,
    key_top: usize,
    key_wait: bool,
    key_pause: i32,
}

impl OptionScreen {
    fn new() -> OptionScreen {
        OptionScreen { row: 1, y: OPTION_ROWS[1] << 8, ..Default::default() }
    }

    fn draw(&self, f: &mut Frame, sprites: &[Option<SpriteDef>], o: &Options, names: [&[String]; 2], hints: Option<[&str; 3]>) {
        f.picture = Some(0x28);
        let q = &mut f.quads;
        let Some(page) = self.page else {
            let y = self.y >> 8;
            let cell = if self.turn != 0 { (self.turn / 2).unsigned_abs() as usize } else { (self.clock / 2 & 7) as usize + 0x10 };
            let other = if self.turn != 0 { cell } else { (self.clock / 2 + 2 & 7) as usize + 0x10 };
            put(q, sprites, 320.0, 0x30, y, 0x34, cell, [0x80; 3], 0xFF, 0x1000, 0x1000);
            put(q, sprites, 320.0, 0xF0, y, 0x34, other, [0x80; 3], 0xFF, 0x1000, 0x1000);
            option_text(q, sprites, 0x32, "options");
            for (k, s) in ["configure controller", "music volume", "sfx volume", "configure gfx"].iter().enumerate() {
                option_text(q, sprites, OPTION_ROWS[k + 1] + 0xE, s);
            }
            small_text(q, sprites, 0xBE, "jump select cancel go back");
            return;
        };
        match page {
            0 => {
                small_text(q, sprites, 0x2E, "control configuration");
                // Deviation: a second column for the controller, so the first two move left.
                const COLUMNS: [i32; 2] = [0x84, 0xDA];
                for (x, s) in COLUMNS.into_iter().zip(["key", "pad"]) {
                    small_text_at(q, sprites, x, 0x3E, s);
                }
                for k in self.key_top..crate::controls::ACTIONS.len() {
                    let y = (k - self.key_top) as i32 * 0x10 + 0x50;
                    if y > 0x90 {
                        break;
                    }
                    // The chosen row's name blinks, or its key while waiting for one.
                    let off = k == self.key_row && self.clock & 0x14 > 10;
                    if !off || self.key_wait {
                        small_text_at(q, sprites, 0x7C - crate::controls::ACTIONS[k].0.len() as i32 * 6, y, crate::controls::ACTIONS[k].0);
                    }
                    if !off || !self.key_wait {
                        for (x, names) in COLUMNS.into_iter().zip(names) {
                            let name = names.get(k).map_or("", String::as_str);
                            small_text_at(q, sprites, x, y, if name.is_empty() { "none" } else { name });
                        }
                    }
                }
                if let Some([change, accept, cancel]) = hints {
                    if self.key_wait {
                        small_text(q, sprites, 0xB2, "press desired button");
                        small_text(q, sprites, 0xBA, &format!("{accept} to cancel"));
                    } else {
                        small_text(q, sprites, 0xB2, &format!("up down to select {change} to change"));
                        small_text(q, sprites, 0xBA, &format!("{accept} to accept {cancel} to cancel"));
                    }
                } else if self.key_wait {
                    small_text(q, sprites, 0xB6, "press desired key");
                } else {
                    small_text(q, sprites, 0xB2, "up down to select space to change");
                    small_text(q, sprites, 0xBA, "return to accept esc to cancel");
                }
            }
            1 | 2 => {
                option_text(q, sprites, 0x32, if page == 1 { "music volume" } else { "sfx volume" });
                let (spr, n) = if page == 1 { (0x35, o.music) } else { (0x39, o.sfx) };
                let (s, cell) = if self.frame < 9 { (spr, self.frame) } else { (spr + 1, self.frame - 9) };
                put(q, sprites, 320.0, 0x75, 0x4C, s, cell as usize, [0x80; 3], 0xFF, 0x1000, 0x1000);
                put(q, sprites, 320.0, 0x77, 0xA6, 0x37, n as usize, [0x80; 3], 0xFF, 0x1000, 0x1000);
                if self.clock < 0x14 {
                    if n != 0 {
                        put(q, sprites, 320.0, 0x32, 0x9E, 0x38, 3, [0x80; 3], 0xFF, 0x1000, 0x1000);
                    }
                    if n < 10 {
                        put(q, sprites, 320.0, 0xEF, 0x9E, 0x38, 2, [0x80; 3], 0xFF, 0x1000, 0x1000);
                    }
                }
                small_text(q, sprites, 0xBE, "jump accept cancel go back");
            }
            _ => {
                // The original's four rows were 0x19 apart from 0x4B; with the display rows
                // (a deviation) they are 0x14 apart from 0x46.
                option_text(q, sprites, 0x32, "graphics configuration");
                option_text(q, sprites, 0x46, if o.lens_flare { "lens flare on" } else { "lens flare off" });
                option_text(q, sprites, 0x5A, ["low detail", "medium detail", "high detail"][o.detail.clamp(0, 2) as usize]);
                option_text(q, sprites, 0x6E, ["gamma correction normal", "gamma correction medium", "gamma correction high"][o.gamma.clamp(0, 2) as usize]);
                option_text(q, sprites, 0x82, if o.animated_textures { "animated textures on" } else { "animated textures off" });
                option_text(q, sprites, 0x96, if o.fullscreen { "display fullscreen" } else { "display windowed" });
                option_text(q, sprites, 0xAA, &resolution_text(o.resolution));
                let y = self.gfx_row * 0x14 + 0x43;
                put(q, sprites, 320.0, 0x32, y, 0x38, 3, [0xFF; 3], 0xFF, 0x800, 0x800);
                put(q, sprites, 320.0, 0xFF, y, 0x38, 2, [0xFF; 3], 0xFF, 0x800, 0x800);
                small_text(q, sprites, 0xC4, "jump accept cancel go back");
            }
        }
    }
}

/// 0x49B2A0: sprite 0x43, centred, 8 apart.
fn option_text(q: &mut Vec<Quad>, sprites: &[Option<SpriteDef>], y: i32, s: &str) {
    let mut x = (0x28 - s.len() as i32) * 4;
    for c in s.bytes() {
        if c != b' ' {
            let cell = match c {
                b'\'' => 0x2F,
                // Deviation (the display rows): the font's digits, 1–9 then 0, are cells 35–44.
                b'0' => 44,
                b'1'..=b'9' => (c - b'1') as usize + 35,
                _ => c.wrapping_add(0x9F) as usize,
            };
            put(q, sprites, 320.0, x, y, 0x43, cell, [0x80; 3], 0xFF, 0x800, 0x800);
        }
        x += 8;
    }
}

/// 0x49B3B0: the small hints in sprite 0x43, centred on x 0xA0, 6 apart.
fn small_text(q: &mut Vec<Quad>, sprites: &[Option<SpriteDef>], y: i32, s: &str) {
    small_text_at(q, sprites, 0xA0 - s.len() as i32 * 3, y, s);
}

fn small_text_at(q: &mut Vec<Quad>, sprites: &[Option<SpriteDef>], x: i32, y: i32, s: &str) {
    let mut x = x;
    for c in s.bytes() {
        if c != b' ' {
            let cell = match c {
                b'0'..=b'9' => (c - b'0') as usize + 0x14,
                _ => c.wrapping_add(0x9F) as usize,
            };
            put(q, sprites, 320.0, x, y, 0x43, cell, [0x80; 3], 0xFF, 0x600, 0x600);
        }
        x += 6;
    }
}

impl FrontEnd {
    /// The controller page's row waiting for a key.
    pub fn capturing(&self) -> Option<usize> {
        let s = &self.option_screen;
        (self.screen == Screen::Options && s.page == Some(0) && s.key_wait && s.key_pause == 0).then_some(s.key_row)
    }

    /// The key was refused or Escape was pressed: back to choosing a row (sound 2).
    pub fn capture_cancelled(&mut self) {
        self.option_screen.key_wait = false;
        self.option_screen.key_pause = 0x1E;
        self.events.push(Event::Sound(2));
    }

    /// The key was taken; `names` are the rows' keys now.
    pub fn capture_done(&mut self, names: Vec<String>) {
        self.key_names = names;
        self.option_screen.key_wait = false;
        self.option_screen.key_pause = 0x1E;
        self.events.push(Event::Sound(0));
    }

    /// 0x4371B0.
    fn options_tick(&mut self, pad: Pad, pressed: Pad) {
        let before = self.options;
        let s = &mut self.option_screen;
        s.clock = (s.clock + 1) % 0x28;
        if s.done {
            self.leaving -= 1;
            if self.leaving <= 0 {
                self.enter(Screen::Menu);
            }
            return;
        }
        let hit = |b: u32| pressed.0 & b != 0;
        let held = |b: u32| pad.0 & b != 0;
        match s.page {
            None => {
                let target = OPTION_ROWS[s.row] << 8;
                if s.y == target {
                    s.turn = 0;
                    if hit(Pad::JUMP) {
                        s.page = Some(s.row - 1);
                        s.saved = Some(self.options);
                        s.clock = 0;
                        self.events.push(Event::Sound(0));
                    } else if held(Pad::UP) && s.row > 1 {
                        s.row -= 1;
                        s.turn = -1;
                        self.events.push(Event::Sound(1));
                    } else if held(Pad::DOWN) && s.row < 4 {
                        s.row += 1;
                        s.turn = 1;
                        self.events.push(Event::Sound(1));
                    }
                } else if s.y < target {
                    s.y = (s.y + (OPTION_ROWS[s.row] - OPTION_ROWS[s.row - 1]) * 8).min(target);
                    s.turn = (s.turn + 1) % 0x20;
                } else {
                    s.y = (s.y - (OPTION_ROWS[s.row + 1] - OPTION_ROWS[s.row]) * 8).max(target);
                    s.turn = (s.turn - 1) % 0x20;
                }
                if hit(Pad::CANCEL) {
                    s.done = true;
                    self.leaving = 0x2C;
                    self.fade.to(0, 6);
                    self.events.push(Event::Sound(2));
                }
            }
            Some(page) => {
                let mut closed = false;
                if page == 0 {
                    if s.key_pause > 0 {
                        s.key_pause -= 1;
                    } else if !s.key_wait {
                        if hit(Pad::UP) && s.key_row > 0 {
                            self.events.push(Event::Sound(1));
                            s.key_row -= 1;
                            s.key_top = s.key_top.min(s.key_row);
                        }
                        if hit(Pad::DOWN) && s.key_row + 1 < crate::controls::ACTIONS.len() {
                            self.events.push(Event::Sound(1));
                            s.key_row += 1;
                            if s.key_row >= s.key_top + 5 {
                                s.key_top += 1;
                            }
                        }
                        if hit(Pad::CANCEL) {
                            s.key_pause = 0x1E;
                            self.events.push(Event::ControlsReset);
                            self.events.push(Event::Sound(2));
                            closed = true;
                        } else if hit(Pad::ENTER) {
                            s.key_pause = 0x1E;
                            self.events.push(Event::ControlsSave);
                            self.events.push(Event::Sound(0));
                            closed = true;
                        } else if hit(Pad::JUMP) {
                            s.key_wait = true;
                            s.key_pause = 0x1E;
                            self.events.push(Event::Sound(0));
                        }
                    }
                } else if hit(Pad::CANCEL) {
                    self.options = s.saved.take().unwrap_or(self.options);
                    self.events.push(Event::Sound(2));
                    closed = true;
                } else if hit(Pad::JUMP) && page != 0 {
                    self.events.push(Event::Sound(0));
                    closed = true;
                }
                if !closed {
                    match page {
                        1 | 2 => {
                            let v = if page == 1 { &mut self.options.music } else { &mut self.options.sfx };
                            if hit(Pad::RIGHT) && *v < 10 {
                                *v += 1;
                                self.events.push(Event::Sound(1));
                            }
                            if hit(Pad::LEFT) && *v > 0 {
                                *v -= 1;
                                self.events.push(Event::Sound(1));
                            }
                            let rate = if page == 1 { 8 } else { (self.options.sfx >> 1) + 5 };
                            s.frame_acc += rate;
                            while s.frame_acc > 0xF {
                                s.frame_acc -= 0x10;
                                s.frame = (s.frame + 1) % 0x12;
                            }
                        }
                        3 => {
                            if s.gfx_wait > 0 {
                                s.gfx_wait -= 1;
                            } else {
                                if held(Pad::UP) {
                                    s.gfx_row = (s.gfx_row - 1).max(0);
                                    s.gfx_wait = 0xF;
                                    self.events.push(Event::Sound(0));
                                }
                                if held(Pad::DOWN) {
                                    s.gfx_row = (s.gfx_row + 1).min(GFX_ROWS - 1);
                                    s.gfx_wait = 0xF;
                                    self.events.push(Event::Sound(0));
                                }
                                if held(Pad::LEFT | Pad::RIGHT) {
                                    s.gfx_wait = 0xF;
                                    match s.gfx_row {
                                        0 => self.options.lens_flare = !self.options.lens_flare,
                                        1 if held(Pad::LEFT) => self.options.detail = (self.options.detail - 1).max(0),
                                        1 => self.options.detail = (self.options.detail + 1).min(2),
                                        2 if held(Pad::LEFT) => self.options.gamma = (self.options.gamma - 1).max(0),
                                        2 => self.options.gamma = (self.options.gamma + 1).min(2),
                                        3 => self.options.animated_textures = !self.options.animated_textures,
                                        4 => {
                                            let o = &mut self.options;
                                            o.fullscreen = !o.fullscreen;
                                            o.resolution = if o.fullscreen { [0, 0] } else { step_size(&self.display_sizes[0], o.resolution, 0) };
                                        }
                                        5 => {
                                            let o = &mut self.options;
                                            let by = if held(Pad::LEFT) { -1 } else { 1 };
                                            o.resolution = step_size(&self.display_sizes[o.fullscreen as usize], o.resolution, by);
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if closed {
                    s.page = None;
                }
            }
        }
        if self.options != before {
            let o = self.options;
            self.events.push(Event::Volumes { music: o.music, sfx: o.sfx });
            self.events.push(Event::LensFlare(o.lens_flare));
            self.events.push(Event::Graphics { detail: o.detail, gamma: o.gamma, animated_textures: o.animated_textures });
            if (o.fullscreen, o.resolution) != (before.fullscreen, before.resolution) {
                self.events.push(Event::Display { fullscreen: o.fullscreen, resolution: o.resolution });
            }
        }
    }

    /// Capture tools: the options' graphics page.
    pub fn show_graphics_page(&mut self) {
        self.enter(Screen::Options);
        self.option_screen.page = Some(3);
        self.option_screen.saved = Some(self.options);
    }

    /// Capture tools: the film viewer with every film seen.
    pub fn show_all_movies(&mut self) {
        self.progress.movies = u32::MAX;
        self.open_movies(0);
    }

    /// 0x453FA0 / 0x43A600.
    fn open_movies(&mut self, at: u8) {
        self.movies = Some(MovieList::new(&self.tables, self.progress.movies, at));
        self.enter(Screen::Movies);
    }

    fn movies_tick(&mut self, pressed: Pad) {
        let brightness = self.fade.level;
        let Some(m) = self.movies.as_mut() else { return };
        match m.tick(pressed, brightness, &mut self.fade, &mut self.events) {
            None => {}
            Some(None) => self.enter(Screen::Menu),
            Some(Some(id)) => {
                self.events.push(Event::Movie(id as usize + 10));
                self.open_movies(id);
            }
        }
    }

    fn credits_tick(&mut self, pad: Pad, pressed: Pad) {
        let brightness = self.fade.level;
        let Some(c) = self.credits.as_mut() else { return };
        if c.tick(pad, pressed, brightness, &mut self.fade) {
            self.credits = None;
            self.enter(Screen::Logo(2));
        }
    }
}

/// 0x43A600: the seen movies on a film strip. Entries are (sprite, cell, id).
struct MovieList {
    entries: Vec<(u8, u8, u8)>,
    x: i32,
    target: i32,
    vel: i32,
    clock: i32,
    leaving: i32,
    chosen: Option<u8>,
}

impl MovieList {
    /// `seen` is 0x52F0E7 as bits; movie 0 is always listed.
    fn new(t: &Tables, seen: u32, at: u8) -> MovieList {
        let seen = seen | 1;
        let mut entries = Vec::new();
        for &id in &t.movie_order {
            if seen & (1u32 << id.min(31)) != 0 {
                let e = t.movie_art.get(id as usize).copied().unwrap_or([0, 0]);
                entries.push((e[0], e[1], id));
            }
        }
        let k = entries.iter().position(|e| e.2 == at).unwrap_or(0) as i32;
        let x = k * 0x1000;
        MovieList { entries, x, target: x, vel: 0, clock: 0, leaving: 4000, chosen: None }
    }

    fn at(&self, x: i32) -> usize {
        ((x + 0x800) >> 12).clamp(0, self.entries.len() as i32 - 1) as usize
    }

    /// `Some(choice)` when done: `None` to go back.
    fn tick(&mut self, pressed: Pad, brightness: i32, fade: &mut Fade, events: &mut Vec<Event>) -> Option<Option<u8>> {
        self.clock += 1;
        let hit = |b: u32| pressed.0 & b != 0;
        if self.leaving > 1000 {
            let near = (self.x - self.target).abs() < 0x800;
            if hit(Pad::LEFT) && self.target > 0 && near {
                self.target -= 0x1000;
                events.push(Event::Sound(1));
            }
            if hit(Pad::RIGHT) && (self.target >> 12) + 1 < self.entries.len() as i32 && near {
                self.target += 0x1000;
                events.push(Event::Sound(1));
            }
            self.vel = if self.vel < 0 { (self.vel + 8).min(0) } else { (self.vel - 8).max(0) };
            if self.x < self.target - 0x400 {
                self.vel += 0x10;
            }
            if self.x > self.target + 0x400 {
                self.vel -= 0x10;
            }
            self.vel = self.vel.clamp(-0x80, 0x80);
            self.x += self.vel;
        }
        if self.leaving > 0 && self.leaving < 1000 {
            self.leaving -= 1;
        }
        if self.leaving >= 0x18 && brightness == 0x80 {
            if hit(Pad::CANCEL) {
                self.leaving = 0x35;
                self.chosen = None;
                fade.to(0, 6);
                events.push(Event::Sound(2));
            } else if hit(Pad::JUMP) && !self.entries.is_empty() {
                self.leaving = 0x35;
                self.chosen = Some(self.entries[self.at(self.x)].2);
                fade.to(0, 6);
                events.push(Event::Sound(0));
            }
        }
        (self.leaving <= 0).then_some(self.chosen)
    }

    /// Back to front (0x43A600 draws front to back): the curtain, scrolling a fifth as fast
    /// as the strip; the stills, through the gates; the viewer toy (sprites 0x3C/0x3D, its
    /// lenses colour-keyed) over them; the arrows and the prompt.
    fn draw(&self, f: &mut Frame, sprites: &[Option<SpriteDef>]) {
        f.picture = Some(0x28);
        // The curtain goes under the stills, so it's drawn as panels too.
        let d = self.x >> 6;
        for x in [-d % 0x140, -(d % 0x140) + 0x140] {
            for (off, s, c) in [(0, 0x3E, 0), (0x80, 0x3E, 1), (0x100, 0x3F, 0)] {
                if let Some(Some(sd)) = sprites.get(s) {
                    let [u, v] = sd.cells.get(c).copied().unwrap_or([0, 0]);
                    let (l, w, h) = (x + off, sd.size[0] as f32, sd.size[1] as f32);
                    let uv = [u as f32 / 256.0, v as f32 / 256.0, (u as f32 + w) / 256.0, (v as f32 + h) / 256.0];
                    f.panels.push((sd.texture as u32, [l as f32 / 320.0, 0.0, (l as f32 + w) / 320.0, h / 256.0], uv));
                }
            }
        }
        // The frames: a blank (sprite 0x40), then this movie's still over it, clipped to the
        // two gates (0x4949B0: x, y, clip from, clip to).
        let mut panels = |sx: i32, sprite: usize, cell: usize| {
            for (x0, x1, off) in [(0xD0, 0x108, 0x10C), (0x38, 0x70, 0x72)] {
                if let Some(Some(d)) = sprites.get(sprite) {
                    let [u, v] = d.cells.get(cell).copied().unwrap_or([0, 0]);
                    let (l, w) = (sx + off, d.size[0] as i32);
                    let (a, b) = (l.max(x0), (l + w).min(x1));
                    if b > a {
                        let uv = [(u as i32 + a - l) as f32 / 256.0, v as f32 / 256.0, (u as i32 + b - l) as f32 / 256.0, (v as f32 + d.size[1] as f32) / 256.0];
                        f.panels.push((d.texture as u32, [a as f32 / 320.0, 0x50 as f32 / 256.0, b as f32 / 320.0, (0x50 + d.size[1] as i32) as f32 / 256.0], uv));
                    }
                }
            }
        };
        panels(-(self.x >> 5 & 0x7F), 0x40, 0);
        if !self.entries.is_empty() {
            let e = self.entries[self.at(self.x)];
            panels(-(self.x.wrapping_sub(0x800) >> 5 & 0x7F), e.0 as usize, e.1 as usize);
        }
        let blink = self.clock & 0x3F < 0x30;
        let q = &mut f.quads;
        for (x, s, c) in [(0, 0x3C, 0), (0x80, 0x3C, 1), (0x100, 0x3D, 0)] {
            put(q, sprites, 320.0, x, 0, s, c, [0x80; 3], 0xFF, 0x1000, 0x1000);
        }
        if self.target > 0 && blink {
            put(q, sprites, 320.0, 0x10, 0x70, 0x39, 0, [0x80; 3], 0xFF, 0x1000, 0x1000);
        }
        if (self.target >> 12) + 1 < self.entries.len() as i32 && blink {
            put(q, sprites, 320.0, 0x110, 0x70, 0x39, 1, [0x80; 3], 0xFF, 0x1000, 0x1000);
        }
        font_text_in(&mut f.glyphs, 320.0, 0xD4, 0xA0, "press jump to select");
    }
}

/// 0x43A380: forty lines of up to 63 characters, wrapped round as the text scrolls up.
struct Credits {
    text: Vec<u8>,
    at: usize,
    lines: Vec<String>,
    /// Lines fed so far, the scroll (+8 a tick), the leaving countdown.
    fed: i32,
    t: i32,
    leaving: i32,
    /// 0x49D7A0: ticks to the next picture, and which it is.
    picture_wait: i32,
    picture: u32,
}

impl Credits {
    fn new(text: String) -> Credits {
        Credits { text: text.into_bytes(), at: 0, lines: vec![String::new(); 0x28], fed: 0, t: 0, leaving: 4000, picture_wait: 600, picture: 0 }
    }

    fn feed(&mut self) {
        let due = self.t / 128;
        while self.fed < due {
            let k = ((self.fed + 2) % 0x28) as usize;
            self.fed += 1;
            let mut line = String::new();
            while let Some(&c) = self.text.get(self.at) {
                self.at += 1;
                if c == b'~' {
                    break;
                }
                line.push(c as char);
            }
            self.lines[k] = line;
        }
    }

    fn tick(&mut self, pad: Pad, pressed: Pad, brightness: i32, fade: &mut Fade) -> bool {
        let _ = pad;
        self.feed();
        self.t += 8;
        if self.picture_wait < 1 {
            self.picture_wait = 600;
            self.picture = (self.picture + 1) % 10;
        } else {
            self.picture_wait -= 1;
        }
        if self.leaving > 0 && self.leaving < 1000 {
            self.leaving -= 1;
        }
        let finished = self.at >= self.text.len();
        if (pressed.0 & 0xF000 != 0 || finished) && self.leaving > 0x35 && brightness == 0x80 {
            self.leaving = 0x35;
            fade.to(0, 6);
        }
        self.leaving <= 0
    }

    fn draw(&self, f: &mut Frame) {
        f.picture = Some(0x30 + self.picture);
        f.veil = if self.picture_wait < 0x19 {
            (self.picture_wait * -10 - 1) as u8
        } else if self.picture_wait > 600 - 0x19 {
            (self.picture_wait * 10 - 6000 - 1) as u8
        } else {
            0
        };
        for (k, l) in self.lines.iter().enumerate() {
            let y = (0x140 + 8 * k as i32 - (self.t >> 4) % 0x140).rem_euclid(0x140) - 0x21;
            if !l.is_empty() && y < 0x100 {
                font_text_in(&mut f.glyphs, 320.0, y, 0xA0, l);
            }
        }
    }
}

/// A sprite at (x, y) in a `width`-wide screen, scaled (sx, sy) / 4096 (0x493F40); `mode` as its
/// blend: 0x60 sprites take alpha 0xFF − (mode >> 8).
#[allow(clippy::too_many_arguments)]
fn put(q: &mut Vec<Quad>, sprites: &[Option<SpriteDef>], width: f32, x: i32, y: i32, sprite: usize, cell: usize, color: [u8; 3], mode: i32, sx: i32, sy: i32) {
    let Some(d) = sprites.get(sprite).and_then(|d| d.as_ref()) else { return };
    let alpha = if mode & 0x60 == 0x60 { (0xFF - (mode >> 8)).clamp(0, 0xFF) as u8 } else { 0xFF };
    q.push(Quad {
        sprite,
        cell,
        pos: [x as f32, y as f32],
        size: [(d.size[0] as i32 * sx >> 12) as f32, (d.size[1] as i32 * sy >> 12) as f32],
        width,
        color,
        alpha,
    });
}

/// 0x49B580: a menu line in sprite 0x32, centred; `fade` 0x80 is the plain grey, anything else
/// white with alpha falling as `fade` rises.
fn menu_text(q: &mut Vec<Quad>, sprites: &[Option<SpriteDef>], y: i32, s: &str, fade: i32) {
    let mut x = 0xA0 - 6 * s.len() as i32;
    let (color, mode) = if fade == 0x80 { ([0x80; 3], 0xFF) } else { ([0xFF; 3], fade * 0x200 + 0x60) };
    for c in s.bytes() {
        if c != b' ' {
            let cell = if c == b'\'' { 0x2F } else { c.wrapping_sub(b'a') as usize };
            put(q, sprites, 320.0, x, y, 0x32, cell, color, mode, 0x800, 0x800);
        }
        x += 0xC;
    }
}

/// 0x49D390: a line in texture 31's font, centred on `x`, in a 512-wide screen.
fn font_text(g: &mut Vec<Glyph>, y: i32, x: i32, s: &str) {
    font_text_in(g, 512.0, y, x, s);
}

/// As [`font_text`], in a `width`-wide screen.
fn font_text_in(g: &mut Vec<Glyph>, width: f32, y: i32, x: i32, s: &str) {
    let mut at = x - (s.len() as i32 * 0xD) / 2;
    for c in s.bytes() {
        let cell: Option<(i32, i32)> = match c {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => {
                let k = match c {
                    b'a'..=b'z' => c - b'a',
                    b'A'..=b'Z' => c - b'A',
                    _ => c - 0x16,
                } as i32;
                Some(((k & 7) << 5, (k >> 3) << 5))
            }
            b'!' => Some((0x60, 0xA0)),
            b'\'' => Some((0xE0, 0xA0)),
            b'(' => Some((0xA0, 0xA0)),
            b')' => Some((0xC0, 0xA0)),
            b',' => Some((0xA0, 0x80)),
            b'.' => Some((0x80, 0x80)),
            b'/' => Some((0x20, 0xA0)),
            b':' => Some((0xE0, 0x80)),
            b';' => Some((0xC0, 0x80)),
            b'?' => Some((0x80, 0xA0)),
            b'\\' => Some((0, 0xA0)),
            _ => None,
        };
        if let Some((u, v)) = cell {
            g.push(Glyph { pos: [at as f32, y as f32], size: [16.0, 16.0], width, cell: [u as u8, v as u8] });
        }
        at += 0xD;
    }
}

/// The level select (0x438A50), in the map scene (16). A camera flies between three views of
/// each level: positions from level.dat list 2, the points they look at from list 1, entry
/// level × 3 + view (entry 1 is the overview the first visit starts at).
///
/// - Far from its view (more than 0x2000 object units), the camera's velocity eases (by 1/32
///   across, 1/16 up) towards half the unit direction × 4096 (0x451FD0); close, it is a
///   sixteenth of the way there plus a sine wobble, and every 256 ticks a random view of the
///   three is picked (`rand.dat`). Close, the view also creeps along the look direction (+0x60
///   a tick to 14000 / 1024 of it); moving away pulls it back (−0x100).
/// - The posts in list 3 (pairs: a centre at the bottom and a point one radius out at the
///   top) push it away (0x438790).
/// - It turns towards the look direction by an eighth of the way, at most 0x2000 / (distance
///   / 128 + 0x100) a tick (0x438650; pitch from the squared components), and the drawn
///   position follows by halves.
/// - Left / right move between level 1 and one past the levels done (auto-repeating after
///   0x20 ticks held); jump picks after 0x3C ticks, unless it's the newest level and there
///   aren't enough tokens ("you need more tokens", the count flashing red for 0xC0 ticks);
///   cancel goes back. Leaving fades for 0x1C ticks.
/// - Drawn: the level's collected tokens (sprite 0x36), the total (sprite 0x36 and digits
///   0x3A), the tokens needed and a lock (0x37) on a locked level, arrows (0x39), the level's
///   name. The "jump to select" / "cancel to go back" lines are placed off screen
///   (x = 13 × length − 0x1DB), so they don't show.
/// - Specials 0x57–0x63 run along lists 7 (0x57, 0x58), 8 (0x59–0x5F) and 9 (0x60–0x63), a
///   quarter of a point a tick, turning a quarter of the way to their heading (0x438910).
pub struct Select {
    /// 1–15.
    pub level: i32,
    /// The highest level that can be chosen.
    pub last: i32,
    looks: Vec<[i32; 3]>,
    spots: Vec<[i32; 3]>,
    posts: Vec<[i32; 3]>,
    rails: [Vec<[i32; 3]>; 3],
    random: Vec<u8>,
    rand_at: usize,
    pos: [i32; 3],
    drawn: [i32; 3],
    vel: [i32; 3],
    /// The eased look direction, and the one the camera turns to.
    eased: [i32; 3],
    dir: [i32; 3],
    zoom: i32,
    close: bool,
    view: usize,
    wobble: u32,
    clock: i32,
    anim: i32,
    refused: i32,
    leaving: i32,
    cancelled: bool,
    held: i32,
    pitch: i32,
    yaw: i32,
    phases: [i32; 13],
    piece_yaw: [i32; 13],
}

impl Select {
    fn new(lists: &[PointList], random: Vec<u8>, f: &FrontEnd, s: Summary) -> Select {
        let list = |k: i16| lists.iter().find(|l| l.kind == k).map(|l| l.points.clone()).unwrap_or_default();
        let (looks, spots) = (list(1), list(2));
        let last = s.levels.min(14) as i32 + 1;
        let mut level = f.level as i32;
        let mut shown = f.shown;
        if last < level {
            shown = 0;
            level = last;
        }
        let at = |v: &Vec<[i32; 3]>, k: usize| v.get(k).copied().unwrap_or_default();
        let start = at(&spots, shown * 3 + 1).map(|v| v << 5);
        let k = level as usize * 3 + 1;
        let eased = [0, 1, 2].map(|i| at(&looks, k)[i] - at(&spots, k)[i]);
        if level < last && f.first_clear {
            level += 1;
        }
        let mut sel = Select {
            level,
            last,
            looks,
            spots,
            posts: list(3),
            rails: [list(7), list(8), list(9)],
            random,
            rand_at: 0,
            pos: start,
            drawn: start,
            vel: [0; 3],
            eased,
            dir: eased,
            zoom: 0,
            close: false,
            view: 1,
            wobble: 3,
            clock: 0,
            anim: 0,
            refused: 0,
            leaving: 0,
            cancelled: false,
            held: 0,
            pitch: 0,
            yaw: 0,
            phases: [0x3200, 0x6400, 0x9000, 0x5D00, 0x4D00, 0x4400, 0x2C00, 0x1000, 0xA00, 0x8B00, 0x6E00, 0x3800, 0x1000],
            piece_yaw: [0; 13],
        };
        sel.aim(0x10);
        sel
    }

    fn at(v: &[[i32; 3]], k: usize) -> [i32; 3] {
        v.get(k).copied().unwrap_or_default()
    }

    /// 0x438650: turns yaw and pitch towards `dir`, at most `rate` a tick.
    fn aim(&mut self, rate: i32) {
        let turn = |angle: i32, target: i32| {
            let d = (target - angle) & 0xFFF;
            if d < 0x800 {
                angle + (d >> 3).min(rate)
            } else {
                angle - ((0x1000 - d) >> 3).min(rate)
            }
        };
        let [x, y, z] = self.dir;
        self.yaw = turn(self.yaw, crate::boxes::angle12(x as f32, z as f32)) & 0xFFF;
        let h = (z as i64 * z as i64 + x as i64 * x as i64) as f32;
        let v = if y < 0 { (y as i64 * y as i64) as f32 } else { -((y as i64 * y as i64) as f32) };
        let a = crate::boxes::angle12(v, h);
        self.pitch = turn(self.pitch, -a) & 0xFFF;
    }

    /// One tick; `Some(cancelled)` once it's left.
    fn tick(&mut self, pad: Pad, prev: &mut Pad, s: Summary, fade: &mut Fade, events: &mut Vec<Event>) -> Option<bool> {
        use crate::script::sin_table as sin;
        self.clock += 1;
        self.anim += 1;
        self.move_pieces();
        let k = self.level as usize * 3 + self.view;
        let spot = Self::at(&self.spots, k);
        let mut d = [0, 1, 2].map(|i| self.zoom * self.eased[i] / 1024 + spot[i] * 32 - self.pos[i]);
        let dist2 = d.iter().map(|&v| (v / 128) as i64 * (v / 128) as i64).sum::<i64>();
        while d.iter().any(|v| v.abs() > 0x4000) {
            d = d.map(|v| v >> 1);
        }
        if d.iter().map(|&v| v * v).sum::<i32>() < 0x4000001 {
            self.wobble += 1;
            self.close = true;
            if self.wobble & 0xFF < 3 {
                self.wobble |= 3;
                self.view = self.random.get(self.rand_at).map_or(1, |&r| r as usize % 3);
                self.rand_at = (self.rand_at + 1) % self.random.len().clamp(1, 0x5DC);
            }
            d[0] += sin(self.clock * 0x13) >> 5;
            d[1] += sin(self.clock * 0x17) >> 4;
            d[2] += sin(self.clock * 0x1D) >> 5;
            self.vel = d.map(|v| v >> 4);
        } else {
            let len = d.iter().map(|&v| (v as f32) * (v as f32)).sum::<f32>().sqrt();
            let n = d.map(|v| (v as f32 * 4096.0 / len) as i32);
            self.wobble = 3;
            self.vel[0] += ((n[0] >> 1) - self.vel[0]) >> 5;
            self.vel[1] += ((n[1] >> 1) - self.vel[1]) >> 4;
            self.vel[2] += ((n[2] >> 1) - self.vel[2]) >> 5;
        }
        self.avoid_posts();
        for i in 0..3 {
            self.pos[i] += self.vel[i];
        }
        let k = self.level as usize * 3 + self.view;
        let (look, spot) = (Self::at(&self.looks, k), Self::at(&self.spots, k));
        self.dir = [0, 1, 2].map(|i| look[i] - spot[i]);
        for i in 0..3 {
            self.eased[i] += (self.dir[i] - self.eased[i]) >> 4;
        }
        self.zoom = if self.close { (self.zoom + 0x60).min(14000) } else { (self.zoom - 0x100).max(0) };
        self.aim(0x2000 / ((dist2 as f64).sqrt() as i32 + 0x100));
        for i in 0..3 {
            self.drawn[i] += (self.pos[i] - self.drawn[i]) >> 1;
        }
        // Holding a direction repeats it (every 16 ticks after 0x20).
        if pad == *prev {
            self.held += 1;
            if self.held > 0x20 && self.held & 0xF < 3 {
                self.held |= 3;
                *prev = Pad(0);
            }
        } else {
            self.held = 0;
        }
        let pressed = pad.0 & !prev.0;
        *prev = pad;
        let locked = self.level == self.last && s.tokens < s.needed;
        if pressed & Pad::JUMP != 0 && self.leaving == 0 && self.clock > 0x3C {
            events.push(Event::Sound(0));
            if locked {
                self.refused = 0xC0;
            } else {
                self.leaving = 1;
                fade.to(0, 6);
            }
        }
        if pad.0 & Pad::CANCEL != 0 && self.leaving == 0 && self.clock > 0x3C {
            fade.to(0, 6);
            events.push(Event::Sound(2));
            self.cancelled = true;
            self.leaving = 2;
        } else if self.leaving != 0 {
            self.leaving += self.leaving.signum();
        } else {
            let before = self.level;
            if pressed & Pad::RIGHT != 0 && self.level < self.last {
                self.level += 1;
            } else if pressed & Pad::LEFT != 0 && self.level >= 2 {
                self.level -= 1;
            }
            if self.level != before {
                self.close = false;
                events.push(Event::Sound(1));
            }
        }
        if self.refused > 0 {
            self.refused -= 1;
        }
        (self.leaving.abs() > 0x1B).then_some(self.cancelled)
    }

    /// 0x438790: list 3's posts push the camera's velocity away across.
    fn avoid_posts(&mut self) {
        let p = self.pos.map(|v| v / 32);
        for pair in self.posts.chunks_exact(2) {
            let (a, b) = (pair[0], pair[1]);
            if !(p[1] < a[1] && b[1] < p[1]) {
                continue;
            }
            let r2 = ((b[2] - a[2]) >> 2).pow(2) + ((b[0] - a[0]) >> 2).pow(2);
            let mut v = [p[0] - a[0], 0, p[2] - a[2]];
            let d2 = ((p[2] - a[2]) >> 2).pow(2) + (v[0] >> 2).pow(2);
            if d2 >= r2 {
                continue;
            }
            while v[0].abs() > 0x4000 || v[2].abs() > 0x4000 {
                v = v.map(|c| c >> 1);
            }
            let len = ((v[0] as f32).powi(2) + (v[2] as f32).powi(2)).sqrt().max(1.0);
            let n = v.map(|c| (c as f32 * 4096.0 / len) as i32);
            let push = (0x800 - d2 * 0x800 / r2).min(0x180);
            self.vel[0] += (n[0] * push) >> 12;
            self.vel[2] += (n[2] * push) >> 12;
        }
    }

    fn rail(&self, k: usize) -> &[[i32; 3]] {
        match k {
            0..=1 => &self.rails[0],
            2..=8 => &self.rails[1],
            _ => &self.rails[2],
        }
    }

    /// 0x438910 for each moving piece of the map: on along its rail, turning a quarter of
    /// the way to face back along its travel (the heading + 0x800).
    fn move_pieces(&mut self) {
        for k in 0..13 {
            let before = self.piece(k);
            let len = self.rail(k).len() as i32;
            if len < 6 {
                continue;
            }
            self.phases[k] += 0x40;
            if len - 5 < self.phases[k] >> 8 {
                self.phases[k] = 0;
            }
            if let (Some(a), Some(b)) = (before, self.piece(k)) {
                // 0x438910 passes 0x4520D0 (Δz, −Δx), not (Δx, Δz): a quarter turn on.
                let heading = crate::boxes::angle12((b[2] - a[2]) as f32, (a[0] - b[0]) as f32);
                let d = (self.piece_yaw[k] - heading - 0x800) & 0xFFF;
                self.piece_yaw[k] += if d <= 0x800 { -(d >> 2) } else { (0x1000 - d) >> 2 };
                self.piece_yaw[k] &= 0xFFF;
            }
        }
    }

    /// Position of piece `k` (level units): between two points of its rail.
    fn piece(&self, k: usize) -> Option<[i32; 3]> {
        let rail = self.rail(k);
        let (i, f) = ((self.phases[k] >> 8) as usize, self.phases[k] & 0xFF);
        let (a, b) = (*rail.get(i)?, *rail.get(i + 1)?);
        Some([0, 1, 2].map(|c| (a[c] * (0xFF - f) + b[c] * f) >> 8))
    }

    fn draw(&self, f: &mut Frame, sprites: &[Option<SpriteDef>], p: &Progress, t: &Tables) {
        let s = p.summary(t);
        f.camera = Some((self.drawn, self.pitch, self.yaw));
        // 0x494130: the Etch A Sketch round the view, zooming in from the whole 512 × 384
        // frame to its edge less 55 over the first 55 ticks (0x830C5C, reset on entry).
        let z = self.clock.min(55) as f32;
        let (fx, fy) = (1.0 / (512.0 - 2.0 * z), 1.0 / (384.0 - 2.0 * z));
        for (k, (r, uv)) in t.etch.iter().enumerate() {
            let (x, y) = ((r[0] - z) * fx, (r[1] - z) * fy);
            let rect = [x, y, x + (r[2] - r[0] + 1.0) * fx, y + (r[3] - r[1] + 1.0) * fy];
            f.panels.push((if k < 7 { 0x20 } else { 0x21 }, rect, *uv));
        }
        // Specials 0–99 shown, 100–366 hidden; then for each level up to the last that can be
        // chosen, its blueprint hidden and its finished model shown.
        let mut shown: Vec<bool> = (0..0x16F).map(|k| k < 100).collect();
        for (hide, show) in t.models.iter().take(self.last as usize) {
            for &k in hide {
                if let Some(s) = shown.get_mut(k) {
                    *s = false;
                }
            }
            for &k in show {
                if let Some(s) = shown.get_mut(k) {
                    *s = true;
                }
            }
        }
        f.shown = shown.into_iter().enumerate().collect();
        for k in 0..13 {
            if let Some(pos) = self.piece(k) {
                f.pieces.push((0x57 + k, pos, self.piece_yaw[k]));
            }
        }
        let id = t.order.get(self.level as usize - 1).copied().unwrap_or(0);
        let n = (p.tokens.get(id).copied().unwrap_or(0) & 0x1F).count_ones() as i32;
        let q = &mut f.quads;
        for k in 0..n {
            put(q, sprites, 512.0, (k * 2 - n) * 0x13 + 0x100, 0x32, 0x36, ((k * 4 + 4 + self.anim / 2) & 0x1F) as usize, [0x80; 3], 0x60, 0xCCC, 0x800);
        }
        let red = self.refused > 0 && self.refused & 0x3F >= 0x19;
        let tint = if red { [0x80, 0x20, 0x20] } else { [0x80; 3] };
        put(q, sprites, 320.0, 0xE, 0xC0, 0x36, (self.anim / 2 & 0x1F) as usize, tint, 0xFF, 0x1000, 0x1000);
        put(q, sprites, 512.0, 0x66, 0xD0, 0x3A, (s.tokens / 10 % 10) as usize, tint, 0xFF, 0x1000, 0x1000);
        put(q, sprites, 512.0, 0x73, 0xD0, 0x3A, (s.tokens % 10) as usize, tint, 0xFF, 0x1000, 0x1000);
        let blink = self.clock & 0x3F < 0x30;
        if self.level == self.last && s.tokens < s.needed {
            if blink {
                if s.needed < 10 {
                    put(q, sprites, 512.0, 0xF4, 0x6D, 0x3A, (s.needed % 10) as usize, [0x80; 3], 0x60, 0x181C, 0x181C);
                } else {
                    put(q, sprites, 512.0, 0xE8, 0x6D, 0x3A, (s.needed / 10 % 10) as usize, [0x80; 3], 0x60, 6000, 0x157C);
                    put(q, sprites, 512.0, 0x100, 0x6D, 0x3A, (s.needed % 10) as usize, [0x80; 3], 0x60, 6000, 0x157C);
                }
            }
            put(q, sprites, 320.0, 0x70, 0x58, 0x37, 0, [0x80; 3], 0xFF, 0x1000, 0x1000);
        }
        if self.level > 1 && blink {
            put(q, sprites, 512.0, 0x20, 0x70, 0x39, 0, [0x80; 3], 0xFF, 0x1000, 0x1000);
        }
        if self.level < self.last && blink {
            put(q, sprites, 512.0, 0x1C0, 0x70, 0x39, 1, [0x80; 3], 0xFF, 0x1000, 0x1000);
        }
        if self.refused > 0 && self.refused & 0x3F > 0x18 {
            font_text(&mut f.glyphs, 0x9A, 0x100, "you need more tokens");
        }
        if let Some(name) = t.names.get(self.level as usize) {
            font_text(&mut f.glyphs, 0x20, 0x100, name);
        }
    }
}

/// The results screen (0x4398B0), in scene 0 over picture 0, music `levcomp`.
///
/// - Across the top, the level's title in sprites 0x52 (cells 0xF, the level, 0x10, 0x11) and
///   0x53 (the level), and its five token slots (sprite 0x4C at x 0x24 + 0x34k, y 0x20):
///   tokens held before the level spin, the rest are black.
/// - After 60 ticks, the tokens won this time appear one every 0x1E ticks (sound 1), each in
///   a burst of 15 sparks (sprite 0x50, falling: + 0x18 a tick down, 0x1F ticks). Then the
///   coin count (sprite 0x4E spinning, × 0x4F cell 10, two digits) counts up, one every 3
///   ticks with sound 1.
/// - The five abilities (sprite 0x51, cells 0–4 at x 0x44 + 0x28k, y 0xAD) are lit if held
///   (0x52F2D8 bits 1, 2, 4, 0x10, 8), else black.
/// - A timer from 0x168 counts down and holds between 0x79 and 0xB4; "press jump to exit"
///   blinks while it's between 0x79 and 0xEF. Jump there (sound 0) skips to the end of the
///   counting (timer 0x78), or, once it's done, leaves (timer 0x18). Below 0x18 it fades out;
///   at 0 it's over.
///
/// Approximated: the sparks are drawn blended, not added (mode 0x20).
pub struct Results {
    level: usize,
    before: [bool; 5],
    now: [bool; 5],
    coins: i32,
    abilities: u8,
    timer: i32,
    reveal: i32,
    reveal_mark: i32,
    count: i32,
    count_mark: i32,
    shown: i32,
    blink: i32,
    clock: i32,
    faded: bool,
    rand_at: usize,
    /// Sparks: position and velocity (1/256 pixel), ticks left.
    sparks: Vec<([i32; 2], [i32; 2], i32)>,
}

impl Results {
    fn new(r: LevelResult, level: usize) -> Results {
        let bits = |b: u8| std::array::from_fn(|k| b & (1 << k) != 0);
        let (before, now): ([bool; 5], [bool; 5]) = (bits(r.before), bits(r.now));
        let won = (0..5).filter(|&k| now[k] && !before[k]).count() as i32;
        let mut reveal = won * 0x3C;
        if reveal != 0 {
            reveal += 0x3C;
        }
        let count = r.coins * 3 + 0x10;
        Results {
            level,
            before,
            now,
            coins: r.coins,
            abilities: r.abilities,
            timer: 0x168,
            reveal,
            reveal_mark: reveal - 0x1E,
            count,
            count_mark: count,
            shown: 0,
            blink: 0,
            clock: 0,
            faded: false,
            rand_at: 0,
            sparks: Vec::new(),
        }
    }

    /// One tick; true once it's over.
    fn tick(&mut self, pressed: Pad, fade: &mut Fade, events: &mut Vec<Event>, random: &[u8]) -> bool {
        for (p, v, life) in &mut self.sparks {
            p[0] += v[0];
            p[1] += v[1];
            v[1] += 0x18;
            *life -= 1;
        }
        self.sparks.retain(|s| s.2 > 0);
        if self.timer < 300 {
            if self.reveal < 1 {
                if self.count < 1 {
                    self.shown = (self.shown + 1).min(self.coins);
                } else {
                    if self.count_mark - self.count > 3 {
                        if self.shown < self.coins {
                            events.push(Event::Sound(1));
                        }
                        while self.count_mark - self.count > 3 {
                            self.count_mark -= 3;
                            self.shown = (self.shown + 1).min(self.coins);
                        }
                    }
                    self.count -= 1;
                }
            } else if self.reveal_mark - self.reveal >= 0x1E {
                self.reveal_mark -= 0x1E;
                if let Some(k) = (0..5).find(|&k| !self.before[k] && self.now[k]) {
                    events.push(Event::Sound(1));
                    self.before[k] = true;
                    self.burst(k, random);
                }
                self.reveal -= 1;
            } else {
                self.reveal -= 1;
            }
        }
        if 0x78 < self.timer && self.timer < 0xF0 {
            self.blink = (self.blink + 1) & 0x3F;
        }
        if !(0x78 < self.timer && self.timer < 0xB5) {
            self.timer -= 1;
        }
        if self.timer < 0x18 {
            self.timer = self.timer.max(0);
            if !self.faded {
                fade.to(0, 0xC);
                self.faded = true;
            }
        }
        self.clock += 1;
        if pressed.0 & Pad::JUMP != 0 && 0x78 < self.timer && self.timer < 0xF0 {
            events.push(Event::Sound(0));
            if self.reveal == 0 && self.count == 0 {
                self.timer = 0x18;
            } else {
                self.shown = self.coins;
                self.timer = 0x78;
                self.before = self.now;
            }
        }
        self.timer < 1
    }

    /// 15 sparks from token slot `k`, from four random bytes each.
    fn burst(&mut self, k: usize, random: &[u8]) {
        let r = |i: usize| random.get(i % random.len().max(1)).copied().unwrap_or(0x80) as i32;
        for _ in 0..15 {
            let (a, b, c) = (r(self.rand_at), r(self.rand_at + 1), r(self.rand_at + 2));
            self.rand_at = (self.rand_at + 4) % 0x5DC;
            let dx = (a - 0x80) * 0x10;
            let dy = b * 8 - 0x400;
            let pos = [(k as i32 * 0xD + 0xD) * 0x400 + dx, b * 8 + 0x2400];
            let vel = [dx / 7 + (c >> 4) - 0x10, -0x180 + dy / 7 + (c >> 1)];
            self.sparks.push((pos, vel, 0x1F));
        }
    }

    fn draw(&self, f: &mut Frame, sprites: &[Option<SpriteDef>]) {
        f.picture = Some(0x28);
        let q = &mut f.quads;
        let white = [0xFF; 3];
        let lv = self.level;
        for (x, sprite, cell) in [(0x2C, 0x52, 0xF), (0x60, 0x52, lv), (0x94, 0x52, 0x10), (200, 0x52, 0x11), (0xFC, 0x53, lv)] {
            put(q, sprites, 320.0, x, 0x3C, sprite, cell, white, 0xFF, 0x800, 0x800);
        }
        for k in 0..5 {
            let cell = ((self.clock / 2 + 4 * k as i32) & 0x1F) as usize;
            let color = if self.before[k] { [0x80; 3] } else { [0; 3] };
            put(q, sprites, 320.0, k as i32 * 0x34 + 0x24, 0x20, 0x4C, cell, color, 0, 0x1000, 0x1000);
        }
        for (k, bit) in [1u8, 2, 4, 0x10, 8].into_iter().enumerate() {
            let color = if self.abilities & bit != 0 { white } else { [0; 3] };
            put(q, sprites, 320.0, k as i32 * 0x28 + 0x44, 0xAD, 0x51, k, color, 0xFF, 0x800, 0x800);
        }
        put(q, sprites, 320.0, 0x5C, 0x76, 0x4E, ((10 + self.clock) & 0xF) as usize, [0x80; 3], 0, 0x1000, 0x1000);
        put(q, sprites, 320.0, 0x98, 0x7A, 0x4F, 10, [0x80; 3], 0, 0x1000, 0x1000);
        put(q, sprites, 320.0, 0xBE, 0x7A, 0x4F, (self.shown / 10 % 10) as usize, [0x80; 3], 0, 0x1000, 0x1000);
        put(q, sprites, 320.0, 0xD0, 0x7A, 0x4F, (self.shown % 10) as usize, [0x80; 3], 0, 0x1000, 0x1000);
        for (p, _, life) in &self.sparks {
            put(q, sprites, 320.0, p[0] >> 8, p[1] >> 8, 0x50, (life >> 3) as usize, [0x40, 0x40, 0], 0, 0x1000, 0x1000);
        }
        if 0x78 < self.timer && self.timer < 0xF0 && self.blink < 0x30 {
            font_text_in(&mut f.glyphs, 320.0, 0xDC, 0xA0, "press jump to exit");
        }
    }
}

/// The load and save screens (0x49B9E0), over picture 40 (`save_load256`), in the 512-wide
/// font of 0x49D390 centred on x 0x100.
///
/// - Options (from the main menu): "load / save options" (y 0x19), then "load game",
///   "save game", "main menu" (y 0x4B, 100, 0x7D); up / down (sound 1), jump (sound 0), the
///   chosen line blinking (hidden 10 ticks in 20). Cancel or "main menu": sound 2, out.
/// - Slots: "select slot to load" / "select slot to save" (y 3), slots 1–8 at y 0x21 + 0x17k
///   ("empty slot", or the save's title), the prompt at y 0xDC ("jump:select  cancel:menu",
///   or after a level "jump:save  cancel:continue"). Jump saves ("TOK %d LEV %d") or loads a
///   saved slot, then out; cancel goes back to the options, or after a level, out.
/// - Leaving fades to black at speed 6; the screen ends once the fade is done.
///
/// Approximated: the slots' one-pixel cosine wobble is left out.
pub struct SaveScreen {
    /// 0 options, 1 load slots, 2 save slots, 3 leaving (0x49B9E0's local_440).
    mode: u8,
    pub after_level: bool,
    option: i32,
    slot: usize,
    blink: i32,
    cooldown: i32,
    titles: Vec<Option<String>>,
    dir: std::path::PathBuf,
    loaded: Option<crate::save::Save>,
}

impl SaveScreen {
    fn new(dir: &std::path::Path, after_level: bool) -> SaveScreen {
        let mut s = SaveScreen { mode: if after_level { 2 } else { 0 }, after_level, option: 0, slot: 0, blink: 0x14, cooldown: 0, titles: Vec::new(), dir: dir.to_path_buf(), loaded: None };
        s.read_titles();
        s
    }

    fn read_titles(&mut self) {
        self.titles = (1..=crate::save::SLOTS).map(|k| crate::save::read(&self.dir, k).map(|s| s.title)).collect();
    }

    fn leave(&mut self, fade: &mut Fade) {
        self.mode = 3;
        fade.to(0, 6);
    }

    /// One tick; once over, `Some(the save loaded, if any)`.
    #[allow(clippy::too_many_arguments)]
    fn tick(&mut self, pressed: Pad, fade: &mut Fade, events: &mut Vec<Event>, p: &Progress, level: usize, t: &Tables, defaults: &[u8]) -> Option<Option<crate::save::Save>> {
        self.blink -= 1;
        if self.blink < 0 {
            self.blink += 0x14;
        }
        let ready = self.cooldown < 1;
        self.cooldown = (self.cooldown - 1).max(0);
        let has = |b: u32| pressed.0 & b != 0;
        match self.mode {
            0 if ready => {
                if has(Pad::UP) && self.option > 0 {
                    self.option -= 1;
                    events.push(Event::Sound(1));
                }
                if has(Pad::DOWN) && self.option < 2 {
                    self.option += 1;
                    events.push(Event::Sound(1));
                }
                if has(Pad::JUMP) {
                    if self.option == 2 {
                        events.push(Event::Sound(2));
                        self.leave(fade);
                    } else {
                        self.mode = self.option as u8 + 1;
                        self.slot = 0;
                        self.cooldown = 0x1E;
                        events.push(Event::Sound(0));
                    }
                } else if has(Pad::CANCEL) {
                    events.push(Event::Sound(2));
                    self.leave(fade);
                }
            }
            1 | 2 if ready => {
                if has(Pad::UP) && self.slot > 0 {
                    self.slot -= 1;
                    events.push(Event::Sound(1));
                }
                if has(Pad::DOWN) && self.slot < crate::save::SLOTS - 1 {
                    self.slot += 1;
                    events.push(Event::Sound(1));
                }
                if has(Pad::JUMP) {
                    let n = self.slot + 1;
                    if self.mode == 2 {
                        let mut save = crate::save::read(&self.dir, n).unwrap_or_else(|| crate::save::Save::new_game(defaults));
                        save.store(p, level.saturating_sub(1), t);
                        if let Err(e) = crate::save::write(&self.dir, n, &save) {
                            eprintln!("cannot save to slot {n}: {e}");
                        }
                        self.read_titles();
                        events.push(Event::Sound(0));
                        self.leave(fade);
                    } else if let Some(save) = crate::save::read(&self.dir, n) {
                        self.loaded = Some(save);
                        events.push(Event::Sound(0));
                        self.leave(fade);
                    }
                } else if has(Pad::CANCEL) {
                    events.push(Event::Sound(2));
                    if self.after_level {
                        self.leave(fade);
                    } else {
                        self.mode = 0;
                        self.cooldown = 0x1E;
                    }
                }
            }
            3 if fade.level == 0 => return Some(self.loaded.take()),
            _ => {}
        }
        None
    }

    fn draw(&self, f: &mut Frame) {
        f.picture = Some(0x28);
        let g = &mut f.glyphs;
        let shown = self.blink >= 10;
        match self.mode {
            0 => {
                font_text(g, 0x19, 0x100, "load / save options");
                for (k, (y, s)) in [(0x4B, "load game"), (100, "save game"), (0x7D, "main menu")].into_iter().enumerate() {
                    if k as i32 != self.option || shown {
                        font_text(g, y, 0x100, s);
                    }
                }
            }
            1 | 2 => {
                font_text(g, 3, 0x100, if self.mode == 1 { "select slot to load" } else { "select slot to save" });
                for (k, title) in self.titles.iter().enumerate() {
                    if k != self.slot || shown {
                        font_text(g, 0x21 + 0x17 * k as i32, 0x100, title.as_deref().unwrap_or("empty slot"));
                    }
                }
                let prompt = if self.after_level { "jump:save  cancel:continue" } else { "jump:select  cancel:menu" };
                font_text(g, self.titles.len() as i32 * 0x19 + 0x1C, 0x100, prompt);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables() -> Tables {
        Tables { order: vec![1, 2, 6, 4, 5, 3, 7, 8, 9, 10, 11, 12, 13, 14, 15], names: vec![String::new(); 16], needed: vec![0, 0, 3, 0, 0, 10, 0, 0, 18, 0, 0, 28, 0, 0, 40, 0], models: Vec::new(), etch: Vec::new(), ..Default::default() }
    }

    #[test]
    fn summary_counts_levels_in_campaign_order() {
        let t = tables();
        let mut p = Progress::default();
        assert_eq!(p.summary(&t), Summary { levels: 0, tokens: 0, needed: 0 });
        p.tokens[1] = 0b10011;
        p.tokens[2] = 0b00001;
        // Internal 6 (Bombs Away) is third; internal 4 done without it doesn't count.
        p.tokens[4] = 0b11111;
        assert_eq!(p.summary(&t), Summary { levels: 2, tokens: 4, needed: 3 });
        p.tokens[6] = 0x80;
        assert_eq!(p.summary(&t), Summary { levels: 4, tokens: 9, needed: 0 });
    }

    #[test]
    fn title_and_menu_lead_to_the_level_select() {
        let mut f = FrontEnd::new(tables());
        f.enter(Screen::Title);
        let run = |f: &mut FrontEnd, pad: u32, n: usize| {
            for _ in 0..n {
                f.tick(Pad(pad));
            }
        };
        // Jump before 0x1E ticks does nothing; after, the title fades to the menu.
        run(&mut f, Pad::JUMP, 1);
        run(&mut f, 0, 0x20);
        assert_eq!(f.screen, Screen::Title);
        run(&mut f, Pad::JUMP, 1);
        run(&mut f, 0, 0x17);
        assert_eq!(f.screen, Screen::Menu);
        // Down twice and back up once: "options" is chosen, which returns to the menu.
        run(&mut f, 0, 0x20);
        for b in [Pad::DOWN, Pad::DOWN, Pad::UP] {
            run(&mut f, b, 1);
            run(&mut f, 0, 0x14);
        }
        assert_eq!(f.row, 0x8C);
        // Back to "start game" and pick it.
        run(&mut f, Pad::UP, 1);
        run(&mut f, 0, 0x14);
        run(&mut f, Pad::JUMP, 1);
        run(&mut f, 0, 0x17);
        assert_eq!(f.screen, Screen::Select);
        assert!(f.events.contains(&Event::Sound(0)) && f.events.contains(&Event::Sound(1)));
    }

    #[test]
    fn results_reveal_count_and_leave_on_jump() {
        let mut f = FrontEnd::new(tables());
        f.level = 1;
        f.level_done(Some(LevelResult { before: 1, now: 0b1011, coins: 12, abilities: 0 }));
        assert_eq!(f.screen, Screen::Results);
        // Nothing happens for 60 ticks; two new tokens then take 3 × 0x3C, coins 12 × 3 + 0x10,
        // while the timer holds at 0xB4 (from tick 180) until jump.
        for _ in 0..320 {
            f.tick(Pad(0));
        }
        let r = f.results.as_ref().unwrap();
        assert_eq!(r.before, [true, true, false, true, false]);
        assert_eq!(r.shown, 12);
        assert_eq!(f.events.iter().filter(|e| **e == Event::Sound(1)).count(), 2 + 12);
        assert_eq!(f.screen, Screen::Results);
        // Jump, once it's all counted, leaves: a fade, then (new tokens) "SAVE GAME?".
        f.tick(Pad(Pad::JUMP));
        for _ in 0..0x18 {
            f.tick(Pad(0));
        }
        assert_eq!(f.screen, Screen::SavePrompt);
    }

    #[test]
    fn game_over_returns_to_the_title_with_a_new_game() {
        let mut f = FrontEnd::new(tables());
        f.progress.tokens[1] = 3;
        f.progress.lives = 0;
        f.started = true;
        f.game_over();
        assert_eq!((f.screen, f.screen.variant()), (Screen::GameOver, 1));
        assert_eq!(f.frame(&[]).picture, Some(0x29));
        // A press in the first 60 ticks is ignored; after, it cuts to the fade.
        f.tick(Pad(Pad::JUMP));
        f.tick(Pad(0));
        for _ in 0..100 {
            f.tick(Pad(0));
        }
        assert_eq!(f.screen, Screen::GameOver);
        f.tick(Pad(Pad::JUMP));
        for _ in 0..0x18 {
            f.tick(Pad(0));
        }
        assert_eq!(f.screen, Screen::Title);
        assert_eq!(f.progress, Progress::default());
        assert!(!f.started);
    }

    #[test]
    fn save_after_a_level_then_load_from_the_menu() {
        let dir = std::env::temp_dir().join(format!("ts2-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut f = FrontEnd::new(tables());
        f.save_dir = dir.clone();
        let run = |f: &mut FrontEnd, pad: u32, n: usize| {
            for _ in 0..n {
                f.tick(Pad(pad));
            }
        };
        // Level 2 done with a new token: the results, then "SAVE GAME?" (yes), slot 3.
        f.level = 2;
        f.progress.tokens[1] = 1;
        f.progress.tokens[2] = 4;
        f.level_done(Some(LevelResult { before: 0, now: 4, coins: 0, abilities: 0 }));
        run(&mut f, 0, 320);
        run(&mut f, Pad::JUMP, 1);
        run(&mut f, 0, 0x18);
        assert_eq!(f.screen, Screen::SavePrompt);
        // Jump counts once it has faded in (3 a tick).
        run(&mut f, 0, 50);
        run(&mut f, Pad::JUMP, 1);
        run(&mut f, 0, 0x36);
        assert_eq!(f.screen, Screen::Saves);
        run(&mut f, 0, 40);
        for _ in 0..2 {
            run(&mut f, Pad::DOWN, 1);
            run(&mut f, 0, 1);
        }
        run(&mut f, Pad::JUMP, 1);
        run(&mut f, 0, 60);
        assert_eq!(f.screen, Screen::Select);
        let saved = crate::save::read(&dir, 3).unwrap();
        assert_eq!(saved.title, "TOK 2 LEV 2");
        assert_eq!(saved.level(), 1);

        // A new session: main menu → load game → load game → slot 3.
        let mut f = FrontEnd::new(tables());
        f.save_dir = dir.clone();
        f.open_saves(false);
        run(&mut f, 0, 40);
        run(&mut f, Pad::JUMP, 1);
        run(&mut f, 0, 40);
        for _ in 0..2 {
            run(&mut f, Pad::DOWN, 1);
            run(&mut f, 0, 1);
        }
        run(&mut f, Pad::JUMP, 1);
        run(&mut f, 0, 60);
        assert_eq!(f.screen, Screen::Menu);
        assert!(f.started, "continue game");
        assert_eq!((f.progress.tokens[1], f.progress.tokens[2], f.level), (1, 4, 2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_graphics_page_switches_display_mode_and_resolution() {
        let mut f = FrontEnd::new(tables());
        f.display_sizes = [vec![[1280, 720], [1920, 1080], [2560, 1440]], vec![[1920, 1080], [0, 0]]];
        f.show_graphics_page();
        let press = |f: &mut FrontEnd, b: u32| {
            for _ in 0..0x10 {
                f.tick(Pad(0));
            }
            f.tick(Pad(b));
        };
        for _ in 0..5 {
            press(&mut f, Pad::DOWN);
        }
        f.events.clear();
        press(&mut f, Pad::RIGHT);
        assert_eq!(f.options.resolution, [1920, 1080]);
        press(&mut f, Pad::UP);
        press(&mut f, Pad::RIGHT);
        assert!(f.options.fullscreen);
        assert_eq!(f.options.resolution, [0, 0], "fullscreen starts at the monitor's own size");
        let shown: Vec<_> = f.events.iter().filter_map(|e| if let Event::Display { fullscreen, resolution } = e { Some((*fullscreen, *resolution)) } else { None }).collect();
        assert_eq!(shown, vec![(false, [1920, 1080]), (true, [0, 0])]);
        assert_eq!(step_size(&f.display_sizes[0], [1600, 900], 0), [1280, 720], "an unlisted size goes to the nearest by area");
    }

    #[test]
    fn the_film_viewer_plays_the_film_chosen() {
        let mut f = FrontEnd::new(Tables { movie_order: vec![0, 1, 2], ..tables() });
        f.progress.movies = 1 << 1 | 1;
        f.open_movies(0);
        for _ in 0..200 {
            f.tick(Pad(0));
        }
        f.events.clear();
        f.tick(Pad(Pad::RIGHT));
        for _ in 0..200 {
            f.tick(Pad(0));
        }
        f.tick(Pad(Pad::JUMP));
        for _ in 0..200 {
            f.tick(Pad(0));
        }
        let films: Vec<_> = f.events.iter().filter_map(|e| if let Event::Movie(n) = e { Some(*n) } else { None }).collect();
        assert_eq!(films, vec![11]);
        assert_eq!(f.screen, Screen::Movies, "back on the strip after it");
    }

    #[test]
    fn movies_at_startup_and_once_per_level() {
        let mut f = FrontEnd::new(tables());
        let movies = |f: &FrontEnd| f.events.iter().filter_map(|e| if let Event::Movie(n) = e { Some(*n) } else { None }).collect::<Vec<_>>();
        // The two stills first (a press before 300 ticks left is ignored), then the movies.
        assert_eq!(f.screen, Screen::Logo(2));
        assert!(movies(&f).is_empty());
        f.tick(Pad(Pad::JUMP));
        f.tick(Pad(0));
        assert_eq!(f.screen, Screen::Logo(2));
        for _ in 0..1200 {
            f.tick(Pad(0));
        }
        assert_eq!(f.screen, Screen::Title);
        assert_eq!(movies(&f), vec![2, 0, 1, 10]);
        f.events.clear();
        // Level 1's intro the first time it's played, not the second; level 3 (a boss) none.
        for _ in 0..2 {
            f.level = 1;
            f.screen = Screen::Select;
            f.movie_once(1, false);
        }
        assert_eq!(movies(&f), vec![11]);
        let mut save = crate::save::Save::new_game(&[]);
        save.store(&f.progress, 0, &f.tables);
        assert_eq!(save.progress().movies, f.progress.movies, "kept in saves");
    }

        #[test]
    fn a_level_starts_with_its_picture() {
        let mut f = FrontEnd::new(tables());
        f.start_level(2);
        assert_eq!(f.screen, Screen::Loading(2));
        assert_eq!(f.screen.scene(&f.tables), crate::campaign::LOADING + 2);
        for _ in 0..0x1B {
            f.tick(Pad(0));
            assert_eq!(f.screen, Screen::Loading(2));
        }
        f.tick(Pad(0));
        assert_eq!(f.screen, Screen::Play(2));
    }

    #[test]
    fn loading_pictures_name_the_gfx_files() {
        let g = std::path::Path::new("G");
        assert!(crate::campaign::variant_path(g, crate::campaign::LOADING, 0).ends_with("gfx/loading.ngn"));
        assert!(crate::campaign::variant_path(g, crate::campaign::LOADING + 1, 0).ends_with("gfx/level1a.ngn"));
        assert!(crate::campaign::variant_path(g, crate::campaign::LOADING + 15, 0).ends_with("gfx/level5c.ngn"));
    }

    #[test]
    fn the_title_starts_the_demo_when_left_alone() {
        let mut f = FrontEnd::new(tables());
        f.enter(Screen::Title);
        for _ in 0..901 {
            f.tick(Pad(0));
        }
        assert_eq!(f.screen, Screen::Title, "fading out");
        for _ in 0..0x17 {
            f.tick(Pad(0));
        }
        assert_eq!(f.screen, Screen::Loading(0));
        for _ in 0..0x1C {
            f.tick(Pad(0));
        }
        assert_eq!(f.screen, Screen::Demo(1));
        assert!(f.events.iter().any(|e| matches!(e, Event::Demo(1))), "level 1's pad");
        f.demo_done();
        assert_eq!(f.screen, Screen::Title);
        assert_eq!(f.demo_level(), 4, "then the next in turn");
    }

    #[test]
    fn options_change_and_cancel_restores() {
        let mut f = FrontEnd::new(tables());
        f.enter(Screen::Options);
        let press = |f: &mut FrontEnd, b: u32| {
            f.tick(Pad(0));
            f.tick(Pad(b));
        };
        press(&mut f, Pad::DOWN);
        for _ in 0..40 {
            f.tick(Pad(0));
        }
        press(&mut f, Pad::JUMP);
        assert_eq!(f.option_screen.page, Some(1), "music volume");
        press(&mut f, Pad::RIGHT);
        assert_eq!(f.options.music, 9);
        assert!(f.events.iter().any(|e| matches!(e, Event::Volumes { music: 9, sfx: 8 })));
        press(&mut f, Pad::CANCEL);
        assert_eq!((f.option_screen.page, f.options.music), (None, 8));
        // The controller page: space waits for a key, which the viewer hands over.
        f.option_screen.row = 1;
        f.option_screen.y = OPTION_ROWS[1] << 8;
        press(&mut f, Pad::JUMP);
        assert_eq!(f.option_screen.page, Some(0));
        press(&mut f, Pad::JUMP);
        assert!(f.option_screen.key_wait);
        for _ in 0..0x1F {
            f.tick(Pad(0));
        }
        assert_eq!(f.capturing(), Some(0));
        f.capture_done(vec!["j".into()]);
        assert_eq!((f.capturing(), f.key_names[0].as_str()), (None, "j"));
        for _ in 0..0x1F {
            f.tick(Pad(0));
        }
        press(&mut f, Pad::CANCEL);
        assert_eq!(f.option_screen.page, None);
        press(&mut f, Pad::CANCEL);
        for _ in 0..0x2D {
            f.tick(Pad(0));
        }
        assert_eq!(f.screen, Screen::Menu);
    }

    #[test]
    fn movies_list_only_the_seen_ones() {
        let t = Tables { movie_order: vec![0, 1, 2], movie_art: vec![[0x42, 1], [0x41, 3], [0x43, 4]], ..tables() };
        let m = MovieList::new(&t, 1 << 2, 2);
        assert_eq!(m.entries, vec![(0x42, 1, 0), (0x43, 4, 2)], "0 is always there");
        assert_eq!(m.x, 0x1000, "opens on the one last played");
    }

    #[test]
    fn credits_feed_lines_and_finish() {
        let mut c = Credits::new("one~two~".to_string());
        let mut fade = Fade { level: 0x80, target: 0x80, speed: 6 };
        let mut done = false;
        for _ in 0..200 {
            done |= c.tick(Pad(0), Pad(0), fade.level, &mut fade);
            fade.step();
        }
        assert!(c.lines.iter().any(|l| l == "one") && c.lines.iter().any(|l| l == "two"));
        assert!(done, "the text ran out and it faded");
    }

#[test]
    fn exit_quits() {
        let mut f = FrontEnd::new(tables());
        f.enter(Screen::Menu);
        for _ in 0..4 {
            f.tick(Pad(Pad::DOWN));
            for _ in 0..0x14 {
                f.tick(Pad(0));
            }
        }
        f.tick(Pad(Pad::JUMP));
        assert_eq!(f.screen, Screen::Quit);
    }

    #[test]
    fn font_cells() {
        let mut g = Vec::new();
        font_text(&mut g, 0, 0x100, "a z9!");
        let cells: Vec<_> = g.iter().map(|g| g.cell).collect();
        assert_eq!(cells, vec![[0, 0], [0x20, 0x60], [0x60, 0x80], [0x60, 0xA0]]);
        assert_eq!(g[0].pos[0], (0x100 - 5 * 0xD / 2) as f32);
    }
}
