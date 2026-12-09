//! Accessory definitions (`data/accessories.json`): parsing and validation.
//!
//! An accessory is an effect container. Each effect has one trigger and one kind;
//! kinds are a closed set applied by pure functions in `mythic_accessories`.
//! See docs/features/accessories.md.

use crate::damage_types::{damage_type_id, DamagePart, DamageParts, DamageTypeDefinition, MAX_DAMAGE_PARTS};
use crate::action_categories::{action_category_id, ActionCategoryDefinition, ActionCategoryId};
use crate::skills::SkillsDefinition;
use crate::tags::{tag_id, TagId, TagList};
use mythic_data::DefinitionError;
use mythic_resourceful::{stat_id, Cost, ModifierOp, StatId, StatKind, StatRegistry};
use serde::Deserialize;

pub const ACCESSORIES_DOCUMENT: &str = "accessories";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
	/// Always on while the accessory is held (stat modifiers).
	Passive,
	/// Every sim step, scaled by dt.
	Tick,
	/// Once when the accessory is added.
	Addition,
	/// Once when the accessory is removed (including expiry).
	Removal,
	/// When the holder uses its primary action.
	Primary,
	/// When the holder uses its secondary action.
	Secondary,
}

impl Trigger {
	pub fn is_activated(self) -> bool {
		matches!(self, Trigger::Primary | Trigger::Secondary)
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EffectKind {
	Modifier { stat: StatId, op: ModifierOp, amount: f64 },
	ResourceRate { resource: StatId, per_second: f64 },
	ModifyResource { resource: StatId, amount: f64 },
	/// `accessory` indexes `Definitions.accessories`; `None` duration = permanent.
	AddAccessory { accessory: usize, duration: Option<f64> },
	/// Strike everything in a sphere of radius `range / 2` centred `range / 2` ahead
	/// of the holder's head (Unreal `meleeAttack`); or, with an `arc` (radians, horizontal,
	/// centred on the aim's heading), a slash striking every body within `range` of the
	/// head whose capsule reaches into that sector. Hits resolve through physics services.
	/// `damages`: the typed parts each struck body takes.
	Melee { damages: DamageParts, range: f32, arc: Option<f32> },
	/// Launch a missile along the aim (raised by `pitch` radians) at `speed` m/s that flies at
	/// most `range` m, falling at `gravity` m/s², dealing `damages` to the body it hits; with a
	/// `blast` it detonates instead (on a body hit, at `fuse` end, or when its range is spent),
	/// resting where it lands meanwhile. See docs/features/hazards.md.
	Missile {
		damages: DamageParts,
		speed: f32,
		range: f32,
		pitch: f32,
		gravity: f32,
		fuse: Option<f32>,
		blast: Option<Blast>,
	},
	/// Tick: deal `damages` every `interval` s (the first one interval after it is gained),
	/// through the damage pipeline, credited to whoever applied the accessory.
	Damage { damages: DamageParts, interval: f64 },
	/// Place a hazard zone of `radius` m for `duration` s at `place`; every step it re-adds
	/// accessory `status` for `refresh` s to each living character inside meeting the
	/// effect's conditions (judged from its owner).
	Zone {
		radius: f32,
		duration: f64,
		status: usize,
		refresh: f64,
		place: ZonePlace,
	},
	/// Passive: while held (and its conditions met), the holder is hidden from enemies'
	/// AI perception (Kotlin `invisible`, Unreal `Tag_Actor_Invisible_To_Enemies`).
	Hidden,
	/// Summon an AI character of definition `character` (indexes `Definitions.characters`)
	/// `range` m in front of the user, its master, for `duration` s (Kotlin `summon` with
	/// `spawnsCharacter`; Unreal `USummonEffect`). See docs/features/summons.md.
	Summon { character: usize, duration: f64, range: f32 },
	/// Stand a box obstacle of `size` (width, height, depth, m) on the ground `range` m in
	/// front of the user, facing it, for `duration` s (Kotlin's ice wall).
	Obstacle { size: [f32; 3], duration: f64, range: f32 },
}

/// A missile's detonation: every living body within `radius` m takes its damage scaled by
/// `falloff^(distance / radius)` (`falloff` is the fraction dealt at the edge).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blast {
	pub radius: f32,
	pub falloff: f32,
}

/// Where a `zone` effect places its zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ZonePlace {
	/// At the user's feet.
	Holder,
	/// Where a ray along the user's aim within `range` m first hits (its end on a miss).
	Aim { range: f32 },
	/// At the AI user's chosen target's feet.
	Target,
}

impl EffectKind {
	/// Reach of an attack kind, m; `None` for kinds that do not hit others.
	pub fn attack_range(self) -> Option<f32> {
		match self {
			EffectKind::Melee { range, .. } | EffectKind::Missile { range, .. } => Some(range),
			_ => None,
		}
	}
}

#[derive(Clone, Debug, PartialEq)]
pub struct EffectDefinition {
	pub trigger: Trigger,
	pub kind: EffectKind,
	/// Paid on activation (activated triggers only).
	pub cost: Vec<Cost>,
	/// Seconds before the effect can be activated again (activated triggers only).
	pub cooldown: f64,
	/// Skills (attributes the `skills` document declares) whose holder's levels scale the
	/// kind's damage, resource amount or duration ([`crate::skills::SkillScaling`]).
	/// Empty: unscaled.
	pub skills: Vec<StatId>,
	/// Who receives the effect (`modify_resource` / `add_accessory`; others: `Holder`).
	pub recipient: Recipient,
	/// Every recipient must meet all of these, or it is skipped. On a passive `modifier` or
	/// `hidden` effect they are tested on the holder: the effect counts only while they hold.
	pub conditions: Vec<EffectCondition>,
	/// The cooldown does not count down while the holder has any of these tags (Kotlin
	/// `cooldownDelayEffect`): e.g. invisibility waits until its `invisible` status ends.
	pub cooldown_paused_by: Vec<TagId>,
}

/// Who receives an effect (Unreal `EffectRecipient`; see docs/features/accessories.md,
/// "Recipients and conditions").
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Recipient {
	/// The holder (Unreal `self` / `none`).
	#[default]
	Holder,
	/// The first character along the user's aim within `range` m; or the user's chosen
	/// target (AI) when it is within `range` (Kotlin's raycast heal; Unreal `targetActor`).
	Raycast { range: f32 },
	/// Every character whose body is within `range` m of the user's body, the user included
	/// (activated triggers only).
	Area { range: f32 },
}

/// How a recipient relates to the effect's user (a set; see `RelationSet`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
	/// The user itself.
	Itself,
	/// Same or allied faction (not the user).
	Ally,
	Neutral,
	Enemy,
}

/// A set of `Relation`s.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RelationSet(pub u8);

impl RelationSet {
	fn bit(relation: Relation) -> u8 {
		match relation {
			Relation::Itself => 1,
			Relation::Ally => 2,
			Relation::Neutral => 4,
			Relation::Enemy => 8,
		}
	}

	pub fn of(relations: &[Relation]) -> Self {
		RelationSet(relations.iter().fold(0, |bits, &r| bits | Self::bit(r)))
	}

	pub fn contains(self, relation: Relation) -> bool {
		self.0 & Self::bit(relation) != 0
	}
}

/// How a `tags` condition matches its list (Unreal `CollectionConditionFunction`, plus any).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagMode {
	/// Has every listed tag.
	All,
	/// Has at least one.
	Any,
	/// Has none of them.
	None,
}

/// A per-effect condition on each recipient (Unreal `UEffectCondition`). More kinds
/// (movement…) are added as variants.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EffectCondition {
	/// The recipient's relation to the user is one of `is`.
	Relationship { is: RelationSet },
	/// The recipient's tags (granted by its held accessories) match `tags` by `mode`
	/// (Unreal `UTagCondition`).
	Tags { tags: TagList, mode: TagMode },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnDuplicate {
	/// Keep one instance; its remaining time becomes the longer of the two (permanent wins).
	Extend,
	/// Add another instance.
	Stack,
	/// Keep the existing instance unchanged.
	Ignore,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AccessoryDefinition {
	pub id: String,
	/// Tags its holder has while holding it (counted per held instance; see `crate::tags`).
	pub tags: Vec<TagId>,
	/// Removed when its holder uses any other accessory (Kotlin `removeOnUseAny`).
	pub expires_on_use: bool,
	/// The action category whose buttons use it (players); `None`: players can't use it
	/// (AI can still use its attacks). Only on activatable accessories.
	pub category: Option<ActionCategoryId>,
	pub on_duplicate: OnDuplicate,
	pub effects: Vec<EffectDefinition>,
}

impl AccessoryDefinition {
	/// Has a `primary` or `secondary` effect, so it can be equipped and used.
	pub fn is_activatable(&self) -> bool {
		self.effects.iter().any(|e| e.trigger.is_activated())
	}
}

pub fn accessory_index(accessories: &[AccessoryDefinition], id: &str) -> Option<usize> {
	accessories.iter().position(|a| a.id == id)
}

// ---- Raw JSON ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDocument {
	accessories: Vec<RawAccessory>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAccessory {
	id: String,
	#[serde(default)]
	tags: Vec<String>,
	category: Option<String>,
	#[serde(default)]
	expires_on_use: bool,
	on_duplicate: Option<String>,
	#[serde(default)]
	effects: Vec<RawEffect>,
	#[allow(dead_code)]
	description: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEffect {
	trigger: String,
	kind: String,
	stat: Option<String>,
	op: Option<String>,
	amount: Option<f64>,
	resource: Option<String>,
	per_second: Option<f64>,
	accessory: Option<String>,
	duration: Option<f64>,
	damages: Option<Vec<RawDamagePart>>,
	range: Option<f32>,
	speed: Option<f32>,
	/// Melee slash arc, degrees.
	arc: Option<f32>,
	#[serde(default)]
	cost: Vec<RawCost>,
	cooldown: Option<f64>,
	#[serde(default)]
	skills: Vec<String>,
	recipient: Option<String>,
	#[serde(default)]
	conditions: Vec<RawCondition>,
	#[serde(default)]
	cooldown_paused_by: Vec<String>,
	interval: Option<f64>,
	radius: Option<f32>,
	status: Option<String>,
	refresh: Option<f64>,
	place: Option<String>,
	pitch: Option<f32>,
	gravity: Option<f32>,
	fuse: Option<f32>,
	blast_radius: Option<f32>,
	falloff: Option<f32>,
	character: Option<String>,
	size: Option<[f32; 3]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCondition {
	kind: String,
	#[serde(default)]
	is: Vec<String>,
	#[serde(default)]
	tags: Vec<String>,
	mode: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDamagePart {
	#[serde(rename = "type")]
	damage_type: String,
	amount: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCost {
	resource: String,
	amount: f64,
}

fn error(message: impl Into<String>) -> DefinitionError {
	DefinitionError {
		document: ACCESSORIES_DOCUMENT.to_string(),
		message: message.into(),
	}
}

fn parse_trigger(value: &str) -> Option<Trigger> {
	Some(match value {
		"passive" => Trigger::Passive,
		"tick" => Trigger::Tick,
		"addition" => Trigger::Addition,
		"removal" => Trigger::Removal,
		"primary" => Trigger::Primary,
		"secondary" => Trigger::Secondary,
		_ => return None,
	})
}

/// Context for messages: `accessory 'x' effect 0`.
struct Where<'a> {
	accessory: &'a str,
	effect: usize,
}

impl Where<'_> {
	fn err(&self, message: impl std::fmt::Display) -> DefinitionError {
		error(format!("accessory '{}' effect {}: {message}", self.accessory, self.effect))
	}
}

fn required<T: Clone>(at: &Where, field: &str, value: &Option<T>) -> Result<T, DefinitionError> {
	value.clone().ok_or_else(|| at.err(format!("missing '{field}'")))
}

fn finite(at: &Where, field: &str, value: f64) -> Result<f64, DefinitionError> {
	if value.is_finite() {
		Ok(value)
	} else {
		Err(at.err(format!("'{field}' must be finite")))
	}
}

fn non_negative(at: &Where, field: &str, value: f64) -> Result<f64, DefinitionError> {
	let value = finite(at, field, value)?;
	if value < 0.0 {
		return Err(at.err(format!("'{field}' must not be negative")));
	}
	Ok(value)
}

fn positive(at: &Where, field: &str, value: f64) -> Result<f64, DefinitionError> {
	let value = finite(at, field, value)?;
	if value <= 0.0 {
		return Err(at.err(format!("'{field}' must be positive")));
	}
	Ok(value)
}

fn positive_f32(at: &Where, field: &str, value: &Option<f32>) -> Result<f32, DefinitionError> {
	Ok(positive(at, field, f64::from(required(at, field, value)?))? as f32)
}

fn stat_of_kind(
	at: &Where,
	registry: &StatRegistry,
	key: &str,
	want_resource: bool,
) -> Result<StatId, DefinitionError> {
	let id = stat_id(registry, key).ok_or_else(|| at.err(format!("unknown stat '{key}'")))?;
	let is_resource = matches!(registry.definitions[id.index()].kind, StatKind::Resource { .. });
	if is_resource != want_resource {
		let expected = if want_resource { "a resource" } else { "an attribute" };
		return Err(at.err(format!("'{key}' is not {expected}")));
	}
	Ok(id)
}

/// Fields each kind accepts (others must be absent, so typos and misplaced fields fail).
fn check_fields(at: &Where, raw: &RawEffect, allowed: &[&str]) -> Result<(), DefinitionError> {
	let present = [
		("stat", raw.stat.is_some()),
		("op", raw.op.is_some()),
		("amount", raw.amount.is_some()),
		("resource", raw.resource.is_some()),
		("per_second", raw.per_second.is_some()),
		("accessory", raw.accessory.is_some()),
		("duration", raw.duration.is_some()),
		("damages", raw.damages.is_some()),
		("range", raw.range.is_some()),
		("speed", raw.speed.is_some()),
		("arc", raw.arc.is_some()),
		("interval", raw.interval.is_some()),
		("radius", raw.radius.is_some()),
		("status", raw.status.is_some()),
		("refresh", raw.refresh.is_some()),
		("place", raw.place.is_some()),
		("pitch", raw.pitch.is_some()),
		("gravity", raw.gravity.is_some()),
		("fuse", raw.fuse.is_some()),
		("blast_radius", raw.blast_radius.is_some()),
		("falloff", raw.falloff.is_some()),
		("character", raw.character.is_some()),
		("size", raw.size.is_some()),
	];
	for (field, is_present) in present {
		if is_present && !allowed.contains(&field) {
			return Err(at.err(format!("kind '{}' does not take '{field}'", raw.kind)));
		}
	}
	Ok(())
}

/// An attack's `damages`: 1..=`MAX_DAMAGE_PARTS` parts of known, distinct types with
/// positive amounts.
fn parse_damages(
	at: &Where,
	raw: &Option<Vec<RawDamagePart>>,
	types: &[DamageTypeDefinition],
) -> Result<DamageParts, DefinitionError> {
	let Some(raw) = raw else {
		return Err(at.err("missing 'damages'"));
	};
	if raw.is_empty() || raw.len() > MAX_DAMAGE_PARTS {
		return Err(at.err(format!("'damages' must have 1 to {MAX_DAMAGE_PARTS} parts")));
	}
	let mut parts: Vec<DamagePart> = Vec::with_capacity(raw.len());
	for part in raw {
		let damage_type = damage_type_id(types, &part.damage_type)
			.ok_or_else(|| at.err(format!("unknown damage type '{}'", part.damage_type)))?;
		if parts.iter().any(|p| p.damage_type == Some(damage_type)) {
			return Err(at.err(format!("damage type '{}' appears more than once", part.damage_type)));
		}
		parts.push(DamagePart {
			damage_type: Some(damage_type),
			amount: positive(at, "damages.amount", part.amount)?,
		});
	}
	Ok(DamageParts::from_slice(&parts).expect("part count checked"))
}

/// Ids effects may name: accessories, granted tags and characters (document order).
#[derive(Clone, Copy)]
struct Names<'a> {
	accessories: &'a [String],
	tags: &'a [String],
	characters: &'a [String],
}

fn parse_effect(
	at: &Where,
	raw: &RawEffect,
	registry: &StatRegistry,
	types: &[DamageTypeDefinition],
	skills: &SkillsDefinition,
	names: &Names,
) -> Result<EffectDefinition, DefinitionError> {
	let Names {
		accessories: ids,
		tags: tag_names,
		characters: character_ids,
	} = *names;
	let trigger = parse_trigger(&raw.trigger).ok_or_else(|| at.err(format!("unknown trigger '{}'", raw.trigger)))?;
	let (kind, allowed_triggers): (EffectKind, &[Trigger]) = match raw.kind.as_str() {
		"modifier" => {
			check_fields(at, raw, &["stat", "op", "amount"])?;
			let op = match required(at, "op", &raw.op)?.as_str() {
				"add" => ModifierOp::Add,
				"percent" => ModifierOp::Percent,
				other => return Err(at.err(format!("unknown op '{other}' (expected add or percent)"))),
			};
			(
				EffectKind::Modifier {
					stat: stat_of_kind(at, registry, &required(at, "stat", &raw.stat)?, false)?,
					op,
					amount: finite(at, "amount", required(at, "amount", &raw.amount)?)?,
				},
				&[Trigger::Passive],
			)
		}
		"hidden" => {
			check_fields(at, raw, &[])?;
			(EffectKind::Hidden, &[Trigger::Passive])
		}
		"resource_rate" => {
			check_fields(at, raw, &["resource", "per_second"])?;
			(
				EffectKind::ResourceRate {
					resource: stat_of_kind(at, registry, &required(at, "resource", &raw.resource)?, true)?,
					per_second: finite(at, "per_second", required(at, "per_second", &raw.per_second)?)?,
				},
				&[Trigger::Tick],
			)
		}
		"modify_resource" => {
			check_fields(at, raw, if targets_others(raw) { &["resource", "amount", "range"] } else { &["resource", "amount"] })?;
			(
				EffectKind::ModifyResource {
					resource: stat_of_kind(at, registry, &required(at, "resource", &raw.resource)?, true)?,
					amount: finite(at, "amount", required(at, "amount", &raw.amount)?)?,
				},
				&[Trigger::Addition, Trigger::Removal, Trigger::Primary, Trigger::Secondary],
			)
		}
		"add_accessory" => {
			check_fields(
				at,
				raw,
				if targets_others(raw) { &["accessory", "duration", "range"] } else { &["accessory", "duration"] },
			)?;
			let target = required(at, "accessory", &raw.accessory)?;
			let accessory = ids
				.iter()
				.position(|id| *id == target)
				.ok_or_else(|| at.err(format!("unknown accessory '{target}'")))?;
			let duration = match raw.duration {
				Some(d) => {
					let d = finite(at, "duration", d)?;
					if d <= 0.0 {
						return Err(at.err("'duration' must be positive (omit it for permanent)"));
					}
					Some(d)
				}
				None => None,
			};
			(
				EffectKind::AddAccessory { accessory, duration },
				&[Trigger::Addition, Trigger::Removal, Trigger::Primary, Trigger::Secondary],
			)
		}
		"melee" => {
			check_fields(at, raw, &["damages", "range", "arc"])?;
			let arc = match raw.arc {
				Some(degrees) if !(degrees.is_finite() && degrees > 0.0 && degrees <= 360.0) => {
					return Err(at.err("'arc' must be in (0, 360] degrees"));
				}
				other => other.map(f32::to_radians),
			};
			(
				EffectKind::Melee {
					damages: parse_damages(at, &raw.damages, types)?,
					range: positive_f32(at, "range", &raw.range)?,
					arc,
				},
				&[Trigger::Primary, Trigger::Secondary],
			)
		}
		"missile" => {
			check_fields(
				at,
				raw,
				&["damages", "range", "speed", "pitch", "gravity", "fuse", "blast_radius", "falloff"],
			)?;
			let pitch = match raw.pitch {
				None => 0.0,
				Some(p) if p.is_finite() && (-90.0..=90.0).contains(&p) => p.to_radians(),
				Some(_) => return Err(at.err("'pitch' must be in [-90, 90] degrees")),
			};
			let gravity = match raw.gravity {
				None => 0.0,
				Some(g) => non_negative(at, "gravity", f64::from(g))? as f32,
			};
			let blast = match raw.blast_radius {
				None => {
					if raw.fuse.is_some() || raw.falloff.is_some() {
						return Err(at.err("'fuse' and 'falloff' need a 'blast_radius'"));
					}
					None
				}
				Some(_) => {
					let falloff = match raw.falloff {
						None => 1.0,
						Some(f) if f.is_finite() && (0.0..=1.0).contains(&f) => f,
						Some(_) => return Err(at.err("'falloff' must be in [0, 1]")),
					};
					Some(Blast {
						radius: positive_f32(at, "blast_radius", &raw.blast_radius)?,
						falloff,
					})
				}
			};
			let fuse = match raw.fuse {
				None => None,
				Some(_) => Some(positive_f32(at, "fuse", &raw.fuse)?),
			};
			(
				EffectKind::Missile {
					damages: parse_damages(at, &raw.damages, types)?,
					speed: positive_f32(at, "speed", &raw.speed)?,
					range: positive_f32(at, "range", &raw.range)?,
					pitch,
					gravity,
					fuse,
					blast,
				},
				&[Trigger::Primary, Trigger::Secondary],
			)
		}
		"damage" => {
			check_fields(at, raw, &["damages", "interval"])?;
			(
				EffectKind::Damage {
					damages: parse_damages(at, &raw.damages, types)?,
					interval: positive(at, "interval", required(at, "interval", &raw.interval)?)?,
				},
				&[Trigger::Tick],
			)
		}
		"zone" => {
			check_fields(at, raw, &["radius", "duration", "status", "refresh", "place", "range"])?;
			let target = required(at, "status", &raw.status)?;
			let status = ids
				.iter()
				.position(|id| *id == target)
				.ok_or_else(|| at.err(format!("unknown accessory '{target}'")))?;
			let place = match raw.place.as_deref().unwrap_or("self") {
				"self" => {
					if raw.range.is_some() {
						return Err(at.err("'range' only applies to place 'aim'"));
					}
					ZonePlace::Holder
				}
				"aim" => ZonePlace::Aim {
					range: positive_f32(at, "range", &raw.range)?,
				},
				"target" => {
					if raw.range.is_some() {
						return Err(at.err("'range' only applies to place 'aim'"));
					}
					ZonePlace::Target
				}
				other => return Err(at.err(format!("unknown place '{other}' (expected self, aim or target)"))),
			};
			(
				EffectKind::Zone {
					radius: positive_f32(at, "radius", &raw.radius)?,
					duration: positive(at, "duration", required(at, "duration", &raw.duration)?)?,
					status,
					refresh: positive(at, "refresh", required(at, "refresh", &raw.refresh)?)?,
					place,
				},
				&[Trigger::Primary, Trigger::Secondary],
			)
		}
		"summon" => {
			check_fields(at, raw, &["character", "duration", "range"])?;
			let target = required(at, "character", &raw.character)?;
			let character = character_ids
				.iter()
				.position(|id| *id == target)
				.ok_or_else(|| at.err(format!("unknown character '{target}'")))?;
			(
				EffectKind::Summon {
					character,
					duration: positive(at, "duration", required(at, "duration", &raw.duration)?)?,
					range: positive_f32(at, "range", &raw.range)?,
				},
				&[Trigger::Primary, Trigger::Secondary],
			)
		}
		"obstacle" => {
			check_fields(at, raw, &["size", "duration", "range"])?;
			let size = required(at, "size", &raw.size)?;
			if !size.iter().all(|v| v.is_finite() && *v > 0.0) {
				return Err(at.err("'size' must be three positive numbers (width, height, depth)"));
			}
			(
				EffectKind::Obstacle {
					size,
					duration: positive(at, "duration", required(at, "duration", &raw.duration)?)?,
					range: positive_f32(at, "range", &raw.range)?,
				},
				&[Trigger::Primary, Trigger::Secondary],
			)
		}
		other => return Err(at.err(format!("unknown kind '{other}'"))),
	};
	if !allowed_triggers.contains(&trigger) {
		return Err(at.err(format!("kind '{}' cannot use trigger '{}'", raw.kind, raw.trigger)));
	}
	if !trigger.is_activated() && (!raw.cost.is_empty() || raw.cooldown.is_some()) {
		return Err(at.err("'cost' and 'cooldown' only apply to primary/secondary triggers"));
	}
	let cost = raw
		.cost
		.iter()
		.map(|c| {
			Ok(Cost {
				stat: stat_of_kind(at, registry, &c.resource, true)?,
				amount: non_negative(at, "cost.amount", c.amount)?,
			})
		})
		.collect::<Result<Vec<_>, DefinitionError>>()?;
	let cooldown = non_negative(at, "cooldown", raw.cooldown.unwrap_or(0.0))?;
	let effect_skills = parse_effect_skills(at, raw, &kind, registry, skills)?;
	let recipient = parse_recipient(at, raw, &kind, trigger)?;
	let conditions = parse_conditions(at, raw, &kind, tag_names)?;
	let cooldown_paused_by = parse_listed_tags(at, "cooldown_paused_by", &raw.cooldown_paused_by, tag_names)?;
	if !cooldown_paused_by.is_empty() && !trigger.is_activated() {
		return Err(at.err("'cooldown_paused_by' only applies to primary/secondary triggers"));
	}
	Ok(EffectDefinition {
		trigger,
		kind,
		cost,
		cooldown,
		skills: effect_skills,
		recipient,
		conditions,
		cooldown_paused_by,
	})
}

/// Resolve listed tag names (each must be granted by some accessory, which catches typos).
fn parse_listed_tags(at: &Where, field: &str, names: &[String], tag_names: &[String]) -> Result<Vec<TagId>, DefinitionError> {
	let mut tags = Vec::with_capacity(names.len());
	for name in names {
		let tag = tag_id(tag_names, name)
			.ok_or_else(|| at.err(format!("'{field}': no accessory grants tag '{name}'")))?;
		if tags.contains(&tag) {
			return Err(at.err(format!("'{field}' lists tag '{name}' more than once")));
		}
		tags.push(tag);
	}
	Ok(tags)
}

/// `recipient` names someone other than the holder (so the kind takes a `range`; an
/// unknown recipient is reported by `parse_recipient`).
fn targets_others(raw: &RawEffect) -> bool {
	raw.recipient.as_deref().is_some_and(|r| r != "self")
}

/// Kinds that can go to a recipient other than the holder, and take conditions.
fn takes_recipient(kind: &EffectKind) -> bool {
	matches!(kind, EffectKind::ModifyResource { .. } | EffectKind::AddAccessory { .. })
}

fn parse_recipient(at: &Where, raw: &RawEffect, kind: &EffectKind, trigger: Trigger) -> Result<Recipient, DefinitionError> {
	let Some(name) = raw.recipient.as_deref() else {
		return Ok(Recipient::Holder);
	};
	if !takes_recipient(kind) {
		return Err(at.err(format!("kind '{}' does not take a recipient", raw.kind)));
	}
	let range = || -> Result<f32, DefinitionError> {
		match raw.range {
			Some(r) if r.is_finite() && r > 0.0 => Ok(r),
			_ => Err(at.err(format!("recipient '{name}' needs a positive 'range'"))),
		}
	};
	match name {
		"self" => Ok(Recipient::Holder),
		"raycast" => {
			if !trigger.is_activated() {
				return Err(at.err("recipient 'raycast' only applies to primary/secondary triggers"));
			}
			Ok(Recipient::Raycast { range: range()? })
		}
		"area" => {
			// Addition/removal run inside the accessory runtime, which has no world to search.
			if !trigger.is_activated() {
				return Err(at.err("recipient 'area' only applies to primary/secondary triggers"));
			}
			Ok(Recipient::Area { range: range()? })
		}
		other => Err(at.err(format!("unknown recipient '{other}' (expected self, raycast or area)"))),
	}
}

fn parse_conditions(
	at: &Where,
	raw: &RawEffect,
	kind: &EffectKind,
	tag_names: &[String],
) -> Result<Vec<EffectCondition>, DefinitionError> {
	if raw.conditions.is_empty() {
		return Ok(Vec::new());
	}
	let conditional =
		takes_recipient(kind) || matches!(kind, EffectKind::Modifier { .. } | EffectKind::Hidden | EffectKind::Zone { .. });
	if !conditional {
		return Err(at.err(format!("kind '{}' does not take conditions", raw.kind)));
	}
	raw.conditions
		.iter()
		.map(|condition| match condition.kind.as_str() {
			"relationship" => {
				if condition.is.is_empty() {
					return Err(at.err("condition 'relationship' needs a non-empty 'is'"));
				}
				let relations = condition
					.is
					.iter()
					.map(|r| match r.as_str() {
						"self" => Ok(Relation::Itself),
						"ally" => Ok(Relation::Ally),
						"neutral" => Ok(Relation::Neutral),
						"enemy" => Ok(Relation::Enemy),
						other => Err(at.err(format!(
							"unknown relation '{other}' (expected self, ally, neutral or enemy)"
						))),
					})
					.collect::<Result<Vec<_>, _>>()?;
				Ok(EffectCondition::Relationship {
					is: RelationSet::of(&relations),
				})
			}
			"tags" => {
				let listed = parse_listed_tags(at, "tags", &condition.tags, tag_names)?;
				let tags = TagList::from_slice(&listed).ok_or_else(|| {
					at.err(format!(
						"condition 'tags' needs 1 to {} tags",
						crate::tags::MAX_LISTED_TAGS
					))
				})?;
				let mode = match condition.mode.as_deref().unwrap_or("all") {
					"all" => TagMode::All,
					"any" => TagMode::Any,
					"none" => TagMode::None,
					other => return Err(at.err(format!("unknown tags mode '{other}' (expected all, any or none)"))),
				};
				Ok(EffectCondition::Tags { tags, mode })
			}
			other => Err(at.err(format!("unknown condition kind '{other}' (expected relationship or tags)"))),
		})
		.collect()
}

/// An effect's `skills`: declared skills, each once, on a kind with something to scale
/// (attack damage, a resource amount, or a timed `add_accessory`'s, summon's or obstacle's
/// duration).
fn parse_effect_skills(
	at: &Where,
	raw: &RawEffect,
	kind: &EffectKind,
	registry: &StatRegistry,
	skills: &SkillsDefinition,
) -> Result<Vec<StatId>, DefinitionError> {
	if raw.skills.is_empty() {
		return Ok(Vec::new());
	}
	let scalable = matches!(
		kind,
		EffectKind::Melee { .. }
			| EffectKind::Missile { .. }
			| EffectKind::ModifyResource { .. }
			| EffectKind::AddAccessory { duration: Some(_), .. }
			| EffectKind::Summon { .. }
			| EffectKind::Obstacle { .. }
	);
	if !scalable {
		return Err(at.err(format!("kind '{}' has nothing for skills to scale", raw.kind)));
	}
	let mut list = Vec::with_capacity(raw.skills.len());
	for key in &raw.skills {
		let stat = stat_id(registry, key)
			.filter(|&s| skills.is_skill(s))
			.ok_or_else(|| at.err(format!("unknown skill '{key}'")))?;
		if list.contains(&stat) {
			return Err(at.err(format!("skill '{key}' listed more than once")));
		}
		list.push(stat);
	}
	Ok(list)
}

/// Reject cycles of addition-triggered `add_accessory` (adding would recurse forever).
fn check_addition_cycles(accessories: &[AccessoryDefinition]) -> Result<(), DefinitionError> {
	#[derive(Clone, Copy, PartialEq)]
	enum Mark {
		New,
		Visiting,
		Done,
	}
	fn visit(index: usize, accessories: &[AccessoryDefinition], marks: &mut [Mark]) -> Result<(), DefinitionError> {
		match marks[index] {
			Mark::Done => return Ok(()),
			Mark::Visiting => {
				return Err(error(format!(
					"addition-triggered add_accessory cycle through '{}'",
					accessories[index].id
				)))
			}
			Mark::New => {}
		}
		marks[index] = Mark::Visiting;
		for effect in &accessories[index].effects {
			if let (Trigger::Addition, EffectKind::AddAccessory { accessory, .. }) = (effect.trigger, effect.kind) {
				visit(accessory, accessories, marks)?;
			}
		}
		marks[index] = Mark::Done;
		Ok(())
	}
	let mut marks = vec![Mark::New; accessories.len()];
	for index in 0..accessories.len() {
		visit(index, accessories, &mut marks)?;
	}
	Ok(())
}

pub fn parse_accessories(
	bytes: &[u8],
	registry: &StatRegistry,
	types: &[DamageTypeDefinition],
	skills: &SkillsDefinition,
	categories: &[ActionCategoryDefinition],
	character_ids: &[String],
) -> Result<(Vec<AccessoryDefinition>, Vec<String>), DefinitionError> {
	let raw: RawDocument = serde_json::from_slice(bytes).map_err(|e| error(e.to_string()))?;
	let ids: Vec<String> = raw.accessories.iter().map(|a| a.id.clone()).collect();
	for (i, id) in ids.iter().enumerate() {
		if ids[..i].contains(id) {
			return Err(error(format!("duplicate accessory '{id}'")));
		}
	}
	// Intern every granted tag (first-seen order) before effects resolve tag names.
	let mut tag_names: Vec<String> = Vec::new();
	for accessory in &raw.accessories {
		for (i, tag) in accessory.tags.iter().enumerate() {
			if tag.is_empty() || accessory.tags[..i].contains(tag) {
				return Err(error(format!("accessory '{}': empty or repeated tag '{tag}'", accessory.id)));
			}
			if !tag_names.contains(tag) {
				tag_names.push(tag.clone());
			}
		}
	}
	if tag_names.len() > usize::from(u16::MAX) {
		return Err(error("too many tags"));
	}
	let mut accessories = Vec::with_capacity(raw.accessories.len());
	for accessory in &raw.accessories {
		let on_duplicate = match accessory.on_duplicate.as_deref().unwrap_or("extend") {
			"extend" => OnDuplicate::Extend,
			"stack" => OnDuplicate::Stack,
			"ignore" => OnDuplicate::Ignore,
			other => {
				return Err(error(format!(
					"accessory '{}': unknown on_duplicate '{other}' (expected extend, stack or ignore)",
					accessory.id
				)))
			}
		};
		let effects = accessory
			.effects
			.iter()
			.enumerate()
			.map(|(effect, raw)| {
				parse_effect(
					&Where {
						accessory: &accessory.id,
						effect,
					},
					raw,
					registry,
					types,
					skills,
					&Names {
						accessories: &ids,
						tags: &tag_names,
						characters: character_ids,
					},
				)
			})
			.collect::<Result<Vec<_>, _>>()?;
		let category = match &accessory.category {
			None => None,
			Some(name) => {
				let id = action_category_id(categories, name).ok_or_else(|| {
					error(format!("accessory '{}': unknown action category '{name}'", accessory.id))
				})?;
				if !effects.iter().any(|e| e.trigger.is_activated()) {
					return Err(error(format!(
						"accessory '{}' has a category but nothing to activate (no primary/secondary effect)",
						accessory.id
					)));
				}
				Some(id)
			}
		};
		accessories.push(AccessoryDefinition {
			id: accessory.id.clone(),
			tags: accessory.tags.iter().filter_map(|t| tag_id(&tag_names, t)).collect(),
			expires_on_use: accessory.expires_on_use,
			category,
			on_duplicate,
			effects,
		});
	}
	check_addition_cycles(&accessories)?;
	Ok((accessories, tag_names))
}
