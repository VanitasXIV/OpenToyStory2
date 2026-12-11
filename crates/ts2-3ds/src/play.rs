//! The game itself on the 3DS: the engine's `Play` built from the level's files, Buzz put at
//! the level's start, and the console's buttons as the original's pad.

use ctru::prelude::KeyPad;
use ts2::formats::exe::Exe;
use ts2::formats::ngn::Ngn;
use ts2::play::Play;

/// The level's play with Buzz at his start, and notes for the log.
pub fn load(path: &std::path::Path, ngn: &Ngn, exe: Option<&Exe>, number: usize) -> (Play, Vec<String>) {
    let raw = ts2::play::scene_file(path, "raw");
    let mut notes = Vec::new();
    let spawns: Vec<_> = match std::fs::read(&raw).map_err(|e| e.to_string()).and_then(|b| ts2::formats::packets::parse(&b).map_err(|e| e.to_string())) {
        Ok(pk) => pk.iter().flat_map(ts2::formats::packets::spawns).collect(),
        Err(e) => {
            notes.push(format!("no spawns: {e}"));
            Vec::new()
        }
    };
    let homes = Default::default();
    // No render batches: every main level has its terrain file, which collision comes from.
    let (mut play, more) = Play::load(ts2::play::Sources { ngn, path, exe, spawns: &spawns, render: &[], scenes: &[], solids: &[], homes: &homes });
    notes.extend(more);
    match exe.and_then(|e| e.player_start(number).ok()) {
        Some(s) => {
            let feet = play.world.start_floor(glam29::Vec3::from(s.pos));
            let anim = exe.and_then(|e| e.buzz_moves().ok()).map(ts2::buzz::BuzzAnimator::new);
            play.put_buzz(feet, s.angle as i32, anim);
        }
        None => notes.push("no player start (toy2.exe missing?)".into()),
    }
    (play, notes)
}

/// Buttons pressed since the last game tick saw them: a frame can be shorter than a tick.
#[derive(Default)]
pub struct Pressed {
    jump: bool,
    stomp: bool,
    fire: bool,
    /// L (L1 there): into first person, or out of it.
    look: bool,
    /// R (R1 there): the next target in first person.
    target: bool,
}

/// The circle pad as the original's stick: ±0x8000, right and up positive. Its rim reads
/// about ±156.
fn stick((x, y): (i16, i16)) -> [i32; 2] {
    [x, y].map(|v| (v as i32 * 0x8000 / 156).clamp(-0x7FFF, 0x7FFF))
}

/// The console's buttons as the PlayStation pad the original reads (the Old 3DS has fewer):
/// B is Cross (jump), A is Circle (stomp / spin), Y is Square (the laser: tap to fire, hold to
/// charge), L is L1 (first person, in and out), R is R1 (the next target in first person), the
/// circle pad is the stick (it aims in first person). The d-pad's left and right swing the
/// camera (L2 / R2); touching the bottom screen is the camera button.
pub fn input(play: &Play, held: KeyPad, down: KeyPad, circle: (i16, i16), pressed: &mut Pressed) -> (ts2::game::Input, ts2::play::CameraInput) {
    pressed.jump |= down.contains(KeyPad::B);
    pressed.stomp |= down.contains(KeyPad::A);
    pressed.fire |= down.contains(KeyPad::Y);
    pressed.look |= down.contains(KeyPad::L);
    pressed.target |= down.contains(KeyPad::R);
    let first_person = play.player.as_ref().map_or(0, |p| p.first_person);
    let to_buzz = play.orig_cam.as_ref().map_or(0, |c| c.yaw & 0xFFF);
    // The d-pad bits the original makes of the stick (0x414AF0): climbing reads them.
    let stick = stick(circle);
    let dpad = ts2::game::stick_bits(stick);
    let game = ts2::game::Input {
        move_xz: ts2::game::move_input(stick, 0, to_buzz),
        jump: std::mem::take(&mut pressed.jump),
        jump_held: held.contains(KeyPad::B),
        stomp: std::mem::take(&mut pressed.stomp),
        stomp_held: held.contains(KeyPad::A),
        fire: std::mem::take(&mut pressed.fire),
        fire_held: held.contains(KeyPad::Y),
        look: first_person == 0 && pressed.look,
        dpad,
    };
    // The camera reads the pad's direction bits too (the stick's, as there).
    let pad = [(KeyPad::DPAD_LEFT, 0x100), (KeyPad::DPAD_RIGHT, 0x200), (KeyPad::TOUCH, 0x1000)]
        .iter()
        .filter(|(k, _)| held.contains(*k))
        .fold(dpad as u32, |a, (_, b)| a | b);
    // The original's default is the active camera (the passive option off).
    (game, ts2::play::CameraInput { follow: true, passive: false, orbit: 0, pad })
}

/// First person's pad for a frame that ran `ticks` ticks: the circle pad aims, R picks the
/// next target, L leaves (from state 4). Presses wait for a frame with a tick.
pub fn look_pad(play: &Play, held: KeyPad, circle: (i16, i16), ticks: u32, pressed: &mut Pressed) -> ts2::look::Pad {
    let first_person = play.player.as_ref().map_or(0, |p| p.first_person);
    let stick = stick(circle);
    let bits = ts2::game::stick_bits(stick);
    let pad = ts2::look::Pad {
        dpad: bits,
        stick: (bits != 0).then_some(stick),
        r1: held.contains(KeyPad::R),
        r1_pressed: pressed.target && ticks > 0,
        l1_pressed: pressed.look && first_person == 4 && ticks > 0,
        mouse: [0; 2],
    };
    if ticks > 0 {
        pressed.look = false;
        pressed.target = false;
    }
    pad
}

/// A box standing where Buzz's feet are, until his model is drawn: world-space triangles,
/// each side shaded so it reads as a solid.
pub fn marker(feet: [f32; 3]) -> Vec<crate::level::Vertex> {
    let base = ts2::view::game_to_world(feet);
    let (w, h) = (0.35, ts2::game::PLAYER_HEIGHT * ts2::view::WORLD_SCALE);
    let lo = [base.x - w, base.y, base.z - w];
    let hi = [base.x + w, base.y + h, base.z + w];
    let corner = |i: usize| [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
    // Faces as corner indices (two triangles each) and their shade.
    let faces: [([usize; 4], u8); 6] = [
        ([0, 1, 3, 2], 0x50),
        ([4, 6, 7, 5], 0x50),
        ([0, 2, 6, 4], 0x68),
        ([1, 5, 7, 3], 0x68),
        ([2, 3, 7, 6], 0x80),
        ([0, 4, 5, 1], 0x40),
    ];
    let mut out = Vec::with_capacity(36);
    for (q, s) in faces {
        for i in [q[0], q[1], q[2], q[0], q[2], q[3]] {
            out.push(crate::level::Vertex { pos: corner(i), uv: [0.0; 2], color: [s / 4, s, s / 3, 0x80] });
        }
    }
    out
}
