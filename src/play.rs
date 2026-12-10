//! The game being played: Buzz, the level and everything in it that moves, as one value a
//! front end owns and steps. The desktop viewer still runs most of the tick itself; its steps
//! move in here a piece at a time (roadmap 0.4), so that other front ends (the 3DS) can play
//! too. What a step wants heard or drawn differently comes back as events, in order.

use glam::Vec3;

/// What a level's play keeps between ticks.
pub struct Play {
    pub world: crate::game::World,
    pub player: Option<crate::game::Player>,
    /// The original follow camera (play mode).
    pub orig_cam: Option<crate::camera::Camera>,
    /// The abilities the level's gates were last set up for (0x4A2080).
    pub abilities_shown: u8,
    pub random_table: Option<Vec<u8>>,
    pub poles: Vec<crate::formats::leveldat::Pole>,
    pub ledges: (Vec<[[i32; 3]; 2]>, Vec<[[i32; 3]; 2]>),
    /// Coins, tokens, batteries and power-ups (level.dat list 63 + special objects).
    pub pickups: Option<crate::pickups::Pickups>,
    /// Special objects (moved, turned and hidden by pickups and level scripts), drawn each frame.
    pub specials: crate::specials::Specials,
    pub boxes: Option<crate::boxes::Boxes>,
    pub script: Option<Box<dyn crate::script::Script>>,
    pub creatures: Option<crate::creatures::Creatures>,
    pub lasers: crate::laser::Lasers,
    pub particles: crate::particles::Particles,
    /// List 58's sparkles (0x49FB40).
    pub rewards: crate::rewards::Rewards,
    /// The token sequence: Buzz stops, the menu, the victory.
    pub tokens: crate::tokens::Tokens,
    /// Mr Potato Head's missing part: hidden at the start (0x4A2080), shown once he has it
    /// back (0x4A2480). The part number while hidden, -1 once done.
    pub potato_part: i32,
    /// The scene's level.dat lists.
    pub level_lists: Vec<crate::formats::leveldat::PointList>,
    /// The light on Buzz (0x830D60).
    pub lights: crate::lights::Lights,
    /// Game ticks since Buzz was put in the level.
    pub ticks_run: u64,
    /// First person (0x4038E0), with the level's hook points (level.dat list 59) settled on
    /// their floors for the grappling hook.
    pub look: crate::look::FirstPerson,
    /// The level's rain, if it has any (`Script::rain`), started by its first tick.
    pub rain: Option<crate::rain::Rain>,
    /// The rocket boots were running last frame (their flames go when they stop).
    pub rocket_on: bool,
}

/// What a step of play wants from the front end, in the order it happened.
#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    /// A flat (non-positional) sound.
    Flat(u16),
    /// A voice line from Buzz.
    Voice(u16),
    /// A sound-bank slot at a volume, from `at` (object units).
    Slot { slot: u16, volume: i32, at: [i32; 3] },
    /// Mr Potato Head (creature 9) without (`hidden`) or with his part `part` again.
    PotatoPart { part: i32, hidden: bool },
}

/// The presses a conversation reads on its first tick of a frame.
pub struct Talk<'a> {
    pub jump: &'a mut bool,
    pub square: &'a mut bool,
}

/// A scene's `.dat` / `.raw` beside its `.ngn`. The texture variants (`levelt1.ngn`,
/// `level1t3.ngn`, …) are built from their base scene's files (data\level16\levelt1.cfg:
/// `level1.dat`, `level1.raw`), so they fall back to the stem without `tN`.
pub fn scene_file(ngn: &std::path::Path, ext: &str) -> std::path::PathBuf {
    let own = ngn.with_extension(ext);
    let stem = ngn.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    match stem.char_indices().rev().nth(1) {
        Some((i, 't')) if !own.exists() && stem[i + 1..].bytes().all(|b| b.is_ascii_digit()) => ngn.with_file_name(format!("{}.{ext}", &stem[..i])),
        _ => own,
    }
}

/// What a level's play is built from: the parts a front end has already read.
pub struct Sources<'a> {
    /// The level file, parsed (with any mods' changes applied).
    pub ngn: &'a crate::formats::ngn::Ngn,
    /// Its path (`data\levelNN\level.ngn`): the level's number and its neighbour files
    /// (`level.dat`, the terrain file, `data\rand.dat`) come from it.
    pub path: &'a std::path::Path,
    /// The user's `toy2.exe`, parsed: start positions, creature, box and script tables.
    pub exe: Option<&'a crate::formats::exe::Exe>,
    /// The level's creature spawns (`level.raw`'s packets).
    pub spawns: &'a [crate::formats::packets::Spawn],
    /// The render mesh's detailed set: the collision when the level has no terrain file.
    pub render: &'a [crate::scene::Batch],
    /// Deviation (mod): scene files, the solids their pieces add and the levels their guest
    /// creatures come from. Empty without mods.
    pub scenes: &'a [crate::scenefile::Scene],
    pub solids: &'a [crate::pieces::Solid],
    pub homes: &'a std::collections::HashMap<u8, u8>,
}

/// How the follow camera is steered this frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct CameraInput {
    /// The follow camera drives the view (otherwise it isn't ticked between ticks).
    pub follow: bool,
    /// The passive camera option (0x52F0CC bit 0x40 clear).
    pub passive: bool,
    /// Deviation: the right stick swinging the camera round him.
    pub orbit: i32,
    /// The pad bits the camera reads (0x10 up, 0x40 down, 0x80 left, 0x20 right, 0x100 L2,
    /// 0x200 R2, 0x1000 the camera button).
    pub pad: u32,
}

/// Where a frame of Buzz's ticks started from, for drawing between ticks.
#[derive(Debug, Clone, Default)]
pub struct BuzzFrame {
    /// Game ticks run (0 on a frame shorter than a tick).
    pub ticks: u32,
    /// Buzz's position and facing, and the special objects' positions, before the last tick.
    pub buzz_before: Vec3,
    pub facing_before: i32,
    pub specials_before: std::collections::HashMap<u16, [f32; 3]>,
}

impl Play {
    /// A level's play, Buzz not in it yet, and notes on what was found or missing (for a log).
    pub fn load(src: Sources) -> (Play, Vec<String>) {
        use crate::formats::{exe, leveldat};
        let mut notes = Vec::new();
        let dat_path = scene_file(src.path, "dat");
        let level_no = exe::level_number(src.path);
        // Pickups from the level's .dat file; their special objects are drawn per frame (they
        // tumble and disappear), so the static level leaves them out.
        let mut pickups = level_no.and_then(|lv| {
            let dat = std::fs::read(&dat_path).ok()?;
            match crate::scenefile::pickups(lv, &dat, src.exe, src.scenes) {
                Ok((p, _)) => Some(p),
                Err(e) => {
                    notes.push(format!("no pickups: {e}"));
                    None
                }
            }
        });
        let mut specials = crate::specials::Specials::new(src.ngn);
        // Collision: the original's TERRAIN.ALL / TERR1.ALL next to the level, else the render mesh.
        let terrain = crate::formats::terrain::path_for(src.path)
            .and_then(|p| std::fs::read(&p).ok().map(|b| (p, b)))
            .and_then(|(p, b)| match crate::formats::terrain::parse(&b) {
                Ok(t) => Some(t),
                Err(e) => {
                    notes.push(format!("{}: {e}", p.display()));
                    None
                }
            });
        let mut world = match &terrain {
            Some(t) => {
                notes.push(format!("collision from the original terrain file ({} objects; K shows it)", t.objects.len()));
                crate::game::World::from_terrain(t)
            }
            None => {
                notes.push("no terrain file: colliding with the render geometry".into());
                crate::game::World::from_batches(src.render)
            }
        };
        world.add_solids(src.solids);
        // The game's random bytes (data/rand.dat, next to the levelNN folders): idle fidgets.
        let random_table = src.path.parent().and_then(|d| d.parent()).and_then(|d| std::fs::read(d.join("rand.dat")).ok());
        let level_lists = std::fs::read(&dat_path).ok().and_then(|b| leveldat::parse(&b).ok()).unwrap_or_default();
        // Poles and ropes (list 61), ledges Buzz can grab (list 60) and zip lines (list 62).
        let poles = leveldat::poles(&level_lists);
        let ledges = (leveldat::segments(&level_lists, leveldat::LEDGES), leveldat::segments(&level_lists, leveldat::ZIP_LINES));
        // Creatures run their behaviour scripts in play mode (exe tables needed), with hit
        // shapes from each character's .all file.
        let mut creatures = src.exe.map(|e| crate::creatures::Creatures::new(src.spawns, Some(e), random_table.clone().unwrap_or_default()));
        if let (Some(cr), Some(data)) = (creatures.as_mut(), src.path.parent().and_then(|d| d.parent())) {
            cr.load_shapes(data);
            cr.load_animations(src.ngn);
            cr.homes = src.homes.clone();
        }
        // Pushable boxes and the level script, selected by executable ID.
        let boxes = level_no.map(|lv| crate::boxes::Boxes::new(lv, &level_lists, src.exe, &world, &mut specials));
        let script = level_no.and_then(|lv| crate::script::for_level(lv, &world, &mut specials, src.exe, &level_lists, random_table.clone()));
        // Deviation: every creature stays in play wherever the camera is. The original (0x4086F0)
        // freezes those beyond about 3200 level units of the camera (all of them in play only in
        // level 6), hidden there by its short draw distance; drawn further here, they visibly
        // stopped mid-move, and the Tin Man's attack cycle paused whenever the camera looked away.
        if let Some(c) = creatures.as_mut() {
            c.always_active = true;
        }
        if let Some(p) = pickups.as_mut() {
            p.probe_floors(&world);
        }
        let lasers = crate::laser::Lasers::new(random_table.clone().unwrap_or_default());
        let mut particles = crate::particles::Particles::new(src.exe, random_table.clone().unwrap_or_default());
        particles.level = level_no.unwrap_or(0);
        let lights = level_no.map_or_else(Default::default, |lv| crate::lights::Lights::new(src.exe, lv));
        let mut look = crate::look::FirstPerson::default();
        look.hooks = level_lists.iter().find(|l| l.kind == 59).map(|l| l.points.clone()).unwrap_or_default();
        look.settle_hooks(&world);
        let mut play = Play {
            world,
            player: None,
            random_table,
            poles,
            ledges,
            orig_cam: None,
            abilities_shown: u8::MAX,
            pickups,
            specials,
            boxes,
            script,
            creatures,
            lasers,
            particles,
            rewards: crate::rewards::Rewards::new(&level_lists),
            tokens: Default::default(),
            potato_part: 0,
            level_lists,
            lights,
            ticks_run: 0,
            look,
            rain: None,
            rocket_on: false,
        };
        // The first-person helmet and arms only show in first person.
        for id in crate::look::MODEL {
            play.specials.set_scale(id, [0; 3]);
        }
        (play, notes)
    }

    /// Puts Buzz in the level with his feet at `feet` (game units), facing `facing` (12-bit),
    /// animated by the exe's move table if given, and the follow camera behind him. The
    /// level's start is `exe.player_start(level)`, its feet `world.start_floor(pos)`.
    pub fn put_buzz(&mut self, feet: Vec3, facing: i32, anim: Option<crate::buzz::BuzzAnimator>) {
        let mut player = crate::game::Player::new(feet);
        player.set_facing(facing);
        player.anim = anim;
        if let Some(r) = &self.random_table {
            player.set_random_table(r.clone());
        }
        player.set_poles(self.poles.clone());
        player.set_ledges(self.ledges.0.clone(), self.ledges.1.clone());
        self.orig_cam = Some(crate::camera::Camera::new(&player));
        self.player = Some(player);
        self.ticks_run = 0;
    }

    /// Buzz's ticks for `dt` seconds (0x436220): before each, the boxes and the level script
    /// (0x433700) and, on all but the last, the follow camera, as that tick left him.
    pub fn buzz_frame(&mut self, input: crate::game::Input, dt: f32, camera: CameraInput) -> BuzzFrame {
        let Some(player) = self.player.as_mut() else { return BuzzFrame::default() };
        let (boxes, specials, script) = (&mut self.boxes, &mut self.specials, &mut self.script);
        // What the last tick started from, however many ticks this frame runs: blending from
        // further back makes a slow frame jump backwards.
        let mut buzz_before = player.pos;
        let mut facing_before = player.facing;
        let mut specials_before = std::collections::HashMap::new();
        // Ticks before the last one run the camera here, on Buzz as that tick left him; the
        // last runs in `follow_camera`, with its focus.
        let mut ran = 0;
        let (orig_cam, follow) = (&mut self.orig_cam, camera.follow);
        if let Some(c) = orig_cam.as_mut() {
            c.passive = camera.passive;
            c.orbit = camera.orbit;
            c.pad = camera.pad;
        }
        if let (Some(l), Some(c)) = (script.as_mut(), orig_cam.as_ref()) {
            l.view = (c.pos, c.look_yaw);
        }
        let ticks = player.update_with(&self.world, input, dt, &mut |p, w| {
            buzz_before = p.pos;
            facing_before = p.facing;
            specials_before = specials.objects.iter().map(|(&id, s)| (id, s.pos)).collect();
            if ran > 0 {
                if let Some(c) = orig_cam.as_mut().filter(|_| follow && p.first_person == 0) {
                    c.tick(p, w);
                    let t = std::mem::take(&mut c.turn_buzz);
                    if t != 0 {
                        p.set_facing((p.facing + t) & 0xFFF);
                    }
                }
            }
            ran += 1;
            if let Some(b) = boxes.as_mut() {
                b.tick(p, w, specials);
                if let Some(l) = script.as_mut() {
                    l.step(w, specials, p, b);
                }
            }
        });
        self.ticks_run += ticks as u64;
        BuzzFrame { ticks, buzz_before, facing_before, specials_before }
    }

    /// First person (0x4038E0) for a frame's `ticks`, run in place of the follow camera.
    /// `pad` is the first tick's: its presses (R1, L1) and mouse motion count once. A script's
    /// look-at scene (0x4020F0) ends it; leaving it puts the follow camera back behind Buzz
    /// (state 5). Deviation (mod): `hide` drops the helmet and the arms. Returns the sounds
    /// it made, to play flat.
    pub fn first_person_frame(&mut self, ticks: u32, pad: crate::look::Pad, hide: [bool; 2]) -> Vec<u16> {
        let Some(player) = self.player.as_mut() else { return Vec::new() };
        let was_fp = player.first_person != 0;
        if let Some(cr) = self.creatures.as_mut() {
            for t in 0..ticks {
                let pad = if t == 0 { pad } else { crate::look::Pad { r1_pressed: false, l1_pressed: false, mouse: [0; 2], ..pad } };
                if player.first_person != 0 {
                    self.look.tick(player, cr, &mut self.particles, &mut self.specials, &self.world, pad);
                    for (id, hidden) in crate::look::MODEL.into_iter().zip(hide) {
                        if hidden {
                            self.specials.set_scale(id, [0; 3]);
                        }
                    }
                }
            }
        }
        if player.first_person != 0 && self.script.as_ref().is_some_and(|l| l.look.is_some()) {
            self.look.cancel(player, &mut self.particles, &mut self.specials);
        }
        if was_fp && player.first_person == 0 {
            self.orig_cam = Some(crate::camera::Camera::new(player));
        }
        std::mem::take(&mut self.look.sounds)
    }

    /// Buzz's shots this frame, which hit before the creatures move (0x434990 runs in his
    /// update, before 0x4086F0): laser beams with their impacts (0x4A5D30: a flash by kind,
    /// smoke off walls, five sparks), and discs (0x4A4960, at most 6 in flight, 0x4A4910).
    /// Then the effects his moves left. `camera` and `forward` (game space) are the view, which
    /// picks the creatures a beam can lock on to. Deviation (mod): `muzzle` is a weapon's,
    /// `bullets` its shot style.
    pub fn shots_frame(&mut self, camera: Vec3, forward: Vec3, muzzle: Option<[i32; 3]>, bullets: bool) {
        let Some(player) = self.player.as_mut() else { return };
        let shots: Vec<crate::game::Shot> = player.shots.drain(..).collect();
        if let Some(cr) = self.creatures.as_mut() {
            let mut sounds = Vec::new();
            for shot in shots {
                // The arm's tip: ahead of his chest along the shot.
                let a = shot.yaw as f32 / 4096.0 * std::f32::consts::TAU;
                let tip = muzzle.unwrap_or([shot.origin[0] + (a.sin() * 90.0 * 32.0) as i32, shot.origin[1], shot.origin[2] + (a.cos() * 90.0 * 32.0) as i32]);
                let slots: Vec<Vec3> = cr.slots.iter().map(|c| Vec3::from(c.pos.map(|v| v as f32 / 32.0))).collect();
                let visible = |i: usize| {
                    let d = slots[i] - camera;
                    d.dot(forward) > d.length() * 0.6
                };
                let events = self.lasers.fire(shot, tip, player, &self.world, cr, &visible);
                if bullets {
                    self.lasers.bulletize();
                }
                for ev in events {
                    match ev {
                        crate::laser::Event::Sound(id, at) => sounds.push((id, at)),
                        crate::laser::Event::Impact { at, kind, wall, first_person } => {
                            let (t, m) = match kind {
                                0 if first_person => (0xB, 5),
                                0 => (1, 2),
                                1 => (10, 5),
                                _ => (0x49, 2),
                            };
                            self.particles.spawn(at, t, m);
                            if wall {
                                self.particles.spawn(at, 5, 2);
                            }
                            for _ in 0..5 {
                                if let Some(k) = self.particles.spawn(at, 4, 4) {
                                    let r = self.particles.rand() as i32;
                                    self.particles.slots[k].life = (r & 0xF) * 2 + 0x18;
                                }
                            }
                        }
                    }
                }
            }
            // Discs: homing (0x47) at the nearest creature it can hit within 4096 units, or in
            // first person the one targeted; else straight (0x48) at a third of full speed
            // along the aim.
            let disc_shots: Vec<crate::game::Shot> = player.disc_shots.drain(..).collect();
            for shot in disc_shots {
                if self.particles.discs_in_flight() >= 6 {
                    continue;
                }
                let a = shot.yaw as f32 / 4096.0 * std::f32::consts::TAU;
                let tip = [shot.origin[0] + (a.sin() * 90.0 * 32.0) as i32, shot.origin[1], shot.origin[2] + (a.cos() * 90.0 * 32.0) as i32];
                let target = if shot.first_person { self.look.target } else { cr.disc_target(player.pos_obj()) };
                let sin = |x: i32| crate::script::sin_table(x);
                match target {
                    Some(t) => {
                        if let Some(k) = self.particles.create(tip, [0, -2, 0], shot.yaw << 2, 0, 0, 0x47) {
                            self.particles.slots[k].target = Some(t);
                        }
                    }
                    None => {
                        let flat = sin(shot.pitch + 0x400);
                        let vel = [(sin(shot.yaw) * flat >> 14) / 3, -sin(shot.pitch) / 3, (sin(shot.yaw + 0x400) * flat >> 14) / 3];
                        self.particles.create(tip, vel, 0, 0, 0, 0x48);
                    }
                }
                sounds.push((0x54, player.pos_obj()));
                player.disc_ammo -= 1;
            }
            cr.sounds.extend(sounds);
        }
        for (at, t, m, angle) in player.effects.drain(..) {
            if let Some(k) = self.particles.spawn(at, t, m) {
                self.particles.slots[k].angle = angle & 0xFFF;
            }
        }
    }

    /// The rest of a frame's ticks after Buzz and his shots: Buzz's rocket flames, then each
    /// tick the particles, the level's rain, the rewards, the pickups the boxes and the
    /// script put out or show, the particles Buzz touches and the laser beams' lives.
    /// `camera` is the camera's place in game units and `yaw` its heading (rain falls in front
    /// of it). `each_tick` runs after every tick (the desktop's HUD).
    pub fn effects_frame(&mut self, ticks: u32, camera: [f32; 3], yaw: i32, mut each_tick: impl FnMut(&Play)) {
        let Some(player) = self.player.as_mut() else { return };
        if std::mem::take(&mut player.rocket_lit) {
            self.particles.rocket_flames(player.pos_obj(), player.rocket);
        }
        if player.rocket == 0 && std::mem::replace(&mut self.rocket_on, false) {
            self.particles.end_rocket_flames();
        }
        self.rocket_on |= player.rocket > 0;
        self.particles.buzz_vel = player.vel;
        self.particles.camera = camera.map(|v| (v * 32.0) as i32);
        for _ in 0..ticks {
            let player = self.player.as_ref().expect("Buzz is in play");
            if let Some(cr) = self.creatures.as_ref() {
                self.particles.aims = cr.aims();
            }
            self.particles
                .tick(&self.world, (player.pos_obj(), player.facing));
            if let Some(sprite) = self.script.as_ref().and_then(|l| l.rain) {
                let rain = self
                    .rain
                    .get_or_insert_with(|| crate::rain::Rain::new(sprite));
                let water = (player.water.0 != 0).then_some(player.water.1);
                let cam = self.particles.camera;
                rain.tick(
                    &self.world,
                    &mut self.particles,
                    cam,
                    yaw,
                    player.vel[1],
                    water,
                );
            }
            self.rewards
                .tick(self.particles.camera, &mut self.particles);
            if let Some(b) = self.boxes.as_mut() {
                for k in b.put_out.drain(..) {
                    self.rewards.put_out(k, 0, &mut self.particles);
                }
            }
            if let Some(l) = self.script.as_mut() {
                for (k, g) in l.put_out.drain(..) {
                    self.rewards.put_out(k, g, &mut self.particles);
                }
                for t in l.pop.drain(..) {
                    for p in self.particles.slots.iter_mut().filter(|p| p.life > 0 && p.typ == t) {
                        p.life = 1;
                    }
                }
                if let Some(pk) = self.pickups.as_mut() {
                    if std::mem::take(&mut l.collect_reset) {
                        pk.collectables = 0;
                    }
                    if let Some(shown) = l.show_collectables.take() {
                        pk.show_collectables(shown);
                    }
                    l.collected = pk.collectables;
                }
                for (i, shown) in l.pickups.drain(..) {
                    if let Some(pk) = self.pickups.as_mut() {
                        pk.show_item(i, shown);
                    }
                }
            }
            self.particles.touch(player.pos_obj(), player.spin > 0x14 || player.super_spinning());
            self.lasers.tick();
            each_tick(self);
        }
    }

    /// The follow camera's last tick of a frame (0x4045E0), looking at a boss's focus if one
    /// asks, at `distance` (`camera::DISTANCE` but for mods); it may turn Buzz. Nothing in
    /// first person. Returns the camera as the tick before left it, when the frame ran
    /// several (for drawing between ticks).
    pub fn follow_camera(&mut self, ticks: u32, distance: i32) -> Option<crate::camera::Camera> {
        let player = self.player.as_mut()?;
        let mut before = None;
        if player.first_person == 0
            && let Some(c) = self.orig_cam.as_mut()
        {
            c.focus = self.creatures.as_mut().and_then(|cr| cr.boss.focus.take());
            if ticks > 0 {
                if ticks > 1 {
                    before = Some(c.clone());
                }
                c.target_distance = distance;
                c.tick(player, &self.world);
                let t = std::mem::take(&mut c.turn_buzz);
                if t != 0 {
                    player.set_facing((player.facing + t) & 0xFFF);
                }
            }
        }
        before
    }

    /// `ticks` ticks of the creatures near the camera (0x4086F0) and the level script's
    /// creature steps, conversations and what they hand over: particles, beams, hurts, token
    /// reveals, gates, deaths. `camera` is in game units; `before_last` gets the creatures'
    /// positions before the last tick (for drawing between ticks).
    pub fn creatures_frame(&mut self, ticks: u32, camera: [f32; 3], talk: Talk, before_last: &mut Vec<[i32; 3]>, out: &mut Vec<Out>) {
        let (Some(cr), Some(player)) = (self.creatures.as_mut(), self.player.as_mut()) else { return };
        let cam_obj = camera.map(|v| (v * 32.0) as i32);
        cr.discs_out = player.disc_ammo != 0 && self.particles.discs_in_flight() > 0;
        cr.buzz_firing = player.laser != 0;
        cr.flares.clear();
        for k in 0..ticks {
            if k + 1 == ticks {
                *before_last = cr.slots.iter().map(|c| c.pos).collect();
            }
            cr.tick(&self.world, cam_obj, player.pos_obj());
            cr.contact(player);
        }
        for r in cr.particles.drain(..) {
            self.particles.create(r.pos, r.vel, r.gravity, r.angle, r.spin, r.typ);
        }
        for (r, life) in cr.lasting.drain(..) {
            if let Some(k) = self.particles.create(r.pos, r.vel, r.gravity, r.angle, r.spin, r.typ) {
                self.particles.slots[k].life = life;
            }
        }
        // Routines that hurt Buzz, and beams they draw this frame.
        for (angle, mode) in cr.hurts.drain(..) {
            player.hurt(angle, mode);
        }
        if ticks > 0 {
            self.lasers.ribbons = cr
                .ribbons
                .drain(..)
                .map(|(start, end, color, width)| crate::laser::Beam { start, end, step: [0; 3], life: 0x20, steps: 1, color, width })
                .collect();
            // The grappling hook's rope (0x44E100 type 0x22: brown, 0x1E wide).
            if let Some((start, end)) = player.rope {
                self.lasers.ribbons.push(crate::laser::Beam { start, end, step: [0; 3], life: 0x20, steps: 1, color: [0x80, 0x60, 0x20], width: 0x1E });
            }
        }
        if let Some(l) = self.script.as_mut() {
            for r in l.particles.drain(..) {
                self.particles.create(r.pos, r.vel, r.gravity, r.angle, r.spin, r.typ);
            }
            for (r, life) in l.lasting.drain(..) {
                if let Some(k) = self.particles.create(r.pos, r.vel, r.gravity, r.angle, r.spin, r.typ) {
                    self.particles.slots[k].life = life;
                }
            }
            for (at, t, m, vel, spin) in l.kicked.drain(..) {
                if let Some(k) = self.particles.spawn(at, t, m) {
                    self.particles.slots[k].vel = vel;
                    self.particles.slots[k].spin = spin;
                }
            }
            for (at, t, m, spin, floor) in l.drops.drain(..) {
                if let Some(k) = self.particles.spawn(at, t, m) {
                    self.particles.slots[k].spin = spin;
                    self.particles.slots[k].floor = Some(floor);
                }
            }
            for (at, t, m, spin, life) in l.spawns.drain(..) {
                if let Some(k) = self.particles.spawn(at, t, m) {
                    self.particles.slots[k].spin = spin;
                    if let Some(life) = life {
                        self.particles.slots[k].life = life;
                    }
                }
            }
        }
        for (at, t, m, spin) in cr.spawns.drain(..) {
            if let Some(k) = self.particles.spawn(at, t, m) {
                self.particles.slots[k].spin = spin;
            }
        }
        if let Some(l) = self.script.as_mut() {
            let coins = self.pickups.as_ref().map_or(0, |p| p.coins);
            // Mr Potato Head (creature 9) is missing his part until it's handed over.
            let item = l.item;
            if self.potato_part == 0 && item > 0 {
                self.potato_part = item;
                out.push(Out::PotatoPart { part: item, hidden: true });
            } else if self.potato_part > 0 && item == 0 {
                out.push(Out::PotatoPart { part: self.potato_part, hidden: false });
                self.potato_part = -1;
            }
            l.tokens = self.pickups.as_ref().map_or(0, |p| p.tokens);
            for t in 0..ticks {
                l.step_creatures(&self.world, &mut self.specials, player, cr, coins);
                if !std::mem::take(&mut l.look_ticked) {
                    l.tick_look();
                    l.look_ticked = false;
                }
                // A conversation starting: Buzz and the character take their places.
                if let Some((at, facing, slot)) = l.staging.take() {
                    let g = Vec3::from(at[0].map(|v| v as f32 / 32.0));
                    player.pos = self.world.floor_below(g.x, g.z, g.y - 600.0).map_or(g, |y| Vec3::new(g.x, y, g.z));
                    player.vel = [0; 3];
                    player.set_facing(facing[0]);
                    if let Some(c) = cr.slots.get_mut(slot) {
                        c.pos = at[1];
                        c.angles[1] = facing[1];
                        c.target_facing = facing[1];
                    }
                    out.push(Out::Flat(0x1D));
                }
                if let Some(cs) = l.cutscene.as_mut() {
                    let (j, q) = if t == 0 { (std::mem::take(&mut *talk.jump), std::mem::take(&mut *talk.square)) } else { (false, false) };
                    for ev in cs.tick(j, q) {
                        match ev {
                            crate::cutscene::Event::Sound(id) => out.push(Out::Flat(id)),
                            crate::cutscene::Event::Ended(token) => {
                                l.cutscene = None;
                                if let Some(k) = token {
                                    l.given[k] = true;
                                    if let Some(at) = self.pickups.as_mut().and_then(|pk| pk.reveal_token_animated(k)) {
                                        l.look_at(at.map(|v| v * 32), player.pos_obj(), 0xB4, 0x10);
                                    }
                                }
                                // The follow camera picks up behind him again.
                                self.orig_cam = Some(crate::camera::Camera::new(player));
                                break;
                            }
                        }
                    }
                }
            }
            cr.sounds.append(&mut l.sounds);
            // Mr Potato Head's gift: the shield's cage opens.
            if l.abilities != self.abilities_shown
                && let Some(pk) = self.pickups.as_mut()
            {
                // 0x4A27A0: the gates of the abilities now held open.
                for (cage, mover) in pk.open_gates(l.abilities) {
                    self.specials.set_scale(cage, [0; 3]);
                    self.world.set_mover(mover, false);
                }
                self.abilities_shown = l.abilities;
            }
            for k in l.reveals.drain(..).collect::<Vec<_>>() {
                if let Some(at) = self.pickups.as_mut().and_then(|pk| pk.reveal_token_animated(k)) {
                    l.look_at(at.map(|v| v * 32), player.pos_obj(), 0xB4, 0x10);
                }
            }
            if let Some(pk) = self.pickups.as_mut() {
                for (k, at) in l.token_moves.drain(..) {
                    pk.move_token(k, at);
                }
                for k in l.hides.drain(..) {
                    pk.hide_token(k);
                }
                for (k, touchable) in l.token_touch.drain(..) {
                    pk.set_token_touchable(k, touchable);
                }
            }
            out.extend(l.voices.drain(..).map(Out::Voice));
            out.extend(l.slots.drain(..).map(|(slot, volume, at)| Out::Slot { slot, volume, at }));
        }
        for ev in cr.events.drain(..) {
            let crate::creatures::Event::Died { pos, coin, centre, burst, slot } = ev;
            // 0x405D20: fireballs come with a flash.
            if burst > 0 {
                self.lights.add((centre, 0xF08000, 0x20, slot as i64));
            }
            // 0x405D20's burst: fireballs, or sparkles and smoke.
            for n in 0..burst.unsigned_abs() as i32 {
                if burst > 0 {
                    if let Some(k) = self.particles.spawn(centre, 0x23, 0xE) {
                        let r = self.particles.rand() as i32;
                        self.particles.slots[k].spin = r - 0x80;
                    }
                } else {
                    if let Some(k) = self.particles.spawn(centre, 99, (n as usize & 1) * 10 + 4) {
                        let (a, b, c, d) = (self.particles.rand() as i32, self.particles.rand() as i32, self.particles.rand(), self.particles.rand() as i32);
                        let p = &mut self.particles.slots[k];
                        p.vel[1] -= 0x100;
                        p.life = (a & 0x1F) + 0x78;
                        p.rgb = [(b & 0x7F) as u8 + 0x40; 3];
                        p.spin = if c & 1 == 0 { -0x40 - (d & 0x3F) } else { (d & 0x3F) + 0x40 };
                    }
                    self.particles.spawn(centre, 0x11, 4);
                }
            }
            // The coin is a particle (type 0x3D) that bounces and is picked up by touch.
            if coin {
                self.particles.create([pos[0], pos[1] - 0x1000, pos[2]], [0, -0x800, 0], 0x80, 0, 0, 0x3D);
            }
        }
    }
}
