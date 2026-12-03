//! Headless check of the level editor: open a level, place the camera, click a pixel, then print
//! what the inspector would show and write the view (with the selection highlight) to a PNG.
//!
//! ```text
//! set TS2_GAME_DIR=<your install>
//! cargo run -p opents2-editor --example editor_shot -- <level> <out.png> [fix:x,y,z,yaw,pitch] [x,y] [WxH] [add:NAME@x,y ...]
//! ```
//! `add:NAME@x,y` adds a creature or pickup from the palette at a pixel, as a click would; with
//! TS2_EDITOR_MOD set the result is saved to that mod.
//! Without a camera word the editor's start camera is used; without `x,y` the centre is clicked.

use glam::Vec2;
use opents2_editor::{camera::Camera, level::{EditorLevel, New}, render::Renderer, ui::start_camera};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [number, out, rest @ ..] = &args[..] else {
        return Err("usage: editor_shot <level> <out.png> [fix:...] [x,y] [WxH]".into());
    };
    let game = std::env::var_os("TS2_GAME_DIR").ok_or("set TS2_GAME_DIR to the game folder")?;
    let number: usize = number.parse().map_err(|_| "level must be a number")?;
    // TS2_EDITOR_MOD: a mod folder whose saved edits to show (as the editor would).
    let mod_dir = std::env::var_os("TS2_EDITOR_MOD").map(std::path::PathBuf::from);
    let mut level = EditorLevel::load(std::path::Path::new(&game), number, mod_dir.as_deref())?;

    let mut size = [1280u32, 720];
    let mut cam = start_camera(&level);
    let mut click = None;
    let mut adds = Vec::new();
    for a in rest {
        if a.starts_with("fix:") {
            cam = Camera::from_fix(a).ok_or("bad fix: word")?;
        } else if let Some(add) = a.strip_prefix("add:") {
            let at = add.split_once('@').and_then(|(n, p)| p.split_once(',').and_then(|(x, y)| Some((n.to_owned(), Vec2::new(x.parse().ok()?, y.parse().ok()?)))));
            adds.push(at.ok_or("add:NAME@x,y")?);
        } else if let Some((w, h)) = a.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) {
            size = [w, h];
        } else if let Some((x, y)) = a.split_once(',').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))) {
            click = Some(Vec2::new(x, y));
        } else {
            return Err(format!("unknown argument {a}"));
        }
    }
    let click = click.unwrap_or(Vec2::new(size[0] as f32 / 2.0, size[1] as f32 / 2.0));

    let names = |l: &[(u8, String)]| l.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", ");
    println!("palette: {} | {}", names(&level.creature_types), names(&level.pickup_types));
    println!("from other levels: {}", level.offers.iter().map(|o| o.name.as_str()).collect::<Vec<_>>().join(", "));
    for (name, at) in &adds {
        let id = |l: &[(u8, String)]| l.iter().find(|(_, n)| n == name).map(|(id, _)| *id);
        let new = id(&level.creature_types).or(level.offers.iter().find(|o| o.name == *name).map(|o| o.id)).map(New::Creature).or(id(&level.pickup_types).map(New::Pickup)).ok_or_else(|| format!("no {name} in the palette"))?;
        let ray = cam.ray(*at, Vec2::new(size[0] as f32, size[1] as f32));
        let t = level.add(new, &ray).ok_or_else(|| format!("{name}: nothing there to stand it on"))?;
        println!("added {}", level.name(t));
        for (k, v) in level.inspect(t, None) {
            println!("  {k}: {v}");
        }
    }
    if !adds.is_empty()
        && let Some(d) = &mod_dir
    {
        level.save(d)?;
        println!("saved to {}", d.display());
    }

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok_or("no graphics adapter")?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None)).map_err(|e| e.to_string())?;

    let mut renderer = Renderer::new(&device, &queue, &level);
    renderer.resize(&device, size);
    let ray = cam.ray(click, Vec2::new(size[0] as f32, size[1] as f32));
    let hit = level.picks.pick(&ray);
    println!("camera {}", cam.to_fix());
    println!("clicked pixel {:.0},{:.0}", click.x, click.y);
    match hit {
        Some(h) => {
            println!("selected: {}", level.name(h.target));
            for (k, v) in level.inspect(h.target, h.texture) {
                println!("  {k}: {v}");
            }
            renderer.set_highlight(&device, level.outline(h.target));
        }
        None => println!("selected: nothing"),
    }
    renderer.render(&device, &queue, &cam);
    let rgb = renderer.read_rgb(&device, &queue);
    std::fs::write(out, ts2::png::encode_rgb(size[0], size[1], &rgb)).map_err(|e| e.to_string())?;
    println!("wrote {out}");
    Ok(())
}
