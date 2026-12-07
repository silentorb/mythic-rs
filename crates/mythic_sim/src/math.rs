//! Minimal plain-data vector types (RH Z-up when used for world space).

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
	pub x: f32,
	pub y: f32,
}

impl Vec2 {
	pub const ZERO: Vec2 = Vec2 { x: 0.0, y: 0.0 };

	pub const fn new(x: f32, y: f32) -> Self {
		Self { x, y }
	}

	pub fn length_squared(self) -> f32 {
		self.x * self.x + self.y * self.y
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
	pub x: f32,
	pub y: f32,
	pub z: f32,
}

impl Vec3 {
	pub const ZERO: Vec3 = Vec3 {
		x: 0.0,
		y: 0.0,
		z: 0.0,
	};

	pub const fn new(x: f32, y: f32, z: f32) -> Self {
		Self { x, y, z }
	}

	pub fn to_array(self) -> [f32; 3] {
		[self.x, self.y, self.z]
	}

	pub fn from_array(p: [f32; 3]) -> Self {
		Self::new(p[0], p[1], p[2])
	}

	pub fn distance(self, other: Vec3) -> f32 {
		((self.x - other.x).powi(2) + (self.y - other.y).powi(2) + (self.z - other.z).powi(2)).sqrt()
	}

	/// Distance in the XY (ground) plane.
	pub fn horizontal_distance(self, other: Vec3) -> f32 {
		((self.x - other.x).powi(2) + (self.y - other.y).powi(2)).sqrt()
	}
}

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
