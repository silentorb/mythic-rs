//! What a controller wants its body to do this step.

use mythic_ids::PlayerId;
use mythic_math::Vector2;
use mythic_world::ControllerKind;

/// Controller output for one step. Body-local, RH: `move_local.x` is right,
/// `move_local.y` is forward; length ≤ 1. Look deltas are radians
/// (yaw counter-clockwise, pitch positive up).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MoveIntent {
	pub move_local: Vector2,
	pub jump: bool,
	pub look_yaw_delta: f32,
	pub look_pitch_delta: f32,
}

/// One human player's sampled input for a step. Mouse look is applied on the
/// client immediately and arrives via body reports, so it is not carried here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerInput {
	pub player: PlayerId,
	pub move_local: Vector2,
	/// Jump was pressed this step (edge, not held).
	pub jump: bool,
	/// Primary action pressed or held this step; activates `primary` accessory effects
	/// (held, it reactivates the step its cooldown ends).
	pub use_primary: bool,
	/// Secondary action pressed or held this step; activates `secondary` accessory effects.
	pub use_secondary: bool,
	/// Quick slot (0-based) selected this step (edge), if any.
	pub select_slot: Option<usize>,
}

/// Resolve a controller's intent. Pure. AI intents come from steering
/// (`ai::steering::steer`), computed by the sim from the body's crowd agent;
/// `None` (no navmesh or no agent yet) idles.
pub fn resolve(kind: &ControllerKind, inputs: &[PlayerInput], ai_intent: Option<MoveIntent>) -> MoveIntent {
	match kind {
		ControllerKind::Player(player) => inputs
			.iter()
			.find(|input| input.player == *player)
			.map(|input| MoveIntent {
				move_local: input.move_local,
				jump: input.jump,
				..MoveIntent::default()
			})
			.unwrap_or_default(),
		ControllerKind::Ai(_) => ai_intent.unwrap_or_default(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use mythic_ai::Intellect;

	#[test]
	fn player_controller_passes_its_players_input() {
		let inputs = [
			PlayerInput {
				player: PlayerId(2),
				move_local: Vector2::new(1.0, 0.0),
				jump: false,
				use_primary: false,
				use_secondary: false,
				select_slot: None,
			},
			PlayerInput {
				player: PlayerId(1),
				move_local: Vector2::new(0.0, 1.0),
				jump: true,
				use_primary: false,
				use_secondary: false,
				select_slot: None,
			},
		];
		let intent = resolve(&ControllerKind::Player(PlayerId(1)), &inputs, None);
		assert_eq!(intent.move_local, Vector2::new(0.0, 1.0));
		assert!(intent.jump);
		assert_eq!(intent.look_yaw_delta, 0.0);
	}

	#[test]
	fn player_without_input_idles() {
		let intent = resolve(&ControllerKind::Player(PlayerId(1)), &[], None);
		assert_eq!(intent, MoveIntent::default());
	}

	#[test]
	fn ai_controller_uses_its_steering_intent_or_idles() {
		let kind = ControllerKind::Ai(Intellect::default());
		let steering = MoveIntent {
			move_local: Vector2::new(0.0, 1.0),
			look_yaw_delta: 0.25,
			..MoveIntent::default()
		};
		assert_eq!(resolve(&kind, &[], Some(steering)), steering);
		assert_eq!(resolve(&kind, &[], None), MoveIntent::default());
	}
}
