//! Missiles (Unreal `UProjectile`, CompuQuest's grenades and mortars): sim-owned kinematic
//! points that fly at their speed for at most their range, optionally arcing under
//! gravity. Each step a missile moves and asks physics services for the first hit along the
//! segment it swept; a hit is resolved next step. A missile with a **blast** detonates
//! instead of hitting one body: on a body hit, at its fuse's end, or when its range is
//! spent; on level geometry with fuse left it comes to rest there and waits.
//! See docs/features/hazards.md.

use crate::damage::{apply_damage, DamageOutcome};
use crate::services::{PhysicsQuery, Purpose, QueryShape};
use crate::TORSO_HEIGHT;
use mythic_definitions::accessories::Blast;
use mythic_definitions::damage_types::DamageParts;
use mythic_definitions::Definitions;
use mythic_ids::{take_id, BodyId, CharacterId, MissileId};
use mythic_math::Vector3;
use mythic_world::error::SimError;
use mythic_world::events::SimEvent;
use mythic_world::{Missile, World};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Launch {
	pub owner: CharacterId,
	pub owner_body: Option<BodyId>,
	pub origin: Vector3,
	/// Unit aim direction; `pitch` raises it.
	pub direction: Vector3,
	pub speed: f32,
	pub range: f32,
	pub damages: DamageParts,
	/// Radians added to the aim's elevation (clamped to straight up/down).
	pub pitch: f32,
	/// Downward acceleration, m/s².
	pub gravity: f32,
	pub fuse: Option<f32>,
	pub blast: Option<Blast>,
	/// The accessory definition firing it.
	pub accessory: Option<usize>,
}

impl Launch {
	/// A straight, single-hit missile (no pitch, gravity, fuse or blast).
	pub fn straight(
		owner: CharacterId,
		owner_body: Option<BodyId>,
		origin: Vector3,
		direction: Vector3,
		speed: f32,
		range: f32,
		damages: DamageParts,
	) -> Self {
		Self {
			owner,
			owner_body,
			origin,
			direction,
			speed,
			range,
			damages,
			pitch: 0.0,
			gravity: 0.0,
			fuse: None,
			blast: None,
			accessory: None,
		}
	}
}

/// `direction` raised by `pitch` radians of elevation (heading kept).
pub fn pitched(direction: Vector3, pitch: f32) -> Vector3 {
	if pitch == 0.0 {
		return direction;
	}
	let horizontal = (direction.x * direction.x + direction.y * direction.y).sqrt();
	if horizontal < 1e-4 {
		return direction;
	}
	let half_pi = std::f32::consts::FRAC_PI_2;
	let elevation = (direction.z.atan2(horizontal) + pitch).clamp(-half_pi, half_pi);
	let (sin, cos) = elevation.sin_cos();
	Vector3::new(direction.x / horizontal * cos, direction.y / horizontal * cos, sin)
}

pub fn launch(world: &mut World, launch: Launch) -> MissileId {
	let id = MissileId(take_id(&mut world.ids.next_missile));
	let d = pitched(launch.direction, launch.pitch);
	let speed = launch.speed;
	world.missiles.push(Missile {
		id,
		owner: launch.owner,
		owner_body: launch.owner_body,
		position: launch.origin,
		velocity: Vector3::new(d.x * speed, d.y * speed, d.z * speed),
		damages: launch.damages,
		remaining_range: launch.range,
		gravity: launch.gravity,
		fuse_remaining: launch.blast.and(launch.fuse),
		blast: launch.blast,
		resting: false,
		accessory: launch.accessory,
	});
	id
}

/// One step of flight:
/// - Missiles whose range is spent (their last segment resolved by now) are dropped, or
///   detonate if they have a blast.
/// - Fuses count down; a fuse running out detonates its missile where it is (resting or not).
/// - Flying missiles fall by `gravity × dt`, then move by `velocity × dt` (capped at the
///   remaining range) and queue a ray over the swept segment.
///
/// Returns damage failures (bugs).
pub fn advance(
	world: &mut World,
	definitions: &Definitions,
	dt: f32,
	queries: &mut Vec<PhysicsQuery>,
	pending: &mut Vec<(u32, Purpose)>,
	events: &mut Vec<SimEvent>,
) -> Vec<(CharacterId, SimError)> {
	let mut detonating: Vec<Missile> = Vec::new();
	world.missiles.retain(|m| {
		let spent = !m.resting && m.remaining_range <= 0.0;
		let fuse_out = m.fuse_remaining.is_some_and(|f| f - dt <= 0.0);
		if m.blast.is_some() && (spent || fuse_out) {
			detonating.push(*m);
			return false;
		}
		!spent
	});
	let World { missiles, ids, .. } = world;
	for missile in missiles.iter_mut() {
		if let Some(fuse) = missile.fuse_remaining.as_mut() {
			*fuse -= dt;
		}
		if missile.resting {
			continue;
		}
		missile.velocity.z -= missile.gravity * dt;
		let v = missile.velocity;
		let speed = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
		if speed <= 0.0 {
			missile.remaining_range = 0.0;
			continue;
		}
		let distance = (speed * dt).min(missile.remaining_range);
		let scale = distance / speed;
		let from = missile.position;
		let to = Vector3::new(from.x + v.x * scale, from.y + v.y * scale, from.z + v.z * scale);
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
	let mut errors = Vec::new();
	for missile in detonating {
		errors.extend(detonate(world, definitions, &missile, missile.position, events));
	}
	errors
}

/// A missile's blast at `point`: `Exploded`, then every living character whose torso is
/// within the radius takes the missile's damage scaled by `falloff^(distance / radius)`
/// through `apply_damage` with the owner as source (so never the owner or its allies), and
/// is wounded along the direction from the blast when hurt. The missile must already be
/// out of `world.missiles`. A missile without a blast does nothing. Returns failures.
pub fn detonate(
	world: &mut World,
	definitions: &Definitions,
	missile: &Missile,
	point: Vector3,
	events: &mut Vec<SimEvent>,
) -> Vec<(CharacterId, SimError)> {
	let Some(blast) = missile.blast else { return Vec::new() };
	events.push(SimEvent::Exploded {
		source: missile.owner,
		point,
		radius: blast.radius,
		accessory: missile.accessory,
	});
	let mut hits: Vec<(CharacterId, Vector3, f32)> = world
		.bodies
		.iter()
		.filter(|b| !b.is_corpse())
		.filter_map(|b| {
			let center = Vector3::new(b.pose.x, b.pose.y, b.pose.z + TORSO_HEIGHT);
			let distance = point.distance(center);
			(distance <= blast.radius).then_some((b.character, center, distance))
		})
		.collect();
	hits.sort_by_key(|(c, _, _)| *c);
	let mut errors = Vec::new();
	for (target, center, distance) in hits {
		let factor = f64::from(blast.falloff).powf(f64::from(distance / blast.radius));
		let damages = missile.damages.scaled(factor);
		match apply_damage(world, definitions, target, &damages, Some(missile.owner), events) {
			Ok(DamageOutcome::Dealt { .. }) => {
				let away = Vector3::new(center.x - point.x, center.y - point.y, center.z - point.z);
				let length = (away.x * away.x + away.y * away.y + away.z * away.z).sqrt();
				let direction = if length > 1e-4 {
					Vector3::new(away.x / length, away.y / length, away.z / length)
				} else {
					Vector3::new(0.0, 0.0, 1.0)
				};
				events.push(SimEvent::Wounded {
					target,
					point: center,
					direction,
				});
			}
			Ok(DamageOutcome::Ignored) => {}
			Err(e) => errors.push((target, e)),
		}
	}
	errors
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn missile_flies_its_range_then_is_dropped() {
		let defs = mythic_definitions::shipped_definitions();
		let mut world = World::default();
		let id = launch(
			&mut world,
			Launch::straight(
				CharacterId(1),
				Some(BodyId(7)),
				Vector3::ZERO,
				Vector3::new(0.0, 1.0, 0.0),
				10.0,
				15.0,
				DamageParts::single(None, 5.0),
			),
		);
		let mut queries = Vec::new();
		let mut pending = Vec::new();
		let mut events = Vec::new();
		advance(&mut world, &defs, 1.0, &mut queries, &mut pending, &mut events);
		assert_eq!(world.missiles[0].position, Vector3::new(0.0, 10.0, 0.0));
		assert_eq!(world.missiles[0].damages, DamageParts::single(None, 5.0));
		assert_eq!(
			queries[0],
			PhysicsQuery {
				id: queries[0].id,
				shape: QueryShape::Ray {
					from: Vector3::ZERO,
					to: Vector3::new(0.0, 10.0, 0.0)
				},
				exclude: Some(BodyId(7)),
			}
		);
		assert_eq!(pending[0].1, Purpose::MissileSegment(id));
		// The second step is capped at the remaining 5 m.
		advance(&mut world, &defs, 1.0, &mut queries, &mut pending, &mut events);
		assert_eq!(world.missiles[0].position, Vector3::new(0.0, 15.0, 0.0));
		assert_eq!(world.missiles[0].remaining_range, 0.0);
		advance(&mut world, &defs, 1.0, &mut queries, &mut pending, &mut events);
		assert!(world.missiles.is_empty());
		assert_eq!(queries.len(), 2);
		assert!(events.is_empty(), "no blast: no explosion");
	}

	#[test]
	fn pitch_raises_the_aim_and_gravity_bends_the_flight() {
		let up_36 = pitched(Vector3::new(0.0, 1.0, 0.0), 36f32.to_radians());
		assert!((up_36.z - 36f32.to_radians().sin()).abs() < 1e-5 && (up_36.y - 36f32.to_radians().cos()).abs() < 1e-5);
		assert_eq!(pitched(Vector3::new(0.0, 0.0, 1.0), 0.5), Vector3::new(0.0, 0.0, 1.0), "straight up stays up");
		let defs = mythic_definitions::shipped_definitions();
		let mut world = World::default();
		launch(
			&mut world,
			Launch {
				gravity: 10.0,
				..Launch::straight(
					CharacterId(1),
					None,
					Vector3::ZERO,
					Vector3::new(0.0, 1.0, 0.0),
					10.0,
					100.0,
					DamageParts::single(None, 5.0),
				)
			},
		);
		let (mut queries, mut pending, mut events) = (Vec::new(), Vec::new(), Vec::new());
		advance(&mut world, &defs, 0.5, &mut queries, &mut pending, &mut events);
		// Falls 10 × 0.5 = 5 m/s first, then moves 0.5 s.
		assert_eq!(world.missiles[0].velocity, Vector3::new(0.0, 10.0, -5.0));
		assert!(world.missiles[0].position.z < 0.0);
	}
}
