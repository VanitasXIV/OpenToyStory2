//! One level as the editor sees it: what can be picked, what is drawn, what the inspector says
//! about each object, and the edits made to it. Built from the engine's own loaders, in game
//! space (level units, +Y down).
//!
//! Edits are a [`Scene`] (the scene file the editor saves) plus replaced textures. They are
//! applied with the same engine code the game uses (`ts2::scenefile`), so what the editor shows
//! is what the game will load. Only the near set (`.ngn` layer 0) is shown and picked.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use glam::Vec3;
use ts2::bmp::Image;
use ts2::formats::leveldat::{Object, PickupPoint};
use ts2::formats::terrain::{self, Terrain};
use ts2::formats::{exe, ngn, packets};
use ts2::pickups::Kind;
use ts2::pieces::{self, Placing};
use ts2::scene::{self, Batch, Blend, GpuVertex};
use ts2::guests::{Guests, Offer};
use ts2::scenefile::{self, NewCreature, NewPiece, PieceEdit, Scene, Start};

use crate::pick::{Hit, PickSet, Pickable, Ray, Shape, Target};

/// A creature spawn: an original one from the level's `.raw` file, or one a scene file adds.
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnInfo {
    /// Index in the spawn list; added creatures follow the `.raw` ones.
    pub index: usize,
    /// `creatures.cfg` id; 0 once removed (an empty slot).
    pub creature: u8,
    /// Level units.
    pub pos: [i32; 3],
    /// The record bytes after the id (byte 2 is the facing, a 256-step turn).
    pub params: [u8; 19],
    /// Against its normal size.
    pub size: f32,
}

impl SpawnInfo {
    pub fn removed(&self) -> bool {
        self.creature == 0
    }
    pub fn facing_degrees(&self) -> f32 {
        scenefile::face_degrees(self.params[2])
    }
}

/// A pickup, from the engine's pickup list.
#[derive(Debug, Clone, PartialEq)]
pub struct PickupInfo {
    /// Index in the engine's list.
    pub index: usize,
    /// Below 0x30 a coin sprite, else a special-object id.
    pub id: u8,
    pub kind: String,
    /// Level units.
    pub pos: [i32; 3],
    /// True for the `.dat` list 63 entries (which come first, in file order); false for those
    /// the engine adds itself, which can't be edited.
    pub from_list: bool,
    /// Index among the scene file's added pickups, which come last.
    pub added: Option<usize>,
    pub removed: bool,
}

impl PickupInfo {
    /// Can the editor change it?
    pub fn editable(&self) -> bool {
        self.from_list || self.added.is_some()
    }
}

/// What the palette adds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum New {
    /// A `creatures.cfg` id.
    Creature(u8),
    /// A pickup id.
    Pickup(u8),
}

fn kind_name(kind: Kind) -> String {
    match kind {
        Kind::Life => "Extra life".into(),
        Kind::Timer => "Laser power-up".into(),
        Kind::AmmoA => "Grappling hook".into(),
        Kind::AmmoB => "Discs".into(),
        Kind::HoverBoots => "Hover boots".into(),
        Kind::Launch => "Rocket boots".into(),
        k => format!("{k:?}"),
    }
}

/// What the editor saves: the scene file and the replaced textures (by `.ngn` texture name).
#[derive(Debug, Clone, Default)]
pub struct Doc {
    pub scene: Scene,
    pub textures: BTreeMap<String, Arc<Image>>,
}

impl Doc {
    fn same(&self, other: &Doc) -> bool {
        let mut a = self.scene.clone();
        let mut b = other.scene.clone();
        a.tidy();
        b.tidy();
        a == b && self.textures.len() == other.textures.len() && self.textures.iter().zip(&other.textures).all(|((n1, i1), (n2, i2))| n1 == n2 && Arc::ptr_eq(i1, i2))
    }

    pub fn is_empty(&self) -> bool {
        self.scene.is_empty() && self.textures.is_empty()
    }
}

/// Where the level's original lists come from, kept to re-apply edits.
struct Source {
    spawns: Vec<packets::Spawn>,
    points: Vec<PickupPoint>,
    objects: Vec<Option<Object>>,
    /// Internal level id (for the pickup builder) and the user's `toy2.exe`.
    internal: usize,
    exe: Option<exe::Exe>,
    /// Pickups the engine adds after list 63 (when there's no `.dat`, none).
    has_pickups: bool,
    /// The `.ngn`'s own texture bytes, to put back when a replacement is undone.
    textures: Vec<Vec<u8>>,
    /// The game folder, for creatures from other levels, and what they have brought so far.
    game: Option<PathBuf>,
    guests: Guests,
    /// The `.ngn`'s own level pieces, and the level's collision.
    layers: Vec<ngn::Layer>,
    terrain: Option<Terrain>,
    /// Buzz's start, from the user's `toy2.exe`.
    start: Option<Start>,
}

pub struct EditorLevel {
    /// Campaign number (1–15, the launcher's order).
    pub number: usize,
    pub path: PathBuf,
    pub ngn: ngn::Ngn,
    pub spawns: Vec<SpawnInfo>,
    pub pickups: Vec<PickupInfo>,
    /// Special-object id of each (layer, instance) that is one.
    pub specials: HashMap<(usize, usize), u16>,
    /// Where Buzz starts.
    pub start: Option<Start>,
    pub picks: PickSet,
    /// The triangles drawn for each pickable, parallel to `picks.items`: the highlight.
    pub outlines: Vec<Vec<[Vec3; 3]>>,
    /// The level pieces, but for the changed and added ones.
    pub geometry: Vec<Batch>,
    /// Creatures, pickup markers, and changed and added pieces (rebuilt after each edit).
    pub actors: Vec<Batch>,
    /// Creature types that can be added or chosen: those with a model in this level that behave
    /// by themselves, so not bosses or characters the level's scripts need (id, name).
    pub creature_types: Vec<(u8, String)>,
    /// Creature types other levels can lend this one, which has no model of them.
    pub offers: Vec<Offer>,
    /// Pickup types that can be added or chosen: one of each kind in this level (id, kind).
    pub pickup_types: Vec<(u8, String)>,
    /// The current edits.
    pub doc: Doc,
    /// The edits as last saved (or loaded).
    saved: Doc,
    undo: Vec<Doc>,
    redo: Vec<Doc>,
    /// The key of the last edit, so a drag makes one undo step.
    last_key: Option<String>,
    /// Bumped when the textures change, so the renderer knows to reload them.
    pub texture_version: u64,
    /// Bumped when `geometry` changes.
    pub geometry_version: u64,
    /// Bumped when creatures or pickups change.
    pub actor_version: u64,
    source: Source,
    /// Instance pickables (fixed), before the actors in `picks`.
    instance_count: usize,
    /// The piece edits as last built into `ngn`.
    built: (Vec<PieceEdit>, Vec<NewPiece>),
    /// Whether original pieces have collision, as found so far.
    collides: RefCell<HashMap<usize, bool>>,
}

/// Half-size of the marker drawn for a pickup and a creature without a model (level units).
const MARKER: f32 = 48.0;
/// Instance flag of pieces drawn over others in the same place: markings, and some floors.
const DECAL: u32 = 0x80000;
/// How far along x a duplicate stands from its original (level units).
const BESIDE: i32 = 350;

impl EditorLevel {
    /// Loads campaign level `number` from the game folder, with the edits saved in `mod_dir`
    /// (the editor's mod), if any.
    pub fn load(game: &Path, number: usize, mod_dir: Option<&Path>) -> Result<EditorLevel, String> {
        let level = ts2::campaign::level(number).ok_or_else(|| format!("no level {number}"))?;
        let path = level.path(game);
        let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let ngn = ngn::parse(&bytes).map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
        let internal = exe::level_number(&path).unwrap_or(level.internal_id);
        let game_exe = std::fs::read(game.join("toy2.exe")).ok().and_then(|b| exe::Exe::parse(b).ok());

        let spawns: Vec<_> = std::fs::read(path.with_extension("raw"))
            .ok()
            .and_then(|b| packets::parse(&b).ok())
            .map(|pk| pk.iter().flat_map(packets::spawns).collect())
            .unwrap_or_default();
        let dat = std::fs::read(path.with_extension("dat")).ok();
        let (points, objects) = match dat.as_deref().map(|d| (ts2::formats::leveldat::parse(d), ts2::formats::leveldat::special_objects(d))) {
            Some((Ok(lists), Ok(objects))) => (ts2::formats::leveldat::pickup_points(&lists), objects),
            _ => (Vec::new(), Vec::new()),
        };
        let start = game_exe.as_ref().and_then(|e| e.player_start(internal).ok()).map(|s| Start { pos: s.pos, facing: s.yaw_radians().to_degrees().rem_euclid(360.0) });
        let terrain = terrain::path_for(&path).and_then(|p| std::fs::read(p).ok()).and_then(|b| terrain::parse(&b).ok());
        let source = Source { spawns, points, objects, internal, exe: game_exe, has_pickups: dat.is_some(), textures: Vec::new(), game: Some(game.to_owned()), guests: Guests::default(), layers: Vec::new(), terrain, start };
        let doc = match mod_dir {
            Some(d) => load_doc(d, number, &ngn)?,
            None => Doc::default(),
        };
        let mut lvl = EditorLevel::from_parts(number, ngn, source, doc);
        lvl.path = path;
        Ok(lvl)
    }

    /// Builds the level from data already loaded (the tests' way in): `points` are the list 63
    /// pickups, `objects` the level's special objects.
    pub fn from_lists(number: usize, ngn: ngn::Ngn, spawns: Vec<packets::Spawn>, points: Vec<PickupPoint>, objects: Vec<Option<Object>>, doc: Doc) -> EditorLevel {
        let source = Source { spawns, points, objects, internal: number, exe: None, has_pickups: true, textures: Vec::new(), game: None, guests: Guests::default(), layers: Vec::new(), terrain: None, start: None };
        EditorLevel::from_parts(number, ngn, source, doc)
    }

    fn from_parts(number: usize, ngn: ngn::Ngn, mut source: Source, doc: Doc) -> EditorLevel {
        source.textures = ngn.textures.iter().map(|t| t.bmp.clone()).collect();
        source.layers = ngn.layers.clone();
        let specials = ngn.specials.iter().map(|s| ((s.layer, s.instance), s.id)).collect();
        let mut picks = PickSet::default();
        let mut outlines = Vec::new();
        let geometry = scene::level_batches_where(&ngn, |l, _, _| l == 0);
        for index in 0..ngn.layers.first().map_or(0, |l| l.instances.len()) {
            let (shape, tris) = piece_shape(&scene::instance_batches(&ngn, 0, index, [0; 3], 1.0));
            if let Some(shape) = shape {
                picks.items.push(Pickable { target: Target::Instance { layer: 0, index }, shape });
                outlines.push(tris);
            }
        }
        let creature_types = ngn
            .creatures
            .iter()
            .filter_map(|c| Some((u8::try_from(c.id).ok()?, c.name.clone())))
            .filter(|(id, _)| scenefile::template(&source.spawns, *id).is_some_and(|t| scenefile::stands_alone(&source.spawns[t])))
            .collect();
        let offers = source.game.as_deref().map(offers).unwrap_or_default().into_iter().filter(|o| ngn.creatures.iter().all(|c| c.id != o.id as usize)).collect();
        let (base, _) = scenefile::pickups_from(source.internal, source.points.clone(), &source.objects, source.exe.as_ref(), &[]);
        let mut pickup_types: Vec<(u8, String)> = Vec::new();
        for p in base.items.iter().take(source.points.len()) {
            if !pickup_types.iter().any(|(id, _)| *id == p.id) {
                pickup_types.push((p.id, kind_name(p.kind)));
            }
        }
        pickup_types.sort();
        // The others are special objects: the first of each kind (not one locked behind a move,
        // radius 0, if there's a choice) stands for it.
        let models = ts2::specials::Specials::new(&ngn);
        let mut others: Vec<_> = base.items.iter().skip(source.points.len()).filter(|p| scenefile::can_add(p.kind) && models.get(p.id as i32).is_some()).collect();
        others.sort_by_key(|p| p.radius == 0);
        for p in others {
            let name = kind_name(p.kind);
            if !pickup_types.iter().any(|(_, n)| *n == name) {
                pickup_types.push((p.id, name));
            }
        }
        let instance_count = picks.items.len();
        let mut lvl = EditorLevel {
            number,
            path: PathBuf::new(),
            ngn,
            spawns: Vec::new(),
            pickups: Vec::new(),
            specials,
            start: None,
            picks,
            outlines,
            geometry,
            actors: Vec::new(),
            creature_types,
            offers,
            pickup_types,
            saved: doc.clone(),
            doc,
            undo: Vec::new(),
            redo: Vec::new(),
            last_key: None,
            texture_version: 0,
            geometry_version: 0,
            actor_version: 0,
            source,
            instance_count,
            built: Default::default(),
            collides: Default::default(),
        };
        lvl.apply_textures();
        lvl.rebuild();
        lvl
    }

    /// Re-applies the edits to the original lists and rebuilds the creatures and pickups.
    fn rebuild(&mut self) {
        let scenes = [self.doc.scene.clone()];
        let mut actors = Vec::new();
        let mut spawns = self.source.spawns.clone();
        if let Some(game) = &self.source.game {
            let before = self.ngn.textures.len();
            self.source.guests.gather(&mut self.ngn, game, &scenes);
            if self.ngn.textures.len() > before {
                self.source.textures.extend(self.ngn.textures[before..].iter().map(|t| t.bmp.clone()));
                self.texture_version += 1;
            }
        }
        self.build_pieces(&scenes);
        scenefile::apply_all_spawns(&scenes, &mut spawns, &self.ngn, &self.source.guests);
        self.spawns = spawns.iter().enumerate().map(|(index, s)| SpawnInfo { index, creature: s.creature, pos: s.pos, params: s.params, size: s.size }).collect();
        self.pickups = if self.source.has_pickups {
            let (p, listed) = scenefile::pickups_from(self.source.internal, self.source.points.clone(), &self.source.objects, self.source.exe.as_ref(), &scenes);
            // Extra batteries and the like are copies of the level's models.
            let mut models = ts2::specials::Specials::new(&self.ngn);
            p.apply(&mut models);
            for s in p.items.iter().filter(|p| p.copy.is_some() && !p.removed).filter_map(|p| models.get(p.special())) {
                scene::merge(&mut actors, scene::special_batches(&self.ngn, s, &mut Vec::new()));
            }
            let first_added = p.items.len() - self.doc.scene.new_pickups.len();
            p.items
                .iter()
                .enumerate()
                .map(|(index, p)| PickupInfo { index, id: p.id, kind: kind_name(p.kind), pos: p.pos, from_list: index < listed, added: index.checked_sub(first_added), removed: p.removed })
                .collect()
        } else {
            Vec::new()
        };

        self.picks.items.truncate(self.instance_count);
        self.outlines.truncate(self.instance_count);
        for s in self.spawns.iter().filter(|s| !s.removed()) {
            let origin = s.pos.map(|v| v as f32);
            // Models face −z; facing 0 looks along +z.
            let yaw = s.params[2] as f32 / 256.0 * std::f32::consts::TAU + std::f32::consts::PI;
            let model = self.ngn.creatures.iter().find(|c| c.id == s.creature as usize);
            let batches = model.map(|c| scene::creature_batches_scaled(&self.ngn, c, origin, [0.0, yaw, 0.0], s.size, None)).unwrap_or_default();
            let (shape, tris) = match scene::bounds(&batches) {
                Some((lo, hi)) => {
                    let tris = batches.iter().flat_map(|b| b.vertices.chunks_exact(3).map(|t| [0, 1, 2].map(|k| Vec3::from(t[k].pos)))).collect();
                    (Shape::Box { min: Vec3::from(lo), max: Vec3::from(hi) }, tris)
                }
                // No model in this level: a box standing on the spawn point.
                None => {
                    let o = Vec3::from(origin);
                    let (min, max) = (o - Vec3::new(MARKER, 2.0 * MARKER, MARKER), o + Vec3::new(MARKER, 0.0, MARKER));
                    let tris = box_tris(min, max);
                    marker(&mut actors, &tris, [0xFF, 0xD0, 0x40, 0x40]);
                    (Shape::Box { min, max }, tris)
                }
            };
            scene::merge(&mut actors, batches);
            self.picks.items.push(Pickable { target: Target::Spawn(s.index), shape });
            self.outlines.push(tris);
        }
        for p in self.pickups.iter().filter(|p| !p.removed) {
            let c = Vec3::from(p.pos.map(|v| v as f32));
            let tris = diamond(c, MARKER);
            let colour = if p.kind == "Coin" { [0xFF, 0xE0, 0xC0, 0x20] } else { [0xFF, 0x30, 0xC0, 0xE0] };
            marker(&mut actors, &tris, colour);
            self.picks.items.push(Pickable { target: Target::Pickup(p.index), shape: Shape::Sphere { centre: c, radius: MARKER * 1.4 } });
            self.outlines.push(tris);
        }
        let changed = self.built.0.iter().map(|e| e.index);
        let first = self.original_pieces();
        for index in changed.chain(first..first + self.built.1.len()) {
            let batches = scene::instance_batches(&self.ngn, 0, index, [0; 3], 1.0);
            if index >= first
                && let (Some(shape), tris) = piece_shape(&batches)
            {
                self.picks.items.push(Pickable { target: Target::Instance { layer: 0, index }, shape });
                self.outlines.push(tris);
            }
            scene::merge(&mut actors, batches);
        }
        self.start = self.doc.scene.start.or(self.source.start);
        if let Some(s) = self.start
            && let Some(buzz) = self.ngn.creatures.iter().find(|c| c.name.eq_ignore_ascii_case("BUZZ"))
        {
            // On the floor below, where the game puts him.
            let p = Vec3::from(s.pos);
            let feet = p + Vec3::Y * self.floor_gap(p).unwrap_or(0.0);
            let yaw = s.facing.to_radians() + std::f32::consts::PI;
            let batches = scene::creature_batches_scaled(&self.ngn, buzz, feet.to_array(), [0.0, yaw, 0.0], 1.0, None);
            if let (Some((lo, hi)), (_, tris)) = (scene::bounds(&batches), piece_shape(&batches)) {
                self.picks.items.push(Pickable { target: Target::Start, shape: Shape::Box { min: Vec3::from(lo), max: Vec3::from(hi) } });
                self.outlines.push(tris);
            }
            scene::merge(&mut actors, batches);
        }
        self.actors = actors;
        self.actor_version += 1;
    }

    /// Rebuilds the level pieces if the scene's changes to them are new.
    fn build_pieces(&mut self, scenes: &[Scene; 1]) {
        let want = (scenes[0].pieces.clone(), scenes[0].new_pieces.clone());
        if want == self.built {
            return;
        }
        self.ngn.layers = self.source.layers.clone();
        for w in pieces::apply(&mut self.ngn, scenes).1 {
            eprintln!("scene file: {w}");
        }
        let set = |e: &[PieceEdit]| e.iter().map(|e| e.index).collect::<BTreeSet<_>>();
        let (before, now) = (set(&self.built.0), set(&want.0));
        for &index in before.union(&now) {
            if let Some(k) = self.picks.items.iter().take(self.instance_count).position(|p| p.target == Target::Instance { layer: 0, index }) {
                let (shape, tris) = piece_shape(&scene::instance_batches(&self.ngn, 0, index, [0; 3], 1.0));
                // A deleted piece keeps its place, with nothing to hit.
                self.picks.items[k].shape = shape.unwrap_or(Shape::Mesh { min: Vec3::ZERO, max: Vec3::ZERO, tris: Vec::new(), textures: Vec::new() });
                self.outlines[k] = tris;
            }
        }
        if before != now {
            let first = self.source.layers.first().map_or(0, |l| l.instances.len());
            self.geometry = scene::level_batches_where(&self.ngn, |l, i, _| l == 0 && i < first && !now.contains(&i));
            self.geometry_version += 1;
        }
        self.built = want;
    }

    /// Puts the replaced textures (or the originals) into the level's texture table.
    fn apply_textures(&mut self) {
        for (i, t) in self.ngn.textures.iter_mut().enumerate() {
            t.bmp = match self.doc.textures.get(&t.name) {
                Some(img) => ts2::bmp::encode_rgba32(img),
                None => self.source.textures[i].clone(),
            };
        }
        self.texture_version += 1;
    }

    // ---- Editing ----

    /// Makes an edit. Edits with the same `key` in a row (a drag) are one undo step.
    pub fn edit(&mut self, key: Option<String>, f: impl FnOnce(&mut Doc)) {
        let textures_before: Vec<(String, usize)> = self.doc.textures.iter().map(|(n, i)| (n.clone(), Arc::as_ptr(i) as usize)).collect();
        if key.is_none() || key != self.last_key {
            self.undo.push(self.doc.clone());
            self.redo.clear();
        }
        self.last_key = key;
        f(&mut self.doc);
        self.doc.scene.tidy();
        let textures_after: Vec<(String, usize)> = self.doc.textures.iter().map(|(n, i)| (n.clone(), Arc::as_ptr(i) as usize)).collect();
        if textures_before != textures_after {
            self.apply_textures();
        }
        self.rebuild();
    }

    /// Ends a run of same-key edits, so the next one starts a new undo step.
    pub fn end_edit(&mut self) {
        self.last_key = None;
    }

    fn restore(&mut self, doc: Doc) {
        self.doc = doc;
        self.last_key = None;
        self.apply_textures();
        self.rebuild();
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else { return false };
        self.redo.push(self.doc.clone());
        self.restore(prev);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else { return false };
        self.undo.push(self.doc.clone());
        self.restore(next);
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// True when there are edits not yet saved.
    pub fn dirty(&self) -> bool {
        !self.doc.same(&self.saved)
    }

    /// The original (unedited) spawn count; spawns from this index on were added.
    pub fn original_spawns(&self) -> usize {
        self.source.spawns.len()
    }

    pub fn set_spawn_pos(&mut self, i: usize, pos: [i32; 3], key: Option<String>) {
        let n = self.original_spawns();
        self.edit(key, |d| match i.checked_sub(n) {
            None => d.scene.spawn_mut(i).pos = Some(pos),
            Some(k) => {
                if let Some(c) = d.scene.creatures.get_mut(k) {
                    c.pos = pos;
                }
            }
        });
    }

    pub fn set_spawn_facing(&mut self, i: usize, degrees: f32, key: Option<String>) {
        let n = self.original_spawns();
        self.edit(key, |d| match i.checked_sub(n) {
            None => d.scene.spawn_mut(i).facing = Some(degrees),
            Some(k) => {
                if let Some(c) = d.scene.creatures.get_mut(k) {
                    c.facing = degrees;
                }
            }
        });
    }

    /// Only an added creature can become one from another level.
    pub fn set_spawn_type(&mut self, i: usize, name: &str) {
        let n = self.original_spawns();
        let from = self.offers.iter().find(|o| o.name == name).map(|o| o.from);
        self.edit(None, |d| match i.checked_sub(n) {
            None => d.scene.spawn_mut(i).creature = Some(name.to_owned()),
            Some(k) => {
                if let Some(c) = d.scene.creatures.get_mut(k) {
                    c.creature = name.to_owned();
                    c.like = None;
                    c.from = from;
                }
            }
        });
    }

    pub fn set_spawn_size(&mut self, i: usize, size: f32, key: Option<String>) {
        let n = self.original_spawns();
        self.edit(key, |d| match i.checked_sub(n) {
            None => d.scene.spawn_mut(i).size = Some(size).filter(|s| *s != 1.0),
            Some(k) => {
                if let Some(c) = d.scene.creatures.get_mut(k) {
                    c.size = Some(size).filter(|s| *s != 1.0);
                }
            }
        });
    }

    // ---- Level pieces ----

    /// How many pieces the level has of its own; those from this index on were added.
    pub fn original_pieces(&self) -> usize {
        self.source.layers.first().map_or(0, |l| l.instances.len())
    }

    /// Where piece `i` stands; None if it can't be edited (special objects belong to scripts).
    pub fn piece(&self, i: usize) -> Option<Placing> {
        match i.checked_sub(self.original_pieces()) {
            None if self.specials.contains_key(&(0, i)) => None,
            None => {
                let at = pieces::placing(&self.source.layers, i)?;
                Some(self.doc.scene.pieces.iter().find(|e| e.index == i).map_or(at, |e| e.placing(at)))
            }
            Some(k) => self.doc.scene.new_pieces.get(k).map(|n| Placing { pos: n.pos, turn: n.turn, size: n.size }),
        }
    }

    /// Does original piece `i` have collision, which stays where it is?
    pub fn piece_collides(&self, i: usize) -> bool {
        *self.collides.borrow_mut().entry(i).or_insert_with(|| {
            let Some(inst) = self.source.layers.first().and_then(|l| l.instances.get(i)) else { return false };
            // The original shape, whatever the edits.
            let alone = ngn::Ngn {
                chunks: Vec::new(),
                specials: Vec::new(),
                textures: Vec::new(),
                creatures: Vec::new(),
                layers: vec![ngn::Layer { meshes: self.source.layers[0].meshes.get(inst.mesh as usize).cloned().into_iter().collect(), instances: vec![ngn::Instance { mesh: 0, ..*inst }] }],
            };
            let (_, tris) = piece_shape(&scene::instance_batches(&alone, 0, 0, [0; 3], 1.0));
            self.source.terrain.as_ref().is_some_and(|t| pieces::has_collision(t, &tris))
        })
    }

    /// Does piece `i`, changed or added, collide where it now stands?
    pub fn piece_solid(&self, i: usize) -> bool {
        match i.checked_sub(self.original_pieces()) {
            None => self.doc.scene.pieces.iter().find(|e| e.index == i).and_then(|e| e.solid).unwrap_or_else(|| self.piece_collides(i)),
            Some(k) => self.doc.scene.new_pieces.get(k).is_some_and(|n| n.solid),
        }
    }

    pub fn piece_edited(&self, i: usize) -> bool {
        i >= self.original_pieces() || self.doc.scene.pieces.iter().any(|e| e.index == i)
    }

    /// Changes piece `i`. What isn't as the level has it is kept in the edit.
    pub fn set_piece(&mut self, i: usize, at: Placing, solid: bool, key: Option<String>) {
        let n = self.original_pieces();
        let was = pieces::placing(&self.source.layers, i);
        self.edit(key, |d| match i.checked_sub(n) {
            None => {
                let Some(was) = was else { return };
                let e = d.scene.piece_mut(i);
                e.pos = Some(at.pos).filter(|p| *p != was.pos);
                e.turn = Some(at.turn).filter(|t| *t != was.turn);
                e.size = Some(at.size).filter(|s| *s != was.size);
                e.solid = Some(solid);
            }
            Some(k) => {
                if let Some(p) = d.scene.new_pieces.get_mut(k) {
                    *p = NewPiece { copy: p.copy, pos: at.pos, turn: at.turn, size: at.size, solid };
                }
            }
        });
    }

    pub fn reset_piece(&mut self, i: usize) {
        self.edit(None, |d| d.scene.pieces.retain(|e| e.index != i));
    }

    /// Drops every edit of original spawn `i`.
    pub fn reset_spawn(&mut self, i: usize) {
        self.edit(None, |d| d.scene.spawns.retain(|s| s.index != i));
    }

    fn first_added_pickup(&self) -> usize {
        self.pickups.len() - self.doc.scene.new_pickups.len()
    }

    fn added_pickup(&self, i: usize) -> Option<usize> {
        self.pickups.get(i).and_then(|p| p.added)
    }

    pub fn set_pickup_pos(&mut self, i: usize, pos: [i32; 3], key: Option<String>) {
        let added = self.added_pickup(i);
        self.edit(key, |d| match added {
            None => d.scene.pickup_mut(i).pos = Some(pos),
            Some(k) => d.scene.new_pickups[k].pos = pos,
        });
    }

    pub fn set_pickup_id(&mut self, i: usize, id: u8) {
        let added = self.added_pickup(i);
        self.edit(None, |d| match added {
            None => d.scene.pickup_mut(i).id = Some(id),
            Some(k) => d.scene.new_pickups[k].id = id,
        });
    }

    // ---- Buzz's start ----

    pub fn set_start(&mut self, start: Start, key: Option<String>) {
        self.edit(key, |d| d.scene.start = Some(start));
    }

    /// Back to the level's own.
    pub fn reset_start(&mut self) {
        self.edit(None, |d| d.scene.start = None);
    }

    // ---- Several at once ----

    /// Where `target` is; None if it can't be moved.
    pub fn position(&self, target: Target) -> Option<Vec3> {
        match target {
            Target::Spawn(i) => self.spawns.get(i).map(|s| Vec3::from(s.pos.map(|v| v as f32))),
            Target::Pickup(i) => self.pickups.get(i).filter(|p| p.editable()).map(|p| Vec3::from(p.pos.map(|v| v as f32))),
            Target::Instance { index, .. } => self.piece(index).map(|p| Vec3::from(p.pos)),
            Target::Start => self.start.map(|s| Vec3::from(s.pos)),
        }
    }

    /// Moves `targets` together, as one edit. Those that can't be moved stay.
    pub fn move_all(&mut self, targets: &[Target], by: Vec3, key: Option<String>) {
        let to: Vec<(Target, Vec3)> = targets.iter().filter_map(|&t| Some((t, self.position(t)? + by))).collect();
        if to.is_empty() {
            return;
        }
        let solid: Vec<bool> = to.iter().map(|(t, _)| matches!(t, Target::Instance { index, .. } if self.piece_solid(*index))).collect();
        let (spawns, pieces, pickups) = (self.original_spawns(), self.original_pieces(), self.first_added_pickup());
        let facing = self.start.map_or(0.0, |s| s.facing);
        self.edit(key, |d| {
            let s = &mut d.scene;
            for ((target, pos), solid) in to.into_iter().zip(solid) {
                let whole = pos.to_array().map(|v| v.round() as i32);
                match target {
                    Target::Spawn(i) if i < spawns => s.spawn_mut(i).pos = Some(whole),
                    Target::Spawn(i) => s.creatures[i - spawns].pos = whole,
                    Target::Pickup(i) if i < pickups => s.pickup_mut(i).pos = Some(whole),
                    Target::Pickup(i) => s.new_pickups[i - pickups].pos = whole,
                    Target::Instance { index, .. } if index < pieces => {
                        let e = s.piece_mut(index);
                        e.pos = Some(pos.to_array());
                        e.solid = Some(solid);
                    }
                    Target::Instance { index, .. } => s.new_pieces[index - pieces].pos = pos.to_array(),
                    Target::Start => s.start = Some(Start { pos: pos.to_array(), facing }),
                }
            }
        });
    }

    /// Deletes `targets` as one edit, but for those that can't be.
    pub fn remove_all(&mut self, targets: &[Target]) {
        let mut gone: Vec<Target> = targets.iter().copied().filter(|&t| t != Target::Start && self.position(t).is_some()).collect();
        if gone.is_empty() {
            return;
        }
        // The last first: the added ones after a deleted one shift.
        gone.sort_by_key(|t| match *t {
            Target::Spawn(i) | Target::Pickup(i) | Target::Instance { index: i, .. } => std::cmp::Reverse(i),
            Target::Start => std::cmp::Reverse(0),
        });
        let (spawns, pieces, pickups) = (self.original_spawns(), self.original_pieces(), self.first_added_pickup());
        self.edit(None, |d| {
            let s = &mut d.scene;
            for target in gone {
                match target {
                    Target::Spawn(i) if i < spawns => s.spawn_mut(i).remove = true,
                    Target::Spawn(i) => drop(s.creatures.remove(i - spawns)),
                    Target::Pickup(i) if i < pickups => s.pickup_mut(i).remove = true,
                    Target::Pickup(i) => drop(s.new_pickups.remove(i - pickups)),
                    Target::Instance { index, .. } if index < pieces => s.piece_mut(index).remove = true,
                    Target::Instance { index, .. } => drop(s.new_pieces.remove(index - pieces)),
                    Target::Start => {}
                }
            }
        });
    }

    /// Copies of `targets` beside them, as one edit. Level pieces go against the originals' side,
    /// along the longer one: floors and walls carry on.
    pub fn duplicate_all(&mut self, targets: &[Target]) -> Vec<Target> {
        let from: Vec<(Target, Vec3)> = targets.iter().filter(|&&t| self.can_duplicate(t)).filter_map(|&t| Some((t, self.place_of(t)?))).collect();
        let pieces = from.iter().any(|(t, _)| matches!(t, Target::Instance { .. }));
        let points: Vec<Vec3> = match pieces {
            true => from.iter().flat_map(|(t, _)| self.outline(*t)).flatten().copied().collect(),
            false => from.iter().map(|(_, p)| *p).collect(),
        };
        let Some((lo, hi)) = points.iter().copied().map(|p| (p, p)).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))) else { return Vec::new() };
        let gap = if pieces { 0.0 } else { BESIDE as f32 };
        let size = hi - lo;
        let by = if size.x >= size.z { Vec3::X * (size.x + gap) } else { Vec3::Z * (size.z + gap) };
        let by = (by * 2.0).round() / 2.0;

        let (mut creatures, mut pickups, mut copies, mut made) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let scene = &self.doc.scene;
        for (target, pos) in from {
            let pos = pos + by;
            let whole = pos.to_array().map(|v| v.round() as i32);
            match target {
                Target::Spawn(i) => {
                    let s = &self.spawns[i];
                    let added = i.checked_sub(self.original_spawns()).map(|k| &scene.creatures[k]);
                    let like = match added {
                        Some(c) => c.like,
                        // Its own settings, unless it's another type now or one scripts look for.
                        None => Some(i).filter(|&i| self.source.spawns[i].creature == s.creature && scenefile::stands_alone(&self.source.spawns[i])),
                    };
                    made.push(Target::Spawn(self.spawns.len() + creatures.len()));
                    creatures.push(NewCreature { creature: self.creature_name(s.creature), pos: whole, facing: s.facing_degrees(), like, from: added.and_then(|c| c.from), size: Some(s.size).filter(|s| *s != 1.0) });
                }
                Target::Pickup(i) => {
                    made.push(Target::Pickup(self.pickups.len() + pickups.len()));
                    pickups.push(PickupPoint { pos: whole, id: self.pickups[i].id });
                }
                Target::Instance { index, .. } => {
                    let Some(at) = self.piece(index) else { continue };
                    let added = index.checked_sub(self.original_pieces()).map(|k| &scene.new_pieces[k]);
                    let copy = added.map_or(index, |n| n.copy);
                    // Solid until told otherwise, but for markings lying on something else.
                    let solid = added.map_or_else(|| self.source.layers[0].instances[copy].flags & DECAL == 0 || self.piece_collides(copy), |n| n.solid);
                    made.push(Target::Instance { layer: 0, index: self.original_pieces() + scene.new_pieces.len() + copies.len() });
                    copies.push(NewPiece { copy, pos: pos.to_array(), turn: at.turn, size: at.size, solid });
                }
                Target::Start => {}
            }
        }
        self.edit(None, |d| {
            d.scene.creatures.extend(creatures);
            d.scene.new_pickups.extend(pickups);
            d.scene.new_pieces.extend(copies);
        });
        made
    }

    /// The creatures and pickups whose middle `inside` accepts and `eye` sees; if there are none,
    /// the added pieces (so a box round creatures leaves the floor they stand on).
    pub fn seen(&self, eye: Vec3, inside: impl Fn(Vec3) -> bool) -> Vec<Target> {
        let first = self.original_pieces();
        let items = self.picks.items.iter().zip(&self.outlines);
        let mut found: Vec<Target> = items
            .filter(|(p, tris)| !tris.is_empty() && self.position(p.target).is_some() && !matches!(p.target, Target::Start) && !matches!(p.target, Target::Instance { index, .. } if index < first))
            .filter(|(p, tris)| {
                let (lo, hi) = tris.iter().flatten().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
                let middle = (lo + hi) / 2.0;
                let to = middle - eye;
                let near = to.length() - (hi - lo).length() / 2.0;
                inside(middle) && self.picks.pick_where(&Ray { origin: eye, dir: to.normalize_or_zero() }, |t| matches!(t, Target::Instance { .. }) && t != p.target).is_none_or(|h| h.t >= near)
            })
            .map(|(p, _)| p.target)
            .collect();
        if found.iter().any(|t| !matches!(t, Target::Instance { .. })) {
            found.retain(|t| !matches!(t, Target::Instance { .. }));
        }
        found
    }

    // ---- Adding ----

    /// (creatures, pickups, pieces) added so far. When undo changes it, indices of added things shift.
    pub fn added(&self) -> (usize, usize, usize) {
        (self.doc.scene.creatures.len(), self.doc.scene.new_pickups.len(), self.doc.scene.new_pieces.len())
    }

    fn add_creature(&mut self, c: NewCreature) -> Option<Target> {
        self.edit(None, |d| d.scene.creatures.push(c));
        Some(Target::Spawn(self.spawns.len() - 1))
    }

    fn add_pickup(&mut self, p: PickupPoint) -> Option<Target> {
        self.edit(None, |d| d.scene.new_pickups.push(p));
        Some(Target::Pickup(self.pickups.len() - 1))
    }

    /// Adds `new` where `ray` meets the level, as high above it as the level's own ones are.
    /// None if it meets nothing.
    pub fn add(&mut self, new: New, ray: &Ray) -> Option<Target> {
        let floor = self.picks.pick_where(ray, |t| matches!(t, Target::Instance { .. }))?.point;
        // One from another level stands as it does there.
        let offer = match new {
            New::Creature(id) => self.offers.iter().find(|o| o.id == id),
            New::Pickup(_) => None,
        };
        let from = offer.map(|o| o.from);
        let lender = from.zip(self.source.game.as_deref()).and_then(|(n, game)| EditorLevel::load(game, n, None).ok());
        let home = lender.as_ref().unwrap_or(self);
        let like: Vec<[i32; 3]> = match new {
            New::Creature(id) => home.source.spawns.iter().filter(|s| s.creature == id).map(|s| s.pos).collect(),
            New::Pickup(id) => self.pickups.iter().filter(|p| p.id == id && !p.removed && p.added.is_none()).map(|p| p.pos).collect(),
        };
        // The middle one: some hang over a drop, or have no floor drawn under them.
        let mut gaps: Vec<f32> = like.iter().filter_map(|p| home.floor_gap(Vec3::from(p.map(|v| v as f32)))).collect();
        gaps.sort_by(f32::total_cmp);
        let gap = gaps.get(gaps.len() / 2).copied();
        let gap = match new {
            New::Creature(_) => gap.filter(|g| *g < 1000.0).unwrap_or(0.0),
            // Clear of the floor, and where Buzz reaches it.
            New::Pickup(_) => gap.unwrap_or(120.0).clamp(80.0, 250.0),
        };
        let pos = [floor.x, floor.y - gap, floor.z].map(|v| v.round() as i32);
        match new {
            New::Creature(id) => {
                // Bystanders look at the camera. Fighters keep 0, free to turn: any other facing
                // is one they go back to.
                let fights = scenefile::template(&home.source.spawns, id).is_some_and(|t| ts2::creatures::Record::from_params(&home.source.spawns[t].params).flags & 0x100 != 0);
                let to = ray.origin - floor;
                let facing = if fights { 0.0 } else { to.x.atan2(to.z).to_degrees().rem_euclid(360.0).round() };
                self.add_creature(NewCreature { creature: self.creature_name(id), pos, facing, like: None, from, size: None })
            }
            New::Pickup(id) => self.add_pickup(PickupPoint { pos, id }),
        }
    }

    /// Can `target` be duplicated? The same things the palette offers.
    pub fn can_duplicate(&self, target: Target) -> bool {
        match target {
            Target::Spawn(i) => self.spawns.get(i).is_some_and(|s| self.creature_types.iter().any(|(id, _)| *id == s.creature) || self.offers.iter().any(|o| o.id == s.creature)),
            Target::Pickup(i) => self.pickups.get(i).is_some_and(|p| self.pickup_types.iter().any(|(_, kind)| *kind == p.kind)),
            Target::Instance { index, .. } => self.piece(index).is_some(),
            Target::Start => false,
        }
    }

    /// Where `target` is, for copying (which some that can't be moved allow).
    fn place_of(&self, target: Target) -> Option<Vec3> {
        match target {
            Target::Pickup(i) => self.pickups.get(i).map(|p| Vec3::from(p.pos.map(|v| v as f32))),
            t => self.position(t),
        }
    }

    pub fn reset_pickup(&mut self, i: usize) {
        self.edit(None, |d| d.scene.pickups.retain(|p| p.index != i));
    }

    /// Replaces texture `name` (every surface that uses it) with `img`.
    pub fn replace_texture(&mut self, name: &str, img: Image) {
        let img = Arc::new(img);
        self.edit(None, |d| {
            d.textures.insert(name.to_owned(), img);
        });
    }

    pub fn revert_texture(&mut self, name: &str) {
        self.edit(None, |d| {
            d.textures.remove(name);
        });
    }

    /// Is spawn `i` (or pickup `i`) changed by the edits?
    pub fn spawn_edited(&self, i: usize) -> bool {
        i >= self.original_spawns() || self.doc.scene.spawns.iter().any(|s| s.index == i)
    }

    pub fn pickup_edited(&self, i: usize) -> bool {
        self.added_pickup(i).is_some() || self.doc.scene.pickups.iter().any(|p| p.index == i)
    }

    /// Where a click puts the object `target`: on the level surface under `ray`, keeping the
    /// object's height above the floor it stands over now. None if the ray hits no level piece.
    pub fn drop_point(&self, target: Target, ray: &Ray) -> Option<[i32; 3]> {
        let hit = self.picks.pick_where(ray, |t| matches!(t, Target::Instance { .. }) && t != target)?;
        let now = match target {
            Target::Spawn(i) => self.spawns.get(i)?.pos,
            Target::Pickup(i) => self.pickups.get(i)?.pos,
            Target::Start => return Some((hit.point - Vec3::Y * 16.0).to_array().map(|v| v.round() as i32)),
            // Its base goes on the surface.
            Target::Instance { .. } => return Some(hit.point.to_array().map(|v| v.round() as i32)),
        };
        let gap = self.floor_gap(Vec3::from(now.map(|v| v as f32))).unwrap_or(0.0);
        let p = hit.point - Vec3::Y * gap;
        Some([p.x.round() as i32, p.y.round() as i32, p.z.round() as i32])
    }

    /// How far below `p` the nearest level surface is (+Y is down).
    fn floor_gap(&self, p: Vec3) -> Option<f32> {
        let ray = Ray { origin: p - Vec3::Y, dir: Vec3::Y };
        self.picks.pick_where(&ray, |t| matches!(t, Target::Instance { .. })).map(|h| (h.t - 1.0).max(0.0))
    }

    /// Saves the edits to `mod_dir` (which must carry the editor's mark): the scene file, and
    /// the replaced textures as PNGs. A scene file with no edits is removed, as are this level's
    /// PNGs that are no longer replacements.
    pub fn save(&mut self, mod_dir: &Path) -> Result<(), String> {
        if !is_editor_mod(mod_dir) {
            return Err(format!("{} wasn't made by the level editor; it only writes to its own mods", mod_dir.display()));
        }
        let scene_path = scenefile::scene_path(mod_dir, self.number);
        if self.doc.scene.is_empty() {
            if scene_path.exists() {
                std::fs::remove_file(&scene_path).map_err(|e| format!("{}: {e}", scene_path.display()))?;
            }
        } else {
            std::fs::create_dir_all(scene_path.parent().expect("scenes folder")).map_err(|e| e.to_string())?;
            std::fs::write(&scene_path, self.doc.scene.to_toml()).map_err(|e| format!("{}: {e}", scene_path.display()))?;
        }
        let tex_dir = scenefile::texture_dir(mod_dir, self.number);
        if let Ok(entries) = std::fs::read_dir(&tex_dir) {
            for p in entries.flatten().map(|e| e.path()) {
                let stem = p.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                let ours = p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")) && self.ngn.textures.iter().any(|t| t.name.eq_ignore_ascii_case(&stem));
                if ours && !self.doc.textures.keys().any(|n| n.eq_ignore_ascii_case(&stem)) {
                    std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
                }
            }
        }
        if !self.doc.textures.is_empty() {
            std::fs::create_dir_all(&tex_dir).map_err(|e| e.to_string())?;
        }
        for (name, img) in &self.doc.textures {
            let p = tex_dir.join(format!("{name}.png"));
            std::fs::write(&p, scenefile::encode_png_rgba(img)).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        self.saved = self.doc.clone();
        Ok(())
    }

    // ---- Inspecting ----

    /// The triangles to highlight for `target`.
    pub fn outline(&self, target: Target) -> &[[Vec3; 3]] {
        self.picks.items.iter().position(|p| p.target == target).map_or(&[], |i| &self.outlines[i])
    }

    pub fn texture_name(&self, i: usize) -> String {
        self.ngn.textures.get(i).map_or_else(|| format!("#{i}"), |t| t.name.clone())
    }

    pub fn creature_name(&self, id: u8) -> String {
        let offered = || self.offers.iter().find(|o| o.id == id).map(|o| o.name.clone());
        self.ngn.creatures.iter().find(|c| c.id == id as usize).map(|c| c.name.clone()).or_else(offered).unwrap_or_else(|| format!("creature {id}"))
    }

    /// The inspector's rows for `target`: (label, value). `texture` is the texture under the
    /// cursor, for a level piece.
    pub fn inspect(&self, target: Target, texture: Option<usize>) -> Vec<(String, String)> {
        let file = self.path.file_name().map_or_else(|| "level".into(), |f| f.to_string_lossy().into_owned());
        let stem = self.path.file_stem().map_or_else(|| "level".into(), |f| f.to_string_lossy().into_owned());
        let mut rows: Vec<(String, String)> = Vec::new();
        let mut row = |k: &str, v: String| rows.push((k.to_owned(), v));
        let xyz = |p: [i32; 3]| format!("{}, {}, {}", p[0], p[1], p[2]);
        match target {
            Target::Instance { layer, index } => {
                let Some(inst) = self.ngn.layers.get(layer).and_then(|l| l.instances.get(index)) else { return rows };
                match self.specials.get(&(layer, index)) {
                    Some(id) => row("Kind", format!("Special object {id}")),
                    None => row("Kind", "Level piece".into()),
                }
                match index.checked_sub(self.original_pieces()) {
                    None => row("Source", format!("{file}: layer {layer}, instance {index}")),
                    Some(k) => row("Source", format!("added (a copy of piece {})", self.doc.scene.new_pieces.get(k).map_or(0, |n| n.copy))),
                }
                let mesh = self.ngn.layers[layer].meshes.get(inst.mesh as usize);
                row("Mesh", format!("{} {}", inst.mesh, mesh.map_or("", |m| m.name.as_str())));
                row("Position", xyz(inst.pos.map(|v| v.round() as i32)));
                let deg = |r: u32| (r & 0xFFFF) as f32 * 360.0 / 65536.0;
                row("Rotation", format!("{:.1}°, {:.1}°, {:.1}°", deg(inst.rot[0]), deg(inst.rot[1]), deg(inst.rot[2])));
                row("Scale", format!("{:.3}, {:.3}, {:.3}", inst.scale[0], inst.scale[1], inst.scale[2]));
                row("Flags", format!("0x{:08X} (room {})", inst.flags, inst.flags & 0xFF));
                if let Some(t) = texture {
                    let name = self.texture_name(t);
                    let replaced = if self.doc.textures.contains_key(&name) { " (replaced)" } else { "" };
                    row("Texture here", format!("{name} (#{t}){replaced}"));
                }
                if let Some(m) = mesh {
                    row("Mesh textures", m.textures.join(", "));
                }
            }
            Target::Spawn(i) => {
                let Some(s) = self.spawns.get(i) else { return rows };
                row("Kind", "Creature spawn".into());
                if i < self.original_spawns() {
                    row("Source", format!("{stem}.raw: spawn {i}"));
                } else {
                    let k = i - self.original_spawns();
                    let home = self.doc.scene.creatures.get(k).and_then(|c| ts2::campaign::level(c.from?)).map_or(String::new(), |l| format!(", from {}", l.name));
                    row("Source", format!("added (creature {k}{home})"));
                }
                let name = self.ngn.creatures.iter().find(|c| c.id == s.creature as usize).map(|c| c.name.clone());
                row("Creature", match name {
                    Some(n) => format!("{n} (id {})", s.creature),
                    None => format!("id {} (no model in this level)", s.creature),
                });
                row("Position", xyz(s.pos));
                row("Facing", format!("{:.1}°", s.facing_degrees()));
                row("Parameters", s.params.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "));
            }
            Target::Pickup(i) => {
                let Some(p) = self.pickups.get(i) else { return rows };
                row("Kind", format!("Pickup: {}", p.kind));
                row("Source", match p.added {
                    Some(k) => format!("added (pickup {k})"),
                    None if p.from_list => format!("{stem}.dat: list 63, entry {i}"),
                    None => format!("added by the engine (pickup {i})"),
                });
                row("Id", format!("0x{:02X}", p.id));
                row("Position", xyz(p.pos));
            }
            Target::Start => {
                row("Kind", "Where Buzz starts".into());
                row("Source", if self.doc.scene.start.is_some() { "moved".into() } else { "toy2.exe".into() });
            }
        }
        rows
    }

    /// One line naming `target`, for lists and the status bar.
    pub fn name(&self, target: Target) -> String {
        match target {
            Target::Instance { layer, index } => match self.specials.get(&(layer, index)) {
                Some(id) => format!("Special {id} (instance {index})"),
                None => {
                    let mesh = self.ngn.layers.get(layer).and_then(|l| l.instances.get(index)).and_then(|i| self.ngn.layers[layer].meshes.get(i.mesh as usize));
                    format!("Level piece {index} ({})", mesh.map_or("?", |m| m.name.as_str()))
                }
            },
            Target::Spawn(i) => {
                let id = self.spawns.get(i).map_or(0, |s| s.creature);
                format!("Spawn {i}: {}", self.creature_name(id))
            }
            Target::Pickup(i) => format!("Pickup {i}: {}", self.pickups.get(i).map_or("?", |p| p.kind.as_str())),
            Target::Start => "Buzz's start".into(),
        }
    }

    /// Re-picks `hit`'s target after an edit; None if it's gone (removed).
    pub fn still_there(&self, hit: Hit) -> Option<Hit> {
        // A deleted piece keeps its place in the list.
        (!self.outline(hit.target).is_empty()).then_some(hit)
    }
}

/// Does `dir/mod.toml` carry the level editor's `[editor]` mark?
pub fn is_editor_mod(dir: &Path) -> bool {
    ts2::modding::load_mod(dir).is_ok_and(|m| m.manifest.editor.is_some())
}

/// Makes a new editor mod `name` in `mods_dir` and returns its folder. Its id is the name in
/// lower case, letters, digits and dashes.
pub fn create_editor_mod(mods_dir: &Path, name: &str) -> Result<PathBuf, String> {
    let id: String = name.trim().to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let id = id.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
    if id.is_empty() {
        return Err("give the mod a name with some letters or digits".into());
    }
    let dir = mods_dir.join(&id);
    if dir.exists() {
        return Err(format!("a mod folder named {id} already exists"));
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name = name.trim().replace('\\', "").replace('"', "'");
    let manifest = format!(
        "id = \"{id}\"\nname = \"{name}\"\nversion = \"1.0.0\"\ndescription = \"Made with the OpenToyStory2 level editor.\"\nengine = \"0.1\"\n\n# The level editor made this mod, and it only ever writes to mods marked like this.\n[editor]\nversion = 1\n"
    );
    std::fs::write(dir.join("mod.toml"), manifest).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// What every level of `game` offers (`guests::offers`), read once.
fn offers(game: &Path) -> Vec<Offer> {
    static READ: std::sync::Mutex<Option<(PathBuf, Vec<Offer>)>> = std::sync::Mutex::new(None);
    let Ok(mut read) = READ.lock() else { return Vec::new() };
    match &*read {
        Some((g, o)) if g == game => o.clone(),
        _ => {
            let o = ts2::guests::offers(game);
            *read = Some((game.to_owned(), o.clone()));
            o
        }
    }
}

/// The edits saved in `mod_dir` for level `number`.
fn load_doc(mod_dir: &Path, number: usize, ngn: &ngn::Ngn) -> Result<Doc, String> {
    let mut doc = Doc::default();
    let path = scenefile::scene_path(mod_dir, number);
    if let Ok(text) = std::fs::read_to_string(&path) {
        doc.scene = Scene::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let dirs = [mod_dir.to_path_buf()];
    for t in &ngn.textures {
        if let Some(p) = scenefile::texture_override(&dirs, number, &t.name) {
            let img = std::fs::read(&p).map_err(|e| e.to_string()).and_then(|b| scenefile::decode_png(&b)).map_err(|e| format!("{}: {e}", p.display()))?;
            doc.textures.insert(t.name.clone(), Arc::new(img));
        }
    }
    Ok(doc)
}

/// A piece's shape to pick and its triangles.
fn piece_shape(batches: &[Batch]) -> (Option<Shape>, Vec<[Vec3; 3]>) {
    let (mut tris, mut textures) = (Vec::new(), Vec::new());
    for b in batches {
        for t in b.vertices.chunks_exact(3) {
            tris.push([0, 1, 2].map(|k| Vec3::from(t[k].pos)));
            textures.push(b.texture);
        }
    }
    (Shape::mesh(tris.clone(), textures), tris)
}

fn box_tris(min: Vec3, max: Vec3) -> Vec<[Vec3; 3]> {
    let c = |i: usize| Vec3::new(if i & 1 == 0 { min.x } else { max.x }, if i & 2 == 0 { min.y } else { max.y }, if i & 4 == 0 { min.z } else { max.z });
    let faces = [[0, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]];
    faces.iter().flat_map(|f| [[c(f[0]), c(f[1]), c(f[2])], [c(f[0]), c(f[2]), c(f[3])]]).collect()
}

/// An octahedron of radius `r` round `c`.
fn diamond(c: Vec3, r: f32) -> Vec<[Vec3; 3]> {
    let axes = [Vec3::X, Vec3::Z, -Vec3::X, -Vec3::Z];
    let mut out = Vec::new();
    for k in 0..4 {
        let (a, b) = (c + axes[k] * r, c + axes[(k + 1) % 4] * r);
        out.push([c - Vec3::Y * r, a, b]);
        out.push([c + Vec3::Y * r, b, a]);
    }
    out
}

/// Untextured triangles in one colour (bytes: alpha, then RGB, as the shader reads them).
fn marker(out: &mut Vec<Batch>, tris: &[[Vec3; 3]], colour: [u8; 4]) {
    for t in tris {
        scene::push(out, None, Blend::Opaque, t.map(|p| GpuVertex { pos: p.to_array(), uv: [0.0; 2], color: colour }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_ngn() -> ngn::Ngn {
        ngn::Ngn { chunks: Vec::new(), specials: Vec::new(), textures: Vec::new(), creatures: Vec::new(), layers: Vec::new() }
    }

    fn spawn(creature: u8, pos: [i32; 3]) -> packets::Spawn {
        packets::Spawn { pos, creature, params: [0; 19], size: 1.0 }
    }

    fn level() -> EditorLevel {
        let points = vec![PickupPoint { pos: [500, 0, 2000], id: 1 }, PickupPoint { pos: [-500, 0, 2000], id: 2 }];
        EditorLevel::from_lists(4, empty_ngn(), vec![spawn(9, [0, 0, 1000]), spawn(9, [0, 0, 3000])], points, Vec::new(), Doc::default())
    }

    fn ray_z(x: f32, y: f32) -> Ray {
        Ray { origin: Vec3::new(x, y, 0.0), dir: Vec3::Z }
    }

    #[test]
    fn spawns_and_pickups_keep_their_source_index_and_can_be_picked() {
        let lvl = level();
        assert_eq!(lvl.picks.items.len(), 4);
        assert_eq!(lvl.picks.pick(&ray_z(0.0, -MARKER)).unwrap().target, Target::Spawn(0));
        assert_eq!(lvl.picks.pick(&ray_z(500.0, 0.0)).unwrap().target, Target::Pickup(0));
        let rows = lvl.inspect(Target::Spawn(1), None);
        assert!(rows.contains(&("Source".into(), "level.raw: spawn 1".into())), "{rows:?}");
        assert_eq!(lvl.inspect(Target::Pickup(1), None)[1].1, "level.dat: list 63, entry 1");
        assert_eq!(lvl.pickup_types.iter().map(|(id, _)| *id).collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn move_and_remove_update_picks_and_keep_indices() {
        let mut lvl = level();
        lvl.set_spawn_pos(0, [2000, 0, 1000], None);
        assert_eq!(lvl.picks.pick(&ray_z(0.0, -MARKER)).unwrap().target, Target::Spawn(1), "spawn 0 moved out of the way");
        assert_eq!(lvl.picks.pick(&ray_z(2000.0, -MARKER)).unwrap().target, Target::Spawn(0));
        lvl.remove_all(&[Target::Pickup(0)]);
        assert!(lvl.picks.pick(&ray_z(500.0, 0.0)).is_none(), "removed pickups can't be picked");
        assert!(lvl.pickups[0].removed && !lvl.pickups[1].removed, "indices don't shift");
        lvl.remove_all(&[Target::Spawn(1)]);
        assert!(lvl.spawns[1].removed());
        assert!(lvl.picks.get(Target::Spawn(1)).is_none());
        assert!(lvl.dirty());
    }

    #[test]
    fn undo_redo_and_drag_coalescing() {
        let mut lvl = level();
        for x in [10, 20, 30] {
            lvl.set_spawn_pos(0, [x, 0, 1000], Some("spawn 0 pos".into()));
        }
        lvl.end_edit();
        lvl.set_spawn_facing(0, 90.0, None);
        assert_eq!(lvl.spawns[0].params[2], 64);
        assert!(lvl.undo());
        assert_eq!((lvl.spawns[0].pos, lvl.spawns[0].params[2]), ([30, 0, 1000], 0), "facing undone, drag kept");
        assert!(lvl.undo());
        assert_eq!(lvl.spawns[0].pos, [0, 0, 1000], "the whole drag is one step");
        assert!(!lvl.undo());
        assert!(!lvl.dirty());
        assert!(lvl.redo() && lvl.redo());
        assert_eq!((lvl.spawns[0].pos, lvl.spawns[0].params[2]), ([30, 0, 1000], 64));
        lvl.reset_spawn(0);
        assert_eq!(lvl.spawns[0].pos, [0, 0, 1000]);
        assert!(!lvl.can_redo(), "a new edit clears redo");
    }

    #[test]
    fn pickup_retype_and_markers() {
        let mut lvl = level();
        lvl.set_pickup_id(1, 1);
        assert_eq!(lvl.pickups[1].id, 1);
        assert_eq!(lvl.doc.scene.pickups[0].id, Some(1));
        assert!(lvl.pickup_edited(1) && !lvl.pickup_edited(0));
    }

    /// A level with a floor at y 0 (a big triangle) and one ordinary enemy, RED (type 9).
    fn floored() -> EditorLevel {
        let mut lvl = level();
        lvl.source.spawns[0].params = [0, 0, 0, 4, 100, 0x80, 1, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 0, 0];
        lvl.ngn.creatures.push(ngn::Creature { id: 9, name: "RED".into(), nodes: Vec::new(), shared_textures: Vec::new(), shared_materials: Vec::new(), shared_vertices: Vec::new(), patches: Vec::new(), animations: Vec::new() });
        lvl.creature_types = vec![(9, "RED".into())];
        let tri = [Vec3::new(-1e5, 0.0, -1e5), Vec3::new(1e5, 0.0, -1e5), Vec3::new(0.0, 0.0, 1e5)];
        lvl.picks.items.insert(0, Pickable { target: Target::Instance { layer: 0, index: 0 }, shape: Shape::mesh(vec![tri], vec![None]).unwrap() });
        lvl.outlines.insert(0, vec![tri]);
        lvl.instance_count = 1;
        lvl.rebuild();
        lvl
    }

    fn down(x: f32, z: f32) -> Ray {
        Ray { origin: Vec3::new(x, -5000.0, z), dir: Vec3::Y }
    }

    #[test]
    fn added_things_edit_like_the_rest_and_undo() {
        let mut lvl = floored();
        assert_eq!(lvl.add(New::Creature(9), &Ray { origin: -100.0 * Vec3::Y, dir: -Vec3::Y }), None, "no floor there");
        let t = lvl.add(New::Creature(9), &down(700.0, 900.0)).unwrap();
        assert_eq!((t, lvl.spawns[2].pos), (Target::Spawn(2), [700, 0, 900]));
        assert_eq!(lvl.spawns[2].params[3], 4, "alive, like the level's own");
        lvl.set_spawn_facing(2, 90.0, None);
        lvl.set_spawn_pos(2, [1, 2, 3], None);
        let d = lvl.duplicate_all(&[t]).pop().unwrap();
        assert_eq!((d, lvl.spawns[3].pos, lvl.spawns[3].params[2]), (Target::Spawn(3), [1 + BESIDE, 2, 3], 64));
        lvl.remove_all(&[Target::Spawn(2)]);
        assert_eq!((lvl.spawns.len(), lvl.spawns[2].pos), (3, [1 + BESIDE, 2, 3]));
        while lvl.undo() {}
        assert_eq!(lvl.spawns.len(), 2);
        assert!(!lvl.dirty());

        let p = lvl.add(New::Pickup(1), &down(50.0, 60.0)).unwrap();
        assert_eq!((p, lvl.pickups[2].pos[0], lvl.pickups[2].added), (Target::Pickup(2), 50, Some(0)));
        lvl.set_pickup_id(2, 2);
        lvl.set_pickup_pos(2, [9, 9, 9], None);
        assert_eq!(lvl.duplicate_all(&[p]).pop(), Some(Target::Pickup(3)));
        assert_eq!((lvl.pickups[3].id, lvl.pickups[3].pos), (2, [9 + BESIDE, 9, 9]));
        lvl.remove_all(&[Target::Pickup(2)]);
        assert_eq!((lvl.pickups.len(), lvl.pickups[2].pos[0]), (3, 9 + BESIDE));
        let saved = Scene::parse(&lvl.doc.scene.to_toml()).unwrap();
        assert_eq!(saved, lvl.doc.scene);
        assert!(saved.pickups.is_empty(), "the level's own pickups untouched");
        while lvl.undo() {}
        assert_eq!(lvl.pickups.len(), 2);
    }

    #[test]
    fn several_things_move_copy_and_delete_as_one_edit() {
        let mut lvl = floored();
        let all = [Target::Spawn(0), Target::Spawn(1), Target::Pickup(0)];
        let before: Vec<Vec3> = all.iter().map(|t| lvl.position(*t).unwrap()).collect();
        let by = Vec3::new(40.0, -10.0, 7.0);
        lvl.move_all(&all, by, None);
        assert!(all.iter().zip(&before).all(|(t, b)| lvl.position(*t) == Some(*b + by)));
        let copies = lvl.duplicate_all(&all);
        assert_eq!(copies.len(), 3);
        let apart = lvl.position(copies[0]).unwrap() - lvl.position(all[0]).unwrap();
        assert!(copies.iter().zip(&all).all(|(c, t)| lvl.position(*c).unwrap() - lvl.position(*t).unwrap() == apart));
        // Copies among them: the others must not shift under it.
        let more = lvl.duplicate_all(&copies);
        let keep = lvl.position(more[0]);
        lvl.remove_all(&copies);
        assert_eq!((lvl.added(), lvl.position(copies[0])), ((2, 1, 0), keep));
        for _ in 0..4 {
            assert!(lvl.undo());
        }
        assert!(!lvl.can_undo() && lvl.doc.is_empty());
        assert!(all.iter().zip(&before).all(|(t, b)| lvl.position(*t) == Some(*b)));
    }

    #[test]
    fn more_creatures_than_the_original_game_had_room_for() {
        let mut lvl = floored();
        for n in 0..100 {
            assert_eq!(lvl.add(New::Creature(9), &down(0.0, 0.0)), Some(Target::Spawn(2 + n)));
        }
        assert_eq!(lvl.duplicate_all(&[Target::Spawn(101)]).pop(), Some(Target::Spawn(102)));
    }

    #[test]
    fn save_writes_only_to_editor_mods_and_loads_back() {
        let root = std::env::temp_dir().join(format!("ts2-editor-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("someone-else")).unwrap();
        std::fs::write(root.join("someone-else").join("mod.toml"), "id = \"someone-else\"\n").unwrap();
        let mut lvl = level();
        lvl.set_spawn_pos(1, [1, 2, 3], None);
        lvl.replace_texture("tex05", Image { width: 1, height: 1, rgba: vec![9, 8, 7, 255] });
        assert!(lvl.save(&root.join("someone-else")).is_err(), "not an editor mod");
        assert!(!root.join("someone-else").join("scenes").exists());

        let dir = create_editor_mod(&root, "My Level Tweaks!").unwrap();
        assert!(dir.ends_with("my-level-tweaks") && is_editor_mod(&dir));
        assert!(create_editor_mod(&root, "my level tweaks").is_err(), "exists");
        lvl.save(&dir).unwrap();
        assert!(!lvl.dirty());
        let text = std::fs::read_to_string(scenefile::scene_path(&dir, 4)).unwrap();
        let scene = Scene::parse(&text).unwrap();
        assert_eq!(scene, lvl.doc.scene);
        // The texture PNG is written (the level here has no texture named tex05, so loading
        // doesn't pick it up; the engine test covers lookup by name).
        assert!(scenefile::texture_dir(&dir, 4).join("tex05.png").exists());

        // Undoing everything and saving removes the scene file.
        while lvl.undo() {}
        lvl.save(&dir).unwrap();
        assert!(!scenefile::scene_path(&dir, 4).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn markers_are_closed_shapes() {
        for tris in [box_tris(Vec3::ZERO, Vec3::ONE), diamond(Vec3::ZERO, 1.0)] {
            let mut edges = HashMap::new();
            for t in &tris {
                for k in 0..3 {
                    let (a, b) = (t[k].to_array().map(f32::to_bits), t[(k + 1) % 3].to_array().map(f32::to_bits));
                    *edges.entry(if a < b { (a, b) } else { (b, a) }).or_insert(0) += 1;
                }
            }
            assert!(edges.values().all(|&n| n == 2));
        }
    }

    /// With the user's game: a creature from another level is added, copied, retyped, undone and
    /// saved like the rest.
    #[test]
    fn a_creature_from_another_level_is_edited_like_the_rest() {
        let Some(game) = std::env::var_os("TS2_GAME_DIR").map(PathBuf::from) else {
            eprintln!("skipped: TS2_GAME_DIR not set");
            return;
        };
        let mods = std::env::temp_dir().join(format!("opents2-guests-{}", std::process::id()));
        let dir = create_editor_mod(&mods, "guests").unwrap();
        let mut lvl = EditorLevel::load(&game, 1, Some(&dir)).unwrap();
        let textures = lvl.ngn.textures.len();
        let id = lvl.offers.iter().find(|o| o.name == "BUZZARD").unwrap().id;
        let cam = crate::ui::start_camera(&lvl);
        let ray = cam.ray(glam::Vec2::new(640.0, 500.0), glam::Vec2::new(1280.0, 720.0));
        let Some(Target::Spawn(i)) = lvl.add(New::Creature(id), &ray) else { panic!("not placed") };
        assert_eq!((lvl.spawns[i].creature, lvl.doc.scene.creatures[0].from), (id, Some(11)));
        assert!(lvl.ngn.textures.len() > textures && lvl.texture_version > 0);
        assert!(lvl.can_duplicate(Target::Spawn(i)));
        lvl.duplicate_all(&[Target::Spawn(i)]).pop().unwrap();
        assert_eq!(lvl.spawns[i + 1].params, lvl.spawns[i].params);
        lvl.set_spawn_type(i + 1, "ZURG1");
        assert_eq!(lvl.doc.scene.creatures[1].from, None);
        lvl.set_spawn_type(i + 1, "FATBLOKE");
        assert_eq!(lvl.doc.scene.creatures[1].from, Some(11));
        lvl.save(&dir).unwrap();
        let again = EditorLevel::load(&game, 1, Some(&dir)).unwrap();
        assert_eq!(again.spawns, lvl.spawns);
        while lvl.undo() {}
        assert_eq!(lvl.spawns.len(), i);
        while lvl.redo() {}
        assert_eq!(again.spawns, lvl.spawns);
        std::fs::remove_dir_all(&mods).unwrap();
    }

    /// With the user's game: pieces are copied, changed, deleted, undone, saved and reopened.
    #[test]
    fn level_pieces_are_edited() {
        let Some(game) = std::env::var_os("TS2_GAME_DIR").map(PathBuf::from) else {
            eprintln!("skipped: TS2_GAME_DIR not set");
            return;
        };
        let mods = std::env::temp_dir().join(format!("opents2-pieces-{}", std::process::id()));
        let dir = create_editor_mod(&mods, "pieces").unwrap();
        let mut lvl = EditorLevel::load(&game, 2, Some(&dir)).unwrap();
        // The floor under Buzz's start.
        let down = |lvl: &EditorLevel| lvl.picks.pick_where(&Ray { origin: Vec3::from(lvl.start.unwrap().pos) - Vec3::Y * 100.0, dir: Vec3::Y }, |t| matches!(t, Target::Instance { .. })).map(|h| h.target);
        let Some(Target::Instance { index: floor, .. }) = down(&lvl) else { panic!() };
        assert!(lvl.piece_collides(floor));
        let (picks, first) = (lvl.picks.items.len(), lvl.original_pieces());
        let (geometry, width) = (lvl.geometry.len(), |lvl: &EditorLevel, index| {
            let t = lvl.outline(Target::Instance { layer: 0, index });
            let x = || t.iter().flatten().map(|p| p.x);
            (x().fold(f32::MAX, f32::min), x().fold(f32::MIN, f32::max))
        });

        let copy = lvl.duplicate_all(&[Target::Instance { layer: 0, index: floor }]).pop().unwrap();
        assert_eq!(copy, Target::Instance { layer: 0, index: first });
        assert_eq!(lvl.picks.items.len(), picks + 1);
        assert!(lvl.piece_solid(first) && !lvl.outline(copy).is_empty());
        let (a, b) = (width(&lvl, floor), width(&lvl, first));
        let at = lvl.piece(first).unwrap();
        lvl.set_piece(first, Placing { size: [2.0, 1.0, 1.0], ..at }, true, None);
        let c = width(&lvl, first);
        assert!(((c.1 - c.0) - 2.0 * (b.1 - b.0)).abs() < 1.0 && ((b.1 - b.0) - (a.1 - a.0)).abs() < 1.0, "{a:?} {b:?} {c:?}");

        // The original: moved, put back (no edit left), deleted.
        let was = lvl.piece(floor).unwrap();
        lvl.set_piece(floor, Placing { pos: [was.pos[0], was.pos[1] + 500.0, was.pos[2]], ..was }, true, None);
        assert_eq!(lvl.doc.scene.pieces.len(), 1);
        lvl.set_piece(floor, was, true, None);
        assert!(lvl.doc.scene.pieces.is_empty());
        lvl.remove_all(&[Target::Instance { layer: 0, index: floor }]);
        assert!(lvl.outline(Target::Instance { layer: 0, index: floor }).is_empty() && down(&lvl) != Some(Target::Instance { layer: 0, index: floor }));

        lvl.save(&dir).unwrap();
        let again = EditorLevel::load(&game, 2, Some(&dir)).unwrap();
        assert_eq!((again.outlines.len(), again.piece(first)), (lvl.outlines.len(), lvl.piece(first)));
        assert_eq!(again.outlines, lvl.outlines);
        while lvl.undo() {}
        assert_eq!((lvl.picks.items.len(), lvl.geometry.len()), (picks, geometry));
        assert_eq!(down(&lvl), Some(Target::Instance { layer: 0, index: floor }));

        // A creature's size.
        lvl.set_spawn_size(0, 2.0, None);
        assert_eq!(lvl.spawns[0].size, 2.0);
        lvl.set_spawn_size(0, 1.0, None);
        assert!(lvl.doc.scene.is_empty());
        std::fs::remove_dir_all(&mods).unwrap();
    }
}
