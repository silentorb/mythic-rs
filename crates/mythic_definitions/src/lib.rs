//! Game data definitions loaded from JSON documents the host supplies (Marloth Rogue: `data/*.json`).
//!
//! The host reads the files and passes their bytes; loading is all-or-nothing.
//! See docs/features/stats-resources.md.

use crate::accessories::{accessory_index, parse_accessories, AccessoryDefinition, ACCESSORIES_DOCUMENT};
use crate::damage_types::{parse_damage_types, DamageTypeDefinition, DAMAGE_TYPES_DOCUMENT};
use crate::action_categories::{parse_action_categories, ActionCategoryDefinition, ACTION_CATEGORIES_DOCUMENT};
use crate::skills::{parse_skills, SkillsDefinition, SKILLS_DOCUMENT};
use mythic_factions::{faction_id, parse_factions, FactionId, Factions, FACTIONS_DOCUMENT};
use mythic_resourceful::{
	build_registry, new_stat_block, stat_id, StatDefinitionInput, StatId, StatKind, StatKindInput,
	StatRegistry,
};
pub mod accessories;
pub mod action_categories;
pub mod damage_types;
pub mod skills;
pub mod tags;

use mythic_ai::{AiProfile, Roaming};
use mythic_data::{definition_error, find_document, DataDocument, DefinitionError};
use serde::Deserialize;
use std::collections::BTreeMap;


pub const STATS_DOCUMENT: &str = "stats";
pub const CHARACTERS_DOCUMENT: &str = "characters";

fn error(document: &str, message: impl Into<String>) -> DefinitionError {
	definition_error(document, message)
}

/// Stat ids the code reads directly; a definition set without them fails to load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoreStats {
	pub walk_speed: StatId,
	pub jump_velocity: StatId,
	pub strafe_speed: StatId,
	pub backward_speed: StatId,
	/// Resource; reaching 0 kills (`mythic_combat`).
	pub health: StatId,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CharacterDefinition {
	pub id: String,
	/// Attribute base values overriding stat defaults.
	pub base_overrides: Vec<(StatId, f64)>,
	/// Initial resource values overriding the default (max, or 0 when unbounded).
	pub resource_overrides: Vec<(StatId, f64)>,
	/// Starting accessories (indexes into `Definitions.accessories`), added permanently.
	pub accessories: Vec<usize>,
	/// Faction (`data/factions.json`); `None` is unaligned (neutral to everyone).
	pub faction: Option<FactionId>,
	/// How the character behaves when an AI controller possesses its body.
	pub ai: AiProfile,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Definitions {
	pub stats: StatRegistry,
	/// `DamageTypeId` indexes this.
	pub damage_types: Vec<DamageTypeDefinition>,
	/// Which attributes are skills, and how effects' skills scale them.
	pub skills: SkillsDefinition,
	/// The game's action buttons, in order (`ActionCategoryId` indexes this).
	pub action_categories: Vec<ActionCategoryDefinition>,
	pub accessories: Vec<AccessoryDefinition>,
	/// Tag names accessories grant (`tags::TagId` indexes this).
	pub tags: Vec<String>,
	pub characters: Vec<CharacterDefinition>,
	pub factions: Factions,
	pub core: CoreStats,
}

pub fn character_definition<'a>(definitions: &'a Definitions, id: &str) -> Option<&'a CharacterDefinition> {
	definitions.characters.iter().find(|c| c.id == id)
}

// ---- Raw JSON shapes ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStatsDocument {
	stats: Vec<RawStat>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStat {
	key: String,
	kind: String,
	default: Option<f64>,
	max: Option<String>,
	#[allow(dead_code)]
	description: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCharactersDocument {
	characters: Vec<RawCharacter>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCharacter {
	id: String,
	#[serde(default)]
	stats: BTreeMap<String, f64>,
	#[serde(default)]
	resources: BTreeMap<String, f64>,
	#[serde(default)]
	accessories: Vec<String>,
	faction: Option<String>,
	ai: Option<RawAiProfile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAiProfile {
	combatant: Option<bool>,
	fearless: Option<bool>,
	sight_range: Option<f32>,
	turn_rate: Option<f32>,
	roaming: Option<String>,
}

fn ai_profile(character: &str, raw: Option<RawAiProfile>) -> Result<AiProfile, DefinitionError> {
	let defaults = AiProfile::default();
	let Some(raw) = raw else { return Ok(defaults) };
	let positive = |name: &str, value: Option<f32>, fallback: f32| match value {
		None => Ok(fallback),
		Some(v) if v.is_finite() && v > 0.0 => Ok(v),
		Some(_) => Err(error(CHARACTERS_DOCUMENT, format!("character '{character}' ai.{name} must be positive"))),
	};
	let roaming = match raw.roaming.as_deref() {
		None => defaults.roaming,
		Some("always") => Roaming::Always,
		Some("when_alerted") => Roaming::WhenAlerted,
		Some("never") => Roaming::Never,
		Some(other) => {
			return Err(error(
				CHARACTERS_DOCUMENT,
				format!("character '{character}' ai.roaming '{other}' is not always, when_alerted or never"),
			))
		}
	};
	Ok(AiProfile {
		roaming,
		combatant: raw.combatant.unwrap_or(defaults.combatant),
		fearless: raw.fearless.unwrap_or(defaults.fearless),
		sight_range: positive("sight_range", raw.sight_range, defaults.sight_range)?,
		turn_rate: positive("turn_rate", raw.turn_rate, defaults.turn_rate)?,
	})
}

fn parse_stats(bytes: &[u8]) -> Result<StatRegistry, DefinitionError> {
	let raw: RawStatsDocument =
		serde_json::from_slice(bytes).map_err(|e| error(STATS_DOCUMENT, e.to_string()))?;
	let mut inputs = Vec::with_capacity(raw.stats.len());
	for stat in raw.stats {
		let kind = match stat.kind.as_str() {
			"attribute" => {
				if stat.max.is_some() {
					return Err(error(STATS_DOCUMENT, format!("attribute '{}' cannot have a max", stat.key)));
				}
				StatKindInput::Attribute {
					default: stat.default.unwrap_or(0.0),
				}
			}
			"resource" => {
				if stat.default.is_some() {
					return Err(error(
						STATS_DOCUMENT,
						format!("resource '{}' cannot have a default (initial values come from characters)", stat.key),
					));
				}
				StatKindInput::Resource { max: stat.max }
			}
			other => {
				return Err(error(
					STATS_DOCUMENT,
					format!("stat '{}' has unknown kind '{other}' (expected attribute or resource)", stat.key),
				))
			}
		};
		inputs.push(StatDefinitionInput { key: stat.key, kind });
	}
	build_registry(inputs).map_err(|e| error(STATS_DOCUMENT, e.to_string()))
}

fn core_stats(registry: &StatRegistry) -> Result<CoreStats, DefinitionError> {
	let attribute = |key: &str| -> Result<StatId, DefinitionError> {
		let id = stat_id(registry, key)
			.ok_or_else(|| error(STATS_DOCUMENT, format!("required stat '{key}' is missing")))?;
		match registry.definitions[id.index()].kind {
			StatKind::Attribute { .. } => Ok(id),
			StatKind::Resource { .. } => Err(error(
				STATS_DOCUMENT,
				format!("required stat '{key}' must be an attribute"),
			)),
		}
	};
	let resource = |key: &str| -> Result<StatId, DefinitionError> {
		let id = stat_id(registry, key)
			.ok_or_else(|| error(STATS_DOCUMENT, format!("required stat '{key}' is missing")))?;
		match registry.definitions[id.index()].kind {
			StatKind::Resource { .. } => Ok(id),
			StatKind::Attribute { .. } => Err(error(
				STATS_DOCUMENT,
				format!("required stat '{key}' must be a resource"),
			)),
		}
	};
	Ok(CoreStats {
		walk_speed: attribute("walk_speed")?,
		jump_velocity: attribute("jump_velocity")?,
		strafe_speed: attribute("strafe_speed")?,
		backward_speed: attribute("backward_speed")?,
		health: resource("health")?,
	})
}

fn resolve_overrides(
	registry: &StatRegistry,
	character: &str,
	values: &BTreeMap<String, f64>,
	want_resource: bool,
) -> Result<Vec<(StatId, f64)>, DefinitionError> {
	values
		.iter()
		.map(|(key, value)| {
			let id = stat_id(registry, key).ok_or_else(|| {
				error(CHARACTERS_DOCUMENT, format!("character '{character}' names unknown stat '{key}'"))
			})?;
			let is_resource = matches!(registry.definitions[id.index()].kind, StatKind::Resource { .. });
			if is_resource != want_resource {
				let (section, expected) = if want_resource {
					("resources", "a resource")
				} else {
					("stats", "an attribute")
				};
				return Err(error(
					CHARACTERS_DOCUMENT,
					format!("character '{character}' {section}: '{key}' is not {expected}"),
				));
			}
			Ok((id, *value))
		})
		.collect()
}

fn parse_characters(
	bytes: &[u8],
	registry: &StatRegistry,
	accessories: &[AccessoryDefinition],
	factions: &Factions,
) -> Result<Vec<CharacterDefinition>, DefinitionError> {
	let raw: RawCharactersDocument =
		serde_json::from_slice(bytes).map_err(|e| error(CHARACTERS_DOCUMENT, e.to_string()))?;
	let mut characters: Vec<CharacterDefinition> = Vec::with_capacity(raw.characters.len());
	for character in raw.characters {
		if characters.iter().any(|c| c.id == character.id) {
			return Err(error(CHARACTERS_DOCUMENT, format!("duplicate character '{}'", character.id)));
		}
		let starting = character
			.accessories
			.iter()
			.map(|id| {
				accessory_index(accessories, id).ok_or_else(|| {
					error(CHARACTERS_DOCUMENT, format!("character '{}' names unknown accessory '{id}'", character.id))
				})
			})
			.collect::<Result<Vec<_>, _>>()?;
		let faction = match &character.faction {
			None => None,
			Some(name) => Some(faction_id(factions, name).ok_or_else(|| {
				error(CHARACTERS_DOCUMENT, format!("character '{}' names unknown faction '{name}'", character.id))
			})?),
		};
		let definition = CharacterDefinition {
			faction,
			ai: ai_profile(&character.id, character.ai)?,
			base_overrides: resolve_overrides(registry, &character.id, &character.stats, false)?,
			resource_overrides: resolve_overrides(registry, &character.id, &character.resources, true)?,
			accessories: starting,
			id: character.id,
		};
		// Validate values (e.g. non-finite) by building the block once.
		new_stat_block(registry, &definition.base_overrides, &definition.resource_overrides)
			.map_err(|e| error(CHARACTERS_DOCUMENT, format!("character '{}': {e}", definition.id)))?;
		characters.push(definition);
	}
	Ok(characters)
}

/// Parse and validate a complete definition set. Unknown document names are rejected.
pub fn load_definitions(documents: &[DataDocument]) -> Result<Definitions, DefinitionError> {
	for doc in documents {
		if ![
			STATS_DOCUMENT,
			DAMAGE_TYPES_DOCUMENT,
			SKILLS_DOCUMENT,
			ACTION_CATEGORIES_DOCUMENT,
			ACCESSORIES_DOCUMENT,
			FACTIONS_DOCUMENT,
			CHARACTERS_DOCUMENT,
		]
		.contains(&doc.name)
		{
			return Err(error(doc.name, "unknown document"));
		}
	}
	let stats = parse_stats(find_document(documents, STATS_DOCUMENT)?)?;
	let core = core_stats(&stats)?;
	let damage_types = parse_damage_types(find_document(documents, DAMAGE_TYPES_DOCUMENT)?, &stats)?;
	let skills = parse_skills(find_document(documents, SKILLS_DOCUMENT)?, &stats)?;
	let action_categories = parse_action_categories(find_document(documents, ACTION_CATEGORIES_DOCUMENT)?)?;
	// Characters name accessories and summon effects name characters: accessories resolve
	// character ids by their order in the document, which `parse_characters` keeps.
	let characters_bytes = find_document(documents, CHARACTERS_DOCUMENT)?;
	let character_ids: Vec<String> = serde_json::from_slice::<RawCharactersDocument>(characters_bytes)
		.map_err(|e| error(CHARACTERS_DOCUMENT, e.to_string()))?
		.characters
		.into_iter()
		.map(|c| c.id)
		.collect();
	let (accessories, tags) = parse_accessories(
		find_document(documents, ACCESSORIES_DOCUMENT)?,
		&stats,
		&damage_types,
		&skills,
		&action_categories,
		&character_ids,
	)?;
	let factions = parse_factions(find_document(documents, FACTIONS_DOCUMENT)?)?;
	let characters = parse_characters(characters_bytes, &stats, &accessories, &factions)?;
	Ok(Definitions {
		stats,
		damage_types,
		skills,
		action_categories,
		accessories,
		tags,
		characters,
		factions,
		core,
	})
}

/// Test fixtures: a snapshot of Marloth Rogue's `data/*.json` (`fixtures/marloth/`). Other
/// crates' tests get them with the `fixtures` feature.
#[cfg(any(test, feature = "fixtures"))]
pub fn shipped_definitions() -> Definitions {
	load_definitions(&shipped_documents()).expect("shipped data must load")
}

#[cfg(any(test, feature = "fixtures"))]
pub fn shipped_documents() -> [DataDocument<'static>; 7] {
	[
		DataDocument {
			name: STATS_DOCUMENT,
			bytes: include_bytes!("../fixtures/marloth/stats.json"),
		},
		DataDocument {
			name: DAMAGE_TYPES_DOCUMENT,
			bytes: include_bytes!("../fixtures/marloth/damage_types.json"),
		},
		DataDocument {
			name: SKILLS_DOCUMENT,
			bytes: include_bytes!("../fixtures/marloth/skills.json"),
		},
		DataDocument {
			name: ACTION_CATEGORIES_DOCUMENT,
			bytes: include_bytes!("../fixtures/marloth/action_categories.json"),
		},
		DataDocument {
			name: ACCESSORIES_DOCUMENT,
			bytes: include_bytes!("../fixtures/marloth/accessories.json"),
		},
		DataDocument {
			name: FACTIONS_DOCUMENT,
			bytes: include_bytes!("../fixtures/marloth/factions.json"),
		},
		DataDocument {
			name: CHARACTERS_DOCUMENT,
			bytes: include_bytes!("../fixtures/marloth/characters.json"),
		},
	]
}

#[cfg(test)]
mod tests {
	use super::*;
	use mythic_resourceful::{attribute_value, resource_max, resource_value};

	const MIN_STATS: &str = r#"{"stats": [
		{"key": "walk_speed", "kind": "attribute", "default": 5.0},
		{"key": "jump_velocity", "kind": "attribute", "default": 4.5},
		{"key": "strafe_speed", "kind": "attribute", "default": 1.0},
		{"key": "backward_speed", "kind": "attribute", "default": 1.0},
		{"key": "armor", "kind": "attribute"},
		{"key": "sk_a", "kind": "attribute"},
		{"key": "sk_b", "kind": "attribute"},
		{"key": "sk_plain", "kind": "attribute"},
		{"key": "hp_max", "kind": "attribute", "default": 10.0},
		{"key": "hp", "kind": "resource", "max": "hp_max"},
		{"key": "health", "kind": "resource", "max": "hp_max"}
	]}"#;

	/// Damage types for `MIN_STATS`: physical (resisted by armor) and fire (unresisted).
	const MIN_DAMAGE_TYPES: &str = r#"{"damage_types": [
		{"id": "physical", "resisted_by": ["armor"]},
		{"id": "fire"}
	]}"#;

	fn load(stats: &str, characters: &str) -> Result<Definitions, DefinitionError> {
		load_with_accessories(stats, r#"{"accessories": []}"#, characters)
	}

	/// Skills for `MIN_STATS`: `sk_a` and `sk_b` (Kotlin's rule).
	const MIN_SKILLS: &str = r#"{"skills": [{"id": "sk_a"}, {"id": "sk_b"}],
		"scaling": {"base_percent": 70, "percent_per_level": 30, "combine": "mean_plus_lowest"}}"#;

	fn load_with_accessories(stats: &str, accessories: &str, characters: &str) -> Result<Definitions, DefinitionError> {
		load_all(stats, MIN_DAMAGE_TYPES, accessories, characters)
	}

	fn load_all(
		stats: &str,
		damage_types: &str,
		accessories: &str,
		characters: &str,
	) -> Result<Definitions, DefinitionError> {
		load_full(stats, damage_types, MIN_SKILLS, accessories, characters)
	}

	fn load_full(
		stats: &str,
		damage_types: &str,
		skills: &str,
		accessories: &str,
		characters: &str,
	) -> Result<Definitions, DefinitionError> {
		load_definitions(&[
			DataDocument {
				name: STATS_DOCUMENT,
				bytes: stats.as_bytes(),
			},
			DataDocument {
				name: DAMAGE_TYPES_DOCUMENT,
				bytes: damage_types.as_bytes(),
			},
			DataDocument {
				name: SKILLS_DOCUMENT,
				bytes: skills.as_bytes(),
			},
			DataDocument {
				name: ACTION_CATEGORIES_DOCUMENT,
				bytes: br#"{"action_categories": [{"id": "hit"}, {"id": "move"}]}"#,
			},
			DataDocument {
				name: ACCESSORIES_DOCUMENT,
				bytes: accessories.as_bytes(),
			},
			DataDocument {
				name: FACTIONS_DOCUMENT,
				bytes: br#"{"factions": ["f"]}"#,
			},
			DataDocument {
				name: CHARACTERS_DOCUMENT,
				bytes: characters.as_bytes(),
			},
		])
	}

	fn err_message(result: Result<Definitions, DefinitionError>) -> String {
		result.expect_err("expected a definition error").to_string()
	}

	#[test]
	fn shipped_data_loads() {
		let defs = shipped_definitions();
		let player = character_definition(&defs, "player").expect("player");
		let wanderer = character_definition(&defs, "wanderer").expect("wanderer");
		let player_block = new_stat_block(&defs.stats, &player.base_overrides, &player.resource_overrides).unwrap();
		assert_eq!(attribute_value(&player_block, &defs.stats, defs.core.walk_speed), Ok(5.0));
		let names = |d: &CharacterDefinition| -> Vec<&str> {
			d.accessories.iter().map(|&i| defs.accessories[i].id.as_str()).collect()
		};
		assert_eq!(names(player), vec!["stamina_regen", "sword", "missile_wand", "dash"]);
		let category = |id: &str| {
			let accessory = &defs.accessories[accessories::accessory_index(&defs.accessories, id).unwrap()];
			accessory.category.map(|c| defs.action_categories[c.index()].id.as_str())
		};
		assert_eq!(
			(category("sword"), category("missile_wand"), category("dash"), category("stamina_regen")),
			(Some("melee"), Some("ranged"), Some("mobility"), None)
		);
		assert_eq!(names(wanderer), vec!["plodding", "claws"]);
		let health = stat_id(&defs.stats, "health").unwrap();
		assert_eq!(resource_value(&player_block, &defs.stats, health), Ok(100.0));
		assert_eq!(resource_max(&player_block, &defs.stats, health), Ok(Some(100.0)));
		let gold = stat_id(&defs.stats, "gold").unwrap();
		assert_eq!(resource_max(&player_block, &defs.stats, gold), Ok(None));
	}

	#[test]
	fn character_overrides_resolve() {
		let defs = load(
			MIN_STATS,
			r#"{"characters": [{"id": "a", "stats": {"hp_max": 20}, "resources": {"hp": 5.5}}]}"#,
		)
		.unwrap();
		let a = character_definition(&defs, "a").unwrap();
		let hp_max = stat_id(&defs.stats, "hp_max").unwrap();
		let hp = stat_id(&defs.stats, "hp").unwrap();
		assert_eq!(a.base_overrides, vec![(hp_max, 20.0)]);
		assert_eq!(a.resource_overrides, vec![(hp, 5.5)]);
	}

	#[test]
	fn invalid_documents_fail_with_context() {
		let ok_chars = r#"{"characters": []}"#;
		assert!(err_message(load("{", ok_chars)).starts_with("stats:"));
		assert!(err_message(load(MIN_STATS, r#"{"characters": [{"id": "a", "speed": 1}]}"#)).starts_with("characters:"));
		assert!(err_message(load(
			r#"{"stats": [{"key": "walk_speed", "kind": "attribute"}, {"key": "walk_speed", "kind": "attribute"}]}"#,
			ok_chars
		))
		.contains("duplicate stat 'walk_speed'"));
		assert!(err_message(load(r#"{"stats": [{"key": "x", "kind": "resource", "max": "nope"}]}"#, ok_chars))
			.contains("unknown max 'nope'"));
		assert!(err_message(load(
			r#"{"stats": [{"key": "a", "kind": "resource"}, {"key": "b", "kind": "resource", "max": "a"}]}"#,
			ok_chars
		))
		.contains("is not an attribute"));
		assert!(err_message(load(r#"{"stats": [{"key": "x", "kind": "thing"}]}"#, ok_chars)).contains("unknown kind"));
		assert!(err_message(load(r#"{"stats": []}"#, ok_chars)).contains("required stat 'walk_speed' is missing"));
		assert!(err_message(load(MIN_STATS, r#"{"characters": [{"id": "a", "stats": {"mana": 1}}]}"#))
			.contains("unknown stat 'mana'"));
		assert!(err_message(load(MIN_STATS, r#"{"characters": [{"id": "a", "stats": {"hp": 1}}]}"#))
			.contains("'hp' is not an attribute"));
		assert!(err_message(load(MIN_STATS, r#"{"characters": [{"id": "a", "resources": {"hp_max": 1}}]}"#))
			.contains("'hp_max' is not a resource"));
		assert!(err_message(load(MIN_STATS, r#"{"characters": [{"id": "a"}, {"id": "a"}]}"#))
			.contains("duplicate character 'a'"));
		// JSON cannot express NaN; out-of-range numbers are rejected by the parser.
		assert!(err_message(load(MIN_STATS, r#"{"characters": [{"id": "a", "stats": {"hp_max": 1e999}}]}"#))
			.starts_with("characters:"));
	}

	#[test]
	fn invalid_accessories_fail_with_context() {
		let chars = r#"{"characters": []}"#;
		let acc = |body: &str| err_message(load_with_accessories(MIN_STATS, body, chars));
		let one = |effect: &str| acc(&format!(r#"{{"accessories": [{{"id": "a", "effects": [{effect}]}}]}}"#));
		assert!(acc(r#"{"accessories": [{"id": "a"}, {"id": "a"}]}"#).contains("duplicate accessory 'a'"));
		assert!(acc(r#"{"accessories": [{"id": "a", "on_duplicate": "merge"}]}"#).contains("unknown on_duplicate"));
		assert!(one(r#"{"trigger": "always", "kind": "modifier"}"#).contains("unknown trigger 'always'"));
		assert!(one(r#"{"trigger": "passive", "kind": "explode"}"#).contains("unknown kind 'explode'"));
		assert!(one(r#"{"trigger": "passive", "kind": "modifier", "stat": "walk_speed", "op": "add"}"#)
			.contains("missing 'amount'"));
		assert!(one(r#"{"trigger": "passive", "kind": "modifier", "stat": "hp", "op": "add", "amount": 1}"#)
			.contains("'hp' is not an attribute"));
		assert!(one(r#"{"trigger": "passive", "kind": "modifier", "stat": "mana", "op": "add", "amount": 1}"#)
			.contains("unknown stat 'mana'"));
		assert!(one(r#"{"trigger": "tick", "kind": "modifier", "stat": "walk_speed", "op": "add", "amount": 1}"#)
			.contains("cannot use trigger 'tick'"));
		assert!(one(r#"{"trigger": "tick", "kind": "resource_rate", "resource": "hp", "per_second": 1, "amount": 2}"#)
			.contains("does not take 'amount'"));
		assert!(one(r#"{"trigger": "tick", "kind": "resource_rate", "resource": "hp", "per_second": 1, "cooldown": 2}"#)
			.contains("only apply to primary/secondary"));
		assert!(one(r#"{"trigger": "primary", "kind": "modify_resource", "resource": "hp", "amount": 1, "cooldown": -1}"#)
			.contains("'cooldown' must not be negative"));
		assert!(one(r#"{"trigger": "primary", "kind": "modify_resource", "resource": "hp", "amount": 1, "cost": [{"resource": "hp", "amount": -2}]}"#)
			.contains("'cost.amount' must not be negative"));
		assert!(one(r#"{"trigger": "primary", "kind": "add_accessory", "accessory": "nope"}"#)
			.contains("unknown accessory 'nope'"));
		assert!(one(r#"{"trigger": "primary", "kind": "add_accessory", "accessory": "a", "duration": 0}"#)
			.contains("'duration' must be positive"));
		assert!(one(r#"{"trigger": "primary", "kind": "melee", "damages": [{"type": "physical", "amount": 0}], "range": 2}"#)
			.contains("'damages.amount' must be positive"));
		assert!(one(r#"{"trigger": "primary", "kind": "melee", "damages": [{"type": "physical", "amount": 5}]}"#).contains("missing 'range'"));
		assert!(one(r#"{"trigger": "primary", "kind": "melee", "range": 2}"#).contains("missing 'damages'"));
		assert!(one(r#"{"trigger": "primary", "kind": "melee", "damage": 5, "range": 2}"#).contains("unknown field `damage`"));
		assert!(one(r#"{"trigger": "primary", "kind": "melee", "damages": [], "range": 2}"#)
			.contains("'damages' must have 1 to 4 parts"));
		assert!(one(r#"{"trigger": "primary", "kind": "melee", "damages": [{"type": "cold", "amount": 1}], "range": 2}"#)
			.contains("unknown damage type 'cold'"));
		assert!(one(r#"{"trigger": "primary", "kind": "melee", "damages": [{"type": "fire", "amount": 1}, {"type": "fire", "amount": 2}], "range": 2}"#)
			.contains("damage type 'fire' appears more than once"));
		assert!(one(r#"{"trigger": "primary", "kind": "modify_resource", "resource": "hp", "amount": 1, "damages": [{"type": "fire", "amount": 2}]}"#)
			.contains("does not take 'damages'"));
		assert!(one(r#"{"trigger": "primary", "kind": "melee", "damages": [{"type": "physical", "amount": 5}], "range": 2, "speed": 3}"#)
			.contains("does not take 'speed'"));
		assert!(one(r#"{"trigger": "primary", "kind": "melee", "damages": [{"type": "physical", "amount": 5}], "range": 2, "arc": 0}"#).contains("'arc'"));
		assert!(one(r#"{"trigger": "primary", "kind": "melee", "damages": [{"type": "physical", "amount": 5}], "range": 2, "arc": 361}"#).contains("'arc'"));
		assert!(one(r#"{"trigger": "primary", "kind": "missile", "damages": [{"type": "physical", "amount": 5}], "range": 2, "speed": 3, "arc": 90}"#)
			.contains("does not take 'arc'"));
		assert!(one(r#"{"trigger": "passive", "kind": "melee", "damages": [{"type": "physical", "amount": 5}], "range": 2}"#)
			.contains("cannot use trigger 'passive'"));
		assert!(one(r#"{"trigger": "secondary", "kind": "missile", "damages": [{"type": "physical", "amount": 5}], "range": 2, "speed": -1}"#)
			.contains("'speed' must be positive"));
		assert!(one(r#"{"trigger": "primary", "kind": "missile", "damages": [{"type": "physical", "amount": 5}], "speed": 3}"#).contains("missing 'range'"));
		assert!(acc(r#"{"accessories": [
			{"id": "a", "effects": [{"trigger": "addition", "kind": "add_accessory", "accessory": "b"}]},
			{"id": "b", "effects": [{"trigger": "addition", "kind": "add_accessory", "accessory": "a"}]}
		]}"#)
		.contains("cycle"));
		// Non-addition add_accessory loops are fine (they cannot recurse within one add).
		assert!(load_with_accessories(
			MIN_STATS,
			r#"{"accessories": [{"id": "a", "effects": [{"trigger": "primary", "kind": "add_accessory", "accessory": "a"}]}]}"#,
			chars
		)
		.is_ok());
		assert!(err_message(load_with_accessories(
			MIN_STATS,
			r#"{"accessories": []}"#,
			r#"{"characters": [{"id": "c", "accessories": ["ghost"]}]}"#
		))
		.contains("unknown accessory 'ghost'"));
	}

	#[test]
	fn typed_damage_parts_load_in_order() {
		let defs = load_with_accessories(
			MIN_STATS,
			r#"{"accessories": [{"id": "g", "effects": [{"trigger": "primary", "kind": "missile",
				"damages": [{"type": "fire", "amount": 30}, {"type": "physical", "amount": 20}], "speed": 30, "range": 10}]}]}"#,
			r#"{"characters": []}"#,
		)
		.unwrap();
		let physical = damage_types::damage_type_id(&defs.damage_types, "physical").unwrap();
		let fire = damage_types::damage_type_id(&defs.damage_types, "fire").unwrap();
		assert_eq!(defs.damage_types[physical.index()].resisted_by, vec![stat_id(&defs.stats, "armor").unwrap()]);
		assert!(defs.damage_types[fire.index()].resisted_by.is_empty());
		let accessories::EffectKind::Missile { damages, .. } = defs.accessories[0].effects[0].kind else {
			panic!("expected a missile");
		};
		let parts: Vec<(Option<damage_types::DamageTypeId>, f64)> =
			damages.iter().map(|p| (p.damage_type, p.amount)).collect();
		assert_eq!(parts, vec![(Some(fire), 30.0), (Some(physical), 20.0)]);
		assert_eq!(damages.total(), 50.0);
	}

	#[test]
	fn invalid_damage_types_fail_with_context() {
		let types = |body: &str| err_message(load_all(MIN_STATS, body, r#"{"accessories": []}"#, r#"{"characters": []}"#));
		assert!(types(r#"{"damage_types": []}"#).contains("at least one damage type"));
		assert!(types(r#"{"damage_types": [{"id": "a"}, {"id": "a"}]}"#).contains("duplicate damage type 'a'"));
		assert!(types(r#"{"damage_types": [{"id": "a", "resisted_by": ["nope"]}]}"#).contains("unknown stat 'nope'"));
		assert!(types(r#"{"damage_types": [{"id": "a", "resisted_by": ["hp"]}]}"#).contains("'hp' is not an attribute"));
		assert!(types(r#"{"damage_types": [{"id": "a", "resisted_by": ["armor", "armor"]}]}"#)
			.contains("lists 'armor' more than once"));
		assert!(types(r#"{"damage_types": [{"id": "a", "resists": []}]}"#).starts_with("damage_types:"));
		// Stats no longer require an "armor": a game names its own resistances.
		let no_armor = MIN_STATS.replace(r#"{"key": "armor", "kind": "attribute"},"#, "");
		assert!(load_all(&no_armor, r#"{"damage_types": [{"id": "a"}]}"#, r#"{"accessories": []}"#, r#"{"characters": []}"#)
			.is_ok());
	}

	#[test]
	fn skills_load_and_scale_by_their_rule() {
		let defs = load_with_accessories(
			MIN_STATS,
			r#"{"accessories": [{"id": "s", "effects": [{"trigger": "primary", "kind": "melee",
				"damages": [{"type": "physical", "amount": 10}], "range": 1, "skills": ["sk_b", "sk_a"]}]}]}"#,
			r#"{"characters": []}"#,
		)
		.unwrap();
		let a = stat_id(&defs.stats, "sk_a").unwrap();
		let b = stat_id(&defs.stats, "sk_b").unwrap();
		assert_eq!(defs.skills.skills, vec![a, b]);
		assert_eq!(defs.skills.scaling.combine, skills::SkillCombine::MeanPlusLowest);
		assert_eq!(defs.accessories[0].effects[0].skills, vec![b, a]);
		// Without `scaling`, skills are the identity.
		let plain = load_full(MIN_STATS, MIN_DAMAGE_TYPES, r#"{"skills": [{"id": "sk_a"}]}"#, r#"{"accessories": []}"#, r#"{"characters": []}"#)
			.unwrap();
		assert_eq!(plain.skills.scaling, skills::SkillScaling::default());
		assert!(load_full(MIN_STATS, MIN_DAMAGE_TYPES, r#"{"skills": []}"#, r#"{"accessories": []}"#, r#"{"characters": []}"#)
			.is_ok());
	}

	#[test]
	fn invalid_skills_fail_with_context() {
		let doc = |body: &str| {
			err_message(load_full(MIN_STATS, MIN_DAMAGE_TYPES, body, r#"{"accessories": []}"#, r#"{"characters": []}"#))
		};
		assert!(doc(r#"{"skills": [{"id": "nope"}]}"#).contains("skill 'nope' is not a stat"));
		assert!(doc(r#"{"skills": [{"id": "hp"}]}"#).contains("skill 'hp' is not an attribute"));
		assert!(doc(r#"{"skills": [{"id": "sk_a"}, {"id": "sk_a"}]}"#).contains("duplicate skill 'sk_a'"));
		assert!(doc(r#"{"skills": [], "scaling": {"combine": "median"}}"#).contains("unknown combine 'median'"));
		assert!(doc(r#"{"skills": [], "scaling": {"base": 1}}"#).starts_with("skills:"));
		assert!(doc(r#"{"skills": [], "scaling": {"base_percent": 1e999}}"#).starts_with("skills:"));
		let chars = r#"{"characters": []}"#;
		let one = |effect: &str| {
			err_message(load_with_accessories(
				MIN_STATS,
				&format!(r#"{{"accessories": [{{"id": "a", "effects": [{effect}]}}]}}"#),
				chars,
			))
		};
		let melee = r#""trigger": "primary", "kind": "melee", "damages": [{"type": "physical", "amount": 1}], "range": 1"#;
		assert!(one(&format!(r#"{{{melee}, "skills": ["sk_plain"]}}"#)).contains("unknown skill 'sk_plain'"));
		assert!(one(&format!(r#"{{{melee}, "skills": ["sk_a", "sk_a"]}}"#)).contains("skill 'sk_a' listed more than once"));
		assert!(one(r#"{"trigger": "passive", "kind": "modifier", "stat": "armor", "op": "add", "amount": 1, "skills": ["sk_a"]}"#)
			.contains("kind 'modifier' has nothing for skills to scale"));
		assert!(one(r#"{"trigger": "tick", "kind": "resource_rate", "resource": "hp", "per_second": 1, "skills": ["sk_a"]}"#)
			.contains("kind 'resource_rate' has nothing for skills to scale"));
		assert!(one(r#"{"trigger": "primary", "kind": "add_accessory", "accessory": "a", "skills": ["sk_a"]}"#)
			.contains("kind 'add_accessory' has nothing for skills to scale"));
		// Timed add_accessory and modify_resource can be scaled.
		assert!(load_with_accessories(
			MIN_STATS,
			r#"{"accessories": [{"id": "a", "effects": [
				{"trigger": "primary", "kind": "add_accessory", "accessory": "a", "duration": 2, "skills": ["sk_a"]},
				{"trigger": "secondary", "kind": "modify_resource", "resource": "hp", "amount": 3, "skills": ["sk_b"]}
			]}]}"#,
			chars
		)
		.is_ok());
	}

	#[test]
	fn recipients_and_conditions_parse() {
		let defs = load_with_accessories(
			MIN_STATS,
			r#"{"accessories": [{"id": "a", "effects": [
				{"trigger": "primary", "kind": "modify_resource", "resource": "hp", "amount": 3},
				{"trigger": "primary", "kind": "modify_resource", "resource": "hp", "amount": 3,
				 "recipient": "raycast", "range": 6, "conditions": [{"kind": "relationship", "is": ["ally", "self"]}]},
				{"trigger": "secondary", "kind": "add_accessory", "accessory": "a", "duration": 2, "recipient": "area", "range": 3},
				{"trigger": "addition", "kind": "modify_resource", "resource": "hp", "amount": 1, "recipient": "self"}
			]}]}"#,
			r#"{"characters": []}"#,
		)
		.unwrap();
		use accessories::{EffectCondition, Recipient, Relation};
		let effects = &defs.accessories[0].effects;
		assert_eq!((effects[0].recipient, effects[0].conditions.len()), (Recipient::Holder, 0));
		assert_eq!(effects[1].recipient, Recipient::Raycast { range: 6.0 });
		let EffectCondition::Relationship { is } = effects[1].conditions[0] else {
			panic!("expected a relationship condition");
		};
		assert!(is.contains(Relation::Ally) && is.contains(Relation::Itself));
		assert!(!is.contains(Relation::Enemy) && !is.contains(Relation::Neutral));
		assert_eq!(effects[2].recipient, Recipient::Area { range: 3.0 });
		assert_eq!(effects[3].recipient, Recipient::Holder);
	}

	#[test]
	fn invalid_recipients_and_conditions_fail_with_context() {
		let chars = r#"{"characters": []}"#;
		let one = |effect: &str| {
			err_message(load_with_accessories(
				MIN_STATS,
				&format!(r#"{{"accessories": [{{"id": "a", "effects": [{effect}]}}]}}"#),
				chars,
			))
		};
		let heal = r#""kind": "modify_resource", "resource": "hp", "amount": 3"#;
		assert!(one(&format!(r#"{{"trigger": "primary", {heal}, "recipient": "beam", "range": 2}}"#)).contains("unknown recipient 'beam'"));
		assert!(one(&format!(r#"{{"trigger": "primary", {heal}, "recipient": "raycast"}}"#)).contains("needs a positive 'range'"));
		assert!(one(&format!(r#"{{"trigger": "primary", {heal}, "recipient": "area", "range": 0}}"#)).contains("needs a positive 'range'"));
		assert!(one(&format!(r#"{{"trigger": "primary", {heal}, "range": 2}}"#)).contains("does not take 'range'"));
		assert!(one(&format!(r#"{{"trigger": "addition", {heal}, "recipient": "raycast", "range": 2}}"#))
			.contains("'raycast' only applies to primary/secondary"));
		assert!(one(&format!(r#"{{"trigger": "removal", {heal}, "recipient": "area", "range": 2}}"#))
			.contains("'area' only applies to primary/secondary"));
		assert!(one(r#"{"trigger": "primary", "kind": "melee", "damages": [{"type": "physical", "amount": 1}], "range": 1, "recipient": "area"}"#)
			.contains("does not take a recipient"));
		assert!(one(&format!(r#"{{"trigger": "primary", {heal}, "conditions": [{{"kind": "tag", "is": ["x"]}}]}}"#))
			.contains("unknown condition kind 'tag'"));
		assert!(one(&format!(r#"{{"trigger": "primary", {heal}, "conditions": [{{"kind": "relationship", "is": ["friend"]}}]}}"#))
			.contains("unknown relation 'friend'"));
		assert!(one(&format!(r#"{{"trigger": "primary", {heal}, "conditions": [{{"kind": "relationship"}}]}}"#))
			.contains("needs a non-empty 'is'"));
		assert!(one(r#"{"trigger": "tick", "kind": "resource_rate", "resource": "hp", "per_second": 1, "conditions": [{"kind": "relationship", "is": ["self"]}]}"#)
			.contains("does not take conditions"));
	}

	#[test]
	fn status_tags_and_switches_parse() {
		let defs = load_with_accessories(
			MIN_STATS,
			r#"{"accessories": [
				{"id": "invisible", "tags": ["invisible", "stealthy"], "expires_on_use": true,
				 "effects": [{"trigger": "passive", "kind": "hidden"}]},
				{"id": "cloak", "tags": ["stealthy"]},
				{"id": "backstab", "effects": [{"trigger": "passive", "kind": "modifier", "stat": "armor", "op": "add", "amount": 100,
					"conditions": [{"kind": "tags", "tags": ["invisible"]}, {"kind": "tags", "tags": ["stealthy", "invisible"], "mode": "any"}]}]},
				{"id": "invisibility", "effects": [{"trigger": "primary", "kind": "add_accessory", "accessory": "invisible", "duration": 5,
					"cooldown": 4, "cooldown_paused_by": ["invisible"]}]}
			]}"#,
			r#"{"characters": []}"#,
		)
		.unwrap();
		use accessories::{accessory_index, EffectCondition, EffectKind, TagMode};
		assert_eq!(defs.tags, vec!["invisible".to_string(), "stealthy".to_string()]);
		let get = |id: &str| &defs.accessories[accessory_index(&defs.accessories, id).unwrap()];
		let (invisible, stealthy) = (tags::TagId(0), tags::TagId(1));
		assert_eq!(get("invisible").tags, vec![invisible, stealthy]);
		assert!(get("invisible").expires_on_use && !get("cloak").expires_on_use);
		assert_eq!(get("invisible").effects[0].kind, EffectKind::Hidden);
		let conditions = &get("backstab").effects[0].conditions;
		let EffectCondition::Tags { tags, mode } = conditions[1] else { panic!("expected a tags condition") };
		assert_eq!((tags.as_slice(), mode), (&[stealthy, invisible][..], TagMode::Any));
		assert!(matches!(conditions[0], EffectCondition::Tags { mode: TagMode::All, .. }));
		assert_eq!(get("invisibility").effects[0].cooldown_paused_by, vec![invisible]);
	}

	#[test]
	fn invalid_status_data_fails_with_context() {
		let chars = r#"{"characters": []}"#;
		let acc = |body: &str| err_message(load_with_accessories(MIN_STATS, body, chars));
		let with_tagged = |effect: &str| {
			acc(&format!(r#"{{"accessories": [{{"id": "s", "tags": ["calm"]}}, {{"id": "a", "effects": [{effect}]}}]}}"#))
		};
		assert!(acc(r#"{"accessories": [{"id": "a", "tags": ["x", "x"]}]}"#).contains("empty or repeated tag 'x'"));
		assert!(with_tagged(r#"{"trigger": "passive", "kind": "modifier", "stat": "armor", "op": "add", "amount": 1, "conditions": [{"kind": "tags", "tags": ["angry"]}]}"#)
			.contains("no accessory grants tag 'angry'"));
		assert!(with_tagged(r#"{"trigger": "passive", "kind": "modifier", "stat": "armor", "op": "add", "amount": 1, "conditions": [{"kind": "tags", "tags": []}]}"#)
			.contains("needs 1 to 8 tags"));
		assert!(with_tagged(r#"{"trigger": "passive", "kind": "hidden", "conditions": [{"kind": "tags", "tags": ["calm"], "mode": "some"}]}"#)
			.contains("unknown tags mode 'some'"));
		assert!(with_tagged(r#"{"trigger": "primary", "kind": "hidden"}"#).contains("cannot use trigger 'primary'"));
		assert!(with_tagged(r#"{"trigger": "passive", "kind": "modifier", "stat": "armor", "op": "add", "amount": 1, "cooldown_paused_by": ["calm"]}"#)
			.contains("'cooldown_paused_by' only applies to primary/secondary"));
		assert!(with_tagged(r#"{"trigger": "primary", "kind": "modify_resource", "resource": "hp", "amount": 1, "cooldown_paused_by": ["nope"]}"#)
			.contains("no accessory grants tag 'nope'"));
		let types = |body: &str| err_message(load_all(MIN_STATS, body, r#"{"accessories": []}"#, chars));
		assert!(types(r#"{"damage_types": [{"id": "a", "amplified_by": ["hp"]}]}"#).contains("'hp' is not an attribute"));
		assert!(types(r#"{"damage_types": [{"id": "a", "amplified_by": ["nope"]}]}"#).contains("unknown stat 'nope'"));
	}

	#[test]
	fn periodic_damage_zones_and_area_missiles_parse() {
		use accessories::{accessory_index, Blast, EffectKind, ZonePlace};
		let defs = load_with_accessories(
			MIN_STATS,
			r#"{"accessories": [
				{"id": "burning", "tags": ["burning"], "effects": [{"trigger": "tick", "kind": "damage",
					"damages": [{"type": "fire", "amount": 4}], "interval": 1}]},
				{"id": "ring", "effects": [
					{"trigger": "primary", "kind": "zone", "radius": 3, "duration": 4, "status": "burning", "refresh": 0.5,
					 "place": "aim", "range": 15, "conditions": [{"kind": "relationship", "is": ["enemy"]}]},
					{"trigger": "secondary", "kind": "zone", "radius": 2, "duration": 1, "status": "burning", "refresh": 0.5}
				]},
				{"id": "grenade", "effects": [{"trigger": "primary", "kind": "missile", "damages": [{"type": "fire", "amount": 30}],
					"speed": 30, "range": 40, "pitch": 36, "gravity": 98, "fuse": 1.5, "blast_radius": 5, "falloff": 0.8}]}
			]}"#,
			r#"{"characters": []}"#,
		)
		.unwrap();
		let get = |id: &str| &defs.accessories[accessory_index(&defs.accessories, id).unwrap()];
		let burning = accessory_index(&defs.accessories, "burning").unwrap();
		assert!(matches!(get("burning").effects[0].kind, EffectKind::Damage { interval, .. } if interval == 1.0));
		let EffectKind::Zone { radius, duration, status, refresh, place } = get("ring").effects[0].kind else {
			panic!("expected a zone");
		};
		assert_eq!((radius, duration, status, refresh, place), (3.0, 4.0, burning, 0.5, ZonePlace::Aim { range: 15.0 }));
		assert_eq!(get("ring").effects[0].conditions.len(), 1);
		assert!(matches!(get("ring").effects[1].kind, EffectKind::Zone { place: ZonePlace::Holder, .. }));
		let EffectKind::Missile { pitch, gravity, fuse, blast, .. } = get("grenade").effects[0].kind else {
			panic!("expected a missile");
		};
		assert!((pitch - 36f32.to_radians()).abs() < 1e-6);
		assert_eq!((gravity, fuse, blast), (98.0, Some(1.5), Some(Blast { radius: 5.0, falloff: 0.8 })));
	}

	#[test]
	fn invalid_hazard_data_fails_with_context() {
		let chars = r#"{"characters": []}"#;
		let one = |effect: &str| {
			err_message(load_with_accessories(
				MIN_STATS,
				&format!(r#"{{"accessories": [{{"id": "s"}}, {{"id": "a", "effects": [{effect}]}}]}}"#),
				chars,
			))
		};
		let fire = r#""damages": [{"type": "fire", "amount": 4}]"#;
		assert!(one(&format!(r#"{{"trigger": "tick", "kind": "damage", {fire}, "interval": 0}}"#)).contains("'interval' must be positive"));
		assert!(one(&format!(r#"{{"trigger": "tick", "kind": "damage", {fire}}}"#)).contains("missing 'interval'"));
		assert!(one(&format!(r#"{{"trigger": "primary", "kind": "damage", {fire}, "interval": 1}}"#)).contains("cannot use trigger 'primary'"));
		let zone = r#""kind": "zone", "radius": 3, "duration": 4, "refresh": 0.5"#;
		assert!(one(&format!(r#"{{"trigger": "tick", {zone}, "status": "s"}}"#)).contains("cannot use trigger 'tick'"));
		assert!(one(&format!(r#"{{"trigger": "primary", {zone}, "status": "nope"}}"#)).contains("unknown accessory 'nope'"));
		assert!(one(&format!(r#"{{"trigger": "primary", {zone}, "status": "s", "place": "sky"}}"#)).contains("unknown place 'sky'"));
		assert!(one(&format!(r#"{{"trigger": "primary", {zone}, "status": "s", "place": "aim"}}"#)).contains("missing 'range'"));
		assert!(one(&format!(r#"{{"trigger": "primary", {zone}, "status": "s", "range": 3}}"#)).contains("'range' only applies to place 'aim'"));
		let missile = r#""kind": "missile", "damages": [{"type": "fire", "amount": 4}], "speed": 10, "range": 10"#;
		assert!(one(&format!(r#"{{"trigger": "primary", {missile}, "fuse": 1}}"#)).contains("need a 'blast_radius'"));
		assert!(one(&format!(r#"{{"trigger": "primary", {missile}, "blast_radius": 2, "falloff": 1.5}}"#)).contains("'falloff' must be in [0, 1]"));
		assert!(one(&format!(r#"{{"trigger": "primary", {missile}, "pitch": 120}}"#)).contains("'pitch' must be in [-90, 90]"));
		assert!(one(&format!(r#"{{"trigger": "primary", {missile}, "gravity": -1}}"#)).contains("'gravity' must not be negative"));
	}

	#[test]
	fn summons_and_obstacles_parse() {
		use accessories::{accessory_index, EffectKind};
		let defs = load_with_accessories(
			MIN_STATS,
			r#"{"accessories": [
				{"id": "call", "effects": [{"trigger": "primary", "kind": "summon", "character": "pet",
					"duration": 19, "range": 1.6, "skills": ["sk_a"], "cooldown": 5}]},
				{"id": "wall", "effects": [{"trigger": "secondary", "kind": "obstacle", "size": [4.4, 1.7, 0.2],
					"duration": 5, "range": 1.6}]}
			]}"#,
			// The summoner comes before the character it summons, and holds the accessory.
			r#"{"characters": [{"id": "caller", "accessories": ["call"]}, {"id": "pet"}]}"#,
		)
		.unwrap();
		let get = |id: &str| &defs.accessories[accessory_index(&defs.accessories, id).unwrap()];
		assert_eq!(get("call").effects[0].kind, EffectKind::Summon { character: 1, duration: 19.0, range: 1.6 });
		assert_eq!(defs.characters[1].id, "pet");
		assert_eq!(get("call").effects[0].skills.len(), 1);
		assert_eq!(get("wall").effects[0].kind, EffectKind::Obstacle { size: [4.4, 1.7, 0.2], duration: 5.0, range: 1.6 });
	}

	#[test]
	fn invalid_summon_data_fails_with_context() {
		let chars = r#"{"characters": [{"id": "pet"}]}"#;
		let one = |effect: &str| {
			err_message(load_with_accessories(
				MIN_STATS,
				&format!(r#"{{"accessories": [{{"id": "a", "effects": [{effect}]}}]}}"#),
				chars,
			))
		};
		let summon = r#""kind": "summon", "duration": 5, "range": 1"#;
		assert!(one(&format!(r#"{{"trigger": "primary", {summon}, "character": "nope"}}"#)).contains("accessory 'a' effect 0: unknown character 'nope'"));
		assert!(one(&format!(r#"{{"trigger": "primary", {summon}}}"#)).contains("missing 'character'"));
		assert!(one(&format!(r#"{{"trigger": "passive", {summon}, "character": "pet"}}"#)).contains("cannot use trigger 'passive'"));
		assert!(one(&format!(r#"{{"trigger": "primary", {summon}, "character": "pet", "radius": 2}}"#)).contains("does not take 'radius'"));
		assert!(one(r#"{"trigger": "primary", "kind": "summon", "character": "pet", "duration": 0, "range": 1}"#).contains("'duration' must be positive"));
		assert!(one(r#"{"trigger": "primary", "kind": "summon", "character": "pet", "duration": 3}"#).contains("missing 'range'"));
		let obstacle = r#""kind": "obstacle", "duration": 5, "range": 1"#;
		assert!(one(&format!(r#"{{"trigger": "primary", {obstacle}}}"#)).contains("missing 'size'"));
		assert!(one(&format!(r#"{{"trigger": "primary", {obstacle}, "size": [1, 0, 1]}}"#)).contains("'size' must be three positive numbers"));
		assert!(one(&format!(r#"{{"trigger": "primary", {obstacle}, "size": [1, 1]}}"#)).starts_with("accessories:"));
		assert!(one(&format!(r#"{{"trigger": "primary", {obstacle}, "size": [1, 1, 1], "character": "pet"}}"#)).contains("does not take 'character'"));
	}

	#[test]
	fn accessory_categories_are_validated() {
		let chars = r#"{"characters": []}"#;
		let weapon = r#""effects": [{"trigger": "primary", "kind": "melee", "damages": [{"type": "physical", "amount": 1}], "range": 1}]"#;
		let defs = load_with_accessories(
			MIN_STATS,
			&format!(r#"{{"accessories": [{{"id": "w", "category": "move", {weapon}}}, {{"id": "u", {weapon}}}]}}"#),
			chars,
		)
		.unwrap();
		assert_eq!(defs.accessories[0].category, Some(action_categories::ActionCategoryId(1)));
		assert_eq!(defs.accessories[1].category, None);
		assert!(err_message(load_with_accessories(
			MIN_STATS,
			&format!(r#"{{"accessories": [{{"id": "w", "category": "jump", {weapon}}}]}}"#),
			chars
		))
		.contains("unknown action category 'jump'"));
		assert!(err_message(load_with_accessories(
			MIN_STATS,
			r#"{"accessories": [{"id": "t", "category": "hit", "effects": [{"trigger": "passive", "kind": "modifier", "stat": "armor", "op": "add", "amount": 1}]}]}"#,
			chars
		))
		.contains("has a category but nothing to activate"));
		// Quick slots are gone: `slots` is an unknown field.
		assert!(err_message(load_with_accessories(
			MIN_STATS,
			&format!(r#"{{"accessories": [{{"id": "w", {weapon}}}]}}"#),
			r#"{"characters": [{"id": "c", "slots": ["w"]}]}"#
		))
		.starts_with("characters:"));
	}

	#[test]
	fn character_faction_and_ai_profile_resolve() {
		let defs = load(
			MIN_STATS,
			r#"{"characters": [
				{"id": "a", "faction": "f", "ai": {"combatant": true, "sight_range": 10, "roaming": "when_alerted"}},
				{"id": "b"}
			]}"#,
		)
		.unwrap();
		let a = character_definition(&defs, "a").unwrap();
		assert_eq!(a.faction, faction_id(&defs.factions, "f"));
		assert!(a.ai.combatant && !a.ai.fearless);
		assert_eq!(a.ai.sight_range, 10.0);
		assert_eq!(a.ai.turn_rate, AiProfile::default().turn_rate);
		assert_eq!(a.ai.roaming, Roaming::WhenAlerted);
		let b = character_definition(&defs, "b").unwrap();
		assert_eq!(b.faction, None);
		assert_eq!(b.ai, AiProfile::default());
		assert!(err_message(load(MIN_STATS, r#"{"characters": [{"id": "a", "faction": "nope"}]}"#))
			.contains("unknown faction 'nope'"));
		assert!(err_message(load(MIN_STATS, r#"{"characters": [{"id": "a", "ai": {"sight_range": 0}}]}"#))
			.contains("ai.sight_range must be positive"));
		assert!(err_message(load(MIN_STATS, r#"{"characters": [{"id": "a", "ai": {"roaming": "wander"}}]}"#))
			.contains("ai.roaming 'wander'"));
		assert!(err_message(load(MIN_STATS, r#"{"characters": [{"id": "a", "ai": {"brave": true}}]}"#))
			.starts_with("characters:"));
	}

	#[test]
	fn missing_or_unknown_documents_fail() {
		let only_stats = [DataDocument {
			name: STATS_DOCUMENT,
			bytes: MIN_STATS.as_bytes(),
		}];
		assert_eq!(
			load_definitions(&only_stats).unwrap_err(),
			error(DAMAGE_TYPES_DOCUMENT, "document missing")
		);
		let no_skills = [
			DataDocument {
				name: STATS_DOCUMENT,
				bytes: MIN_STATS.as_bytes(),
			},
			DataDocument {
				name: DAMAGE_TYPES_DOCUMENT,
				bytes: MIN_DAMAGE_TYPES.as_bytes(),
			},
		];
		assert_eq!(load_definitions(&no_skills).unwrap_err(), error(SKILLS_DOCUMENT, "document missing"));
		let no_categories = [
			DataDocument {
				name: STATS_DOCUMENT,
				bytes: MIN_STATS.as_bytes(),
			},
			DataDocument {
				name: DAMAGE_TYPES_DOCUMENT,
				bytes: MIN_DAMAGE_TYPES.as_bytes(),
			},
			DataDocument {
				name: SKILLS_DOCUMENT,
				bytes: MIN_SKILLS.as_bytes(),
			},
		];
		assert_eq!(
			load_definitions(&no_categories).unwrap_err(),
			error(ACTION_CATEGORIES_DOCUMENT, "document missing")
		);
		let unknown = [DataDocument {
			name: "items",
			bytes: b"{}",
		}];
		assert_eq!(load_definitions(&unknown).unwrap_err(), error("items", "unknown document"));
	}
}
