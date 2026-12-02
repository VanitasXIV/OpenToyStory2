//! The launcher's "Level editor" section: a level picker, the 3D view and the inspector.
//!
//! In the view: right-drag looks round, W/A/S/D fly, Q/E go down and up, Shift is faster, a
//! left click selects what is under the cursor and Escape clears the selection.

use std::path::Path;

use eframe::egui;
use glam::{Vec2, Vec3};

use crate::camera::Camera;
use crate::level::EditorLevel;
use crate::pick::Hit;
use crate::render::Renderer;

/// World units a second.
const FLY_SPEED: f32 = 6.0;
/// Radians a point of mouse drag.
const LOOK_SPEED: f32 = 0.005;

struct Open {
    level: EditorLevel,
    renderer: Option<Renderer>,
    texture: Option<egui::TextureId>,
    cam: Camera,
    selected: Option<Hit>,
}

#[derive(Default)]
pub struct EditorTab {
    open: Option<Open>,
    error: Option<String>,
}

/// Where the camera starts: at the player's start, a little above head height (stepping back
/// from it can put the camera behind a wall), else above the middle of the level, looking down.
pub fn start_camera(level: &EditorLevel) -> Camera {
    if let Some((pos, yaw)) = level.start {
        let mut cam = Camera::behind(pos, yaw, 0.0, 2.0);
        cam.pitch = -0.15;
        return cam;
    }
    let bounds = ts2::scene::bounds(&level.geometry);
    let centre = bounds.map_or(Vec3::ZERO, |(lo, hi)| (Vec3::from(lo) + Vec3::from(hi)) / 2.0);
    let mut cam = Camera::behind(centre, 0.0, 20.0, 20.0);
    cam.pitch = -0.6;
    cam
}

impl EditorTab {
    /// The level currently open, if any.
    pub fn level_number(&self) -> Option<usize> {
        self.open.as_ref().map(|o| o.level.number)
    }

    /// Draws the section. `game` is the checked game folder; `level` the chosen level, kept in
    /// the launcher's settings.
    pub fn ui(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame, game: Option<&Path>, level: &mut usize) -> bool {
        let mut changed_level = false;
        ui.horizontal(|ui| {
            ui.heading("Level editor");
            ui.label("(read-only preview: select and inspect)");
        });
        ui.horizontal(|ui| {
            let name = |n: usize| ts2::campaign::level(n).map_or_else(String::new, |l| format!("{n}. {}", l.name));
            egui::ComboBox::from_id_salt("editor level").selected_text(name(*level)).width(240.0).show_ui(ui, |ui| {
                for l in &ts2::campaign::LEVELS {
                    changed_level |= ui.selectable_value(level, l.number, name(l.number)).changed();
                }
            });
            let can_open = game.is_some();
            if ui.add_enabled(can_open, egui::Button::new("Open")).on_disabled_hover_text("Choose the game folder on the Game files tab first").clicked()
                && let Some(g) = game
            {
                self.open_level(g, *level);
            }
            if let Some(o) = &self.open {
                ui.label(format!("Open: {}", name(o.level.number)));
            }
        });
        if let Some(e) = &self.error {
            ui.colored_label(egui::Color32::from_rgb(220, 80, 60), e);
        }
        let Some(open) = self.open.as_mut() else {
            ui.add_space(12.0);
            ui.label("Pick a level and press Open. In the view: right-drag looks round, W/A/S/D fly, Q/E go down and up, Shift is faster, a left click selects, Escape clears.");
            return changed_level;
        };

        egui::SidePanel::right("editor inspector").resizable(true).default_width(300.0).show_inside(ui, |ui| inspector(ui, open));
        egui::CentralPanel::default().show_inside(ui, |ui| viewport(ui, frame, open));
        changed_level
    }

    fn open_level(&mut self, game: &Path, number: usize) {
        match EditorLevel::load(game, number) {
            Ok(level) => {
                let cam = start_camera(&level);
                self.open = Some(Open { level, renderer: None, texture: None, cam, selected: None });
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }
}

fn inspector(ui: &mut egui::Ui, open: &mut Open) {
    ui.heading("Selection");
    let Some(hit) = open.selected else {
        ui.label("Nothing selected. Left-click a level piece, a creature or a pickup.");
        ui.add_space(8.0);
        counts(ui, &open.level);
        return;
    };
    ui.label(egui::RichText::new(open.level.name(hit.target)).strong());
    egui::Grid::new("editor rows").num_columns(2).striped(true).show(ui, |ui| {
        for (k, v) in open.level.inspect(hit.target, hit.texture) {
            ui.label(k);
            ui.add(egui::Label::new(v).wrap());
            ui.end_row();
        }
        let p = hit.point;
        ui.label("Clicked at");
        ui.label(format!("{:.0}, {:.0}, {:.0}", p.x, p.y, p.z));
        ui.end_row();
    });
    ui.add_space(8.0);
    counts(ui, &open.level);
}

fn counts(ui: &mut egui::Ui, level: &EditorLevel) {
    let pieces = level.ngn.layers.first().map_or(0, |l| l.instances.len());
    ui.weak(format!("{pieces} level pieces, {} creature spawns, {} pickups.", level.spawns.len(), level.pickups.len()));
}

fn viewport(ui: &mut egui::Ui, frame: &eframe::Frame, open: &mut Open) {
    let (rect, response) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
    let Some(rs) = frame.wgpu_render_state() else {
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "The 3D view needs the wgpu renderer.", egui::FontId::proportional(16.0), egui::Color32::GRAY);
        return;
    };
    let ppp = ui.ctx().pixels_per_point();
    let px = [(rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32];

    // Looking and flying.
    if response.dragged_by(egui::PointerButton::Secondary) {
        let d = response.drag_delta();
        open.cam.look(d.x * LOOK_SPEED, -d.y * LOOK_SPEED);
    }
    let mut moving = false;
    if response.hovered() && !ui.ctx().wants_keyboard_input() {
        let (dt, step, escape) = ui.input(|i| {
            let k = |key| if i.key_down(key) { 1.0 } else { 0.0 };
            let fast = if i.modifiers.shift { 4.0 } else { 1.0 };
            let step = Vec3::new(k(egui::Key::D) - k(egui::Key::A), k(egui::Key::E) - k(egui::Key::Q), k(egui::Key::W) - k(egui::Key::S)) * fast;
            (i.stable_dt.min(0.1), step, i.key_pressed(egui::Key::Escape))
        });
        if step != Vec3::ZERO {
            open.cam.fly(step * FLY_SPEED * dt);
            moving = true;
        }
        if escape {
            open.selected = None;
            if let Some(r) = open.renderer.as_mut() {
                r.set_highlight(&rs.device, &[]);
            }
        }
    }

    let renderer = open.renderer.get_or_insert_with(|| Renderer::new(&rs.device, &rs.queue, &open.level));
    // Selecting.
    if response.clicked()
        && let Some(pos) = response.interact_pointer_pos()
    {
        let at = Vec2::new((pos.x - rect.min.x) * ppp, (pos.y - rect.min.y) * ppp);
        let ray = open.cam.ray(at, Vec2::new(px[0] as f32, px[1] as f32));
        open.selected = open.level.picks.pick(&ray);
        let tris = open.selected.map_or(&[][..], |h| open.level.outline(h.target));
        renderer.set_highlight(&rs.device, tris);
    }

    if renderer.resize(&rs.device, px) {
        let target = renderer.target.as_ref().expect("resized");
        let mut egui_renderer = rs.renderer.write();
        match open.texture {
            Some(id) => egui_renderer.update_egui_texture_from_wgpu_texture(&rs.device, &target.view, wgpu::FilterMode::Linear, id),
            None => open.texture = Some(egui_renderer.register_native_texture(&rs.device, &target.view, wgpu::FilterMode::Linear)),
        }
    }
    renderer.render(&rs.device, &rs.queue, &open.cam);
    if let Some(id) = open.texture {
        ui.painter().image(id, rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
    }
    ui.painter().text(rect.left_bottom() + egui::vec2(6.0, -6.0), egui::Align2::LEFT_BOTTOM, open.cam.to_fix(), egui::FontId::monospace(11.0), egui::Color32::from_gray(200));
    if moving || response.dragged() {
        ui.ctx().request_repaint();
    }
}
