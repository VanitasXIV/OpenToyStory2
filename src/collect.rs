//! A tick of the level's pickups against Buzz (0x440F70 / 0x4A0F80): health, lives, the
//! shield and ammo kept in step with him, what he touches collected and its effect applied.
//! What a front end hears or prints comes back as [`Out`], in order.

use crate::game::Player;
use crate::particles::Particles;
use crate::pickups::{Event, Kind, Pickups};
use crate::script::Script;
use crate::tokens::Tokens;

#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    /// A pickup taken at `pos` (game units): jingle −1 plays from there, in place of any
    /// jingle already playing from that spot.
    Jingle { pos: [f32; 3] },
    /// A flat (non-positional) sound.
    Flat(u16),
    /// A token appearing at `pos` (object units): sound 0x33 and its sparkles.
    Burst([i32; 3]),
    /// A pickup taken, and the pickups' totals after it, for a log line.
    Picked { kind: Kind, summary: String },
    /// Mr Potato Head's missing part was found.
    PotatoPart,
}

/// One tick. `camera` is the camera's position in game units.
pub fn tick(pk: &mut Pickups, player: &mut Player, particles: &mut Particles, script: &mut Option<Box<dyn Script>>, tokens: &mut Tokens, camera: [f32; 3], out: &mut Vec<Out>) {
    // Health, lives and the shield live on Buzz; pickups add to them.
    pk.health = player.health.max(0);
    pk.lives = player.lives;
    pk.shield = player.shield;
    if player.rocket == 0 {
        pk.end_launch();
    }
    // Hooks (0x882938) are spent by Buzz and picked up here.
    pk.ammo_a = player.hook_ammo;
    pk.ammo_b = player.disc_ammo;
    let evs = pk.tick(player.pos.to_array(), camera);
    let speed = (player.vel[0] as f32).hypot(player.vel[2] as f32) as i32;
    pk.follow_shield(player.pos_obj(), camera.map(|v| (v * 32.0) as i32), player.facing, speed);
    if player.dying == 0 {
        player.health = pk.health;
    }
    player.lives = pk.lives;
    player.shield = pk.shield;
    player.hook_ammo = pk.ammo_a;
    player.disc_ammo = pk.ammo_b;
    for ev in evs {
        match ev {
            Event::TokenBurst(at) => out.push(Out::Burst(at.map(|v| v * 32))),
            // 0x410410 (0x32): five sparkles bursting from it.
            Event::Returned(at) => {
                for _ in 0..5 {
                    let o = ((particles.rand() as i32 & 0x3F) - 0x20) * 0x32 * 2;
                    let spin = particles.rand() as i32 - 0x80;
                    if let Some(k) = particles.spawn(at.map(|v| v * 32 + o), 0x29, 0xF) {
                        particles.slots[k].spin = spin;
                    }
                }
            }
            Event::Collected { index, kind, pos } => {
                // Info pickups stay; touching one plays its scene (0x402610), and while it
                // runs (or without one) touching does nothing.
                if kind == Kind::Cutscene {
                    let id = pk.items.get(index).map(|i| i.id);
                    if !script.as_mut().zip(id).is_some_and(|(l, id)| l.info(id)) {
                        continue;
                    }
                }
                out.push(Out::Picked { kind, summary: pk.summary() });
                // Every pickup plays jingle −1 from where it was.
                out.push(Out::Jingle { pos: pos.map(|v| v as f32) });
                // The green power-up (0x4A0F80 case 10): 0x53C824 = 1200.
                if kind == Kind::Timer {
                    player.power = 1200;
                }
                match kind {
                    Kind::Launch => player.start_rocket(),
                    Kind::HoverBoots => player.start_hover(),
                    _ => {}
                }
                if kind == Kind::Other
                    && let Some(l) = script.as_mut()
                    && l.item > 0
                {
                    l.item = -l.item;
                    out.push(Out::PotatoPart);
                }
                // 0x4A0F80 case 2: the token sequence (0x830CC4 = 1).
                if kind == Kind::Token && tokens.seq == 0 {
                    tokens.seq = 1;
                }
            }
            Event::FiftyCoins => out.push(Out::Flat(0x4F)),
        }
    }
}
