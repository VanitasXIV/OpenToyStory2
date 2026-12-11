//! The view a front end draws, worked out without any graphics API: the camera, the level's
//! batch lists (near, far, two-sided, decals, billboards), room-by-room culling, special
//! objects in view, and drawing between ticks. Moved here from `ts2-viewer` so every front end
//! (the desktop one, and ports to other platforms) shares it.

use crate::formats::ngn;
use crate::game;
use crate::scene::{self, Batch};
use glam::{Mat4, Vec3};

/// Game units per metre-ish; matches the OBJ exports.
pub const WORLD_SCALE: f32 = 1.0 / 256.0;

/// 0x508D28, by detail level: (detailed set's reach, special objects' reach, low-detail set's
/// nearest special; 0x4CDD10 → 0x4BC410). The high row is the constants this file started with.
pub const DETAIL: [(f32, f32, f32); 3] = [(3500.0, 10000.0, 0.0), (6500.0, 10000.0, 0.0), (12000.0, 12000.0, 1000.0)];

/// Game space (units, +Y down, +Z forward) to viewer world space (scaled, +Y up).
pub fn game_to_world(p: [f32; 3]) -> Vec3 {
    Vec3::new(p[0], -p[1], -p[2]) * WORLD_SCALE
}

pub fn world_to_game(p: Vec3) -> [f32; 3] {
    [p.x / WORLD_SCALE, -p.y / WORLD_SCALE, -p.z / WORLD_SCALE]
}

/// A batch drawn whatever rooms are in view.
pub const ANY_ROOM: u32 = u32::MAX;

/// Levels drawn by room: only the rooms seen from the camera's room through its portals
/// (0x4BC460). The owner tried it on level 1 and chose to keep every other level drawing every
/// room: modern hardware doesn't need it, and only level 4 has been played with it.
pub const ROOM_CULLED_LEVELS: [usize; 1] = [4];

/// Room-by-room drawing (0x4CDDD0 → 0x4BC460) for a level in `ROOM_CULLED_LEVELS`.
pub struct RoomCull {
    pub level: usize,
    pub portals: scene::Portals,
    /// The last room the camera was in (0x5088AC), used while it's over no room map.
    pub last: Option<u32>,
    /// The rooms in view this frame (bit per room).
    pub mask: u64,
    /// Rooms of the near and far billboards, parallel to `Viewer::billboards`.
    pub billboard_rooms: [Vec<u32>; 2],
    /// Rooms of the five level batch lists, parallel to them (near, decal, two-sided,
    /// far two-sided, far).
    pub batch_rooms: [Vec<u32>; 5],
}

impl RoomCull {
    pub fn sees(&self, room: u32) -> bool {
        room == ANY_ROOM || (room < 64 && self.mask & (1 << room) != 0)
    }
}

#[derive(Clone, Copy)]
pub struct Camera {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
}

impl Camera {
    /// `self` (the last tick's camera) moved `t` of the way to `to`; yaw the short way round.
    pub fn lerp(&self, to: &Camera, t: f32) -> Camera {
        let tau = std::f32::consts::TAU;
        let dyaw =
            (to.yaw - self.yaw + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI;
        Camera {
            pos: self.pos.lerp(to.pos, t),
            yaw: self.yaw + dyaw * t,
            pitch: self.pitch + (to.pitch - self.pitch) * t,
        }
    }

    pub fn forward(&self) -> Vec3 {
        Vec3::new(self.yaw.sin() * self.pitch.cos(), self.pitch.sin(), -self.yaw.cos() * self.pitch.cos())
    }
    pub fn view(&self) -> Mat4 {
        Mat4::look_to_rh(self.pos, self.forward(), Vec3::Y)
    }
}

/// Level geometry: static batches and billboards of the detailed (first) and low-detail
/// (second) mesh sets.
pub struct LevelSets {
    pub near: Vec<Batch>,
    /// Detailed-set materials drawn from both sides (mode bit 8: fences, boards, cut-outs).
    pub two_sided: Vec<Batch>,
    /// Detailed-set instances drawn a hair nearer (`DECAL`).
    pub decal: Vec<Batch>,
    pub far: Vec<Batch>,
    pub far_two_sided: Vec<Batch>,
    pub near_bb: Vec<scene::Billboard>,
    pub far_bb: Vec<scene::Billboard>,
}

/// Special objects have their own draw pass. Zone 0 also contains ordinary scenery.
///
/// Culling follows the materials, as the original's does (0x4B70E0 → 0x4B6760): back faces
/// are culled except for materials with mode bit 8, which are drawn from both sides, in both
/// mesh sets. Of those, faces baked pure black stay culled: they're the data's back faces,
/// which would fight a lit twin in the same plane.
pub fn level_sets(ngn: &ngn::Ngn, specials: &crate::specials::Specials) -> LevelSets {
    level_sets_in(ngn, specials, None)
}

/// The level's batch lists room by room (instance flags & 0xFF, 0x4C3740's +0x84), each list
/// with the room of every batch in it: (near, decal, two-sided, far two-sided, far) and the
/// near and far billboards.
pub fn level_sets_by_room(ngn: &ngn::Ngn, specials: &crate::specials::Specials) -> (LevelSets, [Vec<u32>; 5], [Vec<u32>; 2]) {
    let rooms: std::collections::BTreeSet<u32> = ngn.layers.iter().flat_map(|l| l.instances.iter().map(|i| i.flags & 0xFF)).collect();
    let mut all = LevelSets { near: Vec::new(), two_sided: Vec::new(), decal: Vec::new(), far: Vec::new(), far_two_sided: Vec::new(), near_bb: Vec::new(), far_bb: Vec::new() };
    let (mut tags, mut bb_tags): ([Vec<u32>; 5], [Vec<u32>; 2]) = Default::default();
    for r in rooms {
        let mut s = level_sets_in(ngn, specials, Some(r));
        for (list, tag) in [(&mut all.near, &mut s.near), (&mut all.decal, &mut s.decal), (&mut all.two_sided, &mut s.two_sided), (&mut all.far_two_sided, &mut s.far_two_sided), (&mut all.far, &mut s.far)].into_iter().zip(tags.iter_mut()) {
            tag.extend(std::iter::repeat_n(r, list.1.len()));
            list.0.append(list.1);
        }
        bb_tags[0].extend(std::iter::repeat_n(r, s.near_bb.len()));
        bb_tags[1].extend(std::iter::repeat_n(r, s.far_bb.len()));
        all.near_bb.append(&mut s.near_bb);
        all.far_bb.append(&mut s.far_bb);
    }
    (all, tags, bb_tags)
}

/// `level_sets` for the instances of one room only, or all of them.
pub fn level_sets_in(ngn: &ngn::Ngn, specials: &crate::specials::Specials, room: Option<u32>) -> LevelSets {
    let dynamic: std::collections::HashSet<(usize, usize)> = specials.instances().collect();
    let keep = |l: usize, n: usize, i: &ngn::Instance| !dynamic.contains(&(l, n)) && room.is_none_or(|r| i.flags & 0xFF == r);
    // (one-sided, two-sided, billboards) of the instances `pick` takes.
    let parts = |pick: &dyn Fn(usize, &ngn::Instance) -> bool| {
        let (mut one, _) = scene::level_parts_sided(ngn, |l, n, i| pick(l, i) && keep(l, n, i), Some(false));
        let (sheets, bb) = scene::level_parts_sided(ngn, |l, n, i| pick(l, i) && keep(l, n, i), Some(true));
        let mut two = Vec::new();
        for b in sheets {
            for t in b.vertices.chunks_exact(3) {
                let black = t.iter().all(|v| v.color[1] == 0 && v.color[2] == 0 && v.color[3] == 0);
                scene::push(if black { &mut one } else { &mut two }, b.texture, b.blend, [t[0], t[1], t[2]]);
            }
        }
        (one, two, bb)
    };
    let (near, mut two_sided, mut near_bb) = parts(&|l, i| l == 0 && i.flags & DECAL == 0);
    let (decal, decal_two, mut decal_bb) = parts(&|l, i| l == 0 && i.flags & DECAL != 0);
    let (far, far_two_sided, far_bb) = parts(&|l, _| l > 0);
    scene::merge(&mut two_sided, decal_two);
    let [near, two_sided, decal, far, far_two_sided] = [near, two_sided, decal, far, far_two_sided].map(solid_blends);
    near_bb.append(&mut decal_bb);
    LevelSets { near, two_sided, decal, far, far_two_sided, near_bb, far_bb }
}

/// Blended (mode 0x02) level triangles that are wholly opaque, vertex alpha 0xFF over a
/// colour-keyed texture (the level-2 tree's leaves and bushes), drawn as alpha-tested
/// opaque ones that write depth. Unsorted and without depth writes, whichever face of a
/// two-sided bush was drawn last showed, its back over its front and a far bush over a near
/// one, where the original shows the near faces. Triangles with any see-through vertex stay
/// blended.
pub fn solid_blends(batches: Vec<Batch>) -> Vec<Batch> {
    let mut out = Vec::new();
    for b in batches {
        if b.blend != scene::Blend::Alpha {
            scene::merge(&mut out, vec![b]);
            continue;
        }
        for t in b.vertices.chunks_exact(3) {
            let solid = t.iter().all(|v| v.color[0] == 0xFF);
            scene::push(&mut out, b.texture, if solid { scene::Blend::Opaque } else { b.blend }, [t[0], t[1], t[2]]);
        }
    }
    out
}

/// Instance flag 0x80000 (meaning unknown; 288 ordinary instances in level 1). They're kept in
/// their own list with a depth nudge, tried against the attic boxes' flicker; that turned out
/// to be black back faces fighting the lit fronts, now culled, so the nudge is 0.
pub const DECAL: u32 = 0x80000;
/// The nudge: clip depth × (1 + this), with reversed depth (larger is nearer).
pub const DECAL_BIAS: f32 = 0.0;

/// The rooms in view this frame (0x440F70 → 0x4CDDD0 → 0x4BC460), as a bit mask; every
/// room for levels not drawn by room. The camera's room is the room map's under it
/// (0x4885C0), or the last one while it's over none.
pub fn update_rooms(cull: &mut Option<RoomCull>, world: &game::World, cam: &Camera, aspect: f32) -> u64 {
    let Some(c) = cull.as_mut() else { return u64::MAX };
    let eye = Vec3::from(world_to_game(cam.pos));
    let mut room = world.room_at(eye).map(u32::from).filter(|&r| r < 64);
    // 0x440F70, level 4: in the paint room's map but higher than −7900 (over its roof),
    // the camera counts as outside (room 1).
    if c.level == 4 && room == Some(2) && eye.y < -7900.0 {
        room = Some(1);
    }
    if room.is_some() {
        c.last = room;
    }
    c.mask = match c.last {
        // No room yet, or no portals: everything (0x4BC720's path).
        Some(r) if !c.portals.links.is_empty() => {
            let vp = Mat4::perspective_infinite_reverse_rh(60f32.to_radians(), aspect, 0.05) * cam.view();
            c.portals.visible_rooms(r, |p| vp * game_to_world(p).extend(1.0), c.level == 10)
        }
        _ => u64::MAX,
    };
    c.mask
}

/// Whether a special object is drawn this frame, by 0x4BC460 / 0x4BC720's per-instance tests:
/// its room is in view (`rooms`, all bits set on levels not drawn by room), and its centre is
/// within `NEAR_CULL` of the eye for the detailed set (layer 0, against 0x5088B0) or beyond
/// `FAR_SKIP` for the low-detail set (layer 1, against 0x5088B4). The exe treats special
/// objects as ordinary instances, so these hold on every level.
pub fn special_in_view(ngn: &ngn::Ngn, s: &crate::specials::Special, rooms: u64, eye: Vec3, detail: usize) -> bool {
    let Some(inst) = ngn.layers.get(s.layer).and_then(|l| l.instances.get(s.instance)) else { return true };
    let room = inst.flags & 0xFF;
    if room < 64 && rooms & (1 << room) == 0 {
        return false;
    }
    let Some(mesh) = ngn.layers[s.layer].meshes.get(inst.mesh as usize) else { return true };
    let placed = ngn::Instance { pos: s.pos, rot: s.angles, scale: s.scale, ..*inst };
    special_near_enough(s, scene::instance_centre(mesh, &placed), eye, detail)
}

/// As [`special_in_view`], with the special's centre already placed (`SpecialLayout::centre`)
/// and its room already accepted: its layer's distance test.
pub fn special_near_enough(s: &crate::specials::Special, centre: [f32; 3], eye: Vec3, detail: usize) -> bool {
    let d2 = Vec3::from(centre).distance_squared(eye);
    let (_, near, far) = DETAIL[detail];
    if s.layer == 0 { d2 < near * near } else { d2 > far * far }
}

/// A special's room (instance flags & 0xFF): whether `rooms` lets it be drawn.
pub fn special_room_shown(ngn: &ngn::Ngn, s: &crate::specials::Special, rooms: u64) -> bool {
    let Some(inst) = ngn.layers.get(s.layer).and_then(|l| l.instances.get(s.instance)) else { return true };
    let room = inst.flags & 0xFF;
    room >= 64 || rooms & (1 << room) != 0
}

/// The camera a script's look-at scene (0x4020F0) or conversation holds, if one is on.
pub fn scene_camera(script: Option<&dyn crate::script::Script>) -> Option<Camera> {
    let l = script?;
    let (from, at) = match (l.look, l.cutscene.as_ref()) {
        (Some(lk), _) => (lk.from, lk.at),
        (None, Some(c)) => c.camera(),
        (None, None) => return None,
    };
    let p = Vec3::from(from.map(|v| v as f32 / 32.0));
    let q = Vec3::from(at.map(|v| v as f32 / 32.0));
    let g = (q - p).normalize_or_zero();
    let w = Vec3::new(g.x, -g.y, -g.z).normalize_or_zero();
    Some(Camera {
        pos: game_to_world(p.to_array()),
        yaw: w.x.atan2(-w.z),
        pitch: w.y.clamp(-1.0, 1.0).asin(),
    })
}

/// Drawing between game ticks: where things were at the previous tick, and how far (0..1)
/// the next tick has come. Moves longer than a jump (a teleport, a respawn) aren't blended.
/// The view from the follow camera (game space to the renderer's).
pub fn follow_view(c: &crate::camera::Camera) -> Camera {
    let g = c.forward();
    let w = Vec3::new(g.x, -g.y, -g.z).normalize_or_zero();
    Camera { pos: game_to_world(c.position().to_array()), yaw: w.x.atan2(-w.z), pitch: w.y.clamp(-1.0, 1.0).asin() }
}

/// The view in first person: Buzz's eye, looking along the first-person aim.
pub fn first_person_view(player: &game::Player, look: &crate::look::FirstPerson) -> Camera {
    let e = crate::look::FirstPerson::eye(player);
    let g = look.forward();
    let w = Vec3::new(g.x, -g.y, -g.z).normalize_or_zero();
    Camera { pos: game_to_world(e.map(|v| v as f32 / 32.0)), yaw: w.x.atan2(-w.z), pitch: w.y.clamp(-1.0, 1.0).asin() }
}

/// How far Buzz's drawn position closes on his real one a tick (see `Interp::smooth`): about
/// a third of the speed's saw left, trailing him by a tick.
pub const BUZZ_SMOOTH: f32 = 0.5;

#[derive(Default)]
pub struct Interp {
    pub alpha: f32,
    pub buzz_prev: Option<Vec3>,
    pub creatures_prev: Vec<[i32; 3]>,
    /// Special objects' positions (level units) at the previous tick: a lift drawn where the
    /// last tick left it judders against the camera, which is drawn between ticks.
    pub specials_prev: std::collections::HashMap<u16, [f32; 3]>,
    /// The camera at the previous and the latest tick.
    pub cam: Option<(Camera, Camera)>,
    /// First person: the eye drawn this frame (level units), between the last two ticks.
    pub fp_eye: Option<[f32; 3]>,
    /// Buzz's facing at the previous tick. His pose and facing change once a tick; on a
    /// display faster than the 60 ticks a second (144 Hz: a tick held 2 or 3 frames) his
    /// body judders against his position, which is drawn between ticks.
    pub facing_prev: Option<i32>,
    /// Buzz's drawn position at the previous and the latest tick (level units), smoothed
    /// across the floor. Running, the original's speed never settles: under the top speed a
    /// tick adds the whole acceleration, over it friction takes some off, so it saws up and
    /// down by about 0x40 every two or three ticks. Running away from the camera that is
    /// lost in the depth; across the view it shakes him a few pixels about 20 times a second.
    pub smooth: Option<[Vec3; 2]>,
    /// Buzz's node matrices at the previous and the latest tick, and whether a tick has run
    /// since they were last taken.
    pub pose: Option<(Vec<Option<[[f32; 4]; 4]>>, Vec<Option<[[f32; 4]; 4]>>)>,
    pub ticked: bool,
}

impl Interp {
    /// Level units.
    pub fn buzz(&self, now: Vec3) -> Vec3 {
        match (self.buzz_prev, self.smooth) {
            (Some(p), Some([a, b])) if p.distance(now) < 256.0 && b.distance(now) < 256.0 => a.lerp(b, self.alpha),
            (Some(p), _) if p.distance(now) < 256.0 => p.lerp(now, self.alpha),
            _ => now,
        }
    }

    /// After `ticks` ticks have left Buzz at `now` (from `before`): the drawn position follows
    /// him across the floor, `k` of the way a tick (1: exactly); heights aren't smoothed.
    pub fn smooth_buzz(&mut self, before: Vec3, now: Vec3, ticks: u32, k: f32) {
        let mut prev = match self.smooth {
            Some([_, n]) if n.distance(now) < 256.0 => n,
            _ => before,
        };
        let mut f = prev;
        for _ in 0..ticks {
            f += (now - f) * k;
        }
        prev.y = before.y;
        f.y = now.y;
        self.smooth = Some([prev, f]);
    }

    /// Buzz's yaw (radians) between the last two ticks, the short way round.
    pub fn facing(&self, now: i32) -> f32 {
        let f = match self.facing_prev {
            Some(p) => {
                let d = ((now - p + 0x800) & 0xFFF) - 0x800;
                p as f32 + d as f32 * self.alpha
            }
            None => now as f32,
        };
        f / 4096.0 * std::f32::consts::TAU
    }

    /// Buzz's pose `now` (this tick's node matrices), drawn between the last two ticks.
    pub fn player_pose(&mut self, now: Vec<Option<[[f32; 4]; 4]>>) -> Vec<Option<[[f32; 4]; 4]>> {
        let prev = match self.pose.take() {
            Some((_, last)) if self.ticked && last.len() == now.len() => last,
            Some((prev, _)) if prev.len() == now.len() => prev,
            _ => now.clone(),
        };
        self.ticked = false;
        let k = self.alpha;
        let out = prev
            .iter()
            .zip(&now)
            .map(|(a, b)| match (a, b) {
                (Some(a), Some(b)) => Some(std::array::from_fn(|r| std::array::from_fn(|c| a[r][c] + (b[r][c] - a[r][c]) * k))),
                (_, b) => *b,
            })
            .collect();
        self.pose = Some((prev, now));
        out
    }

    /// Special `id` at `now` (level units).
    pub fn special(&self, id: u16, now: [f32; 3]) -> [f32; 3] {
        let now_v = Vec3::from(now);
        match self.specials_prev.get(&id).map(|p| Vec3::from(*p)) {
            Some(p) if p.distance(now_v) < 256.0 => p.lerp(now_v, self.alpha).to_array(),
            _ => now,
        }
    }

    /// Slot `i` at `now` (object units), in level units.
    pub fn creature(&self, i: usize, now: [i32; 3]) -> [f32; 3] {
        let now_f = Vec3::from(now.map(|v| v as f32 / 32.0));
        match self
            .creatures_prev
            .get(i)
            .map(|p| Vec3::from(p.map(|v| v as f32 / 32.0)))
        {
            Some(p) if p.distance(now_f) < 256.0 => p.lerp(now_f, self.alpha).to_array(),
            _ => now_f.to_array(),
        }
    }
}

/// The player's model blinks (isn't drawn) every other 4 ticks while invulnerable after a hit.
pub fn player_blinking(p: &game::Player) -> bool {
    p.hurt_timer > 0 && p.hurt_timer < 0x44 && (p.hurt_timer >> 2) & 1 == 1
}

/// The upper-body layer over the move's base: the spin attack plays animation 9, the laser
/// 0x1A at the frame `laser_table` (0x4DF294) gives (0x4011D0); not in states that animate
/// the whole body as one.
pub fn player_overlay(p: &game::Player, pose: &crate::buzz::BuzzPose, laser_table: &[u8]) -> (usize, f32) {
    let mut overlay = pose.overlay;
    if pose.base.0 != pose.overlay.0 {
        if p.spin > 0 {
            overlay = (9, (0x30 - p.spin) as f32 / 2.0);
        }
        if let Some(f) = p.laser_pose(laser_table) {
            overlay = (0x1A, f);
        }
    }
    overlay
}
