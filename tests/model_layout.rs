//! `scene::ModelLayout` (a creature laid out once, then posed per frame, as the 3DS draws the
//! player) gives the same vertices as `scene::creature_batches_matrices`, lit and unlit.
//! Skipped unless TS2_GAME_DIR is set, because the repository never contains game data.

use ts2::formats::{anim, ngn};
use ts2::scene::{self, ModelLayout, ModelLight};

#[test]
fn model_layout_matches_the_batches() {
    let Some(game) = std::env::var_os("TS2_GAME_DIR").map(std::path::PathBuf::from) else {
        eprintln!("TS2_GAME_DIR not set; skipping");
        return;
    };
    let mut checked = 0;
    for level in [1, 2, 5, 10] {
        let path = game.join("data").join(format!("level{level:02}")).join("level.ngn");
        let ngn = ngn::parse(&std::fs::read(&path).unwrap()).unwrap();
        // Every creature of the level, so the whole class of models is covered, not only the player.
        for c in &ngn.creatures {
            let anims: Vec<anim::Animation> = c.animations.iter().filter_map(|a| anim::parse(a).ok()).collect();
            let layout = ModelLayout::new(&ngn, c);
            let light = ModelLight::new([3, -7, 2], [90, 120, 140]);
            let mut poses: Vec<Vec<Option<[[f32; 4]; 4]>>> = vec![vec![None; c.nodes.len()]];
            for (k, a) in anims.iter().enumerate().take(6) {
                let overlay = anims.get((k + 3) % anims.len().max(1));
                poses.push(scene::layered_matrices(c.nodes.len(), Some((a, 2.5 * k as f32)), overlay.map(|o| (o, 1.0))));
            }
            for (pi, m) in poses.iter().enumerate() {
                for lit in [None, Some(light)] {
                    let (origin, yaw, scale) = ([100.0 * pi as f32, -40.0, 7.5], 0.3 + pi as f32, if pi % 2 == 0 { 1.0 } else { 1.5 });
                    scene::set_model_light(lit);
                    let batches = scene::creature_batches_matrices(&ngn, c, origin, yaw, scale, m);
                    scene::set_model_light(None);
                    let mut out = Vec::new();
                    layout.fill(origin, yaw, scale, m, lit.as_ref(), &mut out);
                    assert_eq!(batches.len(), layout.draws().len(), "level {level} creature {} draws", c.name);
                    let mut at = 0;
                    for (b, d) in batches.iter().zip(layout.draws()) {
                        assert_eq!((b.texture, b.blend), (d.texture, d.blend), "level {level} creature {}", c.name);
                        let mine = &out[at..at + d.len()];
                        assert_eq!(b.vertices.len(), mine.len(), "level {level} creature {} vertex count", c.name);
                        for (x, y) in b.vertices.iter().zip(mine) {
                            assert!(x.pos == y.pos && x.uv == y.uv && x.color == y.color, "level {level} creature {} pose {pi}: {x:?} != {y:?}", c.name);
                        }
                        at += d.len();
                    }
                    assert_eq!(at, out.len());
                    // The nodes' placements (what the 3DS's shader multiplies by) put every
                    // vertex where `fill` does, to float rounding.
                    if lit.is_none() {
                        let rows = layout.node_affines(origin, yaw, scale, m);
                        let all = layout.draws().iter().flat_map(|d| d.vertices());
                        for (v, y) in all.zip(&out) {
                            let r = &rows[v.node];
                            let p: [f32; 3] = std::array::from_fn(|k| r[k][0] * v.pos[0] + r[k][1] * v.pos[1] + r[k][2] * v.pos[2] + r[k][3]);
                            let err = (0..3).map(|k| (p[k] - y.pos[k]).abs()).fold(0.0, f32::max);
                            let size = y.pos.iter().fold(1.0f32, |a, c| a.max(c.abs()));
                            assert!(err <= size * 1e-5, "level {level} creature {} pose {pi}: {p:?} != {:?}", c.name, y.pos);
                        }
                    }
                    checked += 1;
                }
            }
        }
    }
    eprintln!("{checked} poses compared");
    assert!(checked > 0);
}

/// `scene::SpecialLayout` (a special object laid out once, placed by one matrix a frame, as
/// the 3DS draws them) gives `scene::special_batches`' triangles and billboards, and its view
/// test agrees with `view::special_in_view`, as the objects move, turn and grow.
#[test]
fn special_layout_matches_the_batches() {
    let Some(game) = std::env::var_os("TS2_GAME_DIR").map(std::path::PathBuf::from) else {
        eprintln!("TS2_GAME_DIR not set; skipping");
        return;
    };
    let mut checked = 0;
    for level in [1, 2, 5, 10] {
        let path = game.join("data").join(format!("level{level:02}")).join("level.ngn");
        let ngn = ngn::parse(&std::fs::read(&path).unwrap()).unwrap();
        let mut specials = ts2::specials::Specials::new(&ngn);
        let ids: Vec<u16> = specials.objects.keys().copied().collect();
        for (k, &id) in ids.iter().enumerate() {
            let layout = scene::SpecialLayout::new(&ngn, &specials.objects[&id]).unwrap();
            for step in 0..4 {
                if step > 0 {
                    let p = specials.objects[&id].pos.map(|v| v as i32);
                    specials.set_pos(id as i32, [p[0] + 300 * step, p[1] - 50, p[2] + 70 * k as i32]);
                    specials.set_angles(id as i32, [0x111 * step, 0x2A3 * step + k as i32, 0x0F0 * step]);
                    specials.set_scale(id as i32, [0x1000 + 0x300 * step; 3]);
                }
                let s = &specials.objects[&id];
                let mut want_bb = Vec::new();
                let batches = scene::special_batches(&ngn, s, &mut want_bb);
                let mut got_bb = Vec::new();
                scene::special_billboards(&ngn, s, &mut got_bb);
                assert_eq!(format!("{want_bb:?}"), format!("{got_bb:?}"), "level {level} special {id} billboards");
                let rows = scene::SpecialLayout::rows(&ngn, s).unwrap();
                assert_eq!(batches.len(), layout.model.draws().len(), "level {level} special {id} draws");
                for (b, d) in batches.iter().zip(layout.model.draws()) {
                    assert_eq!((b.texture, b.blend, b.vertices.len()), (d.texture, d.blend, d.len()), "level {level} special {id}");
                    for (x, v) in b.vertices.iter().zip(d.vertices()) {
                        assert!(x.uv == v.uv && x.color == v.color, "level {level} special {id}");
                        let p: [f32; 3] = std::array::from_fn(|j| rows[j][0] * v.pos[0] + rows[j][1] * v.pos[1] + rows[j][2] * v.pos[2] + rows[j][3]);
                        let err = (0..3).map(|j| (p[j] - x.pos[j]).abs()).fold(0.0, f32::max);
                        let size = x.pos.iter().fold(1.0f32, |a, c| a.max(c.abs()));
                        assert!(err <= size * 1e-5, "level {level} special {id}: {p:?} != {:?}", x.pos);
                    }
                }
                // The view test, from eyes around it and at each detail level.
                let c = layout.centre(s, &rows);
                for eye in [[0.0; 3], c, [c[0] + 2000.0, c[1], c[2]], [c[0], c[1] - 9000.0, c[2] + 5000.0], [c[0] - 30000.0, c[1], c[2]]] {
                    let eye = glam::Vec3::from(eye);
                    for detail in 0..3 {
                        let want = ts2::view::special_in_view(&ngn, s, u64::MAX, eye, detail);
                        let got = ts2::view::special_room_shown(&ngn, s, u64::MAX) && ts2::view::special_near_enough(s, c, eye, detail);
                        assert_eq!(want, got, "level {level} special {id} eye {eye:?} detail {detail}");
                    }
                }
                checked += 1;
            }
        }
    }
    eprintln!("{checked} special placements compared");
    assert!(checked > 0);
}

/// `ModelLayout::node_affines_turned` (how the 3DS places the level's creatures) puts every
/// vertex where `scene::creature_batches_scaled_xyz` does: turned on three axes, scaled per
/// axis, animated.
#[test]
fn turned_creatures_match_the_batches() {
    let Some(game) = std::env::var_os("TS2_GAME_DIR").map(std::path::PathBuf::from) else {
        eprintln!("TS2_GAME_DIR not set; skipping");
        return;
    };
    let mut checked = 0;
    for level in [1, 2, 5, 10] {
        let path = game.join("data").join(format!("level{level:02}")).join("level.ngn");
        let ngn = ngn::parse(&std::fs::read(&path).unwrap()).unwrap();
        scene::set_model_light(None);
        for c in &ngn.creatures {
            let anims: Vec<anim::Animation> = c.animations.iter().filter_map(|a| anim::parse(a).ok()).collect();
            let layout = ModelLayout::new(&ngn, c);
            for k in 0..4 {
                let anim = anims.get(k % anims.len().max(1)).map(|a| (a, 1.7 * k as f32));
                let (origin, angles) = ([500.0 * k as f32, -300.0, 77.0], [0.4 * k as f32, 1.1 + k as f32, -0.3 * k as f32]);
                let scale = [1.0 + 0.25 * k as f32, if k == 3 { 0.6 } else { 1.0 + 0.25 * k as f32 }, 1.0 + 0.25 * k as f32];
                let batches = scene::creature_batches_scaled_xyz(&ngn, c, origin, angles, scale, anim);
                let matrices = scene::layered_matrices(c.nodes.len(), anim, None);
                let rows = layout.node_affines_turned(origin, angles, scale, &matrices);
                assert_eq!(batches.len(), layout.draws().len(), "level {level} creature {}", c.name);
                for (b, d) in batches.iter().zip(layout.draws()) {
                    assert_eq!((b.texture, b.blend, b.vertices.len()), (d.texture, d.blend, d.len()), "level {level} creature {}", c.name);
                    for (x, v) in b.vertices.iter().zip(d.vertices()) {
                        assert!(x.uv == v.uv && x.color == v.color, "level {level} creature {}", c.name);
                        let r = &rows[v.node];
                        let p: [f32; 3] = std::array::from_fn(|j| r[j][0] * v.pos[0] + r[j][1] * v.pos[1] + r[j][2] * v.pos[2] + r[j][3]);
                        let err = (0..3).map(|j| (p[j] - x.pos[j]).abs()).fold(0.0, f32::max);
                        let size = x.pos.iter().fold(1.0f32, |a, c| a.max(c.abs()));
                        assert!(err <= size * 1e-5, "level {level} creature {}: {p:?} != {:?}", c.name, x.pos);
                    }
                }
                checked += 1;
            }
        }
    }
    eprintln!("{checked} creature placements compared");
    assert!(checked > 0);
}
