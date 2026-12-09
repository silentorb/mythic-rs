//! Hazard zones: placed areas that, while they last, keep re-applying a status accessory
//! to every living character inside that meets the placing effect's conditions (Kotlin's
//! fire ring with Marloth Unreal's aura refresh). See docs/features/hazards.md.

use crate::services::{PhysicsQuery, Purpose, QueryShape};
use crate::{along, Aim};
use mythic_accessories::{add_sourced, conditions_met};
use mythic_definitions::accessories::EffectKind;
use mythic_definitions::Definitions;
use mythic_ids::{take_id, BodyId, CharacterId, ZoneId};
use mythic_math::Vector3;
use mythic_world::error::SimError;
use mythic_world::{World, Zone};

/// A used `zone` effect waiting to be placed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoneOrder {
	pub owner: CharacterId,
	/// Accessory definition and effect index of the placing effect (a `Zone` kind).
	pub accessory: usize,
	pub effect: usize,
}

/// Place the zone `order` describes at `position`. Returns its id.
pub fn place(world: &mut World, definitions: &Definitions, order: ZoneOrder, position: Vector3) -> Result<ZoneId, SimError> {
	let effect = definitions
		.accessories
		.get(order.accessory)
		.and_then(|a| a.effects.get(order.effect))
		.ok_or(SimError::UnknownAccessoryDefinition)?;
	let EffectKind::Zone {
		radius,
		duration,
		status,
		refresh,
		..
	} = effect.kind
	else {
		return Err(SimError::UnknownAccessoryDefinition);
	};
	let id = ZoneId(take_id(&mut world.ids.next_zone));
	world.zones.push(Zone {
		id,
		owner: order.owner,
		position,
		radius,
		remaining: duration,
		status,
		refresh,
		accessory: order.accessory,
		effect: order.effect,
	});
	Ok(id)
}

/// Queue a ray along the aim for `range` m (ignoring the user's `body`); next step the zone
/// is placed where it first hits, or at the ray's end on a miss.
pub fn dispatch_aimed(
	world: &mut World,
	order: ZoneOrder,
	body: Option<BodyId>,
	range: f32,
	aim: Aim,
	queries: &mut Vec<PhysicsQuery>,
	pending: &mut Vec<(u32, Purpose)>,
) {
	let id = take_id(&mut world.ids.next_query);
	let end = along(aim.origin, aim.direction, range);
	queries.push(PhysicsQuery {
		id,
		shape: QueryShape::Ray { from: aim.origin, to: end },
		exclude: body,
	});
	pending.push((id, Purpose::PlaceZone { order, end }));
}

/// One step of zones: count down and drop the expired; then every remaining zone re-adds
/// its status for `refresh` s (credited to its owner) to every living character with a body
/// within its radius that meets the placing effect's conditions, judged from the owner.
/// Returns failures (bugs).
pub fn update(world: &mut World, definitions: &Definitions, dt: f64) -> Vec<(CharacterId, SimError)> {
	for zone in &mut world.zones {
		zone.remaining -= dt;
	}
	world.zones.retain(|z| z.remaining > 0.0);
	let mut applications: Vec<(CharacterId, Zone)> = Vec::new();
	for zone in &world.zones {
		let Some(effect) = definitions.accessories.get(zone.accessory).and_then(|a| a.effects.get(zone.effect)) else {
			continue;
		};
		let Some(owner) = world.character(zone.owner) else { continue };
		for body in world.bodies.iter().filter(|b| !b.is_corpse()) {
			let feet = Vector3::new(body.pose.x, body.pose.y, body.pose.z);
			if feet.distance(zone.position) > zone.radius {
				continue;
			}
			let Some(occupant) = world.character(body.character) else { continue };
			if occupant.life.is_alive() && conditions_met(owner, occupant, definitions, &effect.conditions) {
				applications.push((occupant.id, *zone));
			}
		}
	}
	let mut errors = Vec::new();
	let World { characters, ids, .. } = world;
	for (target, zone) in applications {
		let Some(character) = characters.iter_mut().find(|c| c.id == target) else { continue };
		let source = (zone.owner != target).then_some(zone.owner);
		if let Err(e) = add_sourced(character, definitions, &mut ids.next_accessory, zone.status, Some(zone.refresh), source) {
			errors.push((target, e));
		}
	}
	errors
}
