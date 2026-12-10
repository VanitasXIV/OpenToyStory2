//! The token sequence (0x4A0F80 / 0x49FD40, 0x830CC4): once a level's script says its token
//! is won, Buzz stops, the camera closes in, and the "keep on playing / exit level" menu (or,
//! on boss levels, the victory straight away) follows.

use crate::camera::Camera;
use crate::game::Player;
use crate::script::Script;

/// Ticks into the victory before Buzz takes off.
pub use crate::exit_pose::LAUNCH;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tokens {
    /// 0x830CC4: 0 none, 1 stop, 2 wait for him to stand, 9 menu, 3 / 4 victory.
    pub seq: u8,
    /// The menu choice (0x830C94): 0 keep on playing, 1 exit level.
    pub choice: u8,
    /// 0x52F2DC.
    pub timer: i32,
    /// Deviation (owner's request): ticks since the exit's voice line started, while the
    /// victory (3 / 4) runs: drives `exit_pose`.
    pub exit_tick: Option<u32>,
}

/// What the front end gives the sequence for a frame. The presses are taken (cleared) by the
/// menu's first tick, as the original reads them once.
pub struct Input<'a> {
    pub jump: &'a mut bool,
    /// A jump meant for the speech box (the menu holds the camera, so it arrives as one).
    pub talk_jump: &'a mut bool,
    /// Up (−) or down (+) in the menu since the last tick that read it.
    pub menu_nav: &'a mut i32,
    /// The camera, in object units (game units × 32).
    pub camera: [i32; 3],
    /// A boss level (no tokens to collect): the victory comes without the menu.
    pub boss_level: bool,
    /// Started from the front end, which takes over when the level ends; otherwise play
    /// carries on after the victory.
    pub front_end: bool,
}

/// What came of a frame's ticks, for the front end.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Output {
    /// Flat (non-positional) sounds to play, in order.
    pub sounds: Vec<u16>,
    /// The level is over (0x52B7DC): the front end takes it from here.
    pub level_ended: bool,
    /// "Keep on playing" was picked with a jump: hold that jump until it is let go.
    pub block_jump: bool,
    /// The victory ended with no front end to go back to.
    pub completed: bool,
}

impl Tokens {
    /// Runs `ticks` ticks of the sequence, starting it if the script has just won the token.
    pub fn run(&mut self, ticks: u32, player: &mut Player, script: &mut Option<Box<dyn Script>>, orig_cam: &mut Option<Camera>, mut input: Input) -> Output {
        let mut out = Output::default();
        if script.as_mut().is_some_and(|l| std::mem::take(&mut l.done)) && self.seq == 0 {
            self.seq = 1;
        }
        for _ in 0..ticks {
            self.tick(player, script, orig_cam, &mut input, &mut out);
        }
        out
    }

    fn tick(&mut self, player: &mut Player, script: &mut Option<Box<dyn Script>>, orig_cam: &mut Option<Camera>, input: &mut Input, out: &mut Output) {
        self.exit_tick = matches!(self.seq, 3 | 4).then(|| self.exit_tick.map_or(0, |t| t + 1));
        // 0x4A0F80: in the menu and the victory he turns to face the camera (by a sixteenth a
        // tick); once he's jumped, the camera keeps looking at him.
        if let Some(look) = script.as_mut().and_then(|l| l.look.as_mut()) {
            if matches!(self.seq, 3 | 9) {
                let cam_yaw = crate::boxes::angle12((look.at[0] - look.from[0]) as f32, (look.at[2] - look.from[2]) as f32);
                let mut d = (cam_yaw - player.facing - 0x800) & 0xFFF;
                if d > 0x7FF {
                    d -= 0x1000;
                }
                player.facing = (player.facing + d / 16) & 0xFFF;
                player.target = player.facing;
            } else if self.seq == 4 {
                let b = player.pos_obj();
                look.at = [b[0], b[1] - 0x3000, b[2]];
            }
        }
        match self.seq {
            1 => {
                // Buzz stops where he is.
                player.frozen = true;
                player.vel[0] = 0;
                player.vel[2] = 0;
                self.seq = 2;
            }
            2 => {
                if player.on_floor && player.vel[0] == 0 && player.vel[2] == 0 {
                    // 0x402290(1000): the camera close in front of him.
                    let b = player.pos_obj();
                    let c = input.camera;
                    let a = crate::boxes::angle12((b[0] - c[0]) as f32, (b[2] - c[2]) as f32);
                    let sin = |x: i32| ((x & 0xFFF) as f32 / 4096.0 * std::f32::consts::TAU).sin() * 16384.0;
                    let at = [b[0], b[1] - 0x3000, b[2]];
                    let from = [at[0] + sin(a - 0x800) as i32, at[1], at[2] + sin(a - 0x400) as i32];
                    if let Some(l) = script.as_mut() {
                        l.look = Some(crate::script::Look { from, at, ticks: 1000 });
                    }
                    self.choice = 0;
                    if input.boss_level {
                        self.seq = 3;
                        self.timer = 1000;
                        out.sounds.push(0xA9);
                    } else {
                        self.seq = 9;
                    }
                }
            }
            9 => {
                // "keep on playing / exit level": up / down choose, jump picks.
                let nav = std::mem::take(input.menu_nav);
                if nav != 0 {
                    let choice = if nav > 0 { 1 } else { 0 };
                    if choice != self.choice {
                        self.choice = choice;
                        out.sounds.push(0x3F);
                    }
                }
                if std::mem::take(input.jump) | std::mem::take(input.talk_jump) {
                    out.sounds.push(0x3E);
                    if self.choice == 1 {
                        self.seq = 3;
                        self.timer = 1000;
                        out.sounds.push(0xA9);
                    } else {
                        self.seq = 0;
                        player.frozen = false;
                        if let Some(l) = script.as_mut() {
                            l.look = None;
                        }
                        out.block_jump = true;
                        *orig_cam = Some(Camera::new(player));
                    }
                }
            }
            3 => {
                // The victory: he turns to the camera, then jumps for joy.
                self.timer -= 1;
                // Deviation (owner's request): wings out and away (drawn by `exit_pose`), not
                // the exe's jump.
                if self.exit_tick.unwrap_or(0) >= LAUNCH {
                    player.fly_off();
                    out.sounds.push(0x33);
                    self.seq = 4;
                    self.timer = 0x44;
                }
            }
            4 => {
                player.fly_off();
                self.timer -= 1;
                if self.timer < 0 && input.front_end {
                    self.seq = 0;
                    out.level_ended = true;
                } else if self.timer < 0 {
                    self.seq = 0;
                    player.frozen = false;
                    if let Some(l) = script.as_mut() {
                        l.look = None;
                    }
                    *orig_cam = Some(Camera::new(player));
                    out.completed = true;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    fn standing() -> Player {
        let mut p = Player::new(Vec3::ZERO);
        p.on_floor = true;
        p
    }

    /// One frame of `ticks` ticks with these presses.
    fn frame(t: &mut Tokens, p: &mut Player, cam: &mut Option<Camera>, ticks: u32, jump: bool, nav: i32, boss: bool) -> Output {
        let (mut jump, mut talk, mut nav) = (jump, false, nav);
        let input = Input { jump: &mut jump, talk_jump: &mut talk, menu_nav: &mut nav, camera: [0, 0, 0x8000], boss_level: boss, front_end: true };
        t.run(ticks, p, &mut None, cam, input)
    }

    #[test]
    fn keep_on_playing_frees_buzz_and_holds_the_jump() {
        let (mut t, mut p, mut cam) = (Tokens { seq: 1, ..Default::default() }, standing(), None);
        frame(&mut t, &mut p, &mut cam, 2, false, 0, false);
        assert_eq!((t.seq, p.frozen), (9, true));
        let out = frame(&mut t, &mut p, &mut cam, 1, true, 0, false);
        assert_eq!(out.sounds, vec![0x3E]);
        assert!(out.block_jump && !p.frozen && cam.is_some());
        assert_eq!(t.seq, 0);
    }

    #[test]
    fn exit_level_runs_the_victory_and_ends_the_level() {
        let (mut t, mut p, mut cam) = (Tokens { seq: 1, ..Default::default() }, standing(), None);
        frame(&mut t, &mut p, &mut cam, 2, false, 0, false);
        assert_eq!(frame(&mut t, &mut p, &mut cam, 1, false, 1, false).sounds, vec![0x3F]);
        assert_eq!(frame(&mut t, &mut p, &mut cam, 1, true, 0, false).sounds, vec![0x3E, 0xA9]);
        assert_eq!(t.seq, 3);
        let mut ended = false;
        for _ in 0..2000 {
            ended |= frame(&mut t, &mut p, &mut cam, 1, false, 0, false).level_ended;
        }
        assert!(ended);
        assert_eq!(t.seq, 0);
    }

    #[test]
    fn a_boss_level_skips_the_menu() {
        let (mut t, mut p, mut cam) = (Tokens { seq: 1, ..Default::default() }, standing(), None);
        let out = frame(&mut t, &mut p, &mut cam, 2, false, 0, true);
        assert_eq!((t.seq, out.sounds), (3, vec![0xA9]));
    }

    #[test]
    fn a_press_waits_for_a_frame_with_a_tick() {
        let (mut t, mut p, mut cam) = (Tokens { seq: 9, ..Default::default() }, standing(), None);
        let (mut jump, mut talk, mut nav) = (true, false, 0);
        let input = Input { jump: &mut jump, talk_jump: &mut talk, menu_nav: &mut nav, camera: [0; 3], boss_level: false, front_end: true };
        t.run(0, &mut p, &mut None, &mut cam, input);
        assert!(jump, "no tick ran, so the press is still there");
    }
}
