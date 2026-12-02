//! Campaign order is distinct from the executable's level/script IDs.
//! InitLevelPlay (0x452FC0) stores IDs 11..15 in level01..05/level1.*.
//! The retail campaign plays internal ID 6 (Bombs Away) third, and ID 3
//! (Slime Time) sixth. Never swap script IDs without also swapping their assets.
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy)]
pub struct Level {
    pub number: usize,
    pub internal_id: usize,
    pub name: &'static str,
}

pub const LEVELS: [Level; 15] = [
    Level {
        number: 1,
        internal_id: 1,
        name: "Andy's House",
    },
    Level {
        number: 2,
        internal_id: 2,
        name: "Andy's Neighborhood",
    },
    Level {
        number: 3,
        internal_id: 6,
        name: "Bombs Away",
    },
    Level {
        number: 4,
        internal_id: 4,
        name: "Construction Yard",
    },
    Level {
        number: 5,
        internal_id: 5,
        name: "Alleys and Gullies",
    },
    Level {
        number: 6,
        internal_id: 3,
        name: "Slime Time",
    },
    Level {
        number: 7,
        internal_id: 7,
        name: "Al's Toy Barn",
    },
    Level {
        number: 8,
        internal_id: 8,
        name: "Al's Space Land",
    },
    Level {
        number: 9,
        internal_id: 9,
        name: "Toy Barn Encounter",
    },
    Level {
        number: 10,
        internal_id: 10,
        name: "Elevator Hop",
    },
    Level {
        number: 11,
        internal_id: 11,
        name: "Al's Penthouse",
    },
    Level {
        number: 12,
        internal_id: 12,
        name: "The Evil Emperor Zurg",
    },
    Level {
        number: 13,
        internal_id: 13,
        name: "Airport Infiltration",
    },
    Level {
        number: 14,
        internal_id: 14,
        name: "Tarmac Trouble",
    },
    Level {
        number: 15,
        internal_id: 15,
        name: "Prospector Showdown",
    },
];

pub fn level(number: usize) -> Option<&'static Level> {
    number.checked_sub(1).and_then(|i| LEVELS.get(i))
}

/// The campaign number (1–15, the launcher's order) of internal level `id`.
pub fn number_of(id: usize) -> Option<usize> {
    LEVELS.iter().find(|l| l.internal_id == id).map(|l| l.number)
}

/// The front end's scenes: the title and menus (0) and the level-select map (16).
pub const FRONT: usize = 0;
pub const HUB: usize = 16;
/// The boss-defeated screen: 0x4500A0 loads `gfx\boss.*` for a boss level's id + 0x20.
pub const BOSS_DONE: usize = 0x23;

/// A level's loading picture is scene `LOADING + internal id` (0x4500A0: `gfx\loading`, or
/// `level1a` … `level5c`); the plain id is the demo's.
pub const LOADING: usize = 0x100;

/// The `.ngn` of internal level `id` (0x452FC0): ids above 10 are `level1.*` in folder id − 10.
pub fn scene_path(game: &Path, id: usize) -> PathBuf {
    variant_path(game, id, 0)
}

/// Variant `v` (1–3) of a scene (0x452FC0 load flags 0x55A114 bits 6–7): `levelt<v>.ngn`
/// beside `level.ngn`. Scene 0's are the results screen (1), options (2) and credits (3).
pub fn variant_path(game: &Path, id: usize, v: u8) -> PathBuf {
    if id == BOSS_DONE {
        return game.join("data").join("gfx").join("boss.ngn");
    }
    if id == LOADING {
        return game.join("data").join("gfx").join("loading.ngn");
    }
    if id > LOADING {
        let k = id - LOADING - 1;
        return game.join("data").join("gfx").join(format!("level{}{}.ngn", k / 3 + 1, (b'a' + (k % 3) as u8) as char));
    }
    let (folder, stem) = if id > 10 { (id - 10, "level1") } else { (id, "level") };
    let name = if v == 0 { format!("{stem}.ngn") } else { format!("{stem}t{v}.ngn") };
    game.join("data").join(format!("level{folder:02}")).join(name)
}

impl Level {
    pub fn path(&self, game: &Path) -> PathBuf {
        scene_path(game, self.internal_id)
    }

    pub fn script_available(&self) -> bool {
        self.internal_id <= 15
    }
}
