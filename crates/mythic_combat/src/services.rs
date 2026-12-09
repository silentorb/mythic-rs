//! Physics services: spatial queries the sim asks the host's physics to answer.
//!
//! Each step the sim emits typed queries; the host answers them with results that the
//! sim applies at the start of the next step (one physics frame of latency). A query
//! with no results simply hit nothing. See docs/features/physics-services.md.

use mythic_definitions::damage_types::DamageParts;
use mythic_ids::{BodyId, CharacterId, MissileId};
use mythic_math::{Vector2, Vector3};

/// Query geometry, RH Z-up world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum QueryShape {
	/// First hit along the segment `from → to`: at most one result.
	Ray { from: Vector3, to: Vector3 },
	/// Every body overlapping the sphere: one result per body (world hits are ignored).
	Sphere { center: Vector3, radius: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicsQuery {
	pub id: u32,
	pub shape: QueryShape,
	/// A body the query ignores (the attacker's own).
	pub exclude: Option<BodyId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
	/// Level geometry or anything that is not a character body.
	World,
	Body(BodyId),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicsResult {
	pub query: u32,
	pub hit: Hit,
	/// Contact point for rays; the body position for sphere overlaps.
	pub point: Vector3,
}

/// Why the sim asked a query, so its results can be applied next step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Purpose {
	MissileSegment(MissileId),
	/// `sector`: only bodies reaching into this horizontal slash are struck (all, if `None`).
	Melee {
		attacker: CharacterId,
		damages: DamageParts,
		sector: Option<Sector>,
	},
	/// A raycast recipient effect: the first living character hit receives it.
	Raycast(crate::effects::UsedEffect),
	/// An aimed zone: placed at the first hit, or at `end` on a miss.
	PlaceZone {
		order: crate::zones::ZoneOrder,
		end: Vector3,
	},
	/// A summon's or obstacle's placement in front of its user (`summons::resolve`).
	Place(crate::summons::PlacementRay),
}

/// A horizontal (XY) wedge: from `origin` within `half_angle` (radians) of the unit
/// `heading`. Its reach is the query sphere's radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sector {
	pub origin: Vector2,
	pub heading: Vector2,
	pub half_angle: f32,
}

impl Sector {
	/// Whether a circle of `radius` at `point` overlaps the (unbounded) wedge.
	pub fn reaches(&self, point: Vector2, radius: f32) -> bool {
		if self.half_angle >= std::f32::consts::PI {
			return true;
		}
		let v = Vector2::new(point.x - self.origin.x, point.y - self.origin.y);
		let length = (v.x * v.x + v.y * v.y).sqrt();
		if length <= radius {
			return true;
		}
		let cos = (v.x * self.heading.x + v.y * self.heading.y) / length;
		if cos >= self.half_angle.cos() {
			return true;
		}
		// Outside the angle: distance to the nearer edge ray.
		let side = if self.heading.x * v.y - self.heading.y * v.x >= 0.0 { 1.0 } else { -1.0 };
		let (s, c) = (self.half_angle * side).sin_cos();
		let edge = Vector2::new(self.heading.x * c - self.heading.y * s, self.heading.x * s + self.heading.y * c);
		let t = (v.x * edge.x + v.y * edge.y).max(0.0);
		let (dx, dy) = (v.x - edge.x * t, v.y - edge.y * t);
		(dx * dx + dy * dy).sqrt() <= radius
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn sector(arc_degrees: f32) -> Sector {
		Sector {
			origin: Vector2::ZERO,
			heading: Vector2::new(0.0, 1.0),
			half_angle: arc_degrees.to_radians() / 2.0,
		}
	}

	#[test]
	fn sector_reaches_points_inside_its_angle() {
		let s = sector(120.0);
		assert!(s.reaches(Vector2::new(0.0, 1.5), 0.0));
		// 55° off the heading: inside a 120° arc.
		let a = 55f32.to_radians();
		assert!(s.reaches(Vector2::new(-a.sin() * 1.5, a.cos() * 1.5), 0.0));
		assert!(s.reaches(Vector2::new(a.sin() * 1.5, a.cos() * 1.5), 0.0));
	}

	#[test]
	fn sector_rejects_points_outside_its_angle_unless_their_radius_reaches_in() {
		let s = sector(120.0);
		// Directly to the side (90°) at 1.5 m: 30° past the edge, ~0.75 m from it.
		assert!(!s.reaches(Vector2::new(1.5, 0.0), 0.35));
		assert!(s.reaches(Vector2::new(1.5, 0.0), 0.8));
		// Behind.
		assert!(!s.reaches(Vector2::new(0.0, -1.5), 0.35));
		// Overlapping the origin always counts.
		assert!(s.reaches(Vector2::new(0.0, -0.3), 0.35));
		// A full circle reaches everything.
		assert!(sector(360.0).reaches(Vector2::new(0.0, -1.5), 0.0));
	}
}
