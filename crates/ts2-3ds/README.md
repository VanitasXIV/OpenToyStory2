# ts2-3ds: the Nintendo 3DS front end

The engine library (`ts2`, without its `desktop` feature) built as 3DS homebrew with
[ctru-rs](https://github.com/rust3ds/ctru-rs) and [citro3d-rs](https://github.com/rust3ds/citro3d-rs).
It loads a level picked on the bottom screen (and on finishing one, the next) from your own game files on the SD card, draws its static scenery
on the top screen and runs the engine's game (`ts2::play`): Buzz runs, jumps and collides as on
the PC, with the original's follow camera; he fires the laser and looks round in first person,
and particles (the laser's impacts, sparks, smoke, the first-person sights) are drawn. His model
comes from the level file, posed by his move table and lit as on the desktop, and the special
objects (doors, movers, the first-person helmet and arms) stand where the game puts them. The
level's creatures move and animate as their scripts say, and the pickups are there to take:
coins, tokens and the rest, Buzz's lost lives bringing him back to the start. The HUD
(lives, batteries and coins always up and still, the meters when they matter), the speech boxes and the token menu are on the bottom
screen, over the results screen's picture (`data\level00\levelt1.ngn`, `bgr40`, averaged
down to 320 × 240), so the top one shows only the game (a deviation from the PC original); SELECT + Y lays
where a frame's time goes, the frame rate and the linear memory left over it. While the
level loads, the bottom screen lists what it costs. Sound (NDSP) comes next.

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
sd:/3ds/ts2/data/levelNN/level.ngn, level.raw, level.dat, TERRAIN.ALL   (folders 01–10)
sd:/3ds/ts2/data/levelNN/level1.ngn, level1.raw, level1.dat, TERR1.ALL  (folders 01–05)
sd:/3ds/ts2/data/level00/level.ngn, levelt1.ngn
```

Levels 1–10 are `level.*` in folders `level01`–`level10`; levels 11–15 are `level1.*` in
folders `level01`–`level05`. Copy the levels you want: the level select marks the others
`(missing)`.

(`toy2.exe` gives Buzz's start and moves; `TERRAIN.ALL` is what he collides with; `level.dat`
holds the pickups, poles, ledges and boxes; `level.raw` the creatures' places; `rand.dat` the
game's random bytes; `level00/level.ngn` the title and the main menu (without it the game
starts at the level select); `level00/levelt1.ngn` the bottom screen's picture, optional.) In Azahar
the SD card is `%APPDATA%\Azahar\sdmc`.

- **Emulator:** open the `.3dsx` in [Azahar](https://azahar-emu.org).
- **3DS with homebrew (Luma3DS):** copy the `.3dsx` to `sd:/3ds/` and start it from the
  Homebrew Launcher. Or `cargo +nightly 3ds run --address <3ds ip>` sends it over Wi-Fi to the
  Homebrew Launcher waiting with Y (3dslink).

The game starts as the original does: the legal stills, the title and the main menu, their
pictures on the top screen and their text on the bottom one (A or START picks, the D-pad or
circle pad moves). "Start game" opens the level select,
for now a list on the bottom screen (A plays, B goes back); "exit" closes the app. The options,
the load screen and the movie viewer aren't on the 3DS yet: they go back to the menu.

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
| START | | back to the main menu |

SELECT + Y shows or hides what a frame costs on the bottom screen. In 2D the frame rate is locked at 30 (not in 3D, whose frames take longer);
SELECT + A unlocks it (up to 60) or locks it again. The 3D slider turns on stereo 3D on the top screen, Buzz at the screen's depth
(each eye is drawn, so the top screen costs about twice as much); down, it is 2D. SELECT alone switches to a
free camera and back; the bottom screen shows the view as a desktop `fix:` word meanwhile. In the
free camera the circle pad moves (hold B to go faster), the D-pad turns, L/R go down and up and
Y shows or hides the low-detail mesh set.

To compare with the desktop viewer from the same place, put a `fix:x,y,z,yaw,pitch` word (as
the viewer's F7 prints it, or the 3DS's free camera shows it) in `sd:/3ds/ts2/camera.txt`: the 3DS starts
there in the free camera, and `ts2-viewer --level 1 --shot out.png "hud:off fix:..."` renders the same view.

## Level 1, measured (Azahar 2127.1)

| | |
|---|---|
| `level.ngn` | 7790 KB |
| Static triangles drawn | 30 632 |
| Vertex buffers | 2153 KB |
| Textures (7, RGBA5551, at most 256×256) | 896 KB |
| Linear memory used / left | 4201 KB / 26 991 KB |
| Frame rate | 60 fps in Azahar; not yet measured on hardware |

## Known limits of this first renderer

- The original clears depth between the low-detail and the detailed set (0x4CDDD0); here each
  set has its own half of the depth range, which gives the same result without a clear.
- The detailed set isn't cut off past its reach (`DETAIL`) as the desktop viewer does, and
  the low-detail set is drawn only within 16 world units of the camera (`level::FAR_REACH`), where it
  covers thin seams in the detailed one; further off they are too thin to see.
- Textures are 16-bit (RGBA5551): half the memory, and much faster on the Old 3DS.
- Billboards (crib spindles, rails) are rebuilt on the CPU every frame (182 in level 1).
- No room culling. A box stands in for Buzz only if the level has no model for him.
- Buzz's model, the creatures and the special objects are uploaded once and placed by the GPU
  (the model shader, `shaders/model.pica`, up to 28 nodes a model): a frame sends only each
  model's node matrices and each special's one matrix. A creature lit up (+0x34) is tinted
  there too; Mr Potato Head's missing part is a node whose matrix is zero.
- Not yet: creatures' floor shadows, the lamps' level 3 case, sound, and the token
  sequence's menu (it runs without the front end, so play carries on). Special objects are culled by distance as on the desktop, at its default detail.
- Of the level file only the creatures' layouts and animations, the special objects'
  instances and meshes, and the textures' names and headers stay in memory once loaded.
- Buzz and the creatures are drawn where the last tick left them, without the desktop's blending between ticks.
- The laser's beam is thin and dark red: from behind Buzz he mostly hides it, as on the
  desktop; the impact's flash shows the hit.
- Particles are built on the CPU every frame, like the billboards; their sprite sheets (the
  exe's sprite table) are uploaded with the level's textures. Floor shadows aren't drawn yet.
- Textures are resized to powers of two and sampled nearest, as on the desktop; kept at RGBA8.
