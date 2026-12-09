//! Combat: attacks (melee, missiles), damage, death, corpses and respawn.
//!
//! Attacks are accessory effects (`melee`, `missile`); using one goes through the same
//! `accessories::use_accessory` path for players and AI, then `attacks::dispatch`
//! turns it into world state (a missile) or a physics query (a melee sweep). Hits come
//! back from physics services the next step (`attacks::resolve`).
//! See docs/features/combat.md.

pub mod attacks;
pub mod damage;
pub mod effects;
pub mod life;
pub mod missiles;
pub mod services;
pub mod summons;
pub mod zones;


use mythic_math::Vector3;
use mythic_world::Pose;

/// Eye height above a body's pose (feet), m. Matches the body scene's `Head` node.
pub const EYE_HEIGHT: f32 = 1.6;
/// Body capsule radius, m. Matches the body scene's collision shape.
pub const BODY_RADIUS: f32 = 0.35;
/// Height above the feet that AI aims at, m (the capsule's middle).
pub const TORSO_HEIGHT: f32 = 0.9;

/// Where an attack starts and which way it goes (unit `direction`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aim {
	pub origin: Vector3,
	pub direction: Vector3,
}

/// The eye position of a body at `pose`.
pub fn eye(pose: &Pose) -> Vector3 {
	Vector3::new(pose.x, pose.y, pose.z + EYE_HEIGHT)
}

/// Look direction from yaw (CCW about +Z, 0 = +Y) and pitch (positive up).
pub fn look_direction(yaw: f32, pitch: f32) -> Vector3 {
	let (sy, cy) = yaw.sin_cos();
	let (sp, cp) = pitch.sin_cos();
	Vector3::new(-sy * cp, cy * cp, sp)
}

/// Aim along a body's look.
pub fn look_aim(pose: &Pose) -> Aim {
	Aim {
		origin: eye(pose),
		direction: look_direction(pose.yaw, pose.pitch),
	}
}

/// Aim from a body's eye at `target`; `None` when they coincide.
pub fn aim_at(pose: &Pose, target: Vector3) -> Option<Aim> {
	let origin = eye(pose);
	let d = Vector3::new(target.x - origin.x, target.y - origin.y, target.z - origin.z);
	let length = (d.x * d.x + d.y * d.y + d.z * d.z).sqrt();
	(length > 1e-4).then(|| Aim {
		origin,
		direction: Vector3::new(d.x / length, d.y / length, d.z / length),
	})
}

pub fn along(origin: Vector3, direction: Vector3, distance: f32) -> Vector3 {
	Vector3::new(
		origin.x + direction.x * distance,
		origin.y + direction.y * distance,
		origin.z + direction.z * distance,
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn look_direction_matches_locomotion_forward() {
		let d = look_direction(0.0, 0.0);
		assert!((d.y - 1.0).abs() < 1e-6 && d.x.abs() < 1e-6 && d.z.abs() < 1e-6);
		// Yaw +90° (CCW) faces -X, like locomotion's forward (-sin, cos).
		let d = look_direction(std::f32::consts::FRAC_PI_2, 0.0);
		assert!((d.x + 1.0).abs() < 1e-6, "{d:?}");
		let d = look_direction(0.0, std::f32::consts::FRAC_PI_2);
		assert!((d.z - 1.0).abs() < 1e-6, "{d:?}");
	}

	#[test]
	fn aim_at_points_from_the_eye() {
		let aim = aim_at(&Pose::default(), Vector3::new(0.0, 10.0, EYE_HEIGHT)).unwrap();
		assert_eq!(aim.origin, Vector3::new(0.0, 0.0, EYE_HEIGHT));
		assert_eq!(aim.direction, Vector3::new(0.0, 1.0, 0.0));
		assert!(aim_at(&Pose::default(), Vector3::new(0.0, 0.0, EYE_HEIGHT)).is_none());
	}
}
