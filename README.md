# OpenToyStory2 for Nintendo 3DS

<img src="assets/readme/logo.png" alt="OpenToyStory2 logo" width="200">

**A work-in-progress port of [OpenToyStory2](https://github.com/opents2-project/OpenToyStory2) to the Nintendo 3DS.**

[OpenToyStory2](https://github.com/opents2-project/OpenToyStory2) is a fan-made, clean-room Rust remake of the engine behind the 1999 PC game *Toy Story 2: Buzz Lightyear to the Rescue*. It plays the game you already own, loading every level, character, sound and movie from your own copy. This fork aims to run that engine natively on the 3DS as homebrew, rather than through emulation.

**The target is the original (Old) 3DS**: 3DS, 3DS XL and 2DS, with their 268 MHz CPU and 128 MB of memory. The port isn't aimed at the New 3DS: it will run there too, but every performance and memory decision is made for, and measured on, an Old 3DS XL.

**It doesn't include the game itself,** and never will. You need the original PC game.

## Status

**Not playable on the 3DS yet.** The work so far is preparing the engine so it can run without Windows:

| Step | What | State |
|---|---|---|
| 0 | Split the engine from the desktop front end (window, renderer, sound output, controllers) | In progress |
| 0.1 | Engine library builds without the desktop crates (wgpu, winit, rodio, gilrs), checked for 32-bit ARM | Done |
| 0.2 | View helpers (camera, level batches, room culling, drawing between ticks) moved into the library (`src/view.rs`) | Done |
| 0.3 | The engine's own input type and sound interface, in place of winit keys and rodio | In progress |
| 0.4 | The game loop moved from `ts2-viewer` into the library | In progress: loading a level's game, putting Buzz in it, Buzz's ticks, first person, his shots, particles and rewards, the follow camera, token sequence, pickups and creatures moved |
| 1 | A minimal 3DS front end (citro3d, NDSP, HID) that loads level 1, aimed at the Old 3DS | In progress: level 1 scenery, special objects, creatures and pickups; Buzz runs, jumps, collides, fires the laser and looks in first person, with his animated model, particles and the follow camera |
| 2 | Sound, menus, saves, performance; stereoscopic 3D | To do |

The Windows version keeps working throughout: every change is checked against the upstream tests.

## Why the 3DS can run it

The PICA200's fixed-function pipeline covers everything the game's single shader does: texture times vertex colour ×2 (the PS1 convention), alpha test, and opaque, alpha, additive and subtractive blending. Textures are 256×256, small enough for the 3DS's VRAM once converted. The main risks are speed and memory on the Old 3DS (level 1 drops to about 45 fps in its busiest view on an Old 3DS XL; 128 MB in all), the MPEG-1 movies, and Rust's 3DS target (`armv6k-nintendo-3ds`), which still needs nightly Rust.

## Playing on Windows

For the Windows version, use the upstream project: download its installer from the [OpenToyStory2 releases](https://github.com/opents2-project/OpenToyStory2/releases). This fork's Windows build is for checking that nothing broke.

## For developers

Start with [docs/developing.md](docs/developing.md): status, known issues, ground rules, the code layout, the tests and tools. Its ground rules apply here too, above all: **no original game data or code in the repository.**

Branches:

- `main`, `dev`: as upstream.
- `port/*`: the 3DS port work.

To check that the engine still builds for other platforms, without the desktop crates:

```bash
rustup target add armv7-unknown-linux-gnueabihf
cargo check -p ts2 --lib --no-default-features --target armv7-unknown-linux-gnueabihf
```

## Questions

**Is this official?**
No. It's an unofficial fan project, not affiliated with or endorsed by Disney, Pixar, Traveller's Tales, Activision or Nintendo, nor by the OpenToyStory2 team.

**Where do I report Windows bugs?**
Upstream, in [OpenToyStory2's issues](https://github.com/opents2-project/OpenToyStory2/issues). Use this fork's issues only for the 3DS port.

## Credits

The engine is [OpenToyStory2](https://github.com/opents2-project/OpenToyStory2), made by **lewiloon2k/asmerdon** and contributors. This fork only adds the work needed to run it on the 3DS.

*Toy Story 2: Buzz Lightyear to the Rescue* was developed by Traveller's Tales and published by Activision. Toy Story and its characters are the property of Disney and Pixar. Nintendo 3DS is a trademark of Nintendo.

## Licence

The code is released under the [MIT licence](LICENSE), as upstream. The licence covers this project's code only, not *Toy Story 2* or any of its files.
