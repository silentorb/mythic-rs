//! Authoritative game simulation. Engine-agnostic; no Godot types.
//!
//! Positions and yaw use right-handed Z-up (+X right, +Y forward/north, +Z up).
//! Godot is a client (presentation) plus isolated services; hosts convert at the boundary.
//!
//! Style: plain-data records (`records`) in a `World`, changed by free functions
//! (`lifecycle`, `possession`, `accessories`, `stat_ops`, `combat`) and the per-step
//! pipeline (`sim`). Hit detection is asked of the host's physics through `services`.
//! Character stats use `mythic_resourceful` with definitions from host-supplied JSON documents
//! (`definitions`). AI minds live in `ai`; pathfinding is upstream Recast/DetourCrowd
//! via `mythic_nav`, held in `navigation`. See
//! marloth-rogue-godot docs/technical/features/gameplay/players-characters-bodies.md.

pub mod accessories;
pub mod accessory_definitions;
pub mod ai;
pub mod combat;
pub mod definitions;
pub mod error;
pub mod events;
pub mod factions;
pub mod ids;
pub mod intent;
pub mod lifecycle;
pub mod locomotion;
pub mod math;
pub mod navigation;
pub mod possession;
pub mod records;
pub mod services;
pub mod sim;
pub mod stat_ops;

pub use error::SimError;
pub use mythic_resourceful;
pub use ids::{AccessoryId, BodyId, CharacterId, ControllerId, MissileId, PlayerId};
pub use intent::{MoveIntent, PlayerInput};
pub use locomotion::LocomotionParams;
pub use math::{Vec2, Vec3};
pub use records::{
	Body, Character, Controller, ControllerKind, Life, Player, Pose, World, SLOT_COUNT,
};
pub use events::{ActivationKind, SimEvent};
pub use services::{Hit, PhysicsQuery, PhysicsResult, QueryShape};
pub use ai::Intellect;
pub use definitions::{AiProfile, DataDocument, DefinitionError, Definitions};
pub use factions::{FactionId, Relationship};
pub use mythic_nav::{NavBuildConfig, NavError};
pub use sim::{
	BodyCommand, BodyReport, LoadDefinitionsError, NavStats, PlayerView, Sim, SlotView, Snapshot,
	SnapshotEntity, StepInput, StepSummary,
};

/// Library / protocol version string for smoke tests and FFI.
pub const VERSION: &str = "0.6.0";

#[cfg(test)]
mod tests {
	#[test]
	fn version_is_nonempty() {
		assert!(!super::VERSION.is_empty());
	}
}
