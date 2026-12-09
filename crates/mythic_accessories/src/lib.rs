//! Accessories: one uniform system for items, equipment, buffs, debuffs, traits and
//! abilities. An accessory is an effect container (see `mythic_definitions::accessories`).
//!
//! A character's stat modifiers are *derived* from its accessories after every change
//! (`refresh`), so adding and removing never needs paired undo arithmetic.
//! See docs/features/accessories.md.

use mythic_definitions::accessories::{
	accessory_index, EffectCondition, EffectDefinition, EffectKind, OnDuplicate, Recipient, Relation, TagMode, Trigger,
};
use mythic_definitions::tags::TagCounts;
use mythic_definitions::action_categories::ActionCategoryId;
use mythic_definitions::Definitions;
use mythic_world::error::SimError;
use mythic_ids::{take_id, AccessoryId, CharacterId};
use mythic_world::{Accessory, Character, World};
use mythic_resourceful::{attribute_value, can_pay, Modifier, StatBlock, StatId};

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

/// A use's outcome, plus what was used when it succeeded: the accessory definition and
/// the effect kind exactly as it applies (skill-scaled, attacks amplified), computed before
/// any `expires_on_use` status ended. The sim dispatches with this kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UseResult {
	pub outcome: UseOutcome,
	/// `Some((definition, kind))` when `outcome` is `Used`.
	pub used: Option<(usize, EffectKind)>,
}

impl UseResult {
	fn outcome(outcome: UseOutcome) -> Self {
		Self { outcome, used: None }
	}
}

fn duration_ok(duration: Option<f64>) -> Result<Option<f64>, SimError> {
	match duration {
		Some(d) if !(d.is_finite() && d > 0.0) => Err(SimError::InvalidDuration),
		other => Ok(other),
	}
}

/// The tag counts `accessories` grant: every held instance counts once per tag of its
/// definition, so a tag lasts until the last accessory granting it is removed. Pure.
pub fn derive_tags(definitions: &Definitions, accessories: &[Accessory]) -> TagCounts {
	TagCounts::derive(accessories.iter().map(|a| definitions.accessories[a.definition].tags.as_slice()))
}

/// Passive modifier effects of every accessory `character` holds whose conditions it meets
/// (tested on the holder, using its already-derived `tags`), sourced by accessory id. Pure.
pub fn derive_modifiers(definitions: &Definitions, character: &Character) -> Vec<Modifier> {
	let mut modifiers = Vec::new();
	for accessory in &character.accessories {
		for effect in &definitions.accessories[accessory.definition].effects {
			if let (Trigger::Passive, EffectKind::Modifier { stat, op, amount }) = (effect.trigger, effect.kind) {
				if !conditions_met(character, character, definitions, &effect.conditions) {
					continue;
				}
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

/// Re-derive tags, then (possibly tag-conditional) modifiers from accessories, then
/// effective stats, then re-clamp resources.
fn refresh(character: &mut Character, definitions: &Definitions) -> Result<(), SimError> {
	character.tags = derive_tags(definitions, &character.accessories);
	character.modifiers = derive_modifiers(definitions, character);
	mythic_resourceful::refresh(&mut character.stats, &definitions.stats, &character.modifiers)?;
	Ok(())
}

/// The multiplier an effect's `skills` give a holder with `stats`: the definitions' skill
/// scaling over the holder's effective skill levels (1 for no skills). See
/// docs/features/skills.md.
pub fn skill_multiplier(stats: &StatBlock, definitions: &Definitions, skills: &[StatId]) -> Result<f64, SimError> {
	if skills.is_empty() {
		return Ok(1.0);
	}
	let levels = skills
		.iter()
		.map(|&skill| attribute_value(stats, &definitions.stats, skill))
		.collect::<Result<Vec<f64>, _>>()?;
	Ok(definitions.skills.scaling.multiplier(&levels))
}

/// `kind` with its skill-scaled numbers multiplied: attack damage parts, a
/// `modify_resource` amount, and an `add_accessory`, `summon` or `obstacle` duration. Other
/// kinds are unchanged.
pub fn scale_kind(kind: EffectKind, multiplier: f64) -> EffectKind {
	match kind {
		EffectKind::Melee { damages, range, arc } => EffectKind::Melee {
			damages: damages.scaled(multiplier),
			range,
			arc,
		},
		EffectKind::Missile {
			damages,
			speed,
			range,
			pitch,
			gravity,
			fuse,
			blast,
		} => EffectKind::Missile {
			damages: damages.scaled(multiplier),
			speed,
			range,
			pitch,
			gravity,
			fuse,
			blast,
		},
		EffectKind::ModifyResource { resource, amount } => EffectKind::ModifyResource {
			resource,
			amount: amount * multiplier,
		},
		EffectKind::AddAccessory { accessory, duration } => EffectKind::AddAccessory {
			accessory,
			duration: duration.map(|d| d * multiplier),
		},
		EffectKind::Summon { character, duration, range } => EffectKind::Summon {
			character,
			duration: duration * multiplier,
			range,
		},
		EffectKind::Obstacle { size, duration, range } => EffectKind::Obstacle {
			size,
			duration: duration * multiplier,
			range,
		},
		other => other,
	}
}

/// How much `stats`' holder amplifies its attacks of `damage_type`: `Π (1 + a/100)` over the
/// type's `amplified_by` attributes (untyped: 1). See docs/features/statuses.md.
pub fn amplification(
	stats: &StatBlock,
	definitions: &Definitions,
	damage_type: Option<mythic_definitions::damage_types::DamageTypeId>,
) -> Result<f64, SimError> {
	let Some(damage_type) = damage_type else { return Ok(1.0) };
	let definition = definitions.damage_types.get(damage_type.index()).ok_or(SimError::UnknownDamageType)?;
	let mut factor = 1.0;
	for &stat in &definition.amplified_by {
		factor *= 1.0 + attribute_value(stats, &definitions.stats, stat)? / 100.0;
	}
	Ok(factor.max(0.0))
}

/// An effect's kind as `stats`' holder applies it: skill-scaled, and attack damage
/// amplified per part by the holder's `amplified_by` attributes.
fn scaled(effect: &EffectDefinition, stats: &StatBlock, definitions: &Definitions) -> Result<EffectKind, SimError> {
	let kind = scale_kind(effect.kind, skill_multiplier(stats, definitions, &effect.skills)?);
	let amplify = |damages: mythic_definitions::damage_types::DamageParts| -> Result<_, SimError> {
		// Validate every part's type first so the infallible closure below can't fail.
		for part in damages.iter() {
			amplification(stats, definitions, part.damage_type)?;
		}
		Ok(damages.scaled_each(|part| amplification(stats, definitions, part.damage_type).unwrap_or(1.0)))
	};
	Ok(match kind {
		EffectKind::Melee { damages, range, arc } => EffectKind::Melee {
			damages: amplify(damages)?,
			range,
			arc,
		},
		EffectKind::Missile {
			damages,
			speed,
			range,
			pitch,
			gravity,
			fuse,
			blast,
		} => EffectKind::Missile {
			damages: amplify(damages)?,
			speed,
			range,
			pitch,
			gravity,
			fuse,
			blast,
		},
		other => other,
	})
}

/// Is `character` hidden (from enemies)? It holds a passive `hidden` effect whose conditions
/// it meets. See docs/features/statuses.md.
pub fn is_hidden(character: &Character, definitions: &Definitions) -> bool {
	character.accessories.iter().any(|a| {
		definitions.accessories[a.definition].effects.iter().any(|e| {
			e.trigger == Trigger::Passive
				&& e.kind == EffectKind::Hidden
				&& conditions_met(character, character, definitions, &e.conditions)
		})
	})
}

/// The skill-scaled kind of effect `effect` of accessory definition `definition` as
/// `character` applies it now (the sim dispatches attacks with this).
pub fn scaled_effect_kind(
	character: &Character,
	definitions: &Definitions,
	definition: usize,
	effect: usize,
) -> Result<EffectKind, SimError> {
	let effect = definitions
		.accessories
		.get(definition)
		.and_then(|d| d.effects.get(effect))
		.ok_or(SimError::UnknownAccessoryDefinition)?;
	scaled(effect, &character.stats, definitions)
}

/// How `recipient` relates to `user` (factions; the user itself is `Itself`).
pub fn relation(user: &Character, recipient: &Character, definitions: &Definitions) -> Relation {
	if user.id == recipient.id {
		return Relation::Itself;
	}
	if master_linked(user, recipient) {
		return Relation::Ally;
	}
	match mythic_factions::relationship(&definitions.factions, user.faction, recipient.faction) {
		mythic_factions::Relationship::Ally => Relation::Ally,
		mythic_factions::Relationship::Neutral => Relation::Neutral,
		mythic_factions::Relationship::Enemy => Relation::Enemy,
	}
}

/// Is either the other's master, or do both serve the same master? Master-linked characters
/// are always allies, whatever their factions (docs/features/summons.md).
pub fn master_linked(a: &Character, b: &Character) -> bool {
	a.master == Some(b.id) || b.master == Some(a.id) || (a.master.is_some() && a.master == b.master)
}

/// Does `recipient` meet every one of an effect's `conditions`, used by `user`?
pub fn conditions_met(
	user: &Character,
	recipient: &Character,
	definitions: &Definitions,
	conditions: &[EffectCondition],
) -> bool {
	conditions.iter().all(|condition| match condition {
		EffectCondition::Relationship { is } => is.contains(relation(user, recipient, definitions)),
		EffectCondition::Tags { tags, mode } => {
			let mut has = tags.as_slice().iter().map(|&t| recipient.tags.has(t));
			match mode {
				TagMode::All => has.all(|h| h),
				TagMode::Any => has.any(|h| h),
				TagMode::None => !has.any(|h| h),
			}
		}
	})
}

/// Apply an already skill-scaled one-shot kind to `character` (any recipient). An
/// accessory it adds records `source` (the user, when not the recipient itself).
pub fn apply_effect_kind(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	kind: EffectKind,
	source: Option<CharacterId>,
) -> Result<(), SimError> {
	let source = source.filter(|&s| s != character.id);
	apply_instant_from(character, definitions, next_id, kind, source)
}

/// Apply a one-shot effect kind (addition, removal or activation; already skill-scaled) to
/// its holder. A timed `add_accessory` scaled to no time adds nothing.
fn apply_instant(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	kind: EffectKind,
) -> Result<(), SimError> {
	apply_instant_from(character, definitions, next_id, kind, None)
}

fn apply_instant_from(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	kind: EffectKind,
	source: Option<CharacterId>,
) -> Result<(), SimError> {
	match kind {
		EffectKind::ModifyResource { resource, amount } => {
			mythic_resourceful::modify_resource(&mut character.stats, &definitions.stats, resource, amount)?;
		}
		EffectKind::AddAccessory { accessory, duration } => {
			if duration.is_none_or(|d| d > 0.0) {
				add_sourced(character, definitions, next_id, accessory, duration, source)?;
			}
		}
		// Attacks act on the world; the sim dispatches them after a successful use.
		EffectKind::Melee { .. } | EffectKind::Missile { .. } => {}
		// Passive and tick kinds never reach here (validated at load).
		EffectKind::Modifier { .. } | EffectKind::ResourceRate { .. } | EffectKind::Hidden | EffectKind::Damage { .. } => {}
		// Zones, summons and obstacles act on the world; the sim places them after a
		// successful use.
		EffectKind::Zone { .. } | EffectKind::Summon { .. } | EffectKind::Obstacle { .. } => {}
	}
	Ok(())
}

/// The holder's skill-scaled kinds of `definition`'s effects with `trigger`.
fn effects_with(
	character: &Character,
	definitions: &Definitions,
	definition: usize,
	trigger: Trigger,
) -> Result<Vec<EffectKind>, SimError> {
	definitions.accessories[definition]
		.effects
		.iter()
		.filter(|e| e.trigger == trigger && applies_to_holder(e, character, definitions))
		.map(|e| scaled(e, &character.stats, definitions))
		.collect()
}

/// A holder-recipient effect whose conditions the holder meets (as its own user).
fn applies_to_holder(effect: &EffectDefinition, holder: &Character, definitions: &Definitions) -> bool {
	effect.recipient == Recipient::Holder && conditions_met(holder, holder, definitions, &effect.conditions)
}

/// Add accessory definition `definition` (index) to `character` (self-applied: no source).
pub fn add_to_character(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	definition: usize,
	duration: Option<f64>,
) -> Result<AddOutcome, SimError> {
	add_sourced(character, definitions, next_id, definition, duration, None)
}

/// `add_to_character` recording `source` (who applied it; periodic damage is credited to
/// it). An `extend` duplicate takes the newer source.
pub fn add_sourced(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	definition: usize,
	duration: Option<f64>,
	source: Option<CharacterId>,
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
			existing.source = source;
			return Ok(AddOutcome::Extended(existing.id));
		}
	}
	let id = AccessoryId(take_id(next_id));
	character.accessories.push(Accessory {
		id,
		definition,
		remaining: duration,
		// A periodic `damage` effect's slot is its timer: the first hit is one interval away.
		cooldowns: def
			.effects
			.iter()
			.map(|e| match (e.trigger, e.kind) {
				(Trigger::Tick, EffectKind::Damage { interval, .. }) => interval,
				_ => 0.0,
			})
			.collect(),
		source,
	});
	refresh(character, definitions)?;
	for kind in effects_with(character, definitions, definition, Trigger::Addition)? {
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
	refresh(character, definitions)?;
	for kind in effects_with(character, definitions, removed.definition, Trigger::Removal)? {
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
	let mut due = Vec::new();
	update_character_due(character, definitions, next_id, dt, &mut due)
}

/// Periodic damage that came due this step (a tick `damage` effect's interval elapsed):
/// the sim deals it through the damage pipeline, credited to `source`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DueDamage {
	pub character: CharacterId,
	pub source: Option<CharacterId>,
	pub damages: mythic_definitions::damage_types::DamageParts,
}

/// `update_character`, also collecting periodic damage due into `due`. A tick `damage`
/// effect's timer counts down while its holder lives; each time it passes 0 one hit is due
/// and the timer is reset by adding its interval (the remainder carries over).
pub fn update_character_due(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	dt: f64,
	due: &mut Vec<DueDamage>,
) -> Result<(), SimError> {
	if !(dt.is_finite() && dt >= 0.0) {
		return Err(SimError::InvalidDuration);
	}
	let mut expired = Vec::new();
	let alive = character.life.is_alive();
	let holder = character.id;
	let Character { accessories, tags, .. } = character;
	for accessory in accessories.iter_mut() {
		if let Some(remaining) = accessory.remaining.as_mut() {
			*remaining -= dt;
			if *remaining <= 0.0 {
				expired.push(accessory.id);
			}
		}
		let effects = &definitions.accessories[accessory.definition].effects;
		for (cooldown, effect) in accessory.cooldowns.iter_mut().zip(effects) {
			if let (Trigger::Tick, EffectKind::Damage { damages, interval }) = (effect.trigger, effect.kind) {
				// The dead take no periodic damage, and their timers wait.
				if !alive {
					continue;
				}
				*cooldown -= dt;
				while *cooldown <= 0.0 {
					due.push(DueDamage {
						character: holder,
						source: accessory.source,
						damages,
					});
					*cooldown += interval;
				}
				continue;
			}
			// Paused while the holder has a tag the effect waits on (e.g. its own status).
			if effect.cooldown_paused_by.iter().any(|&t| tags.has(t)) {
				continue;
			}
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

/// The active accessory of `category`: the first held accessory in that category (index
/// into `character.accessories`), so removing it falls back to the next one held.
pub fn active_in_category(
	character: &Character,
	definitions: &Definitions,
	category: ActionCategoryId,
) -> Option<usize> {
	character
		.accessories
		.iter()
		.position(|a| definitions.accessories[a.definition].category == Some(category))
}

/// Use held accessory `index` (into `character.accessories`): its first effect with the
/// action's trigger. Checks life, body, cooldown and cost together, then pays, starts the
/// cooldown, and applies the (skill-scaled) effect to the holder. Attack kinds (`melee`,
/// `missile`) act on the world; the sim dispatches them. No such effect: `NothingToUse`.
pub fn use_accessory(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	index: usize,
	action: Action,
	has_body: bool,
) -> Result<UseOutcome, SimError> {
	use_accessory_result(character, definitions, next_id, index, action, has_body).map(|r| r.outcome)
}

/// `use_accessory`, also returning what was used (`UseResult`). A successful use first
/// computes the effect as it applies, then ends the holder's other `expires_on_use`
/// accessories (their removal effects fire), then applies a holder effect.
pub fn use_accessory_result(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	index: usize,
	action: Action,
	has_body: bool,
) -> Result<UseResult, SimError> {
	let accessory = character.accessories.get(index).ok_or(SimError::UnknownAccessory)?;
	let definition = accessory.definition;
	let trigger = action.trigger();
	let Some(effect_index) = definitions.accessories[accessory.definition]
		.effects
		.iter()
		.position(|e| e.trigger == trigger)
	else {
		return Ok(UseResult::outcome(UseOutcome::NothingToUse));
	};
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
		return Ok(UseResult::outcome(UseOutcome::Unmet(unmet)));
	}
	mythic_resourceful::pay(&mut character.stats, &definitions.stats, &effect.cost)?;
	character.accessories[index].cooldowns[effect_index] = effect.cooldown;
	// As it applies now, before any status this use ends (an attack breaking stealth still
	// counts its stealth bonus).
	let kind = scaled(&effect, &character.stats, definitions)?;
	let to_holder = applies_to_holder(&effect, character, definitions);
	let ending: Vec<AccessoryId> = character
		.accessories
		.iter()
		.filter(|a| a.id != accessory_id && definitions.accessories[a.definition].expires_on_use)
		.map(|a| a.id)
		.collect();
	for id in ending {
		remove_from_character(character, definitions, next_id, id)?;
	}
	// Raycast and area effects reach other characters: the sim dispatches them.
	if to_holder {
		apply_instant(character, definitions, next_id, kind)?;
	}
	Ok(UseResult {
		outcome: UseOutcome::Used {
			accessory: accessory_id,
			effect: effect_index,
		},
		used: Some((definition, kind)),
	})
}

/// A player's category button: use `category`'s active accessory with `action`
/// (`NothingToUse` when the category has none). A use marks the category last used
/// (what the player wields).
pub fn use_category(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	category: ActionCategoryId,
	action: Action,
	has_body: bool,
) -> Result<UseOutcome, SimError> {
	use_category_result(character, definitions, next_id, category, action, has_body).map(|r| r.outcome)
}

/// `use_category`, also returning what was used (`UseResult`).
pub fn use_category_result(
	character: &mut Character,
	definitions: &Definitions,
	next_id: &mut u32,
	category: ActionCategoryId,
	action: Action,
	has_body: bool,
) -> Result<UseResult, SimError> {
	let Some(index) = active_in_category(character, definitions, category) else {
		return Ok(UseResult::outcome(UseOutcome::NothingToUse));
	};
	let result = use_accessory_result(character, definitions, next_id, index, action, has_body)?;
	if matches!(result.outcome, UseOutcome::Used { .. }) {
		character.last_used_category = Some(category);
	}
	Ok(result)
}

/// The accessory a player wields (for the view model): the active accessory of the last
/// used category, else of the first category that has one. Index into
/// `character.accessories`.
pub fn wielded(character: &Character, definitions: &Definitions) -> Option<usize> {
	character
		.last_used_category
		.and_then(|c| active_in_category(character, definitions, c))
		.or_else(|| {
			(0..definitions.action_categories.len())
				.find_map(|c| active_in_category(character, definitions, ActionCategoryId(c as u8)))
		})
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

/// `use_category` by character id.
pub fn use_category_ability(
	world: &mut World,
	definitions: &Definitions,
	character: CharacterId,
	category: ActionCategoryId,
	action: Action,
	has_body: bool,
) -> Result<UseOutcome, SimError> {
	use_category_ability_result(world, definitions, character, category, action, has_body).map(|r| r.outcome)
}

/// `use_category_result` by character id.
pub fn use_category_ability_result(
	world: &mut World,
	definitions: &Definitions,
	character: CharacterId,
	category: ActionCategoryId,
	action: Action,
	has_body: bool,
) -> Result<UseResult, SimError> {
	let (character, next_id) = split(world, character)?;
	use_category_result(character, definitions, next_id, category, action, has_body)
}

/// `use_accessory` on held accessory `accessory` by character id (AI: any held accessory,
/// whatever its category).
pub fn use_held_accessory(
	world: &mut World,
	definitions: &Definitions,
	character: CharacterId,
	accessory: AccessoryId,
	action: Action,
	has_body: bool,
) -> Result<UseOutcome, SimError> {
	use_held_accessory_result(world, definitions, character, accessory, action, has_body).map(|r| r.outcome)
}

/// `use_held_accessory`, also returning what was used (`UseResult`).
pub fn use_held_accessory_result(
	world: &mut World,
	definitions: &Definitions,
	character: CharacterId,
	accessory: AccessoryId,
	action: Action,
	has_body: bool,
) -> Result<UseResult, SimError> {
	let (character, next_id) = split(world, character)?;
	let index = character
		.accessories
		.iter()
		.position(|a| a.id == accessory)
		.ok_or(SimError::UnknownAccessory)?;
	use_accessory_result(character, definitions, next_id, index, action, has_body)
}

/// Update every character (with or without a body). Returns per-character failures.
pub fn update_all(world: &mut World, definitions: &Definitions, dt: f64) -> Vec<(CharacterId, SimError)> {
	update_all_due(world, definitions, dt).0
}

/// `update_all`, also returning the periodic damage that came due (the sim deals it).
pub fn update_all_due(
	world: &mut World,
	definitions: &Definitions,
	dt: f64,
) -> (Vec<(CharacterId, SimError)>, Vec<DueDamage>) {
	let World { characters, ids, .. } = world;
	let mut due = Vec::new();
	let errors = characters
		.iter_mut()
		.filter_map(|c| {
			update_character_due(c, definitions, &mut ids.next_accessory, dt, &mut due)
				.err()
				.map(|e| (c.id, e))
		})
		.collect();
	(errors, due)
}
