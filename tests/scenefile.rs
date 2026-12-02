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
    scenefile::apply_all_spawns(std::slice::from_ref(&scene), &mut spawns, &ngn);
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
