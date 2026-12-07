//! Every step, cheap: turn the crowd agent's steering velocity into the same
//! `MoveIntent` a player produces, so AI and players share one locomotion path.

use crate::intent::MoveIntent;
use crate::locomotion::rotate_by_yaw;
use mythic_math::{wrap_angle, Vector2, Vector3};
use mythic_world::Pose;

/// Crowd velocities below this fraction of walk speed count as standing still.
/// Locomotion normalizes `move_local`, so a tiny arrival velocity would otherwise
/// become full speed.
pub const STEER_DEADZONE: f32 = 0.15;

/// Yaw (counter-clockwise about +Z, 0 faces +Y) of a ground-plane direction.
pub fn yaw_of(dx: f32, dy: f32) -> f32 {
	(-dx).atan2(dy)
}

/// `velocity` is the crowd agent's world velocity; `face_target` (from actuation)
/// overrides turning toward the movement direction.
pub fn steer(
	pose: &Pose,
	velocity: Vector3,
	face_target: Option<Vector3>,
	walk_speed: f32,
	turn_rate: f32,
	dt: f32,
) -> MoveIntent {
	let speed = (velocity.x * velocity.x + velocity.y * velocity.y).sqrt();
	let moving = speed > walk_speed.max(0.1) * STEER_DEADZONE;
	let face_yaw = face_target.and_then(|t| {
		let (dx, dy) = (t.x - pose.x, t.y - pose.y);
		(dx * dx + dy * dy > 1e-4).then(|| yaw_of(dx, dy))
	});
	let desired_yaw = face_yaw.or_else(|| moving.then(|| yaw_of(velocity.x, velocity.y)));
	let max_turn = turn_rate * dt;
	let look_yaw_delta = desired_yaw.map_or(0.0, |yaw| wrap_angle(yaw - pose.yaw).clamp(-max_turn, max_turn));
	let move_local = if moving {
		let local = rotate_by_yaw(Vector2::new(velocity.x / speed, velocity.y / speed), -pose.yaw);
		Vector2::new(local.x, local.y)
	} else {
		Vector2::ZERO
	};
	MoveIntent {
		move_local,
		jump: false,
		look_yaw_delta,
		look_pitch_delta: 0.0,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::f32::consts::FRAC_PI_2;

	fn close(a: f32, b: f32) -> bool {
		(a - b).abs() < 1e-5
	}

	#[test]
	fn yaw_convention_matches_locomotion() {
		assert!(close(yaw_of(0.0, 1.0), 0.0));
		assert!(close(yaw_of(-1.0, 0.0), FRAC_PI_2));
		assert!(close(yaw_of(1.0, 0.0), -FRAC_PI_2));
		// rotate_by_yaw(forward, yaw) points along yaw_of.
		let yaw = 0.7;
		let f = rotate_by_yaw(Vector2::new(0.0, 1.0), yaw);
		assert!(close(yaw_of(f.x, f.y), yaw));
	}

	#[test]
	fn world_velocity_maps_to_body_local_and_turns_toward_it() {
		// Facing +Y, moving +X: that is to the body's right.
		let pose = Pose::default();
		let intent = steer(&pose, Vector3::new(3.0, 0.0, 0.0), None, 3.0, 1.0, 0.1);
		assert!(close(intent.move_local.x, 1.0) && close(intent.move_local.y, 0.0), "{intent:?}");
		// Turning right is clockwise: negative yaw, clamped to turn_rate * dt.
		assert!(close(intent.look_yaw_delta, -0.1));

		// Facing +X (yaw -π/2), moving +X: straight ahead, no turn needed.
		let pose = Pose {
			yaw: -FRAC_PI_2,
			..Pose::default()
		};
		let intent = steer(&pose, Vector3::new(3.0, 0.0, 0.0), None, 3.0, 10.0, 0.1);
		assert!(close(intent.move_local.x, 0.0) && close(intent.move_local.y, 1.0), "{intent:?}");
		assert!(close(intent.look_yaw_delta, 0.0));
	}

	#[test]
	fn slow_velocity_stands_still_and_face_target_wins() {
		let pose = Pose::default();
		let intent = steer(&pose, Vector3::new(0.1, 0.0, 0.0), None, 3.0, 10.0, 0.1);
		assert_eq!(intent.move_local, Vector2::ZERO);
		assert_eq!(intent.look_yaw_delta, 0.0);
		// Backing away along -Y while facing a target at -X: turn left (positive).
		let intent = steer(&pose, Vector3::new(0.0, -3.0, 0.0), Some(Vector3::new(-5.0, 0.0, 0.0)), 3.0, 100.0, 0.1);
		assert!(close(intent.look_yaw_delta, FRAC_PI_2));
		assert!(close(intent.move_local.y, -1.0));
	}
}
