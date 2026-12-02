//! Deviation (mod): scene files, the level editor's saved changes (docs/opents2-design.md Â§4).
//!
//! A mod's `scenes/levelNN.toml` (NN = the launcher's level number, 01â€“15) edits the level's
//! creature spawns (`.raw`) and pickups (`.dat` list 63) by their index in the original lists:
//!
//! ```toml
//! [[spawn]]          # an original spawn, changed
//! index = 17
//! pos = [12852, 0, 959]   # level units
//! facing = 90.0           # degrees (stored in 256 steps)
//! type = "REX"            # a creature of this level's .ngn
//! [[spawn]]
//! index = 3
//! remove = true
//! [[pickup]]
//! index = 42
//! pos = [100, -50, 2000]
//! id = 49                 # below 0x30 a coin sprite, else a special object
//! [[creature]]            # an added creature
//! type = "REX"
//! pos = [0, 0, 0]
//! facing = 0.0
//! ```
//!
//! Removing never shifts an index: a removed spawn becomes an empty creature slot (id 0) and a
//! removed pickup is marked taken, so level scripts that address slots or pickups by number keep
//! working. Mods apply in load order, each to the result of the ones before.
//!
//! A mod's `textures/levelNN/<name>.png` replaces the `.ngn` texture of that name (any size: the
//! UVs are 0â€“1).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::formats::leveldat::PickupPoint;
use crate::formats::packets::Spawn;

/// The engine fills at most this many creature slots from the spawn list.
pub const MAX_SPAWNS: usize = 64;

/// Height (level units, +Y down) a removed pickup is parked at; room to spare below i32::MIN
/// for the engine's arithmetic on it.
pub const REMOVED_Y: i32 = -0x4000_0000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    #[serde(default, rename = "spawn", skip_serializing_if = "Vec::is_empty")]
    pub spawns: Vec<SpawnEdit>,
    #[serde(default, rename = "pickup", skip_serializing_if = "Vec::is_empty")]
    pub pickups: Vec<PickupEdit>,
    #[serde(default, rename = "creature", skip_serializing_if = "Vec::is_empty")]
    pub creatures: Vec<NewCreature>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SpawnEdit {
    pub index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos: Option<[i32; 3]>,
    /// Degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing: Option<f32>,
    /// A creature name from the level's `.ngn` (as `creatures.cfg`).
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub creature: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub remove: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PickupEdit {
    pub index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos: Option<[i32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u8>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub remove: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NewCreature {
    #[serde(rename = "type")]
    pub creature: String,
    pub pos: [i32; 3],
    #[serde(default)]
    pub facing: f32,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// The spawn record's facing byte (`Record::face`, a 256-step turn) for `degrees`.
pub fn face_byte(degrees: f32) -> u8 {
    (degrees / 360.0 * 256.0).round().rem_euclid(256.0) as u8
}

/// Degrees for a facing byte.
pub fn face_degrees(face: u8) -> f32 {
    face as f32 * 360.0 / 256.0
}

impl SpawnEdit {
    fn is_empty(&self) -> bool {
        self.pos.is_none() && self.facing.is_none() && self.creature.is_none() && !self.remove
    }
}

impl PickupEdit {
    fn is_empty(&self) -> bool {
        self.pos.is_none() && self.id.is_none() && !self.remove
    }
}

impl Scene {
    pub fn parse(text: &str) -> Result<Scene, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    /// The file's text: edits sorted by index, empty ones left out.
    pub fn to_toml(&self) -> String {
        let mut s = self.clone();
        s.tidy();
        let body = toml::to_string(&s).unwrap_or_default();
        format!("# Made with the OpenToyStory2 level editor. Indices are positions in the level's own lists.\n\n{body}")
    }

    pub fn is_empty(&self) -> bool {
        self.spawns.iter().all(SpawnEdit::is_empty) && self.pickups.iter().all(PickupEdit::is_empty) && self.creatures.is_empty()
    }

    /// Drops empty edits and merges duplicates (later fields win), sorted by index.
    pub fn tidy(&mut self) {
        let mut spawns: Vec<SpawnEdit> = Vec::new();
        for e in self.spawns.drain(..) {
            match spawns.iter_mut().find(|s| s.index == e.index) {
                Some(s) => {
                    s.pos = e.pos.or(s.pos);
                    s.facing = e.facing.or(s.facing);
                    s.creature = e.creature.or(s.creature.take());
                    s.remove |= e.remove;
                }
                None => spawns.push(e),
            }
        }
        spawns.retain(|s| !s.is_empty());
        spawns.sort_by_key(|s| s.index);
        self.spawns = spawns;
        let mut pickups: Vec<PickupEdit> = Vec::new();
        for e in self.pickups.drain(..) {
            match pickups.iter_mut().find(|p| p.index == e.index) {
                Some(p) => {
                    p.pos = e.pos.or(p.pos);
                    p.id = e.id.or(p.id);
                    p.remove |= e.remove;
                }
                None => pickups.push(e),
            }
        }
        pickups.retain(|p| !p.is_empty());
        pickups.sort_by_key(|p| p.index);
        self.pickups = pickups;
    }

    /// The edit for original spawn `index`, made if missing.
    pub fn spawn_mut(&mut self, index: usize) -> &mut SpawnEdit {
        let i = match self.spawns.iter().position(|s| s.index == index) {
            Some(i) => i,
            None => {
                self.spawns.push(SpawnEdit { index, ..Default::default() });
                self.spawns.len() - 1
            }
        };
        &mut self.spawns[i]
    }

    /// The edit for original pickup `index`, made if missing.
    pub fn pickup_mut(&mut self, index: usize) -> &mut PickupEdit {
        let i = match self.pickups.iter().position(|p| p.index == index) {
            Some(i) => i,
            None => {
                self.pickups.push(PickupEdit { index, ..Default::default() });
                self.pickups.len() - 1
            }
        };
        &mut self.pickups[i]
    }

    /// Applies the spawn edits and added creatures to `spawns`. `type_id` maps a creature name to
    /// its id. Returns warnings (unknown indices or names, too many spawns).
    pub fn apply_spawns(&self, spawns: &mut Vec<Spawn>, type_id: impl Fn(&str) -> Option<u8>) -> Vec<String> {
        let mut warnings = Vec::new();
        for e in &self.spawns {
            let Some(s) = spawns.get_mut(e.index) else {
                warnings.push(format!("spawn {} doesn't exist ({} spawns)", e.index, spawns.len()));
                continue;
            };
            if let Some(p) = e.pos {
                s.pos = p;
            }
            if let Some(f) = e.facing {
                s.params[2] = face_byte(f);
            }
            if let Some(name) = &e.creature {
                match type_id(name) {
                    Some(id) => s.creature = id,
                    None => warnings.push(format!("spawn {}: no creature {name} in this level", e.index)),
                }
            }
            if e.remove {
                s.creature = 0;
            }
        }
        for c in &self.creatures {
            match type_id(&c.creature) {
                Some(id) => {
                    let mut params = [0u8; 19];
                    params[2] = face_byte(c.facing);
                    spawns.push(Spawn { pos: c.pos, creature: id, params });
                }
                None => warnings.push(format!("added creature: no creature {} in this level", c.creature)),
            }
        }
        if spawns.len() > MAX_SPAWNS {
            warnings.push(format!("{} spawns; only the first {MAX_SPAWNS} are used", spawns.len()));
        }
        warnings
    }

    /// Applies the pickup moves and type changes to the level's list 63 entries.
    pub fn apply_pickup_points(&self, points: &mut [PickupPoint]) -> Vec<String> {
        let mut warnings = Vec::new();
        for e in &self.pickups {
            let Some(p) = points.get_mut(e.index) else {
                warnings.push(format!("pickup {} doesn't exist ({} pickups)", e.index, points.len()));
                continue;
            };
            if let Some(pos) = e.pos {
                p.pos = pos;
            }
            if let Some(id) = e.id {
                p.id = id;
            }
        }
        warnings
    }

    /// Indices of the list 63 pickups this scene removes.
    pub fn removed_pickups(&self) -> impl Iterator<Item = usize> + '_ {
        self.pickups.iter().filter(|p| p.remove).map(|p| p.index)
    }
}

/// The level's spawns with `scenes` applied in order; warnings are printed.
pub fn apply_all_spawns(scenes: &[Scene], spawns: &mut Vec<Spawn>, ngn: &crate::formats::ngn::Ngn) {
    let type_id = |name: &str| ngn.creatures.iter().find(|c| c.name.eq_ignore_ascii_case(name)).and_then(|c| u8::try_from(c.id).ok());
    for s in scenes {
        for w in s.apply_spawns(spawns, type_id) {
            eprintln!("scene file: {w}");
        }
    }
}

/// The level's pickups (as `Pickups::new`) with `scenes` applied: list 63 entries moved,
/// retyped or marked taken. Also returns how many came from list 63.
pub fn pickups(level: usize, dat: &[u8], exe: Option<&crate::formats::exe::Exe>, scenes: &[Scene]) -> Result<(crate::pickups::Pickups, usize), crate::formats::leveldat::Error> {
    let lists = crate::formats::leveldat::parse(dat)?;
    let objects = crate::formats::leveldat::special_objects(dat)?;
    let points = crate::formats::leveldat::pickup_points(&lists);
    Ok(pickups_from(level, points, &objects, exe, scenes))
}

/// As [`pickups`], from the level's list 63 entries and special objects.
pub fn pickups_from(
    level: usize,
    mut points: Vec<PickupPoint>,
    objects: &[Option<crate::formats::leveldat::Object>],
    exe: Option<&crate::formats::exe::Exe>,
    scenes: &[Scene],
) -> (crate::pickups::Pickups, usize) {
    for s in scenes {
        for w in s.apply_pickup_points(&mut points) {
            eprintln!("scene file: {w}");
        }
    }
    let mut p = crate::pickups::Pickups::build(level, &points, objects, exe);
    for s in scenes {
        for i in s.removed_pickups().filter(|&i| i < points.len()) {
            if let Some(item) = p.items.get_mut(i) {
                // Taken, and parked far above the level as the game hides pickups (y =
                // 0x80000000), so a script that shows every collectable again can't bring it
                // back within reach.
                item.removed = true;
                item.pos[1] = REMOVED_Y;
            }
        }
    }
    (p, points.len())
}

/// `img` as an RGBA PNG (the editor saves texture overrides with it).
pub fn encode_png_rgba(img: &crate::bmp::Image) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = ::png::Encoder::new(&mut out, img.width, img.height);
        enc.set_color(::png::ColorType::Rgba);
        enc.set_depth(::png::BitDepth::Eight);
        if let Ok(mut w) = enc.write_header() {
            let _ = w.write_image_data(&img.rgba);
        }
    }
    out
}

/// `<mod>/scenes/levelNN.toml` for launcher level `number`.
pub fn scene_path(mod_dir: &Path, number: usize) -> PathBuf {
    mod_dir.join("scenes").join(format!("level{number:02}.toml"))
}

/// `<mod>/textures/levelNN` for launcher level `number`.
pub fn texture_dir(mod_dir: &Path, number: usize) -> PathBuf {
    mod_dir.join("textures").join(format!("level{number:02}"))
}

/// The scene files of `mod_dirs` (load order) for launcher level `number`. A file that can't
/// be read is reported and skipped.
pub fn load_scenes(mod_dirs: &[PathBuf], number: usize) -> Vec<Scene> {
    mod_dirs
        .iter()
        .filter_map(|d| {
            let path = scene_path(d, number);
            let text = std::fs::read_to_string(&path).ok()?;
            match Scene::parse(&text) {
                Ok(s) => Some(s),
                Err(e) => {
                    eprintln!("{}: {e}", path.display());
                    None
                }
            }
        })
        .collect()
}

/// Decodes a PNG to RGBA8.
pub fn decode_png(bytes: &[u8]) -> Result<crate::bmp::Image, String> {
    let mut decoder = ::png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(::png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("PNG too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let px = (info.width * info.height) as usize;
    let rgba = match info.color_type {
        ::png::ColorType::Rgba => buf[..px * 4].to_vec(),
        ::png::ColorType::Rgb => buf[..px * 3].chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        ::png::ColorType::GrayscaleAlpha => buf[..px * 2].chunks_exact(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        ::png::ColorType::Grayscale => buf[..px].iter().flat_map(|&g| [g, g, g, 255]).collect(),
        ::png::ColorType::Indexed => return Err("indexed PNG not expanded".into()),
    };
    Ok(crate::bmp::Image { width: info.width, height: info.height, rgba })
}

/// The override PNG for texture `name` among `mod_dirs` (the last in load order wins).
pub fn texture_override(mod_dirs: &[PathBuf], number: usize, name: &str) -> Option<PathBuf> {
    mod_dirs.iter().rev().find_map(|d| {
        let dir = texture_dir(d, number);
        std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).find(|p| {
            p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")) && p.file_stem().is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(name))
        })
    })
}

/// Replaces each texture of `ngn` that a mod overrides with the mod's PNG. Returns the names
/// replaced, and reports PNGs that can't be read.
pub fn apply_texture_overrides(ngn: &mut crate::formats::ngn::Ngn, mod_dirs: &[PathBuf], number: usize) -> Vec<String> {
    let mut done = Vec::new();
    for t in &mut ngn.textures {
        let Some(path) = texture_override(mod_dirs, number, &t.name) else { continue };
        match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| decode_png(&b)) {
            Ok(img) => {
                t.bmp = crate::bmp::encode_rgba32(&img);
                done.push(t.name.clone());
            }
            Err(e) => eprintln!("{}: {e}", path.display()),
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn(creature: u8, x: i32) -> Spawn {
        Spawn { pos: [x, 0, 0], creature, params: [7; 19] }
    }

    fn ids(name: &str) -> Option<u8> {
        match name {
            "REX" => Some(9),
            "ZURG3" => Some(4),
            _ => None,
        }
    }

    fn sample() -> Scene {
        Scene {
            spawns: vec![
                SpawnEdit { index: 2, pos: Some([5, 6, 7]), facing: Some(90.0), creature: Some("REX".into()), remove: false },
                SpawnEdit { index: 0, remove: true, ..Default::default() },
            ],
            pickups: vec![PickupEdit { index: 1, pos: Some([1, 2, 3]), id: Some(0x31), remove: false }, PickupEdit { index: 0, remove: true, ..Default::default() }],
            creatures: vec![NewCreature { creature: "ZURG3".into(), pos: [100, -20, 300], facing: 180.0 }],
        }
    }

    #[test]
    fn round_trip() {
        let s = sample();
        let text = s.to_toml();
        let back = Scene::parse(&text).unwrap();
        let mut tidy = s.clone();
        tidy.tidy();
        assert_eq!(back, tidy, "{text}");
        assert!(text.contains("[[spawn]]") && text.contains("type = \"REX\"") && text.contains("remove = true"), "{text}");
        assert!(!text.contains("facing = 0") || text.contains("[[creature]]"));
    }

    #[test]
    fn parses_the_documented_example() {
        let s = Scene::parse("[[spawn]]\nindex = 17\npos = [12852, 0, 959]\nfacing = 90.0\ntype = \"REX\"\n[[pickup]]\nindex = 42\nremove = true\n").unwrap();
        assert_eq!(s.spawns[0].index, 17);
        assert_eq!(s.spawns[0].creature.as_deref(), Some("REX"));
        assert_eq!(s.removed_pickups().collect::<Vec<_>>(), vec![42]);
        assert!(Scene::parse("[[spawn]]\npos = [1, 2, 3]\n").is_err(), "index is required");
    }

    #[test]
    fn applying_edits_spawns_without_shifting_indices() {
        let mut spawns = vec![spawn(4, 0), spawn(4, 10), spawn(4, 20)];
        let warnings = sample().apply_spawns(&mut spawns, ids);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(spawns.len(), 4);
        assert_eq!(spawns[0].creature, 0, "removed: an empty slot, still at index 0");
        assert_eq!((spawns[1].creature, spawns[1].pos), (4, [10, 0, 0]), "untouched");
        assert_eq!((spawns[2].creature, spawns[2].pos, spawns[2].params[2]), (9, [5, 6, 7], 64));
        assert_eq!(spawns[2].params[3], 7, "other record bytes kept");
        assert_eq!((spawns[3].creature, spawns[3].pos, spawns[3].params[2]), (4, [100, -20, 300], 128));
    }

    #[test]
    fn bad_edits_warn_and_change_nothing() {
        let mut spawns = vec![spawn(4, 0)];
        let s = Scene { spawns: vec![SpawnEdit { index: 5, remove: true, ..Default::default() }, SpawnEdit { index: 0, creature: Some("NOBODY".into()), ..Default::default() }], ..Default::default() };
        assert_eq!(s.apply_spawns(&mut spawns, ids).len(), 2);
        assert_eq!(spawns[0].creature, 4);
        let many = Scene { creatures: vec![NewCreature { creature: "REX".into(), ..Default::default() }; MAX_SPAWNS], ..Default::default() };
        assert!(many.apply_spawns(&mut spawns, ids)[0].contains("only the first 64"));
    }

    #[test]
    fn pickups_move_retype_and_remove() {
        let mut points = vec![PickupPoint { pos: [0; 3], id: 1 }, PickupPoint { pos: [9; 3], id: 1 }];
        let s = sample();
        assert!(s.apply_pickup_points(&mut points).is_empty());
        assert_eq!((points[1].pos, points[1].id), ([1, 2, 3], 0x31));
        assert_eq!(points[0].pos, [0; 3]);
        assert_eq!(s.removed_pickups().collect::<Vec<_>>(), vec![0]);
    }

    #[test]
    fn tidy_merges_and_drops_empty_edits() {
        let mut s = Scene::default();
        s.spawn_mut(3).pos = Some([1, 1, 1]);
        s.spawn_mut(3).facing = Some(45.0);
        s.spawn_mut(1);
        s.tidy();
        assert_eq!(s.spawns.len(), 1);
        assert_eq!((s.spawns[0].pos, s.spawns[0].facing), (Some([1, 1, 1]), Some(45.0)));
        assert!(Scene::default().is_empty());
    }

    #[test]
    fn facing_bytes() {
        assert_eq!(face_byte(0.0), 0);
        assert_eq!(face_byte(90.0), 64);
        assert_eq!(face_byte(-90.0), 192);
        assert_eq!(face_byte(359.9), 0);
        assert_eq!(face_degrees(64), 90.0);
    }

    #[test]
    fn texture_override_png_is_found_case_insensitively_last_mod_wins() {
        let root = std::env::temp_dir().join(format!("ts2-scenefile-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        let png = encode_test_png();
        for d in [&a, &b] {
            std::fs::create_dir_all(texture_dir(d, 4)).unwrap();
        }
        std::fs::write(texture_dir(&a, 4).join("TEX07.png"), &png).unwrap();
        std::fs::write(texture_dir(&b, 4).join("tex07.PNG"), &png).unwrap();
        let found = texture_override(&[a.clone(), b.clone()], 4, "tex07").unwrap();
        assert!(found.starts_with(&b));
        assert!(texture_override(std::slice::from_ref(&a), 5, "tex07").is_none(), "another level");
        let img = decode_png(&png).unwrap();
        assert_eq!((img.width, img.height, &img.rgba[..4]), (2, 1, &[10u8, 20, 30, 255][..]));
        let see_through = crate::bmp::Image { width: 1, height: 2, rgba: vec![1, 2, 3, 4, 5, 6, 7, 8] };
        assert_eq!(decode_png(&encode_png_rgba(&see_through)).unwrap().rgba, see_through.rgba, "RGBA round trip");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A 2Ã—1 RGB PNG: (10, 20, 30), (40, 50, 60).
    fn encode_test_png() -> Vec<u8> {
        crate::png::encode_rgb(2, 1, &[10, 20, 30, 40, 50, 60])
    }
}
