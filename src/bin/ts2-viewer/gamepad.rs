//! Controllers. A controller's state becomes the original's pad bits, and those the fixed keys
//! the rest of the viewer reads (after the player's keyboard bindings, which don't apply here),
//! held apart from the keyboard's so that letting go of one doesn't let go of the other.

use ts2::controls::{ACTIONS, Binds};
use ts2::game;
use winit::keyboard::KeyCode;

/// The original's pad bits (the PlayStation layout).
pub mod bit {
    pub const SELECT: u16 = 1;
    pub const L3: u16 = 2;
    pub const R3: u16 = 4;
    pub const START: u16 = 8;
    pub const UP: u16 = 0x10;
    pub const RIGHT: u16 = 0x20;
    pub const DOWN: u16 = 0x40;
    pub const LEFT: u16 = 0x80;
    pub const L2: u16 = 0x100;
    pub const R2: u16 = 0x200;
    pub const L1: u16 = 0x400;
    pub const R1: u16 = 0x800;
    pub const TRIANGLE: u16 = 0x1000;
    pub const CIRCLE: u16 = 0x2000;
    pub const CROSS: u16 = 0x4000;
    pub const SQUARE: u16 = 0x8000;
    pub const DIRECTIONS: u16 = 0xF0;
    pub const ALL: [u16; 16] = [SELECT, L3, R3, START, UP, RIGHT, DOWN, LEFT, L2, R2, L1, R1, TRIANGLE, CIRCLE, CROSS, SQUARE];
}

/// What a controller is doing. Sticks are in the original's units (±0x8000, right and up
/// positive) in steps of 0x100, as it read them (0x414AF0).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct State {
    pub buttons: u16,
    pub left: [i32; 2],
    pub right: [i32; 2],
}

impl State {
    /// The buttons, with the left stick pushed past the dead zone as the d-pad.
    fn bits(&self) -> u16 {
        self.buttons | game::stick_bits(self.left) as u16
    }
}

/// A stick axis from −1..1.
pub fn axis(v: f32) -> i32 {
    ((v.clamp(-1.0, 1.0) * 128.0).round() as i32) * 0x100
}

/// Where the buttons go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Context {
    /// The front end, a movie, or the level's own viewer.
    #[default]
    Menu,
    Pause,
    Level,
    /// Deviation (mod): first person with walking: R2 fires too, the thumb being on the stick.
    Shooter,
    /// The attract demo: any button ends it, none is held.
    Demo,
}

/// The fixed key behind a pad bit.
fn key(ctx: Context, b: u16) -> Option<KeyCode> {
    use Context::*;
    Some(match b {
        _ if ctx == Demo => return None,
        bit::UP => KeyCode::KeyW,
        bit::DOWN => KeyCode::KeyS,
        bit::LEFT => KeyCode::KeyA,
        bit::RIGHT => KeyCode::KeyD,
        bit::CROSS => KeyCode::Space,
        bit::TRIANGLE => KeyCode::Backspace,
        bit::START if ctx == Menu => KeyCode::Enter,
        bit::START => KeyCode::Escape,
        bit::CIRCLE if matches!(ctx, Menu | Pause) => KeyCode::Backspace,
        _ if matches!(ctx, Menu | Pause) => return None,
        bit::CIRCLE => KeyCode::KeyE,
        bit::SQUARE => KeyCode::ControlLeft,
        bit::L1 => KeyCode::KeyQ,
        bit::R1 => KeyCode::KeyX,
        bit::L2 => KeyCode::Delete,
        bit::R2 if ctx == Shooter => KeyCode::ControlLeft,
        bit::R2 => KeyCode::PageDown,
        _ => return None,
    })
}

/// The player's button for each row of [`ACTIONS`]: a button bound to a row acts as that row's
/// own. Only in a level: menus keep their buttons, so they can always be used.
pub type Buttons = Binds<u16>;

pub fn default_buttons() -> Buttons {
    Binds::new(ACTIONS.iter().map(|a| a.1 as u16).collect())
}

/// Rows whose button can be changed: not the directions or Start.
fn bindable(row: usize) -> bool {
    ACTIONS.get(row).is_some_and(|a| a.1 as u16 & (bit::DIRECTIONS | bit::START) == 0)
}

/// A press while the controls page waits for `row`'s button: true if it was taken.
pub fn bind(buttons: &mut Buttons, row: usize, b: u16) -> bool {
    let ok = bindable(row) && b & (bit::DIRECTIONS | bit::START) == 0;
    if ok {
        buttons.bind(row, b);
    }
    ok
}

const NAMES: [(u16, &str, &str); 16] = [
    (bit::CROSS, "a", "cross"),
    (bit::CIRCLE, "b", "circle"),
    (bit::SQUARE, "x", "square"),
    (bit::TRIANGLE, "y", "triangle"),
    (bit::L1, "lb", "l1"),
    (bit::R1, "rb", "r1"),
    (bit::L2, "lt", "l2"),
    (bit::R2, "rt", "r2"),
    (bit::L3, "ls", "l3"),
    (bit::R3, "rs", "r3"),
    (bit::SELECT, "view", "create"),
    (bit::START, "start", "options"),
    (bit::UP, "stick", "stick"),
    (bit::DOWN, "stick", "stick"),
    (bit::LEFT, "stick", "stick"),
    (bit::RIGHT, "stick", "stick"),
];

/// A button's name on an Xbox or a PlayStation controller.
pub fn label(b: u16, sony: bool) -> &'static str {
    NAMES.iter().find(|n| n.0 == b).map_or("", |n| if sony { n.2 } else { n.1 })
}

/// The settings file: `jump = a` a row (`-` for none) and the pause menu's camera mode.
pub fn settings_text(buttons: &Buttons, active_camera: bool) -> String {
    let mut s = format!("camera mode = {}\n", if active_camera { "active" } else { "passive" });
    for (row, a) in ACTIONS.iter().enumerate().filter(|(row, _)| bindable(*row)) {
        s += &format!("{} = {}\n", a.0, buttons.keys[row].map_or("-", |b| label(b, false)));
    }
    s
}

/// What it says; anything missing or unknown keeps its default.
pub fn read_settings(text: &str) -> (Buttons, bool) {
    let (mut buttons, mut active) = (default_buttons(), true);
    for (name, v) in text.lines().filter_map(|l| l.split_once('=')).map(|(a, b)| (a.trim(), b.trim())) {
        if name == "camera mode" {
            active = v != "passive";
        } else if let Some(row) = ACTIONS.iter().position(|a| a.0 == name).filter(|r| bindable(*r)) {
            if v == "-" {
                buttons.keys[row] = None;
            } else if let Some(n) = NAMES.iter().find(|n| n.1 == v && n.0 & (bit::DIRECTIONS | bit::START) == 0) {
                buttons.keys[row] = Some(n.0);
            }
        }
    }
    (buttons, active)
}

/// The controller as the viewer sees it.
#[derive(Debug, Default)]
pub struct Pad {
    /// The buttons really down, those waiting to be let go because the bindings began or
    /// stopped applying to them, and whether they apply.
    physical: u16,
    ignore: u16,
    bound: bool,
    /// The last thing pressed was on the controller (for the hints).
    pub in_use: bool,
    ctx: Context,
    /// As the controller last was.
    raw: State,
    /// Buttons down that do nothing until let go: their meaning changed while they were held.
    stale: u16,
    /// What counts: the state less the stale buttons.
    live: State,
}

impl Pad {
    /// The controller's own state, through the player's bindings. Also the buttons just pressed.
    pub fn bindings(&mut self, mut s: State, ctx: Context, buttons: &Buttons) -> (State, u16) {
        let fresh = s.buttons & !self.physical;
        let before = s.buttons & self.physical;
        self.physical = s.buttons;
        self.in_use |= fresh != 0;
        let bound = matches!(ctx, Context::Level | Context::Shooter);
        let down = |held: u16| bit::ALL.into_iter().filter(move |b| held & b != 0);
        if bound != self.bound {
            self.bound = bound;
            self.ignore |= down(before).filter(|&b| buttons.translate(b) != Some(b)).fold(0, |a, b| a | b);
        }
        self.ignore &= s.buttons;
        s.buttons &= !self.ignore;
        if bound {
            s.buttons = down(s.buttons).filter_map(|b| buttons.translate(b)).fold(0, |a, b| a | b);
        }
        (s, fresh)
    }

    /// Takes the controller's state; returns the keys newly pressed.
    pub fn update(&mut self, state: State, ctx: Context) -> Vec<KeyCode> {
        for b in bit::ALL.into_iter().filter(|b| b & bit::DIRECTIONS == 0) {
            if key(self.ctx, b) != key(ctx, b) {
                self.stale |= b & self.live.buttons;
            }
        }
        self.ctx = ctx;
        self.raw = state;
        self.stale &= state.buttons;
        let before = self.live.bits();
        self.live = State { buttons: state.buttons & !self.stale, ..state };
        let fresh = self.live.bits() & !before;
        if ctx == Context::Demo {
            return if fresh != 0 { vec![KeyCode::Space] } else { Vec::new() };
        }
        bit::ALL.into_iter().filter(|b| fresh & b != 0).filter_map(|b| key(ctx, b)).collect()
    }

    /// The same state in a new context.
    pub fn refresh(&mut self, ctx: Context) -> Vec<KeyCode> {
        self.update(self.raw, ctx)
    }

    /// Forgets everything held: the buttons down now have to be pressed again.
    pub fn drop_held(&mut self) {
        self.stale |= self.raw.buttons;
        self.live = State::default();
    }

    /// The window lost focus: the same, with the sticks, for whatever is down on coming back.
    pub fn focus_lost(&mut self) {
        self.raw = State { buttons: !bit::DIRECTIONS, ..State::default() };
        self.drop_held();
    }

    /// What counts now: recordings keep this.
    pub fn state(&self) -> State {
        self.live
    }

    pub fn held(&self) -> impl Iterator<Item = KeyCode> + '_ {
        let bits = self.live.bits();
        bit::ALL.into_iter().filter(move |b| bits & b != 0).filter_map(|b| key(self.ctx, b))
    }

    pub fn holds(&self, k: KeyCode) -> bool {
        self.held().any(|h| h == k)
    }
}

/// The controllers plugged in.
pub struct Controllers(gilrs::Gilrs);

impl Controllers {
    pub fn open() -> Option<Controllers> {
        // No filters: the original's own dead zones apply. A trigger counts from a third down.
        match gilrs::GilrsBuilder::new().with_default_filters(false).set_axis_to_btn(0.35, 0.25).build() {
            Ok(g) => Some(Controllers(g)),
            Err(e) => {
                eprintln!("controllers: {e}");
                None
            }
        }
    }

    /// Whether one is a PlayStation controller (its buttons have other names).
    pub fn sony(&self) -> bool {
        self.0.gamepads().any(|(_, g)| g.vendor_id() == Some(0x054C))
    }

    /// All of them as one, so any can be picked up. A button tapped since the last call counts
    /// as down even if it is up again.
    pub fn read(&mut self) -> State {
        use gilrs::{Axis, EventType};
        let mut s = State::default();
        while let Some(e) = self.0.next_event() {
            match e.event {
                EventType::ButtonPressed(b, _) => s.buttons |= button(b),
                EventType::Connected => println!("controller connected: {}", self.0.gamepad(e.id).name()),
                EventType::Disconnected => println!("controller disconnected"),
                _ => {}
            }
        }
        let further = |a: [i32; 2], b: [i32; 2]| if b[0].abs().max(b[1].abs()) > a[0].abs().max(a[1].abs()) { b } else { a };
        for (_, g) in self.0.gamepads() {
            for b in BUTTONS {
                if g.is_pressed(b) {
                    s.buttons |= button(b);
                }
            }
            // Some controllers report the d-pad as axes.
            let d = [axis(g.value(Axis::DPadX)), axis(g.value(Axis::DPadY))];
            s.buttons |= game::stick_bits(d) as u16;
            s.left = further(s.left, [axis(g.value(Axis::LeftStickX)), axis(g.value(Axis::LeftStickY))]);
            s.right = further(s.right, [axis(g.value(Axis::RightStickX)), axis(g.value(Axis::RightStickY))]);
        }
        s
    }
}

const BUTTONS: [gilrs::Button; 16] = {
    use gilrs::Button::*;
    [South, East, West, North, LeftTrigger, RightTrigger, LeftTrigger2, RightTrigger2, Start, Select, LeftThumb, RightThumb, DPadUp, DPadDown, DPadLeft, DPadRight]
};

/// By position: South is A or Cross. gilrs calls the shoulder buttons triggers, and the
/// triggers `Trigger2`.
fn button(b: gilrs::Button) -> u16 {
    use gilrs::Button::*;
    match b {
        South => bit::CROSS,
        East => bit::CIRCLE,
        West => bit::SQUARE,
        North => bit::TRIANGLE,
        LeftTrigger => bit::L1,
        RightTrigger => bit::R1,
        LeftTrigger2 => bit::L2,
        RightTrigger2 => bit::R2,
        Start => bit::START,
        Select => bit::SELECT,
        LeftThumb => bit::L3,
        RightThumb => bit::R3,
        DPadUp => bit::UP,
        DPadDown => bit::DOWN,
        DPadLeft => bit::LEFT,
        DPadRight => bit::RIGHT,
        _ => 0,
    }
}

/// `--shot`'s names for the buttons (`+Pad:A`).
pub fn named(s: &str) -> Option<u16> {
    Some(match s {
        "A" => bit::CROSS,
        "B" => bit::CIRCLE,
        "X" => bit::SQUARE,
        "Y" => bit::TRIANGLE,
        "LB" => bit::L1,
        "RB" => bit::R1,
        "LT" => bit::L2,
        "RT" => bit::R2,
        "Start" => bit::START,
        "View" => bit::SELECT,
        "LS" => bit::L3,
        "RS" => bit::R3,
        "Up" => bit::UP,
        "Down" => bit::DOWN,
        "Left" => bit::LEFT,
        "Right" => bit::RIGHT,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [KeyCode; 0] = [];

    fn down(buttons: u16) -> State {
        State { buttons, ..State::default() }
    }

    #[test]
    fn buttons_press_once_and_stay_held() {
        let mut p = Pad::default();
        assert_eq!(p.update(down(bit::CROSS), Context::Level), [KeyCode::Space]);
        assert_eq!(p.update(down(bit::CROSS), Context::Level), NONE);
        assert!(p.holds(KeyCode::Space));
        p.update(down(0), Context::Level);
        assert!(!p.holds(KeyCode::Space));
    }

    #[test]
    fn every_button_has_its_key_in_a_level() {
        let want = [
            ("A", KeyCode::Space),
            ("B", KeyCode::KeyE),
            ("X", KeyCode::ControlLeft),
            ("Y", KeyCode::Backspace),
            ("LB", KeyCode::KeyQ),
            ("RB", KeyCode::KeyX),
            ("LT", KeyCode::Delete),
            ("RT", KeyCode::PageDown),
            ("Start", KeyCode::Escape),
            ("Up", KeyCode::KeyW),
            ("Down", KeyCode::KeyS),
            ("Left", KeyCode::KeyA),
            ("Right", KeyCode::KeyD),
        ];
        for (name, k) in want {
            assert_eq!(Pad::default().update(down(named(name).unwrap()), Context::Level), [k], "{name}");
        }
        assert_eq!(Pad::default().update(down(bit::R2), Context::Shooter), [KeyCode::ControlLeft]);
    }

    #[test]
    fn menus_never_see_escape_which_would_close_the_window() {
        for b in bit::ALL {
            assert!(!Pad::default().update(down(b), Context::Menu).contains(&KeyCode::Escape));
        }
        assert_eq!(Pad::default().update(down(bit::CIRCLE), Context::Menu), [KeyCode::Backspace]);
    }

    #[test]
    fn the_stick_is_the_d_pad_past_the_dead_zone() {
        let mut p = Pad::default();
        let stick = |x: f32, y: f32| State { left: [axis(x), axis(y)], ..State::default() };
        assert_eq!(p.update(stick(0.3, -0.3), Context::Menu), NONE);
        assert_eq!(p.update(stick(0.0, -0.5), Context::Menu), [KeyCode::KeyS]);
        assert_eq!(p.update(stick(0.0, -1.0), Context::Menu), NONE);
    }

    #[test]
    fn unplugging_lets_everything_go() {
        let mut p = Pad::default();
        p.update(State { buttons: bit::CROSS | bit::SQUARE, left: [0, 0x8000], right: [0x8000, 0] }, Context::Level);
        assert!(p.holds(KeyCode::KeyW) && p.holds(KeyCode::ControlLeft));
        // No controller reads as the default state.
        p.update(State::default(), Context::Level);
        assert_eq!(p.held().count(), 0);
        assert_eq!(p.state(), State::default());
        // Plugged back in, it works at once.
        assert_eq!(p.update(down(bit::CROSS), Context::Level), [KeyCode::Space]);
    }

    #[test]
    fn a_button_that_changes_meaning_waits_to_be_let_go() {
        let mut p = Pad::default();
        p.update(down(bit::CIRCLE), Context::Pause);
        // B closed the pause menu: it mustn't charge a spin.
        assert_eq!(p.refresh(Context::Level), NONE);
        assert_eq!(p.update(down(bit::CIRCLE), Context::Level), NONE);
        assert!(!p.holds(KeyCode::KeyE));
        p.update(down(0), Context::Level);
        assert_eq!(p.update(down(bit::CIRCLE), Context::Level), [KeyCode::KeyE]);
    }

    #[test]
    fn dropped_buttons_wait_to_be_let_go() {
        let mut p = Pad::default();
        p.update(down(bit::CROSS), Context::Menu);
        p.drop_held();
        assert_eq!(p.held().count(), 0);
        assert_eq!(p.update(down(bit::CROSS), Context::Level), NONE);
        p.update(down(0), Context::Level);
        assert_eq!(p.update(down(bit::CROSS), Context::Level), [KeyCode::Space]);
    }

    #[test]
    fn losing_focus_lets_go_and_ignores_what_is_down_on_return() {
        let mut p = Pad::default();
        p.update(State { buttons: bit::SQUARE, left: [0, 0x8000], right: [0; 2] }, Context::Level);
        p.focus_lost();
        p.refresh(Context::Level);
        assert_eq!(p.held().count(), 0);
        assert_eq!(p.update(down(bit::SQUARE | bit::CROSS), Context::Level), NONE);
        p.update(down(0), Context::Level);
        assert_eq!(p.update(down(bit::CROSS), Context::Level), [KeyCode::Space]);
    }

    #[test]
    fn a_bound_button_acts_as_the_rows_own_in_a_level_but_not_in_menus() {
        let (mut p, mut b) = (Pad::default(), default_buttons());
        assert!(bind(&mut b, 4, bit::L3), "jump");
        let mut press = |buttons, ctx| {
            p.bindings(down(0), ctx, &b);
            let s = p.bindings(down(buttons), ctx, &b).0;
            Pad::default().update(s, ctx)
        };
        assert_eq!(press(bit::L3, Context::Level), [KeyCode::Space]);
        assert_eq!(press(bit::CROSS, Context::Level), NONE, "jump has left A");
        assert_eq!(press(bit::CROSS, Context::Menu), [KeyCode::Space]);
    }

    #[test]
    fn a_rebound_button_held_out_of_a_menu_waits_to_be_let_go() {
        let (mut p, mut b) = (Pad::default(), default_buttons());
        bind(&mut b, 5, bit::CROSS);
        p.bindings(down(bit::CROSS), Context::Pause, &b);
        assert_eq!(p.bindings(down(bit::CROSS), Context::Level, &b).0, down(0), "resuming with A mustn't fire");
        p.bindings(down(0), Context::Level, &b);
        assert_eq!(p.bindings(down(bit::CROSS), Context::Level, &b).0, down(bit::SQUARE));
    }

    #[test]
    fn a_rebound_button_pressed_as_the_level_begins_counts() {
        let (mut p, mut b) = (Pad::default(), default_buttons());
        bind(&mut b, 4, bit::R1);
        assert_eq!(p.bindings(down(bit::R1), Context::Level, &b).0, down(bit::CROSS));
    }

    #[test]
    fn directions_and_start_cannot_be_changed() {
        let mut b = default_buttons();
        assert!(!bind(&mut b, 0, bit::CROSS), "up");
        assert!(!bind(&mut b, 11, bit::CROSS), "menu");
        assert!(!bind(&mut b, 4, bit::START) && !bind(&mut b, 4, bit::LEFT));
        assert_eq!(b, default_buttons());
    }

    #[test]
    fn settings_round_trip_and_survive_nonsense() {
        let mut b = default_buttons();
        bind(&mut b, 4, bit::CIRCLE);
        assert_eq!(read_settings(&settings_text(&b, false)), (b, false));
        assert_eq!(read_settings("jump = banana\nup = a\nhello"), (default_buttons(), true));
    }

    #[test]
    fn any_button_ends_the_demo() {
        let mut p = Pad::default();
        assert_eq!(p.update(down(bit::L2), Context::Demo), [KeyCode::Space]);
        assert_eq!(p.held().count(), 0);
    }
}
