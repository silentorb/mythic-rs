//! Missiles (Unreal `UProjectile`): sim-owned kinematic points that fly straight at a
//! fixed speed for at most their range. Each step a missile moves and asks physics
//! services for the first hit along the segment it swept; a hit removes it next step.

use crate::ids::{take_id, BodyId, CharacterId, MissileId};
use crate::math::Vec3;
use crate::records::World;
use crate::services::{PhysicsQuery, Purpose, QueryShape};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Missile {
	pub id: MissileId,
	pub owner: CharacterId,
	/// The owner's body at launch; its own rays ignore it.
	pub owner_body: Option<BodyId>,
	pub position: Vec3,
	/// m/s, RH Z-up.
	pub velocity: Vec3,
	pub damage: f64,
	/// Metres it may still travel; it is removed once this reaches 0.
	pub remaining_range: f32,
}

/// What to launch: from `origin` along unit `direction`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Launch {
	pub owner: CharacterId,
	pub owner_body: Option<BodyId>,
	pub origin: Vec3,
	pub direction: Vec3,
	pub speed: f32,
	pub range: f32,
	pub damage: f64,
}

pub fn launch(world: &mut World, launch: Launch) -> MissileId {
	let id = MissileId(take_id(&mut world.ids.next_missile));
	let (d, speed) = (launch.direction, launch.speed);
	world.missiles.push(Missile {
		id,
		owner: launch.owner,
		owner_body: launch.owner_body,
		position: launch.origin,
		velocity: Vec3::new(d.x * speed, d.y * speed, d.z * speed),
		damage: launch.damage,
		remaining_range: launch.range,
	});
	id
}

/// Drop missiles whose range is spent (their last segment has been resolved by now),
/// then move the rest by `velocity × dt` (capped at the remaining range) and queue a
/// ray over each swept segment.
pub fn advance(world: &mut World, dt: f32, queries: &mut Vec<PhysicsQuery>, pending: &mut Vec<(u32, Purpose)>) {
	world.missiles.retain(|m| m.remaining_range > 0.0);
	let World { missiles, ids, .. } = world;
	for missile in missiles.iter_mut() {
		let v = missile.velocity;
		let speed = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
		if speed <= 0.0 {
			missile.remaining_range = 0.0;
			continue;
		}
		let distance = (speed * dt).min(missile.remaining_range);
		let scale = distance / speed;
		let from = missile.position;
		let to = Vec3::new(from.x + v.x * scale, from.y + v.y * scale, from.z + v.z * scale);
		missile.position = to;
		missile.remaining_range -= distance;
		let id = take_id(&mut ids.next_query);
		queries.push(PhysicsQuery {
			id,
			shape: QueryShape::Ray { from, to },
			exclude: missile.owner_body,
		});
		pending.push((id, Purpose::MissileSegment(missile.id)));
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn missile_flies_its_range_then_is_dropped() {
		let mut world = World::default();
		let id = launch(
			&mut world,
			Launch {
				owner: CharacterId(1),
				owner_body: Some(BodyId(7)),
				origin: Vec3::ZERO,
				direction: Vec3::new(0.0, 1.0, 0.0),
				speed: 10.0,
				range: 15.0,
				damage: 5.0,
			},
		);
		let mut queries = Vec::new();
		let mut pending = Vec::new();
		advance(&mut world, 1.0, &mut queries, &mut pending);
		assert_eq!(world.missiles[0].position, Vec3::new(0.0, 10.0, 0.0));
		assert_eq!(
			queries[0],
			PhysicsQuery {
				id: queries[0].id,
				shape: QueryShape::Ray {
					from: Vec3::ZERO,
					to: Vec3::new(0.0, 10.0, 0.0)
				},
				exclude: Some(BodyId(7)),
			}
		);
		assert_eq!(pending[0].1, Purpose::MissileSegment(id));
		// The second step is capped at the remaining 5 m.
		advance(&mut world, 1.0, &mut queries, &mut pending);
		assert_eq!(world.missiles[0].position, Vec3::new(0.0, 15.0, 0.0));
		assert_eq!(world.missiles[0].remaining_range, 0.0);
		advance(&mut world, 1.0, &mut queries, &mut pending);
		assert!(world.missiles.is_empty());
		assert_eq!(queries.len(), 2);
	}
}
