//! OpenToyStory2 on the Nintendo 3DS: the game's front end (the title and the main menu), then
//! a level chosen from the campaign's, read from the
//! player's own game files on the SD card (`sdmc:/3ds/ts2/`, the folder with `toy2.exe` and `data\`), drawn with citro3d on
//! the top screen. Buzz runs the engine's game (for now a box marks him) with the follow
//! camera; the bottom screen shows what it costs.
//!
//! Controls: circle pad runs, B jumps, A stomps / spins, D-pad left/right swing the camera,
//! touching the bottom screen puts it behind Buzz.
//! SELECT + Y shows or hides what a frame costs over the HUD on the bottom screen.
//! SELECT switches to a free camera (circle pad moves, D-pad turns, L/R go down/up, Y shows or
//! hides the level's low-detail set) and back, printing the view as a desktop `fix:` word.
//! START goes back to the main menu; a finished level goes on to the next one.

mod front;
mod level;
mod play;

use citro3d::math::{AspectRatio, ClipPlanes, Matrix4, Projection, StereoDisplacement};
use citro3d::render::{ClearFlags, DepthFormat, Target};
use citro3d::{attrib, buffer, shader, texenv, texture};
use ctru::prelude::*;
use ctru::services::gfx::{RawFrameBuffer, Screen, Swap, TopScreen3D};
use level::Set;
use ts2::scene::Blend;

static SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/level.shbin"));
static MODEL_SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/model.shbin"));

/// Where the game files go on the SD card.
const GAME_DIR: &str = "sdmc:/3ds/ts2";
const SKY: u32 = 0x10_10_18_FF;

/// How a level's play ended.
enum Outcome {
    /// START: back to the main menu.
    Back,
    /// The level was finished: on to the next one.
    Finished,
    /// The system asked the app to close.
    Exit,
}

fn main() {
    let apt = Apt::new().expect("APT");
    let mut hid = Hid::new().expect("HID");
    let gfx = Gfx::new().expect("graphics");
    let game_dir = std::path::Path::new(GAME_DIR);
    // The campaign's order (internal level ids) and names, and the front end's sprites, from
    // the player's toy2.exe.
    let exe = std::fs::read(game_dir.join("toy2.exe")).ok().and_then(|b| ts2::formats::exe::Exe::parse(b).ok());
    let tables = exe.as_ref().map(ts2::frontend::Tables::read).unwrap_or_default();
    let sprites = exe.as_ref().map(|e| ts2::hud::sprite_table(e, ts2::campaign::FRONT)).unwrap_or_default();
    drop(exe);
    let (order, names) = if tables.order.is_empty() { ((1..=15).collect(), Vec::new()) } else { (tables.order.clone(), tables.names.clone()) };
    let mut fe = ts2::frontend::FrontEnd::new(tables);
    let mut pick = 0;
    loop {
        if let front::Next::Quit = front::run(&apt, &mut hid, &gfx, &mut fe, &sprites) {
            return;
        }
        // "Start game": the level select (for now the list on the bottom screen). Leaving it,
        // or a level, goes back to the main menu.
        if let Some(chosen) = choose(&apt, &mut hid, &gfx, &order, &names, pick) {
            pick = chosen;
            fe.started = true;
            loop {
                fe.level = pick + 1;
                match run(&apt, &mut hid, &gfx, order[pick]) {
                    Outcome::Back => break,
                    Outcome::Exit => return,
                    Outcome::Finished if pick + 1 < order.len() && ts2::campaign::scene_path(game_dir, order[pick + 1]).exists() => pick += 1,
                    Outcome::Finished => break,
                }
            }
            unsafe { ctru_sys::gfxSet3D(false) };
        }
        fe.level_quit();
    }
}

/// The level select, on the bottom screen's text console: up and down pick, A plays, B or
/// START go back to the main menu (`None`). Levels whose files aren't on the SD card can't be
/// picked.
fn choose(apt: &Apt, hid: &mut Hid, gfx: &Gfx, order: &[usize], names: &[String], mut pick: usize) -> Option<usize> {
    let _console = Console::new(gfx.bottom_screen.borrow_mut());
    let game_dir = std::path::Path::new(GAME_DIR);
    let present: Vec<bool> = order.iter().map(|&id| ts2::campaign::scene_path(game_dir, id).exists()).collect();
    let mut drawn = false;
    while apt.main_loop() {
        hid.scan_input();
        let down = hid.keys_down();
        if down.intersects(KeyPad::B | KeyPad::START) {
            return None;
        }
        let before = pick;
        if down.contains(KeyPad::DPAD_DOWN) {
            pick = (pick + 1) % order.len();
        }
        if down.contains(KeyPad::DPAD_UP) {
            pick = (pick + order.len() - 1) % order.len();
        }
        if down.contains(KeyPad::A) && present[pick] {
            return Some(pick);
        }
        if !drawn || pick != before {
            drawn = true;
            print!("\x1b[2J\x1b[H");
            println!("OpenToyStory2 for Nintendo 3DS\n");
            println!("Choose a level: up and down,");
            println!("A plays, B goes back to the menu.\n");
            for (k, id) in order.iter().enumerate() {
                let name = names.get(k + 1).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| format!("level {id}"));
                let mark = if k == pick { '>' } else { ' ' };
                let missing = if present[k] { "" } else { "  (missing)" };
                println!("{mark}{:2} {name}{missing}", k + 1);
            }
        }
        gfx.wait_for_vblank();
    }
    None
}

/// Plays internal level `id` until START, its end or the system's.
fn run(apt: &Apt, hid: &mut Hid, gfx: &Gfx, id: usize) -> Outcome {
    // While loading, the bottom screen shows text (and why, if the game files are missing);
    // then the HUD.
    let console = Console::new(gfx.bottom_screen.borrow_mut());

    println!("OpenToyStory2 for Nintendo 3DS");
    println!("loading level {id} from {GAME_DIR} ...");
    let free_before = linear_free();
    let game_dir = std::path::Path::new(GAME_DIR);
    let level_path = ts2::campaign::scene_path(game_dir, id);
    let (ngn, file_bytes) = match level::read(&level_path) {
        Ok(l) => l,
        Err(e) => {
            println!("\x1b[31mcould not load the level:\x1b[0m\n{e}");
            println!("\nCopy your game's toy2.exe and data\\ folder to");
            println!("{GAME_DIR}/ on the SD card.\n\nPress START to exit.");
            wait_for_start(apt, hid, gfx);
            return Outcome::Back;
        }
    };
    let exe = std::fs::read(game_dir.join("toy2.exe")).ok().and_then(|b| ts2::formats::exe::Exe::parse(b).ok());
    // The laser beam's sprite sheet and the particles' (the exe's sprite table) join the
    // textures uploaded.
    let beam_sprite = exe.as_ref().and_then(|e| ts2::laser::beam_sprite(e, &ngn));
    let sprites = exe.as_ref().map(|e| ts2::hud::sprite_table(e, id)).unwrap_or_default();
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
    // The level's other creatures, each laid out once with all its nodes (Mr Potato Head's parts
    // come and go: a hidden node's rows are zero) and posed on the GPU; their textures join too.
    let creature_models: Vec<CreatureModel> = ngn
        .creatures
        .iter()
        .filter(|c| c.id != 0)
        .filter_map(|c| {
            let mut all = c.clone();
            all.nodes.iter_mut().for_each(|n| n.hidden = false);
            let layout = ts2::scene::ModelLayout::new(&ngn, &all);
            let anims = c.animations.iter().filter_map(|a| ts2::formats::anim::parse(a).ok()).collect();
            Some(CreatureModel { id: c.id, hidden: c.nodes.iter().map(|n| n.hidden).collect(), layout, anims })
        })
        .collect();
    for m in &creature_models {
        extra.extend(m.layout.draws().iter().filter_map(|d| d.texture));
    }
    // The special objects (doors, movers, the first-person helmet and arms): each laid out
    // once; their textures join too.
    let mut at_start = ts2::specials::Specials::new(&ngn);
    // By layer and instance: a pickup's copy (a new id) draws as its original.
    let special_layouts: std::collections::HashMap<(usize, usize), ts2::scene::SpecialLayout> =
        at_start.objects.values().filter_map(|s| Some(((s.layer, s.instance), ts2::scene::SpecialLayout::new(&ngn, s)?))).collect();
    for l in special_layouts.values() {
        extra.extend(l.model.draws().iter().filter_map(|d| d.texture));
    }
    let mut bb = Vec::new();
    for s in at_start.objects.values_mut() {
        s.hidden = false;
        ts2::scene::special_billboards(&ngn, s, &mut bb);
    }
    extra.extend(bb.iter().filter_map(|b| b.texture));
    drop(at_start);
    let (mut game, notes) = play::load(&level_path, &ngn, exe.as_ref(), id);
    drop(exe);
    // The pickups' sprites (coins, the grappling hooks' marks): their textures join too.
    for def in game.pickups.iter().flat_map(|pk| pk.sprites.iter().flatten()) {
        let name = format!("tex{:02}", def.texture);
        extra.extend(ngn.textures.iter().position(|t| t.name.eq_ignore_ascii_case(&name)));
    }
    let level = level::build(&ngn, &extra);
    // Where Buzz comes back after losing a life, and the lamps that light him.
    let start = game.player.as_ref().map(|p| (p.pos, p.facing));
    let lamps = ts2::flares::Lamps::new(id, &game.level_lists);
    // Drawing the model needs only its creature and the textures' names (their indices); the
    // special objects, their instances and meshes.
    let mut ngn = ngn;
    ngn.chunks = Vec::new();
    ngn.specials = Vec::new();
    let used: std::collections::HashSet<(usize, usize)> =
        game.specials.objects.values().filter_map(|s| ngn.layers.get(s.layer)?.instances.get(s.instance).map(|i| (s.layer, i.mesh as usize))).collect();
    for (li, layer) in ngn.layers.iter_mut().enumerate() {
        for (mi, mesh) in layer.meshes.iter_mut().enumerate() {
            if !used.contains(&(li, mi)) {
                *mesh = Default::default();
            }
        }
    }
    // Only each texture's header stays: sprites read their size from it.
    for t in &mut ngn.textures {
        t.bmp = t.bmp[..t.bmp.len().min(30)].to_vec();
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
    // Frame rate: locked at 30 (the start), two game ticks a frame, steady where the Old 3DS
    // can't hold 60; SELECT + A unlocks it (up to 60) or locks it again. Only in 2D: a 3D
    // frame takes longer than 33 ms, and the lock would hold it to 15 fps rather than 20.
    let mut locked_30 = true;
    let mut rate_30 = false;
    // The top screen in stereo: a target for each eye. With the 3D slider down only the left
    // one is drawn and the screen shows it alone (3D off), so 2D costs what it did.
    let top_3d = TopScreen3D::from(&gfx.top_screen);
    let (mut top_left, mut top_right) = top_3d.split_mut();
    let RawFrameBuffer { width, height, .. } = top_left.raw_framebuffer();
    let mut target = instance.render_target(width, height, top_left, Some(DepthFormat::Depth24Stencil8)).expect("render target");
    let RawFrameBuffer { width, height, .. } = top_right.raw_framebuffer();
    let mut target_right = instance.render_target(width, height, top_right, Some(DepthFormat::Depth24Stencil8)).expect("right eye render target");
    let mut stereo_on = true;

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
    let (model_projection, bones_uniform, light_uniform, colour_uniform, tint_uniform) =
        (model_uniform("projection"), model_uniform("bones"), model_uniform("light"), model_uniform("colour"), model_uniform("tint"));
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
    // The special objects' vertices, all in one buffer, and each one's draws in it. A level
    // with more than a draw's range (u16) leaves the rest out.
    let (special_info, special_draws) = {
        let (mut all, mut by_id) = (Vec::new(), std::collections::HashMap::new());
        for (&id, l) in &special_layouts {
            let (v, ranges) = level::model_vertices(&l.model);
            if all.len() + v.len() > level::MAX_DRAW {
                println!("special {id:?} left out (too many vertices)");
                continue;
            }
            let at = all.len() as u16;
            all.extend(v);
            by_id.insert(id, ranges.into_iter().map(|(t, b, r, first)| (t, b, r.start + at..r.end + at, first)).collect::<Vec<_>>());
        }
        let mut info = buffer::Info::new();
        if !all.is_empty() {
            info.add(buffer::Buffer::new(&all), model_attrs.permutation()).unwrap();
        }
        (info, by_id)
    };
    let mut special_bb: [Vec<ts2::scene::Billboard>; 2] = Default::default();
    // The creatures' vertices, all in one buffer too, and each model's draws in it.
    let (creature_info, creature_draws) = {
        let (mut all, mut by_model) = (Vec::new(), Vec::new());
        for m in &creature_models {
            let (v, ranges) = level::model_vertices(&m.layout);
            if all.len() + v.len() > level::MAX_DRAW {
                println!("creature {} left out (too many vertices)", m.id);
                by_model.push(Vec::new());
                continue;
            }
            let at = all.len() as u16;
            all.extend(v);
            by_model.push(ranges.into_iter().map(|(t, b, r, first)| (t, b, r.start + at..r.end + at, first)).collect::<Vec<_>>());
        }
        let mut info = buffer::Info::new();
        if !all.is_empty() {
            info.add(buffer::Buffer::new(&all), model_attrs.permutation()).unwrap();
        }
        (info, by_model)
    };
    let mut creature_models = creature_models;
    let mut creatures_prev = Vec::new();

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
    let textures: Vec<Option<texture::Texture>> = level.images.iter().map(|img| upload(img.as_ref()?)).collect();
    drop(level.images);
    // The bottom screen's background: the results screen's picture (a deviation, chosen by the
    // owner over a plain colour).
    let backdrop = level::results_picture(game_dir).and_then(|(img, corner)| Some((upload(&img)?, corner)));
    // The top screen's background: the level's picture and colours (without them, `SKY`).
    let sky = level::sky(&level_path);
    let sky_texture = sky.as_ref().and_then(|s| upload(s.image.as_ref()?));
    println!("linear memory used {:5} KB", (free_before.saturating_sub(linear_free())) / 1024);
    println!("linear memory free {:5} KB", linear_free() / 1024);
    // The bottom screen from here on: the HUD and the dialogue (a deviation: the original draws
    // them over the game), and what a frame costs when asked, in the game's own font.
    drop(console);
    let mut bottom = gfx.bottom_screen.borrow_mut();
    // The console left it in RGB565; the top screen's format, so colours clear the same way.
    bottom.set_framebuffer_format(ctru::services::gspgpu::FramebufferFormat::Bgr8);
    bottom.set_double_buffering(true);
    let RawFrameBuffer { width: bottom_w, height: bottom_h, .. } = bottom.raw_framebuffer();
    let mut bottom_target = instance.render_target(bottom_w, bottom_h, bottom, None).expect("bottom render target");
    // The HUD's screen: x and y from 0 to 1, y down.
    let hud_projection: Matrix4 = Projection::orthographic(0.0..1.0, 1.0..0.0, ClipPlanes { near: -1.0, far: 1.0 }).into();
    let mut hud = ts2::hud::Hud::default();
    hud.level_start();
    play::pin_hud(&mut hud);
    let mut hud_frames = 0u32;
    let mut show_costs = false;
    // SELECT with Y pressed meanwhile is the costs' switch, not the free camera's.
    let mut select_combo = false;
    let mut cost_lines: Vec<String> = Vec::new();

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
    // Both sets, as the original: the low-detail one under the detailed one covers the thin
    // seams between the detailed set's triangles. Y in the free camera hides it, to compare.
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
    // the game's ticks, rebuilding the billboards, the models (Buzz, the creatures), the beams and particles, and
    // the GPU (drawing, then waiting for the screen); and the game ticks, rebuilt vertices
    // and draws.
    let mut cost = [0f32; 5];
    // The game's time split: Buzz and the camera, shots, effects, creatures and script, the rest.
    let mut parts = [0f32; 5];
    let (mut ticks_run, mut verts_built, mut draw_calls) = (0u32, 0usize, 0usize);

    let mut finished = false;
    while apt.main_loop() {
        hid.scan_input();
        let held = hid.keys_held();
        let mut down = hid.keys_down();
        let up = hid.keys_up();
        // Game time: a long stall (loading, the HOME menu) doesn't run a burst of ticks.
        let dt = frame_start.elapsed().as_secs_f32().min(0.1);
        frame_start = std::time::Instant::now();
        if down.contains(KeyPad::START) {
            return Outcome::Back;
        }
        if finished {
            return Outcome::Finished;
        }
        let mut t = std::time::Instant::now();
        let lap = |k: usize, t: &mut std::time::Instant, cost: &mut [f32; 5]| {
            cost[k] += t.elapsed().as_secs_f32() * 1000.0;
            *t = std::time::Instant::now();
        };
        if held.contains(KeyPad::SELECT) && down.contains(KeyPad::A) {
            locked_30 = !locked_30;
            select_combo = true;
            down.remove(KeyPad::A);
        }
        if held.contains(KeyPad::SELECT) && down.contains(KeyPad::Y) {
            show_costs = !show_costs;
            select_combo = true;
            down.remove(KeyPad::Y);
        }
        if up.contains(KeyPad::SELECT) {
            if !select_combo && game.player.is_some() {
                free = !free;
            }
            select_combo = false;
        }
        if free {
            if down.contains(KeyPad::Y) {
                show_far = !show_far;
            }
            steer(&mut cam, &hid, held);
        } else {
            // As the desktop runs them: Buzz's ticks, first person in place of the follow
            // camera, then his shots, which hit before the creatures move.
            let mut pt = std::time::Instant::now();
            let mut part = |k: usize, pt: &mut std::time::Instant| {
                parts[k] += pt.elapsed().as_secs_f32() * 1000.0;
                *pt = std::time::Instant::now();
            };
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
            part(0, &mut pt);
            let f = cam.forward();
            game.shots_frame(glam29::Vec3::from(ts2::view::world_to_game(cam.pos)), glam29::Vec3::new(f.x, -f.y, -f.z), None, false);
            part(1, &mut pt);
            // Each tick: particles, rain, rewards, pickups put out, the beams' lives.
            game.effects_frame(frame.ticks, ts2::view::world_to_game(cam.pos), ts2::boxes::angle12(f.x, -f.z), |p| play::hud_tick(p, &mut hud));
            part(2, &mut pt);
            // The creatures near the camera and the level script, then the pickups and the rest.
            let cam_game = ts2::view::world_to_game(cam.pos);
            let mut out = Vec::new();
            let talk = ts2::play::Talk { jump: &mut pressed.talk_jump, square: &mut pressed.talk_square };
            game.creatures_frame(frame.ticks, cam_game, talk, &mut creatures_prev, &mut out);
            for o in out {
                // The level's item number, and for item 1 parts 0xB, 0xC and 0xF too.
                if let ts2::play::Out::PotatoPart { part, hidden } = o
                    && let Some(m) = creature_models.iter_mut().find(|m| m.id == 9)
                {
                    let extra: &[i32] = if part == 1 { &[0xB, 0xC, 0xF] } else { &[] };
                    for &p in std::iter::once(&part).chain(extra) {
                        if let Some(h) = m.hidden.get_mut(p as usize) {
                            *h = hidden;
                        }
                    }
                }
            }
            part(3, &mut pt);
            finished |= play::after_creatures(&mut game, frame.ticks, cam_game, start, &lamps, &mut pressed);
            part(4, &mut pt);
            // A conversation or a look at something: the script's camera.
            if let Some(c) = ts2::view::scene_camera(game.script.as_deref()) {
                cam = c;
            }
        }

        lap(0, &mut t, &mut cost);
        let perspective = Projection::perspective(55f32.to_radians(), AspectRatio::TopScreen, ClipPlanes { near: 0.05, far: 300.0 });
        let view = Matrix4::from(to_c3d(cam.view()));
        // The 3D slider (0 to 1): Buzz sits at the screen's depth (the camera's distance from
        // him), nearer things come out of it; the eyes' distance grows with the slider.
        let slider = ctru::os::current_3d_slider_state();
        let stereo = slider > 0.0;
        if stereo != stereo_on {
            stereo_on = stereo;
            // SAFETY: a plain call into libctru: which framebuffers the top screen shows.
            unsafe { ctru_sys::gfxSet3D(stereo) };
        }
        if (locked_30 && !stereo) != rate_30 {
            rate_30 = locked_30 && !stereo;
            // SAFETY: a plain call into citro3d (initialised above).
            unsafe { citro3d_sys::C3D_FrameRate(if rate_30 { 30.0 } else { 60.0 }) };
        }
        let (mvp, mvp_right) = if stereo {
            // In first person (the eye inside Buzz) the screen sits at the follow camera's
            // distance.
            let focus = game.player.as_ref().filter(|_| !free).map_or(4.7, |b| cam.pos.distance(ts2::view::game_to_world(b.pos.to_array())));
            let focus = if focus < 1.0 { 4.7 } else { focus.min(8.0) };
            let (l, r) = StereoDisplacement::new(slider * focus / 12.0, focus);
            let (pl, pr) = perspective.stereo_matrices(l, r);
            (pl * view, pr * view)
        } else {
            let p: Matrix4 = perspective.into();
            (p * view, p * view)
        };

        let eye_world = cam.pos.to_array();
        // Billboards face the camera (game space: +Y down, +Z forward).
        let right = glam29::Vec3::new(cam.yaw.cos(), 0.0, cam.yaw.sin());
        let up = right.cross(cam.forward());
        let to_game = |v: glam29::Vec3| [v.x, -v.y, -v.z];
        dynamic.clear();
        bones.clear();
        let mut bb_draws = Vec::new();
        // The background for each eye, through its own matrix (far off, it sits behind the
        // screen in 3D), in the HUD's screen space.
        let mut sky_draws = Vec::new();
        if let Some(s) = &sky {
            let fwd = cam.forward();
            let yaw = (glam29::Vec2::new(fwd.x, fwd.z).length() > 1e-3).then(|| fwd.x.atan2(fwd.z));
            let ndc = |m: &Matrix4, v: citro3d::math::FVec4| {
                let c = m * v;
                (c.w() > 1e-6).then(|| [c.x() / c.w(), c.y() / c.w()])
            };
            // The HUD's matrix is affine: its origin and axes in the same clip space, to bring a
            // point back to the screen's 0..1 whichever way the screen is turned.
            let at = |x, y| ndc(&hud_projection, citro3d::math::FVec4::new(x, y, 0.0, 1.0)).unwrap_or_default();
            let (o, ex, ey) = (at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0));
            let (ax, ay) = ([ex[0] - o[0], ex[1] - o[1]], [ey[0] - o[0], ey[1] - o[1]]);
            let det = ax[0] * ay[1] - ax[1] * ay[0];
            for m in [&mvp, &mvp_right].into_iter().take(if stereo { 2 } else { 1 }) {
                let project = |a: f32| {
                    let n = ndc(m, citro3d::math::FVec4::new(a.sin(), 0.0, a.cos(), 0.0))?;
                    let (dx, dy) = (n[0] - o[0], n[1] - o[1]);
                    Some([(dx * ay[1] - dy * ay[0]) / det, (ax[0] * dy - ax[1] * dx) / det])
                };
                let v = level::sky_vertices(&s.backdrop, sky_texture.is_some(), yaw, fwd.y > 0.0, 400.0 / 240.0, project);
                emit(&mut dynamic, &mut sky_draws, Set::Far, None, Blend::Opaque, v.into_iter());
            }
        }
        // Only those that may be on screen: in front of the camera and inside its view (55°
        // high, the top screen's width; wider, for the eyes' offset in 3D), with a margin of
        // their size.
        let (eye, fwd, rg, ug) = (ts2::view::world_to_game(cam.pos), to_game(cam.forward()), to_game(right), to_game(up));
        let (tan_y, tan_x) = ((55f32 / 2.0).to_radians().tan() * 1.15, (55f32 / 2.0).to_radians().tan() * 400.0 / 240.0 * 1.15);
        let on_screen = |b: &ts2::scene::Billboard| {
            let d = [0, 1, 2].map(|k| b.pivot[k] - eye[k]);
            let dot = |v: [f32; 3]| d[0] * v[0] + d[1] * v[1] + d[2] * v[2];
            let r = b.corners.iter().map(|c| (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt()).fold(0.0, f32::max) * 1.5 + 64.0;
            let z = dot(fwd);
            z > -r && dot(rg).abs() <= z * tan_x + r && dot(ug).abs() <= z * tan_y + r
        };
        for (set, list) in [Set::Far, Set::Near].into_iter().zip(&billboards) {
            if set == Set::Far && !show_far {
                continue;
            }
            for b in ts2::scene::billboard_batches_where(list, to_game(right), to_game(up), on_screen) {
                emit(&mut dynamic, &mut bb_draws, set, b.texture, b.blend, b.vertices.iter().map(level::vertex));
            }
        }
        // The special objects where they stand, culled by distance as the desktop culls them
        // (level 1 has no room culling): each one's matrix, and its camera-facing parts.
        let eye = glam29::Vec3::from(ts2::view::world_to_game(cam.pos));
        if let Some(pk) = &game.pickups {
            pk.apply(&mut game.specials);
        }
        special_bb.iter_mut().for_each(Vec::clear);
        for s in game.specials.objects.values() {
            let key = (s.layer, s.instance);
            let (Some(l), Some(ranges)) = (special_layouts.get(&key), special_draws.get(&key)) else { continue };
            if s.hidden || !ts2::view::special_room_shown(&ngn, s, u64::MAX) {
                continue;
            }
            let Some(rows) = ts2::scene::SpecialLayout::rows(&ngn, s) else { continue };
            if !ts2::view::special_near_enough(s, l.centre(s, &rows), eye, DETAIL) {
                continue;
            }
            let set = if s.layer != 0 { Set::Far } else { Set::Near };
            let at = bones.len();
            bones.extend(level::world_rows(&rows));
            bb_draws.extend(ranges.iter().map(|(tex, mode, range, _)| (set, *tex, *mode, range.clone(), Source::Gpu { buffer: 1, rows: at, len: 3, tint: NO_TINT })));
            ts2::scene::special_billboards(&ngn, s, &mut special_bb[(set == Set::Near) as usize]);
        }
        for (set, list) in [Set::Far, Set::Near].into_iter().zip(&special_bb) {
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
                            let at = bones.len();
                            bones.extend(layout.node_affines(p.pos.to_array(), yaw, 1.0, &matrices).iter().flat_map(level::world_rows));
                            let len = bones.len() - at;
                            bb_draws.extend(ranges.iter().map(|(tex, mode, range, first)| (Set::Near, *tex, *mode, range.clone(), Source::Gpu { buffer: 0, rows: at + 3 * first, len: (len - 3 * first).min(3 * level::BONES), tint: NO_TINT })));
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
        // The creatures as their scripts move and animate them, near the camera, as the desktop
        // draws them (without blending between ticks).
        if let Some(cr) = &game.creatures {
            // Those out of play too, standing still (as the desktop draws them): drawing only
            // those in play made creatures appear close to the camera.
            for c in cr.slots.iter().filter(|c| c.id != 0 && c.health > 0) {
                let Some(k) = creature_models.iter().position(|m| m.id == c.id as usize) else { continue };
                let (m, ranges) = (&creature_models[k], &creature_draws[k]);
                let pos = c.pos.map(|v| v as f32 / 32.0);
                if (glam29::Vec3::from(pos) - eye).length() > 10176.0 || ranges.is_empty() {
                    continue;
                }
                let anim = m.anims.get(c.anim as usize);
                let t = anim.map_or(0.0, |a| (c.time as f32 / 65536.0).min((a.frame_count.max(1) - 1) as f32));
                let r = |a: i32| a as f32 / 4096.0 * std::f32::consts::TAU;
                let s = c.scale as f32 / 4096.0 * c.size;
                let scale = [s, c.scale_y.map_or(s, |y| y as f32 / 4096.0 * c.size), s];
                let matrices = ts2::scene::layered_matrices(m.hidden.len(), anim.map(|a| (a, t)), None);
                let at = bones.len();
                // Facing half a turn on, as the desktop turns them (and Buzz).
                let angles = [r(c.angles[0]), r(c.angles[1]) + std::f32::consts::PI, r(c.angles[2])];
                for (n, row) in m.layout.node_affines_turned(pos, angles, scale, &matrices).iter().enumerate() {
                    match m.hidden.get(n) {
                        Some(true) => bones.extend([citro3d::math::FVec4::new(0.0, 0.0, 0.0, 0.0); 3]),
                        _ => bones.extend(level::world_rows(row)),
                    }
                }
                let len = bones.len() - at;
                // +0x34: lit up in the light colour (a hurt boss's flash; level 4's paint).
                let tint = if c.lit { c.light.map(|v| v as f32 / 4096.0) } else { NO_TINT };
                bb_draws.extend(ranges.iter().map(|(tex, mode, range, first)| (Set::Near, *tex, *mode, range.clone(), Source::Gpu { buffer: 2, rows: at + 3 * first, len: (len - 3 * first).min(3 * level::BONES), tint })));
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
            // The pickups drawn as sprites (coins) and the grappling hooks' marks.
            if let Some(pk) = &game.pickups {
                let eye = eye.to_array();
                let (r, u) = (to_game(r), to_game(u));
                for b in pk.sprite_batches(&ngn, eye, r, u).into_iter().chain(pk.hook_batches(&ngn, &game.look.hooks, eye, r, u)) {
                    emit(&mut dynamic, &mut bb_draws, Set::Near, b.texture, b.blend, b.vertices.iter().map(level::vertex));
                }
            }
        }
        // The bottom screen: the HUD, a conversation's speech box, the token menu, and the costs.
        hud_frames = hud_frames.wrapping_add(1);
        let mut quads = play::hud_quads(&game, &hud, &sprites, hud_frames);
        let mut lines = Vec::new();
        if free {
            lines.push(format!("fix {:.2},{:.2},{:.2},{:.3},{:.3}", cam.pos.x, cam.pos.y, cam.pos.z, cam.yaw, cam.pitch));
        }
        if show_costs {
            lines.extend(cost_lines.iter().cloned());
        }
        play::text_lines(&mut quads, &lines);
        let mut hud_draws = Vec::new();
        // The background first, filling the screen.
        if let Some((_, [cu, cv])) = backdrop {
            let c = |x: f32, y: f32| level::Vertex { pos: [x, y, 0.0], uv: [x * cu, y * cv], color: [0x80, 0x80, 0x80, 0xFF] };
            let quad = [c(0.0, 0.0), c(1.0, 0.0), c(1.0, 1.0), c(0.0, 0.0), c(1.0, 1.0), c(0.0, 1.0)];
            emit(&mut dynamic, &mut hud_draws, Set::Far, None, Blend::Opaque, quad.into_iter());
        }
        let texture = |slot: i16| slots.get(&slot).copied();
        for b in ts2::hud::batches(&quads, &sprites, &texture) {
            emit(&mut dynamic, &mut hud_draws, Set::Near, b.texture, b.blend, b.vertices.iter().map(level::hud_vertex));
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

        draw_calls += draws.len() + bb_draws.len() + hud_draws.len() + sky_draws.len();
        lap(3, &mut t, &mut cost);
        instance.render_frame_with(|mut frame| {
            // Each eye in turn (the right one only in 3D), the same draws from its place.
            for (eye, (eye_target, mvp)) in [(&mut target, mvp), (&mut target_right, mvp_right)].into_iter().take(if stereo { 2 } else { 1 }).enumerate() {
                eye_target.clear(ClearFlags::ALL, SKY, 0);
                frame.select_render_target(eye_target).unwrap();
                frame.bind_program(&program);
                frame.set_attr_info(&attrs);
                // The background first, over everything cleared and without depth.
                if let Some((_, _, _, range, _)) = sky_draws.get(eye) {
                    frame.bind_vertex_uniform(projection_uniform, hud_projection);
                    match &sky_texture {
                        Some(t) => {
                            frame.bind_texture(texture::Index::Texture0, t);
                            frame.set_texenvs(&[textured]);
                        }
                        None => frame.set_texenvs(&[untextured]),
                    }
                    frame.set_cull_face(citro3d::render::effect::CullMode::None);
                    blend(Blend::Opaque, Set::Far);
                    // SAFETY: a plain call into citro3d: no depth test, colour only.
                    unsafe { citro3d_sys::C3D_DepthTest(false, ctru_sys::GPU_ALWAYS, ctru_sys::GPU_WRITE_COLOR) };
                    let _ = frame.draw_arrays(buffer::Primitive::Triangles, block_info, Some(range.clone()));
                }
                frame.bind_vertex_uniform(projection_uniform, mvp);
                // The light for the model shader: the way it travels negated, in world axes.
                let d = light.dir;
                let (light_dir, light_colour) = (citro3d::math::FVec4::new(-d[0], d[1], d[2], 0.0), citro3d::math::FVec4::new(light.colour[0], light.colour[1], light.colour[2], 0.0));
                let mut on_model = false;
                // The node rows the model shader holds (start, length in `bones`).
                let mut bound_rows = None;
                let mut bound_tint: Option<[f32; 3]> = None;
                // In each set, every opaque draw first (scenery, models, sprites), then each blended
                // mode in turn, as the desktop orders them: blended draws test depth but don't write
                // it, so an alpha spindle drawn before Buzz wouldn't hide him.
                let passes = [Set::Far, Set::Near].into_iter().flat_map(|s| BLEND_ORDER.map(|m| (s, m)));
                for (set, pass_mode) in passes {
                    let scenery = draws.iter().filter(|(d, _)| d.set == set && d.blend == pass_mode && (set == Set::Near || show_far) && d.near(eye_world)).map(|(d, info)| (d.texture, d.blend, d.two_sided, info, None, None));
                    let moving = bb_draws.iter().filter(|b| b.0 == set && b.2 == pass_mode).filter_map(|(_, t, b, range, source)| match *source {
                        Source::Moving => Some((*t, *b, true, block_info, Some(range.clone()), None)),
                        Source::Gpu { buffer, rows, len, tint } => {
                            let info = match buffer {
                                0 => &gpu_model.as_ref()?.0,
                                1 => &special_info,
                                _ => &creature_info,
                            };
                            Some((*t, *b, true, info, Some(range.clone()), Some((rows, len, tint))))
                        }
                    });
                    for (tex, mode, two_sided, info, range, rows) in scenery.chain(moving) {
                        // Switch shaders only where the model shader's draws begin and end.
                        if rows.is_some() != on_model {
                            on_model = rows.is_some();
                            if on_model {
                                frame.bind_program(&model_program);
                                frame.set_attr_info(&model_attrs);
                                frame.bind_vertex_uniform(model_projection, mvp);
                                frame.bind_vertex_uniform(light_uniform, light_dir);
                                frame.bind_vertex_uniform(colour_uniform, light_colour);
                                bound_rows = None;
                                bound_tint = None;
                            } else {
                                frame.bind_program(&program);
                                frame.set_attr_info(&attrs);
                                frame.bind_vertex_uniform(projection_uniform, mvp);
                            }
                        }
                        if let Some((at, len, tint)) = rows {
                            if bound_rows != Some((at, len)) {
                                frame.bind_vertex_uniform(bones_uniform, &bones[at..at + len]);
                                bound_rows = Some((at, len));
                            }
                            if bound_tint != Some(tint) {
                                frame.bind_vertex_uniform(tint_uniform, citro3d::math::FVec4::new(tint[0], tint[1], tint[2], 1.0));
                                bound_tint = Some(tint);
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
            }
            // The bottom screen, drawn in order over black, without depth.
            bottom_target.clear(ClearFlags::COLOR, 0, 0);
            frame.select_render_target(&bottom_target).unwrap();
            frame.bind_program(&program);
            frame.set_attr_info(&attrs);
            frame.bind_vertex_uniform(projection_uniform, hud_projection);
            frame.set_cull_face(citro3d::render::effect::CullMode::None);
            for (set, tex, mode, range, _) in &hud_draws {
                // The background is the one draw in the far set.
                let bound = if *set == Set::Far { backdrop.as_ref().map(|b| &b.0) } else { tex.and_then(|t| textures.get(t)?.as_ref()) };
                match bound {
                    Some(t) => {
                        frame.bind_texture(texture::Index::Texture0, t);
                        frame.set_texenvs(&[textured]);
                    }
                    None => frame.set_texenvs(&[untextured]),
                }
                blend(*mode, Set::Near);
                unsafe { citro3d_sys::C3D_DepthTest(false, ctru_sys::GPU_ALWAYS, ctru_sys::GPU_WRITE_COLOR) };
                let _ = frame.draw_arrays(buffer::Primitive::Triangles, block_info, Some(range.clone()));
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
            let n = frames as f32;
            let ms = cost.map(|c| c / n);
            let pm = parts.map(|c| c / n);
            // Milliseconds a frame, averaged over the last two seconds.
            cost_lines = vec![
                format!("{fps:.1} fps  at {:.0} {:.0} {:.0}", p[0], p[1], p[2]),
                format!("game   {:5.1}  billbd {:5.1}", ms[0], ms[1]),
                format!(" buzz {:.1} shot {:.1} fx {:.1}", pm[0], pm[1], pm[2]),
                format!(" creatures {:.1} rest {:.1}", pm[3], pm[4]),
                format!("models {:5.1}  fx     {:5.1}", ms[2], ms[3]),
                format!("gpu    {:5.1}  total  {:5.1}", ms[4], ms.iter().sum::<f32>()),
                format!("ticks {:.2}  draws {:.0}  {}", ticks_run as f32 / n, draw_calls as f32 / n, match (locked_30, rate_30) { (true, true) => "30 lock", (true, false) => "30 lock off in 3d", _ => "unlocked" }),
                format!("vertices rebuilt {:.0}", verts_built as f32 / n),
                format!("linear memory free {} kb", linear_free() / 1024),
            ];
            (cost, parts, ticks_run, verts_built, draw_calls) = ([0.0; 5], [0.0; 5], 0, 0, 0);
            (frames, last) = (0, std::time::Instant::now());
        }
    }
    Outcome::Exit
}

/// A texture for the GPU, sampled nearest, as the desktop viewer samples them: linear filtering
/// would also bleed the keyed green into the edges of cut-outs.
fn upload(img: &level::Image) -> Option<texture::Texture> {
    let format = if img.bits16 { texture::ColorFormat::Rgba5551 } else { texture::ColorFormat::Rgba8 };
    let mut t = texture::Texture::new(texture::TextureParameters::new_2d(img.width, img.height, format)).ok()?;
    t.load_image(&img.tiled, texture::Face::default()).ok()?;
    t.set_filter(texture::Filter::Nearest, texture::Filter::Nearest);
    t.set_wrap(texture::Wrap::Repeat, texture::Wrap::Repeat);
    Some(t)
}

/// The detail level the special objects are culled at (`view::DETAIL`'s row; the desktop's
/// default).
const DETAIL: usize = 2;

/// Where a moving draw's vertices are: this frame's block, or a buffer uploaded once that the
/// model shader places (0 the player's model, 1 the special objects, 2 the creatures) by `len`
/// rows of `bones` from `rows`, its colour multiplied by `tint`.
#[derive(Clone, Copy)]
enum Source {
    Moving,
    Gpu { buffer: u8, rows: usize, len: usize, tint: [f32; 3] },
}

/// The order the blend modes are drawn in within a set (the desktop's).
const BLEND_ORDER: [Blend; 4] = [Blend::Opaque, Blend::Alpha, Blend::Additive, Blend::Darken];

/// A model drawn in its own colours.
const NO_TINT: [f32; 3] = [1.0; 3];

/// One of the level's creatures (not Buzz), laid out once.
struct CreatureModel {
    id: usize,
    /// By node: hidden now (Mr Potato Head without a part).
    hidden: Vec<bool>,
    layout: ts2::scene::ModelLayout,
    anims: Vec<ts2::formats::anim::Animation>,
}

/// The most vertices of moving geometry a frame draws (a block's length; a draw's range is u16).
const DYNAMIC: usize = 32768;

/// Appends one draw of `set` to the frame's moving geometry: its vertices into `dynamic`, its
/// range (inclusive, as `draw_arrays` takes it) into `draws`. An empty draw, or one that would
/// overflow the block, is left out.
fn emit(
    dynamic: &mut Vec<level::Vertex>,
    draws: &mut Vec<(Set, Option<usize>, Blend, std::ops::Range<u16>, Source)>,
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
    draws.push((set, texture, blend, start as u16..(start + n - 1) as u16, Source::Moving));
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
        // Alpha draws write depth too (the desktop's don't): only texels at least half opaque
        // pass the alpha test, and without it the crib's spindles, drawn before Buzz's additive
        // helmet, didn't hide it.
        Blend::Alpha => (GPU_SRC_ALPHA, GPU_ONE_MINUS_SRC_ALPHA, GPU_WRITE_ALL),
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
