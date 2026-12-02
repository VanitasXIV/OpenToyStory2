//! One level as the editor sees it: what can be picked, what is drawn, and what the inspector
//! says about each object. Built from the engine's own loaders, in game space (level units,
//! +Y down).
//!
//! Only the near set (`.ngn` layer 0) is shown and picked; the other layers are its
//! low-detail copies for the distance.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use glam::Vec3;
use ts2::formats::{exe, ngn, packets};
use ts2::scene::{self, Batch, Blend, GpuVertex};

use crate::pick::{PickSet, Pickable, Shape, Target};

/// A creature spawn from the level's `.raw` file.
#[derive(Debug, Clone)]
pub struct SpawnInfo {
    /// Index in the `.raw` spawn list (the order the engine fills creature slots).
    pub index: usize,
    /// `creatures.cfg` id.
    pub creature: u8,
    /// Level units.
    pub pos: [i32; 3],
    /// The 19 bytes after the id; not decoded yet.
    pub params: [u8; 19],
}

/// A pickup, from the engine's pickup list.
#[derive(Debug, Clone)]
pub struct PickupInfo {
    /// Index in the engine's list.
    pub index: usize,
    /// Below 0x30 a coin sprite, else a special-object id.
    pub id: u8,
    pub kind: String,
    /// Level units.
    pub pos: [i32; 3],
    /// True for the `.dat` list 63 entries (which come first, in file order); false for those
    /// the engine adds itself.
    pub from_list: bool,
}

pub struct EditorLevel {
    /// Campaign number (1–15).
    pub number: usize,
    pub path: PathBuf,
    pub ngn: ngn::Ngn,
    pub spawns: Vec<SpawnInfo>,
    pub pickups: Vec<PickupInfo>,
    /// Special-object id of each (layer, instance) that is one.
    pub specials: HashMap<(usize, usize), u16>,
    /// The player's start (level units) and facing (radians), from the user's `toy2.exe`.
    pub start: Option<(Vec3, f32)>,
    pub picks: PickSet,
    /// The triangles drawn for each pickable, parallel to `picks.items`: the highlight.
    pub outlines: Vec<Vec<[Vec3; 3]>>,
    /// Everything drawn: level pieces, creatures at their spawns, pickup markers.
    pub geometry: Vec<Batch>,
}

/// Half-size of the marker drawn for a pickup and a creature without a model (level units).
const MARKER: f32 = 48.0;

impl EditorLevel {
    /// Loads campaign level `number` from the game folder.
    pub fn load(game: &Path, number: usize) -> Result<EditorLevel, String> {
        let level = ts2::campaign::level(number).ok_or_else(|| format!("no level {number}"))?;
        let path = level.path(game);
        let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let ngn = ngn::parse(&bytes).map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
        let internal = exe::level_number(&path);
        let game_exe = std::fs::read(game.join("toy2.exe")).ok().and_then(|b| exe::Exe::parse(b).ok());

        let spawns: Vec<_> = std::fs::read(path.with_extension("raw"))
            .ok()
            .and_then(|b| packets::parse(&b).ok())
            .map(|pk| pk.iter().flat_map(packets::spawns).collect())
            .unwrap_or_default();
        let dat = std::fs::read(path.with_extension("dat")).ok();
        let listed = dat.as_deref().and_then(|d| ts2::formats::leveldat::parse(d).ok()).map_or(0, |l| ts2::formats::leveldat::pickup_points(&l).len());
        let pickups = match (internal, &dat) {
            (Some(lv), Some(d)) => ts2::pickups::Pickups::new(lv, d, game_exe.as_ref()).map(|p| p.items).unwrap_or_default(),
            _ => Vec::new(),
        };
        let pickups = pickups
            .iter()
            .enumerate()
            .map(|(index, p)| PickupInfo { index, id: p.id, kind: format!("{:?}", p.kind), pos: p.pos, from_list: index < listed })
            .collect();
        let start = game_exe
            .as_ref()
            .zip(internal)
            .and_then(|(e, lv)| e.player_start(lv).ok())
            .map(|s| (Vec3::from(s.pos), s.yaw_radians()));
        let mut lvl = EditorLevel::from_parts(number, ngn, &spawns, pickups, start);
        lvl.path = path;
        Ok(lvl)
    }

    /// Builds the level from data already loaded (the tests' way in).
    pub fn from_parts(number: usize, ngn: ngn::Ngn, spawns: &[packets::Spawn], pickups: Vec<PickupInfo>, start: Option<(Vec3, f32)>) -> EditorLevel {
        let specials = ngn.specials.iter().map(|s| ((s.layer, s.instance), s.id)).collect();
        let mut picks = PickSet::default();
        let mut outlines = Vec::new();
        let mut geometry = scene::level_batches_where(&ngn, |l, _, _| l == 0);

        for index in 0..ngn.layers.first().map_or(0, |l| l.instances.len()) {
            let (mut tris, mut textures) = (Vec::new(), Vec::new());
            for b in scene::instance_batches(&ngn, 0, index, [0; 3], 1.0) {
                for t in b.vertices.chunks_exact(3) {
                    tris.push([0, 1, 2].map(|k| Vec3::from(t[k].pos)));
                    textures.push(b.texture);
                }
            }
            if let Some(shape) = Shape::mesh(tris.clone(), textures) {
                picks.items.push(Pickable { target: Target::Instance { layer: 0, index }, shape });
                outlines.push(tris);
            }
        }

        let spawns: Vec<SpawnInfo> = spawns.iter().enumerate().map(|(index, s)| SpawnInfo { index, creature: s.creature, pos: s.pos, params: s.params }).collect();
        for s in &spawns {
            let origin = s.pos.map(|v| v as f32);
            let model = ngn.creatures.iter().find(|c| c.id == s.creature as usize);
            let batches = model.map(|c| scene::creature_batches(&ngn, c, origin, 0.0, None)).unwrap_or_default();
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
                    marker(&mut geometry, &tris, [0xFF, 0xD0, 0x40, 0x40]);
                    (Shape::Box { min, max }, tris)
                }
            };
            scene::merge(&mut geometry, batches);
            picks.items.push(Pickable { target: Target::Spawn(s.index), shape });
            outlines.push(tris);
        }

        for p in &pickups {
            let c = Vec3::from(p.pos.map(|v| v as f32));
            let tris = diamond(c, MARKER);
            let colour = if p.kind == "Coin" { [0xFF, 0xE0, 0xC0, 0x20] } else { [0xFF, 0x30, 0xC0, 0xE0] };
            marker(&mut geometry, &tris, colour);
            picks.items.push(Pickable { target: Target::Pickup(p.index), shape: Shape::Sphere { centre: c, radius: MARKER * 1.4 } });
            outlines.push(tris);
        }

        EditorLevel { number, path: PathBuf::new(), ngn, spawns, pickups, specials, start, picks, outlines, geometry }
    }

    /// The triangles to highlight for `target`.
    pub fn outline(&self, target: Target) -> &[[Vec3; 3]] {
        self.picks.items.iter().position(|p| p.target == target).map_or(&[], |i| &self.outlines[i])
    }

    fn texture_name(&self, i: usize) -> String {
        self.ngn.textures.get(i).map_or_else(|| format!("#{i}"), |t| t.name.clone())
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
                row("Source", format!("{file}: layer {layer}, instance {index}"));
                let mesh = self.ngn.layers[layer].meshes.get(inst.mesh as usize);
                row("Mesh", format!("{} {}", inst.mesh, mesh.map_or("", |m| m.name.as_str())));
                row("Position", xyz(inst.pos.map(|v| v.round() as i32)));
                let deg = |r: u32| (r & 0xFFFF) as f32 * 360.0 / 65536.0;
                row("Rotation", format!("{:.1}°, {:.1}°, {:.1}°", deg(inst.rot[0]), deg(inst.rot[1]), deg(inst.rot[2])));
                row("Scale", format!("{:.3}, {:.3}, {:.3}", inst.scale[0], inst.scale[1], inst.scale[2]));
                row("Flags", format!("0x{:08X} (room {})", inst.flags, inst.flags & 0xFF));
                if let Some(t) = texture {
                    row("Texture here", format!("{} (#{t})", self.texture_name(t)));
                }
                if let Some(m) = mesh {
                    row("Mesh textures", m.textures.join(", "));
                }
            }
            Target::Spawn(i) => {
                let Some(s) = self.spawns.get(i) else { return rows };
                row("Kind", "Creature spawn".into());
                row("Source", format!("{stem}.raw: spawn {i}"));
                let name = self.ngn.creatures.iter().find(|c| c.id == s.creature as usize).map(|c| c.name.clone());
                row("Creature", match name {
                    Some(n) => format!("{n} (id {})", s.creature),
                    None => format!("id {} (no model in this level)", s.creature),
                });
                row("Position", xyz(s.pos));
                row("Parameters", s.params.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "));
            }
            Target::Pickup(i) => {
                let Some(p) = self.pickups.get(i) else { return rows };
                row("Kind", format!("Pickup: {}", p.kind));
                row("Source", if p.from_list { format!("{stem}.dat: list 63, entry {i}") } else { format!("added by the engine (pickup {i})") });
                row("Id", format!("0x{:02X}", p.id));
                row("Position", xyz(p.pos));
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
                let name = self.ngn.creatures.iter().find(|c| c.id == id as usize).map_or_else(|| format!("creature {id}"), |c| c.name.clone());
                format!("Spawn {i}: {name}")
            }
            Target::Pickup(i) => format!("Pickup {i}: {}", self.pickups.get(i).map_or("?", |p| p.kind.as_str())),
        }
    }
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

    fn spawn(creature: u8, pos: [i32; 3]) -> packets::Spawn {
        packets::Spawn { pos, creature, params: [0; 19] }
    }

    fn pickup(index: usize, pos: [i32; 3]) -> PickupInfo {
        PickupInfo { index, id: 1, kind: "Coin".into(), pos, from_list: true }
    }

    #[test]
    fn spawns_and_pickups_keep_their_source_index_and_can_be_picked() {
        let ngn = ngn::Ngn { chunks: Vec::new(), specials: Vec::new(), textures: Vec::new(), creatures: Vec::new(), layers: Vec::new() };
        let lvl = EditorLevel::from_parts(1, ngn, &[spawn(9, [0, 0, 1000]), spawn(9, [0, 0, 3000])], vec![pickup(0, [500, 0, 2000])], None);
        assert_eq!(lvl.picks.items.len(), 3);
        assert_eq!(lvl.outlines.len(), 3);
        let ray = crate::pick::Ray { origin: Vec3::new(0.0, -MARKER, 0.0), dir: Vec3::Z };
        assert_eq!(lvl.picks.pick(&ray).unwrap().target, Target::Spawn(0));
        let ray = crate::pick::Ray { origin: Vec3::new(500.0, 0.0, 0.0), dir: Vec3::Z };
        assert_eq!(lvl.picks.pick(&ray).unwrap().target, Target::Pickup(0));
        assert!(!lvl.outline(Target::Spawn(1)).is_empty());
        let rows = lvl.inspect(Target::Spawn(1), None);
        assert!(rows.contains(&("Source".into(), "level.raw: spawn 1".into())), "{rows:?}");
        assert!(rows.contains(&("Creature".into(), "id 9 (no model in this level)".into())), "{rows:?}");
        assert_eq!(lvl.inspect(Target::Pickup(0), None)[1].1, "level.dat: list 63, entry 0");
    }

    #[test]
    fn markers_are_closed_shapes() {
        // Every edge of a closed triangle mesh is shared by exactly two triangles.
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
}
