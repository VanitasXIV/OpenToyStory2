//! Deviation (mod): a course in a level (`[course]` in a scene file, `scenefile`): dying, or
//! falling below a height, sends Buzz back to the start at no cost in lives, and the run is timed
//! from his first rocket boots to the finish.

use serde::{Deserialize, Serialize};

use crate::game::Player;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Course {
    /// Below this height (level units, +Y down) he's lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fall: Option<f32>,
    /// Standing within `REACH` of this ends the run. Without one, it isn't timed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<[f32; 3]>,
    /// Holding jump jumps again on landing.
    #[serde(default)]
    pub auto_hop: bool,
}

/// How close to the finish counts, along each axis.
const REACH: f32 = 1300.0;
/// Ticks from falling to the start, and from finishing to the start.
const FALL_TICKS: i32 = 40;
const FINISH_TICKS: i32 = 360;

/// A course being played.
#[derive(Debug, Clone)]
pub struct Run {
    pub course: Course,
    /// This run's ticks; None before his first boots.
    pub time: Option<i32>,
    pub best: Option<i32>,
    /// Ticks since he finished.
    done: Option<i32>,
}

impl Run {
    pub fn new(course: Course) -> Run {
        Run { course, time: None, best: None, done: None }
    }

    /// After Buzz's `ticks` game ticks. True when he has just finished.
    pub fn tick(&mut self, p: &mut Player, ticks: u32) -> bool {
        p.auto_hop = self.course.auto_hop;
        let ticks = ticks as i32;
        if p.health < 0 {
            return false;
        }
        if let Some(t) = &mut self.done {
            *t += ticks;
            if *t > FINISH_TICKS {
                // Straight to the respawn.
                p.health = -1;
                p.dying = 0;
            }
            return false;
        }
        if p.rocket > 0 && self.time.is_none() && self.course.finish.is_some() {
            self.time = Some(0);
        }
        if let Some(t) = &mut self.time {
            *t += ticks;
        }
        if self.course.fall.is_some_and(|y| p.pos.y > y) {
            p.hurt(0, 4);
            p.dying = p.dying.min(FALL_TICKS);
            return false;
        }
        let near = self.course.finish.is_some_and(|f| (p.pos - glam::Vec3::from(f)).abs().max_element() < REACH);
        if let Some(t) = self.time.filter(|_| near && p.on_floor) {
            self.best = Some(self.best.map_or(t, |b| b.min(t)));
            self.done = Some(0);
            p.stop_moves();
            return true;
        }
        false
    }

    /// He's back at the start.
    pub fn restart(&mut self, p: &mut Player) {
        p.lives += 1;
        p.stop_moves();
        self.time = None;
        self.done = None;
    }

    /// What the screen says: lines from the top.
    pub fn text(&self) -> Vec<String> {
        let s = |t: i32| format!("{}.{:02}", t / 60, t % 60 * 100 / 60);
        match (self.time, self.done, self.best) {
            (Some(t), Some(_), Some(b)) => vec!["finished".into(), s(t), if t <= b { "new best".into() } else { format!("best {}", s(b)) }],
            (Some(t), ..) => vec![s(t)],
            (None, _, Some(b)) => vec![format!("best {}", s(b))],
            _ => Vec::new(),
        }
    }
}
