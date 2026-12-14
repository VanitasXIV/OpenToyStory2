//! Gameplay core: Buzz's controller, ported from the original's per-tick routines, plus
//! collision against the level's render geometry (the original collision data is not decoded
//! yet). Game space throughout: level units, +Y down, +Z forward.
//!
//! The controller runs at the original's 60 ticks per second in the original's integer units:
//! velocities in object units per tick (level units × 32) and 12-bit angles (4096 = 360°).
//! One tick follows `BuzzControl` (0x436220): movement profile → stomp (0x434D20) →
//! airborne/jump (0x4340D0) → turn (0x4346C0) → accelerate (0x4343D0) → move and collide →
//! coyote counter and fall timer; then the animation state choice (0x4011D0) and the
//! frame-list step (0x401000). See `docs/re/functions.md`.

use crate::buzz::{state, BuzzAnimator};
use crate::formats::leveldat::Pole;
use crate::scene::Batch;
use glam::Vec3;
use std::collections::HashMap;

pub const PLAYER_HEIGHT: f32 = 460.0;
/// Buzz collides as one sphere: radius 4000 object units (collider slot field +0x2C, set by
/// 0x489C30), its bottom 0xC0 above his feet (0x484380 lifts the centre by 0xC0 + radius).
const BODY_RADIUS: f32 = 4000.0 / 32.0;
const BODY_LIFT: f32 = 0xC0 as f32 / 32.0;
/// Resolver passes per tick (0x484380 runs 3, or 4 when few polygons are near).
const PASSES: usize = 4;
/// Distance kept from a surface after a hit.
const SKIN: f32 = 0.5;
/// Walls push Buzz out by 3 level units (normal × 3 / 512 in 2.14 units) and cost 1/16 of his
/// horizontal speed (0x482A00, one tick per frame).
const WALL_PUSH: f32 = 3.0;
/// While on the ground, follow it down slopes and steps by up to this much per tick.
const STICK_DOWN: f32 = 64.0;
/// How far above the body's bottom a floor still counts as one it was standing on.
const FLOOR_PROBE_UP: f32 = 16.0;
/// How far a mover's floor can have come up past Buzz's feet in a tick and still pick him up
/// (level units).
const MOVER_PICKUP: f32 = 64.0;
/// How far (level units) Buzz's carried start may be from where he ends a tick for a mover's
/// floor to be checked against it: further means a script moved him (a teleport).
const MOVER_REACH: f32 = 1500.0;
/// Teeter (0x4011D0): a drop counts when the floor is more than 0x1000 object units below; the
/// probes are 0x1000 object units ahead and behind (sine table >> 2).
const TEETER_DROP: f32 = 128.0;
const TEETER_PROBE: f32 = 128.0;
/// Game logic ticks per second (0x490860).
pub const TICKS: f32 = 60.0;
/// Most ticks run for one rendered frame, so a stall doesn't fast-forward the game.
const MAX_TICKS_PER_UPDATE: f32 = 8.0;

// Default movement profile built by 0x436220 (object units per tick; 1 tick per call).
const SIDE_DECEL: i32 = 0x80;
const FRICTION: i32 = 0x30;
const AIR_FRICTION: i32 = 0x10;
const ACCEL: i32 = 0x28;
const JUMP_VY: i32 = -0x600;
/// Deviation (mod): the bounce gait's low hop, -0x600 × 0.577 (a third of the height).
pub const HOP_VY: i32 = -0x377;
const MAX_SPEED: i32 = 0x380;
const MAX_FORWARD: i32 = 0x400;
const TURN_CAP: i32 = 0x300;

/// Deviation (mod): riding a skateboard (`[skate]`). Speeds in object units a tick, angles
/// 12-bit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Skate {
    /// Top speed from pushing.
    pub top: i32,
    /// Speed gained a tick while a push's foot is on the ground.
    pub push_accel: i32,
    /// Speed lost a tick rolling.
    pub roll: i32,
    /// Most the board turns a tick on the ground (half that in the air).
    pub turn: i32,
    /// Ticks in one push off; the foot is down in its middle half.
    pub push_ticks: i32,
}
/// Sharp reversals (≥ 0x5DD, about 132°) snap round instead of turning.
const SNAP_TURN: i32 = 0x5DD;
const SKID_TICKS: i32 = 0x1A;
/// The super spin's length, and the charge value where its spinning part ends (0x434EB0).
const SUPER_SPIN: i32 = 300;
const SUPER_SPIN_END: i32 = -0x77;
const SKID_FRICTION: i32 = 4;
const SKID_SIDE_DECEL: i32 = 0x10;

// Airborne routine 0x4340D0 with its normal divisor k = 2.
const K: i32 = 2;
const GRAVITY: i32 = 0x100 / (K * K);
const TERMINAL_FALL: i32 = 0x800;
const DOUBLE_JUMP_MAX_RISE: i32 = -0x400;
/// Deviation: the token exit's climb, object units a tick (`Player::fly_off`).
const FLY_OFF_SPEED: i32 = 0x400;
const DOUBLE_JUMP_APEX: i32 = 0x6A80;
const COYOTE_TICKS: i32 = 6;

// Fall timer 0x53C838.
const FALL_PANIC_AFTER: i32 = 0x3C;
const FALL_PANIC: i32 = 0x50;
const FALL_RECOVERY: i32 = -0x46;

// Stomp timer 0x53C64C.
const STOMP_HANG: i32 = 0xE;
const STOMP_RECOVERY: i32 = -0x28;

/// The original's sine table (0x4FE788 holds round(16384 · sin)), as used: shifted down to 4.12.
/// The sine table at full scale (0x4FE788: round(16384 · sin)).
fn sin14(a: i32) -> i32 {
    ((a & 0xFFF) as f64 / 4096.0 * std::f64::consts::TAU).sin().mul_add(16384.0, 0.0).round() as i32
}

fn sin12(a: i32) -> i32 {
    let t = (a & 0xFFF) as f64 * std::f64::consts::TAU / 4096.0;
    ((16384.0 * t.sin()).round() as i32) >> 2
}

fn cos12(a: i32) -> i32 {
    sin12(a + 0x400)
}

/// A frame's length snapped to the tick rate: within 12% of a whole number of ticks (or of
/// half a tick, as on a 120 Hz display) it counts as exactly that. Vsync jitter otherwise
/// leaves some frames a hair short of a tick and the next a hair over, so they run 0 and 2
/// ticks, and anything moving steadily (a scene's camera, a mover) visibly stutters.
pub fn snap_frame_time(dt: f32) -> f32 {
    let t = dt * TICKS;
    let step = if t < 0.75 { 0.5 } else { 1.0 };
    let n = (t / step).round() * step;
    if n > 0.0 && (t - n).abs() < 0.12 * n {
        n / TICKS
    } else {
        dt
    }
}

/// Object units → level units.
fn obj(v: i32) -> f32 {
    v as f32 / 32.0
}

/// Above the first jump's start (h object units higher), 0x4340D0 launches at the speed that
/// peaks 0x6A80 above that start: v = sqrt(2 · g · (0x6A80 − h)), truncated and clamped to
/// [0x22A, 0x74C]. A negative radicand gives the x87 "indefinite" integer, which the clamp turns
/// into the maximum 0x74C.
fn double_jump_speed_high(h_obj: i32) -> i32 {
    let r = 2 * GRAVITY * (DOUBLE_JUMP_APEX - h_obj);
    if r < 0 { 0x74C } else { ((r as f64).sqrt() as i32).clamp(0x22A, 0x74C) }
}

const CELL: f32 = 512.0;
/// Floor-like contacts: normal y below this (+Y is down, so floors point to −Y). The resolver
/// treats normals with y < −0x2000 (of 0x4000) as floors: slopes up to 60°.
const FLOOR_NY: f32 = -0.5;

#[derive(Debug, Clone, Copy)]
struct Tri {
    a: Vec3,
    b: Vec3,
    c: Vec3,
    /// Unit normal on the solid side's face.
    n: Vec3,
    /// Render-geometry fallback: winding unknown, so collide from both sides.
    two_sided: bool,
    /// Terrain object it belongs to (`NO_OBJECT` for render-geometry worlds).
    obj: u16,
}

const NO_OBJECT: u16 = u16::MAX;

/// What the world keeps of a terrain object.
#[derive(Debug, Clone)]
struct ObjectInfo {
    flags: u16,
    /// Mover link id (record +0x1A); scripts address movers by link − 1.
    link: i16,
    /// Collides (the gatherer's type check: 0x4878A0 sets type 8, 0x4878D0 type 0). Cells so
    /// scripts can switch and move movers during a tick, while Buzz's collision reads them.
    enabled: std::cell::Cell<bool>,
    /// Moved since load (0x488510), level units.
    offset: std::cell::Cell<Vec3>,
    /// Turned about its position (mover table +0x2C, 12-bit angles about X, Y, Z; 0x488AA0).
    turn: std::cell::Cell<[i32; 3]>,
    /// How far it moved this tick (its velocity, mover table +0x34), level units: what
    /// carries Buzz standing on it.
    moved: std::cell::Cell<Vec3>,
    /// Where it was (offset, turn) before its first move or turn this tick.
    before: std::cell::Cell<Option<(Vec3, [i32; 3])>>,
}

impl ObjectInfo {
    /// Remembers where it is before its first change this tick.
    fn mark(&self) {
        if self.before.get().is_none() {
            self.before.set(Some((self.offset.get(), self.turn.get())));
        }
    }
}

/// A mover that moved or turned this tick: its object and where it was before.
#[derive(Debug, Clone, Copy)]
pub struct Motion {
    obj: usize,
    offset: Vec3,
    turn: [i32; 3],
}

impl Motion {
    /// Its mover id (link − 1).
    fn id(&self, world: &World) -> i32 {
        world.objects.get(self.obj).map_or(-1, |o| o.link as i32 - 1)
    }
}

/// The rotation of 12-bit angles about Z, then Y, then X (the order `scene` draws specials
/// with), as a row-vector matrix: p' = p · m.
fn turn_matrix(a: [i32; 3]) -> [[f32; 3]; 3] {
    let r = |v: i32| v as f32 / 4096.0 * std::f32::consts::TAU;
    let ((sx, cx), (sy, cy), (sz, cz)) = (r(a[0]).sin_cos(), r(a[1]).sin_cos(), r(a[2]).sin_cos());
    let rx = [[1.0, 0.0, 0.0], [0.0, cx, sx], [0.0, -sx, cx]];
    let ry = [[cy, 0.0, -sy], [0.0, 1.0, 0.0], [sy, 0.0, cy]];
    let rz = [[cz, sz, 0.0], [-sz, cz, 0.0], [0.0, 0.0, 1.0]];
    let mul = |a: [[f32; 3]; 3], b: [[f32; 3]; 3]| std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()));
    mul(mul(rz, ry), rx)
}

/// `always`'s triangles object by object (see `World::always_runs`). The radius has a margin
/// for rounding once the object is turned.
fn always_runs(always: &[Tri]) -> Vec<(u16, std::ops::Range<usize>, Vec3, f32)> {
    let mut runs = Vec::new();
    let mut start = 0;
    while start < always.len() {
        let obj = always[start].obj;
        let end = start + always[start..].iter().take_while(|t| t.obj == obj).count();
        let pts = always[start..end].iter().flat_map(|t| [t.a, t.b, t.c]);
        let (lo, hi) = pts.clone().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(l, h), v| (l.min(v), h.max(v)));
        let centre = (lo + hi) / 2.0;
        let radius = pts.map(|v| v.distance(centre)).fold(0.0, f32::max);
        runs.push((obj, start..end, centre, radius * 1.001 + 1.0));
        start = end;
    }
    runs
}

fn turn_by(m: &[[f32; 3]; 3], p: Vec3) -> Vec3 {
    Vec3::new(p.x * m[0][0] + p.y * m[1][0] + p.z * m[2][0], p.x * m[0][1] + p.y * m[1][1] + p.z * m[2][1], p.x * m[0][2] + p.y * m[1][2] + p.z * m[2][2])
}

/// What a sweep hit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// Fraction of the motion travelled before contact.
    pub t: f32,
    /// Contact normal, pointing from the surface towards the sphere.
    pub normal: Vec3,
    /// How far the sphere already overlapped the surface at the start (0 for a clean hit).
    pub depth: f32,
    /// Mover id (link − 1) of what was hit, if it is a mover.
    pub mover: Option<i32>,
    /// Surface type of what was hit: the low byte of its terrain object's flags, unless 0xFF
    /// (0x482A00 / 0x483EF0 copy it for 0x434550).
    pub surface: Option<u8>,
}

/// Overlap with a face that still counts as touching it from the front.
const PENETRATION: f32 = 8.0;

pub struct World {
    tris: Vec<Tri>,
    grid: HashMap<(i32, i32), Vec<u32>>,
    pub lo: Vec3,
    pub hi: Vec3,
    objects: Vec<ObjectInfo>,
    /// Triangles of moving objects (type 8): kept out of the grid, as 0x489C30 keeps them out of
    /// its 5×5 grid.
    always: Vec<Tri>,
    /// `always` object by object (each object's triangles are consecutive): the object, its
    /// triangles' range, and a sphere around them (centre at home, radius), so a query skips an
    /// object far from it without placing each of its triangles.
    always_runs: Vec<(u16, std::ops::Range<usize>, Vec3, f32)>,
    /// The room map (objects flagged 0x400): floors at a quarter of the level's scale, each
    /// object's flags low byte naming its room. Not collision.
    rooms: Vec<Tri>,
    /// Each object's stored position (where its triangles are), for placing movers.
    mover_home: Vec<Vec3>,
    /// The lowest collision point (largest y, level units): 0x489C30 takes the maximum vertex
    /// y of every type 6/7/8 object (whatever its flags) into 0x729124. Buzz more than 0x2000
    /// object units (256 level units) below it is killed (0x436220).
    pub lowest: f32,
    /// Boundary walls (kind-0x101 lists, `formats::terrain::BOUNDARY_KIND`): segments a→b in
    /// x/z, level units. Vertical walls of unlimited height, solid on one side only.
    bounds: Vec<[[f32; 2]; 2]>,
    /// 0x559E80: the mover Buzz is climbing onto (the mantle), which stands still meanwhile
    /// (0x488E10 zeroes its velocity); with `hold_all` (level 10) every mover does.
    hold: std::cell::Cell<Option<i32>>,
    pub hold_all: std::cell::Cell<bool>,
    /// 0x50A510: the camera shake, in ticks left (0x28 at most). Stomps, presses, the drill,
    /// the dino and the slime set it; the camera (0x4045E0) wobbles its aim and counts it down.
    pub shake: std::cell::Cell<i32>,
}

fn cell(v: f32) -> i32 {
    (v / CELL).floor() as i32
}

impl World {
    /// From visible geometry (when there is no terrain file): two-sided.
    pub fn from_batches(batches: &[Batch]) -> World {
        let mut tris = Vec::new();
        for b in batches {
            for t in b.vertices.chunks_exact(3) {
                tris.push([0, 1, 2].map(|i| Vec3::from(t[i].pos)));
            }
        }
        World::from_triangles(tris)
    }

    /// From the original collision data (`TERRAIN.ALL`, see `formats::terrain`), one-sided
    /// with the stored normals, as the original tests them.
    pub fn from_terrain(t: &crate::formats::terrain::Terrain) -> World {
        let (mut tris, mut always, mut rooms, mut objects) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (i, o) in t.objects.iter().enumerate() {
            // Objects flagged 0x100 start disabled (the gatherer 0x485940 skips them), except
            // movers: its loop over those only looks at the type.
            objects.push(ObjectInfo {
                flags: o.flags,
                link: o.linked,
                enabled: std::cell::Cell::new(o.kind == 8 || (matches!(o.kind, 6 | 7) && o.flags & 0x100 == 0)),
                offset: std::cell::Cell::new(Vec3::ZERO),
                turn: std::cell::Cell::new([0; 3]),
                moved: std::cell::Cell::new(Vec3::ZERO),
                before: std::cell::Cell::new(None),
            });
            let to = if o.flags & 0x400 != 0 {
                &mut rooms
            } else if o.kind == 8 {
                &mut always
            } else {
                &mut tris
            };
            for (p, n) in t.object_triangles(i) {
                let [a, b, c] = p.map(Vec3::from);
                to.push(Tri { a, b, c, n: Vec3::from(n).normalize_or_zero(), two_sided: false, obj: i as u16 });
            }
        }
        let mut w = World::build(tris);
        w.objects = objects;
        w.always_runs = always_runs(&always);
        w.always = always;
        w.rooms = rooms;
        w.mover_home = t.objects.iter().map(|o| Vec3::from(o.pos.map(|v| v as f32))).collect();
        w.bounds = t
            .boundaries
            .iter()
            .flat_map(|l| l.windows(2).map(|s| [s[0], s[1]].map(|p| p.map(|v| v as f32))))
            .collect();
        // 0x489C30: v0, v0+e1, v0+e2 and v0+e3 of every polygon (triangles included).
        w.lowest = t
            .objects
            .iter()
            .filter(|o| matches!(o.kind, 6..=8))
            .flat_map(|o| t.shapes[o.shape].iter().map(move |p| (o.pos[1], p)))
            .flat_map(|(y, p)| [0, p.e1[1], p.e2[1], p.e3[1]].map(|e| y + p.v0[1] as i32 + e as i32))
            .max()
            .map_or(w.hi.y, |y| y as f32);
        w
    }

    /// Terrain object of the mover scripts call `id` (link id − 1, as 0x4878A0 indexes the
    /// link table 0x7286EC).
    fn mover(&self, id: i32) -> Option<usize> {
        self.objects.iter().position(|o| o.link as i32 == id + 1 && o.link != 0)
    }

    /// 0x4878A0 (`on`) / 0x4878D0: switch a mover's collision.
    pub fn set_mover(&self, id: i32, on: bool) {
        if let Some(i) = self.mover(id) {
            self.objects[i].enabled.set(on);
        }
    }

    pub fn mover_enabled(&self, id: i32) -> bool {
        self.mover(id).is_some_and(|i| self.objects[i].enabled.get())
    }

    /// 0x488510: put a mover at `pos` (level units); its collision moves with it, from where it
    /// was loaded (the object's stored position).
    pub fn place_mover(&self, id: i32, pos: Vec3) {
        if let Some(i) = self.mover(id) {
            let o = &self.objects[i];
            o.mark();
            let to = pos - self.mover_home[i];
            // What stands on it goes with it, as with `move_mover`.
            o.moved.set(o.moved.get() + to - o.offset.get());
            o.offset.set(to);
        }
    }

    /// A mover moving by `d` (level units) this tick: its velocity (0x48ACC0 sets mover
    /// table +0x34 and the collision code moves it).
    pub fn move_mover(&self, id: i32, d: Vec3) {
        if self.held(id) {
            return;
        }
        if let Some(i) = self.mover(id) {
            let o = &self.objects[i];
            o.mark();
            o.offset.set(o.offset.get() + d);
            o.moved.set(o.moved.get() + d);
        }
    }

    /// Whether mover `id` is held still while Buzz climbs onto a mover (see `hold`).
    pub fn held(&self, id: i32) -> bool {
        self.hold.get().is_some_and(|h| h == id || self.hold_all.get())
    }

    /// Sets the mover Buzz is climbing onto (None when he isn't).
    pub fn set_hold(&self, id: Option<i32>) {
        self.hold.set(id);
    }

    /// A mover's angles (12-bit), as `turn_mover` left them.
    pub fn mover_turn(&self, id: i32) -> [i32; 3] {
        self.mover(id).map_or([0; 3], |i| self.objects[i].turn.get())
    }

    /// Where a mover is now (its load position plus how far it has moved), level units.
    pub fn mover_pos(&self, id: i32) -> Option<Vec3> {
        self.mover_pivot(id)
    }

    /// How far a mover moved this tick.
    pub fn mover_motion(&self, id: i32) -> Vec3 {
        self.mover(id).map_or(Vec3::ZERO, |i| self.objects[i].moved.get())
    }

    /// A new tick: no mover has moved yet.
    pub fn clear_motion(&self) {
        for o in &self.objects {
            o.moved.set(Vec3::ZERO);
            o.before.set(None);
        }
    }

    /// The movers that moved or turned since `clear_motion`, with where they were.
    pub fn motions(&self) -> Vec<Motion> {
        self.objects
            .iter()
            .enumerate()
            .filter_map(|(obj, o)| {
                let (offset, turn) = o.before.get()?;
                (offset != o.offset.get() || turn != o.turn.get()).then_some(Motion { obj, offset, turn })
            })
            .collect()
    }

    /// Where `p`, fixed to the mover of `m` as it was, is now.
    fn carried(&self, m: &Motion, p: Vec3) -> Vec3 {
        let o = &self.objects[m.obj];
        let home = self.mover_home[m.obj];
        let (m0, m1) = (turn_matrix(m.turn), turn_matrix(o.turn.get()));
        let t = [[m0[0][0], m0[1][0], m0[2][0]], [m0[0][1], m0[1][1], m0[2][1]], [m0[0][2], m0[1][2], m0[2][2]]];
        let local = home + turn_by(&t, p - m.offset - home);
        home + turn_by(&m1, local - home) + o.offset.get()
    }

    /// As `floor_below_full`, for one object's floors only.
    fn object_floor_below(&self, obj: usize, x: f32, z: f32, from_y: f32) -> Option<(f32, Option<u8>, Vec3)> {
        let lo = Vec3::new(x, f32::MIN, z);
        let hi = Vec3::new(x, f32::MAX, z);
        let mut best: Option<(f32, Vec3)> = None;
        for t in self.candidates(lo, hi) {
            if t.obj as usize != obj || t.n.y > FLOOR_NY {
                continue;
            }
            if let Some(y) = height_on(&t, x, z)
                && y >= from_y
                && best.is_none_or(|(b, _)| y < b)
            {
                best = Some((y, t.n));
            }
        }
        let surface = self.objects.get(obj).map(|o| o.flags as u8).filter(|&f| f != 0xFF);
        best.map(|(y, n)| (y, surface, n))
    }

    /// 0x488AA0 / 0x487970: turn a mover to `a` (12-bit angles about X, Y, Z) about where it
    /// was loaded; its collision turns with it.
    pub fn turn_mover(&self, id: i32, a: [i32; 3]) {
        if let Some(i) = self.mover(id) {
            self.objects[i].mark();
            self.objects[i].turn.set(a);
        }
    }

    /// Where a mover turns about (its loaded position plus any move), level units.
    pub fn mover_pivot(&self, id: i32) -> Option<Vec3> {
        self.mover(id).map(|i| self.mover_home[i] + self.objects[i].offset.get())
    }

    /// `p` carried by a mover turning from `from` to `to` (as 0x4896A0 moves Buzz standing on
    /// a turning mover).
    pub fn ride_turn(&self, id: i32, from: [i32; 3], to: [i32; 3], p: Vec3) -> Vec3 {
        let Some(pivot) = self.mover_pivot(id) else { return p };
        let (m0, m1) = (turn_matrix(from), turn_matrix(to));
        // Back to the mover's own frame (the transpose undoes a rotation), then out again.
        let t = [[m0[0][0], m0[1][0], m0[2][0]], [m0[0][1], m0[1][1], m0[2][1]], [m0[0][2], m0[1][2], m0[2][2]]];
        pivot + turn_by(&m1, turn_by(&t, p - pivot))
    }

    /// The room under `p` (0x4885C0, which works at a quarter scale): the low byte of the
    /// flags of the nearest room-map floor at or below `p` / 4, as the level script reads it
    /// (`0x54DEA0`).
    /// Asked from 24 units above `p`: standing feet sit a few units below the floor's surface
    /// (the body's bottom floats 0xC0 above them), and some room-map floors are drawn a little
    /// above a quarter of the real floor (level 1's garden by about 10).
    pub fn room_at(&self, p: Vec3) -> Option<u8> {
        let q = (p - Vec3::Y * 24.0) / 4.0;
        let mut best: Option<(f32, u8)> = None;
        for t in &self.rooms {
            if t.n.y > FLOOR_NY {
                continue;
            }
            if let Some(y) = height_on(t, q.x, q.z)
                && y >= q.y
                && best.is_none_or(|(b, _)| y < b)
            {
                best = Some((y, self.objects[t.obj as usize].flags as u8));
            }
        }
        best.map(|(_, r)| r)
    }

    /// Mover id (link − 1) of a triangle's object, if it is a mover.
    fn mover_of(&self, t: &Tri) -> Option<i32> {
        self.objects.get(t.obj as usize).map(|o| o.link as i32).filter(|&l| l != 0).map(|l| l - 1)
    }

    /// Enabled always-checked triangles at their current positions, of the objects that may
    /// reach the box `lo..hi` (callers still test each triangle's box). An object is placed
    /// once (its turn worked out once, not for each triangle), and one whose sphere misses the
    /// box is skipped: none of its triangles could pass that test.
    fn always_tris(&self, lo: Vec3, hi: Vec3) -> impl Iterator<Item = Tri> + '_ {
        self.always_runs.iter().flat_map(move |(obj, range, centre, radius)| {
            let o = self.objects.get(*obj as usize).filter(|o| o.enabled.get());
            let off = o.map_or(Vec3::ZERO, |o| o.offset.get());
            let a = o.map_or([0; 3], |o| o.turn.get());
            let home = self.mover_home.get(*obj as usize).copied().unwrap_or(Vec3::ZERO);
            let m = (a != [0; 3]).then(|| turn_matrix(a));
            let place = move |v: Vec3| match &m {
                None => v + off,
                Some(m) => home + turn_by(m, v - home) + off,
            };
            let c = place(*centre);
            let near = o.is_some() && !((c + *radius).cmplt(lo).any() || (c - *radius).cmpgt(hi).any());
            self.always[if near { range.clone() } else { 0..0 }].iter().map(move |t| match &m {
                None => Tri { a: t.a + off, b: t.b + off, c: t.c + off, ..*t },
                Some(mm) => Tri { a: place(t.a), b: place(t.b), c: place(t.c), n: turn_by(mm, t.n), ..*t },
            })
        })
    }

    /// Candidate triangles near the box `lo..hi`: grid cells plus enabled always-checked ones.
    /// Read in place, without building a list (collision asks several times a tick).
    fn candidates(&self, lo: Vec3, hi: Vec3) -> impl Iterator<Item = Tri> + '_ {
        let grid = self
            .near_box(lo, hi)
            .map(|i| self.tris[i as usize])
            .filter(|t| t.obj == NO_OBJECT || self.objects.get(t.obj as usize).is_none_or(|o| o.enabled.get()));
        grid.chain(self.always_tris(lo, hi).filter(move |t| {
            let (tl, th) = (t.a.min(t.b).min(t.c), t.a.max(t.b).max(t.c));
            !(th.cmplt(lo).any() || tl.cmpgt(hi).any())
        }))
    }

    /// For tests: makes every face solid from its front only, as the original's data is.
    #[cfg(test)]
    pub fn one_sided(mut self) -> World {
        for t in &mut self.tris {
            t.two_sided = false;
        }
        self
    }

    /// Deviation (mod): adds level pieces to the collision (`pieces`).
    pub fn add_solids(&mut self, solids: &[crate::pieces::Solid]) {
        for &[a, b, c] in solids {
            let mut n = (b - a).cross(c - a).normalize_or_zero();
            if n == Vec3::ZERO {
                continue;
            }
            // Upwards, so it counts as a floor.
            if n.y > 0.0 {
                n = -n;
            }
            let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
            for cx in cell(lo.x)..=cell(hi.x) {
                for cz in cell(lo.z)..=cell(hi.z) {
                    self.grid.entry((cx, cz)).or_default().push(self.tris.len() as u32);
                }
            }
            self.tris.push(Tri { a, b, c, n, two_sided: true, obj: NO_OBJECT });
            self.lo = self.lo.min(lo);
            self.hi = self.hi.max(hi);
            self.lowest = self.lowest.max(hi.y);
        }
    }

    /// Plain triangles, two-sided, normals from the winding.
    pub fn from_triangles(tris: Vec<[Vec3; 3]>) -> World {
        let tris = tris
            .into_iter()
            .map(|[a, b, c]| {
                let mut n = (b - a).cross(c - a).normalize_or_zero();
                // Prefer the upward (−Y) face for floors so floor_below reads them consistently.
                if n.y > 0.0 {
                    n = -n;
                }
                Tri { a, b, c, n, two_sided: true, obj: NO_OBJECT }
            })
            .collect();
        World::build(tris)
    }

    fn build(tris: Vec<Tri>) -> World {
        let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for (i, t) in tris.iter().enumerate() {
            let tlo = t.a.min(t.b).min(t.c);
            let thi = t.a.max(t.b).max(t.c);
            lo = lo.min(tlo);
            hi = hi.max(thi);
            for cx in cell(tlo.x)..=cell(thi.x) {
                for cz in cell(tlo.z)..=cell(thi.z) {
                    grid.entry((cx, cz)).or_default().push(i as u32);
                }
            }
        }
        World { tris, grid, lo, hi, objects: Vec::new(), always: Vec::new(), always_runs: Vec::new(), rooms: Vec::new(), mover_home: Vec::new(), lowest: hi.y, bounds: Vec::new(), hold: Default::default(), hold_all: Default::default(), shake: Default::default() }
    }

    /// Triangles whose grid cells overlap the box around `lo..hi` (x/z), each once: cell by
    /// cell (x, then z), in each cell's order. A triangle is in every cell its own box covers
    /// (`build`, `add_solids`), so it is new only in the first of those this walk reaches.
    fn near_box(&self, lo: Vec3, hi: Vec3) -> impl Iterator<Item = u32> + '_ {
        let (x0, x1, z0, z1) = (cell(lo.x), cell(hi.x), cell(lo.z), cell(hi.z));
        (x0..=x1).flat_map(move |cx| (z0..=z1).map(move |cz| (cx, cz))).flat_map(move |(cx, cz)| {
            let list = self.grid.get(&(cx, cz)).map_or(&[][..], |v| &v[..]);
            list.iter().copied().filter(move |&i| {
                let t = &self.tris[i as usize];
                let tlo = t.a.min(t.b).min(t.c);
                cx == cell(tlo.x).max(x0) && cz == cell(tlo.z).max(z0)
            })
        })
    }

    /// Height (y, game space) of the nearest floor at or below `from_y` under (x, z): the
    /// point floor query (0x486280 / 0x486520).
    pub fn floor_below(&self, x: f32, z: f32, from_y: f32) -> Option<f32> {
        self.floor_below_obj(x, z, from_y).map(|(y, _)| y)
    }

    /// Where ResetPlayer (0x433D50) puts Buzz from the start table: 0x4863A0 probes from 0x400
    /// object units (32 level units) above the point with 0x486520, which prefers the nearest
    /// floor above within 2048, then 0x100 object units (8) over it. Level 13's start is
    /// under the X-ray conveyor, so he starts on the belt, not the floor below.
    pub fn start_floor(&self, p: Vec3) -> Vec3 {
        self.floor_near(p.x, p.z, p.y - 32.0).map_or(p, |(y, _)| Vec3::new(p.x, y - 8.0, p.z))
    }

    /// 0x486280 / 0x486520: the nearest floor above (x, y, z) within 2048 units, else the
    /// nearest at or below it; with the floor's normal y (−1 flat).
    pub fn floor_near(&self, x: f32, z: f32, y: f32) -> Option<(f32, f32)> {
        let lo = Vec3::new(x, f32::MIN, z);
        let hi = Vec3::new(x, f32::MAX, z);
        let (mut above, mut below): (Option<(f32, f32)>, Option<(f32, f32)>) = (None, None);
        for t in self.candidates(lo, hi) {
            if t.n.y > FLOOR_NY {
                continue;
            }
            let Some(h) = height_on(&t, x, z) else { continue };
            if h < y && h > y - 2048.0 {
                if above.is_none_or(|(b, _)| h > b) {
                    above = Some((h, t.n.y));
                }
            } else if h >= y && below.is_none_or(|(b, _)| h < b) {
                below = Some((h, t.n.y));
            }
        }
        above.or(below)
    }

    /// As `floor_below`, with the mover id (link − 1) of the floor, if it belongs to one.
    pub fn floor_below_obj(&self, x: f32, z: f32, from_y: f32) -> Option<(f32, Option<i32>)> {
        self.floor_below_full(x, z, from_y)
            .map(|(y, m, _, _)| (y, m))
    }

    /// As `floor_below_obj`, with the floor's surface type (as `Hit::surface`) and normal.
    pub fn floor_below_full(
        &self,
        x: f32,
        z: f32,
        from_y: f32,
    ) -> Option<(f32, Option<i32>, Option<u8>, Vec3)> {
        let p = Vec3::new(x, from_y, z);
        let lo = Vec3::new(x, f32::MIN, z);
        let hi = Vec3::new(x, f32::MAX, z);
        let mut best: Option<(f32, u16, Vec3)> = None;
        for t in self.candidates(lo, hi) {
            if t.n.y > FLOOR_NY {
                continue;
            }
            if let Some(y) = height_on(&t, p.x, p.z)
                && y >= from_y
                && best.is_none_or(|(b, _, _)| y < b)
            {
                best = Some((y, t.obj, t.n));
            }
        }
        best.map(|(y, o, n)| {
            let info = self.objects.get(o as usize);
            let link = info
                .map(|o| o.link as i32)
                .filter(|&l| l != 0)
                .map(|l| l - 1);
            let surface = info.map(|o| o.flags as u8).filter(|&f| f != 0xFF);
            (y, link, surface, n)
        })
    }

    /// Earliest contact of a sphere of radius `r` moving from `p0` by `d` (the sweep 0x481FB0
    /// runs for each polygon: its face, then its edges as cylinders and corners as spheres).
    pub fn sweep(&self, p0: Vec3, d: Vec3, r: f32) -> Option<Hit> {
        self.sweep_in(p0, d, r, None, 0)
    }

    /// As `sweep` for the camera (0x48C860 / 0x48D530 with their camera argument): objects
    /// flagged 0x200 don't stop it.
    pub fn camera_sweep(&self, p0: Vec3, d: Vec3, r: f32) -> Option<Hit> {
        self.sweep_in(p0, d, r, None, 0x200)
    }

    /// 0x48D530 → 0x48C030 (and 0x4882F0 for boundary walls), the camera's look at Buzz: a thin
    /// ray from `p0` along `d` crossing faces either way. The fraction of `d` to the first face
    /// it crosses, only if that face was crossed from behind: the camera has gone through a
    /// wall. Objects flagged 0x200 don't count.
    pub fn camera_behind_wall(&self, p0: Vec3, d: Vec3) -> Option<f32> {
        let p1 = p0 + d;
        let mut best = (f32::MAX, false);
        for t in self.candidates(p0.min(p1) - Vec3::ONE, p0.max(p1) + Vec3::ONE) {
            if self.objects.get(t.obj as usize).is_some_and(|o| o.flags & 0x200 != 0) {
                continue;
            }
            let (d0, d1) = (t.n.dot(p0 - t.a), t.n.dot(p1 - t.a));
            let back = d0 < d1;
            let (s0, s1) = if back { (-d0, -d1) } else { (d0, d1) };
            if s0 >= 0.0 && s1 < 0.0 {
                let s = s0 / (s0 - s1);
                if s < best.0 && inside(p0 + d * s, t.a, t.b, t.c, t.n) {
                    best = (s, back);
                }
            }
        }
        let (p, v) = (glam::Vec2::new(p0.x, p0.z), glam::Vec2::new(d.x, d.z));
        for &[a, b] in &self.bounds {
            let (a, b) = (glam::Vec2::from(a), glam::Vec2::from(b));
            let n = glam::Vec2::new(a.y - b.y, b.x - a.x).normalize_or_zero();
            let (d0, d1) = (n.dot(p - a), n.dot(p + v - a));
            let back = d0 < d1;
            let (s0, s1) = if back { (-d0, -d1) } else { (d0, d1) };
            if s0 >= 0.0 && s1 < 0.0 {
                let s = s0 / (s0 - s1);
                let q = p + v * s;
                if s < best.0 && (q - a).dot(b - a) >= 0.0 && (b - q).dot(b - a) >= 0.0 {
                    best = (s, back);
                }
            }
        }
        (best.1 && best.0 <= 1.0).then_some(best.0)
    }

    /// As `sweep`, against one object's triangles only (no boundary walls) when `only`, and
    /// skipping objects with any flag in `skip`.
    fn sweep_in(&self, p0: Vec3, d: Vec3, r: f32, only: Option<usize>, skip: u16) -> Option<Hit> {
        let p1 = p0 + d;
        let reach = Vec3::splat(r + 2.0);
        let mut best: Option<Hit> = None;
        // A long ray goes piece by piece, half a cell each, through only the cells each piece
        // crosses, rather than every cell of its whole box (a diagonal ray across a room: a
        // few cells instead of dozens). A hit lies in the cells of the piece it falls in, so
        // once one is found no later piece can hold an earlier one. Same hits, same test.
        let pieces = (d.x.abs().max(d.z.abs()) / (CELL / 2.0)).ceil() as usize;
        if pieces <= 2 {
            for t in self.candidates(p0.min(p1) - reach, p0.max(p1) + reach) {
                earlier(&mut best, self.sweep_tri(&t, p0, d, r, reach, only, skip));
            }
        } else {
            let (lo, hi) = (p0.min(p1) - reach, p0.max(p1) + reach);
            for t in self.always_tris(lo, hi).filter(|t| !(t.a.max(t.b).max(t.c).cmplt(lo).any() || t.a.min(t.b).min(t.c).cmpgt(hi).any())) {
                earlier(&mut best, self.sweep_tri(&t, p0, d, r, reach, only, skip));
            }
            let mut seen: Vec<(i32, i32)> = Vec::with_capacity(4 * pieces);
            for k in 0..pieces {
                let (a, b) = (p0 + d * (k as f32 / pieces as f32), p0 + d * ((k + 1) as f32 / pieces as f32));
                let (lo, hi) = (a.min(b) - reach, a.max(b) + reach);
                for cx in cell(lo.x)..=cell(hi.x) {
                    for cz in cell(lo.z)..=cell(hi.z) {
                        if seen.contains(&(cx, cz)) {
                            continue;
                        }
                        seen.push((cx, cz));
                        for &i in self.grid.get(&(cx, cz)).map_or(&[][..], |v| &v[..]) {
                            let t = self.tris[i as usize];
                            if t.obj == NO_OBJECT || self.objects.get(t.obj as usize).is_none_or(|o| o.enabled.get()) {
                                earlier(&mut best, self.sweep_tri(&t, p0, d, r, reach, only, skip));
                            }
                        }
                    }
                }
                if best.is_some_and(|h| h.t <= (k + 1) as f32 / pieces as f32) {
                    break;
                }
            }
        }
        let (lo, hi) = (p0.min(p1) - reach, p0.max(p1) + reach);
        for &[a, b] in self.bounds.iter().filter(|_| only.is_none()) {
            if a[0].max(b[0]) < lo.x || a[0].min(b[0]) > hi.x || a[1].max(b[1]) < lo.z || a[1].min(b[1]) > hi.z {
                continue;
            }
            earlier(&mut best, sweep_boundary(p0, d, a, b, r));
        }
        best
    }

    /// `sweep_in`'s test of one triangle: its earliest contact with the moving sphere.
    #[allow(clippy::too_many_arguments)]
    fn sweep_tri(&self, t: &Tri, p0: Vec3, d: Vec3, r: f32, reach: Vec3, only: Option<usize>, skip: u16) -> Option<Hit> {
        let p1 = p0 + d;
        let mut best: Option<Hit> = None;
        let mut keep = |h: Option<Hit>| {
            if let Some(h) = h
                && best.is_none_or(|b| h.t < b.t)
            {
                best = Some(h);
            }
        };
        if only.is_some_and(|o| o != t.obj as usize) || (skip != 0 && self.objects.get(t.obj as usize).is_some_and(|o| o.flags & skip != 0)) {
            return None;
        }
        let mover = self.mover_of(&t);
        let surface = self.objects.get(t.obj as usize).map(|o| o.flags as u8).filter(|&f| f != 0xFF);
        let lo = t.a.min(t.b).min(t.c) - reach;
        let hi = t.a.max(t.b).max(t.c) + reach;
        if p0.max(p1).cmplt(lo).any() || p0.min(p1).cmpgt(hi).any() {
            return None;
        }
        let sides = [t.n, -t.n];
        for &n in &sides[..if t.two_sided { 2 } else { 1 }] {
            let d0 = n.dot(p0 - t.a) - r;
            let d1 = n.dot(p1 - t.a) - r;
            // Faces only stop motion into their front side. A start slightly inside the
            // face (up to PENETRATION) still counts, at t = 0, so rounding or a wall push
            // can't let Buzz sink through a floor.
            if d0 >= -PENETRATION && d1 < 0.0 && d1 <= d0 {
                let s = if d0 > 0.0 { d0 / (d0 - d1) } else { 0.0 };
                let q = p0 + d * s - n * (r + d0.min(0.0));
                if inside(q, t.a, t.b, t.c, n) {
                    keep(Some(Hit { t: s, normal: n, depth: (-d0).max(0.0), mover, surface }));
                }
            }
            // Edges and corners only near the plane, as the original limits them.
            let near = (d0 < 8.0 || d1 < 8.0) && (d0 >= -8.0 - r / 2.0 || d1 >= -8.0 - r / 2.0);
            if near {
                // 0x4813B0 / 0x481D00 take any motion, but a contact must come from this
                // face's front (−0x80000 against normals of 2^14 × 2^14).
                let front = |h: &Hit| h.normal.dot(n) > -0x80000 as f32 / (1u32 << 28) as f32;
                for (e0, e1) in [(t.a, t.b), (t.b, t.c), (t.c, t.a)] {
                    keep(sweep_edge(p0, d, e0, e1, r + 1.0).filter(front).map(|h| Hit { mover, surface, ..h }));
                }
                for v in [t.a, t.b, t.c] {
                    keep(sweep_point(p0, d, v, r + 2.0).filter(front).map(|h| Hit { mover, surface, ..h }));
                }
            }
        }
        best
    }

    /// The boundary wall segments (x/z pairs, level units), for diagnostics.
    pub fn boundary_segments(&self) -> &[[[f32; 2]; 2]] {
        &self.bounds
    }
}

/// Keeps `h` in `best` if it comes sooner (the first of equal ones stays).
fn earlier(best: &mut Option<Hit>, h: Option<Hit>) {
    if let Some(h) = h
        && best.is_none_or(|b| h.t < b.t)
    {
        *best = Some(h);
    }
}

/// Height of triangle `t` at (x, z), if (x, z) is inside it seen from above.
fn height_on(t: &Tri, x: f32, z: f32) -> Option<f32> {
    let (a, b, c) = (t.a, t.b, t.c);
    let d = (b.z - c.z) * (a.x - c.x) + (c.x - b.x) * (a.z - c.z);
    if d.abs() < 1e-6 {
        return None;
    }
    let l1 = ((b.z - c.z) * (x - c.x) + (c.x - b.x) * (z - c.z)) / d;
    let l2 = ((c.z - a.z) * (x - c.x) + (a.x - c.x) * (z - c.z)) / d;
    let l3 = 1.0 - l1 - l2;
    if l1 < -1e-4 || l2 < -1e-4 || l3 < -1e-4 {
        return None;
    }
    Some(l1 * a.y + l2 * b.y + l3 * c.y)
}

/// Is `q` (on the plane) inside triangle abc with normal n?
fn inside(q: Vec3, a: Vec3, b: Vec3, c: Vec3, n: Vec3) -> bool {
    let e = 1e-3;
    let s0 = (b - a).cross(q - a).dot(n);
    let s1 = (c - b).cross(q - b).dot(n);
    let s2 = (a - c).cross(q - c).dot(n);
    (s0 >= -e && s1 >= -e && s2 >= -e) || (s0 <= e && s1 <= e && s2 <= e)
}

/// 0x480660 (Buzz) / 0x487B20 (rays): a circle of radius `r` moving p0 → p0+d in x/z against
/// the boundary segment a→b, a vertical wall of unlimited height. Solid only on the side its
/// normal (a.z − b.z, b.x − a.x) faces: the centre must start at least `r` in front of the line
/// and end less than `r` in front of it, and the contact point must lie on the segment (the
/// original allows 0x2000 object × level units past either end, a fraction of a unit). Then the
/// segment's first point as a circle of radius r + 0x20 object units (1 level unit), from any
/// side, entered no more than 0x20 object units early. The contact normal is horizontal.
fn sweep_boundary(p0: Vec3, d: Vec3, a: [f32; 2], b: [f32; 2], r: f32) -> Option<Hit> {
    let (p, v) = (glam::Vec2::new(p0.x, p0.z), glam::Vec2::new(d.x, d.z));
    let (a, b) = (glam::Vec2::from(a), glam::Vec2::from(b));
    let wall = |t: f32, n: glam::Vec2| Hit { t, normal: Vec3::new(n.x, 0.0, n.y), depth: 0.0, mover: None, surface: None };
    let mut best: Option<Hit> = None;
    let n = glam::Vec2::new(a.y - b.y, b.x - a.x).normalize_or_zero();
    let d0 = n.dot(p - a) - r;
    let d1 = n.dot(p + v - a) - r;
    if n != glam::Vec2::ZERO && d0 >= 0.0 && d1 < 0.0 {
        let s = d0 / (d0 - d1);
        let q = p + v * s - n * r;
        let (e, tol) = (b - a, 0x2000 as f32 / 32.0);
        if (q - a).dot(e) > -tol && (b - q).dot(e) > -tol {
            best = Some(wall(s, n));
        }
    }
    let len = v.length();
    if len > 1e-6 {
        let u = v / len;
        let along = (a - p).dot(u);
        let rr = r + 1.0;
        let perp2 = (a - p).length_squared() - along * along;
        if along >= 0.0 && perp2 <= rr * rr {
            let s = along - (rr * rr - perp2).max(0.0).sqrt();
            if s > -0x21 as f32 / 32.0 && s <= len {
                let t = s.max(0.0) / len;
                if best.is_none_or(|h| t < h.t) {
                    best = Some(wall(t, (p + u * s - a).normalize_or_zero()));
                }
            }
        }
    }
    best
}

/// Sphere centre moving p0 → p0+d against a point: returns the entry time.
fn sweep_point(p0: Vec3, d: Vec3, v: Vec3, r: f32) -> Option<Hit> {
    let m = p0 - v;
    let a = d.dot(d);
    let b = m.dot(d);
    let c = m.dot(m) - r * r;
    if a < 1e-9 || b >= 0.0 {
        return None;
    }
    if c < 0.0 {
        return None; // already inside: leave it to the faces
    }
    let disc = b * b - a * c;
    if disc < 0.0 {
        return None;
    }
    let t = (-b - disc.sqrt()) / a;
    if !(0.0..=1.0).contains(&t) {
        return None;
    }
    let normal = (p0 + d * t - v).normalize_or_zero();
    Some(Hit { t, normal, depth: 0.0, mover: None, surface: None })
}

/// 0x482A00 stops a contact a set distance short measured along its normal (local_54 − 0x20),
/// not along the motion. Stopped at fraction `s` of `d`, what's still needed to be SKIN clear of
/// the contact. Motion almost along an edge's surface otherwise stops inside the edge's
/// cylinder, where the next tick's sweep doesn't see it and his body sinks in.
fn clearance(h: &Hit, s: f32, d: Vec3) -> Vec3 {
    h.normal * (SKIN - (h.t - s) * (-d.dot(h.normal)).max(0.0)).max(0.0)
}

/// Sphere centre moving p0 → p0+d against segment e0–e1 (a cylinder of radius r).
fn sweep_edge(p0: Vec3, d: Vec3, e0: Vec3, e1: Vec3, r: f32) -> Option<Hit> {
    let ed = e1 - e0;
    let len2 = ed.dot(ed);
    if len2 < 1e-6 {
        return None;
    }
    // Work perpendicular to the edge.
    let perp = |v: Vec3| v - ed * (v.dot(ed) / len2);
    let m = perp(p0 - e0);
    let dp = perp(d);
    let a = dp.dot(dp);
    let b = m.dot(dp);
    let c = m.dot(m) - r * r;
    if a < 1e-9 || b >= 0.0 || c < 0.0 {
        return None;
    }
    let disc = b * b - a * c;
    if disc < 0.0 {
        return None;
    }
    let t = (-b - disc.sqrt()) / a;
    if !(0.0..=1.0).contains(&t) {
        return None;
    }
    let pc = p0 + d * t;
    let s = (pc - e0).dot(ed) / len2;
    if !(0.0..=1.0).contains(&s) {
        return None;
    }
    let normal = (pc - (e0 + ed * s)).normalize_or_zero();
    Some(Hit { t, normal, depth: 0.0, mover: None, surface: None })
}

/// Code run inside a tick just before Buzz moves (see `Player::update_with`).
pub type PreMove<'a> = dyn FnMut(&mut Player, &World) + 'a;

/// A sound the game asked for this update, at Buzz's position (PlaySound 0x49E660, or the
/// one-per-object voice channel 0x49EA60 when `voice`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sound {
    pub id: u16,
    pub voice: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Input {
    /// Desired move direction in game space (x, z), length ≤ 1 (the stick).
    pub move_xz: [f32; 2],
    /// Jump pressed since the last update (edge); kept until a tick sees it.
    pub jump: bool,
    /// Jump button currently held (Cross, pad bit 0x4000).
    pub jump_held: bool,
    /// Stomp pressed since the last update (Circle, pad bit 0x2000): a stomp in the air, a
    /// spin attack on the ground.
    pub stomp: bool,
    /// Circle held (charges the spin).
    pub stomp_held: bool,
    /// Square pressed since the last update (pad bit 0x8000): the wrist laser; and held
    /// (charges it).
    pub fire: bool,
    pub fire_held: bool,
    /// L1 pressed since the last update: first-person look (entering; `look::FirstPerson`
    /// handles leaving).
    pub look: bool,
    /// The d-pad itself (pad bits 0x10 up, 0x20 right, 0x40 down, 0x80 left); climbing reads it
    /// directly rather than as a camera-relative direction.
    pub dpad: u8,
}

/// 0x433F40 with a digital pad (keyboard, no joystick: 0x830C34 = 0): the direction Buzz
/// heads for is the table 0x4F5AC8 indexed by the d-pad bits (up 1, right 2, down 4, left 8)
/// plus the angle from the camera to Buzz. Opposite keys together count as no key of that
/// pair, except up + down, which is straight ahead. None without a direction key.
pub fn dpad_heading(dpad: u8, camera_to_buzz: i32) -> Option<i32> {
    const TABLE: [i32; 16] = [0, 0, 0x400, 0x200, 0x800, 0, 0x600, 0, 0xC00, 0xE00, 0, 0, 0xA00, 0, 0, 0];
    (dpad & 0xF0 != 0).then(|| (TABLE[(dpad >> 4) as usize] + camera_to_buzz) & 0xFFF)
}

/// How far a controller's stick goes before it counts (0x414AF0): a third of the way.
const STICK_DEAD: i32 = 0x2BC0;

/// The d-pad bits the original gives a stick (0x414AF0); `stick` is ±0x8000, right and up
/// positive.
pub fn stick_bits([x, y]: [i32; 2]) -> u8 {
    let mut bits = 0;
    for (on, bit) in [(y > STICK_DEAD, pad::UP), (x > STICK_DEAD, pad::RIGHT), (y < -STICK_DEAD, pad::DOWN), (x < -STICK_DEAD, pad::LEFT)] {
        bits |= if on { bit } else { 0 };
    }
    bits
}

/// 0x433F40 with a joystick (0x830C34 = 1): the direction Buzz heads for and how hard
/// (0x4000 = full, reached with the stick all the way). An axis under 0x1800 counts as
/// centred. The table the original bends the angle with (0x4F5AB4) is a straight line in this
/// exe, so it isn't here. None inside the dead zone.
pub fn stick_heading(stick: [i32; 2], camera_to_buzz: i32) -> Option<(i32, i32)> {
    if stick_bits(stick) == 0 {
        return None;
    }
    let [x, y] = stick.map(|v| if v.abs() < 0x1800 { 0.0 } else { v as f32 });
    let strength = ((x / 2.0).hypot(y / 2.0) as i32).min(0x4000);
    Some(((crate::boxes::angle12(x, y) + camera_to_buzz) & 0xFFF, strength))
}

/// `Input::move_xz` for the stick if past its dead zone, else the d-pad bits (full strength),
/// both turned by the camera-to-Buzz angle.
pub fn move_input(stick: [i32; 2], dpad: u8, camera_to_buzz: i32) -> [f32; 2] {
    let heading = stick_heading(stick, camera_to_buzz).or_else(|| dpad_heading(dpad, camera_to_buzz).map(|a| (a, 0x4000)));
    heading.map_or([0.0; 2], |(a, strength)| {
        let r = a as f32 / 4096.0 * std::f32::consts::TAU;
        let m = strength as f32 / 16384.0;
        [r.sin() * m, r.cos() * m]
    })
}

/// Deviation (mod): first-person walking speed, as a share of his running top speed.
const FP_WALK: f32 = 1.0;

/// D-pad bits as `Input::dpad` holds them (the PS1 pad layout).
pub mod pad {
    pub const UP: u8 = 0x10;
    pub const RIGHT: u8 = 0x20;
    pub const DOWN: u8 = 0x40;
    pub const LEFT: u8 = 0x80;
}

/// A laser shot Buzz fired this tick (0x434990 calls 0x4A5D30): kind 1 normal, 2 charged;
/// along `yaw` (12-bit) and `pitch` from the arm, 0x2C00 object units above his feet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shot {
    pub kind: u8,
    pub yaw: i32,
    pub pitch: i32,
    pub origin: [i32; 3],
    /// Fired in first person: along the view, no auto-aim.
    pub first_person: bool,
}

/// Jump phase, as the original keeps it at player +0x8C.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JumpPhase {
    /// 0: on the ground, or fell off a ledge without jumping.
    #[default]
    None,
    /// 1: first jump, button still held.
    Holding,
    /// 2: first jump, button released; a new press can double jump.
    Released,
    /// 3: no more jumps until landing (double jump used up or wasted).
    Spent,
    /// 5: double jump, button held.
    Double,
    /// 6: double jump, button released.
    DoubleReleased,
}

#[derive(Debug, Clone)]
pub struct Player {
    /// Feet position, game space, level units.
    pub pos: Vec3,
    /// Velocity in object units per tick (+0x68 / +0x6C / +0x70).
    pub vel: [i32; 3],
    /// Facing, 12-bit (+0x0E); 0 = +Z.
    pub facing: i32,
    /// Facing the stick asks for (+0x48).
    pub target: i32,
    /// Velocity along / across the facing (+0x74 / +0x78).
    pub forward: i32,
    pub side: i32,
    /// Floor contact from collision (+0x8E).
    pub on_floor: bool,
    /// Ticks of "can still jump" left: 6 while on the floor, counting down in the air (+0x9C).
    pub coyote: i32,
    pub jump: JumpPhase,
    /// Animation state (0x52F390), a row of the move table.
    pub state: u16,
    /// First jump's start height in object units (0x53C674, valid while 0x53C61C is set).
    jump_start: Option<i32>,
    /// 0x53C838: > 0 counts falling ticks, 0x50 = panic, < 0 = landing recovery.
    pub fall_timer: i32,
    /// 0x53C64C: > 0 stomp hang/slam, < 0 recovery after impact.
    pub stomp: i32,
    /// 0x53C5D4: skid ticks after a sharp reversal.
    pub skid: i32,
    /// 0x53C678 / 0x53C5D0: stick-tap length (−1 = off) and the facing it started from.
    tap: i32,
    tap_start: i32,
    /// 0x50A098: standing sub-state chosen when Buzz stops.
    idle_sub: u16,
    jump_latch: bool,
    stomp_latch: bool,
    accum: f32,
    pub spawn: Vec3,
    spawn_facing: i32,
    /// Plays the move table; set by the caller when toy2.exe is available.
    pub anim: Option<BuzzAnimator>,
    /// `data\rand.dat`, the game's table of random bytes, and the read position (0x52ADAC).
    random: Vec<u8>,
    random_pos: usize,
    /// Sounds requested since the caller last drained this.
    pub sounds: Vec<Sound>,
    /// Sounds at other positions (level units), e.g. a pushed box.
    pub sounds_at: Vec<(Sound, Vec3)>,
    /// The mover Buzz's last wall contact belonged to, with the contact normal (link flags
    /// bit 1 and the contact data 0x4885A0 reads), and the mover he stands on (bit 2).
    pub wall_mover: Option<(i32, Vec3)>,
    pub floor_mover: Option<(i32, Vec3)>,
    /// The stick is pushed this tick (pad & 0xF0).
    pub stick_pushed: bool,
    /// 0x53C5DC.
    pub push_lock: i32,
    /// Battery health 0..=14 (0x52F396; below 0 = dying) and lives (0x52F39A).
    pub health: i32,
    pub lives: i32,
    /// 0x52F394: > 0 invulnerable after a hit, < 0 a shield flash.
    pub hurt_timer: i32,
    /// 0x52F398: > 0 the shield pickup's protection.
    pub shield: i32,
    /// 0x52F2DC while dying (0x52B7DC = 2): ticks until the respawn.
    pub dying: i32,
    /// 0x53C650: spin attack ticks left (48 from the start; hits while > 20).
    pub spin: i32,
    /// 0x53C83C: > 0 charging the spin (to 60), < 0 the super spin (from −300; hits below −119).
    pub charge: i32,
    /// Surface type of the floor under Buzz this tick.
    pub surface: Option<u8>,
    circle_held: bool,
    /// 0x53C620: the laser's arm timer: 1–11 raising the arm, 12 the shot, then on to 0x3F
    /// (held, it loops back by 0x28 to keep aiming); 0 = off. 0x53C840: charge (to 0x40).
    pub laser: i32,
    pub laser_charge: i32,
    fire_latch: bool,
    fire_held: bool,
    /// Shots fired since the caller last drained this.
    pub shots: Vec<Shot>,
    /// 0x50A13C: first-person look (3 entering, 4 on, 5 leaving), and the view's pitch and yaw
    /// there (0x52F3C0 / 0x52F3C2), which the laser fires along.
    pub first_person: u8,
    pub look: [i32; 2],
    look_latch: bool,
    /// Particles to make (position in object units, type, spawn mode, angle), drained by the
    /// caller: the spin's rings (0x434EB0).
    pub effects: Vec<([i32; 3], u8, usize, i32)>,
    /// Ticks until Buzz may say an idle line again (0x50A0BC) and the last line (0x50A0B0).
    voice_timer: i32,
    last_voice: u16,
    /// Poles and ropes of the level (`level.dat` list 61).
    poles: Vec<Pole>,
    /// Climb state 0x53C668: 0 free, < 0 just let go, > 0 on pole `pole` (8 = just grabbed;
    /// bit 2 climbing up, bit 4 sliding down).
    pub climb: i32,
    pole: usize,
    /// Ticks before a jump can take Buzz off a pole he just grabbed (0x53C658).
    grab_lock: i32,
    /// Ledges (level.dat list 60) and zip lines (list 62), object units.
    ledges: Vec<[[i32; 3]; 2]>,
    zips: Vec<[[i32; 3]; 2]>,
    /// 0x53C66C: ledge grab timer (0x45 down; above 0xF hanging, at 0xF the climb), the point
    /// he hangs from (0x53C5F0) and the facing he turns to (0x53C654).
    pub ledge: i32,
    ledge_at: [i32; 3],
    ledge_facing: i32,
    /// 0x53C660: climbing onto a ledge after the mantle (0x52 down).
    pub mantle: i32,
    /// 0x559E80: the mover under the ledge he's climbing onto (0x48E1D0 at the mantle).
    pub mantle_mover: Option<i32>,
    /// 0x53C618: zip line state (1 dropping onto it, 2 riding), its index (0x53C610), speed or
    /// height (0x53C604), direction (0x53C638, 4096 = 1), length and position along it
    /// (0x53C5D8 / 0x53C614), and the re-grab lock (0x53C600).
    pub zip: i32,
    zip_idx: usize,
    zip_v: i32,
    zip_dir: [i32; 3],
    zip_len: i32,
    zip_at: i32,
    zip_lock: i32,
    /// Feet before the last move (+0x5C).
    last_pos: Vec3,
    /// Pushing a box (0x53C648 ≠ 0), set by the box code.
    pub pushing: bool,
    /// 0x53C810: his vertical speed going into this tick's move (how hard he lands).
    pub fall_speed: i32,
    /// Flag 4 set by the game around him (the token sequence, 0x4A0F80): he stands still.
    pub frozen: bool,
    /// 0x53C824: the laser power-up (1200 from the green pickup): held fire shoots a green
    /// full-strength beam every 6 ticks, each using 10.
    pub power: i32,
    /// Water (0x53C5E8 mode, 0x53C628 surface height, object units), set by level scripts:
    /// mode 1 counts from 0x2000 below the surface, modes 2 / 3 from the surface. In it
    /// (flag 0x100) the airborne step works at a quarter scale (k = 4) and falls are capped
    /// at 0x400 (mode 1) or 0x40.
    pub water: (u8, i32),
    pub in_water: bool,
    /// 0x53C608: held up by an air jet or fan (level 10); cancels the super spin, cleared on
    /// landing.
    pub floating: bool,
    /// An outside push this tick (level units; level 10's wind, 0x48B660), and its ramp
    /// (0x7295A0, up by 0x100 a push to 0x1000).
    pub push: Vec3,
    pub push_ramp: i32,
    /// The collider's contact this tick (0x729186 set, normal at 0x729180): the normal of the
    /// last surface the move hit, which 0x48B660 refuses to push into.
    pub contact_normal: Option<Vec3>,
    /// Flag 0x40 of +0x40: thrown by something (room 3's spring). Until he lands, no friction
    /// and speeds up to 0xB80 each way (0x436220's profile).
    pub launched: bool,
    /// The rocket boots just started: the viewer lights their flames.
    pub rocket_lit: bool,
    /// 0x53C818: sliding (2) since landing on a type-0xD floor, until landing on another;
    /// 0x53C814 the slide's direction (downhill on the floor under him); this tick's push
    /// along the facing (1, or -1 facing uphill) and turn cap (0x4346C0's +0x18).
    pub slip: u8,
    slide_dir: i32,
    slide: i32,
    turn_cap: i32,
    /// The normal of the floor he last stood on.
    floor_normal: Option<Vec3>,
    /// 0x53C5E0: rocket boots ticks left (250 from the pickup, 0x4A4D60). He charges forward
    /// on his own at up to 0x800, steering without skids, and jumps at −0x640.
    pub rocket: i32,
    /// Deviation (mod): the Tin Man's bounce gait (`animation = "hop"`, mods/README.md):
    /// holding a direction on the ground makes a low hop on every landing. Off by default.
    pub hop_gait: bool,
    /// Deviation (mod): a jump held while landing jumps again (`course`).
    pub auto_hop: bool,
    /// Deviation (mod): the current jump is the gait's low hop, not a pressed jump.
    pub hop_low: bool,
    /// Deviation (mod): the low hop's launch speed (`HOP_VY` unless a mod's `hop_height` changes it).
    pub hop_vy: i32,
    /// Deviation (mod): `touch_damage`: the reach (level units) within which touching a
    /// creature hits it as the spin does; 0 = off.
    pub touch_reach: i32,
    /// Deviation (mod): `[first_person] move`: in first person he moves as out of it (the
    /// stick strafes, the view keeps his facing; jumps, ledges, zip lines, poles, the mantle,
    /// the hook's pull and the boots all work) instead of standing still.
    pub fp_move: bool,
    /// Deviation (mod): `[skate]`: riding a skateboard ([`Skate`]).
    pub skate: Option<Skate>,
    /// Deviation (mod): ticks into the current push off (0 = not pushing).
    pub skate_push: i32,
    /// Deviation (mod): ticks since a kickflip (E on the board) started (0 = none); back to 0
    /// on landing.
    pub skate_trick: i32,
    /// 0x882920: hover boots ticks left (600, 0x4A4B70), and the height he holds above the
    /// floor (0x882928, 0x2000–0xC000; jump held raises it).
    pub hover: i32,
    pub hover_height: i32,
    /// The grappling hook (0x4A5370 / 0x4A5540): 0x882950 = 0 off, 1 flying out, 3 flying
    /// to a wall (it comes back), 2 pulling him in; where it's going (0x882940, object
    /// units), its clock (0x882930) and length (0x88292C). Hooks left (0x882938, set by the
    /// caller from the pickups), and the hook point first person has locked on (list 59,
    /// level units).
    pub grapple: u8,
    pub grapple_at: [i32; 3],
    grapple_t: i32,
    grapple_len: i32,
    pub hook_ammo: i32,
    /// 0x882964: discs for the disc launcher (ammo B). With any, the fire button throws discs
    /// instead of the laser; the viewer makes them (0x4A4960) and spends them.
    pub disc_ammo: i32,
    /// Discs asked for this update (yaw, pitch, the shot's origin, first person).
    pub disc_shots: Vec<Shot>,
    pub hook_target: Option<[i32; 3]>,
    /// The rope to draw this tick (from the hand to its end), object units.
    pub rope: Option<([i32; 3], [i32; 3])>,
    /// This tick's acceleration (0x436220's profile: 0x28, less in water).
    accel_now: i32,
    /// 0x53C60C: footprints left after wading (ticks in the high half, kind in the low:
    /// 1 surface 0, 2 surface 4 or out of deep water, 3 surface 5, 0x18 out of shallow
    /// water); 0x830D30: his height last tick, to see him come out of water.
    pub footprints: i32,
    last_y: i32,
}

/// 0x451FD0: a direction scaled to length 4096.
fn normalize4096(d: [i32; 3]) -> [i32; 3] {
    let len = d.iter().map(|&v| (v as f64).powi(2)).sum::<f64>().sqrt();
    if len == 0.0 { [0; 3] } else { d.map(|v| (v as f64 * 4096.0 / len) as i32) }
}

/// Idle voice lines alternate between these two sound ids, at most every 0x708 ticks (30 s).
const IDLE_VOICE: [u16; 2] = [0xCE, 0xCF];
const IDLE_VOICE_TICKS: i32 = 0x708;

/// The read pointer into rand.dat goes back to the start after this many bytes.
const RANDOM_WRAP: usize = 0x5DC;
/// Entry of the standing list where Buzz may start a fidget.
const FIDGET_ENTRY: u32 = 14;

impl Player {
    pub fn new(pos: Vec3) -> Player {
        Player {
            pos,
            vel: [0; 3],
            facing: 0,
            target: 0,
            forward: 0,
            side: 0,
            on_floor: false,
            coyote: 0,
            jump: JumpPhase::None,
            state: state::IDLE,
            jump_start: None,
            fall_timer: 0,
            stomp: 0,
            skid: 0,
            tap: 0,
            tap_start: 0,
            idle_sub: 0,
            jump_latch: false,
            stomp_latch: false,
            accum: 0.0,
            spawn: pos,
            spawn_facing: 0,
            anim: None,
            random: Vec::new(),
            random_pos: 0,
            sounds: Vec::new(),
            sounds_at: Vec::new(),
            wall_mover: None,
            floor_mover: None,
            stick_pushed: false,
            push_lock: 0,
            health: 14,
            lives: 5,
            hurt_timer: 0,
            shield: 0,
            dying: 0,
            spin: 0,
            charge: 0,
            surface: None,
            circle_held: false,
            laser: 0,
            laser_charge: 0,
            fire_latch: false,
            fire_held: false,
            shots: Vec::new(),
            effects: Vec::new(),
            first_person: 0,
            look: [0; 2],
            look_latch: false,
            voice_timer: 0,
            last_voice: 0,
            poles: Vec::new(),
            climb: 0,
            pole: 0,
            grab_lock: 0,
            ledges: Vec::new(),
            zips: Vec::new(),
            ledge: 0,
            ledge_at: [0; 3],
            ledge_facing: 0,
            mantle: 0,
            mantle_mover: None,
            zip: 0,
            zip_idx: 0,
            zip_v: 0,
            zip_dir: [0; 3],
            zip_len: 0,
            zip_at: 0,
            zip_lock: 0,
            last_pos: pos,
            pushing: false,
            fall_speed: 0,
            power: 0,
            frozen: false,
            launched: false,
            rocket_lit: false,
            slip: 0,
            slide_dir: 0,
            slide: 0,
            turn_cap: TURN_CAP,
            floor_normal: None,
            water: (0, 0),
            in_water: false,
            floating: false,
            rocket: 0,
            hop_gait: false,
            auto_hop: false,
            hop_low: false,
            hop_vy: HOP_VY,
            touch_reach: 0,
            fp_move: false,
            skate: None,
            skate_push: 0,
            skate_trick: 0,
            hover: 0,
            hover_height: 0x2000,
            grapple: 0,
            grapple_at: [0; 3],
            grapple_t: 0,
            grapple_len: 0,
            hook_ammo: 0,
            disc_ammo: 0,
            disc_shots: Vec::new(),
            hook_target: None,
            rope: None,
            accel_now: ACCEL,
            footprints: 0,
            last_y: 0,
            push: Vec3::ZERO,
            push_ramp: 0,
            contact_normal: None,
        }
    }

    /// Gives the player the level's ledges and zip lines (`leveldat::segments`, lists 60 / 62).
    pub fn set_ledges(&mut self, ledges: Vec<[[i32; 3]; 2]>, zips: Vec<[[i32; 3]; 2]>) {
        self.ledges = ledges;
        self.zips = zips;
    }

    /// Gives the player the level's poles and ropes (`leveldat::poles`).
    pub fn set_poles(&mut self, poles: Vec<Pole>) {
        self.poles = poles;
    }

    pub fn pole(&self, i: usize) -> Option<Pole> {
        self.poles.get(i).copied()
    }

    /// Moves pole `i`'s bottom to height `y` (object units), its length kept.
    pub fn move_pole(&mut self, i: usize, y: i32) {
        if let Some(p) = self.poles.get_mut(i) {
            p.pos[1] = y;
        }
    }

    /// Sets pole `i`'s kind (0 / 1 climbable, 2 slide-only).
    pub fn set_pole_kind(&mut self, i: usize, kind: i32) {
        if let Some(p) = self.poles.get_mut(i) {
            p.kind = kind;
        }
    }

    /// Lowers pole `i`'s bottom by `dy` (object units), its top staying put.
    pub fn stretch_pole(&mut self, i: usize, dy: i32) {
        if let Some(p) = self.poles.get_mut(i) {
            p.pos[1] += dy;
            p.length += dy;
        }
    }

    /// The pole Buzz is on or has just let go of (0x53C5E4 / 6 while 0x53C668 ≠ 0).
    pub fn pole_held(&self) -> Option<usize> {
        (self.climb != 0).then_some(self.pole)
    }

    /// Deviation: the token exit's flight. The original's victory (0x4A0F80 state 3) is an
    /// ordinary jump (0x434090(−0xC00, 5), state 2); at the owner's request Buzz spreads his
    /// wings and climbs steadily until the level ends. The state is the double jump's (8);
    /// the viewer draws the crouch and flight from `exit_pose`.
    /// Called each tick of the exit: the first call starts it (sound 0x10), later ones hold
    /// the climb against gravity.
    pub fn fly_off(&mut self) {
        if self.state != state::DOUBLE_JUMP {
            self.start_jump(-FLY_OFF_SPEED, JumpPhase::Double);
            self.sound(0x10);
        }
        self.state = state::DOUBLE_JUMP;
        self.jump = JumpPhase::Double;
        self.vel[1] = -FLY_OFF_SPEED;
    }

    /// Standing on a low-grip floor: surface types 4–7 (0x436220), level 13's oil.
    pub fn slick(&self) -> bool {
        self.on_floor && self.surface.is_some_and(|s| s & 0xFC == 4)
    }

    /// 0x48B640: Buzz touches mover `m`: it is the floor under him (0x4863A0 sets its flags
    /// 0x12) or his sweep hit it anywhere (0x482A00 sets 2). Scripts' stomp buttons ask this.
    pub fn touching_mover(&self, m: i32) -> bool {
        self.floor_mover.is_some_and(|(f, _)| f == m)
            || self.wall_mover.is_some_and(|(w, _)| w == m)
    }

    /// Thrown up at `vy` heading `heading` at full speed (room 3's spring): a jump, facing
    /// and velocity along `heading` (16384 per sine), flag 0x40.
    pub fn launch(&mut self, vy: i32, heading: i32) {
        self.start_jump(vy, JumpPhase::Released);
        self.vel[0] = sin12(heading);
        self.vel[2] = cos12(heading);
        self.facing = heading & 0xFFF;
        self.target = heading & 0xFFF;
        self.launched = true;
        self.stomp = 0;
    }

    /// An air jet or fan (level 10): off the floor, no stomp, and while rising slower than
    /// `cap` (negative: up) the vertical speed goes up by `dv`.
    pub fn updraft(&mut self, dv: i32, cap: i32) {
        self.on_floor = false;
        self.stomp = 0;
        self.floating = true;
        if self.vel[1] > cap {
            self.vel[1] -= dv;
        }
    }

    /// 0x48B660 on Buzz: pushed by `d` (object units a tick), easing in. The push is added to
    /// the collider's motion for this tick (0x729196, which 0x488E10 folds into the extra
    /// motion 0x729190 that 0x482A00 sweeps with the velocity), so walls stop it. Refused,
    /// with the ramp reset, while the collider touches a surface facing against it.
    pub fn push_by(&mut self, d: [i32; 3]) {
        if self.climb != 0 || self.zip != 0 {
            return;
        }
        if self.contact_normal.is_some_and(|n| n.dot(Vec3::from(d.map(|v| v as f32))) < 0.0) {
            self.push_ramp = 0;
            return;
        }
        self.push_ramp = (self.push_ramp + 0x100).min(0x1000);
        self.push += Vec3::from(d.map(|v| (v * self.push_ramp >> 12) as f32 / 32.0));
    }

    /// As `launch`, with the velocity's sines shifted down by `shift` (level 7's spring: 3).
    pub fn launch_at(&mut self, vy: i32, heading: i32, shift: u32) {
        self.launch(vy, heading);
        self.vel[0] >>= shift;
        self.vel[2] >>= shift;
    }

    /// Gives the player the game's random table (`data\rand.dat`); without it Buzz never fidgets.
    pub fn set_random_table(&mut self, bytes: Vec<u8>) {
        self.random = bytes;
        self.random_pos = 0;
    }

    fn sound(&mut self, id: u16) {
        self.sounds.push(Sound { id, voice: false });
    }

    /// Deviation (mod): stops whatever he's doing, boots included.
    pub fn stop_moves(&mut self) {
        self.clear_moves();
    }

    /// 0x433ED0: whatever Buzz is doing stops (mantle, climb, zip line, spin, stomp, laser,
    /// ledge, float), and so do the boots.
    fn clear_moves(&mut self) {
        self.mantle = 0;
        self.fall_timer = 0;
        self.climb = 0;
        self.zip = 0;
        self.charge = 0;
        self.spin = 0;
        self.stomp = 0;
        self.laser = 0;
        self.laser_charge = 0;
        self.ledge = 0;
        self.floating = false;
        self.rocket = 0;
        self.hover = 0;
        // 0x4A5340: a hook in use is lost.
        if self.grapple != 0 {
            self.hook_ammo = (self.hook_ammo - 1).max(0);
            self.grapple = 0;
        }
    }

    /// The hand the hook leaves from: the eyes' ray origin (0x2C00 up).
    fn hand(&self) -> [i32; 3] {
        let p = self.pos_obj();
        [p[0], p[1] - 0x2C00, p[2]]
    }

    /// 0x4A2D80's footsteps (frame-list markers 0x81 / 0x82, on the ground). On surface 0, 4
    /// or 5 a step kicks up its particles and starts 180 ticks of footprints; on ordinary
    /// floor (no surface, or 0xD) each step then leaves a print turned his way. Coming out of
    /// water starts them too. Each step sounds at that foot: 0 on ordinary floor, else by
    /// the prints' kind (1 → 1, 2 → 3, 3 → 4, 0x18 → 5).
    ///
    /// Deviation (owner's request): in the shield's ball (0x52F398) nothing sticks to his feet;
    /// 0x4A2D80 doesn't look at the shield.
    fn foot_effects(&mut self) {
        if self.shield > 0 {
            self.footprints = 0;
        }
        let feet = self.anim.as_mut().map_or(0, |a| std::mem::take(&mut a.feet));
        let feet = if self.on_floor { feet } else { 0 };
        let y = self.y_obj();
        let (mode, surface) = self.water;
        let wading = mode != 0 && y > surface;
        let f = self.facing;
        let foot = if feet & 2 != 0 {
            [sin12(f - 0x400) >> 2, sin12(f) >> 2]
        } else {
            [sin12(f + 0x400) >> 2, sin12(f - 0x800) >> 2]
        };
        let p = self.pos_obj();
        let at = [p[0] + foot[0], p[1], p[2] + foot[1]];
        if feet != 0 && !wading {
            let kind = self.footprints & 0xFFFF;
            match self.surface {
                Some(0) => {
                    self.footprints = 0xB4 << 16 | 1;
                    for _ in 0..4 {
                        self.effects.push((at, 0x1E, 4, 0));
                    }
                }
                Some(4) => {
                    self.footprints = 0xB4 << 16 | 2;
                    self.effects.push((at, 0x1C, 2, 0));
                }
                Some(5) => {
                    self.footprints = 0xB4 << 16 | 3;
                    for _ in 0..4 {
                        self.effects.push((at, 0x1D, 4, 0));
                    }
                }
                None | Some(0xD) if self.footprints > 0 => {
                    self.effects.push((at, 0x1E + kind as u8, 2, (-f - 0x400) & 0xFFF));
                }
                _ => {}
            }
        }
        if self.footprints > 0 {
            self.footprints = (self.footprints - 0x10000).max(0);
        }
        // In water no prints; just out of it, prints of the water's kind.
        if mode != 0 {
            if wading {
                self.footprints = 0;
            } else if surface < self.last_y {
                match mode {
                    1 => self.footprints = 0xB4 << 16 | 2,
                    2 => self.footprints = 0xB4 << 16 | 0x18,
                    _ => {}
                }
            }
        }
        if self.shield > 0 {
            self.footprints = 0;
        }
        self.last_y = y;
        if feet != 0 {
            let id = match (self.surface, self.footprints & 0xFFFF) {
                (None, _) => 0,
                (_, 1) => 1,
                (_, 2) => 3,
                (_, 3) => 4,
                (_, 0x18) => 5,
                _ => 0,
            };
            let foot_at = Vec3::new((p[0] + foot[0] * 2) as f32, p[1] as f32, (p[2] + foot[1] * 2) as f32) / 32.0;
            self.sounds_at.push((Sound { id, voice: false }, foot_at));
        }
    }

    /// 0x4A5370: the hook fired at a list-59 point (level units). Sound 0x51. A wall in the
    /// way stops it there and it will come back (3); else it flies out (1). Its length is the
    /// distance along the main axis of its direction over half that axis's share; it travels
    /// 2 a tick. Buzz holds still meanwhile (flag 4).
    fn fire_grapple(&mut self, world: &World, point: [i32; 3]) {
        self.sound(0x51);
        let from = self.hand();
        let to = [point[0] * 32, (point[1] - 0xC0) * 32, point[2] * 32];
        let mut d = [0, 1, 2].map(|k| to[k] - from[k]);
        let o = Vec3::from(from.map(|v| v as f32 / 32.0));
        let dv = Vec3::from(d.map(|v| v as f32 / 32.0));
        let hit = world.sweep(o, dv, 1.0);
        if let Some(h) = hit {
            d = (dv * h.t * 32.0).to_array().map(|v| v as i32);
        }
        self.grapple = if hit.is_some() { 3 } else { 1 };
        self.grapple_at = [0, 1, 2].map(|k| from[k] + d[k]);
        let n = normalize4096([0, 1, 2].map(|k| (self.grapple_at[k] - from[k]) >> 2));
        let p = self.pos_obj();
        let (mut along, mut share) = if (n[1] / 2).abs() < (n[0] / 2).abs() { (self.grapple_at[0] - p[0], n[0] / 2) } else { (self.grapple_at[1] - p[1] + 0x1600, n[1] / 2) };
        if share.abs() <= (n[2] / 2).abs() {
            along = self.grapple_at[2] - p[2];
            share = n[2] / 2;
        }
        self.grapple_len = (along / if share == 0 { 1 } else { share }).abs();
        self.grapple_t = 0;
        self.laser = 0xC;
    }

    /// 0x4A5540, each tick of the hook. Flying out, Buzz faces it and the rope pays out; at
    /// its end (sound 0x52) a wall sends it back (a hook used), else it catches and he's
    /// pulled along the rope (sound 0x53, a third of the way's direction a tick from the
    /// tenth tick), and at the end he's put on the point.
    fn grapple_tick(&mut self) {
        self.rope = None;
        if self.grapple == 0 {
            return;
        }
        self.fall_timer = 0;
        let hand = self.hand();
        let to = self.grapple_at;
        if self.grapple & 1 != 0 {
            self.target = crate::boxes::angle12((to[0] - hand[0]) as f32, (to[2] - hand[2]) as f32);
            self.grapple_t += 2;
            if self.grapple_t > self.grapple_len {
                self.sound(0x52);
                if self.grapple == 3 {
                    self.hook_ammo = (self.hook_ammo - 1).max(0);
                    self.grapple = 0;
                    return;
                }
                self.grapple = 2;
                self.grapple_t = 0;
                // Pulled, he leaves first person (Deviation (mod): not when moving in it).
                if self.first_person != 0 && !self.fp_move {
                    self.first_person = 5;
                }
            } else {
                let (t, len) = (self.grapple_t, self.grapple_len.max(1));
                let end = [0, 1, 2].map(|k| hand[k] + (to[k] - hand[k]) * t / len);
                self.rope = Some((hand, end));
            }
        }
        if self.grapple == 2 {
            if self.grapple_t <= self.grapple_len * 4 / 3 + 10 {
                self.sound(0x53);
                self.rope = Some((hand, to));
                let p = self.pos_obj();
                let n = normalize4096([(to[0] - p[0]) >> 3, (to[1] - p[1] + 0x1600) >> 3, (to[2] - p[2]) >> 3]);
                if self.grapple_t > 9 {
                    self.vel = n.map(|v| v / 3);
                }
                self.grapple_t += 1;
                return;
            }
            self.hook_ammo = (self.hook_ammo - 1).max(0);
            self.grapple = 0;
            self.pos = Vec3::new(to[0] as f32, (to[1] + 0x1600) as f32, to[2] as f32) / 32.0;
            self.vel = [0; 3];
        }
    }

    /// 0x4A4D60: the rocket boots (the caller hides their pickup until they run out): 250
    /// ticks, two exhaust trails (particle 0x2F), launch sound 0x4C.
    pub fn start_rocket(&mut self) {
        self.clear_moves();
        self.rocket = 0xFA;
        // The flames on his boots (two type-0x2F particles, `Particles::rocket_flames`).
        self.rocket_lit = true;
        self.sound(0x4C);
    }

    /// 0x4A4B70: the hover boots, 600 ticks at the lowest height.
    pub fn start_hover(&mut self) {
        self.clear_moves();
        self.hover = 600;
        self.hover_height = 0x2000;
    }

    /// 0x4A4EC0, each tick of the rocket boots: under water they lift him (to −0x300), the
    /// engine sounds (0x40), and they run down.
    fn rocket_tick(&mut self) {
        if self.rocket == 0 {
            return;
        }
        let (mode, surface) = self.water;
        if mode != 0 && surface < self.y_obj() && self.vel[1] > -0x300 {
            self.vel[1] -= 0x80;
        }
        self.sound(0x40);
        self.rocket = (self.rocket - 1).max(0);
    }

    /// 0x4A4BB0, in place of the airborne step while hovering: he eases (±0x20 a tick, at most
    /// 0x180) towards the hover height above the floor below; jump held raises it 0x400 a
    /// tick, else it sinks back. Jets every 4 ticks (particles 0x51, 0x52 rising, 0x53
    /// flickering in the last 120 ticks), sound 0x50.
    fn hover_step(&mut self, world: &World, jump_held: bool) {
        self.fall_timer = 0;
        let y = self.y_obj();
        let floor = world.floor_below(self.pos.x, self.pos.z, self.pos.y).map_or(y, |f| (f * 32.0) as i32);
        let vy = &mut self.vel[1];
        *vy = if y < floor - self.hover_height { (*vy + 0x20).min(0x180) } else { (*vy - 0x20).max(-0x180) };
        let mut jet = if jump_held {
            self.hover_height = (self.hover_height + 0x400).min(0xC000);
            1
        } else {
            self.hover_height = (self.hover_height - 0x400).max(0x2000);
            0
        };
        // The 4- and 8-tick flags (0x52F1C4 / 0x52F1C8), counted on the boots' own clock.
        let (every4, every8) = (self.hover % 4 == 0, self.hover % 8 == 0);
        if every4 {
            let emit = if self.hover < 0x78 {
                jet = 2;
                !every8
            } else {
                if every8 && jet == 1 {
                    jet = 0;
                }
                true
            };
            if emit {
                let at = self.pos_obj();
                self.effects.push((at, 0x51 + jet, 0, 0x80));
                self.effects.push((at, 0x51 + jet, 0, -0x80));
            }
        }
        self.sound(0x50);
        self.hover = (self.hover - 1).max(0);
    }

    fn next_random(&mut self) -> Option<u8> {
        let b = *self.random.get(self.random_pos)?;
        self.random_pos += 1;
        if self.random_pos > RANDOM_WRAP {
            self.random_pos = 0;
        }
        Some(b)
    }

    /// On stopping: if the floor under Buzz's centre is a drop (he's standing on an edge),
    /// teeter facing the drop (10) or with it behind him (11). Part of 0x4011D0.
    fn teeter(&self, world: &World) -> Option<u16> {
        let (x, y, z) = (self.pos.x, self.pos.y, self.pos.z);
        let drop = |px: f32, pz: f32, from: f32| world.floor_below(px, pz, from).is_some_and(|f| f - y > TEETER_DROP);
        // 0x4863A0 probes from 0x400 object units above the feet.
        if !drop(x, z, y - 32.0) {
            return None;
        }
        let (s, c) = (sin12(self.facing) as f32 / 4096.0, cos12(self.facing) as f32 / 4096.0);
        if drop(x + s * TEETER_PROBE, z + c * TEETER_PROBE, y) {
            Some(state::TEETER_FRONT)
        } else if drop(x - s * TEETER_PROBE, z - c * TEETER_PROBE, y) {
            Some(state::TEETER_BACK)
        } else {
            None
        }
    }

    /// While standing on the idle list's entry 14, one random byte a tick; 1 in 4 starts a
    /// fidget (0x1C or 0x1D, by a second byte). Part of 0x4011D0.
    fn roll_fidget(&mut self) {
        let at_entry = self.anim.as_ref().and_then(|a| a.entry()) == Some((state::IDLE, FIDGET_ENTRY));
        if !at_entry || self.state != state::IDLE {
            return;
        }
        if let Some(b) = self.next_random()
            && b & 3 == 0
        {
            let which = self.next_random().unwrap_or(0) & 1;
            self.idle_sub = state::FIDGET + which as u16;
            // Starting a fidget may come with a voice line, at most every 30 s.
            if self.voice_timer == 0 {
                self.voice_timer = IDLE_VOICE_TICKS;
                self.last_voice = if self.last_voice == IDLE_VOICE[1] { IDLE_VOICE[0] } else { IDLE_VOICE[1] };
                self.sounds.push(Sound { id: self.last_voice, voice: true });
            }
        }
    }

    /// Sets the facing (12-bit units) and makes it the respawn facing.
    pub fn set_facing(&mut self, angle: i32) {
        self.facing = angle & 0xFFF;
        self.target = self.facing;
        self.spawn_facing = self.facing;
    }

    /// 0x434090 `StartJump(vy, phase)`: launched upwards by something (a spring, a bounce),
    /// leaving the ground with the given jump phase (+0x8C; 2 = released, so a press can still
    /// double jump).
    pub fn start_jump(&mut self, vy: i32, phase: JumpPhase) {
        self.jump = phase;
        self.on_floor = false;
        self.coyote = 0;
        self.state = state::JUMP;
        self.vel[1] = vy;
        self.skid = 0;
        self.jump_start = None;
    }

    /// Feet position in object units (level units × 32), as the game keeps it.
    pub fn pos_obj(&self) -> [i32; 3] {
        self.pos.to_array().map(|v| (v * 32.0).round() as i32)
    }

    /// Doing something that stops pushing boxes, spinning and the like (0x53C828 bits other
    /// than "on the ground"): the super spin, climbing, stomping, a long-fall panic or its
    /// recovery.
    pub fn busy(&self) -> bool {
        self.charge < 0 || self.climb > 0 || self.stomp != 0 || self.fall_timer < 0 || self.fall_timer == FALL_PANIC
    }

    /// Facing in radians around the vertical axis (0 = +Z).
    pub fn yaw(&self) -> f32 {
        self.facing as f32 / 4096.0 * std::f32::consts::TAU
    }

    /// Horizontal speed in level units per second.
    pub fn horizontal_speed(&self) -> f32 {
        obj(self.vel[0]).hypot(obj(self.vel[2])) * TICKS
    }

    fn y_obj(&self) -> i32 {
        (self.pos.y * 32.0).round() as i32
    }

    /// Advances by `dt` seconds of game time in whole 60 Hz ticks; returns how many ran.
    pub fn update(&mut self, world: &World, input: Input, dt: f32) -> u32 {
        self.update_with(world, input, dt, &mut |_, _| {})
    }

    /// As `update`, running `pre_move` each tick just before Buzz moves, where 0x436220 runs the
    /// box pusher (0x433700), which steers his velocity and moves movers.
    pub fn update_with(&mut self, world: &World, input: Input, dt: f32, pre_move: &mut PreMove<'_>) -> u32 {
        let mut ticks = 0;
        self.jump_latch |= input.jump;
        self.stomp_latch |= input.stomp;
        self.circle_held = input.stomp_held;
        self.fire_latch |= input.fire;
        self.fire_held = input.fire_held;
        self.look_latch |= input.look;
        self.accum = (self.accum + dt * TICKS).min(MAX_TICKS_PER_UPDATE);
        while self.accum >= 1.0 {
            self.accum -= 1.0;
            let held = input.jump_held || self.jump_latch;
            let pressed = self.jump_latch;
            let stomp = self.stomp_latch;
            self.jump_latch = false;
            self.stomp_latch = false;
            self.tick_pad_with(world, input.move_xz, input.dpad, held, pressed, stomp, pre_move);
            ticks += 1;
        }
        ticks
    }

    /// How far the next tick has come (0..1): the time left over after the last update's
    /// ticks. The viewer draws that far between the last two ticks.
    pub fn tick_fraction(&self) -> f32 {
        self.accum.clamp(0.0, 1.0)
    }

    /// One game tick (no d-pad, jump press = held).
    pub fn tick(&mut self, world: &World, stick: [f32; 2], jump_held: bool, stomp_pressed: bool) {
        self.tick_pad(world, stick, 0, jump_held, jump_held, stomp_pressed);
    }

    /// One game tick with the raw d-pad and a jump press edge, as climbing needs them.
    pub fn tick_pad(&mut self, world: &World, stick: [f32; 2], dpad: u8, jump_held: bool, jump_pressed: bool, stomp_pressed: bool) {
        self.tick_pad_with(world, stick, dpad, jump_held, jump_pressed, stomp_pressed, &mut |_, _| {});
    }

    /// Flag 4 of +0x40: dizzy after a super spin, getting up after a long fall, or thrown by
    /// a spring. While it's set the frame loop (0x49DFE0) masks the pad to 0x309: no stick,
    /// d-pad, jump, spin, fire or L1.
    pub fn input_locked(&self) -> bool {
        (self.charge < 0 && self.charge >= SUPER_SPIN_END) || self.fall_timer < 0 || self.launched || self.frozen || self.grapple != 0
    }

    #[allow(clippy::too_many_arguments)]
    fn tick_pad_with(&mut self, world: &World, stick: [f32; 2], dpad: u8, jump_held: bool, jump_pressed: bool, stomp_pressed: bool, pre_move: &mut PreMove<'_>) {
        // The pad mask (0x49DFE0) while flag 4 is set; in first person (0x4038E0 takes the
        // buttons) Buzz can't jump or spin either.
        let locked = self.input_locked();
        // Where he was before this tick's movers moved (the creature-side scripts after the
        // last tick, this tick's script in `pre_move`).
        let tick_start = self.pos;
        if self.mantle == 0 {
            self.mantle_mover = None;
        }
        world.set_hold(self.mantle_mover);
        let (stick, dpad) = if locked { ([0.0; 2], 0) } else { (stick, dpad) };
        // Deviation (mod): moving in first person (`fp_move`) nothing is held back.
        let fpm = self.first_person != 0 && self.fp_move;
        let still = locked || (self.first_person != 0 && !fpm);
        let (jump_held, jump_pressed, stomp_pressed) = if still { (false, false, false) } else { (jump_held, jump_pressed, stomp_pressed) };
        // Deviation (mod): the bounce gait. A direction held on the ground starts a low hop by
        // itself (the jump is held while it rises, so it is not cut short); a pressed or held
        // jump is Buzz's own full jump.
        let (mut jump_held, mut jump_pressed) = (jump_held, jump_pressed);
        if self.hop_gait && !still {
            if jump_pressed || jump_held {
                self.hop_low = false;
            } else if self.on_floor && self.coyote != 0 && self.climb == 0 && stick != [0.0, 0.0] {
                (jump_held, jump_pressed, self.hop_low) = (true, true, true);
            } else if self.hop_low && self.jump == JumpPhase::Holding && self.vel[1] < 0 {
                jump_held = true;
            }
        }
        // Deviation (mod): on a skateboard only the board's moves: Space ollies; E kickflips (an
        // ollie, held to the top, that flips the board); no double jump, spin or stomp.
        let mut stomp_pressed = stomp_pressed;
        if self.skate.is_some() && !still {
            let ground = self.on_floor || self.coyote != 0;
            if stomp_pressed && ground && self.jump == JumpPhase::None {
                (jump_pressed, jump_held) = (true, true);
                self.skate_trick = 1;
            } else if self.skate_trick > 0 && self.jump == JumpPhase::Holding && self.vel[1] < 0 {
                jump_held = true;
            }
            if !ground && self.jump != JumpPhase::Holding {
                (jump_pressed, jump_held) = (false, false);
            }
            stomp_pressed = false;
        }
        if locked {
            self.fire_latch = false;
            self.fire_held = false;
            self.look_latch = false;
        }
        self.stick_pushed = stick != [0.0, 0.0];
        self.fall_speed = self.vel[1];
        if self.launched && self.on_floor {
            self.launched = false;
        }
        let y = self.y_obj();
        self.in_water = match self.water {
            (1, s) => y > s + 0x2000,
            (2 | 3, s) => y > s,
            _ => false,
        };
        let magnitude = stick[0].hypot(stick[1]).min(1.0);
        let pushing = magnitude > 0.0;
        // Movement profile.
        let mut side_decel = SIDE_DECEL;
        let mut friction = FRICTION;
        if self.coyote == 0 {
            friction = AIR_FRICTION;
        }
        if self.skid > 0 {
            self.skid -= 1;
            if pushing {
                friction = SKID_FRICTION;
                side_decel = SKID_SIDE_DECEL;
            }
        }
        // Pushing a box: top speed 0x180. In water (0x436220 with flag 0x100): swimming
        // (mode 1) 0x280 with gentle slowing; wading through concrete, slime or shallows
        // (modes 2 / 3) only 0x100.
        let mut top = MAX_SPEED;
        self.accel_now = ACCEL;
        // Floor types 4–7 (level 13's oil): little grip (0x436220 with (0x52B81C & ~3) == 4).
        // Slow to get going and slow to stop, so he slides.
        if self.slick() {
            side_decel = 0x10;
            friction = 8;
            self.accel_now = 0x14;
        }
        // Sliding (0x436220 with 0x53C818): almost no grip; he keeps pushing along his facing,
        // forwards facing downhill (10), backwards facing uphill (2). With no direction held
        // he swings round towards downhill by an eighth a tick and can't turn; held, he
        // turns slowly (cap 0x100).
        self.slide = 0;
        self.turn_cap = TURN_CAP;
        if self.slip != 0 {
            side_decel = 4;
            friction = 4;
            let d = (self.slide_dir - self.facing) & 0xFFF;
            let downhill = (d + 0x400) & 0xFFF < 0x801;
            self.accel_now = if downhill { 10 } else { 2 };
            self.slide = if downhill { 1 } else { -1 };
            if !pushing {
                let d = if d > 0x800 { d - 0x1000 } else { d };
                self.facing = (self.facing + (d >> 3)) & 0xFFF;
                self.target = self.facing;
                self.turn_cap = 0;
            } else {
                self.turn_cap = 0x100;
            }
        }
        if self.pushing {
            top = 0x180;
        }
        if self.in_water {
            match self.water.0 {
                1 => {
                    top = 0x280;
                    side_decel = 0x20;
                    friction = 8;
                    self.accel_now = 0xA;
                }
                2 | 3 => {
                    top = 0x100;
                    side_decel = 0x10;
                    friction = 8;
                    self.accel_now = 0x14;
                }
                _ => {}
            }
        }
        // Rocket boots (0x4A4F80 in place of 0x4346C0): less friction, and he keeps going.
        let rocket = self.rocket > 0;
        if rocket {
            friction = 0x20;
            side_decel = 0x80;
            self.skid = 0;
        }
        self.rocket_tick();

        self.grab_lock = (self.grab_lock - 1).max(0);
        // L1 on the ground with nothing else going on: first person (0x436220).
        if std::mem::take(&mut self.look_latch) && self.first_person == 0 && self.state_bits() & 0xF_FF7F == 1 {
            self.first_person = 3;
            self.vel = [0; 3];
            self.charge = 0;
        }
        let fire = std::mem::take(&mut self.fire_latch);
        self.laser_tick(world, fire, self.fire_held || fire);
        self.grapple_tick();
        let stomp = self.stomp_tick(world, stomp_pressed);
        self.spin_tick(stomp_pressed);
        if self.hurt_timer > 0 {
            self.hurt_timer -= 1;
        } else if self.hurt_timer < 0 {
            self.hurt_timer += 1;
        }
        self.shield = (self.shield - 1).max(0);
        if self.dying > 0 {
            self.dying -= 1;
        }
        // Movement modes in the original's order (0x436220): zip line, ledge, pole; each
        // returns 2 (it moved Buzz itself) or 1 (steer and accelerate, no gravity this tick).
        // Deviation (mod): moving in first person, the view sets where he faces; nothing
        // turns him towards a stick direction.
        if fpm {
            self.target = self.facing;
        }
        // Deviation (mod): on a skateboard he doesn't catch zip lines, ledges or poles.
        let skating = self.skate.is_some();
        let mut mode = if skating { 0 } else { self.zip_tick(world, jump_pressed, jump_held) };
        let mut steer = mode == 1;
        if mode == 0 && !skating {
            mode = self.ledge_tick(jump_held);
            steer = mode == 1;
        }
        let climb = if mode == 0 && !skating { self.climb_tick(dpad, stick, jump_pressed) } else { mode };
        let stomp = if climb == 0 && !skating { stomp | self.mantle_tick(world) } else { stomp };
        match if climb != 0 { 0 } else { stomp } {
            // On a pole, a ledge or a zip line: no gravity or ground movement this tick. Pulled
            // by the hook, its velocity alone.
            _ if climb == 2 || self.grapple == 2 => {}
            // First person (code 8 of 0x436220): gravity and slowing down only.
            0 if self.first_person != 0 && !fpm => {
                self.airborne(jump_held);
                self.accelerate(side_decel, friction, top, false);
            }
            // Deviation (mod): off a ledge or a zip line in first person: strafing.
            _ if climb == 1 && steer && fpm => self.fp_steer(stick, magnitude, top, side_decel, friction),
            // Off a ledge or a zip line: steer with the stick, accelerate, no gravity.
            _ if climb == 1 && steer => {
                let mut max = top;
                if pushing {
                    let angle = (stick[0].atan2(stick[1]) / std::f32::consts::TAU * 4096.0).round() as i32;
                    max = (max * (magnitude * 16384.0) as i32) >> 14;
                    self.turn(Some(angle & 0xFFF));
                } else {
                    self.turn(None);
                }
                self.accelerate(side_decel, friction, max, pushing);
            }
            // Just let go of a pole: steer and accelerate, no airborne step this tick.
            _ if climb == 1 => {
                let max = top;
                if !fpm {
                    self.turn(None);
                }
                self.accelerate(side_decel, friction, max, false);
            }
            0 => {
                if self.fall_timer < 0 {
                    self.fall_timer = (self.fall_timer + 1).min(0);
                }
                if self.hover > 0 {
                    self.hover_step(world, jump_held);
                } else {
                    self.airborne(jump_held);
                }
                let mut max = top;
                if let Some(sk) = self.skate.filter(|_| !rocket && !fpm) {
                    // Deviation (mod): on a skateboard.
                    self.skate_step(sk, stick, pushing);
                } else if rocket {
                    // Always thrusting at up to 0x800; the stick only steers (in first person,
                    // a mod's: the view steers).
                    if pushing && !fpm {
                        let angle = (stick[0].atan2(stick[1]) / std::f32::consts::TAU * 4096.0).round() as i32;
                        self.target = angle & 0xFFF;
                    }
                    self.rocket_turn();
                    self.accelerate(side_decel, friction, 0x800, true);
                } else if fpm {
                    // Deviation (mod): running in first person: strafing.
                    self.fp_steer(stick, magnitude, max, side_decel, friction);
                } else {
                    if pushing {
                        let angle = (stick[0].atan2(stick[1]) / std::f32::consts::TAU * 4096.0).round() as i32;
                        // Stick magnitude, 0x4000 = full (0x433F40).
                        max = (max * (magnitude * 16384.0) as i32) >> 14;
                        self.turn(Some(angle & 0xFFF));
                    } else {
                        self.turn(None);
                    }
                    self.accelerate(side_decel, friction, max, pushing);
                }
            }
            // 7: hang (no motion at all); 5: no horizontal motion.
            code => {
                self.vel[0] = 0;
                self.vel[2] = 0;
                if code & 2 != 0 {
                    self.vel[1] = 0;
                }
            }
        }

        // 0x53C5DC: after a box slides away, Buzz stands still for a few ticks.
        if self.push_lock > 0 {
            self.push_lock -= 1;
            self.vel[0] = 0;
            self.vel[2] = 0;
        }
        pre_move(self, world);
        // Standing on a mover that moved since the last tick (this tick's script, or the
        // creature-side scripts after the last one): carried with it (0x488E10).
        if self.on_floor
            && let Some((m, _)) = self.floor_mover
        {
            self.pos += world.mover_motion(m);
        }
        let motions = world.motions();
        world.clear_motion();
        if self.floating {
            if self.on_floor {
                self.floating = false;
            } else if self.charge < 0 {
                self.charge = 0;
            }
        }
        self.last_pos = self.pos;
        self.move_and_collide(world, tick_start, &motions);

        if self.on_floor {
            self.coyote = COYOTE_TICKS;
        } else if self.coyote > 0 {
            self.coyote -= 1;
        }
        // 0x434550: a type-0xD floor starts a slide; landing on anything else ends it. Then
        // (0x436220) on the floor its direction is downhill there (0x4520D0 of the floor
        // normal's x / z; straight along +z on the flat).
        // (The exe asks its coyote counter; here a tick of contact, since a steep slope's
        // contact comes and goes from tick to tick.)
        if self.slip != 0 && self.surface != Some(0xD) && self.on_floor {
            self.slip = 0;
        }
        if self.surface == Some(0xD) && self.on_floor {
            self.slip = 2;
        }
        if self.slip != 0
            && self.on_floor
            && let Some(n) = self.floor_normal
        {
            self.slide_dir = crate::boxes::angle12(n.x, n.z);
        }
        self.fall_bookkeeping();

        self.voice_timer = (self.voice_timer - 1).max(0);
        // Animation state, then the frame list. A list's 0xFE end code returns Buzz to state 0
        // and the original picks again straight away.
        for _ in 0..3 {
            self.select_state(world, pushing);
            let speed = (self.forward as f64).hypot(self.side as f64) as i32;
            let Player { anim, state, .. } = self;
            if !anim.as_mut().is_some_and(|a| a.tick(state, speed)) {
                break;
            }
            // 0xFE also clears the standing sub-state (0x50A098).
            self.idle_sub = 0;
        }
        // States that animate the whole body as one (both layers the same animation) put the
        // spin and the laser's arm down (0x4011D0).
        if self.anim.as_ref().and_then(|a| a.moves.get(self.state as usize)).is_some_and(|m| m.anim == m.base_anim) {
            self.spin = 0;
            self.laser = 0;
        }
        if let Some(a) = self.anim.as_mut() {
            let ids: Vec<u16> = a.sounds.drain(..).collect();
            for id in ids {
                self.sound(id);
            }
        }
        self.foot_effects();

        // 0x436220: more than 0x2000 object units below the lowest collision point, Buzz is
        // killed (0x4071E0 mode 4; the life goes at the respawn). This is the original's only
        // answer to falling off the collision; open sides are closed by boundary walls (kind
        // 0x101 lists, see `sweep_boundary`).
        if self.pos.y > world.lowest + 256.0 {
            self.hurt(0, 4);
        }
    }

    /// 0x4354E0: grab, climb, slide down and leave poles. Returns 0 when not on a pole, 1 on
    /// the tick Buzz lets go, 2 while climbing.
    fn climb_tick(&mut self, dpad: u8, stick: [f32; 2], jump_pressed: bool) -> i32 {
        if self.poles.is_empty() || self.stomp != 0 || self.fall_timer < 0 || self.fall_timer == FALL_PANIC {
            return 0;
        }
        let was_sliding = self.climb > 0 && self.climb & 4 != 0;
        let (x, y, z) = ((self.pos.x * 32.0) as i32, self.y_obj(), (self.pos.z * 32.0) as i32);
        let mut at = 0; // 2 = at the top
        if self.climb == 0 {
            let near = self.poles.iter().position(|p| {
                let (dx, dz) = ((x - p.pos[0]) >> 8, (z - p.pos[2]) >> 8);
                let dy = p.pos[1] - y;
                p.kind != 3 && dx * dx + dz * dz <= 0x1FF && dy >= -0x1E00 && dy <= p.length - 0x3600
            });
            let Some(i) = near else { return 0 };
            self.pole = i;
            self.climb = 8;
            self.grab_lock = 10;
            self.vel[1] = 0;
        } else if self.climb < 0 {
            // Let go: free again once he's moved away from the pole.
            let p = self.poles[self.pole];
            let (dx, dz) = ((x - p.pos[0]) >> 5, (z - p.pos[2]) >> 5);
            if dx * dx + dz * dz > 0x8400 {
                self.climb = 0;
            }
            return 0;
        } else {
            let p = self.poles[self.pole];
            let dy = p.pos[1] - y;
            if dy < -0x1E00 {
                // Slid off the bottom: fall, no double jump.
                self.climb = -1;
                self.jump = JumpPhase::Double;
                self.state = state::FALL;
                self.jump_start = None;
                return 1;
            }
            if dy >= p.length - 0x3600 {
                self.vel[1] = 0;
                at = 2;
                self.pos.y = (p.pos[1] - p.length + 0x3600) as f32 / 32.0;
            }
        }
        let p = self.poles[self.pole];
        // Hug the pole.
        self.pos.x -= (self.pos.x - p.pos[0] as f32 / 32.0) / 4.0;
        self.pos.z -= (self.pos.z - p.pos[2] as f32 / 32.0) / 4.0;
        self.vel[0] = 0;
        self.vel[2] = 0;
        if p.kind == 2 {
            // Slide pole: down only.
            self.climb = 1;
            if self.coyote != 0 {
                self.climb = -1;
                return 1;
            }
            self.vel[1] = (self.vel[1] + 0x10).min(0x800);
            self.climb |= 4;
        } else if self.climb != 8 || dpad & pad::DOWN == 0 {
            self.climb = 1;
            if dpad & pad::UP == 0 {
                if dpad & pad::DOWN == 0 {
                    if self.vel[1] > 0 {
                        self.vel[1] -= 0x40;
                    }
                    self.vel[1] = self.vel[1].max(0);
                } else {
                    if self.coyote != 0 {
                        self.climb = -1;
                        return 1;
                    }
                    // Slide down, spinning round the pole.
                    self.vel[1] = (self.vel[1] + 0x20).min(0x400);
                    self.facing += self.vel[1] / 16;
                    self.climb |= 4;
                }
            } else {
                self.on_floor = false;
                self.coyote = 0;
                if at != 2 {
                    self.vel[1] = -0x100;
                    self.climb |= 2;
                }
            }
        }
        if dpad & pad::LEFT != 0 {
            self.facing -= 0x20;
        }
        if dpad & pad::RIGHT != 0 {
            self.facing += 0x20;
        }
        if self.climb > 0 && self.climb & 4 != 0 && !was_sliding {
            // 0x4011D0 requests this every sliding tick; once per slide is enough here.
            self.sound(0x23);
        }
        self.facing &= 0xFFF;
        self.target = self.facing;
        let top_exit = at == 2 && p.kind == 1;
        if !(jump_pressed || top_exit) {
            return 2;
        }
        if !top_exit {
            if self.grab_lock != 0 {
                return 2;
            }
            // Jump off, pushed along the stick (or the facing).
            self.vel[1] = -0x400;
            let mut push = self.facing;
            if stick[0] != 0.0 || stick[1] != 0.0 {
                push = ((stick[0].atan2(stick[1]) / std::f32::consts::TAU * 4096.0).round() as i32) & 0xFFF;
                // Deviation (mod): moving in first person the view keeps his facing.
                if !(self.first_person != 0 && self.fp_move) {
                    self.facing = push;
                    self.target = self.facing;
                }
            }
            self.vel[0] = (sin12(push) * 4) / 2;
            self.vel[2] = (cos12(push) * 4) / 2;
            self.jump = JumpPhase::Holding;
        } else {
            // Over the top: a full jump straight up.
            self.vel = [0, JUMP_VY, 0];
            self.jump = JumpPhase::Released;
        }
        self.jump_start = None;
        self.state = state::JUMP;
        self.sounds.push(Sound { id: 0x19, voice: true });
        self.climb = -1;
        2
    }

    /// 0x434D20. Returns 0 to carry on normally, 5 to stop horizontal motion, 7 to hang.
    fn stomp_tick(&mut self, world: &World, pressed: bool) -> i32 {
        let blocked = self.coyote != 0 || self.fall_timer < 0 || self.fall_timer == FALL_PANIC || self.stomp != 0 || self.charge != 0 || self.spin != 0;
        let can = matches!(self.jump, JumpPhase::Holding | JumpPhase::Released) || self.state == state::DOUBLE_JUMP;
        if pressed && !blocked && can {
            self.stomp = 1;
            self.sound(0x17);
        }
        if self.stomp == 0 {
            return 0;
        }
        if self.stomp < 1 {
            self.stomp += 1;
            if self.stomp > 0 {
                self.stomp = 0;
                return 0;
            }
            if self.stomp < -STOMP_HANG {
                if !self.on_floor {
                    self.vel[1] += 0x40;
                }
                self.vel[1] = self.vel[1].min(TERMINAL_FALL);
                return 5;
            }
        } else if !self.on_floor {
            self.stomp += 1;
            if self.stomp > STOMP_HANG {
                self.vel[1] = TERMINAL_FALL;
                self.stomp = STOMP_HANG;
                return 5;
            }
            return 7;
        } else {
            // Impact (0x434D20): the swirl at his feet, particles 0x12 (mode 0xB) and 0x13
            // (mode 0xC) 0x400 up, sound 0xF, and the camera shake 0x28 (0x50A510).
            self.stomp = STOMP_RECOVERY;
            world.shake.set(0x28);
            let p = self.pos_obj();
            let at = [p[0], p[1] - 0x400, p[2]];
            self.effects.push((at, 0x12, 0xB, 0));
            self.effects.push((at, 0x13, 0xC, 0));
            self.sound(0xF);
        }
        0
    }

    /// 0x4340D0: jump start, variable height, double jump, gravity.
    fn airborne(&mut self, held: bool) {
        let y = self.y_obj();
        // In water the whole step works at a quarter scale instead of a half.
        let k = if self.in_water { 4 } else { K };
        let terminal = match (self.in_water, self.water.0) {
            (false, _) => TERMINAL_FALL,
            (true, 1) => 0x400,
            _ => 0x40,
        };
        if self.auto_hop && held && self.on_floor {
            self.jump = JumpPhase::None;
        }
        let vy = &mut self.vel[1];
        if !held {
            if self.on_floor {
                self.jump = JumpPhase::None;
            }
            if self.jump == JumpPhase::Holding {
                // Letting go while rising cuts the jump short.
                if *vy < 0 {
                    if *vy < -800 / k {
                        *vy += 0x180 / (k * k);
                    }
                    *vy = *vy / 2 - 0x100 / (k * k);
                }
                self.jump = JumpPhase::Released;
            }
            if self.jump == JumpPhase::Double {
                self.jump = JumpPhase::DoubleReleased;
            }
        } else {
            let double = self.jump == JumpPhase::Released && *vy > DOUBLE_JUMP_MAX_RISE && self.fall_timer >= 0 && self.coyote == 0;
            // A press after a second of falling without having jumped also gets one.
            let rescue = self.jump == JumpPhase::None && self.fall_timer == FALL_PANIC;
            if double || rescue {
                self.fall_timer = 0;
                *vy = match self.jump_start.map(|s| s - y) {
                    Some(h) if h > 0 => -double_jump_speed_high(h),
                    _ => -0x900 / k,
                };
                self.jump = JumpPhase::Double;
                self.state = state::DOUBLE_JUMP;
                self.sounds.push(Sound { id: 0x10, voice: false });
            }
            match self.jump {
                JumpPhase::Holding | JumpPhase::Double | JumpPhase::DoubleReleased => {
                    if self.on_floor {
                        self.jump = JumpPhase::Double;
                    } else if self.jump == JumpPhase::DoubleReleased {
                        self.jump = JumpPhase::Spent;
                    }
                }
                // Pushing a box (state bit 0x200) he can't jump.
                _ if self.coyote == 0 || self.stomp != 0 || self.fall_timer == FALL_PANIC || self.pushing => {
                    // A press that can't double jump uses it up (e.g. a third press).
                    if self.jump == JumpPhase::Released {
                        self.jump = JumpPhase::Spent;
                    }
                }
                _ => {
                    self.jump = JumpPhase::Holding;
                    self.on_floor = false;
                    self.coyote = 0;
                    self.state = state::JUMP;
                    *vy = if self.rocket > 0 {
                        -0x640
                    } else if self.hop_gait && self.hop_low {
                        // Deviation (mod): about a third of the jump's height by default (height
                        // goes as vy²); a mod's `hop_height` scales it.
                        self.hop_vy
                    } else {
                        JUMP_VY
                    } * K / k;
                    self.skid = 0;
                    self.jump_start = Some(y);
                    self.sounds.push(Sound { id: 0x19, voice: true });
                }
            }
        }
        let vy = &mut self.vel[1];
        if !self.on_floor {
            *vy += 0x100 / (k * k);
        }
        *vy = (*vy).min(terminal);
    }

    /// 0x4346C0: turn towards the stick (`stick` = its 12-bit direction, if pushed).
    fn turn(&mut self, stick: Option<i32>) {
        match stick {
            None => {
                // A short tap from standing only turns part of the way.
                if self.tap > 0 && self.tap < 0x10 && self.coyote != 0 {
                    let mut d = (self.tap_start - self.target) & 0xFFF;
                    if d > 0x800 {
                        d -= 0xFFF; // sic: the original subtracts 0xFFF
                    }
                    self.target = (self.tap_start - self.tap * d / 16) & 0xFFF;
                    self.tap = -1;
                }
                if self.forward < 0x200 && self.side.abs() < 0x200 && self.coyote != 0 {
                    self.tap = 0;
                }
            }
            Some(angle) => {
                if self.tap != -1 && self.tap < 0x10 {
                    if self.tap == 0 {
                        self.tap_start = self.facing;
                    }
                    self.tap = (self.tap + 1).min(0x10);
                }
                self.target = angle;
            }
        }
        let diff = (self.facing - self.target) & 0xFFF;
        let (amount, sign) = if diff <= 0x800 {
            (diff, -1)
        } else {
            (0x1000 - diff, 1)
        };
        if amount < SNAP_TURN || self.slip != 0 {
            self.facing += sign * amount.min(self.turn_cap) / 8;
        } else {
            // Sharp reversal: snap round; on the ground, skid (sound 0x12).
            self.facing = self.target;
            self.tap_start = self.target;
            if self.state_bits() & 0xF_F481 == 1 {
                self.skid = SKID_TICKS;
                // +0x92 = 0xFFFF: the skid plays again from its first frame.
                if let Some(a) = self.anim.as_mut() {
                    a.restart();
                }
                self.sound(0x12);
            }
        }
        self.facing &= 0xFFF;
    }

    /// 0x4A4F80's turn: towards the target by at most the cap / 8, never snapping round.
    fn rocket_turn(&mut self) {
        let diff = (self.facing - self.target) & 0xFFF;
        let (amount, sign) = if diff > 0x7FF { (0x1000 - diff, 1) } else { (diff, -1) };
        self.facing = (self.facing + sign * amount.min(TURN_CAP) / 8) & 0xFFF;
    }

    /// Deviation (mod): first-person movement: towards the stick's heading, or slowing down.
    fn fp_steer(&mut self, stick: [f32; 2], magnitude: f32, top: i32, side_decel: i32, friction: i32) {
        if magnitude > 0.0 {
            let angle = (stick[0].atan2(stick[1]) / std::f32::consts::TAU * 4096.0).round() as i32;
            self.fp_walk(angle & 0xFFF, (top as f32 * FP_WALK * magnitude) as i32);
        } else {
            self.accelerate(side_decel, friction, top, false);
        }
    }

    /// Deviation (mod): first-person walking: the velocity eases straight towards `angle` at
    /// `max` (so he strafes and backs up), the facing left to the view.
    fn fp_walk(&mut self, angle: i32, max: i32) {
        // The caps `accelerate` puts on him first: a pole's or a zip line's jump-off speed
        // (up to 0x2000) comes down to running pace at once, as it does out of first person.
        let cap = if self.launched && !self.on_floor {
            0xB80
        } else if self.rocket > 0 {
            0x800
        } else {
            MAX_FORWARD
        };
        let speed = (self.vel[0] as f32).hypot(self.vel[2] as f32);
        if speed > cap as f32 {
            let k = cap as f32 / speed;
            self.vel[0] = (self.vel[0] as f32 * k) as i32;
            self.vel[2] = (self.vel[2] as f32 * k) as i32;
        }
        let want = [sin12(angle) * max / 4096, cos12(angle) * max / 4096];
        let step = self.accel_now + FRICTION;
        for (k, w) in [(0, want[0]), (2, want[1])] {
            let v = self.vel[k];
            self.vel[k] = if v < w { (v + step).min(w) } else { (v - step).max(w) };
        }
        self.forward = 0;
        self.side = 0;
    }

    /// 0x4343D0: accelerate along the facing and bleed off sideways speed.
    /// Deviation (mod): a tick on the skateboard. A direction held turns the board towards it
    /// (carving, at most `turn` a tick) and pushes off, one push at a time, gaining speed while
    /// the foot is down; one held against the way he rolls brakes. On the ground the board
    /// grips sideways and rolls on along its facing, slowing a little; in the air he keeps his
    /// speed and turns half as fast.
    fn skate_step(&mut self, sk: Skate, stick: [f32; 2], pushing: bool) {
        let toward_zero = |v: i32, by: i32| if v < 0 { (v + by).min(0) } else { (v - by).max(0) };
        let ground = self.on_floor || self.coyote != 0;
        let [vx, _, vz] = self.vel;
        let (s, c) = (sin12(self.facing), cos12(self.facing));
        let mut fwd = (vz * c + vx * s) / 4096;
        let mut side = (vx * c - vz * s) / 4096;
        let mut brake = false;
        if pushing {
            let angle = ((stick[0].atan2(stick[1]) / std::f32::consts::TAU * 4096.0).round() as i32) & 0xFFF;
            let mut d = (angle - self.facing) & 0xFFF;
            if d > 0x800 {
                d -= 0x1000;
            }
            if d.abs() > 0x600 && fwd > 0x40 && ground {
                brake = true;
            } else {
                let rate = if ground { sk.turn } else { sk.turn / 2 };
                self.facing = (self.facing + d.clamp(-rate, rate)) & 0xFFF;
            }
        }
        self.target = self.facing;
        if !ground {
            self.skate_push = 0;
            if self.skate_trick > 0 {
                self.skate_trick = (self.skate_trick + 1).min(0x7FFF);
            }
            return;
        }
        if self.skate_trick > 3 {
            self.skate_trick = 0;
        }
        if self.skate_push > 0 {
            self.skate_push += 1;
            if self.skate_push > sk.push_ticks {
                self.skate_push = 0;
            }
        }
        if pushing && !brake && self.skate_push == 0 && fwd < sk.top {
            self.skate_push = 1;
        }
        let p = self.skate_push;
        if p > sk.push_ticks / 4 && p <= sk.push_ticks * 3 / 4 {
            fwd = (fwd + sk.push_accel).min(sk.top.max(fwd));
        }
        fwd = if brake { (fwd - 0x30).max(0) } else { toward_zero(fwd, sk.roll) };
        side = toward_zero(side, 0x100);
        // The board rolls along its (new) facing.
        let (s, c) = (sin12(self.facing), cos12(self.facing));
        self.forward = fwd;
        self.side = side;
        self.vel[0] = (side * c + fwd * s) / 4096;
        self.vel[2] = (fwd * c - side * s) / 4096;
    }

    fn accelerate(&mut self, side_decel: i32, friction: i32, max: i32, pushing: bool) {
        // Thrown: nothing slows him and the caps are 0xB80. Rocket boots: 0x800 forward,
        // accelerating 0xA0 a tick.
        let (side_decel, friction, max, fwd_max) = if self.launched && !self.on_floor {
            (0, 0, 0xB80, 0xB80)
        } else if self.rocket > 0 {
            (side_decel, friction, max, 0x800)
        } else {
            (side_decel, friction, max, MAX_FORWARD)
        };
        let accel = if self.rocket > 0 { 0xA0 } else { self.accel_now };
        let (s, c) = (sin12(self.facing), cos12(self.facing));
        let [vx, _, vz] = self.vel;
        let toward_zero = |v: i32, by: i32| if v < 0 { (v + by).min(0) } else { (v - by).max(0) };
        let side = toward_zero((vx * c - vz * s) / 4096, side_decel).clamp(-max, max);
        let mut fwd = toward_zero((vz * c + vx * s) / 4096, friction);
        // Sliding pushes along the facing by itself, backwards when facing uphill.
        let dir = if self.slide != 0 {
            self.slide
        } else {
            pushing as i32
        };
        if dir > 0 && fwd < max {
            fwd += accel + friction;
        } else if dir < 0 && fwd > -max {
            fwd -= accel + friction;
        }
        let fwd = fwd.clamp(-fwd_max, fwd_max);
        self.forward = fwd;
        self.side = side;
        self.vel[0] = (side * c + fwd * s) / 4096;
        self.vel[2] = (fwd * c - side * s) / 4096;
    }

    /// Move and collide (0x434550 → 0x484380): sweep Buzz's sphere, slide along what it hits;
    /// floor-like contacts (slopes up to 60°) set floor contact.
    fn move_and_collide(&mut self, world: &World, tick_start: Vec3, motions: &[Motion]) {
        let lift = Vec3::Y * (BODY_LIFT + BODY_RADIUS);
        let mut c = self.pos - lift;
        let mut v = Vec3::new(self.vel[0] as f32, self.vel[1] as f32, self.vel[2] as f32);
        // The velocity plus outside pushes (0x48B660), swept together as 0x482A00 does.
        let mut d = v / 32.0 + std::mem::take(&mut self.push);
        let was = self.on_floor;
        self.contact_normal = None;
        let mut floor = false;
        self.wall_mover = None;
        self.floor_mover = None;
        self.surface = None;
        let start = self.pos;
        // A surface touched from the side (0x487AB0 reads whatever Buzz hit, walls too): only
        // its harm counts here, so scripts' floor switches still see the floor alone.
        let mut side_surface: Option<u8> = None;
        for _ in 0..PASSES {
            if d.length_squared() < 1e-8 {
                break;
            }
            let Some(h) = world.sweep(c, d, BODY_RADIUS) else {
                c += d;
                break;
            };
            let len = d.length();
            let s = (h.t - SKIN / len).max(0.0);
            c += d * s;
            let n = h.normal;
            self.contact_normal = Some(n);
            // Started inside the surface: back out of it first.
            if h.depth > 0.0 {
                c += n * (h.depth + SKIN);
            } else {
                c += clearance(&h, s, d);
            }
            let rest = d * (1.0 - s);
            d = rest - n * rest.dot(n).min(0.0);
            v -= n * v.dot(n).min(0.0);
            if n.y < FLOOR_NY {
                floor = true;
                self.floor_normal = Some(n);
                self.surface = h.surface.or(self.surface);
                if let Some(m) = h.mover {
                    self.floor_mover = Some((m, n));
                }
            } else {
                if let Some(m) = h.mover {
                    self.wall_mover = Some((m, n));
                }
                side_surface = h.surface.or(side_surface);
                c += Vec3::new(n.x, 0.0, n.z) * WALL_PUSH;
                v.x *= 15.0 / 16.0;
                v.z *= 15.0 / 16.0;
            }
        }
        // Stay on the ground walking down slopes and steps.
        if !floor && was && v.y >= 0.0 {
            let down = Vec3::Y * STICK_DOWN;
            if let Some(h) = world.sweep(c, down, BODY_RADIUS)
                && h.normal.y < FLOOR_NY
            {
                let s = (h.t - SKIN / STICK_DOWN).max(0.0);
                c += down * s + if h.depth > 0.0 { h.normal * h.depth } else { clearance(&h, s, down) };
                floor = true;
                self.floor_mover = h.mover.map(|m| (m, h.normal));
                self.surface = h.surface;
            }
        }
        // Never end a tick below a floor the body passed through on the way down: a vertical
        // probe at the centre (as the original backs its sweep with the floor query 0x486520)
        // catches starts too deep inside a face, seams, and floors that moved up into Buzz.
        let (old_bottom, new_bottom) = (start.y - BODY_LIFT, c.y + BODY_RADIUS);
        if new_bottom > old_bottom
            && let Some((fy, m, surface, n)) =
                world.floor_below_full(c.x, c.z, old_bottom - FLOOR_PROBE_UP)
            && fy < new_bottom - 1.0
        {
            c.y = fy - BODY_RADIUS - SKIN;
            floor = true;
            self.surface = surface.or(self.surface);
            self.floor_normal = Some(n);
            if let Some(m) = m {
                self.floor_mover = Some((m, Vec3::NEG_Y));
            }
        }
        // A mover that rose (or tipped up) into him this tick picks him up, as 0x488E10
        // carries what it meets: with its top surface up to MOVER_PICKUP above his feet he's
        // put on it. Without this a lift whose carry he missed for a tick (contact comes and
        // goes) slid up past his feet, and the one-sided collision let him drop through it.
        if v.y >= 0.0 {
            let bottom = c.y + BODY_RADIUS;
            if let Some((fy, Some(m), surface, n)) = world.floor_below_full(c.x, c.z, bottom - MOVER_PICKUP)
                && fy < bottom - 1.0
            {
                c.y = fy - BODY_RADIUS - SKIN;
                floor = true;
                self.floor_mover = Some((m, n));
                self.floor_normal = Some(n);
                self.surface = surface.or(self.surface);
            }
        }
        // A mover that came at him this tick, seen from the mover. Where he was at the start
        // of the tick, carried as the mover moved or turned, to where he ends: swept against
        // that mover alone, a face it pushed through him stops him there, on its front (on
        // it, for a floor; shoved along, for a wall). Then, for floors, a vertical probe: his
        // carried feet were over its floor and now they're under it. The sweep tests movers
        // where they are now and only from their front, so a lift or a tipping plank rising
        // into him, a swinging girder or a lift wall coming at him, or a bobbing float he
        // stomps on, the two closing faster than the probes reach, let him through.
        for m in motions {
            let from = world.carried(m, tick_start - lift);
            if (from - c).length_squared() > MOVER_REACH * MOVER_REACH {
                continue;
            }
            // Sliding along its faces as the main sweep does. Taken only when the mover moved
            // him (he ends more than 2 units from where the main sweep left him).
            let (mut at, mut rest, mut nv) = (from, c - from, v);
            let (mut on, mut wall) = (None, None);
            for _ in 0..PASSES {
                let len = rest.length();
                if len < 1e-3 {
                    break;
                }
                let Some(h) = world.sweep_in(at, rest, BODY_RADIUS, Some(m.obj), 0) else {
                    at += rest;
                    break;
                };
                let s = (h.t - SKIN / len).max(0.0);
                at += rest * s;
                let n = h.normal;
                if h.depth > 0.0 {
                    at += n * (h.depth + SKIN);
                }
                let left = rest * (1.0 - s);
                rest = left - n * left.dot(n).min(0.0);
                nv -= n * nv.dot(n).min(0.0);
                if n.y < FLOOR_NY {
                    on = Some((h, n));
                } else {
                    wall = Some((h, n));
                }
            }
            if (at - c).length_squared() > 4.0 {
                // What else is in the way (walls, the level's bounds) still stops him.
                let d = at - c;
                c = match world.sweep(c, d, BODY_RADIUS).filter(|h| h.mover != Some(m.id(world))) {
                    Some(h) => c + d * (h.t - SKIN / d.length().max(1e-3)).max(0.0),
                    None => at,
                };
                v = nv;
                if let Some((h, n)) = on {
                    floor = true;
                    self.floor_normal = Some(n);
                    self.surface = h.surface.or(self.surface);
                    if let Some(id) = h.mover {
                        self.floor_mover = Some((id, n));
                    }
                }
                if let Some((h, n)) = wall
                    && let Some(id) = h.mover
                {
                    self.wall_mover = Some((id, n));
                }
            }
            let feet = world.carried(m, tick_start - Vec3::Y * BODY_LIFT);
            let bottom = c.y + BODY_RADIUS;
            if let Some((fy, surface, n)) = world.object_floor_below(m.obj, c.x, c.z, feet.y - FLOOR_PROBE_UP)
                && fy < bottom - 1.0
            {
                c.y = fy - BODY_RADIUS - SKIN;
                floor = true;
                self.floor_normal = Some(n);
                self.surface = surface.or(self.surface);
                if let Some(id) = world.objects.get(m.obj).map(|o| o.link as i32).filter(|&l| l != 0) {
                    self.floor_mover = Some((id - 1, n));
                }
            }
        }
        if floor && v.y > 0.0 {
            v.y = 0.0;
        }
        self.pos = c + lift;
        self.on_floor = floor;
        self.vel = [v.x.round() as i32, v.y.round() as i32, v.z.round() as i32];
        // Surfaces (0x434550): types 0-3 hurt, 16-19 kill (Buzz is put back where he was).
        let harmful = |s: &u8| matches!(s >> 2, 0 | 4);
        if let Some(s) = self.surface.filter(harmful).or(side_surface.filter(harmful))
            && self.dying == 0
        {
            match s >> 2 {
                0 if self.hurt_timer == 0 => self.hurt(0, 2),
                4 => {
                    self.hurt(0, 4);
                    self.pos = start;
                    self.on_floor = false;
                    self.coyote = 0;
                }
                _ => {}
            }
        }
    }

    /// 0x434EB0: Circle on the ground starts a spin attack (48 ticks, sound 0x11). Kept held
    /// with nothing else going on, it charges: from tick 13 the charge whine (sound 0x27) plays
    /// every tick, up to 60. Released fully charged, the super spin: 181 ticks spinning (sound
    /// 0x26 every tick, state 0x13), then 119 dizzy (sound 0x18 once, state 0x14).
    fn spin_tick(&mut self, pressed: bool) {
        if self.spin > 0 {
            self.spin -= 1;
            // Rings rising round him (types 0x16/0x17), turned by the tick.
            if self.spin > 0x14 {
                let r = self.next_random().unwrap_or(0);
                self.effects.push((self.pos_obj(), 0x16 + (r & 1), 2, ((-self.spin) & 0xF) << 7));
            }
        }
        if pressed && self.coyote != 0 && !self.busy() && self.charge == 0 && self.spin == 0 && self.skid == 0 {
            self.spin = 0x30;
            self.laser = 0;
            self.charge = 1;
            self.sound(0x11);
        }
        if self.circle_held && !self.busy() && self.charge > 0 {
            self.charge = (self.charge + 1).min(0x3C);
            if self.charge >= 0xD {
                self.sound(0x27);
            }
            return;
        }
        if self.charge < 0 {
            let was_spinning = self.charge < SUPER_SPIN_END;
            self.charge += 1;
            if self.charge < SUPER_SPIN_END {
                self.sound(0x26);
                let r = self.next_random().unwrap_or(0);
                let p = self.pos_obj();
                self.effects.push(([p[0], p[1] - 0x3000, p[2]], 0x14 + (r & 1), 2, ((-self.charge) & 0xF) * 0xC0));
            } else if was_spinning {
                self.sound(0x18);
            }
            return;
        }
        // Released: a full charge becomes the super spin.
        self.charge = if self.charge > 0x3B && !self.busy() { -SUPER_SPIN } else { 0 };
    }

    /// The state bits 0x436220 gathers at 0x53C828 each tick, as far as they are ported: 1 on
    /// the ground, 2 super spin, 4 mantle, 8 zip line, 0x10 climbing, 0x20 long fall or its
    /// landing, 0x40 stomping, 0x80 the laser, 0x200 pushing, 0x400 hanging from a ledge.
    pub fn state_bits(&self) -> u32 {
        let mut f = (self.coyote != 0) as u32;
        f |= if self.charge < 0 { 2 } else { 0 };
        f |= if self.mantle != 0 { 4 } else { 0 };
        f |= if self.zip != 0 { 8 } else { 0 };
        f |= if self.climb > 0 { 0x10 } else { 0 };
        f |= if self.fall_timer < 0 || self.fall_timer == FALL_PANIC { 0x20 } else { 0 };
        f |= if self.stomp != 0 { 0x40 } else { 0 };
        f |= if self.laser != 0 { 0x80 } else { 0 };
        // Deviation (mod): moving in first person doesn't count, so ledges, zip lines and the
        // mantle still take him.
        f |= if self.first_person != 0 && !self.fp_move { 0x100 } else { 0 };
        f |= if self.pushing { 0x200 } else { 0 };
        f |= if self.ledge > 0xF { 0x400 } else { 0 };
        f
    }

    /// 0x434990: Square raises the arm (11 ticks) and fires (sound 2); pressed again within
    /// the next 41 ticks it fires again. Held, the shot charges (whine 0x27 from tick 13);
    /// released after 64 ticks, a charged shot (sound 6). Climbing, a long fall and the like
    /// put the arm down. Shots go to `shots`, along Buzz's facing.
    fn laser_tick(&mut self, world: &World, pressed: bool, held: bool) {
        let bits = self.state_bits();
        if bits & 0xF_BE3C != 0 {
            self.laser = 0;
            self.laser_charge = 0;
        } else if self.laser == 0 {
            self.laser_charge = 0;
        }
        let mut fire = 0u8;
        if pressed && bits & 0xF_BEFE == 0 {
            self.laser_charge = 0;
            self.charge = 0;
            self.spin = 0;
            self.laser = 1;
            return;
        }
        if self.laser == 0 {
            return;
        }
        if self.laser < 0xC {
            if self.laser + 1 < 0xC {
                self.laser += 1;
                return;
            }
            fire = 1;
        } else {
            self.laser += 1;
            if !held {
                if self.laser_charge > 0x24 {
                    self.laser = 0x34;
                }
                if self.laser_charge == 0x40 {
                    fire = 2;
                }
                // Powered up, or with discs, the next press fires at once.
                self.laser_charge = if self.disc_ammo != 0 {
                    0xE
                } else if self.power != 0 {
                    6
                } else {
                    0
                };
            } else if self.disc_ammo != 0 {
                // Discs (0x434990 with 0x882964): one every 14 ticks while held.
                self.laser_charge += 1;
                if self.laser_charge > 0xD {
                    fire = 1;
                    self.laser_charge = 0;
                }
                if self.laser > 0x33 {
                    self.laser -= 0x28;
                }
            } else if self.power != 0 {
                // Rapid fire: a shot every 6 ticks while held.
                self.laser_charge += 1;
                if self.laser_charge > 5 {
                    fire = 1;
                    self.laser_charge = 0;
                }
                if self.laser > 0x33 {
                    self.laser -= 0x28;
                }
            } else {
                self.laser_charge = (self.laser_charge + 1).min(0x40);
                if pressed && bits & 0xF_BE7E == 0 {
                    if self.laser < 0x35 {
                        fire = 1;
                    } else {
                        self.laser = 0x40 - self.laser;
                    }
                } else if self.laser > 0x33 {
                    self.laser -= 0x28;
                }
                if self.laser_charge > 0xC {
                    self.sound(0x27);
                }
            }
            if self.laser > 0x3F {
                self.laser = 0;
            }
            if fire == 0 {
                return;
            }
        }
        // A normal shot with the power-up is the green one (kind 3), using up 10 of it.
        if fire == 1 && self.power != 0 {
            self.power = (self.power - 10).max(0);
            fire = 3;
        }
        self.laser = 0xC;
        // With hooks, in first person, locked on a hook point: the hook instead (0x434990).
        if self.hook_ammo != 0
            && self.first_person > 2
            && self.grapple == 0
            && let Some(point) = self.hook_target
        {
            self.fire_grapple(world, point);
            return;
        }
        let p = self.pos_obj();
        let fp = self.first_person == 4;
        if self.disc_ammo != 0 {
            // 0x4A4960: the viewer throws it (aimed in first person: the view's pitch).
            let pitch = if fp { -self.look[0] } else { 0 };
            self.disc_shots.push(Shot {
                kind: 0x47,
                yaw: self.facing,
                pitch,
                origin: [p[0], p[1] - 0x2C00, p[2]],
                first_person: fp,
            });
            return;
        }
        self.sound(if fire == 1 { 2 } else { 6 });
        let (yaw, pitch) = if fp {
            (self.look[1], -self.look[0])
        } else {
            (self.facing, 0)
        };
        self.shots.push(Shot {
            kind: fire,
            yaw,
            pitch,
            origin: [p[0], p[1] - 0x2C00, p[2]],
            first_person: fp,
        });
    }

    /// The laser's arm pose (0x4011D0): animation 0x1A on the upper body, at frame
    /// (table 0x4DF294[t / 2] · 2 + t % 2) / 2 for timer t; `table` from the exe.
    pub fn laser_pose(&self, table: &[u8]) -> Option<f32> {
        (self.laser > 0).then(|| {
            let t = self.laser as usize;
            ((t & 1) + table.get(t / 2).copied().unwrap_or(0) as usize * 2) as f32 / 2.0
        })
    }

    /// In the spinning part of the super spin (0x53C83C below −0x77).
    pub fn super_spinning(&self) -> bool {
        self.charge < SUPER_SPIN_END
    }

    /// Attacking creatures this tick (0x407440): kind 1 spinning, 5 stomping, 0 not; and the
    /// reach (400 while spinning or just after a stomp lands, else 150 level units).
    pub fn attack(&self) -> (u8, i32) {
        let spinning = self.spin > 0x14 || self.super_spinning();
        let mut reach = if spinning { 400 } else { 150 };
        let mut kind = if spinning { 1 } else { 0 };
        if self.stomp > 0 {
            kind = 5;
        }
        if self.stomp < -0x1E {
            kind = 5;
            reach = 400;
        }
        // Deviation (mod): `touch_damage`: a plain touch is a spin hit, over the mod's reach.
        if self.touch_reach > 0 && kind == 0 {
            kind = 1;
            reach = self.touch_reach;
        }
        (kind, reach)
    }

    /// 0x4071E0 `HurtBuzz(angle, mode)`: mode 1 knocks him along `angle`, 2 costs a battery
    /// (then 90 ticks of invulnerability; with none left he dies), 4 kills outright.
    pub fn hurt(&mut self, angle: i32, mode: u32) {
        if self.health < 0 || self.dying > 0 {
            return;
        }
        let mut mode = mode;
        if mode & 1 != 0 {
            self.vel[0] = sin12(angle) >> 2;
            self.vel[2] = cos12(angle) >> 2;
        }
        if mode & 2 != 0 && self.hurt_timer >= 1 {
            mode &= !2;
        } else if mode & 2 != 0 && self.shield != 0 {
            self.hurt_timer = -0x3C;
            mode &= !2;
        }
        if mode & 4 != 0 {
            self.die();
            return;
        }
        if mode & 2 != 0 {
            self.health -= 1;
            self.jump_start = None;
            self.jump = JumpPhase::DoubleReleased;
            self.vel[1] = -0x200;
            self.on_floor = false;
            self.coyote = 0;
            self.stomp = 0;
            self.spin = 0;
            self.charge = 0;
            self.skid = 0;
            if self.health < 0 {
                self.die();
            } else {
                self.hurt_timer = 0x5A;
                self.sounds.push(Sound { id: 0x1A, voice: true });
            }
        }
    }

    fn die(&mut self) {
        self.sounds.push(Sound { id: 0x15, voice: true });
        self.dying = 0x78;
        self.health = -1;
    }

    /// After the death countdown: one life fewer, full health, back at the respawn point.
    pub fn respawn(&mut self, at: Vec3, facing: i32) {
        self.lives -= 1;
        self.health = 14;
        self.dying = 0;
        self.hurt_timer = 0x5A;
        self.pos = at;
        self.vel = [0; 3];
        // 0x433D50 clears the slide (0x53C818).
        self.slip = 0;
        self.set_facing(facing);
        self.stomp = 0;
        self.spin = 0;
        self.charge = 0;
    }

    /// Fall timer, after the move (end of 0x436220).
    fn fall_bookkeeping(&mut self) {
        if self.fall_timer < 0 {
            return;
        }
        if self.vel[1] <= 0x80 || self.on_floor {
            if self.coyote == 0 {
                if self.fall_timer != FALL_PANIC {
                    self.fall_timer = 0;
                }
            } else {
                if self.fall_timer == FALL_PANIC {
                    // Landing after a long fall: stop dead, recover.
                    self.fall_timer = FALL_RECOVERY;
                    self.vel = [0; 3];
                    self.sound(0x2F);
                }
                if self.fall_timer > 0 {
                    self.fall_timer = 0;
                }
            }
        } else {
            self.fall_timer += 1;
            if self.fall_timer > FALL_PANIC_AFTER {
                // Cancels a stomp. The original requests the scream every tick; once is enough.
                if self.fall_timer != FALL_PANIC + 1 {
                    self.sound(0x16);
                }
                self.fall_timer = FALL_PANIC;
                self.stomp = 0;
            }
        }
    }

    /// The part of 0x4011D0 that picks the animation state for the moves ported so far.
    /// Not yet: states set by other systems.
    fn select_state(&mut self, world: &World, pushing: bool) {
        if self.coyote == 0 {
            self.idle_sub = 0;
            if self.state == state::TEETER_FRONT || self.state == state::TEETER_BACK {
                self.state = state::RUN;
            } else if self.state == state::JUMP {
                if self.vel[1] > 0 {
                    self.state = state::FALL;
                }
            } else if self.state == 5 {
                self.state = state::LAND;
            }
            if self.fall_timer == FALL_PANIC {
                self.state = state::FALL_PANIC;
            }
        } else {
            if self.state == state::FALL {
                self.state = state::LAND;
            }
            if self.forward < 0x200 && self.side.abs() < 0x200 && !pushing {
                if self.state == state::LAND {
                    self.idle_sub = 0;
                } else {
                    if self.idle_sub == 0 {
                        self.idle_sub = self.teeter(world).unwrap_or(state::IDLE);
                    } else if self.idle_sub == state::IDLE {
                        self.roll_fidget();
                    }
                    // No fidgeting while the laser, spin or charge is going (0x4011D0).
                    if self.idle_sub >= state::FIDGET && (self.laser > 0 || self.charge != 0 || self.spin != 0) {
                        self.idle_sub = state::IDLE;
                    }
                    self.state = self.idle_sub;
                }
            } else {
                self.idle_sub = 0;
                self.state = state::RUN;
            }
            if self.skid != 0 {
                self.state = state::SKID;
            }
        }
        // The overrides, in 0x4011D0's order.
        if self.ledge != 0 && self.state != state::DOUBLE_JUMP {
            self.state = state::LEDGE;
        }
        if self.pushing {
            self.state = state::PUSH;
        }
        if self.zip == 2 {
            self.state = state::ZIP;
        }
        // Gadgets (0x4011D0): pulled along the grappling hook's rope (0x882950 = 2, past its
        // first 10 units), hover boots running (0x882920).
        if self.grapple == 2 && self.grapple_t > 9 {
            self.state = state::GRAPPLE;
        }
        if self.hover > 0 {
            self.state = state::HOVER;
        }
        if self.slip != 0 && (self.coyote != 0 || self.state == state::RUN) {
            self.state = state::SLIDE;
        }
        if self.charge < 0 {
            self.state = if self.super_spinning() { state::SUPER_SPIN } else { state::DIZZY };
        }
        if self.climb > 0 {
            self.state = if self.climb & 4 != 0 {
                state::CLIMB_SLIDE
            } else if self.climb & 2 != 0 {
                state::CLIMB_UP
            } else {
                state::CLIMB_HANG
            };
        }
        if self.mantle != 0 {
            self.state = state::MANTLE;
        }
        if self.stomp > 0 {
            self.state = state::STOMP;
        }
        if self.stomp < -STOMP_HANG {
            self.state = state::STOMP_LAND;
        }
        if self.fall_timer < 0 {
            self.state = state::FALL_RECOVER;
        }
        // Rocket boots (0x53C5E0) ride in their own pose. Deviation (owner's request): a
        // double jump on them keeps its wings (state 8); the exe's override takes them away.
        if self.rocket > 0 && self.state != state::DOUBLE_JUMP {
            self.state = state::ROCKET;
        }
        if self.hurt_timer >= 0x44 {
            self.state = state::HURT;
        }
        if self.dying > 0 {
            self.state = state::DYING;
        }
    }

    /// 0x435F30, the mantle: falling, with nothing else going on and the ground far below
    /// (over 256 units), when the point 432 units above his feet and 171 ahead passes a flat
    /// floor's height this tick, and there is head room above him and room on the ledge (sphere
    /// sweeps), Buzz is put on the ledge (sound 0x17) and climbs up for 82 ticks (state 9),
    /// turning to face the wall. Returns 7 (no motion) while climbing.
    fn mantle_tick(&mut self, world: &World) -> i32 {
        if self.vel[1] > 0 && self.state_bits() & 0xF_FF7F == 0 {
            let feet = self.pos_obj();
            let ground = world.floor_below(self.pos.x, self.pos.z, self.pos.y);
            if ground.is_some_and(|g| (g * 32.0) as i32 - feet[1] > 0x2000) {
                let (ax, az) = (sin14(self.facing) / 3, sin14(self.facing + 0x400) / 3);
                let p = Vec3::new((feet[0] + ax) as f32 / 32.0, (feet[1] - 0x3600) as f32 / 32.0, (feet[2] + az) as f32 / 32.0);
                if let Some((f, ny)) = world.floor_near(p.x, p.z, p.y) {
                    let top = (f * 32.0) as i32 - 200;
                    let last = (self.last_pos.y * 32.0).round() as i32;
                    if ny < -15000.0 / 16384.0 && top < feet[1] - 0x3600 && last - 0x3600 <= top {
                        let base = Vec3::new((feet[0] - ax / 4) as f32 / 32.0, 0.0, (feet[2] - az / 4) as f32 / 32.0);
                        let up = world.sweep(Vec3::new(base.x, self.pos.y, base.z), Vec3::new(0.0, (top - feet[1]) as f32 / 32.0, 0.0), BODY_RADIUS);
                        let across = Vec3::new((ax + ax / 3) as f32 / 32.0, 0.0, (az + az / 3) as f32 / 32.0);
                        let room = world.sweep(Vec3::new(base.x, (f * 32.0 - 0x1838 as f32) / 32.0, base.z), across, BODY_RADIUS);
                        if up.is_none() && room.is_none() {
                            self.sound(0x17);
                            self.pos = Vec3::new((feet[0] + ax) as f32 / 32.0, top as f32 / 32.0, (feet[2] + az) as f32 / 32.0);
                            self.mantle = 0x52;
                            self.mantle_mover = world.floor_below_obj(self.pos.x, self.pos.z, self.pos.y - 10.0).and_then(|(_, m)| m);
                            if let Some(h) = world.sweep(Vec3::new(base.x, top as f32 / 32.0, base.z), across, BODY_RADIUS) {
                                self.target = (crate::boxes::angle12(h.normal.x, h.normal.z) - 0x800) & 0xFFF;
                            }
                        }
                    }
                }
            }
        }
        if self.mantle != 0 {
            let mut d = (self.facing - self.target) & 0xFFF;
            if d > 0x800 {
                d -= 0x1000;
            }
            self.facing = (self.facing - d / 16) & 0xFFF;
            self.mantle = (self.mantle - 1).max(0);
            return 7;
        }
        0
    }

    /// 0x435100: a ledge (list 60). Up to 512 units below one and within 64 of it, with
    /// nothing else going on, Buzz grabs it (sound 0x1B, state 0x1A) and for 53 ticks eases to
    /// hanging 512 below it, turning to face it (returns 2); then he pulls himself up (vy
    /// −0x600, a push along his facing, voice 0x19; returns 1) and it runs out over 16 ticks.
    fn ledge_tick(&mut self, jump_held: bool) -> i32 {
        if self.ledges.is_empty() {
            return 0;
        }
        if self.state_bits() & 0xF_FB7E != 0 {
            self.ledge = 0;
            return 0;
        }
        let p = self.pos_obj();
        if self.ledge == 0 {
            for &[a, b] in &self.ledges {
                let dy = p[1] - a[1];
                if !(dy > 0 && dy < 0x4000) {
                    continue;
                }
                let (dx, dz) = ((b[0] - a[0]) >> 5, (b[2] - a[2]) >> 5);
                let len = ((dx as f64).hypot(dz as f64)).max(1.0);
                let u = [(dx as f64 / len * 4096.0) as i32, (dz as f64 / len * 4096.0) as i32];
                let (rx, rz) = ((p[0] - a[0]) >> 5, (p[2] - a[2]) >> 5);
                let t = (rz * u[1] + rx * u[0]) >> 12;
                if t <= 0 || t > (u[1] * dz + u[0] * dx) >> 12 {
                    continue;
                }
                let (ox, oz) = (rx - (t * u[0] >> 12), rz - (t * u[1] >> 12));
                if ox * ox + oz * oz >= 0x1000 {
                    continue;
                }
                self.sound(0x1B);
                self.ledge = 0x45;
                // 0x435100 sets the state itself (+0x90 = 0x1A), so a grab from a double jump
                // (state 8, which the override leaves alone) still swings.
                self.state = state::LEDGE;
                if let Some(a) = self.anim.as_mut() {
                    a.restart();
                }
                self.ledge_at = [(t * u[0] >> 7) + a[0], a[1] + 0x4000, (t * u[1] >> 7) + a[2]];
                self.ledge_facing = (crate::boxes::angle12(u[0] as f32, u[1] as f32) + 0x400) & 0xFFF;
                if ((self.ledge_facing - self.facing) + 0x400) & 0xFFF > 0x800 {
                    self.ledge_facing = (self.ledge_facing - 0x800) & 0xFFF;
                }
                break;
            }
            if self.ledge == 0 {
                return 0;
            }
        }
        let mut out = 0;
        let before = self.ledge;
        self.ledge -= 1;
        if before > 0xF && self.ledge < 0x10 {
            // Pull up.
            self.jump_start = None;
            self.vel[1] = -0x600;
            self.vel[0] = sin14(self.facing) >> 1;
            self.vel[2] = sin14(self.facing + 0x400) >> 1;
            if !jump_held {
                self.jump = JumpPhase::Released;
            }
            self.sounds.push(Sound { id: 0x19, voice: true });
            out = 1;
        }
        if self.ledge >= 0 {
            if self.ledge < 0x10 {
                return out;
            }
            let at = self.ledge_at;
            let q = |v: i32, to: i32| v - ((v - to) >> 4);
            let np = [q(p[0], at[0]), q(p[1], at[1]), q(p[2], at[2])];
            self.pos = Vec3::from(np.map(|v| v as f32 / 32.0));
            self.vel = [0; 3];
            let mut d = (self.facing - self.ledge_facing) & 0xFFF;
            if d > 0x7FF {
                d -= 0x1000;
            }
            self.facing = (self.facing - d / 16) & 0xFFF;
            self.target = self.facing;
            return 2;
        }
        if self.state == state::LEDGE {
            self.state = state::FALL;
        }
        self.ledge = 0;
        out
    }

    /// 0x4359D0: zip lines (list 62). Falling with nothing else going on, below a line by
    /// 0–624 units and within 90 of it (and over 200 from its end), Buzz is held under it until
    /// he drops to 496 below, then rides it (sound 0x23, state 0x11), speeding up by 1 a tick to
    /// 0x30, turning along it (returns 2). At its end or on a jump press (not in the first 10
    /// ticks) he lets go with vy −0x5C0 and his speed along his facing (returns 1); 30 ticks
    /// pass before the next grab.
    fn zip_tick(&mut self, _world: &World, jump_pressed: bool, jump_held: bool) -> i32 {
        if self.zips.is_empty() {
            return 0;
        }
        self.zip_lock = (self.zip_lock - 1).max(0);
        let p = self.pos_obj();
        if self.state_bits() & 0xF_FF7F == 0 && self.zip_lock == 0 {
            for (k, &[a, b]) in self.zips.iter().enumerate() {
                let within = |v: i32, lo: i32, hi: i32, pad_lo: i32, pad_hi: i32| {
                    let (l, h) = (lo.min(hi), lo.max(hi));
                    v >= l - pad_lo && v <= h + pad_hi
                };
                if !within(p[0], a[0], b[0], 0x800, 0x800) || !within(p[2], a[2], b[2], 0x800, 0x800) || !within(p[1], a[1], b[1], 0x1000, 0x3E00) {
                    continue;
                }
                let (dx, dy, dz) = ((b[0] - a[0]) >> 5, b[1] - a[1], (b[2] - a[2]) >> 5);
                let (rx, rz) = ((p[0] - a[0]) >> 5, (p[2] - a[2]) >> 5);
                let (r, d) = if rx.abs() < rz.abs() { (rz, dz) } else { (rx, dx) };
                if d == 0 {
                    continue;
                }
                let wy = r * (dy >> 5) / d;
                let ox = ((a[0] - p[0]) >> 5) + r * dx / d;
                let oz = ((a[2] - p[2]) >> 5) + r * dz / d;
                let below = (wy + 0x1F0) * 0x20 - p[1] + a[1];
                if ox * ox + oz * oz < 0x2000 && below > -0x1000 && below < 0x3E00 {
                    let v = [dx as f64, (dy >> 5) as f64, dz as f64];
                    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1.0);
                    let len = n as i32;
                    let at = ((r as f64 / d as f64) * n) as i32;
                    if len - at > 199 {
                        self.zip = 1;
                        self.zip_idx = k;
                        self.zip_v = wy * 0x20 + a[1];
                        self.zip_dir = v.map(|c| (c / n * 4096.0) as i32);
                        self.zip_len = len;
                        self.zip_at = at;
                        break;
                    }
                }
            }
        }
        if self.zip == 1 {
            if (self.zip_v - p[1]) + 0x3E00 < 0 {
                self.zip = 2;
                self.zip_v = 0;
                self.grab_lock = 10;
            } else {
                self.vel[0] = 0;
                self.vel[2] = 0;
                return 0;
            }
        }
        if self.zip == 2 {
            self.sound(0x23);
            let [a, _] = self.zips[self.zip_idx];
            self.zip_v = (self.zip_v + 1).min(0x30);
            let np = [
                (self.zip_at * self.zip_dir[0] >> 7) + a[0],
                (self.zip_at * self.zip_dir[1] >> 7) + 0x3E00 + a[1],
                (self.zip_at * self.zip_dir[2] >> 7) + a[2],
            ];
            self.pos = Vec3::from(np.map(|v| v as f32 / 32.0));
            self.vel = [0; 3];
            let mut d = (self.facing - crate::boxes::angle12(self.zip_dir[0] as f32, self.zip_dir[2] as f32)) & 0xFFF;
            if d > 0x7FF {
                d -= 0x1000;
            }
            self.facing = (self.facing - (d >> 3) / 2) & 0xFFF;
            self.target = self.facing;
            self.zip_at += self.zip_v;
            if self.zip_at < self.zip_len && (!jump_pressed || self.grab_lock != 0) {
                return 2;
            }
            self.zip = 0;
            self.zip_lock = 0x1E;
            self.vel[0] = (sin14(self.facing) >> 5) * self.zip_v;
            self.vel[2] = (sin14(self.facing + 0x400) >> 5) * self.zip_v;
            self.vel[1] = -0x5C0;
            self.jump = JumpPhase::Holding;
            self.jump_start = None;
            self.on_floor = false;
            self.coyote = 0;
            self.state = state::FALL;
            if jump_held {
                self.sounds.push(Sound { id: 0x19, voice: true });
            }
            return 1;
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Batch, GpuVertex};

    /// `near_box` walks the grid in place: the same triangles, in the same order, as
    /// collecting the cells and dropping repeats with a set (how it was written before).
    #[test]
    fn near_box_matches_collecting_with_a_set() {
        // A small fixed generator: triangles from a few units up to several cells wide, some
        // at negative coordinates (cells below zero).
        let mut seed = 0x1234_5678u32;
        let mut next = |lo: f32, hi: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            lo + (hi - lo) * (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let mut tris = Vec::new();
        for _ in 0..600 {
            let a = Vec3::new(next(-6000.0, 6000.0), next(-500.0, 500.0), next(-6000.0, 6000.0));
            let size = if next(0.0, 1.0) < 0.2 { 4000.0 } else { 300.0 };
            let b = a + Vec3::new(next(-size, size), next(-50.0, 50.0), next(-size, size));
            let c = a + Vec3::new(next(-size, size), next(-50.0, 50.0), next(-size, size));
            tris.push([a, b, c]);
        }
        let world = World::from_triangles(tris);
        for _ in 0..400 {
            let p = Vec3::new(next(-7000.0, 7000.0), 0.0, next(-7000.0, 7000.0));
            let r = Vec3::new(next(0.0, 3000.0), 100.0, next(0.0, 3000.0));
            let (lo, hi) = (p - r, p + r);
            let mut want = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for cx in cell(lo.x)..=cell(hi.x) {
                for cz in cell(lo.z)..=cell(hi.z) {
                    if let Some(v) = world.grid.get(&(cx, cz)) {
                        want.extend(v.iter().copied().filter(|i| seen.insert(*i)));
                    }
                }
            }
            let got: Vec<u32> = world.near_box(lo, hi).collect();
            assert_eq!(got, want, "box {lo:?}..{hi:?}");
        }
    }

    #[test]
    fn tilted_mover_matches_rendered_special_rotation() {
        for angles in [[0, 0x961, -0x1C0], [0, 0xB4A, 0x1C0], [137, 591, -240]] {
            let instance = crate::formats::ngn::Instance {
                pos: [0.; 3], rot: angles.map(|v| ((v as u32) << 4) & 0xFFFF),
                scale: [1.; 3], mesh: 0, flags: 0,
            };
            let render = crate::scene::instance_matrix(&instance);
            for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                let expected = Vec3::from_array(std::array::from_fn(|j|
                    axis.x * render[0][j] + axis.y * render[1][j] + axis.z * render[2][j]));
                let collision = turn_by(&turn_matrix(angles), axis);
                assert!((expected - collision).length() < 0.00001,
                    "angles {angles:?}: render {expected:?}, collision {collision:?}");
            }
        }
    }
    fn v(x: f32, y: f32, z: f32) -> GpuVertex {
        GpuVertex { pos: [x, y, z], uv: [0.0; 2], color: [0; 4] }
    }

    /// A 4000×4000 floor at y = 0 with a wall at x = 1000.
    fn room() -> World {
        let floor = [v(-2000., 0., -2000.), v(2000., 0., -2000.), v(2000., 0., 2000.), v(-2000., 0., -2000.), v(2000., 0., 2000.), v(-2000., 0., 2000.)];
        let wall = [v(1000., 0., -2000.), v(1000., -1000., -2000.), v(1000., -1000., 2000.), v(1000., 0., -2000.), v(1000., -1000., 2000.), v(1000., 0., 2000.)];
        World::from_batches(&[Batch { vertices: floor.iter().chain(&wall).copied().collect(), ..Default::default() }])
    }

    fn landed(w: &World) -> Player {
        let mut p = Player::new(Vec3::ZERO);
        for _ in 0..10 {
            p.tick(w, [0.0; 2], false, false);
        }
        assert!(p.on_floor && p.coyote == COYOTE_TICKS);
        p
    }

    /// Holding Circle charges the spin (whine from tick 13); released full, the super spin
    /// runs 181 ticks, then 119 dizzy.
    #[test]
    fn held_spin_charges_into_a_super_spin() {
        let w = room();
        let mut p = landed(&w);
        let input = |stomp, held| Input { stomp, stomp_held: held, ..Default::default() };
        p.update(&w, input(true, true), 1.0 / 60.0);
        assert_eq!((p.spin, p.charge), (0x30, 2));
        p.sounds.clear();
        for _ in 0..70 {
            p.update(&w, input(false, true), 1.0 / 60.0);
        }
        assert_eq!(p.charge, 0x3C);
        assert!(p.sounds.iter().filter(|s| s.id == 0x27).count() > 50, "no charge whine");
        p.update(&w, input(false, false), 1.0 / 60.0);
        assert_eq!(p.charge, -SUPER_SPIN);
        assert!(p.super_spinning() && p.attack().0 == 1);
        assert_eq!(p.state, state::SUPER_SPIN);
        for _ in 0..181 {
            p.update(&w, input(false, false), 1.0 / 60.0);
        }
        assert!(!p.super_spinning() && p.charge < 0);
        assert_eq!(p.state, state::DIZZY);
        // Dizzy, the stick and the buttons do nothing (the pad mask while flag 4 is set).
        assert!(p.input_locked());
        let at = p.pos;
        for _ in 0..30 {
            p.update(&w, Input { move_xz: [0.0, 1.0], jump: true, jump_held: true, ..Default::default() }, 1.0 / 60.0);
        }
        assert!((p.pos - at).length() < 1.0 && p.on_floor, "moved while dizzy");
        for _ in 0..89 {
            p.update(&w, input(false, false), 1.0 / 60.0);
        }
        assert_eq!(p.charge, 0);
        // A quick tap is one spin, no charge.
        let mut q = landed(&w);
        q.update(&w, input(true, true), 1.0 / 60.0);
        q.update(&w, input(false, false), 1.0 / 60.0);
        assert_eq!(q.charge, 0);
        assert!(q.spin > 0);
    }

    /// A floor at 0 and a block from x = 1000 whose top is 900 up.
    fn ledge_world(top: f32) -> World {
        let q = |a: Vec3, b: Vec3, c: Vec3, d: Vec3| [[a, b, c], [a, c, d]];
        let mut tris = Vec::new();
        tris.extend(q(Vec3::new(-3000., 0., -3000.), Vec3::new(1000., 0., -3000.), Vec3::new(1000., 0., 3000.), Vec3::new(-3000., 0., 3000.)));
        tris.extend(q(Vec3::new(1000., 0., -3000.), Vec3::new(1000., -top, -3000.), Vec3::new(1000., -top, 3000.), Vec3::new(1000., 0., 3000.)));
        tris.extend(q(Vec3::new(1000., -top, -3000.), Vec3::new(4000., -top, -3000.), Vec3::new(4000., -top, 3000.), Vec3::new(1000., -top, 3000.)));
        World::from_triangles(tris)
    }

    /// A floor at 0, 40000 units across.
    fn flat_world() -> World {
        let (a, b, c, d) = (Vec3::new(-20000., 0., -20000.), Vec3::new(20000., 0., -20000.), Vec3::new(20000., 0., 20000.), Vec3::new(-20000., 0., 20000.));
        World::from_triangles(vec![[a, b, c], [a, c, d]])
    }

    /// Deviation (mod): with `touch_reach` set, standing still counts as a spin hit.
    #[test]
    fn touch_reach_makes_a_plain_touch_a_spin_hit() {
        let mut p = Player::new(Vec3::ZERO);
        assert_eq!(p.attack(), (0, 150));
        p.touch_reach = 900;
        assert_eq!(p.attack(), (1, 900));
    }

    /// Deviation (mod): a mod's `hop_height` = 4 doubles the launch speed and gives about four
    /// times the default hop's height.
    #[test]
    fn hop_height_scales_with_launch_speed_squared() {
        let w = flat_world();
        let peak = |vy: i32| {
            let mut p = Player::new(Vec3::ZERO);
            p.hop_gait = true;
            p.hop_vy = vy;
            (0..10).for_each(|_| p.tick(&w, [0.0; 2], false, false));
            let mut top = 0.0f32;
            for _ in 0..200 {
                p.tick_pad(&w, [0.0, 1.0], pad::UP, false, false, false);
                top = top.max(-p.pos.y);
            }
            top
        };
        let (low, high) = (peak(HOP_VY), peak(HOP_VY * 2));
        println!("hop peaks: default {low:.1}, x4 {high:.1}");
        assert!((3.5..4.5).contains(&(high / low)), "x4 hop {high} vs {low}");
    }

    /// Deviation (mod): the Tin Man's bounce gait. Holding forward on flat ground hops on
    /// every landing and makes headway; the hop is well under a normal jump; Space is the
    /// normal jump; with no direction he stands still.
    #[test]
    fn hop_gait_bounces_forward_and_space_still_jumps_full() {
        let w = flat_world();
        let settle = |p: &mut Player| (0..10).for_each(|_| p.tick(&w, [0.0; 2], false, false));
        let mut p = Player::new(Vec3::ZERO);
        p.hop_gait = true;
        settle(&mut p);
        let (start, mut landings, mut peak, mut air, mut longest, mut was_air) = (p.pos.z, 0, 0.0f32, 0, 0, false);
        for _ in 0..600 {
            p.tick_pad(&w, [0.0, 1.0], pad::UP, false, false, false);
            peak = peak.max(-p.pos.y);
            if p.on_floor {
                landings += was_air as i32;
                longest = longest.max(air);
                air = 0;
            } else {
                air += 1;
            }
            was_air = !p.on_floor;
        }
        assert!(landings >= 8, "{landings} landings in 10 s");
        assert!((p.pos.z - start).abs() > 200.0, "moved {}", p.pos.z - start);
        println!("hop gait: peak {peak:.1}, longest airtime {longest} ticks, {landings} landings");
        // A normal pressed jump on the same floor, for comparison.
        let mut q = Player::new(Vec3::ZERO);
        settle(&mut q);
        let (mut full, mut full_air) = (0.0f32, 0);
        for i in 0..200 {
            q.tick_pad(&w, [0.0; 2], 0, i < 40, i == 0, false);
            full = full.max(-q.pos.y);
            if !q.on_floor {
                full_air += 1;
            }
        }
        println!("normal jump: peak {full:.1}, airtime {full_air} ticks");
        assert!(peak < full * 0.5, "hop peak {peak} vs jump {full}");
        // Space gives Buzz's own jump even with the gait on.
        let mut g = Player::new(Vec3::ZERO);
        g.hop_gait = true;
        settle(&mut g);
        let mut gpeak = 0.0f32;
        for i in 0..200 {
            g.tick_pad(&w, [0.0; 2], 0, i < 40, i == 0, false);
            gpeak = gpeak.max(-g.pos.y);
        }
        assert!((gpeak - full).abs() < 0.5, "Space jump {gpeak} vs {full}");
        // No direction: still.
        let z = g.pos.z;
        for _ in 0..60 {
            g.tick_pad(&w, [0.0; 2], 0, false, false, false);
        }
        assert!(g.on_floor && (g.pos.z - z).abs() < 0.01);
    }

    /// Rocket boots: with the stick let go he still charges forward, past his normal top
    /// speed, until the 250 ticks run out; then he slows to a stop.
    #[test]
    fn rocket_boots_charge_forward_and_run_out() {
        let w = flat_world();
        let mut p = Player::new(Vec3::ZERO);
        for _ in 0..5 {
            p.tick(&w, [0.0; 2], false, false);
        }
        p.start_rocket();
        assert!(p.sounds.iter().any(|s| s.id == 0x4C));
        for _ in 0..60 {
            p.tick(&w, [0.0; 2], false, false);
        }
        assert!(p.forward > MAX_FORWARD, "forward {:#x}", p.forward);
        for _ in 0..200 {
            p.tick(&w, [0.0; 2], false, false);
        }
        assert_eq!(p.rocket, 0);
        for _ in 0..120 {
            p.tick(&w, [0.0; 2], false, false);
        }
        assert_eq!(p.forward, 0);
    }

    /// Hover boots: he rises off the floor to the hover height, higher with jump held, and
    /// settles back down when the 600 ticks are up.
    #[test]
    fn hover_boots_hold_him_above_the_floor() {
        let w = flat_world();
        let mut p = Player::new(Vec3::ZERO);
        for _ in 0..5 {
            p.tick(&w, [0.0; 2], false, false);
        }
        p.start_hover();
        for _ in 0..120 {
            p.tick(&w, [0.0; 2], false, false);
        }
        let low = -p.y_obj();
        assert!(low > 0x1000, "hovering at {low:#x}");
        for _ in 0..120 {
            p.tick(&w, [0.0; 2], true, false);
        }
        assert!(-p.y_obj() > low + 0x4000, "jump raises him: {:#x}", -p.y_obj());
        for _ in 0..600 {
            p.tick(&w, [0.0; 2], false, false);
        }
        assert_eq!(p.hover, 0);
        assert!(p.on_floor);
    }

    /// Wading through concrete or slime (water mode 2, feet below its surface) he runs at
    /// most 0x100, under a third of his normal top speed.
    #[test]
    fn wading_caps_his_speed() {
        let w = flat_world();
        let mut p = Player::new(Vec3::ZERO);
        p.water = (2, -0x800);
        for _ in 0..120 {
            p.tick(&w, [0.0, 1.0], false, false);
        }
        // Under the cap a whole step (0x14 + friction 8) is added, so it settles just over.
        assert!(p.forward <= 0x100 + 0x1C && p.forward > 0xC0, "forward {:#x}", p.forward);
        p.water = (0, 0);
        for _ in 0..120 {
            p.tick(&w, [0.0, 1.0], false, false);
        }
        assert!(p.forward > 0x300, "forward {:#x}", p.forward);
    }

    /// Deviation (mod): `fp_move`: in first person the stick walks him (sideways here) and the
    /// facing stays the view's; without it he stands still, as the original.
    #[test]
    fn first_person_walks_only_with_fp_move() {
        let w = flat_world();
        for fp_move in [false, true] {
            let mut p = Player::new(Vec3::ZERO);
            for _ in 0..5 {
                p.tick(&w, [0.0; 2], false, false);
            }
            p.first_person = 4;
            p.fp_move = fp_move;
            let (start, facing) = (p.pos, p.facing);
            for _ in 0..60 {
                p.tick(&w, [1.0, 0.0], false, false);
            }
            let d = p.pos - start;
            if fp_move {
                assert!(d.x > 100.0 && d.z.abs() < 5.0, "moved {d:?}");
                assert_eq!(p.facing, facing);
            } else {
                assert!(d.x.abs() + d.z.abs() < 1.0, "moved {d:?}");
            }
            // The view isn't pulled round by the stick.
            assert_eq!(p.target, p.facing);
            // Space: only walking in first person jumps.
            let y = p.pos.y;
            p.tick(&w, [0.0; 2], true, true);
            for _ in 0..10 {
                p.tick(&w, [0.0; 2], true, false);
            }
            assert_eq!(p.pos.y < y - 20.0, fp_move, "{fp_move}: y {} from {y}", p.pos.y);
            assert_ne!(p.first_person, 0);
        }
    }

    /// The grappling hook: fired in first person at a locked hook point, it flies out, pulls
    /// him in and puts him on the point (0xC0 above it, less the 0x1600 hand), using a hook.
    #[test]
    fn grappling_hook_pulls_him_to_the_point() {
        let w = flat_world();
        let mut p = Player::new(Vec3::ZERO);
        for _ in 0..5 {
            p.tick(&w, [0.0; 2], false, false);
        }
        p.first_person = 4;
        p.hook_ammo = 1;
        let point = [2000, -1500, 300];
        p.hook_target = Some(point);
        p.update(&w, Input { fire: true, fire_held: true, ..Default::default() }, 1.0 / 60.0);
        let mut fired = false;
        let mut landed = None;
        for _ in 0..400 {
            p.update(&w, Input::default(), 1.0 / 60.0);
            fired |= p.grapple != 0;
            if fired && p.grapple == 0 && landed.is_none() {
                landed = Some(p.pos);
            }
        }
        assert!(fired, "the hook went");
        let at = landed.expect("he arrived");
        // Placed on the point, then that tick's gravity step (2 units).
        assert!((at - Vec3::new(2000.0, -1516.0, 300.0)).length() < 4.0, "landed at {at:?}");
        assert_eq!(p.hook_ammo, 0);
    }

    /// Jumping up against a high ledge, Buzz's hands catch its top on the way down: he is put
    /// on it and climbs up (0x435F30); a low one he just lands on.
    #[test]
    fn mantle_climbs_onto_a_high_ledge() {
        let w = ledge_world(800.0);
        let mut p = Player::new(Vec3::new(800.0, 0.0, 0.0));
        for _ in 0..10 {
            p.tick(&w, [0.0; 2], false, false);
        }
        p.set_facing(0x400);
        let (mut caught, mut peak) = (false, 0.0f32);
        for i in 0..200 {
            let jump = (i < 12) || (30..42).contains(&i);
            p.update(&w, Input { move_xz: [1.0, 0.0], jump: i == 0 || i == 30, jump_held: jump, ..Default::default() }, 1.0 / 60.0);
            caught |= p.mantle > 0;
            peak = peak.min(p.pos.y);
        }
        eprintln!("peak {peak}, end {:?}, caught {caught}", p.pos);
        assert!(caught, "no mantle (peak {peak})");
        assert!((p.pos.y + 800.0).abs() < 20.0 && p.pos.x > 1000.0, "not on the ledge: {:?}", p.pos);
    }

    /// Deviation (mod): moving in first person (`fp_move`), the mantle still takes him onto a
    /// high ledge, and he stays in first person.
    #[test]
    fn first_person_mantles_onto_a_high_ledge() {
        let w = ledge_world(800.0);
        let mut p = Player::new(Vec3::new(800.0, 0.0, 0.0));
        for _ in 0..10 {
            p.tick(&w, [0.0; 2], false, false);
        }
        p.set_facing(0x400);
        p.first_person = 4;
        p.fp_move = true;
        let mut caught = false;
        for i in 0..200 {
            let jump = (i < 12) || (30..42).contains(&i);
            p.update(&w, Input { move_xz: [1.0, 0.0], jump: i == 0 || i == 30, jump_held: jump, ..Default::default() }, 1.0 / 60.0);
            caught |= p.mantle > 0;
        }
        assert!(caught, "no mantle");
        assert!((p.pos.y + 800.0).abs() < 20.0 && p.pos.x > 1000.0, "not on the ledge: {:?}", p.pos);
        assert_eq!(p.first_person, 4);
    }

    fn skater() -> (World, Player) {
        let w = flat_world();
        // At one edge of the flat world, facing across it (+Z).
        let mut p = Player::new(Vec3::new(0.0, 0.0, -19000.0));
        for _ in 0..5 {
            p.tick(&w, [0.0; 2], false, false);
        }
        p.skate = Some(Skate { top: 0x700, push_accel: 0x30, roll: 3, turn: 0x28, push_ticks: 50 });
        (w, p)
    }

    /// Deviation (mod): on a skateboard, holding forward pushes off again and again up to the
    /// top speed, faster than he runs; let go, he rolls on and slows only a little; held
    /// back, he brakes, then turns round.
    #[test]
    fn skate_pushes_rolls_and_brakes() {
        let (w, mut p) = skater();
        assert_eq!(p.facing, 0);
        for _ in 0..12 {
            p.tick(&w, [0.0, 1.0], false, false);
        }
        assert!(p.skate_push > 0, "pushing off");
        for _ in 0..200 {
            p.tick(&w, [0.0, 1.0], false, false);
        }
        assert!(p.vel[2] > MAX_FORWARD && p.vel[2] <= 0x700, "top speed {:?}", p.vel);
        assert!(p.vel[0].abs() < 4, "rolls along its facing {:?}", p.vel);
        let top = p.vel[2];
        for _ in 0..60 {
            p.tick(&w, [0.0; 2], false, false);
        }
        assert!(p.vel[2] < top && p.vel[2] > top - 0x200, "rolls on {} -> {}", top, p.vel[2]);
        assert_eq!(p.skate_push, 0);
        // Braking takes him down to a crawl without turning him; held on, he turns round.
        let mut ticks = 0;
        while p.vel[2] > 0x40 && ticks < 100 {
            p.tick(&w, [0.0, -1.0], false, false);
            ticks += 1;
        }
        assert!(ticks < 45, "braked in {ticks} ticks");
        assert_eq!(p.facing, 0, "braking doesn't turn him round");
        for _ in 0..60 {
            p.tick(&w, [0.0, -1.0], false, false);
        }
        assert_eq!(p.facing, 0x800, "turned round");
    }

    /// Deviation (mod): the board turns towards the stick at most `turn` a tick, and the
    /// speed turns with it (no sliding sideways).
    #[test]
    fn skate_carves() {
        let (w, mut p) = skater();
        for _ in 0..120 {
            p.tick(&w, [0.0, 1.0], false, false);
        }
        let speed = p.vel[2];
        p.tick(&w, [1.0, 0.0], false, false);
        assert_eq!(p.facing, 0x28);
        for _ in 0..30 {
            p.tick(&w, [1.0, 0.0], false, false);
        }
        assert_eq!(p.facing, 0x400, "turned a quarter");
        assert!(p.vel[0] > speed / 2 && p.vel[2].abs() < 0x40, "the speed turned with him {:?}", p.vel);
    }

    /// Deviation (mod): on the board E is a kickflip: a full jump (held to the top by itself)
    /// marked as a trick until he lands; Space in the air does nothing (no double jump) and E
    /// neither spins nor stomps.
    #[test]
    fn skate_kickflip_and_no_double_jump() {
        let (w, mut p) = skater();
        let mut held = skater().1;
        held.tick(&w, [0.0; 2], true, false);
        let mut flip = skater().1;
        // E pressed for one tick only.
        flip.tick_pad(&w, [0.0; 2], 0, false, false, true);
        assert_eq!(flip.skate_trick, 2);
        let (mut top_held, mut top_flip) = (0.0f32, 0.0f32);
        for _ in 0..30 {
            held.tick(&w, [0.0; 2], true, false);
            flip.tick_pad(&w, [0.0; 2], 0, false, false, false);
            top_held = top_held.min(held.pos.y);
            top_flip = top_flip.min(flip.pos.y);
        }
        assert!((top_held - top_flip).abs() < 1.0, "a kickflip goes as high as a held ollie: {top_held} {top_flip}");
        assert!(flip.skate_trick > 0 && flip.spin == 0 && flip.stomp == 0);
        // A second press in the air: no double jump.
        p.tick(&w, [0.0; 2], true, false);
        for _ in 0..12 {
            p.tick(&w, [0.0; 2], false, false);
        }
        let vy = p.vel[1];
        p.tick(&w, [0.0; 2], true, false);
        assert!(p.vel[1] >= vy, "no double jump {} -> {}", vy, p.vel[1]);
        assert_ne!(p.jump, JumpPhase::Double);
        for _ in 0..120 {
            flip.tick_pad(&w, [0.0; 2], 0, false, false, false);
        }
        assert!(flip.on_floor && flip.skate_trick == 0, "landed, trick over");
    }

    /// Deviation (mod): Space is an ollie (Buzz's jump); in the air he keeps his speed.
    #[test]
    fn skate_ollie_keeps_speed() {
        let (w, mut p) = skater();
        for _ in 0..120 {
            p.tick(&w, [0.0, 1.0], false, false);
        }
        let speed = p.vel[2];
        p.tick(&w, [0.0; 2], true, false);
        let mut air = 0;
        for _ in 0..120 {
            p.tick(&w, [0.0; 2], true, false);
            if p.on_floor {
                break;
            }
            air += 1;
            assert!(p.vel[2] >= speed - 0x10, "speed in the air {:?}", p.vel);
        }
        assert!(air > 20 && p.on_floor, "jumped and landed after {air} ticks");
    }

    /// Deviation (mod): moving in first person, a jump-off speed far over running pace (a
    /// pole's 0x2000) comes down to it at once, as out of first person, and the view's facing
    /// stays.
    #[test]
    fn first_person_jump_off_speed_is_capped() {
        let w = flat_world();
        let mut p = Player::new(Vec3::ZERO);
        for _ in 0..5 {
            p.tick(&w, [0.0; 2], false, false);
        }
        p.first_person = 4;
        p.fp_move = true;
        p.vel = [0x2000, -0x400, 0];
        p.on_floor = false;
        p.coyote = 0;
        let facing = p.facing;
        p.tick(&w, [1.0, 0.0], false, false);
        assert!(p.vel[0] <= MAX_FORWARD && p.vel[0] > 0x200, "vel {:?}", p.vel);
        assert_eq!(p.facing, facing);
    }

    /// Deviation (mod): moving in first person, the hook pulls him in without leaving it.
    #[test]
    fn first_person_hook_pull_keeps_the_view() {
        let w = flat_world();
        let mut p = Player::new(Vec3::ZERO);
        for _ in 0..5 {
            p.tick(&w, [0.0; 2], false, false);
        }
        p.first_person = 4;
        p.fp_move = true;
        p.hook_ammo = 1;
        p.hook_target = Some([2000, -1500, 300]);
        p.update(&w, Input { fire: true, fire_held: true, ..Default::default() }, 1.0 / 60.0);
        let (mut pulled, mut landed) = (false, None);
        for _ in 0..400 {
            p.update(&w, Input::default(), 1.0 / 60.0);
            pulled |= p.grapple == 2;
            if pulled && p.grapple == 0 && landed.is_none() {
                landed = Some((p.pos, p.first_person));
            }
        }
        let (at, fp) = landed.expect("never pulled in");
        assert!((at - Vec3::new(2000.0, -1516.0, 300.0)).length() < 4.0, "at {at:?}");
        assert_eq!(fp, 4);
    }

    #[test]
    fn sine_table_matches_original_samples() {
        assert_eq!(sin12(0), 0);
        assert_eq!(sin12(0x400), 4096);
        assert_eq!(sin12(0x200), 11585 >> 2);
        assert_eq!(sin12(0xC00), -4096);
    }

    #[test]
    fn falls_and_lands_on_floor() {
        let w = room();
        let mut p = Player::new(Vec3::new(0.0, -500.0, 0.0));
        for _ in 0..120 {
            p.update(&w, Input::default(), 1.0 / 60.0);
        }
        assert!(p.on_floor);
        // The sphere rests on the floor with its bottom 0xC0 above the feet, as in the original.
        assert!((p.pos.y - BODY_LIFT).abs() < 2.0, "{:?}", p.pos);
    }

    #[test]
    fn wall_stops_running() {
        let w = room();
        let mut p = Player::new(Vec3::ZERO);
        for _ in 0..240 {
            p.update(&w, Input { move_xz: [1.0, 0.0], ..Default::default() }, 1.0 / 60.0);
        }
        assert!(p.pos.x < 1000.0 - BODY_RADIUS + 5.0 && p.pos.x > 800.0, "{:?}", p.pos);
    }

    /// 0x48B660's push (conveyors, wind) is part of the swept motion, not a teleport: a belt
    /// pushing Buzz at a wall leaves him against it.
    #[test]
    fn pushes_are_stopped_by_walls() {
        let w = room();
        let mut p = landed(&w);
        p.pos.x = 700.0;
        for _ in 0..120 {
            p.push_by([0x400, 0, 0]);
            p.tick(&w, [0.0; 2], false, false);
            assert!(p.pos.x < 1000.0 - BODY_RADIUS + 5.0, "pushed into the wall: {:?}", p.pos);
        }
        assert!(p.pos.x > 1000.0 - BODY_RADIUS - 10.0, "never reached the wall: {:?}", p.pos);
        assert!(p.on_floor);
    }

    #[test]
    fn turns_gradually_and_runs_at_top_speed() {
        let w = room();
        let mut p = landed(&w);
        // Stick 90° to the left: at most 0x300 / 8 per tick.
        p.tick(&w, [-1.0, 0.0], false, false);
        assert_eq!(p.facing, 0x1000 - 0x60);
        for _ in 0..60 {
            p.tick(&w, [-1.0, 0.0], false, false);
        }
        // Steps are diff / 8, so the last 7 units are never turned (as in the original).
        assert!((p.facing - 0xC00) < 8 && p.facing >= 0xC00, "{:#x}", p.facing);
        assert!(p.forward >= MAX_SPEED - FRICTION && p.forward <= MAX_SPEED + ACCEL + FRICTION, "{}", p.forward);
    }

    #[test]
    fn sharp_reversal_snaps_and_skids() {
        let w = room();
        let mut p = landed(&w);
        for _ in 0..30 {
            p.tick(&w, [0.0, 1.0], false, false);
        }
        p.tick(&w, [0.0, -1.0], false, false);
        assert_eq!(p.facing, 0x800);
        assert_eq!(p.state, state::SKID);
    }

    /// Jumps from the floor holding the button for `hold` ticks; returns the peak height.
    fn jump_peak(hold: usize) -> (f32, Player) {
        let w = room();
        let mut p = landed(&w);
        let ground = p.pos.y;
        let mut peak: f32 = 0.0;
        for i in 0..180 {
            p.tick(&w, [0.0; 2], i <= hold, false);
            peak = peak.min(p.pos.y - ground);
        }
        (peak, p)
    }

    #[test]
    fn held_jump_goes_higher_than_tap_and_lands() {
        let (full, p) = jump_peak(120);
        let (tap, _) = jump_peak(0);
        // 23 ticks rising from −0x5C0 by 0x40 each: 552 level units.
        assert!((full + 552.0).abs() < 2.0, "full jump peak {full}");
        assert!(tap > full / 2.0, "tap {tap} should be well below full {full}");
        assert!(p.on_floor);
        assert_eq!(p.jump, JumpPhase::None);
    }

    #[test]
    fn double_jump_at_apex_peaks_0x6a80_above_start() {
        let w = room();
        let mut p = landed(&w);
        for _ in 0..23 {
            p.tick(&w, [0.0; 2], true, false);
        }
        p.tick(&w, [0.0; 2], false, false);
        assert_eq!(p.jump, JumpPhase::Released);
        p.tick(&w, [0.0; 2], true, false);
        assert_eq!(p.jump, JumpPhase::Double);
        assert_eq!(p.state, state::DOUBLE_JUMP);
        let mut peak: f32 = 0.0;
        for _ in 0..120 {
            p.tick(&w, [0.0; 2], true, false);
            peak = peak.min(p.pos.y - BODY_LIFT);
        }
        assert!((peak + DOUBLE_JUMP_APEX as f32 / 32.0).abs() < 40.0, "double jump peak {peak}");
    }

    /// Deviation (owner's request): with the rocket boots lit, a double jump shows its wings
    /// (state 8) until he lands, then the rocket pose (state 10) is back.
    #[test]
    fn rocket_double_jump_spreads_the_wings() {
        let w = room();
        let mut p = landed(&w);
        p.start_rocket();
        p.tick(&w, [0.0; 2], false, false);
        assert_eq!(p.state, state::ROCKET);
        for _ in 0..23 {
            p.tick(&w, [0.0; 2], true, false);
        }
        p.tick(&w, [0.0; 2], false, false);
        p.tick(&w, [0.0; 2], true, false);
        assert_eq!(p.jump, JumpPhase::Double);
        for _ in 0..10 {
            p.tick(&w, [0.0; 2], true, false);
            assert_eq!(p.state, state::DOUBLE_JUMP, "wings out");
        }
        for _ in 0..200 {
            p.tick(&w, [0.0; 2], false, false);
            if p.on_floor && p.rocket > 0 {
                break;
            }
        }
        p.tick(&w, [0.0; 2], false, false);
        if p.rocket > 0 {
            assert_eq!(p.state, state::ROCKET);
        }
    }

    #[test]
    fn only_one_double_jump() {
        let w = room();
        let mut p = landed(&w);
        p.tick(&w, [0.0; 2], true, false);
        p.tick(&w, [0.0; 2], false, false);
        for _ in 0..7 {
            p.tick(&w, [0.0; 2], false, false); // wait out the coyote counter
        }
        p.tick(&w, [0.0; 2], true, false);
        assert_eq!(p.jump, JumpPhase::Double);
        p.tick(&w, [0.0; 2], false, false);
        let vy = p.vel[1];
        p.tick(&w, [0.0; 2], true, false);
        assert_eq!(p.jump, JumpPhase::Spent);
        assert_eq!(p.vel[1], vy + GRAVITY);
    }

    #[test]
    fn fly_off_spreads_the_wings_and_keeps_climbing() {
        let world = World::from_triangles(vec![
            [
                Vec3::new(-1e4, 0.0, -1e4),
                Vec3::new(1e4, 0.0, 1e4),
                Vec3::new(1e4, 0.0, -1e4),
            ],
            [
                Vec3::new(-1e4, 0.0, -1e4),
                Vec3::new(-1e4, 0.0, 1e4),
                Vec3::new(1e4, 0.0, 1e4),
            ],
        ]);
        let mut p = Player::new(Vec3::ZERO);
        p.frozen = true;
        let start = p.pos.y;
        let mut last = start;
        for _ in 0..0x44 {
            p.fly_off();
            p.update(&world, Input::default(), 1.0 / TICKS);
            assert_eq!(p.state, state::DOUBLE_JUMP, "wings out");
            assert!(p.pos.y < last, "still climbing");
            last = p.pos.y;
        }
        assert!(start - last > 1500.0, "flew {}", start - last);
    }

    /// 0x434990 with discs (0x882964): fire throws discs instead of the laser, one when the
    /// arm is up and then one every 14 ticks while held.
    #[test]
    fn discs_replace_the_laser() {
        let world = World::from_triangles(vec![[Vec3::new(-1e4, 0.0, -1e4), Vec3::new(1e4, 0.0, 1e4), Vec3::new(1e4, 0.0, -1e4)], [Vec3::new(-1e4, 0.0, -1e4), Vec3::new(-1e4, 0.0, 1e4), Vec3::new(1e4, 0.0, 1e4)]]);
        let mut p = Player::new(Vec3::ZERO);
        p.disc_ammo = 10;
        for _ in 0..10 {
            p.update(&world, Input::default(), 1.0 / TICKS);
        }
        let mut thrown = 0;
        for t in 0..60 {
            p.update(&world, Input { fire: t == 0, fire_held: true, ..Default::default() }, 1.0 / TICKS);
            thrown += p.disc_shots.drain(..).count();
            assert!(p.shots.is_empty(), "no laser");
        }
        // Up at tick 12, then every 14: 12, 26, 40, 54.
        assert_eq!(thrown, 4);
    }

    #[test]
    fn frame_times_snap_to_ticks() {
        // 60 Hz with jitter: every frame is exactly one tick.
        for ms in [16.0, 16.67, 17.4] {
            assert_eq!(snap_frame_time(ms / 1000.0), 1.0 / TICKS);
        }
        assert_eq!(snap_frame_time(0.0081), 0.5 / TICKS);
        assert_eq!(snap_frame_time(0.034), 2.0 / TICKS);
        // 144 Hz and slow frames keep their own length.
        assert_eq!(snap_frame_time(1.0 / 144.0), 1.0 / 144.0);
        assert_eq!(snap_frame_time(0.025), 0.025);
    }

    #[test]
    fn stomp_hangs_then_slams() {
        let w = room();
        let mut p = landed(&w);
        for _ in 0..20 {
            p.tick(&w, [0.0; 2], true, false);
        }
        p.tick(&w, [0.0; 2], true, true);
        let y = p.pos.y;
        for _ in 0..10 {
            p.tick(&w, [0.0; 2], true, false);
        }
        assert_eq!(p.pos.y, y, "hangs in the air");
        assert_eq!(p.state, state::STOMP);
        for _ in 0..40 {
            p.tick(&w, [0.0; 2], true, false);
            if p.on_floor {
                break;
            }
        }
        assert!(p.on_floor);
        p.tick(&w, [0.0; 2], false, false);
        assert_eq!(p.state, state::STOMP_LAND);
        assert_eq!(w.shake.get(), 0x28, "the landing shakes the camera (0x434D20)");
    }

    #[test]
    fn long_fall_panics_and_recovers() {
        let w = room();
        let mut p = Player::new(Vec3::new(0.0, -8000.0, 0.0));
        let mut panicked = false;
        for _ in 0..300 {
            p.tick(&w, [0.0; 2], false, false);
            panicked |= p.state == state::FALL_PANIC;
            if p.on_floor {
                break;
            }
        }
        assert!(panicked);
        p.tick(&w, [0.0; 2], false, false);
        assert_eq!(p.state, state::FALL_RECOVER);
    }

    #[test]
    fn standing_still_rolls_a_fidget_on_entry_14() {
        use crate::formats::exe::BuzzMove;
        let row = |list: Vec<u8>| BuzzMove { frames: vec![], end: 0, list, anim: 0, base_anim: 0, rate_raw: 0x10000 };
        let mut moves: Vec<BuzzMove> = (0..33).map(|_| row(vec![0, 0xFF, 1])).collect();
        moves[state::IDLE as usize] = row((0..16).chain([0xFF, 16]).collect());
        moves[state::FIDGET as usize] = row(vec![0, 1, 2, 0xFE]);
        let w = room();
        let mut p = landed(&w);
        p.anim = Some(BuzzAnimator::new(moves));
        p.set_random_table(vec![4, 0, 0, 0]);
        let mut seen = Vec::new();
        for _ in 0..40 {
            p.tick(&w, [0.0; 2], false, false);
            seen.push(p.state);
        }
        // Entry 14 reads 4 (no), then 0 → fidget 0x1C (second byte 0); it ends back in idle.
        let first = seen.iter().position(|&s| s == state::FIDGET).expect("no fidget");
        assert!(seen[first..].contains(&state::IDLE), "{seen:?}");
        // The first fidget brings an idle voice line.
        assert!(p.sounds.iter().any(|s| s.voice && IDLE_VOICE.contains(&s.id)), "{:?}", p.sounds);
    }

    fn quad(a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3]) -> Vec<[Vec3; 3]> {
        let [a, b, c, d] = [a, b, c, d].map(Vec3::from);
        vec![[a, b, c], [a, c, d]]
    }

    /// Floor at y = 0 for x < 500, a step of height `h` (y = −h) beyond, 2000 wide in z.
    fn step(h: f32) -> World {
        let mut t = quad([-2000., 0., -1000.], [500., 0., -1000.], [500., 0., 1000.], [-2000., 0., 1000.]);
        t.extend(quad([500., 0., -1000.], [500., -h, -1000.], [500., -h, 1000.], [500., 0., 1000.]));
        t.extend(quad([500., -h, -1000.], [3000., -h, -1000.], [3000., -h, 1000.], [500., -h, 1000.]));
        World::from_triangles(t)
    }

    fn run_at_step(h: f32) -> Player {
        let w = step(h);
        let mut p = landed(&w);
        p.set_facing(0x400);
        for _ in 0..70 {
            p.tick(&w, [1.0, 0.0], false, false);
        }
        p
    }

    #[test]
    fn low_steps_are_climbed_and_high_ones_block() {
        let low = run_at_step(40.0);
        assert!(low.pos.x > 600.0 && low.on_floor, "{:?}", low.pos);
        let high = run_at_step(200.0);
        assert!(high.pos.x < 500.0, "{:?}", high.pos);
    }

    #[test]
    fn standing_over_an_edge_teeters() {
        // A platform ending at x = 0 with a 400-unit drop.
        let mut t = quad([-2000., 0., -1000.], [0., 0., -1000.], [0., 0., 1000.], [-2000., 0., 1000.]);
        t.extend(quad([0., 400., -1000.], [2000., 400., -1000.], [2000., 400., 1000.], [0., 400., 1000.]));
        let w = World::from_triangles(t);
        // Centre 60 units past the edge: the sphere still rests on the corner.
        let mut p = Player::new(Vec3::new(60.0, -20.0, 0.0));
        p.set_facing(0x400); // facing +x, towards the drop
        for _ in 0..20 {
            p.tick(&w, [0.0; 2], false, false);
        }
        assert!(p.on_floor, "{:?}", p.pos);
        assert_eq!(p.state, state::TEETER_FRONT);
    }

    #[test]
    fn grabs_climbs_and_jumps_off_a_pole() {
        let w = room();
        let mut p = landed(&w);
        // A rope hanging from 1200 up to 200 above the floor, 50 units away.
        p.set_poles(vec![Pole { pos: [50 * 32, -200 * 32, 0], kind: 0, length: 1000 * 32 }]);
        p.tick_pad(&w, [0.0; 2], 0, false, false, false);
        assert!(p.climb > 0, "grabbed");
        let y0 = p.pos.y;
        for _ in 0..30 {
            p.tick_pad(&w, [0.0; 2], pad::UP, false, false, false);
        }
        assert!(p.pos.y < y0 - 100.0, "climbed from {y0} to {}", p.pos.y);
        assert_eq!(p.state, state::CLIMB_UP);
        assert!((p.pos.x - 50.0).abs() < 2.0, "hugs the pole: {}", p.pos.x);
        p.tick_pad(&w, [1.0, 0.0], 0, true, true, false);
        assert!(p.climb < 0 && p.vel[1] < 0 && p.vel[0] > 0, "jumped off: {:?} {:?}", p.climb, p.vel);
    }

    #[test]
    fn double_jump_speed_matches_original_clamps() {
        assert_eq!(double_jump_speed_high(0), 0x74C);
        assert_eq!(double_jump_speed_high(0x6A00), 0x22A);
        assert_eq!(double_jump_speed_high(0x7000), 0x74C);
        assert_eq!(double_jump_speed_high(576 * 32), 1063);
    }
}

#[cfg(test)]
mod power_tests {
    use super::*;
    use crate::scene::{Batch, GpuVertex};

    /// With the green power-up, holding fire shoots green (kind 3) beams every 6 ticks, each
    /// using 10 of the 1200.
    #[test]
    fn power_up_gives_rapid_green_shots() {
        let v = |x: f32, z: f32| GpuVertex { pos: [x, 0.0, z], uv: [0.0; 2], color: [0; 4] };
        let floor = [v(-2000., -2000.), v(2000., -2000.), v(2000., 2000.), v(-2000., -2000.), v(2000., 2000.), v(-2000., 2000.)];
        let w = World::from_batches(&[Batch { vertices: floor.to_vec(), ..Default::default() }]);
        let mut p = Player::new(Vec3::ZERO);
        for _ in 0..10 {
            p.tick(&w, [0.0; 2], false, false);
        }
        p.power = 1200;
        let mut shots = Vec::new();
        for t in 0..120 {
            p.update(&w, Input { fire: t == 0, fire_held: true, ..Default::default() }, 1.0 / 60.0);
            shots.extend(p.shots.drain(..));
        }
        assert!(shots.len() >= 15, "{} shots", shots.len());
        assert!(shots.iter().all(|s| s.kind == 3));
        assert_eq!(p.power, 1200 - 10 * shots.len() as i32);
    }
}

#[cfg(test)]
mod edge_and_print_tests {
    use super::*;

    #[test]
    fn a_stick_under_a_third_does_nothing() {
        assert_eq!(stick_heading([0x2BC0, 0], 0), None);
        assert_eq!(stick_heading([0, -0x2BC0], 0), None);
        assert_eq!(stick_bits([0x2C00, -0x2C00]), pad::RIGHT | pad::DOWN);
    }

    #[test]
    fn a_stick_heads_anywhere_and_half_way_is_half_strength() {
        assert_eq!(stick_heading([0, 0x8000], 0), Some((0, 0x4000)));
        assert_eq!(stick_heading([0x4000, 0], 0x100), Some((0x500, 0x2000)));
        // Full diagonals are capped, and agree with the d-pad's.
        assert_eq!(stick_heading([0x8000, 0x8000], 0), Some((0x200, 0x4000)));
        assert_eq!(dpad_heading(pad::UP | pad::RIGHT, 0), Some(0x200));
        // A little off straight is straight (0x1800).
        assert_eq!(stick_heading([0x1700, 0x8000], 0), Some((0, 0x4000)));
    }

    /// A table top at y = 0, from z = 0 to 2000, its edge along z = 0, and a floor far below.
    fn table() -> World {
        let (a, b, c, d) = (Vec3::new(-2000.0, 0.0, 0.0), Vec3::new(2000.0, 0.0, 0.0), Vec3::new(2000.0, 0.0, 2000.0), Vec3::new(-2000.0, 0.0, 2000.0));
        World::from_triangles(vec![[a, b, c], [a, c, d]]).one_sided()
    }

    /// 0x482A00 stops a contact short along its normal, so one that rolls him round an edge
    /// leaves him outside it and the next tick still sees it. Reversing there used to sink his
    /// body into the corner, where nothing stops it.
    #[test]
    fn reversing_on_an_edge_stays_out_of_it() {
        let w = table();
        for run in 8..40 {
            let mut p = Player::new(Vec3::new(0.0, -1.0, 100.0));
            p.on_floor = true;
            for tick in 0..70 {
                let stick = if tick < run { [0.0, -1.0] } else { [0.0, 1.0] };
                p.tick(&w, stick, false, false);
                let c = p.pos - Vec3::Y * (BODY_LIFT + BODY_RADIUS);
                // Past half his radius below the top the exe stops testing the face's edges too.
                if c.z < 0.0 && c.y < -71.0 {
                    let d = c.y.hypot(c.z);
                    assert!(d > BODY_RADIUS - 1.0, "run {run} tick {tick}: centre {d} from the edge, at {c:?}");
                }
            }
        }
    }

    /// Deviation (owner's request): in the shield's ball slime leaves no prints on him.
    #[test]
    fn no_slime_prints_in_the_shield() {
        let mut p = Player::new(Vec3::ZERO);
        p.water = (2, 100);
        p.last_y = 200;
        p.foot_effects();
        assert_eq!(p.footprints, 0xB4 << 16 | 0x18, "out of the slime, prints");
        p.shield = 100;
        p.foot_effects();
        assert_eq!(p.footprints, 0, "the ball wipes them");
        p.last_y = 200;
        p.foot_effects();
        assert_eq!(p.footprints, 0, "and none start");
    }
}
