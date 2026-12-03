//! Deviation (mod): level pieces that scene files add or change (`scenefile`).
//!
//! A piece is a mesh placed in the level's detailed set (`.ngn` layer 0). Collision is separate
//! data (`formats::terrain`) that doesn't follow the pieces, so a piece put somewhere new
//! collides by its own triangles, added to the original collision; what the original data has
//! where a piece used to be stays.

use std::collections::{BTreeMap, HashSet};

use glam::{Mat3, Vec3};

use crate::formats::ngn::{Instance, Layer, Mesh, Ngn};
use crate::formats::terrain::Terrain;
use crate::scenefile::{PieceEdit, Scene};

/// The sizes a piece can have, against the original.
pub const SIZES: std::ops::RangeInclusive<f32> = 0.05..=20.0;
/// How far apart two pieces' bounds can be for the low-detail one to stand for the other.
const TWIN: f32 = 60.0;
/// Instances with this mesh aren't drawn.
const NO_MESH: u32 = u32::MAX;

/// Where a piece stands: the middle of its base (level units), degrees about the vertical, and
/// its size along the level's x, y and z before turning.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placing {
    pub pos: [f32; 3],
    pub turn: f32,
    pub size: [f32; 3],
}

/// A triangle to collide with, from either side (a copied ceiling is a platform).
pub type Solid = [Vec3; 3];

/// A mesh's original turn and scale (columns).
fn matrix(inst: &Instance) -> Mat3 {
    let m = crate::scene::instance_matrix(inst);
    Mat3::from_cols_array_2d(&[0, 1, 2].map(|i| [m[i][0], m[i][1], m[i][2]]))
}

/// The bounds of `mesh` as drawn, through `m`.
fn bounds(mesh: &Mesh, m: Mat3) -> Option<(Vec3, Vec3)> {
    mesh.groups
        .iter()
        .flat_map(|g| g.triangles().into_iter().flatten().map(move |i| m * Vec3::from(mesh.position(g, i))))
        .fold(None, |b, p| Some(b.map_or((p, p), |(lo, hi): (Vec3, Vec3)| (lo.min(p), hi.max(p)))))
}

/// The middle of the bottom (+Y is down).
fn base((lo, hi): (Vec3, Vec3)) -> Vec3 {
    Vec3::new((lo.x + hi.x) / 2.0, hi.y, (lo.z + hi.z) / 2.0)
}

/// Half units: what the level's own coordinates come to, and exact in a file.
fn round(v: Vec3) -> [f32; 3] {
    v.to_array().map(|v| (v * 2.0).round() / 2.0)
}

fn original(layers: &[Layer], index: usize) -> Option<(&Instance, &Mesh)> {
    let layer = layers.first()?;
    let inst = layer.instances.get(index)?;
    Some((inst, layer.meshes.get(inst.mesh as usize)?))
}

/// Where original piece `index` stands, in the level's own `layers`. None for one that isn't
/// drawn.
pub fn placing(layers: &[Layer], index: usize) -> Option<Placing> {
    let (inst, mesh) = original(layers, index)?;
    let at = Vec3::from(inst.pos) + base(bounds(mesh, matrix(inst))?);
    Some(Placing { pos: round(at), turn: 0.0, size: [1.0; 3] })
}

/// Piece `inst` of `mesh` as `at` places it: a mesh of its own, around the middle of its base.
fn shaped(inst: &Instance, mesh: &Mesh, at: &Placing) -> Option<Mesh> {
    let size = Vec3::from(at.size.map(|s| s.clamp(*SIZES.start(), *SIZES.end())));
    let m = Mat3::from_diagonal(size) * matrix(inst);
    let base = base(bounds(mesh, m)?);
    let turn = Mat3::from_rotation_y(at.turn.to_radians());
    let mut out = mesh.clone();
    // The corners of camera-facing sprites are offsets in the sprite's plane, not points.
    let corners: HashSet<u16> = mesh.groups.iter().filter(|g| g.sprite_pivot().is_some()).flat_map(|g| g.indices[1..].iter().copied()).collect();
    for (i, v) in out.vertices.iter_mut().enumerate() {
        let p = Vec3::from(v.pos);
        v.pos = if corners.contains(&(i as u16)) { p * size } else { turn * (m * p - base) }.to_array();
    }
    Some(out)
}

/// Its triangles at `pos` as collision; not its camera-facing sprites.
fn solids(mesh: &Mesh, pos: Vec3, out: &mut Vec<Solid>) {
    for g in mesh.groups.iter().filter(|g| g.sprite_pivot().is_none()) {
        out.extend(g.triangles().into_iter().map(|t| t.map(|i| pos + Vec3::from(mesh.vertices[i as usize].pos))));
    }
}

/// Puts `mesh` into the detailed and the low-detail set, as instance `index` of the first or a
/// new one. Room 0 is always drawn.
fn put(ngn: &mut Ngn, index: Option<usize>, mesh: Mesh, pos: [f32; 3], flags: u32) {
    let inst = |mesh: usize| Instance { pos, rot: [0; 3], scale: [1.0; 3], mesh: mesh as u32, flags: flags & !0xFF };
    if let Some(far) = ngn.layers.get_mut(1) {
        far.meshes.push(mesh.clone());
        far.instances.push(inst(far.meshes.len() - 1));
    }
    let near = &mut ngn.layers[0];
    near.meshes.push(mesh);
    let new = inst(near.meshes.len() - 1);
    match index {
        Some(i) => near.instances[i] = new,
        None => near.instances.push(new),
    }
}

/// Hides original piece `index`, and the low-detail pieces that stand for it far away.
fn hide(ngn: &mut Ngn, index: usize) {
    let world = |ngn: &Ngn, layer: usize, i: usize| {
        let inst = &ngn.layers[layer].instances[i];
        let (lo, hi) = bounds(ngn.layers[layer].meshes.get(inst.mesh as usize)?, matrix(inst))?;
        Some((lo + Vec3::from(inst.pos), hi + Vec3::from(inst.pos)))
    };
    if let Some((lo, hi)) = world(ngn, 0, index) {
        for i in 0..ngn.layers.get(1).map_or(0, |l| l.instances.len()) {
            let close = |(l, h): (Vec3, Vec3)| (l - lo).abs().max_element() < TWIN && (h - hi).abs().max_element() < TWIN;
            if ngn.specials.iter().all(|s| (s.layer, s.instance) != (1, i)) && world(ngn, 1, i).is_some_and(close) {
                ngn.layers[1].instances[i].mesh = NO_MESH;
            }
        }
    }
    ngn.layers[0].instances[index].mesh = NO_MESH;
}

/// Applies the scenes' pieces to the level and returns what they add to its collision, with
/// warnings. For an original piece changed by several mods, the last one's word on each thing
/// wins. Added pieces go at the end of the detailed set's instances, in order.
pub fn apply(ngn: &mut Ngn, scenes: &[Scene]) -> (Vec<Solid>, Vec<String>) {
    let (mut out, mut warnings) = (Vec::new(), Vec::new());
    let mut edits: BTreeMap<usize, PieceEdit> = BTreeMap::new();
    for e in scenes.iter().flat_map(|s| &s.pieces) {
        edits.entry(e.index).or_insert_with(|| PieceEdit { index: e.index, ..Default::default() }).merge(e.clone());
    }
    // Copies are of the original piece, whatever is done to it.
    let mut added = Vec::new();
    for n in scenes.iter().flat_map(|s| &s.new_pieces) {
        let at = Placing { pos: n.pos, turn: n.turn, size: n.size };
        match original(&ngn.layers, n.copy).and_then(|(inst, mesh)| Some((shaped(inst, mesh, &at)?, inst.flags))) {
            Some((mesh, flags)) => added.push((Some(mesh), n, flags)),
            None => {
                warnings.push(format!("added piece: no piece {} to copy", n.copy));
                // Keeps the added ones' numbers.
                added.push((None, n, 0));
            }
        }
    }
    let mut changed = Vec::new();
    for e in edits.values().filter(|e| !e.is_empty()) {
        let special = ngn.specials.iter().any(|s| (s.layer, s.instance) == (0, e.index));
        let Some(at) = placing(&ngn.layers, e.index).filter(|_| !special) else {
            warnings.push(format!("piece {} can't be changed", e.index));
            continue;
        };
        let at = e.placing(at);
        changed.push((e, at, original(&ngn.layers, e.index).and_then(|(inst, mesh)| Some((shaped(inst, mesh, &at)?, inst.flags)))));
    }
    for (e, ..) in &changed {
        hide(ngn, e.index);
    }
    for (e, at, made) in changed {
        if let Some((mesh, flags)) = made.filter(|_| !e.remove) {
            if e.solid == Some(true) {
                solids(&mesh, at.pos.into(), &mut out);
            }
            put(ngn, Some(e.index), mesh, at.pos, flags);
        }
    }
    for (mesh, n, flags) in added {
        match mesh {
            Some(mesh) => {
                if n.solid {
                    solids(&mesh, n.pos.into(), &mut out);
                }
                put(ngn, None, mesh, n.pos, flags);
            }
            None => ngn.layers.iter_mut().take(1).for_each(|l| l.instances.push(Instance { pos: n.pos, rot: [0; 3], scale: [1.0; 3], mesh: NO_MESH, flags: 1 })),
        }
    }
    (out, warnings)
}

/// Does the original collision follow these triangles (a piece's)? True if a fair part of their
/// area has a collision surface alongside.
pub fn has_collision(terrain: &Terrain, tris: &[[Vec3; 3]]) -> bool {
    let Some(lo) = tris.iter().flatten().copied().reduce(Vec3::min) else { return false };
    let hi = tris.iter().flatten().copied().fold(lo, Vec3::max);
    // Furniture's collision can stand this far off it.
    let reach = 130.0;
    let near: Vec<[Vec3; 3]> = terrain
        .static_triangles()
        .into_iter()
        .map(|t| t.map(Vec3::from))
        .filter(|t| t[0].min(t[1]).min(t[2]).cmple(hi + reach).all() && t[0].max(t[1]).max(t[2]).cmpge(lo - reach).all())
        .collect();
    let (mut area, mut covered) = (0.0, 0.0);
    for t in tris {
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        let a = n.length();
        let n = n.normalize_or_zero();
        let p = (t[0] + t[1] + t[2]) / 3.0;
        area += a;
        let beside = |c: &[Vec3; 3]| {
            let cn = (c[1] - c[0]).cross(c[2] - c[0]).normalize_or_zero();
            let d = cn.dot(p - c[0]);
            let q = p - cn * d;
            let side = |a: Vec3, b: Vec3| (b - a).cross(q - a).dot(cn) >= 0.0;
            cn.dot(n).abs() > 0.94 && d.abs() < reach && side(c[0], c[1]) && side(c[1], c[2]) && side(c[2], c[0])
        };
        if near.iter().any(beside) {
            covered += a;
        }
    }
    covered > area * 0.15
}
