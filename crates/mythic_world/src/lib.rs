//! Plain-data records and the `World` tables that hold them.
//!
//! Associations (see docs/features/world-and-characters.md):
//! - Player → its own Player controller, and optionally a Character it plays.
//! - Character → optionally one Body. A Character persists without a Body.
//! - Body → exactly one Character (the one it embodies).
//! - Controller → optionally one Body it possesses. A Body has at most one Controller.

pub mod error;
pub mod events;

use mythic_ai::Intellect;
use mythic_definitions::damage_types::DamageParts;
use mythic_definitions::action_categories::ActionCategoryId;
use mythic_definitions::accessories::Blast;
use mythic_definitions::tags::TagCounts;
use mythic_factions::FactionId;
use mythic_ids::{AccessoryId, BodyId, CharacterId, ControllerId, IdCounters, MissileId, ObstacleId, PlayerId, ZoneId};
use mythic_math::Vector3;
use mythic_resourceful::{Modifier, StatBlock};

/// A missile in flight (launched and advanced by `mythic_combat::missiles`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Missile {
	pub id: MissileId,
	pub owner: CharacterId,
	/// The owner's body at launch; its own rays ignore it.
	pub owner_body: Option<BodyId>,
	pub position: Vector3,
	/// m/s, RH Z-up.
	pub velocity: Vector3,
	/// Typed parts dealt to the body it hits.
	pub damages: DamageParts,
	/// Metres it may still travel; it is removed once this reaches 0.
	pub remaining_range: f32,
	/// Downward acceleration, m/s² (0: flies straight).
	pub gravity: f32,
	/// Seconds until it detonates (blast missiles with a fuse).
	pub fuse_remaining: Option<f32>,
	/// Detonates instead of hitting one body (see `combat::missiles`).
	pub blast: Option<Blast>,
	/// Came to rest on level geometry: it waits for its fuse.
	pub resting: bool,
	/// The accessory definition that fired it (for presentation), if any.
	pub accessory: Option<usize>,
}

/// A hazard zone: while it lasts it re-applies `status` to living characters within
/// `radius` of `position` that meet the conditions of the effect that placed it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zone {
	pub id: ZoneId,
	/// The character whose effect placed it (conditions are judged from it; statuses it
	/// applies are credited to it).
	pub owner: CharacterId,
	pub position: Vector3,
	pub radius: f32,
	/// Seconds left.
	pub remaining: f64,
	/// Accessory definition it applies, for `refresh` s.
	pub status: usize,
	pub refresh: f64,
	/// The placing effect (accessory definition and effect index), for its conditions.
	pub accessory: usize,
	pub effect: usize,
}

/// A timed obstacle (an `obstacle` effect's box): the host mirrors it as a world collider.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Obstacle {
	pub id: ObstacleId,
	/// The character whose effect placed it.
	pub owner: CharacterId,
	/// The placing effect (accessory definition and effect index).
	pub accessory: usize,
	pub effect: usize,
	/// The middle of its base, on the ground.
	pub position: Vector3,
	/// Facing, as a body's yaw: its width runs across it, its depth along it.
	pub yaw: f32,
	/// Width, height, depth (m).
	pub size: [f32; 3],
	/// Seconds left.
	pub remaining: f64,
}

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
	/// Derived by `mythic_accessories` (passive modifier effects) on every accessory change;
	/// `stats.effective` is derived from these. Never edited directly.
	pub modifiers: Vec<Modifier>,
	/// Tag counts granted by the held accessories (each held instance counts once per tag),
	/// derived alongside `modifiers` on every accessory change. Never edited directly.
	pub tags: TagCounts,
	/// Faction, initially from the definition; `None` is unaligned.
	pub faction: Option<FactionId>,
	/// The action category used most recently (presentation: the wielded accessory is
	/// that category's active one). `None` until the first category use.
	pub last_used_category: Option<ActionCategoryId>,
	pub life: Life,
	/// The character that summoned it (see `combat::summons`); master-linked characters
	/// are always allies.
	pub master: Option<CharacterId>,
	/// Seconds until a summon is dismissed; counts down only while alive. `None` = no limit.
	pub lifetime: Option<f64>,
}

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
	/// Remaining cooldown per effect (indexed like the definition's effects). For a tick
	/// `damage` effect it is the time until its next hit.
	pub cooldowns: Vec<f64>,
	/// The character whose effect or zone added it; `None` when self-applied or
	/// environmental. Periodic damage is credited to it.
	pub source: Option<CharacterId>,
}

/// Last-known physical state of a body, reported by the client each step.
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
	pub id: BodyId,
	pub character: CharacterId,
	pub pose: Pose,
	pub velocity: Vector3,
	pub on_floor: bool,
	pub gravity: Vector3,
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
	/// An AI mind (see `mythic_ai`).
	Ai(Intellect),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Controller {
	pub id: ControllerId,
	pub kind: ControllerKind,
	pub body: Option<BodyId>,
}

/// All record tables. Plain data; behaviour lives in free functions
/// (`mythic_characters::lifecycle` / `possession`, `mythic_sim`'s step).
#[derive(Clone, Debug, Default)]
pub struct World {
	pub players: Vec<Player>,
	pub characters: Vec<Character>,
	pub bodies: Vec<Body>,
	pub controllers: Vec<Controller>,
	pub missiles: Vec<Missile>,
	pub zones: Vec<Zone>,
	pub obstacles: Vec<Obstacle>,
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
