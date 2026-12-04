//! The Bunnyhop mod's course can be finished, by a bot with a person's timing, on the player's
//! own game data (TS2_GAME_DIR).
use glam::Vec3;
use ts2::course::Run;
use ts2::formats::{exe, ngn, terrain};
use ts2::game::{Player, World};
use ts2::pickups::{Event, Kind, Pickups};
use ts2::scenefile::{self, Scene};

/// One game tick, as the viewer runs it. True when the course is finished.
fn tick(p: &mut Player, w: &World, pk: &mut Pickups, run: &mut Run, aim: Vec3, jump: bool) -> bool {
    let d = (aim - p.pos) * Vec3::new(1.0, 0.0, 1.0);
    let d = d.normalize_or_zero();
    p.tick_pad(w, [d.x, d.z], 0, jump, jump, false);
    let done = run.tick(p, 1);
    if p.rocket == 0 {
        pk.end_launch();
    }
    for e in pk.tick(p.pos.to_array(), p.pos.to_array()) {
        if matches!(e, Event::Collected { kind: Kind::Launch, .. }) {
            p.start_rocket();
        }
    }
    done
}

#[test]
fn the_course_can_be_finished() {
    let Some(game) = std::env::var_os("TS2_GAME_DIR").map(std::path::PathBuf::from) else {
        eprintln!("skipped: TS2_GAME_DIR not set");
        return;
    };
    let scene = Scene::parse(include_str!("../mods/bunnyhop/scenes/level02.toml")).unwrap();
    let path = ts2::campaign::level(2).unwrap().path(&game);
    let mut n = ngn::parse(&std::fs::read(&path).unwrap()).unwrap();
    let (solids, warnings) = ts2::pieces::apply(&mut n, std::slice::from_ref(&scene));
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut w = World::from_terrain(&terrain::parse(&std::fs::read(terrain::path_for(&path).unwrap()).unwrap()).unwrap());
    w.add_solids(&solids);
    let exe = exe::Exe::parse(std::fs::read(game.join("toy2.exe")).unwrap()).unwrap();
    let dat = std::fs::read(path.with_extension("dat")).unwrap();
    let internal = exe::level_number(&path).unwrap();
    let course = scene.course.clone().unwrap();
    let start = scene.start.unwrap();
    let finish = Vec3::from(course.finish.unwrap());
    // The platforms, then the near end of the finish deck.
    let mut pads: Vec<Vec3> = scene.new_pieces[1..].iter().map(|p| Vec3::from(p.pos)).collect();
    *pads.last_mut().unwrap() = finish - Vec3::X * 900.0;

    let mut finished = 0;
    let mut seed = 1u32;
    let mut off = |by: i32| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 16) as i32 % (2 * by + 1) - by
    };
    const RUNS: usize = 8;
    for k in 0..RUNS {
        // The first run is exact; the others are late or early by up to this many ticks.
        let slip = if k == 0 { 0 } else { 2 };
        let (mut pk, _) = scenefile::pickups(internal, &dat, Some(&exe), std::slice::from_ref(&scene)).unwrap();
        let mut run = Run::new(course.clone());
        let mut p = Player::new(start.feet(&w));
        p.set_facing((start.facing / 360.0 * 4096.0) as i32);
        for _ in 0..400 {
            if p.rocket > 0 {
                break;
            }
            tick(&mut p, &w, &mut pk, &mut run, pads[0], false);
        }
        assert!(p.rocket > 0, "no boots on the first deck: he is at {}", p.pos);
        let (mut pad, mut done) = (0, false);
        'run: while pad < pads.len() {
            // Run on a little, then hold jump for as long as lands nearest the next one's middle.
            let mut best = (f32::MAX, 0, 0);
            for wait in (0..24).step_by(2) {
                // He's falling by 30: any longer and he'd hop again on landing.
                for hold in (4..36).step_by(6) {
                    let (mut q, mut t) = (p.clone(), 0);
                    while t < wait + 4 || (!q.on_floor && t < 150) {
                        let d = ((pads[pad] - q.pos) * Vec3::new(1.0, 0.0, 1.0)).normalize_or_zero();
                        let jump = t >= wait && t < wait + hold;
                        q.tick_pad(&w, [d.x, d.z], 0, jump, jump, false);
                        t += 1;
                    }
                    let miss = (q.pos - pads[pad]).length() + wait as f32;
                    if miss < best.0 {
                        best = (miss, wait, hold);
                    }
                }
            }
            let (wait, hold) = ((best.1 + off(slip)).max(0), (best.2 + off(slip)).max(1));
            for t in 0..200 {
                done = tick(&mut p, &w, &mut pk, &mut run, pads[pad], t >= wait && t < wait + hold);
                if done || p.health < 0 {
                    break 'run;
                }
                if t > wait + 4 && p.on_floor {
                    break;
                }
            }
            pad += 1;
        }
        for _ in 0..200 {
            if !done && p.health >= 0 {
                done = tick(&mut p, &w, &mut pk, &mut run, finish, false);
            }
        }
        finished += done as usize;
        println!("run {k}: {} at platform {pad} of {}, {:?} s, {}", if done { "finished" } else { "fell" }, pads.len(), run.time.map(|t| t / 60), p.pos);
        assert!(k > 0 || done, "an exact run finishes");
    }
    assert!(finished * 2 >= RUNS, "{finished} of {RUNS} finished");
}
