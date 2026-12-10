//! The game being played: Buzz, the level and everything in it that moves, as one value a
//! front end owns and steps. The desktop viewer still runs the tick itself; its steps move in
//! here a piece at a time (roadmap 0.4), so that other front ends (the 3DS) can play too.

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
}
