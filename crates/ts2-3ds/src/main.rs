//! OpenToyStory2 on the Nintendo 3DS: level 1, read from the player's own game files on the
//! SD card (`sdmc:/3ds/ts2/`, the folder with `toy2.exe` and `data\`), drawn with citro3d on
//! the top screen. Buzz runs the engine's game (for now a box marks him) with the follow
//! camera; the bottom screen shows what it costs.
//!
//! Controls: circle pad runs, B jumps, A stomps / spins, D-pad left/right swing the camera,
//! touching the bottom screen puts it behind Buzz.
//! SELECT switches to a free camera (circle pad moves, D-pad turns, L/R go down/up, Y toggles
//! the low-detail set) and back, printing the view as a desktop `fix:` word. START quits.

mod level;
mod play;

use citro3d::math::{AspectRatio, ClipPlanes, Matrix4, Projection};
use citro3d::render::{ClearFlags, DepthFormat, Target};
use citro3d::{attrib, buffer, shader, texenv, texture};
use ctru::prelude::*;
use ctru::services::gfx::{RawFrameBuffer, Screen};
use level::Set;
use ts2::scene::Blend;

static SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/level.shbin"));
static MODEL_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/model.shbin"));

/// Where the game files go on the SD card.
const GAME_DIR: &str = "sdmc:/3ds/ts2";
const LEVEL: usize = 1;
const SKY: u32 = 0x10_10_18_FF;

fn main() {
    let apt = Apt::new().expect("APT");
    let mut hid = Hid::new().expect("HID");
    let gfx = Gfx::new().expect("graphics");
    let _console = Console::new(gfx.bottom_screen.borrow_mut());

    println!("OpenToyStory2 for Nintendo 3DS");
    println!("loading level {LEVEL} from {GAME_DIR} ...");
    let free_before = linear_free();
    let game_dir = std::path::Path::new(GAME_DIR);
    let level_path = level::path(game_dir, LEVEL);
    let (ngn, file_bytes) = match level::read(&level_path) {
        Ok(l) => l,
        Err(e) => {
            println!("\x1b[31mcould not load the level:\x1b[0m\n{e}");
            println!("\nCopy your game's toy2.exe and data\\ folder to");
            println!("{GAME_DIR}/ on the SD card.\n\nPress START to exit.");
            wait_for_start(&apt, &mut hid, &gfx);
            return;
        }
    };
    let exe = std::fs::read(game_dir.join("toy2.exe")).ok().and_then(|b| ts2::formats::exe::Exe::parse(b).ok());
    // The laser beam's sprite sheet and the particles' (the exe's sprite table) join the
    // textures uploaded.
    let beam_sprite = exe.as_ref().and_then(|e| ts2::laser::beam_sprite(e, &ngn));
    let sprites = exe.as_ref().map(|e| ts2::hud::sprite_table(e, LEVEL)).unwrap_or_default();
    // A sprite's texture slot `n` is the level's `texNN`, with its size.
    let mut slots = std::collections::HashMap::new();
    for slot in sprites.iter().flatten().map(|d| d.texture) {
        let name = format!("tex{slot:02}");
        if let Some(i) = ngn.textures.iter().position(|t| t.name.eq_ignore_ascii_case(&name))
            && let Some((w, h, _)) = ngn.textures[i].dimensions()
        {
            slots.insert(slot, (i, [(w as f32).abs(), (h as f32).abs()]));
        }
    }
    let mut extra: Vec<usize> = beam_sprite.map(|b| b.0).into_iter().chain(slots.values().map(|t| t.0)).collect();
    // The player's model (the level's creature 0) and its animations; its textures join too.
    let model = ngn.creatures.iter().position(|c| c.id == 0);
    let anims: Vec<ts2::formats::anim::Animation> = model.map(|ci| ngn.creatures[ci].animations.iter().filter_map(|a| ts2::formats::anim::parse(a).ok()).collect()).unwrap_or_default();
    let laser_table = exe.as_ref().and_then(|e| e.at(0x4DF294, 32).ok()).map(|b| b.to_vec()).unwrap_or_default();
    if let Some(ci) = model {
        let c = &ngn.creatures[ci];
        let rest = ts2::scene::creature_batches_matrices(&ngn, c, [0.0; 3], 0.0, 1.0, &vec![None; c.nodes.len()]);
        extra.extend(rest.iter().filter_map(|b| b.texture));
    }
    let level = level::build(&ngn, &extra);
    let (mut game, notes) = play::load(&level_path, &ngn, exe.as_ref(), LEVEL);
    drop(exe);
    // Drawing the model needs only its creature and the textures' names (their indices).
    let mut ngn = ngn;
    ngn.chunks = Vec::new();
    ngn.specials = Vec::new();
    ngn.layers = Vec::new();
    for t in &mut ngn.textures {
        t.bmp = Vec::new();
    }
    let model = model.map(|ci| ngn.creatures.swap_remove(ci));
    ngn.creatures = Vec::new();
    // Its triangles laid out once: a frame only poses and lights the vertices.
    let layout = model.as_ref().map(|c| ts2::scene::ModelLayout::new(&ngn, c));
    for n in notes {
        println!("{n}");
    }
    println!("level.ngn       {:6} KB", file_bytes / 1024);
    println!("triangles       {:6}", level.triangles());
    println!("vertices        {:6} KB", level.vertex_bytes() / 1024);
    println!("textures {:2}     {:6} KB", level.images.iter().flatten().count(), level.texture_bytes() / 1024);

    let mut instance = citro3d::Instance::new().expect("citro3d");
    let mut top = gfx.top_screen.borrow_mut();
    let RawFrameBuffer { width, height, .. } = top.raw_framebuffer();
    let mut target = instance.render_target(width, height, top, Some(DepthFormat::Depth24Stencil8)).expect("render target");

    let library = shader::Library::from_bytes(SHADER).expect("shader");
    let program = shader::Program::new(library.get(0).unwrap()).expect("shader program");
    let projection_uniform = program.get_vertex_uniform("projection").unwrap();

    let mut attrs = attrib::Info::new();
    attrs.add_loader(attrib::Register::V0, attrib::Format::Float, 3).unwrap();
    attrs.add_loader(attrib::Register::V1, attrib::Format::Float, 2).unwrap();
    attrs.add_loader(attrib::Register::V2, attrib::Format::UnsignedByte, 4).unwrap();

    // Buzz's model, posed and lit on the GPU: its vertices go up once, and a frame sends only
    // each node's placement and the light (a model with more nodes than the shader takes is
    // posed on the CPU, as the moving geometry).
    let model_library = shader::Library::from_bytes(MODEL_SHADER).expect("model shader");
    let model_program = shader::Program::new(model_library.get(0).unwrap()).expect("model shader program");
    let model_uniform = |name| model_program.get_vertex_uniform(name).unwrap();
    let (model_projection, bones_uniform, light_uniform, colour_uniform) = (model_uniform("projection"), model_uniform("bones"), model_uniform("light"), model_uniform("colour"));
    let mut model_attrs = attrib::Info::new();
    model_attrs.add_loader(attrib::Register::V0, attrib::Format::Float, 4).unwrap();
    model_attrs.add_loader(attrib::Register::V1, attrib::Format::Float, 4).unwrap();
    model_attrs.add_loader(attrib::Register::V2, attrib::Format::Float, 2).unwrap();
    model_attrs.add_loader(attrib::Register::V3, attrib::Format::UnsignedByte, 4).unwrap();
    let gpu_model = layout.as_ref().filter(|l| l.nodes() <= level::BONES).map(|l| {
        let (v, ranges) = level::model_vertices(l);
        let mut info = buffer::Info::new();
        info.add(buffer::Buffer::new(&v), model_attrs.permutation()).unwrap();
        (info, ranges)
    });
    let mut bones: Vec<citro3d::math::FVec4> = Vec::with_capacity(3 * level::BONES);

    // GPU copies: one vertex buffer per draw, one texture per used level texture.
    let draws: Vec<(level::Draw, buffer::Info)> = level
        .draws
        .into_iter()
        .map(|mut d| {
            let mut info = buffer::Info::new();
            info.add(buffer::Buffer::new(&d.vertices), attrs.permutation()).unwrap();
            d.vertices = Vec::new();
            (d, info)
        })
        .collect();
    let textures: Vec<Option<texture::Texture>> = level
        .images
        .iter()
        .map(|img| {
            let img = img.as_ref()?;
            let mut t = texture::Texture::new(texture::TextureParameters::new_2d(img.width, img.height, texture::ColorFormat::Rgba8)).ok()?;
            t.load_image(&img.tiled, texture::Face::default()).ok()?;
            // Nearest, as the desktop viewer samples them: linear filtering would also bleed the
            // keyed green into the edges of cut-outs.
            t.set_filter(texture::Filter::Nearest, texture::Filter::Nearest);
            t.set_wrap(texture::Wrap::Repeat, texture::Wrap::Repeat);
            Some(t)
        })
        .collect();
    drop(level.images);
    println!("linear memory used {:5} KB", (free_before.saturating_sub(linear_free())) / 1024);
    println!("linear memory free {:5} KB", linear_free() / 1024);
    println!();
    println!("circle pad run, B jump, A stomp");
    println!("D-pad camera, SELECT free");
    println!("camera, START quit");

    let textured = texenv::TexEnv::new()
        .src(texenv::Mode::BOTH, texenv::Source::Texture0, Some(texenv::Source::PrimaryColor), None)
        .func(texenv::Mode::BOTH, texenv::CombineFunc::Modulate)
        .scale(texenv::Mode::RGB, texenv::Scale::X2);
    let untextured = texenv::TexEnv::new()
        .src(texenv::Mode::BOTH, texenv::Source::PrimaryColor, None, None)
        .func(texenv::Mode::BOTH, texenv::CombineFunc::Replace)
        .scale(texenv::Mode::RGB, texenv::Scale::X2);

    let billboards: [Vec<ts2::scene::Billboard>; 2] =
        [Set::Far, Set::Near].map(|s| level.billboards.iter().filter(|(bs, _)| *bs == s).map(|(_, b)| b.clone()).collect());
    println!("billboards      {:6}", billboards[0].len() + billboards[1].len());

    // The view follows Buzz. `camera.txt` beside the game files, holding a desktop
    // `fix:x,y,z,yaw,pitch` word, starts in the free camera there instead.
    let fixed = std::fs::read_to_string(format!("{GAME_DIR}/camera.txt")).ok().and_then(|s| parse_fix(&s));
    let mut free = fixed.is_some() || game.player.is_none();
    let mut cam = fixed.or(game.orig_cam.as_ref().map(ts2::view::follow_view)).unwrap_or(ts2::view::Camera { pos: glam29::Vec3::ZERO, yaw: 0.0, pitch: 0.0 });
    let mut pressed = play::Pressed::default();
    let mut show_far = true;
    let mut frames = 0u32;
    let mut last = std::time::Instant::now();
    let mut frame_start = std::time::Instant::now();
    // A frame's moving geometry (billboards, Buzz, beams, particles) goes into one of two
    // blocks of linear memory, reused every frame and alternated, so the CPU never writes the
    // block the GPU may still be drawing from; each draw is a range of it.
    let mut dynamic: Vec<level::Vertex> = Vec::with_capacity(DYNAMIC);
    let blocks: [(buffer::Info, *mut level::Vertex); 2] = std::array::from_fn(|_| {
        let mut v: Vec<level::Vertex, ctru::linear::LinearAllocator> = Vec::with_capacity_in(DYNAMIC, ctru::linear::LinearAllocator);
        v.resize(DYNAMIC, level::Vertex { pos: [0.0; 3], uv: [0.0; 2], color: [0; 4] });
        let ptr = v.as_mut_ptr();
        let mut info = buffer::Info::new();
        info.add(buffer::Buffer::new_in_linear(v), attrs.permutation()).unwrap();
        (info, ptr)
    });
    let mut block = 0;
    let mut posed: Vec<ts2::scene::GpuVertex> = Vec::new();
    // Where a frame's time goes (milliseconds, summed over the 2 s the frame rate is counted):
    // the game's ticks, rebuilding the billboards, Buzz's model, the beams and particles, and
    // the GPU (drawing, then waiting for the screen); and the game ticks, rebuilt vertices
    // and draws.
    let mut cost = [0f32; 5];
    let (mut ticks_run, mut verts_built, mut draw_calls) = (0u32, 0usize, 0usize);

    while apt.main_loop() {
        hid.scan_input();
        let held = hid.keys_held();
        let down = hid.keys_down();
        // Game time: a long stall (loading, the HOME menu) doesn't run a burst of ticks.
        let dt = frame_start.elapsed().as_secs_f32().min(0.1);
        frame_start = std::time::Instant::now();
        if down.contains(KeyPad::START) {
            break;
        }
        let mut t = std::time::Instant::now();
        let lap = |k: usize, t: &mut std::time::Instant, cost: &mut [f32; 5]| {
            cost[k] += t.elapsed().as_secs_f32() * 1000.0;
            *t = std::time::Instant::now();
        };
        if down.contains(KeyPad::SELECT) && game.player.is_some() {
            free = !free;
            print!("\x1b[26;1Hfix:{:.2},{:.2},{:.2},{:.3},{:.3}      ", cam.pos.x, cam.pos.y, cam.pos.z, cam.yaw, cam.pitch);
        }
        if free {
            if down.contains(KeyPad::Y) {
                show_far = !show_far;
            }
            steer(&mut cam, &hid, held);
        } else {
            // As the desktop runs them: Buzz's ticks, first person in place of the follow
            // camera, then his shots, which hit before the creatures move.
            let circle = hid.circlepad_position();
            let (input, camera) = play::input(&game, held, down, circle, &mut pressed);
            let frame = game.buzz_frame(input, dt, camera);
            ticks_run += frame.ticks;
            let pad = play::look_pad(&game, held, circle, frame.ticks, &mut pressed);
            // Sound isn't on the 3DS yet.
            let _sounds = game.first_person_frame(frame.ticks, pad, [false; 2]);
            game.follow_camera(frame.ticks, ts2::camera::DISTANCE);
            if let Some(p) = &game.player {
                if p.first_person != 0 {
                    cam = ts2::view::first_person_view(p, &game.look);
                } else if let Some(c) = &game.orig_cam {
                    cam = ts2::view::follow_view(c);
                }
            }
            let f = cam.forward();
            game.shots_frame(glam29::Vec3::from(ts2::view::world_to_game(cam.pos)), glam29::Vec3::new(f.x, -f.y, -f.z), None, false);
            // Each tick: particles, rain, rewards, pickups put out, the beams' lives.
            game.effects_frame(frame.ticks, ts2::view::world_to_game(cam.pos), ts2::boxes::angle12(f.x, -f.z), |_| {});
        }

        lap(0, &mut t, &mut cost);
        let projection: Matrix4 = Projection::perspective(55f32.to_radians(), AspectRatio::TopScreen, ClipPlanes { near: 0.05, far: 300.0 }).into();
        let view = Matrix4::from(to_c3d(cam.view()));
        let mvp = projection * view;

        // Billboards face the camera (game space: +Y down, +Z forward).
        let right = glam29::Vec3::new(cam.yaw.cos(), 0.0, cam.yaw.sin());
        let up = right.cross(cam.forward());
        let to_game = |v: glam29::Vec3| [v.x, -v.y, -v.z];
        dynamic.clear();
        let mut bb_draws = Vec::new();
        for (set, list) in [Set::Far, Set::Near].into_iter().zip(&billboards) {
            for b in ts2::scene::billboard_batches(list, to_game(right), to_game(up)) {
                emit(&mut dynamic, &mut bb_draws, set, b.texture, b.blend, b.vertices.iter().map(level::vertex));
            }
        }
        lap(1, &mut t, &mut cost);
        // Buzz, from his move table's two layers and lit by the level's light, as the desktop
        // draws him (without blending between ticks); a box if the level has no model for
        // him. Not in first person but its entry and exit (the eye is inside him).
        let light = ts2::scene::ModelLight::new(game.lights.direction, game.lights.colour);
        if let Some(p) = game.player.as_ref().filter(|p| free || p.first_person < 3 || p.first_person == 5) {
            match (model.as_ref().zip(layout.as_ref()), p.anim.as_ref().and_then(|a| a.pose())) {
                (Some((c, layout)), Some(pose)) => {
                    if !ts2::view::player_blinking(p) {
                        let layer = |(ai, f): (usize, f32)| anims.get(ai).map(|a| (a, f));
                        let overlay = ts2::view::player_overlay(p, &pose, &laser_table);
                        let matrices = ts2::scene::layered_matrices(c.nodes.len(), layer(pose.base), layer(overlay));
                        let yaw = p.facing as f32 / 4096.0 * std::f32::consts::TAU + std::f32::consts::PI;
                        if let Some((_, ranges)) = &gpu_model {
                            bones.clear();
                            bones.extend(layout.node_affines(p.pos.to_array(), yaw, 1.0, &matrices).iter().flat_map(level::world_rows));
                            bb_draws.extend(ranges.iter().map(|(tex, mode, range)| (Set::Near, *tex, *mode, range.clone(), true)));
                        } else {
                            posed.clear();
                            layout.fill(p.pos.to_array(), yaw, 1.0, &matrices, Some(&light), &mut posed);
                            let mut at = 0;
                            for d in layout.draws() {
                                emit(&mut dynamic, &mut bb_draws, Set::Near, d.texture, d.blend, posed[at..at + d.len()].iter().map(level::vertex));
                                at += d.len();
                            }
                        }
                    }
                }
                _ => emit(&mut dynamic, &mut bb_draws, Set::Near, None, Blend::Opaque, play::marker(p.pos.to_array()).into_iter()),
            }
        }
        lap(2, &mut t, &mut cost);
        // Laser beams, facing the camera.
        // Thin, dark red and added on top: from behind Buzz the beam is mostly hidden by him, as
        // on the desktop; the impact's flash is what shows (particles, not drawn here yet).
        for b in game.lasers.beams_batches(glam29::Vec3::from(ts2::view::world_to_game(cam.pos)), beam_sprite) {
            emit(&mut dynamic, &mut bb_draws, Set::Near, b.texture, b.blend, b.vertices.iter().map(level::vertex));
        }
        // Particles (0x445980): impacts, sparks, smoke, sparkles; facing the camera.
        {
            let f = cam.forward();
            let r = f.cross(glam29::Vec3::Y).normalize_or_zero();
            let u = r.cross(f).normalize_or_zero();
            let texture = |slot: i16| slots.get(&slot).copied();
            for b in game.particles.batches(&sprites, &texture, glam29::Vec3::from(to_game(r)), glam29::Vec3::from(to_game(u))) {
                emit(&mut dynamic, &mut bb_draws, Set::Near, b.texture, b.blend, b.vertices.iter().map(level::vertex));
            }
        }
        // Into this frame's block, out of the CPU's cache for the GPU to read.
        verts_built += dynamic.len();
        let (block_info, block_ptr) = &blocks[block];
        // SAFETY: `dynamic` never holds more than DYNAMIC vertices, the block's length; the GPU
        // last read this block two frames ago, and the frame since began after it finished.
        unsafe {
            std::ptr::copy_nonoverlapping(dynamic.as_ptr(), *block_ptr, dynamic.len());
            let _ = ctru_sys::GSPGPU_FlushDataCache(block_ptr.cast(), (dynamic.len() * std::mem::size_of::<level::Vertex>()) as u32);
        }

        draw_calls += draws.len() + bb_draws.len();
        lap(3, &mut t, &mut cost);
        instance.render_frame_with(|mut frame| {
            target.clear(ClearFlags::ALL, SKY, 0);
            frame.select_render_target(&target).unwrap();
            frame.bind_program(&program);
            frame.set_attr_info(&attrs);
            frame.bind_vertex_uniform(projection_uniform, mvp);
            // The light for the model shader: the way it travels negated, in world axes.
            let d = light.dir;
            let (light_dir, light_colour) = (citro3d::math::FVec4::new(-d[0], d[1], d[2], 0.0), citro3d::math::FVec4::new(light.colour[0], light.colour[1], light.colour[2], 0.0));
            let mut on_model = false;
            for set in [Set::Far, Set::Near] {
                if set == Set::Far && !show_far {
                    continue;
                }
                let scenery = draws.iter().filter(|(d, _)| d.set == set).map(|(d, info)| (d.texture, d.blend, d.two_sided, info, None, false));
                let moving = bb_draws.iter().filter(|b| b.0 == set).map(|(_, t, b, range, model)| match (model, &gpu_model) {
                    (true, Some((info, _))) => (*t, *b, true, info, Some(range.clone()), true),
                    _ => (*t, *b, true, block_info, Some(range.clone()), false),
                });
                for (tex, mode, two_sided, info, range, model) in scenery.chain(moving) {
                    // Switch shaders only where the model's draws begin and end.
                    if model != on_model {
                        on_model = model;
                        if model {
                            frame.bind_program(&model_program);
                            frame.set_attr_info(&model_attrs);
                            frame.bind_vertex_uniform(model_projection, mvp);
                            frame.bind_vertex_uniform(bones_uniform, bones.as_slice());
                            frame.bind_vertex_uniform(light_uniform, light_dir);
                            frame.bind_vertex_uniform(colour_uniform, light_colour);
                        } else {
                            frame.bind_program(&program);
                            frame.set_attr_info(&attrs);
                            frame.bind_vertex_uniform(projection_uniform, mvp);
                        }
                    }
                    match tex.and_then(|t| textures.get(t)?.as_ref()) {
                        Some(t) => {
                            frame.bind_texture(texture::Index::Texture0, t);
                            frame.set_texenvs(&[textured]);
                        }
                        None => frame.set_texenvs(&[untextured]),
                    }
                    frame.set_cull_face(if two_sided { citro3d::render::effect::CullMode::None } else { citro3d::render::effect::CullMode::BackCounterClockwise });
                    blend(mode, set);
                    let _ = frame.draw_arrays(buffer::Primitive::Triangles, info, range);
                }
            }
            frame
        });
        block ^= 1;
        lap(4, &mut t, &mut cost);

        frames += 1;
        if last.elapsed().as_secs() >= 2 {
            let fps = frames as f32 / last.elapsed().as_secs_f32();
            // Buzz's feet in game units, else the free camera's place.
            let p = game.player.as_ref().filter(|_| !free).map_or(ts2::view::world_to_game(cam.pos), |b| b.pos.to_array());
            print!("\x1b[28;1H{fps:4.1} fps  at {:6.0} {:6.0} {:6.0} ", p[0], p[1], p[2]);
            let n = frames as f32;
            let ms = cost.map(|c| c / n);
            print!(
                "\x1b[21;1Hms/frame  game {:5.1}  billbd {:5.1}\x1b[22;1H          buzz {:5.1}  fx     {:5.1}\x1b[23;1H          gpu  {:5.1}  total  {:5.1}\x1b[24;1Hticks/frame {:4.2}  draws {:4.0}\x1b[25;1Hvertices rebuilt/frame {:6.0}  ",
                ms[0],
                ms[1],
                ms[2],
                ms[3],
                ms[4],
                ms.iter().sum::<f32>(),
                ticks_run as f32 / n,
                draw_calls as f32 / n,
                verts_built as f32 / n,
            );
            (cost, ticks_run, verts_built, draw_calls) = ([0.0; 5], 0, 0, 0);
            let _ = std::io::Write::flush(&mut std::io::stdout());
            (frames, last) = (0, std::time::Instant::now());
        }
    }
}

/// The most vertices of moving geometry a frame draws (a block's length; a draw's range is u16).
const DYNAMIC: usize = 32768;

/// Appends one draw of `set` to the frame's moving geometry: its vertices into `dynamic`, its
/// range (inclusive, as `draw_arrays` takes it) into `draws`. An empty draw, or one that would
/// overflow the block, is left out.
fn emit(
    dynamic: &mut Vec<level::Vertex>,
    draws: &mut Vec<(Set, Option<usize>, Blend, std::ops::Range<u16>, bool)>,
    set: Set,
    texture: Option<usize>,
    blend: Blend,
    vertices: impl ExactSizeIterator<Item = level::Vertex>,
) {
    let (start, n) = (dynamic.len(), vertices.len());
    if n == 0 || start + n > DYNAMIC {
        return;
    }
    dynamic.extend(vertices);
    draws.push((set, texture, blend, start as u16..(start + n - 1) as u16, false));
}

/// Free camera: circle pad walks along the view, the D-pad turns, L and R sink and rise.
fn steer(cam: &mut ts2::view::Camera, hid: &Hid, held: KeyPad) {
    let (cx, cy) = hid.circlepad_position();
    let dead = |v: i16| if v.abs() < 20 { 0.0 } else { v as f32 / 156.0 };
    let speed = if held.contains(KeyPad::B) { 0.5 } else { 0.15 };
    let fwd = cam.forward();
    let flat = glam29::Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
    let right = glam29::Vec3::new(-flat.z, 0.0, flat.x);
    cam.pos += (flat * dead(cy) + right * dead(cx)) * speed;
    if held.contains(KeyPad::R) {
        cam.pos.y += speed;
    }
    if held.contains(KeyPad::L) {
        cam.pos.y -= speed;
    }
    let turn = 0.035;
    if held.contains(KeyPad::DPAD_LEFT) {
        cam.yaw -= turn;
    }
    if held.contains(KeyPad::DPAD_RIGHT) {
        cam.yaw += turn;
    }
    if held.contains(KeyPad::DPAD_UP) {
        cam.pitch = (cam.pitch + turn).min(1.4);
    }
    if held.contains(KeyPad::DPAD_DOWN) {
        cam.pitch = (cam.pitch - turn).max(-1.4);
    }
}

/// Blending, depth writes and alpha test for a material's blend mode (0x4B6320). The original
/// clears depth between the low-detail set and the detailed one, so the detailed set always
/// covers it (0x4CDDD0). Here each set gets its own half of the depth range instead (larger is
/// nearer): the low-detail set [0, 0.5], the detailed set [0.5, 1]. Same result, no clear.
fn blend(b: Blend, set: Set) {
    use ctru_sys::*;
    let (src, dst, write) = match b {
        Blend::Opaque => (GPU_ONE, GPU_ZERO, GPU_WRITE_ALL),
        Blend::Alpha => (GPU_SRC_ALPHA, GPU_ONE_MINUS_SRC_ALPHA, GPU_WRITE_COLOR),
        Blend::Additive => (GPU_SRC_ALPHA, GPU_ONE, GPU_WRITE_COLOR),
        Blend::Darken => (GPU_ZERO, GPU_ONE_MINUS_SRC_COLOR, GPU_WRITE_COLOR),
    };
    unsafe {
        // citro3d's default map is (scale -1, offset 0): depth = -z, 0 far .. 1 near.
        match set {
            Set::Far => citro3d_sys::C3D_DepthMap(true, -0.5, 0.0),
            Set::Near => citro3d_sys::C3D_DepthMap(true, -0.5, 0.5),
        }
        citro3d_sys::C3D_DepthTest(true, GPU_GREATER, write);
        citro3d_sys::C3D_AlphaBlend(GPU_BLEND_ADD, GPU_BLEND_ADD, src, dst, src, dst);
        // Keyed texels (the PC textures' pure green) are cut out, at half alpha as the desktop
        // shader does.
        citro3d_sys::C3D_AlphaTest(true, GPU_GREATER, 0x7F);
    }
}

/// A desktop viewer `fix:x,y,z,yaw,pitch` word (world units, radians), as its F7 prints.
fn parse_fix(s: &str) -> Option<ts2::view::Camera> {
    let w = s.split_whitespace().find_map(|w| w.strip_prefix("fix:"))?;
    let v: Vec<f32> = w.split(',').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let [x, y, z, yaw, pitch] = v[..] else { return None };
    Some(ts2::view::Camera { pos: glam29::Vec3::new(x, y, z), yaw, pitch })
}

/// A matrix from the engine's glam to citro3d's.
fn to_c3d(m: glam29::Mat4) -> glam::Mat4 {
    glam::Mat4::from_cols_array(&m.to_cols_array())
}

fn linear_free() -> usize {
    unsafe { ctru_sys::linearSpaceFree() as usize }
}

fn wait_for_start(apt: &Apt, hid: &mut Hid, gfx: &Gfx) {
    while apt.main_loop() {
        hid.scan_input();
        if hid.keys_down().contains(KeyPad::START) {
            break;
        }
        gfx.wait_for_vblank();
    }
}
