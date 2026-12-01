//! Stat definitions resolved into a dense, id-indexed registry.

use crate::error::RegistryError;
use std::collections::BTreeMap;

/// Dense index into a `StatRegistry` (and into each `StatBlock` vector).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StatId(pub u16);

impl StatId {
	pub fn index(self) -> usize {
		self.0 as usize
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StatKind {
	Attribute { default: f64 },
	/// `max` is an attribute; `None` means unbounded above.
	Resource { max: Option<StatId> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct StatDefinition {
	pub key: String,
	pub kind: StatKind,
}

/// Definition as authored, with `max` referenced by key.
#[derive(Clone, Debug, PartialEq)]
pub enum StatKindInput {
	Attribute { default: f64 },
	Resource { max: Option<String> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct StatDefinitionInput {
	pub key: String,
	pub kind: StatKindInput,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatRegistry {
	/// Indexed by `StatId`.
	pub definitions: Vec<StatDefinition>,
	pub by_key: BTreeMap<String, StatId>,
}

pub fn stat_id(registry: &StatRegistry, key: &str) -> Option<StatId> {
	registry.by_key.get(key).copied()
}

/// Resolve definitions into a registry. Ids follow input order.
pub fn build_registry(inputs: Vec<StatDefinitionInput>) -> Result<StatRegistry, RegistryError> {
	if inputs.len() > u16::MAX as usize {
		return Err(RegistryError::TooManyStats);
	}
	let mut by_key = BTreeMap::new();
	for (index, input) in inputs.iter().enumerate() {
		if by_key.insert(input.key.clone(), StatId(index as u16)).is_some() {
			return Err(RegistryError::DuplicateKey(input.key.clone()));
		}
	}
	let mut definitions = Vec::with_capacity(inputs.len());
	for input in &inputs {
		let kind = match &input.kind {
			StatKindInput::Attribute { default } => {
				if !default.is_finite() {
					return Err(RegistryError::NonFiniteDefault(input.key.clone()));
				}
				StatKind::Attribute { default: *default }
			}
			StatKindInput::Resource { max: None } => StatKind::Resource { max: None },
			StatKindInput::Resource { max: Some(max_key) } => {
				let max = *by_key.get(max_key).ok_or_else(|| RegistryError::UnknownMax {
					stat: input.key.clone(),
					max: max_key.clone(),
				})?;
				if !matches!(inputs[max.index()].kind, StatKindInput::Attribute { .. }) {
					return Err(RegistryError::MaxNotAttribute {
						stat: input.key.clone(),
						max: max_key.clone(),
					});
				}
				StatKind::Resource { max: Some(max) }
			}
		};
		definitions.push(StatDefinition {
			key: input.key.clone(),
			kind,
		});
	}
	Ok(StatRegistry {
		definitions,
		by_key,
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	fn attribute(key: &str, default: f64) -> StatDefinitionInput {
		StatDefinitionInput {
			key: key.into(),
			kind: StatKindInput::Attribute { default },
		}
	}

	fn resource(key: &str, max: Option<&str>) -> StatDefinitionInput {
		StatDefinitionInput {
			key: key.into(),
			kind: StatKindInput::Resource {
				max: max.map(str::to_string),
			},
		}
	}

	#[test]
	fn resolves_max_by_key_in_any_order() {
		let registry = build_registry(vec![
			resource("health", Some("health_max")),
			attribute("health_max", 100.0),
			resource("gold", None),
		])
		.unwrap();
		assert_eq!(stat_id(&registry, "health"), Some(StatId(0)));
		assert_eq!(
			registry.definitions[0].kind,
			StatKind::Resource {
				max: Some(StatId(1))
			}
		);
		assert_eq!(registry.definitions[2].kind, StatKind::Resource { max: None });
		assert_eq!(stat_id(&registry, "mana"), None);
	}

	#[test]
	fn rejects_invalid_definitions() {
		assert_eq!(
			build_registry(vec![attribute("a", 1.0), attribute("a", 2.0)]),
			Err(RegistryError::DuplicateKey("a".into()))
		);
		assert_eq!(
			build_registry(vec![resource("health", Some("nope"))]),
			Err(RegistryError::UnknownMax {
				stat: "health".into(),
				max: "nope".into()
			})
		);
		assert_eq!(
			build_registry(vec![resource("a", None), resource("b", Some("a"))]),
			Err(RegistryError::MaxNotAttribute {
				stat: "b".into(),
				max: "a".into()
			})
		);
		assert_eq!(
			build_registry(vec![attribute("speed", f64::NAN)]),
			Err(RegistryError::NonFiniteDefault("speed".into()))
		);
	}
}
