//! Scalar helpers for angles and stepping.

/// Wrap an angle to (-π, π].
pub fn wrap_angle(angle: f32) -> f32 {
	use std::f32::consts::{PI, TAU};
	let wrapped = (angle + PI).rem_euclid(TAU) - PI;
	if wrapped <= -PI {
		wrapped + TAU
	} else {
		wrapped
	}
}

/// Godot's `move_toward`: step `from` toward `to` by at most `delta`.
pub fn move_toward(from: f32, to: f32, delta: f32) -> f32 {
	if (to - from).abs() <= delta {
		to
	} else {
		from + (to - from).signum() * delta
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn move_toward_clamps_and_steps() {
		assert_eq!(move_toward(3.0, 0.0, 5.0), 0.0);
		assert_eq!(move_toward(-3.0, 0.0, 5.0), 0.0);
		assert_eq!(move_toward(8.0, 0.0, 5.0), 3.0);
		assert_eq!(move_toward(-8.0, 0.0, 5.0), -3.0);
	}
}
