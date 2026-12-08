//! Damage types (`data/damage_types.json`) and typed damage parts.
//!
//! Types are data: each names the attributes that resist it. Mythic knows no type by name.
//! See docs/features/damage-types.md.

use mythic_data::DefinitionError;
use mythic_resourceful::{stat_id, StatId, StatKind, StatRegistry};
use serde::Deserialize;

pub const DAMAGE_TYPES_DOCUMENT: &str = "damage_types";

/// Most typed parts one attack may deal.
pub const MAX_DAMAGE_PARTS: usize = 4;

/// Index into `Definitions.damage_types`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DamageTypeId(pub u16);

impl DamageTypeId {
	pub fn index(self) -> usize {
		usize::from(self.0)
	}
}

#[derive(Clone, Debug, PartialEq)]
pub struct DamageTypeDefinition {
	pub id: String,
	/// Attributes that resist this type, each a percent reduction (negative = vulnerability,
	/// capped at 100 = immune); several multiply.
	pub resisted_by: Vec<StatId>,
	/// Attributes of the **attacker** that amplify this type, each a percent increase
	/// (several multiply), applied when the attack fires: the mirror of `resisted_by`.
	pub amplified_by: Vec<StatId>,
}

pub fn damage_type_id(types: &[DamageTypeDefinition], id: &str) -> Option<DamageTypeId> {
	types
		.iter()
		.position(|t| t.id == id)
		.map(|i| DamageTypeId(i as u16))
}

/// One typed share of a blow. `damage_type: None` is untyped (debug, environment): no
/// resistance applies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamagePart {
	pub damage_type: Option<DamageTypeId>,
	pub amount: f64,
}

/// The typed parts of one blow (1..=`MAX_DAMAGE_PARTS`), stored inline so attack and
/// missile records stay `Copy`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageParts {
	parts: [DamagePart; MAX_DAMAGE_PARTS],
	len: u8,
}

const EMPTY_PART: DamagePart = DamagePart {
	damage_type: None,
	amount: 0.0,
};

impl DamageParts {
	/// One part.
	pub fn single(damage_type: Option<DamageTypeId>, amount: f64) -> Self {
		let mut parts = [EMPTY_PART; MAX_DAMAGE_PARTS];
		parts[0] = DamagePart { damage_type, amount };
		Self { parts, len: 1 }
	}

	/// Up to `MAX_DAMAGE_PARTS` parts; `None` when empty or too many.
	pub fn from_slice(list: &[DamagePart]) -> Option<Self> {
		if list.is_empty() || list.len() > MAX_DAMAGE_PARTS {
			return None;
		}
		let mut parts = [EMPTY_PART; MAX_DAMAGE_PARTS];
		parts[..list.len()].copy_from_slice(list);
		Some(Self {
			parts,
			len: list.len() as u8,
		})
	}

	pub fn as_slice(&self) -> &[DamagePart] {
		&self.parts[..usize::from(self.len)]
	}

	pub fn iter(&self) -> impl Iterator<Item = &DamagePart> {
		self.as_slice().iter()
	}

	/// Every part's amount multiplied by `factor` (skill scaling).
	pub fn scaled(mut self, factor: f64) -> Self {
		for part in &mut self.parts[..usize::from(self.len)] {
			part.amount *= factor;
		}
		self
	}

	/// Each part's amount multiplied by `factor(part)` (e.g. per-type amplification).
	pub fn scaled_each(mut self, factor: impl Fn(&DamagePart) -> f64) -> Self {
		for part in &mut self.parts[..usize::from(self.len)] {
			part.amount *= factor(part);
		}
		self
	}

	/// Sum of the parts before resistances.
	pub fn total(&self) -> f64 {
		self.iter().map(|p| p.amount).sum()
	}
}

// ---- Raw JSON ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDocument {
	damage_types: Vec<RawDamageType>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDamageType {
	id: String,
	#[serde(default)]
	resisted_by: Vec<String>,
	#[serde(default)]
	amplified_by: Vec<String>,
	#[allow(dead_code)]
	description: Option<String>,
}

fn error(message: impl Into<String>) -> DefinitionError {
	DefinitionError {
		document: DAMAGE_TYPES_DOCUMENT.to_string(),
		message: message.into(),
	}
}

/// A damage type's attribute list (`resisted_by` / `amplified_by`): known attributes, each once.
fn attributes(registry: &StatRegistry, type_id: &str, field: &str, keys: &[String]) -> Result<Vec<StatId>, DefinitionError> {
	let mut list = Vec::with_capacity(keys.len());
	for key in keys {
		let id = stat_id(registry, key)
			.ok_or_else(|| error(format!("damage type '{type_id}' {field} names unknown stat '{key}'")))?;
		if matches!(registry.definitions[id.index()].kind, StatKind::Resource { .. }) {
			return Err(error(format!("damage type '{type_id}': '{key}' is not an attribute")));
		}
		if list.contains(&id) {
			return Err(error(format!("damage type '{type_id}' lists '{key}' more than once")));
		}
		list.push(id);
	}
	Ok(list)
}

pub fn parse_damage_types(bytes: &[u8], registry: &StatRegistry) -> Result<Vec<DamageTypeDefinition>, DefinitionError> {
	let raw: RawDocument = serde_json::from_slice(bytes).map_err(|e| error(e.to_string()))?;
	if raw.damage_types.is_empty() {
		return Err(error("at least one damage type is required"));
	}
	if raw.damage_types.len() > usize::from(u16::MAX) {
		return Err(error("too many damage types"));
	}
	let mut types: Vec<DamageTypeDefinition> = Vec::with_capacity(raw.damage_types.len());
	for raw_type in raw.damage_types {
		if types.iter().any(|t| t.id == raw_type.id) {
			return Err(error(format!("duplicate damage type '{}'", raw_type.id)));
		}
		let resisted_by = attributes(registry, &raw_type.id, "resisted_by", &raw_type.resisted_by)?;
		let amplified_by = attributes(registry, &raw_type.id, "amplified_by", &raw_type.amplified_by)?;
		types.push(DamageTypeDefinition {
			id: raw_type.id,
			resisted_by,
			amplified_by,
		});
	}
	Ok(types)
}
