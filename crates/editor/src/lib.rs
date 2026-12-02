//! OpenToyStory2 level editor. The launcher shows it as its "Level editor" section; the
//! code lives here, apart from both the launcher and the game (`ts2-viewer`), and reuses the
//! engine library's loaders and geometry builders.
//!
//! Milestone 1 is read-only: fly round a level, click a level piece, creature spawn or pickup,
//! and see what it is and where it comes from (its index in the source list).
//!
//! - [`pick`]: rays against triangles, boxes and spheres; no game data needed, unit tested.
//! - [`level`]: loads one level's pickable objects and what the inspector shows of them.
//! - [`camera`]: the fly camera, the same conventions as the game's free camera and its F7 words.
//! - [`render`]: draws the level into an offscreen texture (shown by egui, or saved as a PNG).
//! - [`ui`]: the launcher section.

pub mod camera;
pub mod level;
pub mod pick;
pub mod render;
pub mod ui;
