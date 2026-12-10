//! A level's game built the way a front end without the desktop viewer builds it
//! (`Play::load`, `Play::put_buzz`, `Play::buzz_frame`, `Play::follow_camera`), as the 3DS
//! does. Skipped unless TS2_GAME_DIR is set, because the repository never contains game data.

use std::path::PathBuf;
use ts2::formats::{exe::Exe, ngn, packets};
use ts2::play::{CameraInput, Play, Sources};

fn game_dir() -> Option<PathBuf> {
    std::env::var_os("TS2_GAME_DIR").map(PathBuf::from)
}

/// Level 1 loaded as the 3DS loads it, Buzz at his start.
fn level1(game: &std::path::Path) -> Play {
    let path = game.join("data").join("level01").join("level.ngn");
    let level = ngn::parse(&std::fs::read(&path).unwrap()).unwrap();
    let exe = Exe::parse(std::fs::read(game.join("toy2.exe")).unwrap()).unwrap();
    let raw = packets::parse(&std::fs::read(ts2::play::scene_file(&path, "raw")).unwrap()).unwrap();
    let spawns: Vec<_> = raw.iter().flat_map(packets::spawns).collect();
    let homes = Default::default();
    let (mut play, _) = Play::load(Sources { ngn: &level, path: &path, exe: Some(&exe), spawns: &spawns, render: &[], scenes: &[], solids: &[], homes: &homes });
    let s = exe.player_start(1).unwrap();
    let feet = play.world.start_floor(glam::Vec3::from(s.pos));
    play.put_buzz(feet, s.angle as i32, exe.buzz_moves().ok().map(ts2::buzz::BuzzAnimator::new));
    play
}

/// `frames` frames of 1/60 s with no input, the follow camera ticking: the game ticks run.
fn idle(play: &mut Play, frames: u32) -> u32 {
    let camera = CameraInput { follow: true, ..Default::default() };
    let mut ticks = 0;
    for _ in 0..frames {
        let f = play.buzz_frame(Default::default(), 1.0 / 60.0, camera);
        play.follow_camera(f.ticks, ts2::camera::DISTANCE);
        ticks += f.ticks;
    }
    ticks
}

/// A tap of the laser button, through `buzz_frame` and `shots_frame`, draws a beam.
#[test]
fn a_tap_of_the_laser_draws_a_beam() {
    let Some(game) = game_dir() else {
        eprintln!("TS2_GAME_DIR not set; skipping");
        return;
    };
    let mut play = level1(&game);
    idle(&mut play, 30);
    let camera = CameraInput { follow: true, ..Default::default() };
    let mut seen = Vec::new();
    for frame in 0..40 {
        let input = ts2::game::Input { fire: frame == 0, fire_held: frame < 2, ..Default::default() };
        let f = play.buzz_frame(input, 1.0 / 60.0, camera);
        play.follow_camera(f.ticks, ts2::camera::DISTANCE);
        let view = ts2::view::follow_view(play.orig_cam.as_ref().unwrap());
        let eye = glam::Vec3::from(ts2::view::world_to_game(view.pos));
        let fw = view.forward();
        play.shots_frame(eye, glam::Vec3::new(fw.x, -fw.y, -fw.z), None, false);
        for _ in 0..f.ticks {
            play.lasers.tick();
        }
        let beams = play.lasers.beams_batches(eye, None);
        let alphas: Vec<u8> = beams.iter().flat_map(|b| b.vertices.iter().map(|v| v.color[0])).collect();
        if !alphas.is_empty() {
            seen.push((frame, alphas.iter().copied().min().unwrap(), alphas.iter().copied().max().unwrap(), beams[0].blend));
        }
    }
    eprintln!("frames with a beam (frame, min alpha, max alpha, blend): {seen:?}");
    assert!(!seen.is_empty(), "no beam drawn after a tap");
}

/// Left alone, Buzz lands on the floor at his start and stays there: the whole path a front
/// end without the viewer runs.
#[test]
fn buzz_left_alone_stays_at_his_start() {
    let Some(game) = game_dir() else {
        eprintln!("TS2_GAME_DIR not set; skipping");
        return;
    };
    let mut play = level1(&game);
    let start = play.player.as_ref().unwrap().pos;
    // Half a second to land: he starts just above the floor.
    assert!(idle(&mut play, 30) > 0, "no game ticks ran");
    let landed = play.player.as_ref().unwrap().pos;
    assert_eq!((landed.x, landed.z), (start.x, start.z), "Buzz drifted while landing");
    assert!((landed.y - start.y).abs() < 32.0, "Buzz landed far from his start: {start:?} to {landed:?}");
    idle(&mut play, 270);
    assert_eq!(play.player.as_ref().unwrap().pos, landed, "Buzz moved with no input");
}
