//! A level's static geometry and textures, read from the player's own game files on the SD
//! card and turned into what the PICA200 draws: world-space vertices in draws of at most
//! `MAX_DRAW` vertices, and textures resized to powers of two and tiled.

use std::path::Path;

use ts2::formats::ngn::{self, Ngn};
use ts2::scene::{Batch, Blend};

/// The most vertices one draw takes (citro3d counts them in a `u16`); a multiple of 3.
pub const MAX_DRAW: usize = 65532;

/// One vertex as the shader reads it: world position, texture coordinate (as in the file; the
/// textures are stored so the GPU reads them the same way) and colour bytes (r, g, b, a;
/// 0x80 = 1.0).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub color: [u8; 4],
}

/// The most nodes the model shader takes (its `bones` array holds three rows each).
pub const BONES: usize = 28;

/// A model vertex as the model shader reads it: the position in its node's space with, in w,
/// where the node's rows start (3 * node); the normal with, in w, 1 if lit; then as `Vertex`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ModelVertex {
    pub pos: [f32; 4],
    pub normal: [f32; 4],
    pub uv: [f32; 2],
    pub color: [u8; 4],
}

/// A model's vertices for the model shader, one draw after another, and each draw's texture,
/// blend mode, range of them (inclusive, as `draw_arrays` takes it) and first node. The shader
/// holds `BONES` nodes: a model with more (Bullseye has 44) has each draw split by the window of
/// nodes its triangles use, windows starting every half of `BONES`; a vertex's node is counted
/// from its draw's first.
pub fn model_vertices(layout: &ts2::scene::ModelLayout) -> (Vec<ModelVertex>, Vec<(Option<usize>, Blend, std::ops::Range<u16>, usize)>) {
    let (mut out, mut draws) = (Vec::new(), Vec::new());
    for d in layout.draws().iter().filter(|d| !d.is_empty()) {
        let mut groups: Vec<(usize, Vec<&ts2::scene::LayoutVertex>)> = Vec::new();
        for tri in d.vertices().chunks(3) {
            let lo = tri.iter().map(|v| v.node).min().unwrap_or(0);
            let hi = tri.iter().map(|v| v.node).max().unwrap_or(0);
            let first = if hi - lo / (BONES / 2) * (BONES / 2) < BONES { lo / (BONES / 2) * (BONES / 2) } else { lo };
            if hi - first >= BONES {
                // Spread over more nodes than the shader holds: left out.
                continue;
            }
            match groups.iter_mut().find(|(f, _)| *f == first) {
                Some((_, v)) => v.extend(tri),
                None => groups.push((first, tri.iter().collect())),
            }
        }
        for (first, verts) in groups {
            let start = out.len();
            out.extend(verts.iter().map(|v| ModelVertex {
                pos: [v.pos[0], v.pos[1], v.pos[2], (3 * (v.node - first)) as f32],
                normal: [v.normal[0], v.normal[1], v.normal[2], if v.lit { 1.0 } else { 0.0 }],
                uv: v.uv,
                color: [v.color[1], v.color[2], v.color[3], v.color[0]],
            }));
            draws.push((d.texture, d.blend, start as u16..(out.len() - 1) as u16, first));
        }
    }
    (out, draws)
}

/// A node's placement (game space, `ModelLayout::node_affines`) as the model shader's three
/// rows: then into world space, as `game_to_world` moves a point.
pub fn world_rows(r: &[[f32; 4]; 3]) -> [citro3d::math::FVec4; 3] {
    let s = ts2::view::WORLD_SCALE;
    std::array::from_fn(|k| {
        let f = if k == 0 { s } else { -s };
        citro3d::math::FVec4::new(r[k][0] * f, r[k][1] * f, r[k][2] * f, r[k][3] * f)
    })
}

/// Which pass of the level a draw belongs to, in drawing order: the low-detail set first, then
/// (after clearing depth) the detailed set, as the original does (0x4CDDD0).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Set {
    Far,
    Near,
}

pub struct Draw {
    pub set: Set,
    pub texture: Option<usize>,
    pub blend: Blend,
    pub two_sided: bool,
    pub vertices: Vec<Vertex>,
    /// The low-detail set's draws cover one square of `FAR_TILE` (world x, z): its corner.
    pub tile: Option<[f32; 2]>,
}

impl Draw {
    /// Whether the draw is to be drawn with the camera at `eye` (world): the low-detail set
    /// only within `FAR_REACH` of it, where it covers the detailed set's thin seams; further
    /// off they are too thin to see, and the GPU is spared drawing the level twice.
    pub fn near(&self, eye: [f32; 3]) -> bool {
        self.tile.is_none_or(|[x, z]| {
            let dx = (eye[0] - eye[0].clamp(x, x + FAR_TILE)).abs();
            let dz = (eye[2] - eye[2].clamp(z, z + FAR_TILE)).abs();
            dx * dx + dz * dz < FAR_REACH * FAR_REACH
        })
    }
}

/// The squares the low-detail set is cut into (world units: 4096 game units), and how near the
/// camera one has to be to be drawn (world units).
pub const FAR_TILE: f32 = 16.0;
pub const FAR_REACH: f32 = 16.0;

/// Texels in the GPU's tiled order (8×8 tiles, Morton order inside, rows bottom-up): RGBA8,
/// each texel stored as A, B, G, R; or with `bits16`, RGBA5551 (a little-endian u16, red in
/// the top bits, alpha in the lowest).
pub struct Image {
    pub width: u16,
    pub height: u16,
    pub tiled: Vec<u8>,
    pub bits16: bool,
}

pub struct Level {
    pub draws: Vec<Draw>,
    /// By the level file's texture index; `None` for textures no draw uses.
    pub images: Vec<Option<Image>>,
    /// Camera-facing quads (code 5/6 groups: spindles, rails, webs), rebuilt every frame.
    pub billboards: Vec<(Set, ts2::scene::Billboard)>,
}

impl Level {
    pub fn triangles(&self) -> usize {
        self.draws.iter().map(|d| d.vertices.len() / 3).sum()
    }

    pub fn vertex_bytes(&self) -> usize {
        self.draws.iter().map(|d| d.vertices.len() * std::mem::size_of::<Vertex>()).sum()
    }

    pub fn texture_bytes(&self) -> usize {
        self.images.iter().flatten().map(|i| i.tiled.len()).sum()
    }
}

/// The level's background (`level.raw`'s packet 36): its sky and ground colours and where the
/// picture sits, and the picture (houses, trees, the night city) tiled for the GPU.
pub struct Sky {
    pub backdrop: ts2::formats::packets::Backdrop,
    pub image: Option<Image>,
}

/// The background of the level at `ngn_path`, read from its `.raw`; `None` without one.
pub fn sky(ngn_path: &Path) -> Option<Sky> {
    let raw = std::fs::read(ts2::play::scene_file(ngn_path, "raw")).ok()?;
    let pk = ts2::formats::packets::parse(&raw).ok()?;
    let backdrop = pk.iter().find_map(ts2::formats::packets::backdrop)?;
    let image = pk.iter().find_map(ts2::formats::packets::backdrop_rgba).and_then(|(width, height, rgba)| tile(&ts2::bmp::Image { width, height, rgba }));
    Some(Sky { backdrop, image })
}

/// The background's triangles in screen space (x and y from 0 to 1, y down), as the desktop
/// viewer draws it (`sky_batch`): the sky colour above a line `horizon` + `height` PS1 lines
/// (of 240) under the view's horizon and the ground colour below it, and with a picture, the
/// picture filling the `height` lines above that line, repeated round the view and turning with
/// it. `project` is where the level direction at a yaw (radians) lands on the screen, if in
/// front; `looking_up` decides straight up or down. With `textured` the colours are the
/// picture's corner texels (its first and last pixels, the same colours).
pub fn sky_vertices(b: &ts2::formats::packets::Backdrop, textured: bool, yaw: Option<f32>, looking_up: bool, aspect: f32, project: impl Fn(f32) -> Option<[f32; 2]>) -> Vec<Vertex> {
    let flat = |c: [u8; 3]| [c[0] / 2, c[1] / 2, c[2] / 2, 0xFF];
    let quad = |x0: f32, y0: f32, x1: f32, y1: f32, uv: [f32; 4], color: [u8; 4]| {
        let v = |x: f32, y: f32, u: f32, t: f32| Vertex { pos: [x, y, 0.0], uv: [u, t], color };
        [v(x0, y0, uv[0], uv[1]), v(x1, y0, uv[2], uv[1]), v(x1, y1, uv[2], uv[3]), v(x0, y0, uv[0], uv[1]), v(x1, y1, uv[2], uv[3]), v(x0, y1, uv[0], uv[3])]
    };
    let white = [0x80, 0x80, 0x80, 0xFF];
    let (sky_uv, ground_uv) = ([0.001; 4], [0.999; 4]);
    let fill = |y0: f32, y1: f32, uv: [f32; 4], c: [u8; 3]| if textured { quad(0.0, y0, 1.0, y1, uv, white) } else { quad(0.0, y0, 1.0, y1, [0.0; 4], flat(c)) };
    let Some((yaw, [x0, horizon])) = yaw.and_then(|y| Some((y, project(y)?))) else {
        // Straight up or down: all sky or all ground.
        return if looking_up { fill(0.0, 1.0, sky_uv, b.sky) } else { fill(0.0, 1.0, ground_uv, b.ground) }.to_vec();
    };
    let top = horizon - 0.5 + b.horizon as f32 / 240.0;
    let line = top + b.height as f32 / 240.0;
    let l = line.clamp(0.0, 1.0);
    let mut out = Vec::new();
    if l > 0.0 {
        out.extend(fill(0.0, l, sky_uv, b.sky));
    }
    if l < 1.0 {
        out.extend(fill(l, 1.0, ground_uv, b.ground));
    }
    if textured && let Some([x1, _]) = project(yaw + 0.01) {
        // Screen widths per radian of turn, and a tile width that repeats a whole number of
        // times round a full turn.
        let k = (x1 - x0) / 0.01;
        let turn = std::f32::consts::TAU * k.abs();
        let want = (line - top) * b.width as f32 / b.height.max(1) as f32 / aspect;
        let n = (turn / want).round().max(1.0);
        let w = turn / n;
        // Where the tile containing yaw 0 starts, moving with the view.
        let origin = x0 - yaw * k;
        let mut s = origin - (origin / w).ceil() * w;
        let (u0, u1) = if k > 0.0 { (0.0, 1.0) } else { (1.0, 0.0) };
        while s < 1.0 {
            out.extend(quad(s, top, s + w, line, [u0, 0.0, u1, 1.0], white));
            s += w;
        }
    }
    out
}

/// Reads and parses a level file.
pub fn read(path: &Path) -> Result<(Ngn, usize), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let ngn = ngn::parse(&bytes).map_err(|e| format!("level.ngn: {e}"))?;
    Ok((ngn, bytes.len()))
}

/// The level's scenery and the textures it uses, ready for the GPU, with the `extra` textures
/// (by index) other things draw with.
pub fn build(ngn: &Ngn, extra: &[usize]) -> Level {
    let (draws, billboards) = draws(ngn);
    let used: std::collections::BTreeSet<usize> = draws.iter().filter_map(|d| d.texture).chain(billboards.iter().filter_map(|(_, b)| b.texture)).chain(extra.iter().copied()).collect();
    let images = ngn
        .textures
        .iter()
        .enumerate()
        .map(|(i, t)| used.contains(&i).then(|| ts2::bmp::decode(&t.bmp, Some(ts2::bmp::PC_KEY))).flatten().and_then(|img| tile(&img)))
        .collect();
    Level { draws, images, billboards }
}

/// The level's static scenery (special objects not yet), split into draws, and its billboards.
fn draws(ngn: &Ngn) -> (Vec<Draw>, Vec<(Set, ts2::scene::Billboard)>) {
    let specials = ts2::specials::Specials::new(ngn);
    let sets = ts2::view::level_sets(ngn, &specials);
    let mut out = Vec::new();
    for (set, two_sided, batches) in [
        (Set::Far, false, sets.far),
        (Set::Far, true, sets.far_two_sided),
        (Set::Near, false, sets.near),
        (Set::Near, false, sets.decal),
        (Set::Near, true, sets.two_sided),
    ] {
        for b in batches {
            push_batch(&mut out, set, two_sided, b);
        }
    }
    // Opaque before blended, within each set.
    out.sort_by_key(|d| (d.set == Set::Near, d.blend != Blend::Opaque));
    let billboards = sets.far_bb.into_iter().map(|b| (Set::Far, b)).chain(sets.near_bb.into_iter().map(|b| (Set::Near, b))).collect();
    (out, billboards)
}

/// A batch's vertices as the shader reads them.
pub fn vertices(b: &Batch) -> Vec<Vertex> {
    b.vertices.iter().map(vertex).collect()
}

/// The bottom screen's size, in pixels.
pub const BOTTOM: [usize; 2] = [320, 240];

/// The results screen's picture (scene 0's variant 1 over picture 0, which is `bgr40`, 800 ×
/// 600), fitted to the bottom screen, and the texture coordinates of the picture's far corner.
/// The file is read for it and let go.
pub fn results_picture(game: &Path) -> Option<(Image, [f32; 2])> {
    let (ngn, _) = read(&ts2::campaign::variant_path(game, 0, 1)).ok()?;
    let t = ngn.textures.iter().find(|t| t.name.eq_ignore_ascii_case("bgr40"))?;
    fit_picture(&t.bmp)
}

/// A full-screen picture (the front end's, 800 × 600 or 320 × 256) averaged down to 320 × 240
/// (the bottom screen, and the 4:3 middle of the top one) in the corner of a 512 × 256 texture,
/// and the texture coordinates of the picture's far corner.
pub fn fit_picture(bmp: &[u8]) -> Option<(Image, [f32; 2])> {
    let img = ts2::bmp::decode(bmp, Some(ts2::bmp::PC_KEY))?;
    let (iw, ih) = (img.width as usize, img.height as usize);
    let ([w, h], [tw, th]) = (BOTTOM, [512, 256]);
    if iw < w || ih < h {
        return None;
    }
    let mut rgba = vec![0u8; tw * th * 4];
    for y in 0..h {
        let (y0, y1) = (y * ih / h, (y + 1) * ih / h);
        for x in 0..w {
            let (x0, x1) = (x * iw / w, (x + 1) * iw / w);
            let mut sum = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let s = (sy * iw + sx) * 4;
                    (0..4).for_each(|k| sum[k] += img.rgba[s + k] as u32);
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let o = (y * tw + x) * 4;
            (0..4).for_each(|k| rgba[o + k] = (sum[k] / n) as u8);
        }
    }
    Some((Image { width: tw as u16, height: th as u16, tiled: tiled(&rgba, tw, th), bits16: false }, [w as f32 / tw as f32, h as f32 / th as f32]))
}

/// A texture of the level file (`bmp`, keyed), resized and tiled as the level's are.
pub fn texture_image(bmp: &[u8]) -> Option<Image> {
    tile(&ts2::bmp::decode(bmp, Some(ts2::bmp::PC_KEY))?)
}

/// A HUD vertex (`ts2::hud::batches`: x and y from 0 to 1 of the screen) as the shader reads
/// it, for the bottom screen's projection.
pub fn hud_vertex(v: &ts2::scene::GpuVertex) -> Vertex {
    Vertex { pos: v.pos, uv: v.uv, color: [v.color[1], v.color[2], v.color[3], v.color[0]] }
}

/// An engine vertex as the shader reads it.
pub fn vertex(v: &ts2::scene::GpuVertex) -> Vertex {
    Vertex {
        pos: ts2::view::game_to_world(v.pos).to_array(),
        // Unchanged: `tile` already stores the rows so that t = v.
        uv: v.uv,
        // Colour mode 1 of the desktop shader: bytes 1..=3 are the colour, byte 0 the alpha.
        color: [v.color[1], v.color[2], v.color[3], v.color[0]],
    }
}

fn push_batch(out: &mut Vec<Draw>, set: Set, two_sided: bool, b: Batch) {
    let vertices = vertices(&b);
    if set == Set::Far {
        // Cut into squares by each triangle's centre, in the order the squares first appear.
        let mut tiles: Vec<([i32; 2], Vec<Vertex>)> = Vec::new();
        for tri in vertices.chunks(3) {
            let (cx, cz) = (tri.iter().map(|v| v.pos[0]).sum::<f32>() / 3.0, tri.iter().map(|v| v.pos[2]).sum::<f32>() / 3.0);
            let key = [(cx / FAR_TILE).floor() as i32, (cz / FAR_TILE).floor() as i32];
            match tiles.iter_mut().find(|(k, _)| *k == key) {
                Some((_, v)) => v.extend_from_slice(tri),
                None => tiles.push((key, tri.to_vec())),
            }
        }
        for (key, verts) in tiles {
            // A triangle can stick out of its square: the square grows by the largest overhang.
            let (x0, z0) = (key[0] as f32 * FAR_TILE, key[1] as f32 * FAR_TILE);
            let over = verts.iter().map(|v| (x0 - v.pos[0]).max(v.pos[0] - x0 - FAR_TILE).max(z0 - v.pos[2]).max(v.pos[2] - z0 - FAR_TILE)).fold(0.0f32, f32::max);
            for chunk in verts.chunks(MAX_DRAW) {
                out.push(Draw { set, texture: b.texture, blend: b.blend, two_sided, vertices: chunk.to_vec(), tile: Some([x0 - over, z0 - over]) });
            }
        }
        return;
    }
    for chunk in vertices.chunks(MAX_DRAW) {
        out.push(Draw { set, texture: b.texture, blend: b.blend, two_sided, vertices: chunk.to_vec(), tile: None });
    }
}

/// `img` resized (nearest) to powers of two no larger than 256 and tiled for the GPU in 16 bits
/// (RGBA5551): half the memory of RGBA8, and on the Old 3DS the GPU reads them much faster (the
/// owner's measure: no more drops). A deviation, barely visible on its screens.
fn tile(img: &ts2::bmp::Image) -> Option<Image> {
    let side = |n: u32| n.next_power_of_two().clamp(8, 256) as usize;
    let (w, h) = (side(img.width), side(img.height));
    let (iw, ih) = (img.width as usize, img.height as usize);
    if iw == 0 || ih == 0 {
        return None;
    }
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        let sy = y * ih / h;
        for x in 0..w {
            let s = (sy * iw + x * iw / w) * 4;
            rgba[(y * w + x) * 4..][..4].copy_from_slice(&img.rgba[s..s + 4]);
        }
    }
    Some(Image { width: w as u16, height: h as u16, tiled: tiled16(&rgba, w, h), bits16: true })
}

/// As `tiled`, in RGBA5551: alpha is kept where it was at least half (the keyed cut-outs).
fn tiled16(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut tiled = vec![0u8; w * h * 2];
    for y in 0..h {
        let fy = h - 1 - y;
        for x in 0..w {
            let s = (y * w + x) * 4;
            let [r, g, b, a] = [rgba[s], rgba[s + 1], rgba[s + 2], rgba[s + 3]].map(|v| v as u16);
            let v = (r >> 3) << 11 | (g >> 3) << 6 | (b >> 3) << 1 | (a >= 0x80) as u16;
            let o = (((fy / 8) * (w / 8) + x / 8) * 64 + morton(x % 8, fy % 8)) * 2;
            tiled[o..o + 2].copy_from_slice(&v.to_le_bytes());
        }
    }
    tiled
}

/// RGBA texels (`w` × `h`, powers of two, rows top down) in the GPU's tiled order.
fn tiled(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut tiled = vec![0u8; w * h * 4];
    for y in 0..h {
        // Row 0 in memory is the bottom of the picture.
        let fy = h - 1 - y;
        for x in 0..w {
            let s = (y * w + x) * 4;
            let [r, g, b, a] = [rgba[s], rgba[s + 1], rgba[s + 2], rgba[s + 3]];
            let o = (((fy / 8) * (w / 8) + x / 8) * 64 + morton(x % 8, fy % 8)) * 4;
            tiled[o..o + 4].copy_from_slice(&[a, b, g, r]);
        }
    }
    tiled
}

/// Position of texel (x, y) inside an 8×8 tile: the bits of x and y interleaved, x lowest.
fn morton(x: usize, y: usize) -> usize {
    (x & 1) | ((y & 1) << 1) | ((x & 2) << 1) | ((y & 2) << 2) | ((x & 4) << 2) | ((y & 4) << 3)
}
