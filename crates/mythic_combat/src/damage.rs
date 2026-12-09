//! Damage application (Unreal `DamageApplication::applyDamageToCharacter`), with
//! data-defined damage types: each typed part is reduced by the attributes its type names
//! in `resisted_by` (docs/features/damage-types.md).

use super::life::kill;
use mythic_definitions::damage_types::{DamagePart, DamageParts};
use mythic_definitions::Definitions;
use mythic_world::error::SimError;
use mythic_world::events::SimEvent;
use mythic_definitions::accessories::Relation;
use mythic_ids::CharacterId;
use mythic_world::World;
use mythic_resourceful::{attribute_value, StatBlock};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DamageOutcome {
	/// Health lost (after resistances and clamping) and whether it killed.
	Dealt { amount: f64, killed: bool },
	/// Not applied: self, ally, already dead, or nothing left after resistances.
	Ignored,
}

/// Can `source` hurt `target`? Not itself and not an ally (same or allied faction, or
/// master-linked: `mythic_accessories::relation`); enemies and neutrals can. No source
/// (environment) hurts anyone.
pub fn can_harm(world: &World, definitions: &Definitions, source: Option<CharacterId>, target: CharacterId) -> bool {
	let Some(source) = source else { return true };
	if source == target {
		return false;
	}
	let (Some(a), Some(b)) = (world.character(source), world.character(target)) else {
		return true;
	};
	mythic_accessories::relation(a, b, definitions) != Relation::Ally
}

/// Deal periodic damage that came due (`mythic_accessories::update_all_due`), each through
/// `apply_damage` credited to the status's source; no wound. Returns failures (bugs).
pub fn apply_due(
	world: &mut World,
	definitions: &Definitions,
	due: &[mythic_accessories::DueDamage],
	events: &mut Vec<SimEvent>,
) -> Vec<(CharacterId, SimError)> {
	due.iter()
		.filter_map(|d| {
			apply_damage(world, definitions, d.character, &d.damages, d.source, events)
				.err()
				.map(|e| (d.character, e))
		})
		.collect()
}

/// What one part deals to a character with `stats` before clamping: its amount times
/// `Π (1 − min(r, 100) / 100)` over its type's resisting attributes (a negative `r` is a
/// vulnerability; 100 or more is immunity). Untyped parts are not resisted. Never negative.
pub fn resisted_amount(stats: &StatBlock, definitions: &Definitions, part: &DamagePart) -> Result<f64, SimError> {
	let mut amount = part.amount;
	if let Some(damage_type) = part.damage_type {
		let definition = definitions.damage_types.get(damage_type.index()).ok_or(SimError::UnknownDamageType)?;
		for &stat in &definition.resisted_by {
			let resistance = attribute_value(stats, &definitions.stats, stat)?.min(100.0);
			amount *= 1.0 - resistance / 100.0;
		}
	}
	Ok(amount.max(0.0))
}

/// Deal the typed `damages` to `target`. Each part is reduced by its type's resistances;
/// the parts are summed and health changes once, so a blow kills at most once. Events:
/// one `Damaged` per part that removed health (sharing a clamped total in proportion), then
/// `Died` when health reached 0 (`life::kill`).
pub fn apply_damage(
	world: &mut World,
	definitions: &Definitions,
	target: CharacterId,
	damages: &DamageParts,
	source: Option<CharacterId>,
	events: &mut Vec<SimEvent>,
) -> Result<DamageOutcome, SimError> {
	let character = world.character(target).ok_or(SimError::UnknownCharacter)?;
	if !character.life.is_alive() || !can_harm(world, definitions, source, target) {
		return Ok(DamageOutcome::Ignored);
	}
	let mut reduced = [0.0; mythic_definitions::damage_types::MAX_DAMAGE_PARTS];
	for (slot, part) in reduced.iter_mut().zip(damages.iter()) {
		*slot = resisted_amount(&character.stats, definitions, part)?;
	}
	let total: f64 = reduced.iter().sum();
	// Also rejects NaN.
	if total.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
		return Ok(DamageOutcome::Ignored);
	}
	let change =
		mythic_characters::stat_ops::modify_resource(world, definitions, target, definitions.core.health, -total)?;
	let dealt = change.previous - change.current;
	let share = dealt / total;
	for (part, amount) in damages.iter().zip(reduced) {
		if amount > 0.0 {
			events.push(SimEvent::Damaged {
				target,
				source,
				damage_type: part.damage_type,
				amount: amount * share,
			});
		}
	}
	let killed = change.previous > 0.0 && change.current <= 0.0;
	if killed {
		kill(world, target, source, events);
	}
	Ok(DamageOutcome::Dealt { amount: dealt, killed })
}

#[cfg(test)]
mod tests {
	use super::*;
	use mythic_characters::lifecycle::{create_character, spawn_body};
	use mythic_data::DataDocument;
	use mythic_definitions::damage_types::{damage_type_id, DamageTypeId, DAMAGE_TYPES_DOCUMENT};
	use mythic_definitions::{load_definitions, shipped_definitions, shipped_documents, STATS_DOCUMENT};
	use mythic_world::Pose;
	use mythic_resourceful::{resource_value, stat_id};

	fn health(world: &World, defs: &Definitions, id: CharacterId) -> f64 {
		resource_value(&world.character(id).unwrap().stats, &defs.stats, defs.core.health).unwrap()
	}

	fn untyped(amount: f64) -> DamageParts {
		DamageParts::single(None, amount)
	}

	fn typed(defs: &Definitions, parts: &[(&str, f64)]) -> DamageParts {
		let list: Vec<DamagePart> = parts
			.iter()
			.map(|&(id, amount)| DamagePart {
				damage_type: Some(damage_type_id(&defs.damage_types, id).unwrap()),
				amount,
			})
			.collect();
		DamageParts::from_slice(&list).unwrap()
	}

	fn type_id(defs: &Definitions, id: &str) -> Option<DamageTypeId> {
		damage_type_id(&defs.damage_types, id)
	}

	/// The Marloth fixture plus a `fire_resistance` and a `ward` attribute and two more
	/// types: fire (resisted by fire_resistance and ward) and holy (unresisted).
	fn elemental_definitions() -> Definitions {
		let mut documents = shipped_documents();
		let stats = std::str::from_utf8(documents[0].bytes).unwrap().replacen(
			"\"stats\": [",
			r#""stats": [
				{ "key": "fire_resistance", "kind": "attribute" },
				{ "key": "ward", "kind": "attribute" },"#,
			1,
		);
		let damage_types = r#"{"damage_types": [
			{"id": "physical", "resisted_by": ["armor"]},
			{"id": "fire", "resisted_by": ["fire_resistance", "ward"]},
			{"id": "holy"}
		]}"#;
		assert_eq!(documents[0].name, STATS_DOCUMENT);
		assert_eq!(documents[1].name, DAMAGE_TYPES_DOCUMENT);
		documents[0] = DataDocument {
			name: STATS_DOCUMENT,
			bytes: Box::leak(stats.into_bytes().into_boxed_slice()),
		};
		documents[1] = DataDocument {
			name: DAMAGE_TYPES_DOCUMENT,
			bytes: damage_types.as_bytes(),
		};
		load_definitions(&documents).unwrap()
	}

	fn set_attribute(world: &mut World, defs: &Definitions, character: CharacterId, key: &str, value: f64) {
		let stat = stat_id(&defs.stats, key).unwrap();
		let index = world.characters.iter().position(|c| c.id == character).unwrap();
		world.characters[index].stats.effective[stat.index()] = value;
	}

	fn damaged(events: &[SimEvent]) -> Vec<(Option<DamageTypeId>, f64)> {
		events
			.iter()
			.filter_map(|e| match e {
				SimEvent::Damaged { damage_type, amount, .. } => Some((*damage_type, *amount)),
				_ => None,
			})
			.collect()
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
			apply_damage(&mut world, &defs, monster, &typed(&defs, &[("physical", 30.0)]), Some(player), &mut events),
			Ok(DamageOutcome::Dealt {
				amount: 30.0,
				killed: false
			})
		);
		assert_eq!(health(&world, &defs, monster), 70.0);
		assert_eq!(
			apply_damage(&mut world, &defs, monster, &typed(&defs, &[("physical", 500.0)]), Some(player), &mut events),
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
			apply_damage(&mut world, &defs, monster, &untyped(5.0), Some(player), &mut events),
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
		let physical = type_id(&defs, "physical");
		assert_eq!(damaged(&events), vec![(physical, 30.0), (physical, 70.0)]);
		assert_eq!(events.len(), 3);
	}

	#[test]
	fn resisting_attributes_are_percent_reductions() {
		let defs = shipped_definitions();
		let mut world = World::default();
		let id = create_character(&mut world, &defs, "player").unwrap();
		let mut events = Vec::new();
		// Marloth's physical type is resisted by armor.
		set_attribute(&mut world, &defs, id, "armor", 25.0);
		apply_damage(&mut world, &defs, id, &typed(&defs, &[("physical", 20.0)]), None, &mut events).unwrap();
		assert_eq!(health(&world, &defs, id), 85.0);
		// Negative resistance is a vulnerability.
		set_attribute(&mut world, &defs, id, "armor", -50.0);
		apply_damage(&mut world, &defs, id, &typed(&defs, &[("physical", 10.0)]), None, &mut events).unwrap();
		assert_eq!(health(&world, &defs, id), 70.0);
		// 100 or more is immunity.
		set_attribute(&mut world, &defs, id, "armor", 150.0);
		assert_eq!(
			apply_damage(&mut world, &defs, id, &typed(&defs, &[("physical", 20.0)]), None, &mut events),
			Ok(DamageOutcome::Ignored)
		);
		// Untyped damage ignores every resistance.
		apply_damage(&mut world, &defs, id, &untyped(20.0), None, &mut events).unwrap();
		assert_eq!(health(&world, &defs, id), 50.0);
		assert_eq!(damaged(&events).last(), Some(&(None, 20.0)));
	}

	#[test]
	fn each_part_is_resisted_by_its_own_type() {
		let defs = elemental_definitions();
		let mut world = World::default();
		let id = create_character(&mut world, &defs, "player").unwrap();
		set_attribute(&mut world, &defs, id, "armor", 50.0);
		set_attribute(&mut world, &defs, id, "fire_resistance", 50.0);
		set_attribute(&mut world, &defs, id, "ward", 20.0);
		let mut events = Vec::new();
		let blow = typed(&defs, &[("physical", 20.0), ("fire", 20.0), ("holy", 5.0)]);
		// physical 20 × 0.5 = 10; fire 20 × 0.5 × 0.8 = 8 (resistances multiply); holy 5.
		assert_eq!(
			apply_damage(&mut world, &defs, id, &blow, None, &mut events),
			Ok(DamageOutcome::Dealt {
				amount: 23.0,
				killed: false
			})
		);
		assert_eq!(health(&world, &defs, id), 77.0);
		assert_eq!(
			damaged(&events),
			vec![
				(type_id(&defs, "physical"), 10.0),
				(type_id(&defs, "fire"), 8.0),
				(type_id(&defs, "holy"), 5.0)
			]
		);
		// A part reduced to nothing emits no event; the rest still land.
		events.clear();
		set_attribute(&mut world, &defs, id, "fire_resistance", 100.0);
		apply_damage(&mut world, &defs, id, &typed(&defs, &[("fire", 30.0), ("holy", 7.0)]), None, &mut events).unwrap();
		assert_eq!(damaged(&events), vec![(type_id(&defs, "holy"), 7.0)]);
	}

	#[test]
	fn a_killing_blow_shares_the_clamped_health_between_parts() {
		let defs = elemental_definitions();
		let mut world = World::default();
		let id = create_character(&mut world, &defs, "player").unwrap();
		let mut events = Vec::new();
		apply_damage(&mut world, &defs, id, &untyped(70.0), None, &mut events).unwrap();
		events.clear();
		// 30 health left; the blow would deal 60 + 40, so the parts share 30 as 18 + 12.
		assert_eq!(
			apply_damage(&mut world, &defs, id, &typed(&defs, &[("fire", 60.0), ("holy", 40.0)]), None, &mut events),
			Ok(DamageOutcome::Dealt {
				amount: 30.0,
				killed: true
			})
		);
		assert_eq!(damaged(&events), vec![(type_id(&defs, "fire"), 18.0), (type_id(&defs, "holy"), 12.0)]);
		assert_eq!(events.iter().filter(|e| matches!(e, SimEvent::Died { .. })).count(), 1);
	}

	#[test]
	fn self_and_allies_are_immune() {
		let defs = shipped_definitions();
		let mut world = World::default();
		let a = create_character(&mut world, &defs, "wanderer").unwrap();
		let b = create_character(&mut world, &defs, "spitter").unwrap();
		let mut events = Vec::new();
		assert_eq!(apply_damage(&mut world, &defs, a, &untyped(10.0), Some(a), &mut events), Ok(DamageOutcome::Ignored));
		assert_eq!(apply_damage(&mut world, &defs, a, &untyped(10.0), Some(b), &mut events), Ok(DamageOutcome::Ignored));
		assert!(events.is_empty());
		assert_eq!(health(&world, &defs, a), 100.0);
	}
}
