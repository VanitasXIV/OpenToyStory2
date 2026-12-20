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
    // No floor shadows under coins and sprites: hanging high, they leave lone dark spots.
    if let Some(p) = play.pickups.as_mut() {
        p.shadows = false;
    }
    // As the original (0x4086F0), creatures far from the camera stand still, all of them in play
    // only in level 6: the Old 3DS can't think for the whole level each tick, as the desktop
    // does. They stay in play out to the distance creatures are drawn at (10176 game units;
    // the original's reach, 400 << 8 object units, is 3200), so none is seen frozen.
    if let Some(c) = play.creatures.as_mut() {
        c.always_active = number == 6;
        c.reach_eighths = 26;
    }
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
    /// B and Y in a conversation, for the speech box (the script reads them on its next tick).
    pub talk_jump: bool,
    pub talk_square: bool,
    /// B used on the speech box: Buzz doesn't jump with it until it's let go.
    jump_blocked: bool,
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
    // In a conversation Buzz stands still; B and Y go to the speech box.
    let talking = play.script.as_ref().is_some_and(|l| l.cutscene.is_some() || l.look.is_some());
    if talking {
        pressed.talk_jump |= std::mem::take(&mut pressed.jump);
        pressed.talk_square |= std::mem::take(&mut pressed.fire);
        pressed.stomp = false;
        pressed.jump_blocked = true;
    }
    if !held.contains(KeyPad::B) {
        pressed.jump_blocked = false;
    }
    let free = !talking && !pressed.jump_blocked;
    let first_person = play.player.as_ref().map_or(0, |p| p.first_person);
    let to_buzz = play.orig_cam.as_ref().map_or(0, |c| c.yaw & 0xFFF);
    // The d-pad bits the original makes of the stick (0x414AF0): climbing reads them.
    let stick = stick(circle);
    let dpad = ts2::game::stick_bits(stick);
    let game = ts2::game::Input {
        move_xz: if talking { [0.0; 2] } else { ts2::game::move_input(stick, 0, to_buzz) },
        jump: std::mem::take(&mut pressed.jump) && free,
        jump_held: free && held.contains(KeyPad::B),
        stomp: std::mem::take(&mut pressed.stomp),
        stomp_held: !talking && held.contains(KeyPad::A),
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

/// What the desktop runs after the creatures' ticks, without sound: a lost life (back at
/// `start`; no game over without the front end), the light on Buzz and what feeds it, the
/// particles' events, the pickups he takes and the token sequence.
/// Whether the level is over (its victory, or a script ending it).
pub fn after_creatures(play: &mut Play, ticks: u32, camera: [f32; 3], start: Option<(glam29::Vec3, i32)>, lamps: &ts2::flares::Lamps, pressed: &mut Pressed) -> bool {
    let Some(player) = play.player.as_mut() else { return false };
    if player.health < 0 && player.dying == 0
        && let Some((at, facing)) = start
    {
        player.respawn(at, facing);
    }
    if let Some(cr) = play.creatures.as_mut() {
        for f in cr.lights.drain(..) {
            play.lights.add(f);
        }
    }
    if let Some(l) = play.script.as_mut() {
        for f in l.lights.drain(..) {
            play.lights.add(f);
        }
    }
    let buzz = player.pos_obj();
    let camera_obj = camera.map(|v| (v * 32.0) as i32);
    play.lights.set_lamp(lamps.nearest(camera_obj, buzz));
    for _ in 0..ticks {
        play.lights.tick(buzz);
    }
    for ev in play.particles.events.drain(..) {
        match ev {
            ts2::particles::Event::Sound(..) => {}
            ts2::particles::Event::Light(f) => play.lights.add(f),
            ts2::particles::Event::Coin(_) => {
                if let Some(pk) = play.pickups.as_mut() {
                    pk.coins = (pk.coins + 1).min(99);
                }
            }
            ts2::particles::Event::Hurt(at) => {
                let b = player.pos_obj();
                player.hurt(ts2::boxes::angle12((b[0] - at[0]) as f32, (b[2] - at[2]) as f32), 3);
            }
            ts2::particles::Event::HitCreature { slot, angle } => {
                if let Some(cr) = play.creatures.as_mut() {
                    cr.hit(slot, angle, 4);
                }
            }
        }
    }
    let mut bursts = Vec::new();
    for _ in 0..ticks {
        if let Some(pk) = play.pickups.as_mut() {
            let mut out = Vec::new();
            ts2::collect::tick(pk, player, &mut play.particles, &mut play.script, &mut play.tokens, camera, &mut out);
            bursts.extend(out.into_iter().filter_map(|o| match o {
                ts2::collect::Out::Burst(at) => Some(at),
                _ => None,
            }));
        }
    }
    // A token appearing: sixteen sparkles (0x2B) from the burst table.
    for at in bursts {
        let table = play.pickups.as_ref().map(|p| p.burst.clone()).unwrap_or_default();
        for v in table {
            let spin = play.particles.rand() as i32 - 0x80;
            play.particles.create(at, v.map(|c| c >> 2), 0x20, 0, spin, 0x2B);
        }
    }
    let boss_level = play.pickups.as_ref().is_some_and(|p| p.token_ids.is_empty());
    let (mut jump, mut nav) = (false, 0);
    let input = ts2::tokens::Input { jump: &mut jump, talk_jump: &mut pressed.talk_jump, menu_nav: &mut nav, camera: camera_obj, boss_level, front_end: false };
    let out = play.tokens.run(ticks, player, &mut play.script, &mut play.orig_cam, input);
    pressed.jump_blocked |= out.block_jump;
    out.level_ended || out.completed
}

/// The numbers the HUD shows, as the desktop gathers them (none without Buzz).
pub fn hud_status(play: &Play) -> Option<ts2::hud::Status> {
    let p = play.player.as_ref()?;
    let script = play.script.as_ref();
    let creatures = play.creatures.as_ref();
    // 0x830D4C: a timed challenge's collected count.
    let collected = script.zip(play.pickups.as_ref()).and_then(|(l, pk)| {
        (l.race == 2 && l.laps >= 100 && pk.items.iter().any(|i| i.kind == ts2::pickups::Kind::Collectable)).then_some(pk.collectables)
    });
    Some(ts2::hud::Status {
        lives: p.lives,
        health: p.health,
        coins: play.pickups.as_ref().map_or(0, |pk| pk.coins),
        spin_charge: p.charge,
        laser: p.laser,
        laser_charge: p.laser_charge,
        power: p.power,
        discs: p.disc_ammo,
        hooks: p.hook_ammo,
        sheep: creatures.map_or(0, |c| c.sheep),
        race: script.map_or(0, |l| l.race),
        laps: script.map_or(0, |l| l.laps),
        boss: script.and_then(|l| l.boss_bar).unwrap_or_else(|| creatures.map_or(0, |c| c.boss.bar)),
        boss_on: script.is_some_and(|l| l.boss_hud),
        collected,
    })
}

/// A game tick's HUD: lives, batteries or coins changing show theirs (0x4A0F80, 0x4071E0),
/// then the elements slide (0x49FC60).
pub fn hud_tick(play: &Play, hud: &mut ts2::hud::Hud) {
    let Some(s) = hud_status(play) else { return };
    pin_hud(hud);
    hud.tick(&s);
}

/// Lives, batteries and coins stay up and still: the bottom screen is there for them (the
/// original slides them in when they change and out again).
pub fn pin_hud(hud: &mut ts2::hud::Hud) {
    for k in [ts2::hud::LIVES, ts2::hud::HEALTH, ts2::hud::COINS] {
        hud.pin(k);
    }
}

/// What the bottom screen shows of the game, as the desktop draws it over the picture: the
/// HUD, a conversation's speech box, and the token menu (0x49FD40) with the chosen line
/// pulsing (`frames` counts frames drawn).
pub fn hud_quads(play: &Play, hud: &ts2::hud::Hud, sprites: &[Option<ts2::pickups::SpriteDef>], frames: u32) -> Vec<ts2::hud::Quad> {
    let Some(status) = hud_status(play) else { return Vec::new() };
    let mut q = hud.quads(&status, sprites);
    if let Some(c) = play.script.as_ref().and_then(|l| l.cutscene.as_ref()) {
        q.extend(c.dialog.quads());
    }
    if play.tokens.seq == 9 {
        let pulse = {
            let u = (frames / 2 % 64) as i32;
            ((if u > 0x1F { 0x3F - u } else { u }) * 2 + 0x40) as u8
        };
        ts2::dialog::boxed(&mut q, 0x4D, 0x5B, 0x166000, 0x2D000, [0, 0, 0x80]);
        let centred = |q: &mut Vec<ts2::hud::Quad>, y: i32, t: &str, c: [u8; 3]| ts2::dialog::text(q, (320 - 8 * t.len() as i32) / 2, y, t.as_bytes(), c);
        centred(&mut q, 0x5E, "you have collected a token!", [0x80, 0x80, 0]);
        let (keep, exit) = if play.tokens.choice == 0 { ([pulse; 3], [0x80; 3]) } else { ([0x80; 3], [pulse; 3]) };
        centred(&mut q, 0x6A, "keep on playing", keep);
        centred(&mut q, 0x72, "exit level", exit);
        centred(&mut q, 0x7C, "jump to select", [0x80; 3]);
    }
    q
}

/// Lines of text in the game's font, in the middle of the bottom screen over a dark box
/// (the 3DS's own readouts: the costs, the free camera's place).
pub fn text_lines(q: &mut Vec<ts2::hud::Quad>, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    let (top, step) = (0x58, 10);
    let h = step * lines.len() as i32 + 6;
    ts2::dialog::boxed(q, 8, top - 4, 0x1F0000, h << 12, [0, 0, 0x20]);
    for (k, line) in lines.iter().enumerate() {
        ts2::dialog::text(q, 8, top + step * k as i32, line.as_bytes(), [0x80, 0x80, 0x80]);
    }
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
