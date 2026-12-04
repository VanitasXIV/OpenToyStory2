//! Clicking on things: a ray from the camera through the cursor, tested against every pickable
//! object, nearest first. Everything here is in game space (level units, +Y down), the space the
//! engine's `scene` builders put triangles in.

use glam::Vec3;

/// A ray: `origin + t * dir` for t ≥ 0. `dir` need not be unit length; distances are in `t`.
#[derive(Debug, Clone, Copy)]
pub struct Ray {
    pub origin: Vec3,
    pub dir: Vec3,
}

impl Ray {
    pub fn at(&self, t: f32) -> Vec3 {
        self.origin + self.dir * t
    }
}

/// Where a ray meets a triangle, either face (Möller–Trumbore).
pub fn ray_triangle(ray: &Ray, tri: &[Vec3; 3]) -> Option<f32> {
    let e1 = tri[1] - tri[0];
    let e2 = tri[2] - tri[0];
    let p = ray.dir.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = ray.origin - tri[0];
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = ray.dir.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t >= 0.0).then_some(t)
}

/// Where a ray enters a box (0 if it starts inside).
pub fn ray_box(ray: &Ray, min: Vec3, max: Vec3) -> Option<f32> {
    let (mut near, mut far) = (0.0f32, f32::INFINITY);
    for k in 0..3 {
        let (o, d) = (ray.origin[k], ray.dir[k]);
        if d.abs() < 1e-12 {
            if o < min[k] || o > max[k] {
                return None;
            }
            continue;
        }
        let (a, b) = ((min[k] - o) / d, (max[k] - o) / d);
        near = near.max(a.min(b));
        far = far.min(a.max(b));
        if near > far {
            return None;
        }
    }
    Some(near)
}

/// Where a ray enters a sphere (0 if it starts inside).
pub fn ray_sphere(ray: &Ray, centre: Vec3, radius: f32) -> Option<f32> {
    let oc = ray.origin - centre;
    let a = ray.dir.length_squared();
    let b = oc.dot(ray.dir);
    let c = oc.length_squared() - radius * radius;
    if c <= 0.0 {
        return Some(0.0);
    }
    let disc = b * b - a * c;
    if disc < 0.0 || a == 0.0 {
        return None;
    }
    let t = (-b - disc.sqrt()) / a;
    (t >= 0.0).then_some(t)
}

/// What a pick can find, by its place in the source data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// A placed piece of level mesh: `.ngn` layer and instance index.
    Instance { layer: usize, index: usize },
    /// A creature spawn: index in the level's `.raw` spawn list.
    Spawn(usize),
    /// A pickup: index in the engine's pickup list (the `.dat` list 63 entries first).
    Pickup(usize),
    /// Where Buzz starts.
    Start,
}

/// The geometry a ray is tested against.
#[derive(Debug, Clone)]
pub enum Shape {
    /// Triangles inside a bounding box; `textures[i]` is triangle i's `.ngn` texture index.
    Mesh { min: Vec3, max: Vec3, tris: Vec<[Vec3; 3]>, textures: Vec<Option<usize>> },
    Box { min: Vec3, max: Vec3 },
    Sphere { centre: Vec3, radius: f32 },
}

impl Shape {
    /// A mesh shape with its box computed. `textures` must match `tris` in length.
    pub fn mesh(tris: Vec<[Vec3; 3]>, textures: Vec<Option<usize>>) -> Option<Shape> {
        debug_assert_eq!(tris.len(), textures.len());
        let mut pts = tris.iter().flatten();
        let first = *pts.next()?;
        let (min, max) = pts.fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        Some(Shape::Mesh { min, max, tris, textures })
    }
}

#[derive(Debug, Clone)]
pub struct Pickable {
    pub target: Target,
    pub shape: Shape,
}

/// The nearest thing under the cursor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub target: Target,
    /// Ray parameter of the hit.
    pub t: f32,
    /// The point hit, in game space.
    pub point: Vec3,
    /// For a mesh: the triangle hit (index into its shape's list) and its texture.
    pub triangle: Option<usize>,
    pub texture: Option<usize>,
}

/// Every pickable object of a level.
#[derive(Debug, Clone, Default)]
pub struct PickSet {
    pub items: Vec<Pickable>,
}

impl PickSet {
    /// The nearest hit along `ray`. A box or sphere counts only where it is in front of every
    /// mesh triangle, so a creature behind a wall can't be clicked through it.
    pub fn pick(&self, ray: &Ray) -> Option<Hit> {
        self.pick_where(ray, |_| true)
    }

    /// As [`pick`](Self::pick), among the targets `keep` accepts only.
    pub fn pick_where(&self, ray: &Ray, keep: impl Fn(Target) -> bool) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        for item in self.items.iter().filter(|i| keep(i.target)) {
            let closer = |t: f32, best: &Option<Hit>| best.is_none_or(|b| t < b.t);
            match &item.shape {
                Shape::Mesh { min, max, tris, textures } => {
                    let Some(enter) = ray_box(ray, *min, *max) else { continue };
                    if !closer(enter, &best) {
                        continue;
                    }
                    for (i, tri) in tris.iter().enumerate() {
                        if let Some(t) = ray_triangle(ray, tri)
                            && closer(t, &best)
                        {
                            best = Some(Hit { target: item.target, t, point: ray.at(t), triangle: Some(i), texture: textures[i] });
                        }
                    }
                }
                Shape::Box { min, max } => {
                    if let Some(t) = ray_box(ray, *min, *max)
                        && closer(t, &best)
                    {
                        best = Some(Hit { target: item.target, t, point: ray.at(t), triangle: None, texture: None });
                    }
                }
                Shape::Sphere { centre, radius } => {
                    if let Some(t) = ray_sphere(ray, *centre, *radius)
                        && closer(t, &best)
                    {
                        best = Some(Hit { target: item.target, t, point: ray.at(t), triangle: None, texture: None });
                    }
                }
            }
        }
        best
    }

    pub fn get(&self, target: Target) -> Option<&Pickable> {
        self.items.iter().find(|p| p.target == target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ray(o: [f32; 3], d: [f32; 3]) -> Ray {
        Ray { origin: Vec3::from(o), dir: Vec3::from(d) }
    }

    /// A square wall in the plane z = `z`, from -100 to 100 in x and y, as two triangles.
    fn wall(z: f32, tex: usize) -> Shape {
        let p = |x: f32, y: f32| Vec3::new(x, y, z);
        let tris = vec![[p(-100.0, -100.0), p(100.0, -100.0), p(100.0, 100.0)], [p(-100.0, -100.0), p(100.0, 100.0), p(-100.0, 100.0)]];
        Shape::mesh(tris, vec![Some(tex), Some(tex + 1)]).unwrap()
    }

    #[test]
    fn triangle_hit_both_faces_and_miss() {
        let tri = [Vec3::new(0.0, 0.0, 10.0), Vec3::new(10.0, 0.0, 10.0), Vec3::new(0.0, 10.0, 10.0)];
        assert_eq!(ray_triangle(&ray([1.0, 1.0, 0.0], [0.0, 0.0, 1.0]), &tri), Some(10.0));
        assert_eq!(ray_triangle(&ray([1.0, 1.0, 20.0], [0.0, 0.0, -1.0]), &tri), Some(10.0));
        assert_eq!(ray_triangle(&ray([9.0, 9.0, 0.0], [0.0, 0.0, 1.0]), &tri), None, "outside the hypotenuse");
        assert_eq!(ray_triangle(&ray([1.0, 1.0, 20.0], [0.0, 0.0, 1.0]), &tri), None, "behind the origin");
    }

    #[test]
    fn box_and_sphere() {
        let r = ray([0.0, 0.0, -50.0], [0.0, 0.0, 1.0]);
        assert_eq!(ray_box(&r, Vec3::splat(-10.0), Vec3::splat(10.0)), Some(40.0));
        assert_eq!(ray_box(&r, Vec3::new(20.0, -10.0, -10.0), Vec3::new(30.0, 10.0, 10.0)), None);
        assert_eq!(ray_box(&ray([0.0; 3], [1.0, 0.0, 0.0]), Vec3::splat(-1.0), Vec3::splat(1.0)), Some(0.0), "inside");
        let t = ray_sphere(&r, Vec3::ZERO, 10.0).unwrap();
        assert!((t - 40.0).abs() < 1e-4);
        assert_eq!(ray_sphere(&r, Vec3::new(30.0, 0.0, 0.0), 10.0), None);
    }

    #[test]
    fn nearest_instance_wins_and_reports_its_triangle_texture() {
        let set = PickSet {
            items: vec![
                Pickable { target: Target::Instance { layer: 0, index: 7 }, shape: wall(500.0, 10) },
                Pickable { target: Target::Instance { layer: 0, index: 3 }, shape: wall(200.0, 20) },
            ],
        };
        // Upper-left half of the square is the second triangle.
        let hit = set.pick(&ray([-50.0, 50.0, 0.0], [0.0, 0.0, 1.0])).unwrap();
        assert_eq!(hit.target, Target::Instance { layer: 0, index: 3 });
        assert_eq!((hit.triangle, hit.texture), (Some(1), Some(21)));
        assert!((hit.point.z - 200.0).abs() < 1e-3);
        // From the far side the other wall is first.
        let back = set.pick(&ray([0.0, 0.0, 900.0], [0.0, 0.0, -1.0])).unwrap();
        assert_eq!(back.target, Target::Instance { layer: 0, index: 7 });
    }

    #[test]
    fn creature_behind_wall_is_not_picked_but_in_front_is() {
        let creature = |z: f32| Pickable { target: Target::Spawn(4), shape: Shape::Box { min: Vec3::new(-20.0, -40.0, z - 20.0), max: Vec3::new(20.0, 0.0, z + 20.0) } };
        let wall = Pickable { target: Target::Instance { layer: 0, index: 0 }, shape: wall(300.0, 0) };
        let r = ray([0.0, -20.0, 0.0], [0.0, 0.0, 1.0]);
        let behind = PickSet { items: vec![creature(400.0), wall.clone()] };
        assert_eq!(behind.pick(&r).unwrap().target, Target::Instance { layer: 0, index: 0 });
        let front = PickSet { items: vec![wall, creature(100.0)] };
        assert_eq!(front.pick(&r).unwrap().target, Target::Spawn(4));
    }

    #[test]
    fn pick_where_sees_through_what_it_skips() {
        let set = PickSet {
            items: vec![
                Pickable { target: Target::Spawn(0), shape: Shape::Sphere { centre: Vec3::new(0.0, 0.0, 100.0), radius: 30.0 } },
                Pickable { target: Target::Instance { layer: 0, index: 1 }, shape: wall(300.0, 0) },
            ],
        };
        let r = ray([0.0; 3], [0.0, 0.0, 1.0]);
        assert_eq!(set.pick(&r).unwrap().target, Target::Spawn(0));
        assert_eq!(set.pick_where(&r, |t| matches!(t, Target::Instance { .. })).unwrap().target, Target::Instance { layer: 0, index: 1 });
    }

    #[test]
    fn pickup_sphere_and_empty_space() {
        let set = PickSet { items: vec![Pickable { target: Target::Pickup(42), shape: Shape::Sphere { centre: Vec3::new(0.0, 0.0, 100.0), radius: 30.0 } }] };
        assert_eq!(set.pick(&ray([10.0, 0.0, 0.0], [0.0, 0.0, 1.0])).map(|h| h.target), Some(Target::Pickup(42)));
        assert_eq!(set.pick(&ray([0.0, 0.0, 0.0], [0.0, 1.0, 0.0])), None);
    }
}
