# Patched copy of citro3d-sys

A copy of `citro3d-sys` from https://github.com/rust3ds/citro3d-rs at commit `c86c611`
(licence: Zlib, see LICENSE), with one change in `build.rs`:

- The bindgen header patterns (`allowlist_file` / `blocklist_file`) accept `\` as well as
  `/` between path components. Upstream matches only `/`; on Windows the include paths
  bindgen sees contain `\`, so nothing matched, the bindings came out empty and the build
  failed on the missing `citro3d_statics_wrapper.c`.

`crates/ts2-3ds/Cargo.toml` uses it through `[patch]`. Drop this folder and the `[patch]`
entry once upstream accepts the same fix.
