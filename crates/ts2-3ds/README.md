# ts2-3ds: the Nintendo 3DS front end

The engine library (`ts2`, without its `desktop` feature) built as 3DS homebrew with
[ctru-rs](https://github.com/rust3ds/ctru-rs). For now it shows a console on the top screen,
proving the engine runs on the console; the renderer (citro3d), sound (NDSP) and the game loop
come next.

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

- **Emulator:** open the `.3dsx` in [Azahar](https://azahar-emu.org).
- **3DS with homebrew (Luma3DS):** copy the `.3dsx` to `sd:/3ds/` and start it from the
  Homebrew Launcher. Or `cargo +nightly 3ds run --address <3ds ip>` sends it over Wi-Fi to the
  Homebrew Launcher waiting with Y (3dslink).

START exits.
