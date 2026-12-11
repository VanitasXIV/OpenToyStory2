# ts2-3ds: the Nintendo 3DS front end

The engine library (`ts2`, without its `desktop` feature) built as 3DS homebrew with
[ctru-rs](https://github.com/rust3ds/ctru-rs) and [citro3d-rs](https://github.com/rust3ds/citro3d-rs).
For now it loads level 1 from your own game files on the SD card, draws its static scenery
on the top screen and runs the engine's game (`ts2::play`): Buzz runs, jumps and collides as on
the PC, with the original's follow camera; he fires the laser and looks round in first person,
and particles (the laser's impacts, sparks, smoke, the first-person sights) are drawn. His model
comes from the level file, posed by his move table and lit as on the desktop. The bottom screen shows what the level
costs (file, triangles, vertex and texture memory, linear memory left) and the frame rate.
Special objects, creatures, pickups, sound (NDSP) and the HUD come next. The HUD and dialogue will go on the bottom screen, so the
top one shows only the game (a deviation from the PC original).

It is made for the original (Old) 3DS, 3DS XL and 2DS, not aimed at the New 3DS: measure
speed and memory on an Old 3DS. Azahar's timings don't stand for the hardware's.

`vendor/citro3d-sys` is a copy of citro3d-sys with one fix so its bindings build on Windows;
see `vendor/citro3d-sys/PATCHED.md`. The shaders in `shaders/` are assembled by `build.rs`
with devkitPro's `picasso`.

This crate is its own workspace, so desktop builds of the repository don't try to build it.

## What you need

- Rust nightly with `rust-src`: `rustup toolchain install nightly --component rust-src`
- [cargo-3ds](https://github.com/rust3ds/cargo-3ds): `cargo +nightly install --locked cargo-3ds`
- [devkitPro](https://github.com/devkitPro/installer/releases) with **3DS Development**
  (devkitARM, libctru, citro3d), in `C:\devkitPro` on Windows
- LLVM, for libclang (ctru-sys generates its C bindings with bindgen): on Windows
  `winget install --id LLVM.LLVM -e`

## Building

From this folder, in Git Bash on Windows:

```bash
export DEVKITPRO=C:/devkitPro DEVKITARM=C:/devkitPro/devkitARM
export LIBCLANG_PATH="C:/Program Files/LLVM/bin"
export PATH="/c/devkitPro/devkitARM/bin:/c/devkitPro/tools/bin:$PATH"
cargo +nightly 3ds build            # or --release
```

The output is `target/armv6k-nintendo-3ds/debug/ts2-3ds.3dsx`. If the repository sits in a
long path, Windows' linker may fail on file names: set `CARGO_TARGET_DIR` to a short folder.

## Running

The game files are never part of the build. Copy from your own install to the SD card:

```
sd:/3ds/ts2/toy2.exe
sd:/3ds/ts2/data/rand.dat
sd:/3ds/ts2/data/level01/level.ngn
sd:/3ds/ts2/data/level01/level.raw
sd:/3ds/ts2/data/level01/level.dat
sd:/3ds/ts2/data/level01/TERRAIN.ALL
```

(`toy2.exe` gives Buzz's start and moves; `TERRAIN.ALL` is what he collides with; `level.dat`
holds the pickups, poles, ledges and boxes; `level.raw` the creatures' places; `rand.dat` the
game's random bytes.) In Azahar the SD card is `%APPDATA%\Azahar\sdmc`.

- **Emulator:** open the `.3dsx` in [Azahar](https://azahar-emu.org).
- **3DS with homebrew (Luma3DS):** copy the `.3dsx` to `sd:/3ds/` and start it from the
  Homebrew Launcher. Or `cargo +nightly 3ds run --address <3ds ip>` sends it over Wi-Fi to the
  Homebrew Launcher waiting with Y (3dslink).

Controls, as the original's PlayStation pad (the Old 3DS has fewer buttons):

| 3DS | Original | |
|---|---|---|
| Circle pad | Stick | run; climb |
| B | Cross | jump |
| A | Circle | stomp in the air, spin on the ground |
| D-pad left / right | L2 / R2 | swing the camera |
| Touch the bottom screen | camera button | camera behind Buzz |
| Y | Square | laser: tap to fire, hold to charge |
| L | L1 | first person, in and out; the circle pad aims |
| R | R1 | the next target in first person |
| START | | exit |

SELECT switches to a free camera and back, printing the view as a desktop `fix:` word. In the
free camera the circle pad moves (hold B to go faster), the D-pad turns, L/R go down and up and
Y shows or hides the low-detail mesh set.

To compare with the desktop viewer from the same place, put a `fix:x,y,z,yaw,pitch` word (as
the viewer's F7 or the 3DS's SELECT prints it) in `sd:/3ds/ts2/camera.txt`: the 3DS starts
there in the free camera, and `ts2-viewer --level 1 --shot out.png "hud:off fix:..."` renders the same view.

## Level 1, measured (Azahar 2127.1)

| | |
|---|---|
| `level.ngn` | 7790 KB |
| Static triangles drawn | 30 632 |
| Vertex buffers | 2153 KB |
| Textures (7, RGBA8, at most 256×256) | 1792 KB |
| Linear memory used / left | 4201 KB / 26 991 KB |
| Frame rate | 60 fps in Azahar; not yet measured on hardware |

## Known limits of this first renderer

- The original clears depth between the low-detail and the detailed set (0x4CDDD0); here each
  set has its own half of the depth range, which gives the same result without a clear.
- The detailed set isn't cut off past its reach (`DETAIL`) as the desktop viewer does; both
  sets are drawn in full.
- Billboards (crib spindles, rails) are rebuilt on the CPU every frame (182 in level 1).
- No special objects (doors, movers) or creatures yet; no room culling. A box stands in for
  Buzz only if the level has no model for him.
- Of the level file only Buzz's creature and the textures' names stay in memory once loaded.
- Buzz is drawn where the last tick left him, without the desktop's blending between ticks.
- The laser's beam is thin and dark red: from behind Buzz he mostly hides it, as on the
  desktop; the impact's flash shows the hit. First person shows no helmet or arms (special
  objects).
- Particles are built on the CPU every frame, like the billboards; their sprite sheets (the
  exe's sprite table) are uploaded with the level's textures. Floor shadows aren't drawn yet.
- Textures are resized to powers of two and sampled nearest, as on the desktop; kept at RGBA8.
