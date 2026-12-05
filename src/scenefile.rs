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
//! size = 2.0              # against its normal size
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
//! like = 17               # optional: copy this original spawn's settings
//! from = 4                # optional: the launcher level it comes from (`guests`); `like` is then a spawn of that level
//! size = 0.5              # optional
//! [[new_pickup]]     # an added pickup
//! id = 16                 # as [[pickup]]
//! pos = [0, 0, 0]
//! [[piece]]               # an original level piece (an instance of the .ngn's first layer), changed
//! index = 12
//! pos = [0.0, 0.0, 0.0]   # the middle of its base
//! turn = 90.0             # degrees about the vertical
//! size = [2.0, 1.0, 1.0]  # along x, y and z, before turning
//! solid = true            # collides where it now is (its old collision stays: `pieces`)
//! remove = true
//! [[new_piece]]           # an added piece: a copy of an original one
//! copy = 12
//! pos = [0.0, 0.0, 0.0]
//! [start]                 # where Buzz starts, instead of the level's own start
//! pos = [0.0, 0.0, 0.0]   # he's put on the floor below this
//! facing = 90.0
//! [course]                # a timed course (`course`)
//! ```
//!
//! An added (or retyped) creature needs the rest of its record: behaviour script, health, what
//! can hit it, patrol zone, speed. It copies them from an original spawn of the same type.
//! Added creatures and pickups go at the end of the engine's lists.
//!
//! Removing never shifts an index: a removed spawn becomes an empty creature slot (id 0) and a
//! removed pickup is marked taken, so level scripts that address slots or pickups by number keep
//! working. Mods apply in load order, each to the result of the ones before.
//!
//! A mod's `textures/levelNN/<name>.png` replaces the `.ngn` texture of that name (any size: the
//! UVs are 0–1).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::course::Course;
use crate::creatures::Record;
use crate::formats::leveldat::PickupPoint;
use crate::formats::packets::Spawn;
use crate::guests::Guests;
use crate::pickups::Kind;
use crate::pieces::Placing;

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
    #[serde(default, rename = "new_pickup", skip_serializing_if = "Vec::is_empty")]
    pub new_pickups: Vec<PickupPoint>,
    #[serde(default, rename = "piece", skip_serializing_if = "Vec::is_empty")]
    pub pieces: Vec<PieceEdit>,
    #[serde(default, rename = "new_piece", skip_serializing_if = "Vec::is_empty")]
    pub new_pieces: Vec<NewPiece>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Start>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub course: Option<Course>,
}

/// Where Buzz starts (level units, +Y down; degrees).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub pos: [f32; 3],
    #[serde(default)]
    pub facing: f32,
}

impl Start {
    /// As the `--start x,y,z,facing` argument.
    pub fn parse(word: &str) -> Option<Start> {
        let v: Vec<f32> = word.split(',').map(|s| s.trim().parse().ok().filter(|v: &f32| v.is_finite())).collect::<Option<_>>()?;
        let [x, y, z, facing] = v[..] else { return None };
        Some(Start { pos: [x, y, z], facing })
    }

    /// On the floor below it. (The level's own starts prefer one above: `World::start_floor`.)
    pub fn feet(&self, world: &crate::game::World) -> glam::Vec3 {
        let p = glam::Vec3::from(self.pos);
        world.floor_below(p.x, p.z, p.y - 32.0).map_or(p, |y| glam::Vec3::new(p.x, y - 8.0, p.z))
    }
}

/// A changed level piece (see `pieces`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PieceEdit {
    pub index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solid: Option<bool>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub remove: bool,
}

/// An added level piece: a copy of original piece `copy`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewPiece {
    pub copy: usize,
    pub pos: [f32; 3],
    #[serde(default)]
    pub turn: f32,
    #[serde(default = "full_size")]
    pub size: [f32; 3],
    #[serde(default = "yes")]
    pub solid: bool,
}

fn full_size() -> [f32; 3] {
    [1.0; 3]
}

fn yes() -> bool {
    true
}

impl PieceEdit {
    /// `solid` alone changes nothing: where it always stood, the level's own collision does.
    pub fn is_empty(&self) -> bool {
        self.pos.is_none() && self.turn.is_none() && self.size.is_none() && !self.remove
    }

    /// Takes over what `e` says.
    pub fn merge(&mut self, e: PieceEdit) {
        self.pos = e.pos.or(self.pos);
        self.turn = e.turn.or(self.turn);
        self.size = e.size.or(self.size);
        self.solid = e.solid.or(self.solid);
        self.remove |= e.remove;
    }

    /// Where it puts a piece that stood at `at`.
    pub fn placing(&self, at: Placing) -> Placing {
        Placing { pos: self.pos.unwrap_or(at.pos), turn: self.turn.unwrap_or(at.turn), size: self.size.unwrap_or(at.size) }
    }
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
    /// Against its normal size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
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
    /// The original spawn whose settings it copies (a duplicate keeps its source's); without
    /// one, see [`template`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub like: Option<usize>,
    /// The launcher level it comes from, if not this one (`guests`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<usize>,
    /// Against its normal size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
}

/// The sizes a creature can have.
pub const SIZES: std::ops::RangeInclusive<f32> = 0.25..=5.0;

fn fit(size: f32) -> f32 {
    size.clamp(*SIZES.start(), *SIZES.end())
}

/// Does `s` behave by itself anywhere in its level: an ordinary enemy or a bystander? Not
/// bosses, the five to be found (health 0x66: the level scripts expect exactly five), or types
/// that are parts of something else.
pub fn stands_alone(s: &Spawn) -> bool {
    // Level 4's paint, the plane and the box it drops (which find each other by slot), and
    // level 9's flails.
    if matches!(s.creature, 0 | 0x11 | 0x18 | 0x19 | 0x37) {
        return false;
    }
    let r = Record::from_params(&s.params);
    if r.flags & 0x100 != 0 {
        // Fights: hittable, and not with a boss's health.
        r.state & 2 != 0 && (1..=10).contains(&r.health) && (r.respawn == 100 || r.health <= 5)
    } else {
        r.state == 0 && r.health == 1
    }
}

/// The original spawn an added creature of type `id` copies its settings from: the first that
/// [`stands_alone`], else the first of the type.
pub fn template(original: &[Spawn], id: u8) -> Option<usize> {
    original.iter().position(|s| s.creature == id && stands_alone(s)).or_else(|| original.iter().position(|s| s.creature == id))
}

/// Pickups that can be added anywhere; the rest (tokens, challenge items, signs, Mr Potato
/// Head's parts) belong to level scripts.
pub fn can_add(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Coin | Kind::Battery | Kind::Life | Kind::Shield | Kind::Timer | Kind::AmmoA | Kind::AmmoB | Kind::HoverBoots | Kind::Launch
    )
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
        self.pos.is_none() && self.facing.is_none() && self.creature.is_none() && self.size.is_none() && !self.remove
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
        self.spawns.iter().all(SpawnEdit::is_empty) && self.pickups.iter().all(PickupEdit::is_empty) && self.creatures.is_empty() && self.new_pickups.is_empty()
            && self.pieces.iter().all(PieceEdit::is_empty) && self.new_pieces.is_empty() && self.start.is_none() && self.course.is_none()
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
                    s.size = e.size.or(s.size);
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
        let mut pieces: Vec<PieceEdit> = Vec::new();
        for e in self.pieces.drain(..) {
            match pieces.iter_mut().find(|p| p.index == e.index) {
                Some(p) => p.merge(e),
                None => pieces.push(e),
            }
        }
        pieces.retain(|p| !p.is_empty());
        pieces.sort_by_key(|p| p.index);
        self.pieces = pieces;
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

    /// The edit for original piece `index`, made if missing.
    pub fn piece_mut(&mut self, index: usize) -> &mut PieceEdit {
        let i = match self.pieces.iter().position(|p| p.index == index) {
            Some(i) => i,
            None => {
                self.pieces.push(PieceEdit { index, ..Default::default() });
                self.pieces.len() - 1
            }
        };
        &mut self.pieces[i]
    }

    /// Applies the spawn edits and added creatures to `spawns`. `type_id` maps a creature name to
    /// its id; `original` is the level's own list, which settings are copied from
    /// (`guests`' lists for creatures from other levels). Returns warnings (unknown indices or names).
    pub fn apply_spawns(&self, spawns: &mut Vec<Spawn>, original: &[Spawn], guests: &Guests, type_id: impl Fn(&str) -> Option<u8>) -> Vec<String> {
        let mut warnings = Vec::new();
        for e in &self.spawns {
            let Some(s) = spawns.get_mut(e.index) else {
                warnings.push(format!("spawn {} doesn't exist ({} spawns)", e.index, spawns.len()));
                continue;
            };
            if let Some(p) = e.pos {
                s.pos = p;
            }
            if let Some(name) = &e.creature {
                match type_id(name) {
                    Some(id) => {
                        // Another type's behaviour script and zone come with it.
                        if id != s.creature
                            && let Some(t) = template(original, id)
                        {
                            let face = s.params[2];
                            s.params = original[t].params;
                            s.params[2] = face;
                        }
                        s.creature = id;
                    }
                    None => warnings.push(format!("spawn {}: no creature {name} in this level", e.index)),
                }
            }
            if let Some(f) = e.facing {
                s.params[2] = face_byte(f);
            }
            if let Some(v) = e.size {
                s.size = fit(v);
            }
            if e.remove {
                s.creature = 0;
            }
        }
        for c in &self.creatures {
            match type_id(&c.creature) {
                Some(id) => {
                    let original = match c.from {
                        Some(n) => guests.spawns.get(&n).map_or(&[][..], |s| s),
                        None => original,
                    };
                    let like = c.like.filter(|&i| original.get(i).is_some_and(|s| s.creature == id)).or_else(|| template(original, id));
                    // With nothing to copy it just stands there (health 1; 0 would be dead).
                    let mut params = like.map_or([0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], |i| original[i].params);
                    if like.is_none() {
                        warnings.push(format!("added creature: no {} to copy settings from", c.creature));
                    }
                    params[2] = face_byte(c.facing);
                    spawns.push(Spawn { pos: c.pos, creature: id, params, size: c.size.map_or(1.0, fit) });
                }
                None => warnings.push(format!("added creature: no creature {} in this level", c.creature)),
            }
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
pub fn apply_all_spawns(scenes: &[Scene], spawns: &mut Vec<Spawn>, ngn: &crate::formats::ngn::Ngn, guests: &Guests) {
    let type_id = |name: &str| ngn.creatures.iter().find(|c| c.name.eq_ignore_ascii_case(name)).and_then(|c| u8::try_from(c.id).ok());
    let original = spawns.clone();
    for s in scenes {
        for w in s.apply_spawns(spawns, &original, guests, type_id) {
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
    for new in scenes.iter().flat_map(|s| &s.new_pickups) {
        p.add(*new, objects);
        if let Some(item) = p.items.last_mut().filter(|i| !can_add(i.kind)) {
            eprintln!("scene file: pickup type {} can't be added", new.id);
            item.removed = true;
            item.scale = 0.0;
            item.pos[1] = REMOVED_Y;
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
        Spawn { pos: [x, 0, 0], creature, params: [7; 19], size: 1.0 }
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
                SpawnEdit { index: 2, pos: Some([5, 6, 7]), facing: Some(90.0), creature: Some("REX".into()), size: Some(2.0), remove: false },
                SpawnEdit { index: 0, remove: true, ..Default::default() },
            ],
            pickups: vec![PickupEdit { index: 1, pos: Some([1, 2, 3]), id: Some(0x31), remove: false }, PickupEdit { index: 0, remove: true, ..Default::default() }],
            creatures: vec![NewCreature { creature: "ZURG3".into(), pos: [100, -20, 300], facing: 180.0, ..Default::default() }],
            new_pickups: vec![PickupPoint { pos: [7, 8, 9], id: 16 }],
            pieces: vec![PieceEdit { index: 4, pos: Some([1.5, 2.0, 3.0]), turn: Some(90.0), size: Some([2.0, 1.0, 1.0]), solid: Some(true), remove: false }],
            new_pieces: vec![NewPiece { copy: 4, pos: [0.5, 0.0, 0.0], turn: 0.0, size: [1.0; 3], solid: false }],
            start: Some(Start { pos: [1.0, 2.0, 3.0], facing: 90.0 }),
            course: Some(Course { fall: Some(500.0), finish: Some([4.0, 5.0, 6.0]), auto_hop: true }),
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
        spawns[1].params[3] = 1;
        let mut original = spawns.clone();
        original[0] = Spawn { pos: [0; 3], creature: 9, params: [5; 19], size: 1.0 };
        let warnings = sample().apply_spawns(&mut spawns, &original, &Guests::default(), ids);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(spawns.len(), 4);
        assert_eq!(spawns[0].creature, 0, "removed: an empty slot, still at index 0");
        assert_eq!((spawns[1].creature, spawns[1].pos), (4, [10, 0, 0]), "untouched");
        assert_eq!((spawns[2].creature, spawns[2].pos, spawns[2].params[2]), (9, [5, 6, 7], 64));
        assert_eq!(spawns[2].params[3], 5, "retyped: the new type's settings");
        assert_eq!(spawns[3].params[3], 1, "added: the settings of the first of its type");
        assert_eq!((spawns[3].creature, spawns[3].pos, spawns[3].params[2]), (4, [100, -20, 300], 128));
    }

    #[test]
    fn bad_edits_warn_and_change_nothing() {
        let mut spawns = vec![spawn(4, 0)];
        let s = Scene { spawns: vec![SpawnEdit { index: 5, remove: true, ..Default::default() }, SpawnEdit { index: 0, creature: Some("NOBODY".into()), ..Default::default() }], ..Default::default() };
        let original = spawns.clone();
        assert_eq!(s.apply_spawns(&mut spawns, &original, &Guests::default(), ids).len(), 2);
        assert_eq!(spawns[0].creature, 4);
        let many = Scene { creatures: vec![NewCreature { creature: "REX".into(), ..Default::default() }; 300], ..Default::default() };
        let original = vec![spawn(9, 0)];
        assert!(many.apply_spawns(&mut spawns, &original, &Guests::default(), ids).is_empty(), "no limit");
        assert_eq!(spawns.len(), 301);
    }

    #[test]
    fn added_creatures_copy_a_living_spawn() {
        let params = |health: u8, flags: u16, state: u8| {
            let mut p = [0u8; 19];
            (p[3], p[4], p[13]) = (health, 100, state);
            [p[5], p[6]] = flags.to_le_bytes();
            p
        };
        let s = |creature, p| Spawn { pos: [0; 3], creature, params: p, size: 1.0 };
        let friend = s(4, params(0x66, 0x80, 0));
        let boss = s(4, params(29, 0x180, 7));
        let enemy = s(4, params(4, 0x180, 7));
        assert!(!stands_alone(&friend) && !stands_alone(&boss) && stands_alone(&enemy));
        let original = [friend, boss, enemy];
        let add = |like| Scene { creatures: vec![NewCreature { creature: "ZURG3".into(), like, ..Default::default() }], ..Default::default() };
        for (like, want) in [(None, 4), (Some(1), 29), (Some(99), 4)] {
            let mut out = original.to_vec();
            assert!(add(like).apply_spawns(&mut out, &original, &Guests::default(), ids).is_empty());
            assert_eq!(out[3].params[3], want, "like {like:?}");
        }
        // Nothing to copy: alive, with a warning.
        let mut out = Vec::new();
        assert_eq!(add(None).apply_spawns(&mut out, &[], &Guests::default(), ids).len(), 1);
        assert_eq!(out[0].params[3], 1);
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
