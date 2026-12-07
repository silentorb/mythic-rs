//! Accessories: one uniform system for items, equipment, buffs, debuffs, traits and
//! abilities. An accessory is an effect container (see `mythic_definitions::accessories`).
//!
//! A character's stat modifiers are *derived* from its accessories after every change
//! (`refresh`), so adding and removing never needs paired undo arithmetic.
//! See marloth-rogue-godot docs/technical/features/gameplay/accessories.md.

use mythic_definitions::accessories::{accessory_index, EffectKind, OnDuplicate, Trigger};
use mythic_definitions::Definitions;
use mythic_world::error::SimError;
use mythic_ids::{take_id, AccessoryId, CharacterId};
use mythic_world::{Accessory, Character, World};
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
