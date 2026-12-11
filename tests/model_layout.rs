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
