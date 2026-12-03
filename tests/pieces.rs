//! Level pieces that scene files add or change, on the player's own game data (TS2_GAME_DIR).
use glam::Vec3;
use ts2::formats::{ngn, terrain};
use ts2::pieces::{self, Solid};
use ts2::scene;
use ts2::scenefile::{NewPiece, PieceEdit, Scene};

fn level(number: usize) -> Option<(ngn::Ngn, terrain::Terrain)> {
    let game = std::env::var_os("TS2_GAME_DIR")?;
    let path = ts2::campaign::level(number)?.path(std::path::Path::new(&game));
    let t = terrain::parse(&std::fs::read(terrain::path_for(&path)?).ok()?).ok()?;
    Some((ngn::parse(&std::fs::read(path).ok()?).ok()?, t))
}

fn piece_bounds(n: &ngn::Ngn, layer: usize, i: usize) -> Option<(Vec3, Vec3)> {
    scene::bounds(&scene::instance_batches(n, layer, i, [0; 3], 1.0)).map(|(a, b)| (a.into(), b.into()))
}

/// Every piece of every level, put where it already is, keeps its triangles.
#[test]
fn unmoved_pieces_look_the_same() {
    for number in 1..=15 {
        let Some((n, _)) = level(number) else { return };
        let count = n.layers[0].instances.len();
        let pieces: Vec<_> = (0..count)
            .filter(|&i| n.specials.iter().all(|s| (s.layer, s.instance) != (0, i)))
            .filter_map(|i| Some(PieceEdit { index: i, pos: Some(pieces::placing(&n.layers, i)?.pos), ..Default::default() }))
            .collect();
        assert!(pieces.len() > 10);
        let mut edited = n.clone();
        let (_, warnings) = pieces::apply(&mut edited, &[Scene { pieces: pieces.clone(), ..Default::default() }]);
        assert!(warnings.is_empty(), "{warnings:?}");
        for p in &pieces {
            let (a, b) = (piece_bounds(&n, 0, p.index).unwrap(), piece_bounds(&edited, 0, p.index).unwrap());
            let sprites = n.layers[0].meshes[n.layers[0].instances[p.index].mesh as usize].groups.iter().any(|g| g.sprite_pivot().is_some());
            assert!(sprites || ((a.0 - b.0).abs().max_element() < 1.0 && (a.1 - b.1).abs().max_element() < 1.0), "level {number} piece {}: {a:?} {b:?}", p.index);
        }
    }
}

/// Solid copies of floors, put well above the level, can be stood on.
#[test]
fn copied_floors_hold_buzz() {
    for number in 1..=15 {
        let Some((n, t)) = level(number) else { return };
        let (mut floors, mut held) = (0, 0);
        for i in 0..n.layers[0].instances.len() {
            let Some((lo, hi)) = piece_bounds(&n, 0, i) else { continue };
            let flat = hi.y - lo.y < 20.0 && (hi.x - lo.x).min(hi.z - lo.z) > 1000.0;
            let tris: Vec<[Vec3; 3]> = scene::instance_batches(&n, 0, i, [0; 3], 1.0).iter().flat_map(|b| b.vertices.chunks_exact(3).map(|t| [0, 1, 2].map(|k| Vec3::from(t[k].pos)))).collect();
            if !flat || !pieces::has_collision(&t, &tris) {
                continue;
            }
            let at = pieces::placing(&n.layers, i).unwrap();
            let up = -50_000.0;
            let (mut edited, mut world) = (n.clone(), ts2::game::World::from_terrain(&t));
            let new = NewPiece { copy: i, pos: [at.pos[0], up, at.pos[2]], turn: 0.0, size: [1.0; 3], solid: true };
            let (solids, _): (Vec<Solid>, _) = pieces::apply(&mut edited, &[Scene { new_pieces: vec![new], ..Default::default() }]);
            world.add_solids(&solids);
            let c = tris[0].iter().sum::<Vec3>() / 3.0;
            floors += 1;
            held += world.floor_below(c.x, c.z, up - 100.0).is_some_and(|y| (y - up).abs() < 25.0) as usize;
        }
        println!("level {number}: {held} of {floors}");
        assert!(held * 10 >= floors * 9, "level {number}: {held} of {floors}");
    }
}

/// A creature's size reaches what hits it.
#[test]
fn a_bigger_creature_is_a_bigger_target() {
    let spawn = |size| ts2::formats::packets::Spawn { pos: [0; 3], creature: 9, params: [0; 19], size };
    let c = ts2::creatures::Creatures::new(&[spawn(1.0), spawn(2.0)], None, Vec::new());
    let ((_, a), (_, b)) = (c.ellipsoid_at(0), c.ellipsoid_at(1));
    assert_eq!((b.radius, b.offset[1]), (a.radius * 2, a.offset[1] * 2));
}
