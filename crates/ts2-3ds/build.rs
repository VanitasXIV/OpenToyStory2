//! Assembles the PICA200 shaders with devkitPro's `picasso`. citro3d's `include_shader!`
//! passes picasso a `\\?\` path on Windows, which it can't open; plain relative paths work.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let devkitpro = std::env::var("DEVKITPRO").expect("DEVKITPRO must point at devkitPro (e.g. C:/devkitPro)");
    let picasso = PathBuf::from(devkitpro).join("tools").join("bin").join("picasso");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    for name in ["level", "model"] {
        let src = format!("shaders/{name}.pica");
        println!("cargo::rerun-if-changed={src}");
        let bin = out.join(format!("{name}.shbin"));
        let status = Command::new(&picasso).arg("--out").arg(&bin).arg(&src).status().unwrap_or_else(|e| panic!("running {}: {e}", picasso.display()));
        assert!(status.success(), "picasso failed on {src}");
    }
}
