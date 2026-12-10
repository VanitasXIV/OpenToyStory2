//! The desktop's controllers, read through gilrs into the engine's pad state (`ts2::pad`).

pub use ts2::pad::*;
use ts2::game;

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

