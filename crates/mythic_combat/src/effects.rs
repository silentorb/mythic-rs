//! Recipient effects: applying a used `modify_resource` / `add_accessory` effect to a
//! character other than its holder: the first character along a raycast, the user's chosen
//! target, or everyone in an area, each filtered by the effect's conditions. A port of
//! Marloth Unreal's `applyRaycastEffect` / `applyAreaEffect` with CompuQuest's range-limited
//! raycast. See docs/features/accessories.md ("Recipients and conditions").

use super::{along, Aim};
use crate::services::{PhysicsQuery, Purpose, QueryShape};
use mythic_accessories::{apply_effect_kind, conditions_met};
use mythic_definitions::accessories::EffectKind;
use mythic_definitions::Definitions;
use mythic_ids::{take_id, BodyId, CharacterId};
use mythic_world::error::SimError;
use mythic_world::events::SimEvent;
use mythic_world::World;

/// Which used effect is being applied (to look up its conditions), and its already
/// skill-scaled kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsedEffect {
	pub source: CharacterId,
	/// Accessory definition index and effect index.
	pub accessory: usize,
	pub effect: usize,
	pub kind: EffectKind,
}

/// Apply `used` to `target` if the target is alive and meets the effect's conditions;
/// pushes `Affected`. Returns whether it applied.
pub fn apply_to(
	world: &mut World,
	definitions: &Definitions,
	used: UsedEffect,
	target: CharacterId,
	events: &mut Vec<SimEvent>,
) -> Result<bool, SimError> {
	let effect = definitions
		.accessories
		.get(used.accessory)
		.and_then(|a| a.effects.get(used.effect))
		.ok_or(SimError::UnknownAccessoryDefinition)?;
	let source = world.character(used.source).ok_or(SimError::UnknownCharacter)?;
	let recipient = world.character(target).ok_or(SimError::UnknownCharacter)?;
	if !recipient.life.is_alive() || !conditions_met(source, recipient, definitions, &effect.conditions) {
		return Ok(false);
	}
	let World { characters, ids, .. } = world;
	let recipient = characters.iter_mut().find(|c| c.id == target).ok_or(SimError::UnknownCharacter)?;
	apply_effect_kind(recipient, definitions, &mut ids.next_accessory, used.kind, Some(used.source))?;
	events.push(SimEvent::Affected {
		source: used.source,
		target,
		accessory: used.accessory,
	});
	Ok(true)
}

/// Queue a ray from the aim along `range` m (ignoring the user's `body`); the first
/// living character hit receives `used` next step (`attacks::resolve`).
pub fn dispatch_raycast(
	world: &mut World,
	used: UsedEffect,
	body: Option<BodyId>,
	range: f32,
	aim: Aim,
	queries: &mut Vec<PhysicsQuery>,
	pending: &mut Vec<(u32, Purpose)>,
) {
	let id = take_id(&mut world.ids.next_query);
	queries.push(PhysicsQuery {
		id,
		shape: QueryShape::Ray {
			from: aim.origin,
			to: along(aim.origin, aim.direction, range),
		},
		exclude: body,
	});
	pending.push((id, Purpose::Raycast(used)));
}

/// Horizontal-and-vertical distance between two characters' bodies; `None` when either
/// has no body.
fn body_distance(world: &World, a: CharacterId, b: CharacterId) -> Option<f32> {
	let pose = |c: CharacterId| world.character(c).and_then(|c| c.body).and_then(|b| world.body(b)).map(|b| b.pose);
	let (pa, pb) = (pose(a)?, pose(b)?);
	Some(((pa.x - pb.x).powi(2) + (pa.y - pb.y).powi(2) + (pa.z - pb.z).powi(2)).sqrt())
}

/// A raycast effect with a chosen target (AI): applied now if the target's body is within
/// `range` of the user's. Returns whether it applied.
pub fn apply_to_target(
	world: &mut World,
	definitions: &Definitions,
	used: UsedEffect,
	target: CharacterId,
	range: f32,
	events: &mut Vec<SimEvent>,
) -> Result<bool, SimError> {
	match body_distance(world, used.source, target) {
		Some(distance) if distance <= range => apply_to(world, definitions, used, target, events),
		_ => Ok(false),
	}
}

/// An area effect: every living character with a body within `range` of the user's body
/// (the user included), in id order, that meets the conditions. Returns how many it hit.
pub fn apply_area(
	world: &mut World,
	definitions: &Definitions,
	used: UsedEffect,
	range: f32,
	events: &mut Vec<SimEvent>,
) -> Result<usize, SimError> {
	let mut targets: Vec<CharacterId> = world
		.characters
		.iter()
		.filter(|c| c.body.is_some())
		.map(|c| c.id)
		.filter(|&c| body_distance(world, used.source, c).is_some_and(|d| d <= range))
		.collect();
	targets.sort();
	let mut hit = 0;
	for target in targets {
		if apply_to(world, definitions, used, target, events)? {
			hit += 1;
		}
	}
	Ok(hit)
}
