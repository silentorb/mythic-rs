//! Summons and obstacles (Kotlin `summon` with `spawnsCharacter` / `spawnsScene`, Unreal
//! `USummonEffect` / `UCompanionEffect`): `summon` effects create an AI character serving
//! the user as its master for a lifetime; `obstacle` effects stand a timed box in the world
//! that the host mirrors as a collider. Both are placed in front of the user (Unreal
//! `inFront`). See docs/features/summons.md.

use crate::services::{PhysicsQuery, Purpose, QueryShape};
use crate::{along, look_direction, BODY_RADIUS, TORSO_HEIGHT};
use mythic_characters::lifecycle::{create_ai_controller, create_character, remove_character, spawn_body};
use mythic_characters::possession::possess;
use mythic_definitions::accessories::EffectKind;
use mythic_definitions::Definitions;
use mythic_ids::{take_id, BodyId, CharacterId, ObstacleId};
use mythic_math::Vector3;
use mythic_world::error::SimError;
use mythic_world::events::SimEvent;
use mythic_world::{Obstacle, Pose, World};

/// A used `summon` or `obstacle` effect waiting to be placed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SummonOrder {
	pub owner: CharacterId,
	/// Accessory definition and effect index of the placing effect.
	pub accessory: usize,
	pub effect: usize,
	/// The kind as it applied at use (its duration skill-scaled).
	pub kind: EffectKind,
}

/// A placement ray in flight: along the user's facing from torso height, `range` m plus the
/// placed thing's `clearance` (so it never overlaps what the ray hits).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacementRay {
	pub order: SummonOrder,
	pub from: Vector3,
	/// Unit, horizontal.
	pub direction: Vector3,
	pub range: f32,
	pub clearance: f32,
	/// The facing the placed thing takes (the user's yaw).
	pub yaw: f32,
}

/// Where a summon or obstacle goes, before it is snapped to the ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
	pub order: SummonOrder,
	/// Feet height of the user, `range` m ahead (or short of what the ray hit).
	pub point: Vector3,
	pub yaw: f32,
}

/// How far a placed thing must stay from what the ray hits, m: a body's radius, or half
/// an obstacle's depth.
fn clearance(kind: EffectKind) -> f32 {
	match kind {
		EffectKind::Obstacle { size, .. } => size[2] / 2.0,
		_ => BODY_RADIUS,
	}
}

/// Queue the placement ray for a used `summon` / `obstacle` effect from a body at `pose`
/// (ignoring the user's `body`); next step `resolve` turns its result into a `Placement`.
/// Other kinds are ignored.
pub fn dispatch(
	world: &mut World,
	order: SummonOrder,
	body: Option<BodyId>,
	pose: &Pose,
	queries: &mut Vec<PhysicsQuery>,
	pending: &mut Vec<(u32, Purpose)>,
) {
	let range = match order.kind {
		EffectKind::Summon { range, .. } | EffectKind::Obstacle { range, .. } => range,
		_ => return,
	};
	let ray = PlacementRay {
		order,
		from: Vector3::new(pose.x, pose.y, pose.z + TORSO_HEIGHT),
		direction: look_direction(pose.yaw, 0.0),
		range,
		clearance: clearance(order.kind),
		yaw: pose.yaw,
	};
	let id = take_id(&mut world.ids.next_query);
	queries.push(PhysicsQuery {
		id,
		shape: QueryShape::Ray {
			from: ray.from,
			to: along(ray.from, ray.direction, range + ray.clearance),
		},
		exclude: body,
	});
	pending.push((id, Purpose::Place(ray)));
}

/// The placement a ray's first hit (`None`: a miss) gives: `range` m ahead, pulled back to
/// keep `clearance` from the hit, at the user's feet height.
pub fn resolve(ray: &PlacementRay, hit: Option<Vector3>) -> Placement {
	let distance = match hit {
		Some(point) => {
			let reached = (point.x - ray.from.x) * ray.direction.x + (point.y - ray.from.y) * ray.direction.y;
			(reached - ray.clearance).clamp(0.0, ray.range)
		}
		None => ray.range,
	};
	let at = along(ray.from, ray.direction, distance);
	Placement {
		order: ray.order,
		point: Vector3::new(at.x, at.y, at.z - TORSO_HEIGHT),
		yaw: ray.yaw,
	}
}

/// Carry out `placement` at `ground` (its point snapped to the ground): summon the character
/// (`BodySpawned`) or stand the obstacle. Nothing is placed for an owner that is gone or dead,
/// or for a duration skill-scaled to nothing.
pub fn place(
	world: &mut World,
	definitions: &Definitions,
	placement: &Placement,
	ground: Vector3,
	events: &mut Vec<SimEvent>,
) -> Result<(), SimError> {
	let order = placement.order;
	let Some(owner) = world.character(order.owner).filter(|c| c.life.is_alive()) else {
		return Ok(());
	};
	if matches!(order.kind, EffectKind::Summon { duration, .. } | EffectKind::Obstacle { duration, .. } if duration <= 0.0) {
		return Ok(());
	}
	match order.kind {
		EffectKind::Summon { character, duration, .. } => {
			let faction = owner.faction;
			let definition = definitions
				.characters
				.get(character)
				.ok_or(SimError::UnknownCharacterDefinition)?
				.id
				.clone();
			let summoned = create_character(world, definitions, &definition)?;
			let record = world.character_mut(summoned).ok_or(SimError::UnknownCharacter)?;
			record.master = Some(order.owner);
			record.faction = faction;
			record.lifetime = Some(duration);
			let pose = Pose {
				x: ground.x,
				y: ground.y,
				z: ground.z,
				yaw: placement.yaw,
				pitch: 0.0,
			};
			let body = spawn_body(world, summoned, pose)?;
			let controller = create_ai_controller(world);
			possess(world, controller, body)?;
			events.push(SimEvent::BodySpawned {
				body,
				character: summoned,
				pose,
			});
		}
		EffectKind::Obstacle { size, duration, .. } => {
			let id = ObstacleId(take_id(&mut world.ids.next_obstacle));
			world.obstacles.push(Obstacle {
				id,
				owner: order.owner,
				accessory: order.accessory,
				effect: order.effect,
				position: ground,
				yaw: placement.yaw,
				size,
				remaining: duration,
			});
		}
		_ => return Err(SimError::UnknownAccessoryDefinition),
	}
	Ok(())
}

/// One step: count down living summons' lifetimes and dismiss the expired (their bodies go,
/// `BodyRemoved`, with their characters and controllers); count down obstacles and drop the
/// expired. Returns failures (bugs).
pub fn update(world: &mut World, dt: f64, events: &mut Vec<SimEvent>) -> Vec<(CharacterId, SimError)> {
	let mut expired = Vec::new();
	for character in world.characters.iter_mut().filter(|c| c.life.is_alive()) {
		if let Some(remaining) = character.lifetime.as_mut() {
			*remaining -= dt;
			if *remaining <= 0.0 {
				expired.push(character.id);
			}
		}
	}
	let mut errors = Vec::new();
	for character in expired {
		match remove_character(world, character) {
			Ok(bodies) => events.extend(bodies.into_iter().map(|body| SimEvent::BodyRemoved { body })),
			Err(e) => errors.push((character, e)),
		}
	}
	for obstacle in &mut world.obstacles {
		obstacle.remaining -= dt;
	}
	world.obstacles.retain(|o| o.remaining > 0.0);
	errors
}

#[cfg(test)]
mod tests {
	use super::*;

	fn ray(range: f32, clearance: f32) -> PlacementRay {
		PlacementRay {
			order: SummonOrder {
				owner: CharacterId(1),
				accessory: 0,
				effect: 0,
				kind: EffectKind::Hidden,
			},
			from: Vector3::new(0.0, 0.0, 1.0 + TORSO_HEIGHT),
			direction: Vector3::new(0.0, 1.0, 0.0),
			range,
			clearance,
			yaw: 0.0,
		}
	}

	#[test]
	fn a_miss_places_at_range_at_feet_height() {
		let placed = resolve(&ray(1.6, 0.35), None);
		assert!((placed.point.y - 1.6).abs() < 1e-5);
		assert!((placed.point.z - 1.0).abs() < 1e-5);
	}

	#[test]
	fn a_hit_pulls_back_by_the_clearance_and_never_behind_the_user() {
		let placed = resolve(&ray(1.6, 0.35), Some(Vector3::new(0.0, 1.2, 1.9)));
		assert!((placed.point.y - 0.85).abs() < 1e-5);
		let placed = resolve(&ray(1.6, 0.35), Some(Vector3::new(0.0, 0.2, 1.9)));
		assert!(placed.point.y.abs() < 1e-5);
	}
}
