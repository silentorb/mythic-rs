//! The authoritative simulation's step pipeline (`Sim`) and the views hosts read
//! (snapshots, player view). Engine-agnostic; no Godot types.
//!
//! Positions and yaw use right-handed Z-up (+X right, +Y forward/north, +Z up).
//! Godot is a client (presentation) plus isolated services; hosts convert at the boundary.
//!
//! This crate composes the gameplay crates and owns only the per-step order and the
//! navigation resource (`navigation`: the navmesh and each body's crowd agent):
//! - `mythic_world`: plain-data records in a `World`, events, errors.
//! - `mythic_definitions` (over `mythic_data`, `mythic_factions`): the loaded definition set.
//! - `mythic_characters`: lifecycle, possession, stat ops, locomotion, intent, steering.
//! - `mythic_accessories`, `mythic_combat` (hit detection asked of the host through
//!   `mythic_combat::services`), `mythic_ai` (minds), `mythic_nav` (Recast/DetourCrowd).
//!
//! New systems go in their own crates, not here. See
//! marloth-rogue-godot docs/technical/features/gameplay/players-characters-bodies.md.

pub mod navigation;
pub mod sim;
#[cfg(test)]
mod step_tests;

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
