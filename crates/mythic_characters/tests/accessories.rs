//! Accessory runtime (mythic_accessories) through character creation, which grants
//! starting accessories; lives here because it needs `lifecycle`.
#![allow(unused_imports)]

use mythic_accessories::*;
use mythic_definitions::accessories::*;
use mythic_definitions::Definitions;
use mythic_ids::{AccessoryId, CharacterId};
use mythic_world::error::SimError;
use mythic_world::{Accessory, Character, World};
use mythic_definitions::{load_definitions, shipped_definitions};
use mythic_data::DataDocument;
use mythic_characters::lifecycle::create_character;
use mythic_characters::locomotion::LocomotionParams;
use mythic_resourceful::{resource_value, stat_id};

const EPS: f64 = 1e-9;

fn setup(definition: &str) -> (World, Definitions, CharacterId) {
	let defs = shipped_definitions();
	let mut world = World::default();
	let id = create_character(&mut world, &defs, definition).unwrap();
	(world, defs, id)
}

fn walk_speed(world: &World, defs: &Definitions, id: CharacterId) -> f32 {
	LocomotionParams::from_stats(&defs.core, &world.character(id).unwrap().stats).walk_speed
}

fn resource(world: &World, defs: &Definitions, id: CharacterId, key: &str) -> f64 {
	let stat = stat_id(&defs.stats, key).unwrap();
	resource_value(&world.character(id).unwrap().stats, &defs.stats, stat).unwrap()
}

fn held(world: &World, defs: &Definitions, id: CharacterId) -> Vec<String> {
	world
		.character(id)
		.unwrap()
		.accessories
		.iter()
		.map(|a| defs.accessories[a.definition].id.clone())
		.collect()
}

fn custom(accessories: &str) -> Definitions {
	load_definitions(&[
		DataDocument {
			name: "stats",
			bytes: include_bytes!("../../mythic_definitions/fixtures/marloth/stats.json"),
		},
		DataDocument {
			name: "damage_types",
			bytes: include_bytes!("../../mythic_definitions/fixtures/marloth/damage_types.json"),
		},
		DataDocument {
			name: "skills",
			bytes: include_bytes!("../../mythic_definitions/fixtures/marloth/skills.json"),
		},
		DataDocument {
			name: "accessories",
			bytes: accessories.as_bytes(),
		},
		DataDocument {
			name: "factions",
			bytes: br#"{"factions": []}"#,
		},
		DataDocument {
			name: "characters",
			bytes: br#"{"characters": [{"id": "c"}]}"#,
		},
	])
	.unwrap()
}

#[test]
fn starting_accessories_and_wanderer_trait() {
	let (world, defs, player) = setup("player");
	assert_eq!(held(&world, &defs, player), vec!["stamina_regen", "sword", "missile_wand", "dash"]);
	assert_eq!(walk_speed(&world, &defs, player), 5.0);
	let (world, defs, wanderer) = setup("wanderer");
	assert_eq!(held(&world, &defs, wanderer), vec!["plodding", "claws"]);
	assert_eq!(walk_speed(&world, &defs, wanderer), 3.0);
}

/// Equip the player's `dash` (quick slot 3).
fn equip_dash(world: &mut World, id: CharacterId) {
	let character = world.character_mut(id).unwrap();
	assert!(matches!(select_slot(character, 2), SlotOutcome::Equipped(_)));
}

fn dash_cooldown(world: &World, defs: &Definitions, id: CharacterId) -> f64 {
	let character = world.character(id).unwrap();
	let dash = character.accessories.iter().find(|a| defs.accessories[a.definition].id == "dash").unwrap();
	dash.cooldowns[0]
}

#[test]
fn slots_are_filled_in_order_and_slot_one_is_equipped() {
	let (world, defs, id) = setup("player");
	let character = world.character(id).unwrap();
	let slot_ids: Vec<Option<String>> = character
		.slots
		.iter()
		.map(|s| {
			s.map(|a| {
				let held = character.accessories.iter().find(|h| h.id == a).unwrap();
				defs.accessories[held.definition].id.clone()
			})
		})
		.collect();
	assert_eq!(
		slot_ids,
		vec![Some("sword".to_string()), Some("missile_wand".to_string()), Some("dash".to_string()), None]
	);
	assert_eq!(character.equipped, character.slots[0]);
}

#[test]
fn selecting_slots_changes_what_primary_uses() {
	let (mut world, defs, id) = setup("player");
	let character = world.character_mut(id).unwrap();
	assert_eq!(select_slot(character, 3), SlotOutcome::Empty);
	assert_eq!(select_slot(character, 9), SlotOutcome::Empty);
	assert_eq!(character.equipped, character.slots[0], "empty slots change nothing");
	// The sword has no secondary effect.
	assert_eq!(use_ability(&mut world, &defs, id, Action::Secondary, true), Ok(UseOutcome::NothingToUse));
	equip_dash(&mut world, id);
	assert!(matches!(use_ability(&mut world, &defs, id, Action::Primary, true), Ok(UseOutcome::Used { .. })));
	assert_eq!(walk_speed(&world, &defs, id), 7.5);
}

#[test]
fn ai_equips_its_first_activatable_accessory_and_can_switch() {
	let (mut world, defs, id) = setup("spitter");
	let held_def = |w: &World, a: Option<AccessoryId>| {
		let c = w.character(id).unwrap();
		c.accessories.iter().find(|h| Some(h.id) == a).map(|h| defs.accessories[h.definition].id.clone())
	};
	let equipped = world.character(id).unwrap().equipped;
	assert_eq!(held_def(&world, equipped), Some("spit".to_string()));
	let claws = world.character(id).unwrap().accessories[2].id;
	let plodding = world.character(id).unwrap().accessories[0].id;
	let character = world.character_mut(id).unwrap();
	assert_eq!(equip(character, &defs, plodding), Err(SimError::NotActivatable));
	assert_eq!(equip(character, &defs, AccessoryId(999)), Err(SimError::UnknownAccessory));
	equip(character, &defs, claws).unwrap();
	assert_eq!(held_def(&world, world.character(id).unwrap().equipped), Some("claws".to_string()));
}

#[test]
fn removing_the_equipped_accessory_clears_it_and_its_slot() {
	let (mut world, defs, id) = setup("player");
	let sword = world.character(id).unwrap().slots[0].unwrap();
	remove_accessory(&mut world, &defs, id, sword).unwrap();
	let character = world.character(id).unwrap();
	assert_eq!(character.equipped, None);
	assert_eq!(character.slots[0], None);
	assert_eq!(use_ability(&mut world, &defs, id, Action::Primary, true), Ok(UseOutcome::NothingToUse));
}

#[test]
fn the_dead_cannot_use_or_regenerate() {
	let (mut world, defs, id) = setup("player");
	let stamina = stat_id(&defs.stats, "stamina").unwrap();
	mythic_resourceful::set_resource(&mut world.characters[0].stats, &defs.stats, stamina, 50.0).unwrap();
	world.characters[0].life = mythic_world::Life::Dead { respawn_in: None };
	let outcome = use_ability(&mut world, &defs, id, Action::Primary, true).unwrap();
	assert_eq!(outcome, UseOutcome::Unmet(Unmet::DEAD));
	update_all(&mut world, &defs, 1.0);
	assert_eq!(resource(&world, &defs, id, "stamina"), 50.0);
}

#[test]
fn passive_modifier_applies_and_removal_restores() {
	let (mut world, defs, id) = setup("player");
	let outcome = add_accessory(&mut world, &defs, id, "haste", None).unwrap();
	let AddOutcome::Added(haste) = outcome else { panic!("{outcome:?}") };
	assert_eq!(walk_speed(&world, &defs, id), 7.5);
	assert_eq!(world.character(id).unwrap().modifiers.len(), 1);
	remove_accessory(&mut world, &defs, id, haste).unwrap();
	assert_eq!(walk_speed(&world, &defs, id), 5.0);
	assert!(world.character(id).unwrap().modifiers.is_empty());
	assert_eq!(remove_accessory(&mut world, &defs, id, haste), Err(SimError::UnknownAccessory));
	assert_eq!(
		add_accessory(&mut world, &defs, id, "nope", None),
		Err(SimError::UnknownAccessoryDefinition)
	);
	assert_eq!(add_accessory(&mut world, &defs, id, "haste", Some(0.0)), Err(SimError::InvalidDuration));
}

#[test]
fn duplicate_policies() {
	let defs = custom(
		r#"{"accessories": [
		{"id": "ext", "on_duplicate": "extend"},
		{"id": "stk", "on_duplicate": "stack", "effects": [{"trigger": "passive", "kind": "modifier", "stat": "armor", "op": "add", "amount": 1}]},
		{"id": "ign", "on_duplicate": "ignore"}
	]}"#,
	);
	let mut world = World::default();
	let id = create_character(&mut world, &defs, "c").unwrap();
	let first = add_accessory(&mut world, &defs, id, "ext", Some(2.0)).unwrap();
	let AddOutcome::Added(ext) = first else { panic!() };
	assert_eq!(add_accessory(&mut world, &defs, id, "ext", Some(5.0)), Ok(AddOutcome::Extended(ext)));
	assert_eq!(add_accessory(&mut world, &defs, id, "ext", Some(1.0)), Ok(AddOutcome::Extended(ext)));
	let remaining = |w: &World| w.character(id).unwrap().accessories[0].remaining;
	assert_eq!(remaining(&world), Some(5.0));
	add_accessory(&mut world, &defs, id, "ext", None).unwrap();
	assert_eq!(remaining(&world), None);

	add_accessory(&mut world, &defs, id, "stk", None).unwrap();
	add_accessory(&mut world, &defs, id, "stk", None).unwrap();
	let armor = stat_id(&defs.stats, "armor").unwrap();
	assert_eq!(world.character(id).unwrap().stats.effective[armor.index()], 2.0);

	let AddOutcome::Added(ign) = add_accessory(&mut world, &defs, id, "ign", Some(1.0)).unwrap() else { panic!() };
	assert_eq!(add_accessory(&mut world, &defs, id, "ign", None), Ok(AddOutcome::Ignored(ign)));
	assert_eq!(world.character(id).unwrap().accessories.len(), 4);
}

#[test]
fn addition_and_removal_effects_fire_once() {
	let defs = custom(
		r#"{"accessories": [
		{"id": "potion", "effects": [
			{"trigger": "addition", "kind": "modify_resource", "resource": "gold", "amount": 10},
			{"trigger": "removal", "kind": "modify_resource", "resource": "gold", "amount": -3}
		]},
		{"id": "bundle", "effects": [{"trigger": "addition", "kind": "add_accessory", "accessory": "potion", "duration": 1.0}]}
	]}"#,
	);
	let mut world = World::default();
	let id = create_character(&mut world, &defs, "c").unwrap();
	add_accessory(&mut world, &defs, id, "bundle", None).unwrap();
	assert_eq!(held(&world, &defs, id), vec!["bundle", "potion"]);
	assert_eq!(resource(&world, &defs, id, "gold"), 10.0);
	// Expiry applies the removal effect once.
	assert!(update_all(&mut world, &defs, 1.0).is_empty());
	assert_eq!(held(&world, &defs, id), vec!["bundle"]);
	assert_eq!(resource(&world, &defs, id, "gold"), 7.0);
	assert!(update_all(&mut world, &defs, 1.0).is_empty());
	assert_eq!(resource(&world, &defs, id, "gold"), 7.0);
}

#[test]
fn durations_expire_and_stats_rederive() {
	let (mut world, defs, id) = setup("player");
	add_accessory(&mut world, &defs, id, "haste", Some(0.5)).unwrap();
	update_all(&mut world, &defs, 0.25);
	assert_eq!(walk_speed(&world, &defs, id), 7.5);
	update_all(&mut world, &defs, 0.25);
	assert_eq!(walk_speed(&world, &defs, id), 5.0);
	assert_eq!(held(&world, &defs, id), vec!["stamina_regen", "sword", "missile_wand", "dash"]);
}

#[test]
fn resource_rate_is_rate_times_dt_without_carry_over() {
	let (mut world, defs, id) = setup("player");
	let stamina = stat_id(&defs.stats, "stamina").unwrap();
	mythic_resourceful::set_resource(&mut world.characters[0].stats, &defs.stats, stamina, 20.0).unwrap();
	update_all(&mut world, &defs, 0.05);
	assert!((resource(&world, &defs, id, "stamina") - 20.5).abs() < EPS);
	update_all(&mut world, &defs, 1.0 / 60.0);
	assert!((resource(&world, &defs, id, "stamina") - (20.5 + 10.0 / 60.0)).abs() < EPS);
	update_all(&mut world, &defs, 100.0);
	assert_eq!(resource(&world, &defs, id, "stamina"), 100.0);
	assert_eq!(
		update_character(&mut world.characters[0], &defs, &mut world.ids.next_accessory, f64::NAN),
		Err(SimError::InvalidDuration)
	);
}

#[test]
fn bodiless_characters_still_tick() {
	// Characters created here have no body; update_all covers every character.
	let (mut world, defs, id) = setup("player");
	add_accessory(&mut world, &defs, id, "haste", Some(1.0)).unwrap();
	update_all(&mut world, &defs, 1.0);
	assert_eq!(walk_speed(&world, &defs, id), 5.0);
}

#[test]
fn dash_pays_cools_down_and_hastes() {
	let (mut world, defs, id) = setup("player");
	equip_dash(&mut world, id);
	let outcome = use_ability(&mut world, &defs, id, Action::Primary, true).unwrap();
	assert!(matches!(outcome, UseOutcome::Used { effect: 0, .. }), "{outcome:?}");
	assert_eq!(resource(&world, &defs, id, "stamina"), 70.0);
	assert_eq!(walk_speed(&world, &defs, id), 7.5);
	assert_eq!(dash_cooldown(&world, &defs, id), 5.0);

	let before = world.character(id).unwrap().clone();
	assert_eq!(
		use_ability(&mut world, &defs, id, Action::Primary, true),
		Ok(UseOutcome::Unmet(Unmet::COOLDOWN))
	);
	assert_eq!(world.character(id).unwrap(), &before);

	// Haste lasts 3 s; the cooldown 5 s.
	update_all(&mut world, &defs, 3.0);
	assert_eq!(walk_speed(&world, &defs, id), 5.0);
	update_all(&mut world, &defs, 2.0);
	assert!(matches!(
		use_ability(&mut world, &defs, id, Action::Primary, true),
		Ok(UseOutcome::Used { .. })
	));
}

#[test]
fn unmet_conditions_are_reported_together() {
	let (mut world, defs, id) = setup("player");
	equip_dash(&mut world, id);
	let stamina = stat_id(&defs.stats, "stamina").unwrap();
	mythic_resourceful::set_resource(&mut world.characters[0].stats, &defs.stats, stamina, 10.0).unwrap();
	assert_eq!(
		use_ability(&mut world, &defs, id, Action::Primary, true),
		Ok(UseOutcome::Unmet(Unmet::COST))
	);
	let outcome = use_ability(&mut world, &defs, id, Action::Primary, false).unwrap();
	let UseOutcome::Unmet(unmet) = outcome else { panic!("{outcome:?}") };
	assert!(unmet.contains(Unmet::COST) && unmet.contains(Unmet::NO_BODY));
	assert!(!unmet.contains(Unmet::COOLDOWN));
	assert_eq!(resource(&world, &defs, id, "stamina"), 10.0);
	assert_eq!(
		use_ability(&mut world, &defs, id, Action::Secondary, true),
		Ok(UseOutcome::NothingToUse)
	);
	assert_eq!(
		use_ability(&mut world, &defs, CharacterId(99), Action::Primary, true),
		Err(SimError::UnknownCharacter)
	);
}

// ---- Skills (docs/features/skills.md) ----

/// The fixture stats plus `melee` and `magic` skill attributes under Kotlin's rule
/// (70% + 30% per level, mean plus lowest), with skill-scaled accessories.
fn skilled() -> Definitions {
	let stats = std::str::from_utf8(include_bytes!("../../mythic_definitions/fixtures/marloth/stats.json"))
		.unwrap()
		.replacen(
			"\"stats\": [",
			r#""stats": [ { "key": "melee", "kind": "attribute" }, { "key": "magic", "kind": "attribute" },"#,
			1,
		);
	load_definitions(&[
		DataDocument {
			name: "stats",
			bytes: stats.as_bytes(),
		},
		DataDocument {
			name: "damage_types",
			bytes: include_bytes!("../../mythic_definitions/fixtures/marloth/damage_types.json"),
		},
		DataDocument {
			name: "skills",
			bytes: br#"{"skills": [{"id": "melee"}, {"id": "magic"}],
				"scaling": {"base_percent": 70, "percent_per_level": 30, "combine": "mean_plus_lowest"}}"#,
		},
		DataDocument {
			name: "accessories",
			bytes: br#"{"accessories": [
				{"id": "tonic", "effects": [{"trigger": "primary", "kind": "modify_resource", "resource": "gold", "amount": 10, "skills": ["melee"]}]},
				{"id": "blessing", "effects": [{"trigger": "primary", "kind": "add_accessory", "accessory": "glow", "duration": 2, "skills": ["melee"]}]},
				{"id": "glow", "effects": [{"trigger": "passive", "kind": "modifier", "stat": "armor", "op": "add", "amount": 1}]},
				{"id": "windfall", "effects": [{"trigger": "addition", "kind": "modify_resource", "resource": "gold", "amount": 10, "skills": ["melee", "magic"]}]},
				{"id": "amulet", "effects": [{"trigger": "passive", "kind": "modifier", "stat": "melee", "op": "add", "amount": 1}]}
			]}"#,
		},
		DataDocument {
			name: "factions",
			bytes: br#"{"factions": []}"#,
		},
		DataDocument {
			name: "characters",
			bytes: br#"{"characters": [
				{"id": "adept", "stats": {"melee": 2}, "slots": ["tonic", "blessing"]},
				{"id": "cursed", "stats": {"melee": -3}, "slots": ["blessing"]}
			]}"#,
		},
	])
	.unwrap()
}

fn remaining(world: &World, defs: &Definitions, id: CharacterId, accessory: &str) -> Option<f64> {
	world
		.character(id)
		.unwrap()
		.accessories
		.iter()
		.find(|a| defs.accessories[a.definition].id == accessory)
		.and_then(|a| a.remaining)
}

#[test]
fn skill_multiplier_follows_the_data_rule() {
	let defs = skilled();
	let mut world = World::default();
	let id = create_character(&mut world, &defs, "adept").unwrap();
	let melee = stat_id(&defs.stats, "melee").unwrap();
	let magic = stat_id(&defs.stats, "magic").unwrap();
	let stats = &world.character(id).unwrap().stats;
	let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
	assert_eq!(skill_multiplier(stats, &defs, &[]), Ok(1.0));
	assert!(close(skill_multiplier(stats, &defs, &[melee]).unwrap(), 1.3));
	// melee 2, magic 0: (2 + 0 + 0) / 2 = 1 → 100%.
	assert!(close(skill_multiplier(stats, &defs, &[melee, magic]).unwrap(), 1.0));
	// The Marloth fixture declares no skills: the identity rule.
	let (world, plain, id) = setup("player");
	let walk = stat_id(&plain.stats, "walk_speed").unwrap();
	assert_eq!(skill_multiplier(&world.character(id).unwrap().stats, &plain, &[walk]), Ok(1.0));
}

#[test]
fn skills_scale_resource_amounts_and_durations_on_use() {
	let defs = skilled();
	let mut world = World::default();
	let id = create_character(&mut world, &defs, "adept").unwrap();
	// tonic (slot 1): 10 gold × 1.3.
	assert!(matches!(use_ability(&mut world, &defs, id, Action::Primary, true), Ok(UseOutcome::Used { .. })));
	assert!((resource(&world, &defs, id, "gold") - 13.0).abs() < 1e-9);
	// blessing (slot 2): glow for 2 s × 1.3.
	assert!(matches!(select_slot(world.character_mut(id).unwrap(), 1), SlotOutcome::Equipped(_)));
	use_ability(&mut world, &defs, id, Action::Primary, true).unwrap();
	assert!((remaining(&world, &defs, id, "glow").unwrap() - 2.6).abs() < 1e-9);
	// An accessory raising the skill raises the multiplier: melee 3 → 160%.
	add_accessory(&mut world, &defs, id, "amulet", None).unwrap();
	assert!(matches!(select_slot(world.character_mut(id).unwrap(), 0), SlotOutcome::Equipped(_)));
	use_ability(&mut world, &defs, id, Action::Primary, true).unwrap();
	assert!((resource(&world, &defs, id, "gold") - 29.0).abs() < 1e-9);
	// Addition effects scale too: melee 3, magic 0 → (3 + 0 + 0) / 2 = 1.5 → 115%.
	add_accessory(&mut world, &defs, id, "windfall", None).unwrap();
	assert!((resource(&world, &defs, id, "gold") - 40.5).abs() < 1e-9);
}

#[test]
fn a_duration_scaled_to_nothing_adds_nothing() {
	let defs = skilled();
	let mut world = World::default();
	// melee −3: 70 − 90 = −20% → floored to ×0.
	let id = create_character(&mut world, &defs, "cursed").unwrap();
	assert!(matches!(use_ability(&mut world, &defs, id, Action::Primary, true), Ok(UseOutcome::Used { .. })));
	assert_eq!(held(&world, &defs, id), vec!["blessing"]);
}
