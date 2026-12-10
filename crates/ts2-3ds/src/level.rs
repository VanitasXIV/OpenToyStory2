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
}

/// RGBA8 texels in the GPU's tiled order (8×8 tiles, Morton order inside, rows bottom-up),
/// each texel stored as A, B, G, R.
pub struct Image {
    pub width: u16,
    pub height: u16,
    pub tiled: Vec<u8>,
}

pub struct Level {
    pub draws: Vec<Draw>,
    /// By the level file's texture index; `None` for textures no draw uses.
    pub images: Vec<Option<Image>>,
    /// Camera-facing quads (code 5/6 groups: spindles, rails, webs), rebuilt every frame.
    pub billboards: Vec<(Set, ts2::scene::Billboard)>,
    /// Where Buzz starts (world space) and the way he faces (radians), if the exe knows.
    pub start: Option<([f32; 3], f32)>,
    pub file_bytes: usize,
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

/// Loads level `number` (1..=15) from `game` (the folder with `toy2.exe` and `data\`).
pub fn load(game: &Path, number: usize) -> Result<Level, String> {
    let dir = game.join("data").join(format!("level{number:02}"));
    let bytes = std::fs::read(dir.join("level.ngn")).map_err(|e| format!("{}: {e}", dir.join("level.ngn").display()))?;
    let file_bytes = bytes.len();
    let ngn = ngn::parse(&bytes).map_err(|e| format!("level.ngn: {e}"))?;
    drop(bytes);

    let start = std::fs::read(game.join("toy2.exe"))
        .ok()
        .and_then(|b| ts2::formats::exe::Exe::parse(b).ok())
        .and_then(|e| e.player_start(number).ok())
        .map(|s| (ts2::view::game_to_world(s.pos).to_array(), s.yaw_radians()));

    let (draws, billboards) = draws(&ngn);
    let used: std::collections::BTreeSet<usize> = draws.iter().filter_map(|d| d.texture).chain(billboards.iter().filter_map(|(_, b)| b.texture)).collect();
    let images = ngn
        .textures
        .iter()
        .enumerate()
        .map(|(i, t)| used.contains(&i).then(|| ts2::bmp::decode(&t.bmp, Some(ts2::bmp::PC_KEY))).flatten().and_then(|img| tile(&img)))
        .collect();
    Ok(Level { draws, images, billboards, start, file_bytes })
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
    b.vertices
        .iter()
        .map(|v| Vertex {
            pos: ts2::view::game_to_world(v.pos).to_array(),
            // Unchanged: `tile` already stores the rows so that t = v.
            uv: v.uv,
            // Colour mode 1 of the desktop shader: bytes 1..=3 are the colour, byte 0 the alpha.
            color: [v.color[1], v.color[2], v.color[3], v.color[0]],
        })
        .collect()
}

fn push_batch(out: &mut Vec<Draw>, set: Set, two_sided: bool, b: Batch) {
    let vertices = vertices(&b);
    for chunk in vertices.chunks(MAX_DRAW) {
        out.push(Draw { set, texture: b.texture, blend: b.blend, two_sided, vertices: chunk.to_vec() });
    }
}

/// `img` resized (nearest) to powers of two no larger than 256 and tiled for the GPU.
fn tile(img: &ts2::bmp::Image) -> Option<Image> {
    let side = |n: u32| n.next_power_of_two().clamp(8, 256) as usize;
    let (w, h) = (side(img.width), side(img.height));
    let (iw, ih) = (img.width as usize, img.height as usize);
    if iw == 0 || ih == 0 {
        return None;
    }
    let mut tiled = vec![0u8; w * h * 4];
    for y in 0..h {
        let sy = y * ih / h;
        // Row 0 in memory is the bottom of the picture.
        let fy = h - 1 - y;
        for x in 0..w {
            let sx = x * iw / w;
            let s = (sy * iw + sx) * 4;
            let [r, g, b, a] = [img.rgba[s], img.rgba[s + 1], img.rgba[s + 2], img.rgba[s + 3]];
            let o = (((fy / 8) * (w / 8) + x / 8) * 64 + morton(x % 8, fy % 8)) * 4;
            tiled[o..o + 4].copy_from_slice(&[a, b, g, r]);
        }
    }
    Some(Image { width: w as u16, height: h as u16, tiled })
}

/// Position of texel (x, y) inside an 8×8 tile: the bits of x and y interleaved, x lowest.
fn morton(x: usize, y: usize) -> usize {
    (x & 1) | ((y & 1) << 1) | ((x & 2) << 1) | ((y & 2) << 2) | ((x & 4) << 2) | ((y & 4) << 3)
}
