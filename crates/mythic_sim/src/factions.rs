//! Factions and the relationships between them (`data/factions.json`).
//!
//! Port of Unreal `URelationshipUtility`: a character's own faction is an ally, listed
//! pairs are symmetric, and unlisted pairs are neutral. A character without a faction
//! (unaligned) is neutral to everyone. See marloth-rogue-godot docs/game/features/gameplay/factions.md.

use crate::definitions::DefinitionError;
use serde::Deserialize;

pub const FACTIONS_DOCUMENT: &str = "factions";

/// Index into `Factions::names`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FactionId(pub u16);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relationship {
	Enemy,
	Neutral,
	Ally,
}

/// Faction names plus a precomputed symmetric N×N relationship matrix.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Factions {
	pub names: Vec<String>,
	matrix: Vec<Relationship>,
}

pub fn faction_id(factions: &Factions, name: &str) -> Option<FactionId> {
	factions.names.iter().position(|n| n == name).map(|i| FactionId(i as u16))
}

/// How a character of faction `a` regards one of faction `b`.
pub fn relationship(factions: &Factions, a: Option<FactionId>, b: Option<FactionId>) -> Relationship {
	match (a, b) {
		(Some(a), Some(b)) => {
			let n = factions.names.len();
			factions
				.matrix
				.get(usize::from(a.0) * n + usize::from(b.0))
				.copied()
				.unwrap_or(Relationship::Neutral)
		}
		_ => Relationship::Neutral,
	}
}

pub fn is_enemy(factions: &Factions, a: Option<FactionId>, b: Option<FactionId>) -> bool {
	relationship(factions, a, b) == Relationship::Enemy
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFactionsDocument {
	factions: Vec<String>,
	#[serde(default)]
	relationships: Vec<RawRelationship>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRelationship {
	first: String,
	second: String,
	#[serde(rename = "type")]
	kind: String,
}

fn error(message: impl Into<String>) -> DefinitionError {
	DefinitionError {
		document: FACTIONS_DOCUMENT.to_string(),
		message: message.into(),
	}
}

pub fn parse_factions(bytes: &[u8]) -> Result<Factions, DefinitionError> {
	let raw: RawFactionsDocument = serde_json::from_slice(bytes).map_err(|e| error(e.to_string()))?;
	if raw.factions.len() > usize::from(u16::MAX) {
		return Err(error("too many factions"));
	}
	let mut factions = Factions {
		names: Vec::with_capacity(raw.factions.len()),
		matrix: Vec::new(),
	};
	for name in raw.factions {
		if factions.names.contains(&name) {
			return Err(error(format!("duplicate faction '{name}'")));
		}
		factions.names.push(name);
	}
	let n = factions.names.len();
	factions.matrix = vec![Relationship::Neutral; n * n];
	for i in 0..n {
		factions.matrix[i * n + i] = Relationship::Ally;
	}
	let mut set = vec![false; n * n];
	for r in raw.relationships {
		let id = |name: &str| {
			faction_id(&factions, name)
				.map(|f| usize::from(f.0))
				.ok_or_else(|| error(format!("relationship names unknown faction '{name}'")))
		};
		let (a, b) = (id(&r.first)?, id(&r.second)?);
		if a == b {
			return Err(error(format!("faction '{}' cannot have a relationship with itself", r.first)));
		}
		let kind = match r.kind.as_str() {
			"enemy" => Relationship::Enemy,
			"neutral" => Relationship::Neutral,
			"ally" => Relationship::Ally,
			other => {
				return Err(error(format!("unknown relationship type '{other}' (expected enemy, neutral or ally)")))
			}
		};
		if set[a * n + b] {
			return Err(error(format!("relationship '{}'/'{}' given more than once", r.first, r.second)));
		}
		set[a * n + b] = true;
		set[b * n + a] = true;
		factions.matrix[a * n + b] = kind;
		factions.matrix[b * n + a] = kind;
	}
	Ok(factions)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn parse(json: &str) -> Result<Factions, DefinitionError> {
		parse_factions(json.as_bytes())
	}

	#[test]
	fn same_faction_is_ally_listed_pairs_symmetric_rest_neutral() {
		let f = parse(
			r#"{"factions": ["a", "b", "c"], "relationships": [
				{"first": "a", "second": "b", "type": "enemy"},
				{"first": "c", "second": "a", "type": "ally"}
			]}"#,
		)
		.unwrap();
		let id = |n: &str| faction_id(&f, n);
		assert_eq!(relationship(&f, id("a"), id("a")), Relationship::Ally);
		assert_eq!(relationship(&f, id("a"), id("b")), Relationship::Enemy);
		assert_eq!(relationship(&f, id("b"), id("a")), Relationship::Enemy);
		assert_eq!(relationship(&f, id("a"), id("c")), Relationship::Ally);
		assert_eq!(relationship(&f, id("b"), id("c")), Relationship::Neutral);
		assert!(is_enemy(&f, id("b"), id("a")));
		assert!(!is_enemy(&f, id("b"), id("c")));
	}

	#[test]
	fn unaligned_is_neutral_to_everyone() {
		let f = parse(r#"{"factions": ["a"]}"#).unwrap();
		let a = faction_id(&f, "a");
		assert_eq!(relationship(&f, None, a), Relationship::Neutral);
		assert_eq!(relationship(&f, a, None), Relationship::Neutral);
		assert_eq!(relationship(&f, None, None), Relationship::Neutral);
	}

	#[test]
	fn invalid_documents_fail_with_context() {
		let msg = |json: &str| parse(json).unwrap_err().to_string();
		assert!(msg(r#"{"factions": ["a", "a"]}"#).contains("duplicate faction 'a'"));
		assert!(msg(r#"{"factions": ["a"], "relationships": [{"first": "a", "second": "z", "type": "enemy"}]}"#)
			.contains("unknown faction 'z'"));
		assert!(msg(r#"{"factions": ["a"], "relationships": [{"first": "a", "second": "a", "type": "enemy"}]}"#)
			.contains("with itself"));
		assert!(msg(r#"{"factions": ["a", "b"], "relationships": [{"first": "a", "second": "b", "type": "rival"}]}"#)
			.contains("unknown relationship type 'rival'"));
		assert!(msg(
			r#"{"factions": ["a", "b"], "relationships": [
				{"first": "a", "second": "b", "type": "enemy"},
				{"first": "b", "second": "a", "type": "ally"}
			]}"#
		)
		.contains("more than once"));
		assert!(msg("{").starts_with("factions:"));
	}
}
