//! Accessory runtime (mythic_accessories) through character creation, which grants
//! starting accessories; lives here because it needs `lifecycle`.
#![allow(unused_imports)]

use mythic_accessories::*;
use mythic_definitions::accessories::*;
use mythic_definitions::action_categories::ActionCategoryId;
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

/// The fixture's action categories, in declaration order.
const MELEE: ActionCategoryId = ActionCategoryId(0);
const RANGED: ActionCategoryId = ActionCategoryId(1);
const MOBILITY: ActionCategoryId = ActionCategoryId(2);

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
			name: "action_categories",
			bytes: br#"{"action_categories": [{"id": "use"}]}"#,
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

fn dash_cooldown(world: &World, defs: &Definitions, id: CharacterId) -> f64 {
	let character = world.character(id).unwrap();
	let dash = character.accessories.iter().find(|a| defs.accessories[a.definition].id == "dash").unwrap();
	dash.cooldowns[0]
}

/// Definition id of `character`'s active accessory in `category`.
fn active(world: &World, defs: &Definitions, id: CharacterId, category: ActionCategoryId) -> Option<String> {
	let character = world.character(id).unwrap();
	active_in_category(character, defs, category).map(|i| defs.accessories[character.accessories[i].definition].id.clone())
}

fn wielded_id(world: &World, defs: &Definitions, id: CharacterId) -> Option<String> {
	let character = world.character(id).unwrap();
	wielded(character, defs).map(|i| defs.accessories[character.accessories[i].definition].id.clone())
}

#[test]
fn each_category_has_its_first_held_accessory_active() {
	let (world, defs, id) = setup("player");
	assert_eq!(active(&world, &defs, id, MELEE).as_deref(), Some("sword"));
	assert_eq!(active(&world, &defs, id, RANGED).as_deref(), Some("missile_wand"));
	assert_eq!(active(&world, &defs, id, MOBILITY).as_deref(), Some("dash"));
	assert_eq!(active(&world, &defs, id, ActionCategoryId(5)), None);
	// Before any use the first category's accessory is wielded.
	assert_eq!(wielded_id(&world, &defs, id).as_deref(), Some("sword"));
}

#[test]
fn each_category_button_uses_its_own_accessory() {
	let (mut world, defs, id) = setup("player");
	// The sword has no secondary effect.
	assert_eq!(
		use_category_ability(&mut world, &defs, id, MELEE, Action::Secondary, true),
		Ok(UseOutcome::NothingToUse)
	);
	assert!(matches!(
		use_category_ability(&mut world, &defs, id, MOBILITY, Action::Primary, true),
		Ok(UseOutcome::Used { .. })
	));
	assert_eq!(walk_speed(&world, &defs, id), 7.5);
	// The last used category is what the player wields.
	assert_eq!(world.character(id).unwrap().last_used_category, Some(MOBILITY));
	assert_eq!(wielded_id(&world, &defs, id).as_deref(), Some("dash"));
	use_category_ability(&mut world, &defs, id, RANGED, Action::Primary, true).unwrap();
	assert_eq!(wielded_id(&world, &defs, id).as_deref(), Some("missile_wand"));
	// A category with nothing held uses nothing and is not marked used.
	assert_eq!(
		use_category_ability(&mut world, &defs, id, ActionCategoryId(5), Action::Primary, true),
		Ok(UseOutcome::NothingToUse)
	);
	assert_eq!(world.character(id).unwrap().last_used_category, Some(RANGED));
}

#[test]
fn ai_uses_any_held_accessory_directly() {
	let (mut world, defs, id) = setup("spitter");
	let claws = world.character(id).unwrap().accessories[2].id;
	let plodding = world.character(id).unwrap().accessories[0].id;
	assert!(matches!(
		use_held_accessory(&mut world, &defs, id, claws, Action::Primary, true),
		Ok(UseOutcome::Used { .. })
	));
	assert_eq!(
		use_held_accessory(&mut world, &defs, id, plodding, Action::Primary, true),
		Ok(UseOutcome::NothingToUse)
	);
	assert_eq!(
		use_held_accessory(&mut world, &defs, id, AccessoryId(999), Action::Primary, true),
		Err(SimError::UnknownAccessory)
	);
	// AI use does not change what a player would wield.
	assert_eq!(world.character(id).unwrap().last_used_category, None);
}

#[test]
fn removing_the_active_accessory_falls_back_to_the_next_held() {
	let (mut world, defs, id) = setup("player");
	add_accessory(&mut world, &defs, id, "claws", None).unwrap();
	assert_eq!(active(&world, &defs, id, MELEE).as_deref(), Some("sword"));
	let sword = world.character(id).unwrap().accessories[1].id;
	remove_accessory(&mut world, &defs, id, sword).unwrap();
	assert_eq!(active(&world, &defs, id, MELEE).as_deref(), Some("claws"));
	let claws = world.character(id).unwrap().accessories.last().unwrap().id;
	remove_accessory(&mut world, &defs, id, claws).unwrap();
	assert_eq!(
		use_category_ability(&mut world, &defs, id, MELEE, Action::Primary, true),
		Ok(UseOutcome::NothingToUse)
	);
	// With melee empty, the first category with an accessory is wielded.
	assert_eq!(wielded_id(&world, &defs, id).as_deref(), Some("missile_wand"));
}

#[test]
fn uncategorised_accessories_are_not_player_usable() {
	let defs = custom(
		r#"{"accessories": [{"id": "tool", "effects": [{"trigger": "primary", "kind": "modify_resource", "resource": "gold", "amount": 1}]}]}"#,
	);
	let mut world = World::default();
	let id = create_character(&mut world, &defs, "c").unwrap();
	add_accessory(&mut world, &defs, id, "tool", None).unwrap();
	assert_eq!(
		use_category_ability(&mut world, &defs, id, ActionCategoryId(0), Action::Primary, true),
		Ok(UseOutcome::NothingToUse)
	);
	assert_eq!(wielded(world.character(id).unwrap(), &defs), None);
	let tool = world.character(id).unwrap().accessories[0].id;
	assert!(matches!(
		use_held_accessory(&mut world, &defs, id, tool, Action::Primary, true),
		Ok(UseOutcome::Used { .. })
	));
}

#[test]
fn the_dead_cannot_use_or_regenerate() {
	let (mut world, defs, id) = setup("player");
	let stamina = stat_id(&defs.stats, "stamina").unwrap();
	mythic_resourceful::set_resource(&mut world.characters[0].stats, &defs.stats, stamina, 50.0).unwrap();
	world.characters[0].life = mythic_world::Life::Dead { respawn_in: None };
	let outcome = use_category_ability(&mut world, &defs, id, MELEE, Action::Primary, true).unwrap();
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
	let outcome = use_category_ability(&mut world, &defs, id, MOBILITY, Action::Primary, true).unwrap();
	assert!(matches!(outcome, UseOutcome::Used { effect: 0, .. }), "{outcome:?}");
	assert_eq!(resource(&world, &defs, id, "stamina"), 70.0);
	assert_eq!(walk_speed(&world, &defs, id), 7.5);
	assert_eq!(dash_cooldown(&world, &defs, id), 5.0);

	let before = world.character(id).unwrap().clone();
	assert_eq!(
		use_category_ability(&mut world, &defs, id, MOBILITY, Action::Primary, true),
		Ok(UseOutcome::Unmet(Unmet::COOLDOWN))
	);
	assert_eq!(world.character(id).unwrap(), &before);

	// Haste lasts 3 s; the cooldown 5 s.
	update_all(&mut world, &defs, 3.0);
	assert_eq!(walk_speed(&world, &defs, id), 5.0);
	update_all(&mut world, &defs, 2.0);
	assert!(matches!(
		use_category_ability(&mut world, &defs, id, MOBILITY, Action::Primary, true),
		Ok(UseOutcome::Used { .. })
	));
}

#[test]
fn unmet_conditions_are_reported_together() {
	let (mut world, defs, id) = setup("player");
	let stamina = stat_id(&defs.stats, "stamina").unwrap();
	mythic_resourceful::set_resource(&mut world.characters[0].stats, &defs.stats, stamina, 10.0).unwrap();
	assert_eq!(
		use_category_ability(&mut world, &defs, id, MOBILITY, Action::Primary, true),
		Ok(UseOutcome::Unmet(Unmet::COST))
	);
	let outcome = use_category_ability(&mut world, &defs, id, MOBILITY, Action::Primary, false).unwrap();
	let UseOutcome::Unmet(unmet) = outcome else { panic!("{outcome:?}") };
	assert!(unmet.contains(Unmet::COST) && unmet.contains(Unmet::NO_BODY));
	assert!(!unmet.contains(Unmet::COOLDOWN));
	assert_eq!(resource(&world, &defs, id, "stamina"), 10.0);
	assert_eq!(
		use_category_ability(&mut world, &defs, id, MOBILITY, Action::Secondary, true),
		Ok(UseOutcome::NothingToUse)
	);
	assert_eq!(
		use_category_ability(&mut world, &defs, CharacterId(99), MOBILITY, Action::Primary, true),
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
			name: "action_categories",
			bytes: br#"{"action_categories": [{"id": "drink"}, {"id": "pray"}]}"#,
		},
		DataDocument {
			name: "accessories",
			bytes: br#"{"accessories": [
				{"id": "tonic", "category": "drink", "effects": [{"trigger": "primary", "kind": "modify_resource", "resource": "gold", "amount": 10, "skills": ["melee"]}]},
				{"id": "blessing", "category": "pray", "effects": [{"trigger": "primary", "kind": "add_accessory", "accessory": "glow", "duration": 2, "skills": ["melee"]}]},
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
				{"id": "adept", "stats": {"melee": 2}, "accessories": ["tonic", "blessing"]},
				{"id": "cursed", "stats": {"melee": -3}, "accessories": ["blessing"]}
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
	let (drink, pray) = (ActionCategoryId(0), ActionCategoryId(1));
	let defs = skilled();
	let mut world = World::default();
	let id = create_character(&mut world, &defs, "adept").unwrap();
	let use_it = |world: &mut World, category| {
		let outcome = use_category_ability(world, &defs, id, category, Action::Primary, true);
		assert!(matches!(outcome, Ok(UseOutcome::Used { .. })), "{outcome:?}");
	};
	// tonic (drink): 10 gold × 1.3.
	use_it(&mut world, drink);
	assert!((resource(&world, &defs, id, "gold") - 13.0).abs() < 1e-9);
	// blessing (pray): glow for 2 s × 1.3.
	use_it(&mut world, pray);
	assert!((remaining(&world, &defs, id, "glow").unwrap() - 2.6).abs() < 1e-9);
	// An accessory raising the skill raises the multiplier: melee 3 → 160%.
	add_accessory(&mut world, &defs, id, "amulet", None).unwrap();
	use_it(&mut world, drink);
	assert!((resource(&world, &defs, id, "gold") - 29.0).abs() < 1e-9);
	// Addition effects scale too: melee 3, magic 0 → (3 + 0 + 0) / 2 = 1.5 → 115%.
	add_accessory(&mut world, &defs, id, "windfall", None).unwrap();
	assert!((resource(&world, &defs, id, "gold") - 40.5).abs() < 1e-9);
}

#[test]
fn skills_scale_summon_and_obstacle_durations() {
	use mythic_definitions::accessories::EffectKind;
	let summon = EffectKind::Summon { character: 0, duration: 10.0, range: 1.6 };
	assert_eq!(scale_kind(summon, 1.3), EffectKind::Summon { character: 0, duration: 13.0, range: 1.6 });
	let obstacle = EffectKind::Obstacle { size: [1.0, 2.0, 0.2], duration: 5.0, range: 2.0 };
	assert_eq!(scale_kind(obstacle, 0.7), EffectKind::Obstacle { size: [1.0, 2.0, 0.2], duration: 3.5, range: 2.0 });
}

#[test]
fn a_duration_scaled_to_nothing_adds_nothing() {
	let defs = skilled();
	let mut world = World::default();
	// melee −3: 70 − 90 = −20% → floored to ×0.
	let id = create_character(&mut world, &defs, "cursed").unwrap();
	let outcome = use_category_ability(&mut world, &defs, id, ActionCategoryId(1), Action::Primary, true);
	assert!(matches!(outcome, Ok(UseOutcome::Used { .. })), "{outcome:?}");
	assert_eq!(held(&world, &defs, id), vec!["blessing"]);
}

// ---- Recipient conditions (docs/features/accessories.md, "Recipients and conditions") ----

#[test]
fn relationship_conditions_judge_the_recipient_from_the_user() {
	use mythic_definitions::accessories::{EffectCondition, Relation, RelationSet};
	let (mut world, defs, player) = setup("player");
	let ally = create_character(&mut world, &defs, "player").unwrap();
	let enemy = create_character(&mut world, &defs, "wanderer").unwrap();
	let custom_defs = custom(r#"{"accessories": []}"#);
	let mut unaligned_world = World::default();
	let a = create_character(&mut unaligned_world, &custom_defs, "c").unwrap();
	let b = create_character(&mut unaligned_world, &custom_defs, "c").unwrap();
	let c = |w: &World, id| w.character(id).unwrap().clone();
	let (p, al, en) = (c(&world, player), c(&world, ally), c(&world, enemy));
	assert_eq!(relation(&p, &p, &defs), Relation::Itself);
	assert_eq!(relation(&p, &al, &defs), Relation::Ally);
	assert_eq!(relation(&p, &en, &defs), Relation::Enemy);
	assert_eq!(relation(&c(&unaligned_world, a), &c(&unaligned_world, b), &custom_defs), Relation::Neutral);
	let only = |relations: &[Relation]| [EffectCondition::Relationship { is: RelationSet::of(relations) }];
	assert!(conditions_met(&p, &al, &defs, &only(&[Relation::Ally])));
	assert!(!conditions_met(&p, &en, &defs, &only(&[Relation::Ally])));
	assert!(!conditions_met(&p, &p, &defs, &only(&[Relation::Ally])), "the user is not its own ally");
	assert!(conditions_met(&p, &p, &defs, &only(&[Relation::Itself, Relation::Ally])));
	assert!(conditions_met(&p, &en, &defs, &[]), "no conditions: anyone");
}

// ---- Statuses: tags granted by accessories (docs/features/statuses.md) ----

/// Status accessories on the fixture stats:
/// - `invisible` (tag invisible, hides, ends on use) and `cloak` (also tag invisible)
/// - `backstab`: +100 armor while invisible; `shy`: +7 armor while not invisible
/// - `invisibility`: adds `invisible` for 5 s, cooldown 4 paused while invisible
/// - `poke`: +1 gold, any other use
fn statuses() -> Definitions {
	custom(
		r#"{"accessories": [
		{"id": "invisible", "tags": ["invisible"], "expires_on_use": true,
		 "effects": [{"trigger": "passive", "kind": "hidden"}]},
		{"id": "cloak", "tags": ["invisible"], "on_duplicate": "stack"},
		{"id": "backstab", "effects": [{"trigger": "passive", "kind": "modifier", "stat": "armor", "op": "add", "amount": 100,
			"conditions": [{"kind": "tags", "tags": ["invisible"]}]}]},
		{"id": "shy", "effects": [{"trigger": "passive", "kind": "modifier", "stat": "armor", "op": "add", "amount": 7,
			"conditions": [{"kind": "tags", "tags": ["invisible"], "mode": "none"}]}]},
		{"id": "invisibility", "effects": [{"trigger": "primary", "kind": "add_accessory", "accessory": "invisible", "duration": 5,
			"cooldown": 4, "cooldown_paused_by": ["invisible"]}]},
		{"id": "poke", "effects": [{"trigger": "primary", "kind": "modify_resource", "resource": "gold", "amount": 1}]}
	]}"#,
	)
}

fn invisible_count(world: &World, defs: &Definitions, id: CharacterId) -> u16 {
	let tag = mythic_definitions::tags::tag_id(&defs.tags, "invisible").unwrap();
	world.character(id).unwrap().tags.count(tag)
}

fn held_id(world: &World, defs: &Definitions, id: CharacterId, accessory: &str) -> AccessoryId {
	let character = world.character(id).unwrap();
	character.accessories.iter().find(|a| defs.accessories[a.definition].id == accessory).unwrap().id
}

fn armor(world: &World, defs: &Definitions, id: CharacterId) -> f64 {
	let stat = stat_id(&defs.stats, "armor").unwrap();
	mythic_resourceful::attribute_value(&world.character(id).unwrap().stats, &defs.stats, stat).unwrap()
}

#[test]
fn a_tag_lasts_until_the_last_accessory_granting_it_is_removed() {
	let defs = statuses();
	let mut world = World::default();
	let id = create_character(&mut world, &defs, "c").unwrap();
	add_accessory(&mut world, &defs, id, "invisible", None).unwrap();
	add_accessory(&mut world, &defs, id, "cloak", None).unwrap();
	add_accessory(&mut world, &defs, id, "cloak", None).unwrap();
	assert_eq!(invisible_count(&world, &defs, id), 3);
	assert!(is_hidden(world.character(id).unwrap(), &defs));
	let invisible = held_id(&world, &defs, id, "invisible");
	remove_accessory(&mut world, &defs, id, invisible).unwrap();
	assert_eq!(invisible_count(&world, &defs, id), 2, "the cloaks still grant it");
	assert!(!is_hidden(world.character(id).unwrap(), &defs), "only `invisible` hides");
	for _ in 0..2 {
		let cloak = held_id(&world, &defs, id, "cloak");
		remove_accessory(&mut world, &defs, id, cloak).unwrap();
	}
	assert_eq!(invisible_count(&world, &defs, id), 0);
}

#[test]
fn conditional_modifiers_follow_the_holders_tags() {
	let defs = statuses();
	let mut world = World::default();
	let id = create_character(&mut world, &defs, "c").unwrap();
	add_accessory(&mut world, &defs, id, "backstab", None).unwrap();
	add_accessory(&mut world, &defs, id, "shy", None).unwrap();
	assert_eq!(armor(&world, &defs, id), 7.0, "not invisible: only shy");
	add_accessory(&mut world, &defs, id, "invisible", Some(1.0)).unwrap();
	assert_eq!(armor(&world, &defs, id), 100.0, "invisible: backstab on, shy off");
	// The status expires: the modifiers switch back.
	assert!(update_all(&mut world, &defs, 1.0).is_empty());
	assert_eq!(armor(&world, &defs, id), 7.0);
}

#[test]
fn a_status_ends_on_another_use_and_pauses_its_cooldown_while_it_lasts() {
	let defs = statuses();
	let mut world = World::default();
	let id = create_character(&mut world, &defs, "c").unwrap();
	add_accessory(&mut world, &defs, id, "invisibility", None).unwrap();
	add_accessory(&mut world, &defs, id, "poke", None).unwrap();
	let invisibility = held_id(&world, &defs, id, "invisibility");
	let poke = held_id(&world, &defs, id, "poke");
	assert!(matches!(use_held_accessory(&mut world, &defs, id, invisibility, Action::Primary, true), Ok(UseOutcome::Used { .. })));
	assert_eq!(invisible_count(&world, &defs, id), 1, "its own adding use does not end it");
	let cooldown = |w: &World| w.character(id).unwrap().accessories.iter().find(|a| a.id == invisibility).unwrap().cooldowns[0];
	assert!(update_all(&mut world, &defs, 1.0).is_empty());
	assert_eq!(cooldown(&world), 4.0, "paused while invisible");
	// Any other use ends the status; the cooldown then runs.
	assert!(matches!(use_held_accessory(&mut world, &defs, id, poke, Action::Primary, true), Ok(UseOutcome::Used { .. })));
	assert_eq!(invisible_count(&world, &defs, id), 0);
	assert_eq!(resource(&world, &defs, id, "gold"), 1.0);
	assert!(update_all(&mut world, &defs, 1.0).is_empty());
	assert_eq!(cooldown(&world), 3.0);
}

// ---- Periodic damage (docs/features/hazards.md) ----

fn burning_defs() -> Definitions {
	custom(
		r#"{"accessories": [
		{"id": "burning", "on_duplicate": "stack", "effects": [{"trigger": "tick", "kind": "damage",
			"damages": [{"type": "physical", "amount": 4}], "interval": 1}]}
	]}"#,
	)
}

/// The first character's periodic damage due after `dt`.
fn due_after(world: &mut World, defs: &Definitions, dt: f64) -> Vec<DueDamage> {
	let World { characters, ids, .. } = world;
	let mut due = Vec::new();
	update_character_due(&mut characters[0], defs, &mut ids.next_accessory, dt, &mut due).unwrap();
	due
}

#[test]
fn periodic_damage_comes_due_each_interval_per_instance() {
	let defs = burning_defs();
	let mut world = World::default();
	let id = create_character(&mut world, &defs, "c").unwrap();
	let burning = mythic_definitions::accessories::accessory_index(&defs.accessories, "burning").unwrap();
	{
		let World { characters, ids, .. } = &mut world;
		add_sourced(&mut characters[0], &defs, &mut ids.next_accessory, burning, None, Some(CharacterId(42))).unwrap();
	}
	assert_eq!(due_after(&mut world, &defs, 0.6).len(), 0, "the first hit is one interval away");
	assert_eq!(due_after(&mut world, &defs, 0.6).len(), 1);
	assert_eq!(due_after(&mut world, &defs, 0.6).len(), 0, "the remainder carries over: next at 2.0");
	assert_eq!(due_after(&mut world, &defs, 0.3).len(), 1);
	// A second instance keeps its own timer; each is credited to whoever applied it.
	add_accessory(&mut world, &defs, id, "burning", None).unwrap();
	let due = due_after(&mut world, &defs, 1.0);
	let mut sources: Vec<Option<CharacterId>> = due.iter().map(|d| d.source).collect();
	sources.sort();
	assert_eq!(sources, vec![None, Some(CharacterId(42))]);
	assert_eq!(due[0].character, id);
	// The dead take none.
	world.characters[0].life = mythic_world::Life::Dead { respawn_in: None };
	assert!(due_after(&mut world, &defs, 5.0).is_empty());
}

#[test]
fn an_extended_status_takes_its_newest_source() {
	let defs = custom(r#"{"accessories": [{"id": "mark"}]}"#);
	let mut world = World::default();
	create_character(&mut world, &defs, "c").unwrap();
	let World { characters, ids, .. } = &mut world;
	add_sourced(&mut characters[0], &defs, &mut ids.next_accessory, 0, Some(1.0), Some(CharacterId(7))).unwrap();
	add_sourced(&mut characters[0], &defs, &mut ids.next_accessory, 0, Some(1.0), Some(CharacterId(9))).unwrap();
	assert_eq!(characters[0].accessories.len(), 1);
	assert_eq!(characters[0].accessories[0].source, Some(CharacterId(9)));
}
