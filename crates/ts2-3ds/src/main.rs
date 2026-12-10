//! OpenToyStory2 on the Nintendo 3DS: for now a console on the top screen showing that the
//! engine library runs here. The renderer (citro3d), sound (NDSP) and the game loop come next.

use ctru::prelude::*;

fn main() {
    let apt = Apt::new().expect("APT");
    let mut hid = Hid::new().expect("HID");
    let gfx = Gfx::new().expect("graphics");
    let _console = Console::new(gfx.top_screen.borrow_mut());

    println!("OpenToyStory2 for Nintendo 3DS");
    println!("engine library: ts2 {}", env!("CARGO_PKG_VERSION"));
    println!();

    // The engine's own tables and maths, running on the 3DS.
    println!("{} campaign levels, e.g.:", ts2::campaign::LEVELS.len());
    for l in ts2::campaign::LEVELS.iter().take(3) {
        println!("  {:2} {}", l.number, l.name);
    }
    let cam = ts2::view::Camera { pos: ts2::view::game_to_world([1024.0, -512.0, 2048.0]), yaw: 0.5, pitch: -0.2 };
    let f = cam.forward();
    println!("camera forward: {:.3} {:.3} {:.3}", f.x, f.y, f.z);
    println!("engine keys: {}", ts2::input::Key::ALL.len());
    println!();
    println!("Press START to exit.");

    while apt.main_loop() {
        hid.scan_input();
        if hid.keys_down().contains(KeyPad::START) {
            break;
        }
        gfx.wait_for_vblank();
    }
}
