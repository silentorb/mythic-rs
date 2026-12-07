//! Body velocity from intent: a port of Godot's stock `CharacterBody3D`
//! template, in RH Z-up. Collision stays in Godot (`move_and_slide`).
//!
//! Template (Y-up) for reference:
//! ```gdscript
//! if not is_on_floor(): velocity += get_gravity() * delta
//! if Input.is_action_just_pressed("ui_accept") and is_on_floor(): velocity.y = JUMP_VELOCITY
//! var direction := (transform.basis * Vector3(input_dir.x, 0, input_dir.y)).normalized()
//! if direction: velocity.x = direction.x * SPEED; velocity.z = direction.z * SPEED
//! else: velocity.x = move_toward(velocity.x, 0, SPEED); velocity.z = move_toward(velocity.z, 0, SPEED)
//! ```
//! See marloth-rogue-godot docs/technical/features/gameplay/locomotion.md.

use mythic_definitions::CoreStats;
use crate::intent::MoveIntent;
use mythic_math::{move_toward, Vector2, Vector3};
use mythic_world::Body;
use mythic_resourceful::{StatBlock, StatId};

/// Per-body movement parameters, read from the character's effective stats.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocomotionParams {
	/// Horizontal speed, m/s (template `SPEED`; stat `walk_speed`).
	pub walk_speed: f32,
	/// Upward velocity set on jump, m/s (template `JUMP_VELOCITY`; stat `jump_velocity`).
	pub jump_velocity: f32,
	/// Multiplier on the sideways component (stat `strafe_speed`).
	pub strafe_multiplier: f32,
	/// Multiplier on the backward component (stat `backward_speed`).
	pub backward_multiplier: f32,
}

/// Template values; equal to the shipped `player` definition.
impl Default for LocomotionParams {
	fn default() -> Self {
		Self {
			walk_speed: 5.0,
			jump_velocity: 4.5,
			strafe_multiplier: 1.0,
			backward_multiplier: 1.0,
		}
	}
}

impl LocomotionParams {
	pub fn from_stats(core: &CoreStats, stats: &StatBlock) -> Self {
		let read = |id: StatId, fallback: f32| {
			stats.effective.get(id.index()).map_or(fallback, |v| *v as f32)
		};
		let defaults = Self::default();
		Self {
			walk_speed: read(core.walk_speed, defaults.walk_speed),
			jump_velocity: read(core.jump_velocity, defaults.jump_velocity),
			strafe_multiplier: read(core.strafe_speed, defaults.strafe_multiplier),
			backward_multiplier: read(core.backward_speed, defaults.backward_multiplier),
		}
	}
}

/// Body-local move direction: `move_local` normalized (or zero), then the sideways
/// component scaled by the strafe multiplier and a backward component by the backward
/// multiplier (Unreal `addWalkMovement`). With 1.0 multipliers this is plain normalization.
pub fn local_direction(move_local: Vector2, params: &LocomotionParams) -> Vector2 {
	let length = move_local.length_squared().sqrt();
	if length <= 1e-6 {
		return Vector2::ZERO;
	}
	let mut direction = Vector2::new(move_local.x / length, move_local.y / length);
	direction.x *= params.strafe_multiplier;
	if direction.y < 0.0 {
		direction.y *= params.backward_multiplier;
	}
	direction
}

/// Rotate a body-local vector by `yaw` (counter-clockwise about +Z; yaw 0 faces +Y).
pub fn rotate_by_yaw(local: Vector2, yaw: f32) -> Vector2 {
	let (sin, cos) = yaw.sin_cos();
	// Forward = (-sin, cos), right = (cos, sin).
	Vector2::new(local.x * cos - local.y * sin, local.x * sin + local.y * cos)
}

/// Velocity to hand to `move_and_slide` this step.
pub fn next_velocity(params: &LocomotionParams, intent: &MoveIntent, body: &Body, dt: f32) -> Vector3 {
	let mut velocity = body.velocity;
	if !body.on_floor {
		velocity.x += body.gravity.x * dt;
		velocity.y += body.gravity.y * dt;
		velocity.z += body.gravity.z * dt;
	}
	if intent.jump && body.on_floor {
		velocity.z = params.jump_velocity;
	}
	let direction = rotate_by_yaw(local_direction(intent.move_local, params), body.pose.yaw);
	if direction.length_squared() > 0.0 {
		velocity.x = direction.x * params.walk_speed;
		velocity.y = direction.y * params.walk_speed;
	} else {
		velocity.x = move_toward(velocity.x, 0.0, params.walk_speed);
		velocity.y = move_toward(velocity.y, 0.0, params.walk_speed);
	}
	velocity
}

#[cfg(test)]
mod tests {
	use super::*;
	use mythic_ids::{BodyId, CharacterId};
	use mythic_world::Pose;
	use std::f32::consts::FRAC_PI_2;

	const DT: f32 = 1.0 / 60.0;
	const EPS: f32 = 1e-5;
	const GRAVITY: Vector3 = Vector3::new(0.0, 0.0, -9.8);

	fn body(on_floor: bool, velocity: Vector3, yaw: f32) -> Body {
		Body {
			id: BodyId(1),
			character: CharacterId(1),
			pose: Pose {
				yaw,
				..Pose::default()
			},
			velocity,
			on_floor,
			gravity: GRAVITY,
			corpse: None,
		}
	}

	fn walk(x: f32, y: f32) -> MoveIntent {
		MoveIntent {
			move_local: Vector2::new(x, y),
			..MoveIntent::default()
		}
	}

	fn assert_close(actual: Vector3, expected: Vector3) {
		assert!(
			(actual.x - expected.x).abs() < EPS
				&& (actual.y - expected.y).abs() < EPS
				&& (actual.z - expected.z).abs() < EPS,
			"{actual:?} != {expected:?}"
		);
	}

	#[test]
	fn forward_reaches_walk_speed_in_one_step() {
		let v = next_velocity(&LocomotionParams::default(), &walk(0.0, 1.0), &body(true, Vector3::ZERO, 0.0), DT);
		assert_close(v, Vector3::new(0.0, 5.0, 0.0));
	}

	#[test]
	fn strafe_and_back_use_full_speed() {
		let p = LocomotionParams::default();
		let b = body(true, Vector3::ZERO, 0.0);
		assert_close(next_velocity(&p, &walk(1.0, 0.0), &b, DT), Vector3::new(5.0, 0.0, 0.0));
		assert_close(next_velocity(&p, &walk(0.0, -1.0), &b, DT), Vector3::new(0.0, -5.0, 0.0));
	}

	#[test]
	fn diagonal_and_partial_input_are_normalized() {
		let p = LocomotionParams::default();
		let b = body(true, Vector3::ZERO, 0.0);
		let d = 5.0 / 2f32.sqrt();
		assert_close(next_velocity(&p, &walk(0.7, 0.7), &b, DT), Vector3::new(d, d, 0.0));
		assert_close(next_velocity(&p, &walk(0.0, 0.3), &b, DT), Vector3::new(0.0, 5.0, 0.0));
	}

	#[test]
	fn yaw_rotates_counter_clockwise_about_up() {
		// Yaw +90° turns forward (+Y) to -X, and right (+X) to +Y.
		let p = LocomotionParams::default();
		let b = body(true, Vector3::ZERO, FRAC_PI_2);
		assert_close(next_velocity(&p, &walk(0.0, 1.0), &b, DT), Vector3::new(-5.0, 0.0, 0.0));
		assert_close(next_velocity(&p, &walk(1.0, 0.0), &b, DT), Vector3::new(0.0, 5.0, 0.0));
	}

	#[test]
	fn strafe_and_backward_multipliers_scale_only_their_axis() {
		let p = LocomotionParams {
			strafe_multiplier: 0.5,
			backward_multiplier: 0.25,
			..LocomotionParams::default()
		};
		let b = body(true, Vector3::ZERO, 0.0);
		assert_close(next_velocity(&p, &walk(1.0, 0.0), &b, DT), Vector3::new(2.5, 0.0, 0.0));
		assert_close(next_velocity(&p, &walk(0.0, -1.0), &b, DT), Vector3::new(0.0, -1.25, 0.0));
		assert_close(next_velocity(&p, &walk(0.0, 1.0), &b, DT), Vector3::new(0.0, 5.0, 0.0));
	}

	#[test]
	fn shipped_characters_give_template_parity_and_slower_wanderer() {
		use mythic_definitions::shipped_definitions;
		use crate::lifecycle::create_character;
		use mythic_world::World;
		let defs = shipped_definitions();
		let params = |id: &str| {
			// Built like a real character, so starting accessories (wanderer: `plodding`) apply.
			let mut world = World::default();
			let character = create_character(&mut world, &defs, id).unwrap();
			LocomotionParams::from_stats(&defs.core, &world.character(character).unwrap().stats)
		};
		assert_eq!(params("player"), LocomotionParams::default());
		assert_eq!(params("wanderer").walk_speed, 3.0);
	}

	#[test]
	fn no_input_stops_via_move_toward() {
		let p = LocomotionParams::default();
		let fast = body(true, Vector3::new(8.0, -3.0, 0.0), 0.0);
		assert_close(next_velocity(&p, &MoveIntent::default(), &fast, DT), Vector3::new(3.0, 0.0, 0.0));
	}

	#[test]
	fn gravity_applies_only_when_airborne() {
		let p = LocomotionParams::default();
		let grounded = next_velocity(&p, &MoveIntent::default(), &body(true, Vector3::ZERO, 0.0), DT);
		assert_close(grounded, Vector3::ZERO);
		let falling = next_velocity(&p, &MoveIntent::default(), &body(false, Vector3::new(0.0, 0.0, -1.0), 0.0), DT);
		assert_close(falling, Vector3::new(0.0, 0.0, -1.0 - 9.8 * DT));
	}

	#[test]
	fn jump_only_from_floor() {
		let p = LocomotionParams::default();
		let jump = MoveIntent {
			jump: true,
			..MoveIntent::default()
		};
		let from_floor = next_velocity(&p, &jump, &body(true, Vector3::ZERO, 0.0), DT);
		assert_close(from_floor, Vector3::new(0.0, 0.0, 4.5));
		let mid_air = next_velocity(&p, &jump, &body(false, Vector3::new(0.0, 0.0, 1.0), 0.0), DT);
		assert_close(mid_air, Vector3::new(0.0, 0.0, 1.0 - 9.8 * DT));
	}
}
