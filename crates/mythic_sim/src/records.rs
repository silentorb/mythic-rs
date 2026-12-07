//! Plain-data records and the `World` tables that hold them.
//!
//! Associations (see marloth-rogue-godot docs/technical/features/gameplay/players-characters-bodies.md):
//! - Player → its own Player controller, and optionally a Character it plays.
//! - Character → optionally one Body. A Character persists without a Body.
//! - Body → exactly one Character (the one it embodies).
//! - Controller → optionally one Body it possesses. A Body has at most one Controller.

use crate::ai::Intellect;
use crate::factions::FactionId;
use crate::combat::missiles::Missile;
use crate::ids::{AccessoryId, BodyId, CharacterId, ControllerId, IdCounters, PlayerId};
use crate::math::Vec3;
use mythic_resourceful::{Modifier, StatBlock};

/// RH Z-up pose. `yaw` is counter-clockwise about +Z (0 faces +Y); `pitch` is
/// about the body's right axis, positive looks up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
	pub x: f32,
	pub y: f32,
	pub z: f32,
	pub yaw: f32,
	pub pitch: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Player {
	pub id: PlayerId,
	pub controller: ControllerId,
	pub character: Option<CharacterId>,
	/// Where the player's character respawns after death; `None` = no respawn.
	pub spawn: Option<Pose>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Character {
	pub id: CharacterId,
	pub body: Option<BodyId>,
	/// Character definition id it was created from (`data/characters.json`).
	pub definition: String,
	/// Attribute bases, resource values, and cached effective attributes.
	pub stats: StatBlock,
	/// Accessories held (items, equipment, buffs, traits, abilities).
	pub accessories: Vec<Accessory>,
	/// Derived from `accessories` (passive modifier effects) on every accessory change;
	/// `stats.effective` is derived from these. Never edited directly.
	pub modifiers: Vec<Modifier>,
	/// Faction, initially from the definition; `None` is unaligned.
	pub faction: Option<FactionId>,
	/// Player quick slots (keys 1–4 / D-pad); each holds an accessory instance.
	pub slots: [Option<AccessoryId>; SLOT_COUNT],
	/// The wielded accessory: `primary`/`secondary` use its effects.
	pub equipped: Option<AccessoryId>,
	pub life: Life,
}

/// Number of player quick slots.
pub const SLOT_COUNT: usize = 4;

/// Alive, or dead with the timers that follow death (see `combat::life`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Life {
	#[default]
	Alive,
	Dead {
		/// Seconds until a player's character respawns; `None` = never (AI).
		respawn_in: Option<f64>,
	},
}

impl Life {
	pub fn is_alive(self) -> bool {
		matches!(self, Life::Alive)
	}
}

/// An accessory instance. Its behaviour lives in its definition's effects.
#[derive(Clone, Debug, PartialEq)]
pub struct Accessory {
	pub id: AccessoryId,
	/// Index into `Definitions.accessories`.
	pub definition: usize,
	/// Seconds until it expires; `None` is permanent.
	pub remaining: Option<f64>,
	/// Remaining cooldown per effect (indexed like the definition's effects).
	pub cooldowns: Vec<f64>,
}

/// Last-known physical state of a body, reported by the client each step.
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
	pub id: BodyId,
	pub character: CharacterId,
	pub pose: Pose,
	pub velocity: Vec3,
	pub on_floor: bool,
	pub gravity: Vec3,
	/// Seconds until this corpse is removed; `None` while the body is alive.
	pub corpse: Option<f64>,
}

impl Body {
	pub fn is_corpse(&self) -> bool {
		self.corpse.is_some()
	}
}

// Few controllers exist and they live in one Vec, so the unboxed Intellect costs little
// and keeps AI state inline.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum ControllerKind {
	Player(PlayerId),
	/// An AI mind (see `ai`).
	Ai(Intellect),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Controller {
	pub id: ControllerId,
	pub kind: ControllerKind,
	pub body: Option<BodyId>,
}

/// All record tables. Plain data; behaviour lives in free functions
/// (`lifecycle`, `possession`, `sim::step`).
#[derive(Clone, Debug, Default)]
pub struct World {
	pub players: Vec<Player>,
	pub characters: Vec<Character>,
	pub bodies: Vec<Body>,
	pub controllers: Vec<Controller>,
	pub missiles: Vec<Missile>,
	pub ids: IdCounters,
}

impl World {
	pub fn player(&self, id: PlayerId) -> Option<&Player> {
		self.players.iter().find(|p| p.id == id)
	}

	pub fn character(&self, id: CharacterId) -> Option<&Character> {
		self.characters.iter().find(|c| c.id == id)
	}

	pub fn body(&self, id: BodyId) -> Option<&Body> {
		self.bodies.iter().find(|b| b.id == id)
	}

	pub fn controller(&self, id: ControllerId) -> Option<&Controller> {
		self.controllers.iter().find(|c| c.id == id)
	}

	pub fn character_mut(&mut self, id: CharacterId) -> Option<&mut Character> {
		self.characters.iter_mut().find(|c| c.id == id)
	}

	pub fn body_mut(&mut self, id: BodyId) -> Option<&mut Body> {
		self.bodies.iter_mut().find(|b| b.id == id)
	}
}
