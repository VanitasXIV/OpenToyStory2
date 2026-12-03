//! Deviation (mod): creatures from other levels, added by scene files (`from = N` on a
//! `[[creature]]`, see `scenefile`).
//!
//! Type ids, behaviour scripts and hit shapes are shared by every level. What a level holds for
//! itself is brought over from the creature's own: its model, animations and textures (`.ngn`),
//! its settings (a spawn of its kind in the `.raw`) and its sounds (`audio`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use crate::formats::ngn::{self, Ngn};
use crate::formats::packets::{self, Spawn};
use crate::scenefile::{Scene, stands_alone, template};

/// What the other levels have lent this one.
#[derive(Debug, Clone, Default)]
pub struct Guests {
    /// The spawn lists of the levels lent from, by launcher level number.
    pub spawns: BTreeMap<usize, Vec<Spawn>>,
    /// The internal id of each lent creature type's level: its sounds play as they do there.
    pub homes: HashMap<u8, u8>,
    /// (Level, type) already looked for, so a missing one isn't read again.
    tried: HashSet<(usize, String)>,
}

/// A creature type another level can lend.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub id: u8,
    pub name: String,
    /// The first launcher level it behaves by itself in.
    pub from: usize,
}

fn read_ngn(game: &Path, number: usize) -> Option<Ngn> {
    ngn::parse(&std::fs::read(crate::campaign::level(number)?.path(game)).ok()?).ok()
}

/// The original spawns of launcher level `number`.
fn read_spawns(game: &Path, number: usize) -> Option<Vec<Spawn>> {
    let raw = std::fs::read(crate::campaign::level(number)?.path(game).with_extension("raw")).ok()?;
    Some(packets::parse(&raw).ok()?.iter().flat_map(packets::spawns).collect())
}

/// Every creature type that behaves by itself in some level and has its model there, by name.
pub fn offers(game: &Path) -> Vec<Offer> {
    let mut out: Vec<Offer> = Vec::new();
    for level in &crate::campaign::LEVELS {
        let (Some(g), Some(spawns)) = (read_ngn(game, level.number), read_spawns(game, level.number)) else { continue };
        for c in &g.creatures {
            let Ok(id) = u8::try_from(c.id) else { continue };
            if !out.iter().any(|o| o.id == id) && template(&spawns, id).is_some_and(|t| stands_alone(&spawns[t])) {
                out.push(Offer { id, name: c.name.clone(), from: level.number });
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Creature `i` of `from`, its textures copied into `ngn`'s table (where they are looked up by
/// name) with `prefix` before their names, so they cannot clash.
pub fn lend(ngn: &mut Ngn, from: &Ngn, i: usize, prefix: &str) -> ngn::Creature {
    let mut creature = from.creatures[i].clone();
    let mut rename = |name: &mut String| {
        if let Some(t) = from.textures.iter().find(|t| t.name == *name) {
            let new = format!("{prefix}{}", t.name);
            if !ngn.textures.iter().any(|x| x.name == new) {
                ngn.textures.push(ngn::Texture { name: new.clone(), bmp: t.bmp.clone() });
            }
            *name = new;
        }
    };
    creature.nodes.iter_mut().filter_map(|n| n.mesh.as_mut()).flat_map(|m| m.textures.iter_mut()).for_each(&mut rename);
    creature.shared_textures.iter_mut().for_each(&mut rename);
    creature
}

impl Guests {
    /// Brings what `scenes`' creatures from other levels need into `ngn`. A type the level
    /// already has keeps the level's own model. Call again when the scenes change: only what is
    /// new is read.
    pub fn gather(&mut self, ngn: &mut Ngn, game: &Path, scenes: &[Scene]) {
        for c in scenes.iter().flat_map(|s| &s.creatures) {
            let Some(from) = c.from else { continue };
            if !self.tried.insert((from, c.creature.to_ascii_lowercase())) {
                continue;
            }
            if !self.spawns.contains_key(&from)
                && let Some(s) = read_spawns(game, from)
            {
                self.spawns.insert(from, s);
            }
            let named = |g: &Ngn| g.creatures.iter().position(|x| x.name.eq_ignore_ascii_case(&c.creature));
            if named(ngn).is_some() {
                continue;
            }
            let Some(other) = read_ngn(game, from) else { continue };
            let Some(i) = named(&other) else { continue };
            let lent = lend(ngn, &other, i, &format!("level{from:02}:"));
            // Two types can't share an id.
            if ngn.creatures.iter().all(|x| x.id != lent.id)
                && let (Ok(id), Some(home)) = (u8::try_from(lent.id), crate::campaign::level(from))
            {
                self.homes.insert(id, home.internal_id as u8);
                ngn.creatures.push(lent);
            }
        }
    }
}
