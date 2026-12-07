//! Damage application (Unreal `DamageApplication::applyDamageToCharacter`).

use super::life::kill;
use mythic_definitions::Definitions;
use mythic_world::error::SimError;
use mythic_world::events::SimEvent;
use mythic_factions::{relationship, Relationship};
use mythic_ids::CharacterId;
use mythic_world::World;
use mythic_resourceful::attribute_value;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DamageOutcome {
	/// Health lost (after armor and clamping) and whether it killed.
	Dealt { amount: f64, killed: bool },
	/// Not applied: self, ally, already dead, or nothing left after armor.
	Ignored,
}

/// Can `source` hurt `target`? Not itself and not an ally (same faction); enemies and
/// neutrals can. No source (environment) hurts anyone.
pub fn can_harm(world: &World, definitions: &Definitions, source: Option<CharacterId>, target: CharacterId) -> bool {
	let Some(source) = source else { return true };
	if source == target {
		return false;
	}
	let (Some(a), Some(b)) = (world.character(source), world.character(target)) else {
		return true;
	};
	relationship(&definitions.factions, a.faction, b.faction) != Relationship::Ally
}

/// Deal `amount` damage to `target`. Armor reduces it by `armor` percent (clamped to
/// 0..=100). Health reaching 0 kills (`life::kill`). Events: `Damaged`, then `Died`.
pub fn apply_damage(
	world: &mut World,
	definitions: &Definitions,
	target: CharacterId,
	amount: f64,
	source: Option<CharacterId>,
	events: &mut Vec<SimEvent>,
) -> Result<DamageOutcome, SimError> {
	let character = world.character(target).ok_or(SimError::UnknownCharacter)?;
	if !character.life.is_alive() || !can_harm(world, definitions, source, target) {
		return Ok(DamageOutcome::Ignored);
	}
	let armor = attribute_value(&character.stats, &definitions.stats, definitions.core.armor)?.clamp(0.0, 100.0);
	let reduced = amount * (1.0 - armor / 100.0);
	// Also rejects NaN.
	if reduced.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
		return Ok(DamageOutcome::Ignored);
	}
	let change =
		mythic_characters::stat_ops::modify_resource(world, definitions, target, definitions.core.health, -reduced)?;
	let dealt = change.previous - change.current;
	events.push(SimEvent::Damaged {
		target,
		source,
		amount: dealt,
	});
	let killed = change.previous > 0.0 && change.current <= 0.0;
	if killed {
		kill(world, target, source, events);
	}
	Ok(DamageOutcome::Dealt { amount: dealt, killed })
}

#[cfg(test)]
mod tests {
	use super::*;
	use mythic_definitions::shipped_definitions;
	use mythic_characters::lifecycle::{create_character, spawn_body};
	use mythic_world::Pose;
	use mythic_resourceful::{resource_value, stat_id};

	fn health(world: &World, defs: &Definitions, id: CharacterId) -> f64 {
		resource_value(&world.character(id).unwrap().stats, &defs.stats, defs.core.health).unwrap()
	}

	#[test]
	fn damage_reduces_health_and_kills_once() {
		let defs = shipped_definitions();
		let mut world = World::default();
		let player = create_character(&mut world, &defs, "player").unwrap();
		let monster = create_character(&mut world, &defs, "wanderer").unwrap();
		let body = spawn_body(&mut world, monster, Pose::default()).unwrap();
		let mut events = Vec::new();
		assert_eq!(
			apply_damage(&mut world, &defs, monster, 30.0, Some(player), &mut events),
			Ok(DamageOutcome::Dealt {
				amount: 30.0,
				killed: false
			})
		);
		assert_eq!(health(&world, &defs, monster), 70.0);
		assert_eq!(
			apply_damage(&mut world, &defs, monster, 500.0, Some(player), &mut events),
			Ok(DamageOutcome::Dealt {
				amount: 70.0,
				killed: true
			})
		);
		assert_eq!(health(&world, &defs, monster), 0.0);
		assert!(!world.character(monster).unwrap().life.is_alive());
		assert!(world.body(body).unwrap().is_corpse());
		// The dead take no more damage.
		assert_eq!(
			apply_damage(&mut world, &defs, monster, 5.0, Some(player), &mut events),
			Ok(DamageOutcome::Ignored)
		);
		let died: Vec<_> = events.iter().filter(|e| matches!(e, SimEvent::Died { .. })).collect();
		assert_eq!(
			died,
			vec![&SimEvent::Died {
				character: monster,
				body: Some(body),
				killer: Some(player)
			}]
		);
		assert_eq!(events.len(), 3);
	}

	#[test]
	fn armor_is_a_percent_reduction() {
		let defs = shipped_definitions();
		let mut world = World::default();
		let id = create_character(&mut world, &defs, "player").unwrap();
		let armor = stat_id(&defs.stats, "armor").unwrap();
		world.characters[0].stats.effective[armor.index()] = 25.0;
		let mut events = Vec::new();
		apply_damage(&mut world, &defs, id, 20.0, None, &mut events).unwrap();
		assert_eq!(health(&world, &defs, id), 85.0);
		world.characters[0].stats.effective[armor.index()] = 150.0;
		assert_eq!(apply_damage(&mut world, &defs, id, 20.0, None, &mut events), Ok(DamageOutcome::Ignored));
	}

	#[test]
	fn self_and_allies_are_immune() {
		let defs = shipped_definitions();
		let mut world = World::default();
		let a = create_character(&mut world, &defs, "wanderer").unwrap();
		let b = create_character(&mut world, &defs, "spitter").unwrap();
		let mut events = Vec::new();
		assert_eq!(apply_damage(&mut world, &defs, a, 10.0, Some(a), &mut events), Ok(DamageOutcome::Ignored));
		assert_eq!(apply_damage(&mut world, &defs, a, 10.0, Some(b), &mut events), Ok(DamageOutcome::Ignored));
		assert!(events.is_empty());
		assert_eq!(health(&world, &defs, a), 100.0);
	}
}
