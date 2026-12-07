//! Accessories: one uniform system for items, equipment, buffs, debuffs, traits and
//! abilities. An accessory is an effect container (see `accessory_definitions`).
//!
//! A character's stat modifiers are *derived* from its accessories after every change
//! (`refresh`), so adding and removing never needs paired undo arithmetic.
//! See marloth-rogue-godot docs/technical/features/gameplay/accessories.md.

use crate::accessory_definitions::{accessory_index, EffectKind, OnDuplicate, Trigger};
use crate::definitions::Definitions;
use crate::error::SimError;
use crate::ids::{take_id, AccessoryId, CharacterId};
use crate::records::{Accessory, Character, World};
use mythic_resourceful::{can_pay, Modifier};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddOutcome {
	Added(AccessoryId),
	/// An existing instance was kept and its remaining time extended (`on_duplicate: extend`).
	Extended(AccessoryId),
	/// An existing instance was kept unchanged (`on_duplicate: ignore`).
	Ignored(AccessoryId),
}

impl AddOutcome {
	/// The instance that now carries the definition.
	pub fn id(self) -> AccessoryId {
		match self {
			AddOutcome::Added(id) | AddOutcome::Extended(id) | AddOutcome::Ignored(id) => id,
		}
	}
}

/// Result of selecting a quick slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotOutcome {
	Equipped(AccessoryId),
	/// The slot is empty (or out of range); nothing changed.
	Empty,
}

/// Activated actions a controller can request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
	Primary,
	Secondary,
}

impl Action {
	fn trigger(self) -> Trigger {
		match self {
			Action::Primary => Trigger::Primary,
			Action::Secondary => Trigger::Secondary,
		}
	}
}

/// Why an activation was refused. A set, so AI can see every blocking reason at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unmet(pub u8);

impl Unmet {
	pub const NO_BODY: Unmet = Unmet(1);
	pub const COOLDOWN: Unmet = Unmet(2);
	pub const COST: Unmet = Unmet(4);
	pub const DEAD: Unmet = Unmet(8);

	pub fn contains(self, other: Unmet) -> bool {
		self.0 & other.0 == other.0
	}

	pub fn is_empty(self) -> bool {
		self.0 == 0
	}

	fn insert(&mut self, other: Unmet) {
		self.0 |= other.0;
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UseOutcome {
	Used { accessory: AccessoryId, effect: usize },
	/// No held accessory has an effect for this action.
	NothingToUse,
	Unmet(Unmet),
}

fn duration_ok(duration: Option<f64>) -> Result<Option<f64>, SimError> {
	match duration {
		Some(d) if !(d.is_finite() && d > 0.0) => Err(SimError::InvalidDuration),
		other => Ok(other),
	}
}

/// Passive modifier effects of every held accessory, sourced by accessory id. Pure.
pub fn derive_modifiers(definitions: &Definitions, accessories: &[Accessory]) -> Vec<Modifier> {
	let mut modifiers = Vec::new();
	for accessory in accessories {
		for effect in &definitions.accessories[accessory.definition].effects {
			if let (Trigger::Passive, EffectKind::Modifier { stat, op, amount }) = (effect.trigger, effect.kind) {
				modifiers.push(Modifier {
					stat,
					op,
					amount,
					source: u64::from(accessory.id.0),
				});
			}
		}
	}
	modifiers
}

/// Re-derive modifiers from accessories, then effective stats, then re-clamp resources.
fn refresh(character: &mut Character, definitions: &Definitions) -> Result<(), SimError> {
	character.modifiers = derive_modifiers(definitions, &character.accessories);
	mythic_resourceful::refresh(&mut character.stats, &definitions.stats, &character.modifiers)?;
	Ok(())
}

/// Apply a one-shot effect kind (addition, removal or activation) to its holder.
fn apply_instant(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	kind: EffectKind,
) -> Result<(), SimError> {
	match kind {
		EffectKind::ModifyResource { resource, amount } => {
			mythic_resourceful::modify_resource(&mut character.stats, &definitions.stats, resource, amount)?;
		}
		EffectKind::AddAccessory { accessory, duration } => {
			add_to_character(character, definitions, next_id, accessory, duration)?;
		}
		// Attacks act on the world; the sim dispatches them after a successful use.
		EffectKind::Melee { .. } | EffectKind::Missile { .. } => {}
		// Passive and tick kinds never reach here (validated at load).
		EffectKind::Modifier { .. } | EffectKind::ResourceRate { .. } => {}
	}
	Ok(())
}

fn effects_with(definitions: &Definitions, definition: usize, trigger: Trigger) -> Vec<EffectKind> {
	definitions.accessories[definition]
		.effects
		.iter()
		.filter(|e| e.trigger == trigger)
		.map(|e| e.kind)
		.collect()
}

/// Add accessory definition `definition` (index) to `character`.
pub fn add_to_character(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	definition: usize,
	duration: Option<f64>,
) -> Result<AddOutcome, SimError> {
	let def = definitions
		.accessories
		.get(definition)
		.ok_or(SimError::UnknownAccessoryDefinition)?;
	let duration = duration_ok(duration)?;
	if def.on_duplicate != OnDuplicate::Stack {
		if let Some(existing) = character.accessories.iter_mut().find(|a| a.definition == definition) {
			if def.on_duplicate == OnDuplicate::Ignore {
				return Ok(AddOutcome::Ignored(existing.id));
			}
			// Extend: the longer remaining time wins; permanent beats any duration.
			existing.remaining = match (existing.remaining, duration) {
				(Some(a), Some(b)) => Some(a.max(b)),
				_ => None,
			};
			return Ok(AddOutcome::Extended(existing.id));
		}
	}
	let id = AccessoryId(take_id(next_id));
	character.accessories.push(Accessory {
		id,
		definition,
		remaining: duration,
		cooldowns: vec![0.0; def.effects.len()],
	});
	refresh(character, definitions)?;
	for kind in effects_with(definitions, definition, Trigger::Addition) {
		apply_instant(character, definitions, next_id, kind)?;
	}
	Ok(AddOutcome::Added(id))
}

/// Remove an accessory instance, re-derive stats, then apply its removal effects.
pub fn remove_from_character(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	accessory: AccessoryId,
) -> Result<(), SimError> {
	let index = character
		.accessories
		.iter()
		.position(|a| a.id == accessory)
		.ok_or(SimError::UnknownAccessory)?;
	let removed = character.accessories.remove(index);
	for slot in character.slots.iter_mut().filter(|s| **s == Some(accessory)) {
		*slot = None;
	}
	if character.equipped == Some(accessory) {
		character.equipped = None;
	}
	refresh(character, definitions)?;
	for kind in effects_with(definitions, removed.definition, Trigger::Removal) {
		apply_instant(character, definitions, next_id, kind)?;
	}
	Ok(())
}

/// Advance one step: expire accessories (with their removal effects), count down
/// cooldowns, and apply tick effects as `rate × dt` (no accumulators).
pub fn update_character(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	dt: f64,
) -> Result<(), SimError> {
	if !(dt.is_finite() && dt >= 0.0) {
		return Err(SimError::InvalidDuration);
	}
	let mut expired = Vec::new();
	for accessory in &mut character.accessories {
		if let Some(remaining) = accessory.remaining.as_mut() {
			*remaining -= dt;
			if *remaining <= 0.0 {
				expired.push(accessory.id);
			}
		}
		for cooldown in &mut accessory.cooldowns {
			*cooldown = (*cooldown - dt).max(0.0);
		}
	}
	for id in expired {
		remove_from_character(character, definitions, next_id, id)?;
	}
	// The dead neither regenerate nor drain.
	if !character.life.is_alive() {
		return Ok(());
	}
	let mut rates = Vec::new();
	for accessory in &character.accessories {
		for effect in &definitions.accessories[accessory.definition].effects {
			if let (Trigger::Tick, EffectKind::ResourceRate { resource, per_second }) = (effect.trigger, effect.kind) {
				rates.push((resource, per_second * dt));
			}
		}
	}
	for (resource, delta) in rates {
		mythic_resourceful::modify_resource(&mut character.stats, &definitions.stats, resource, delta)?;
	}
	Ok(())
}

/// What a character wields by default: its first slotted accessory, else (AI, no
/// slots) its first held activatable accessory (Unreal `initializeCharacterAccessories`).
pub fn default_equipped(character: &Character, definitions: &Definitions) -> Option<AccessoryId> {
	character.slots.iter().flatten().next().copied().or_else(|| {
		character
			.accessories
			.iter()
			.find(|a| definitions.accessories[a.definition].is_activatable())
			.map(|a| a.id)
	})
}

/// The first effect of the equipped accessory for `action`: (accessory index, effect index).
fn equipped_effect(character: &Character, definitions: &Definitions, action: Action) -> Option<(usize, usize)> {
	let equipped = character.equipped?;
	let index = character.accessories.iter().position(|a| a.id == equipped)?;
	let trigger = action.trigger();
	definitions.accessories[character.accessories[index].definition]
		.effects
		.iter()
		.position(|e| e.trigger == trigger)
		.map(|effect| (index, effect))
}

/// Use the equipped accessory's effect for `action`: check life, body, cooldown and
/// cost together, then pay, start the cooldown, and apply the effect to the holder.
/// Attack kinds (`melee`, `missile`) act on the world; the sim dispatches them.
pub fn use_on_character(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	action: Action,
	has_body: bool,
) -> Result<UseOutcome, SimError> {
	let Some((index, effect_index)) = equipped_effect(character, definitions, action) else {
		return Ok(UseOutcome::NothingToUse);
	};
	let accessory = &character.accessories[index];
	let effect = definitions.accessories[accessory.definition].effects[effect_index].clone();
	let accessory_id = accessory.id;
	let mut unmet = Unmet::default();
	if !character.life.is_alive() {
		unmet.insert(Unmet::DEAD);
	}
	if !has_body {
		unmet.insert(Unmet::NO_BODY);
	}
	if accessory.cooldowns[effect_index] > 0.0 {
		unmet.insert(Unmet::COOLDOWN);
	}
	if !can_pay(&character.stats, &definitions.stats, &effect.cost)? {
		unmet.insert(Unmet::COST);
	}
	if !unmet.is_empty() {
		return Ok(UseOutcome::Unmet(unmet));
	}
	mythic_resourceful::pay(&mut character.stats, &definitions.stats, &effect.cost)?;
	character.accessories[index].cooldowns[effect_index] = effect.cooldown;
	apply_instant(character, definitions, next_id, effect.kind)?;
	Ok(UseOutcome::Used {
		accessory: accessory_id,
		effect: effect_index,
	})
}

/// Equip quick slot `slot` (0-based). An empty or out-of-range slot changes nothing.
pub fn select_slot(character: &mut Character, slot: usize) -> SlotOutcome {
	match character.slots.get(slot).copied().flatten() {
		Some(id) => {
			character.equipped = Some(id);
			SlotOutcome::Equipped(id)
		}
		None => SlotOutcome::Empty,
	}
}

/// Equip any held accessory that has a `primary` or `secondary` effect (AI wielding).
pub fn equip(character: &mut Character, definitions: &Definitions, accessory: AccessoryId) -> Result<(), SimError> {
	let held = character
		.accessories
		.iter()
		.find(|a| a.id == accessory)
		.ok_or(SimError::UnknownAccessory)?;
	if !definitions.accessories[held.definition].is_activatable() {
		return Err(SimError::NotActivatable);
	}
	character.equipped = Some(accessory);
	Ok(())
}

// ---- World-level wrappers (look up the character by id) ----

fn split(world: &mut World, character: CharacterId) -> Result<(&mut Character, &mut u32), SimError> {
	let World { characters, ids, .. } = world;
	let character = characters
		.iter_mut()
		.find(|c| c.id == character)
		.ok_or(SimError::UnknownCharacter)?;
	Ok((character, &mut ids.next_accessory))
}

pub fn add_accessory(
	world: &mut World,
	definitions: &Definitions,
	character: CharacterId,
	definition_id: &str,
	duration: Option<f64>,
) -> Result<AddOutcome, SimError> {
	let definition =
		accessory_index(&definitions.accessories, definition_id).ok_or(SimError::UnknownAccessoryDefinition)?;
	let (character, next_id) = split(world, character)?;
	add_to_character(character, definitions, next_id, definition, duration)
}

pub fn remove_accessory(
	world: &mut World,
	definitions: &Definitions,
	character: CharacterId,
	accessory: AccessoryId,
) -> Result<(), SimError> {
	let (character, next_id) = split(world, character)?;
	remove_from_character(character, definitions, next_id, accessory)
}

pub fn use_ability(
	world: &mut World,
	definitions: &Definitions,
	character: CharacterId,
	action: Action,
	has_body: bool,
) -> Result<UseOutcome, SimError> {
	let (character, next_id) = split(world, character)?;
	use_on_character(character, definitions, next_id, action, has_body)
}

/// Update every character (with or without a body). Returns per-character failures.
pub fn update_all(world: &mut World, definitions: &Definitions, dt: f64) -> Vec<(CharacterId, SimError)> {
	let World { characters, ids, .. } = world;
	characters
		.iter_mut()
		.filter_map(|c| {
			update_character(c, definitions, &mut ids.next_accessory, dt)
				.err()
				.map(|e| (c.id, e))
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::definitions::{load_definitions, shipped_definitions, DataDocument};
	use crate::lifecycle::create_character;
	use crate::locomotion::LocomotionParams;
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
				bytes: include_bytes!("../fixtures/marloth/stats.json"),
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
		world.characters[0].life = crate::records::Life::Dead { respawn_in: None };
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
}
