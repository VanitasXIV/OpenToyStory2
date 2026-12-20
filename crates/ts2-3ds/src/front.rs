//! The front end (the engine's `frontend`): the legal stills, the title and the main menu,
//! from scene 0's pictures and sprites. The pictures are on the top screen, each fitted to its
//! height: 320 × 240 in the middle of its 400 pixels, the original's 4:3. The text and the
//! arrows ("press jump", the menu's rows) are on the bottom screen, centred on it, over the
//! results screen's picture, as during a level (a deviation, the owner's choice).
//!
//! What the 3DS doesn't have yet goes back to the main menu: the options, the load screen and
//! the movie viewer; the attract demo goes back to the title. "Start game" leaves for the
//! level select.

use std::collections::HashMap;
use std::path::Path;

use citro3d::math::{ClipPlanes, Matrix4, Projection};
use citro3d::render::{ClearFlags, Target};
use citro3d::{attrib, buffer, shader, texenv, texture};
use ctru::prelude::*;
use ctru::services::gfx::{RawFrameBuffer, Screen as _, Swap};
use ts2::frontend::{FrontEnd, Pad, Screen};
use ts2::pickups::SpriteDef;
use ts2::scene::Blend;

use crate::level::{self, Set, Vertex};

/// Where the front end leaves for.
pub enum Next {
    /// "Start game": the level select.
    Select,
    /// "Exit", or the system closing the app.
    Quit,
}

/// The most vertices a frame of the front end draws (both screens).
const VERTICES: usize = 4096;

/// The picture's part of the top screen (x from 0 to 1): 320 of its 400 pixels, centred.
const LEFT: f32 = 40.0 / 400.0;
const WIDTH: f32 = 320.0 / 400.0;

/// What a draw is textured with.
#[derive(Clone, Copy)]
enum Tex {
    None,
    Picture(u32),
    Slot(i16),
    Backdrop,
}

/// Runs the front end from where `fe` is until it leaves for the level select or quits.
pub fn run(apt: &Apt, hid: &mut Hid, gfx: &Gfx, fe: &mut FrontEnd, sprites: &[Option<SpriteDef>]) -> Next {
    let game_dir = Path::new(crate::GAME_DIR);
    // Without scene 0 there is nothing to draw: straight to the level select.
    let Ok((ngn, _)) = level::read(&ts2::campaign::variant_path(game_dir, ts2::campaign::FRONT, 0)) else {
        return match fe.screen {
            Screen::Quit => Next::Quit,
            _ => Next::Select,
        };
    };
    let named = |name: &str| ngn.textures.iter().find(|t| t.name.eq_ignore_ascii_case(name));

    let mut instance = citro3d::Instance::new().expect("citro3d");
    // SAFETY: a plain call into citro3d (initialised above): a level may have left it at 30.
    unsafe { citro3d_sys::C3D_FrameRate(60.0) };
    let mut top = gfx.top_screen.borrow_mut();
    let RawFrameBuffer { width, height, .. } = top.raw_framebuffer();
    let mut top_target = instance.render_target(width, height, top, None).expect("top render target");
    let mut bottom = gfx.bottom_screen.borrow_mut();
    // The level select's console leaves it in RGB565.
    bottom.set_framebuffer_format(ctru::services::gspgpu::FramebufferFormat::Bgr8);
    bottom.set_double_buffering(true);
    let RawFrameBuffer { width, height, .. } = bottom.raw_framebuffer();
    let mut bottom_target = instance.render_target(width, height, bottom, None).expect("bottom render target");

    let library = shader::Library::from_bytes(crate::SHADER).expect("shader");
    let program = shader::Program::new(library.get(0).unwrap()).expect("shader program");
    let projection_uniform = program.get_vertex_uniform("projection").unwrap();
    let mut attrs = attrib::Info::new();
    attrs.add_loader(attrib::Register::V0, attrib::Format::Float, 3).unwrap();
    attrs.add_loader(attrib::Register::V1, attrib::Format::Float, 2).unwrap();
    attrs.add_loader(attrib::Register::V2, attrib::Format::UnsignedByte, 4).unwrap();
    // Both screens: x and y from 0 to 1, y down.
    let projection: Matrix4 = Projection::orthographic(0.0..1.0, 1.0..0.0, ClipPlanes { near: -1.0, far: 1.0 }).into();
    let textured = texenv::TexEnv::new()
        .src(texenv::Mode::BOTH, texenv::Source::Texture0, Some(texenv::Source::PrimaryColor), None)
        .func(texenv::Mode::BOTH, texenv::CombineFunc::Modulate)
        .scale(texenv::Mode::RGB, texenv::Scale::X2);
    let untextured = texenv::TexEnv::new()
        .src(texenv::Mode::BOTH, texenv::Source::PrimaryColor, None, None)
        .func(texenv::Mode::BOTH, texenv::CombineFunc::Replace)
        .scale(texenv::Mode::RGB, texenv::Scale::X2);

    // A frame's vertices go into one of two blocks of linear memory, alternated, as a level's
    // moving geometry does.
    let blocks: [(buffer::Info, *mut Vertex); 2] = std::array::from_fn(|_| {
        let mut v: Vec<Vertex, ctru::linear::LinearAllocator> = Vec::with_capacity_in(VERTICES, ctru::linear::LinearAllocator);
        v.resize(VERTICES, Vertex { pos: [0.0; 3], uv: [0.0; 2], color: [0; 4] });
        let ptr = v.as_mut_ptr();
        let mut info = buffer::Info::new();
        info.add(buffer::Buffer::new_in_linear(v), attrs.permutation()).unwrap();
        (info, ptr)
    });
    let mut block = 0;

    let backdrop = level::results_picture(game_dir).and_then(|(img, corner)| Some((crate::upload(&img)?, corner)));
    // Pictures and sprite textures, uploaded the first time they're drawn.
    let mut pictures: HashMap<u32, Option<(texture::Texture, [f32; 2])>> = HashMap::new();
    let mut slots: HashMap<i16, Option<(texture::Texture, [f32; 2])>> = HashMap::new();
    let mut vertices: Vec<Vertex> = Vec::with_capacity(VERTICES);
    let mut frame_start = std::time::Instant::now();
    let mut acc = 0.0f32;

    while apt.main_loop() {
        hid.scan_input();
        let held = hid.keys_held();
        let (cx, cy) = hid.circlepad_position();
        let bits = [
            (held.contains(KeyPad::DPAD_UP) || cy > 80, Pad::UP),
            (held.contains(KeyPad::DPAD_DOWN) || cy < -80, Pad::DOWN),
            (held.contains(KeyPad::DPAD_LEFT) || cx < -80, Pad::LEFT),
            (held.contains(KeyPad::DPAD_RIGHT) || cx > 80, Pad::RIGHT),
            (held.intersects(KeyPad::A | KeyPad::START), Pad::JUMP | Pad::ENTER),
            (held.contains(KeyPad::B), Pad::CANCEL),
        ];
        let pad = Pad(bits.iter().filter(|(on, _)| *on).fold(0, |a, (_, b)| a | b));
        // 60 ticks a second, whatever the frame rate; a stall doesn't run a burst.
        acc += frame_start.elapsed().as_secs_f32().min(0.1);
        frame_start = std::time::Instant::now();
        while acc >= 1.0 / 60.0 {
            acc -= 1.0 / 60.0;
            fe.tick(pad);
        }
        // No sound on the 3DS yet: the sounds, music and movies asked for are let go.
        fe.events.clear();
        match fe.screen {
            Screen::Select => return Next::Select,
            Screen::Quit => return Next::Quit,
            // Not on the 3DS yet: the attract demo (back to the title), the options, the load
            // screen and the movie viewer (back to the main menu).
            Screen::Loading(0) | Screen::Demo(_) => fe.demo_done(),
            Screen::Options | Screen::Saves | Screen::Movies => fe.level_quit(),
            _ => {}
        }

        let frame = fe.frame(sprites);
        // What this frame draws, uploaded the first time.
        if let Some(p) = frame.picture {
            pictures.entry(p).or_insert_with(|| {
                let t = named(&format!("bgr{p:02}")).or_else(|| named(&format!("tex{p:02}")))?;
                let (img, corner) = level::fit_picture(&t.bmp)?;
                Some((crate::upload(&img)?, corner))
            });
        }
        let used = frame.quads.iter().filter_map(|q| sprites.get(q.sprite)?.as_ref().map(|d| d.texture)).chain((!frame.glyphs.is_empty()).then_some(31));
        for slot in used {
            slots.entry(slot).or_insert_with(|| {
                let t = named(&format!("tex{slot:02}"))?;
                let (w, h, _) = t.dimensions()?;
                Some((crate::upload(&level::texture_image(&t.bmp)?)?, [(w as f32).abs(), (h as f32).abs()]))
            });
        }

        // The top screen: the picture, then the fade.
        vertices.clear();
        let mut top_draws: Vec<(Tex, Blend, std::ops::Range<u16>)> = Vec::new();
        let mut bottom_draws: Vec<(Tex, Blend, std::ops::Range<u16>)> = Vec::new();
        let grey = [0x80, 0x80, 0x80, 0xFF];
        let quad = |x0: f32, y0: f32, x1: f32, y1: f32, uv: [f32; 4], color: [u8; 4]| {
            let v = |x: f32, y: f32, u: f32, w: f32| Vertex { pos: [x, y, 0.0], uv: [u, w], color };
            [v(x0, y0, uv[0], uv[1]), v(x1, y0, uv[2], uv[1]), v(x1, y1, uv[2], uv[3]), v(x0, y0, uv[0], uv[1]), v(x1, y1, uv[2], uv[3]), v(x0, y1, uv[0], uv[3])]
        };
        if let Some(p) = frame.picture
            && let Some(Some((_, [cu, cv]))) = pictures.get(&p)
        {
            push(&mut vertices, &mut top_draws, Tex::Picture(p), Blend::Opaque, quad(LEFT, 0.0, LEFT + WIDTH, 1.0, [0.0, 0.0, *cu, *cv], grey));
        }
        let veil = |a: u8| quad(0.0, 0.0, 1.0, 1.0, [0.0; 4], [0, 0, 0, a]);
        if frame.veil != 0 {
            push(&mut vertices, &mut top_draws, Tex::None, Blend::Alpha, veil(frame.veil));
        }
        let fade = ((0x80 - frame.brightness.clamp(0, 0x80)) * 2).min(0xFF) as u8;
        if fade != 0 {
            push(&mut vertices, &mut top_draws, Tex::None, Blend::Alpha, veil(fade));
        }
        // The bottom screen: its picture, the sprites and letters (laid out 320 × 256, in pixels
        // on the bottom screen's 320 × 240, moved to its middle), then the same fade.
        if let Some((_, [cu, cv])) = &backdrop {
            push(&mut vertices, &mut bottom_draws, Tex::Backdrop, Blend::Opaque, quad(0.0, 0.0, 1.0, 1.0, [0.0, 0.0, *cu, *cv], grey));
        }
        let spans = frame.quads.iter().map(|q| (q.pos[1], q.pos[1] + q.size[1])).chain(frame.glyphs.iter().map(|g| (g.pos[1], g.pos[1] + g.size[1])));
        let (top, bottom) = spans.fold((f32::MAX, f32::MIN), |(a, b), (y0, y1)| (a.min(y0), b.max(y1)));
        let shift = if top <= bottom { 120.0 - (top + bottom) / 2.0 } else { 0.0 };
        let place = |y: f32| (y + shift) / 240.0;
        let texture = |slot: i16| slots.get(&slot)?.as_ref().map(|(_, size)| (slot as usize, *size));
        for b in ts2::hud::batches(&frame.quads, sprites, &texture) {
            let v = b.vertices.iter().map(|v| {
                let mut v = level::hud_vertex(v);
                v.pos[1] = place(v.pos[1] * 256.0);
                v
            });
            push(&mut vertices, &mut bottom_draws, b.texture.map_or(Tex::None, |s| Tex::Slot(s as i16)), b.blend, v);
        }
        for g in &frame.glyphs {
            let (x0, y0) = (g.pos[0] / g.width, place(g.pos[1]));
            let (x1, y1) = ((g.pos[0] + g.size[0]) / g.width, place(g.pos[1] + g.size[1]));
            let (u0, v0) = (g.cell[0] as f32 / 255.0, g.cell[1] as f32 / 255.0);
            let (u1, v1) = ((g.cell[0] as f32 + 31.0) / 255.0, (g.cell[1] as f32 + 31.0) / 255.0);
            push(&mut vertices, &mut bottom_draws, Tex::Slot(31), Blend::Alpha, quad(x0, y0, x1, y1, [u0, v0, u1, v1], grey));
        }
        if frame.veil != 0 {
            push(&mut vertices, &mut bottom_draws, Tex::None, Blend::Alpha, veil(frame.veil));
        }
        if fade != 0 {
            push(&mut vertices, &mut bottom_draws, Tex::None, Blend::Alpha, veil(fade));
        }

        let (block_info, block_ptr) = &blocks[block];
        // SAFETY: `push` keeps `vertices` within VERTICES, the block's length; the GPU last read
        // this block two frames ago, and the frame since began after it finished.
        unsafe {
            std::ptr::copy_nonoverlapping(vertices.as_ptr(), *block_ptr, vertices.len());
            let _ = ctru_sys::GSPGPU_FlushDataCache(block_ptr.cast(), (vertices.len() * std::mem::size_of::<Vertex>()) as u32);
        }
        let bound = |t: Tex| -> Option<&texture::Texture> {
            match t {
                Tex::None => None,
                Tex::Picture(p) => pictures.get(&p)?.as_ref().map(|t| &t.0),
                Tex::Slot(s) => slots.get(&s)?.as_ref().map(|t| &t.0),
                Tex::Backdrop => backdrop.as_ref().map(|b| &b.0),
            }
        };
        instance.render_frame_with(|mut frame| {
            for (target, draws) in [(&mut top_target, &top_draws), (&mut bottom_target, &bottom_draws)] {
                target.clear(ClearFlags::COLOR, 0, 0);
                frame.select_render_target(target).unwrap();
                frame.bind_program(&program);
                frame.set_attr_info(&attrs);
                frame.bind_vertex_uniform(projection_uniform, projection);
                frame.set_cull_face(citro3d::render::effect::CullMode::None);
                for (tex, mode, range) in draws {
                    match bound(*tex) {
                        Some(t) => {
                            frame.bind_texture(texture::Index::Texture0, t);
                            frame.set_texenvs(&[textured]);
                        }
                        None => frame.set_texenvs(&[untextured]),
                    }
                    crate::blend(*mode, Set::Near);
                    // SAFETY: plain calls into citro3d: no depth, and every texel not keyed
                    // out passes (the title's pulsing text is faint at times).
                    unsafe {
                        citro3d_sys::C3D_DepthTest(false, ctru_sys::GPU_ALWAYS, ctru_sys::GPU_WRITE_COLOR);
                        citro3d_sys::C3D_AlphaTest(true, ctru_sys::GPU_GREATER, 0);
                    }
                    let _ = frame.draw_arrays(buffer::Primitive::Triangles, block_info, Some(range.clone()));
                }
            }
            frame
        });
        block ^= 1;
    }
    Next::Quit
}

/// Appends one draw's vertices and its range (inclusive, as `draw_arrays` takes it); an empty
/// draw, or one past the block, is left out.
fn push(vertices: &mut Vec<Vertex>, draws: &mut Vec<(Tex, Blend, std::ops::Range<u16>)>, tex: Tex, blend: Blend, v: impl IntoIterator<Item = Vertex>) {
    let start = vertices.len();
    vertices.extend(v);
    if vertices.len() > VERTICES {
        vertices.truncate(start);
        return;
    }
    if vertices.len() > start {
        draws.push((tex, blend, start as u16..(vertices.len() - 1) as u16));
    }
}
