//! The editor's fly camera. Its position, yaw and pitch mean what they mean in the game's free
//! camera (`ts2-viewer`): world units (x east, y up, z opposite the level's z, 1/256 of a level
//! unit) and radians, so a `fix:x,y,z,yaw,pitch` word from F7 places it exactly.

use glam::{Mat4, Vec2, Vec3};

use crate::pick::Ray;

/// Level units per world unit's reciprocal, as the game's viewer uses.
pub const WORLD_SCALE: f32 = 1.0 / 256.0;
/// Vertical field of view, as the game's free camera.
pub const FOV_Y: f32 = 60.0 * std::f32::consts::PI / 180.0;
const NEAR: f32 = 0.05;

pub fn game_to_world(p: Vec3) -> Vec3 {
    Vec3::new(p.x, -p.y, -p.z) * WORLD_SCALE
}

pub fn world_to_game(p: Vec3) -> Vec3 {
    Vec3::new(p.x, -p.y, -p.z) / WORLD_SCALE
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
}

impl Camera {
    pub fn forward(&self) -> Vec3 {
        Vec3::new(self.yaw.sin() * self.pitch.cos(), self.pitch.sin(), -self.yaw.cos() * self.pitch.cos())
    }

    pub fn right(&self) -> Vec3 {
        Vec3::new(self.yaw.cos(), 0.0, self.yaw.sin())
    }

    pub fn view(&self) -> Mat4 {
        Mat4::look_to_rh(self.pos, self.forward(), Vec3::Y)
    }

    /// Reversed-depth infinite projection, as the game's.
    pub fn proj(aspect: f32) -> Mat4 {
        Mat4::perspective_infinite_reverse_rh(FOV_Y, aspect, NEAR)
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        Self::proj(aspect) * self.view()
    }

    /// A camera standing `back` world units behind a game-space point and `up` above it,
    /// looking along `yaw` and slightly down.
    pub fn behind(target: Vec3, yaw: f32, back: f32, up: f32) -> Camera {
        let mut c = Camera { pos: Vec3::ZERO, yaw, pitch: -0.3 };
        let flat = Vec3::new(yaw.sin(), 0.0, -yaw.cos());
        c.pos = game_to_world(target) - flat * back + Vec3::Y * up;
        c
    }

    /// `fix:x,y,z,yaw,pitch` (the F7 word), with or without the `fix:` prefix.
    pub fn from_fix(word: &str) -> Option<Camera> {
        let v: Vec<f32> = word.trim_start_matches("fix:").split(',').map(|s| s.trim().parse().ok()).collect::<Option<_>>()?;
        let [x, y, z, yaw, pitch] = v[..] else { return None };
        Some(Camera { pos: Vec3::new(x, y, z), yaw, pitch })
    }

    pub fn to_fix(&self) -> String {
        format!("fix:{:.2},{:.2},{:.2},{:.3},{:.3}", self.pos.x, self.pos.y, self.pos.z, self.yaw, self.pitch)
    }

    /// The ray in game space through a point of the view, given in pixels from its top left.
    pub fn ray(&self, pixel: Vec2, size: Vec2) -> Ray {
        let ndc = Vec2::new(pixel.x / size.x * 2.0 - 1.0, 1.0 - pixel.y / size.y * 2.0);
        let inv = self.view_proj(size.x / size.y).inverse();
        // Reversed depth: 1 is the near plane, 0.5 some way out (0 is at infinity).
        let near = inv.project_point3(ndc.extend(1.0));
        let far = inv.project_point3(ndc.extend(0.5));
        let (a, b) = (world_to_game(near), world_to_game(far));
        Ray { origin: world_to_game(self.pos), dir: (b - a).normalize() }
    }

    /// Flies by `step` in camera space: x right, y up (world), z forward.
    pub fn fly(&mut self, step: Vec3) {
        self.pos += self.right() * step.x + Vec3::Y * step.y + self.forward() * step.z;
    }

    pub fn look(&mut self, d_yaw: f32, d_pitch: f32) {
        self.yaw = (self.yaw + d_yaw).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch + d_pitch).clamp(-1.5, 1.5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centre_ray_follows_forward_in_game_space() {
        let cam = Camera { pos: Vec3::new(1.0, 2.0, 3.0), yaw: 0.7, pitch: -0.2 };
        let r = cam.ray(Vec2::new(400.0, 300.0), Vec2::new(800.0, 600.0));
        let want = world_to_game(cam.pos + cam.forward()) - world_to_game(cam.pos);
        assert!((r.dir - want.normalize()).length() < 1e-3, "{:?} vs {:?}", r.dir, want);
        assert!((r.origin - world_to_game(cam.pos)).length() < 1e-2);
    }

    #[test]
    fn ray_through_a_projected_point_hits_it() {
        let cam = Camera { pos: Vec3::new(-5.0, 1.0, 4.0), yaw: 2.0, pitch: 0.3 };
        let size = Vec2::new(1280.0, 720.0);
        let target_game = world_to_game(cam.pos + cam.forward() * 10.0 + cam.right() * 2.0 + Vec3::Y);
        let clip = cam.view_proj(size.x / size.y).project_point3(game_to_world(target_game));
        let pixel = Vec2::new((clip.x + 1.0) / 2.0 * size.x, (1.0 - clip.y) / 2.0 * size.y);
        let r = cam.ray(pixel, size);
        let to = (target_game - r.origin).normalize();
        assert!(r.dir.dot(to) > 0.99999, "ray {:?} misses {:?}", r.dir, to);
    }

    #[test]
    fn fix_word_round_trip() {
        let c = Camera::from_fix("fix:-56.96,3.5,3.92,0,0.06").unwrap();
        assert_eq!(c, Camera { pos: Vec3::new(-56.96, 3.5, 3.92), yaw: 0.0, pitch: 0.06 });
        assert_eq!(Camera::from_fix(&c.to_fix()).unwrap().pos, c.pos);
        assert!(Camera::from_fix("fix:1,2").is_none());
    }
}
