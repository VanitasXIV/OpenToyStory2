//! Scene files and texture overrides on a real level (the code paths `ts2-viewer`'s loader
//! uses). Skipped unless TS2_GAME_DIR is set.

use std::env;
use std::path::PathBuf;

use ts2::formats::{ngn, packets};
use ts2::scenefile::{self, Scene};

fn game_dir() -> Option<PathBuf> {
    env::var_os("TS2_GAME_DIR").map(PathBuf::from)
}

#[test]
fn level_one_spawn_moved_and_pickup_removed() {
    let Some(game) = game_dir() else {
        eprintln!("skipped: TS2_GAME_DIR not set");
        return;
    };
    let path = ts2::campaign::level(1).unwrap().path(&game);
    let ngn = ngn::parse(&std::fs::read(&path).unwrap()).unwrap();
    let raw = packets::parse(&std::fs::read(path.with_extension("raw")).unwrap()).unwrap();
    let mut spawns: Vec<_> = raw.iter().flat_map(packets::spawns).collect();
    let original = spawns.clone();
    let scene = Scene::parse("[[spawn]]\nindex = 28\npos = [9000, 1875, -12000]\nfacing = 90.0\n[[spawn]]\nindex = 3\nremove = true\n[[pickup]]\nindex = 11\nremove = true\n").unwrap();
    scenefile::apply_all_spawns(std::slice::from_ref(&scene), &mut spawns, &ngn, &Default::default());
    assert_eq!(spawns.len(), original.len(), "no index shifts");
    assert_eq!((spawns[28].pos, spawns[28].params[2], spawns[28].creature), ([9000, 1875, -12000], 64, original[28].creature));
    assert_eq!(spawns[3].creature, 0, "removed: an empty slot");
    assert_eq!(spawns[4], original[4]);

    let dat = std::fs::read(path.with_extension("dat")).unwrap();
    let internal = ts2::formats::exe::level_number(&path).unwrap();
    let (plain, listed) = scenefile::pickups(internal, &dat, None, &[]).unwrap();
    let (edited, _) = scenefile::pickups(internal, &dat, None, &[scene]).unwrap();
    assert!(listed > 11);
    assert_eq!(plain.items.len(), edited.items.len());
    assert!(!plain.items[11].removed);
    assert!(edited.items[11].removed && edited.items[11].pos[1] == scenefile::REMOVED_Y);
    assert_eq!(plain.items[12].pos, edited.items[12].pos);
}

#[test]
fn level_one_texture_override_replaces_the_named_texture() {
    let Some(game) = game_dir() else {
        eprintln!("skipped: TS2_GAME_DIR not set");
        return;
    };
    let path = ts2::campaign::level(1).unwrap().path(&game);
    let mut ngn = ngn::parse(&std::fs::read(&path).unwrap()).unwrap();
    let name = ngn.textures[0].name.clone();
    let before = ts2::bmp::decode(&ngn.textures[0].bmp, Some(ts2::bmp::PC_KEY)).unwrap();

    let mod_dir = env::temp_dir().join(format!("ts2-override-{}", std::process::id()));
    let dir = scenefile::texture_dir(&mod_dir, 1);
    std::fs::create_dir_all(&dir).unwrap();
    let img = ts2::bmp::Image { width: 4, height: 2, rgba: [200u8, 10, 10, 255].repeat(8) };
    std::fs::write(dir.join(format!("{}.png", name.to_uppercase())), scenefile::encode_png_rgba(&img)).unwrap();

    let replaced = scenefile::apply_texture_overrides(&mut ngn, std::slice::from_ref(&mod_dir), 1);
    assert_eq!(replaced, vec![name]);
    let after = ts2::bmp::decode(&ngn.textures[0].bmp, Some(ts2::bmp::PC_KEY)).unwrap();
    assert_eq!((after.width, after.height, after.rgba), (4, 2, img.rgba));
    assert_ne!((before.width, before.height), (4, 2));
    // Another level number doesn't pick it up.
    let mut other = ngn::parse(&std::fs::read(&path).unwrap()).unwrap();
    assert!(scenefile::apply_texture_overrides(&mut other, std::slice::from_ref(&mod_dir), 2).is_empty());
    let _ = std::fs::remove_dir_all(&mod_dir);
}

/// Every campaign level with one of each addable creature and pickup added: the original lists
/// stay as they are, the added creatures are alive, and the added pickups can be collected.
#[test]
fn added_creatures_live_and_added_pickups_collect_in_every_level() {
    let Some(game) = game_dir() else {
        eprintln!("skipped: TS2_GAME_DIR not set");
        return;
    };
    let exe = ts2::formats::exe::Exe::parse(std::fs::read(game.join("toy2.exe")).unwrap()).unwrap();
    for level in &ts2::campaign::LEVELS {
        let path = level.path(&game);
        let ngn = ngn::parse(&std::fs::read(&path).unwrap()).unwrap();
        let raw = packets::parse(&std::fs::read(path.with_extension("raw")).unwrap()).unwrap();
        let original: Vec<_> = raw.iter().flat_map(packets::spawns).collect();
        let dat = std::fs::read(path.with_extension("dat")).unwrap();
        let internal = ts2::formats::exe::level_number(&path).unwrap();
        let (plain, _) = scenefile::pickups(internal, &dat, Some(&exe), &[]).unwrap();

        let mut scene = Scene::default();
        for c in &ngn.creatures {
            if scenefile::template(&original, c.id as u8).is_some_and(|t| scenefile::stands_alone(&original[t])) {
                scene.creatures.push(scenefile::NewCreature { creature: c.name.clone(), pos: [0, -50000, 0], ..Default::default() });
            }
        }
        let mut ids: Vec<u8> = Vec::new();
        for p in &plain.items {
            if scenefile::can_add(p.kind) && !ids.contains(&p.id) {
                ids.push(p.id);
            }
        }
        scene.new_pickups = ids.iter().enumerate().map(|(k, &id)| ts2::formats::leveldat::PickupPoint { pos: [k as i32 * 3000, -90000, 0], id }).collect();
        println!("{}: {} pickup types; {:?}", level.name, ids.len(), scene.creatures.iter().map(|c| &c.creature).collect::<Vec<_>>());

        let scene = Scene::parse(&scene.to_toml()).unwrap();
        let mut spawns = original.clone();
        scenefile::apply_all_spawns(std::slice::from_ref(&scene), &mut spawns, &ngn, &Default::default());
        assert_eq!(spawns[..original.len()], original[..], "{}", level.name);
        assert_eq!(spawns.len(), original.len() + scene.creatures.len());
        let cr = ts2::creatures::Creatures::new(&spawns, Some(&exe), vec![7; 256]);
        assert!(cr.slots[original.len()..].iter().all(|c| c.health > 0), "{}: an added creature is dead", level.name);

        let (mut p, _) = scenefile::pickups(internal, &dat, Some(&exe), std::slice::from_ref(&scene)).unwrap();
        let n = plain.items.len();
        assert_eq!(p.items[..n], plain.items[..], "{}", level.name);
        assert_eq!(p.items.len(), n + ids.len());
        let mut specials = ts2::specials::Specials::new(&ngn);
        let before = specials.clone();
        p.apply(&mut specials);
        for i in n..p.items.len() {
            let item = p.items[i].clone();
            let at = item.pos.map(|v| v as f32);
            if !item.is_sprite() {
                let s = specials.get(item.special()).unwrap_or_else(|| panic!("{}: no model for pickup {:#x}", level.name, item.id));
                assert_eq!(s.pos, at);
                assert_eq!(specials.get(item.id as i32).unwrap().pos, before.get(item.id as i32).unwrap().pos, "the original stays put");
            }
            // Those locked behind a move can't be taken yet, like the originals.
            let events = p.tick([at[0], at[1] + 230.0, at[2]], at);
            let taken = events.iter().any(|e| matches!(e, ts2::pickups::Event::Collected { index, .. } if *index == i));
            assert_eq!(taken, item.radius != 0, "{}: pickup {:#x}", level.name, item.id);
        }
    }
}

/// Every creature other levels can lend, added to every level that lacks it.
#[test]
fn creatures_from_other_levels_join_every_level() {
    let Some(game) = game_dir() else {
        eprintln!("skipped: TS2_GAME_DIR not set");
        return;
    };
    let exe = ts2::formats::exe::Exe::parse(std::fs::read(game.join("toy2.exe")).unwrap()).unwrap();
    let t = std::time::Instant::now();
    let offers = ts2::guests::offers(&game);
    println!("{} offers in {:?}: {offers:?}", offers.len(), t.elapsed());
    assert!(offers.len() > 10);
    for level in &ts2::campaign::LEVELS {
        let path = level.path(&game);
        let mut ngn = ngn::parse(&std::fs::read(&path).unwrap()).unwrap();
        let own = ngn.creatures.len();
        let raw = packets::parse(&std::fs::read(path.with_extension("raw")).unwrap()).unwrap();
        let original: Vec<_> = raw.iter().flat_map(packets::spawns).collect();
        let lent: Vec<_> = offers.iter().filter(|o| ngn.creatures.iter().all(|c| c.id != o.id as usize)).collect();
        let mut scene = Scene::default();
        for o in &lent {
            scene.creatures.push(scenefile::NewCreature { creature: o.name.clone(), from: Some(o.from), ..Default::default() });
        }
        let scenes = [Scene::parse(&scene.to_toml()).unwrap()];
        let mut guests = ts2::guests::Guests::default();
        guests.gather(&mut ngn, &game, &scenes);
        assert_eq!(ngn.creatures.len(), own + lent.len(), "{}", level.name);
        let mut spawns = original.clone();
        scenefile::apply_all_spawns(&scenes, &mut spawns, &ngn, &guests);
        assert_eq!(spawns[..original.len()], original[..]);
        assert_eq!(spawns.len(), original.len() + lent.len());
        let cr = ts2::creatures::Creatures::new(&spawns, Some(&exe), vec![7; 256]);
        for (o, c) in lent.iter().zip(&cr.slots[original.len()..]) {
            assert!(c.id == o.id && c.health > 0, "{}: {} is dead", level.name, o.name);
            let model = ngn.creatures.iter().find(|m| m.id == o.id as usize).unwrap();
            assert!(!ts2::scene::creature_batches_turned(&ngn, model, [0.0; 3], [0.0; 3], None).is_empty(), "{}", o.name);
        }
        // Each type makes its own level's sounds: the same samples it has there.
        let mut bank = ts2::audio::SoundBank::load(&exe, &game.join("data/sfx"), level.internal_id).unwrap();
        bank.lend(&exe, &game.join("data/sfx"), guests.homes.values().copied());
        for home in guests.homes.values().copied().collect::<std::collections::BTreeSet<_>>() {
            let there = ts2::audio::SoundBank::load(&exe, &game.join("data/sfx"), home as usize).unwrap();
            for id in 1..0x100u16 {
                if let Some((s, ..)) = there.sound(id) {
                    let here = bank.sound((home as u16) << 8 | id).unwrap_or_else(|| panic!("level {home} sound {id:#x}")).0;
                    assert!(here.data == s.data, "{}: level {home} sound {id:#x}", level.name);
                }
            }
        }
    }
}
