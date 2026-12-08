//! Action categories (`data/action_categories.json`): the game's action buttons. Each
//! accessory names at most one category; a character's active accessory for a category is
//! the first it holds in that category, used by that category's primary and secondary
//! buttons. See docs/features/action-categories.md.

use mythic_data::DefinitionError;
use serde::Deserialize;

pub const ACTION_CATEGORIES_DOCUMENT: &str = "action_categories";

/// Most categories a game may declare (input masks and views are fixed-size).
pub const MAX_ACTION_CATEGORIES: usize = 8;

/// Index into `Definitions.action_categories` (declaration order).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ActionCategoryId(pub u8);

impl ActionCategoryId {
	pub fn index(self) -> usize {
		usize::from(self.0)
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionCategoryDefinition {
	pub id: String,
}

pub fn action_category_id(categories: &[ActionCategoryDefinition], id: &str) -> Option<ActionCategoryId> {
	categories
		.iter()
		.position(|c| c.id == id)
		.map(|i| ActionCategoryId(i as u8))
}

/// A set of categories (bit *i* = category *i*): which category buttons a player pressed
/// or holds this step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CategoryMask(pub u8);

impl CategoryMask {
	pub const NONE: CategoryMask = CategoryMask(0);

	pub fn of(categories: &[ActionCategoryId]) -> Self {
		let mut mask = Self::NONE;
		for &category in categories {
			mask.set(category);
		}
		mask
	}

	pub fn contains(self, category: ActionCategoryId) -> bool {
		category.index() < MAX_ACTION_CATEGORIES && self.0 & (1 << category.0) != 0
	}

	pub fn set(&mut self, category: ActionCategoryId) {
		if category.index() < MAX_ACTION_CATEGORIES {
			self.0 |= 1 << category.0;
		}
	}

	pub fn is_empty(self) -> bool {
		self.0 == 0
	}

	/// Set categories in order.
	pub fn iter(self) -> impl Iterator<Item = ActionCategoryId> {
		(0..MAX_ACTION_CATEGORIES as u8)
			.map(ActionCategoryId)
			.filter(move |&c| self.contains(c))
	}
}

// ---- Raw JSON ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDocument {
	action_categories: Vec<RawCategory>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCategory {
	id: String,
	#[allow(dead_code)]
	description: Option<String>,
}

fn error(message: impl Into<String>) -> DefinitionError {
	DefinitionError {
		document: ACTION_CATEGORIES_DOCUMENT.to_string(),
		message: message.into(),
	}
}

pub fn parse_action_categories(bytes: &[u8]) -> Result<Vec<ActionCategoryDefinition>, DefinitionError> {
	let raw: RawDocument = serde_json::from_slice(bytes).map_err(|e| error(e.to_string()))?;
	if raw.action_categories.len() > MAX_ACTION_CATEGORIES {
		return Err(error(format!("more than {MAX_ACTION_CATEGORIES} action categories")));
	}
	let mut categories: Vec<ActionCategoryDefinition> = Vec::with_capacity(raw.action_categories.len());
	for category in raw.action_categories {
		if category.id.is_empty() {
			return Err(error("action category id must not be empty"));
		}
		if categories.iter().any(|c| c.id == category.id) {
			return Err(error(format!("duplicate action category '{}'", category.id)));
		}
		categories.push(ActionCategoryDefinition { id: category.id });
	}
	Ok(categories)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn masks_hold_categories_in_order() {
		let mask = CategoryMask::of(&[ActionCategoryId(2), ActionCategoryId(0)]);
		assert!(mask.contains(ActionCategoryId(0)) && mask.contains(ActionCategoryId(2)));
		assert!(!mask.contains(ActionCategoryId(1)));
		assert_eq!(mask.iter().collect::<Vec<_>>(), vec![ActionCategoryId(0), ActionCategoryId(2)]);
		assert!(CategoryMask::NONE.is_empty());
		// Out-of-range ids are ignored.
		let mut overflow = CategoryMask::NONE;
		overflow.set(ActionCategoryId(9));
		assert!(overflow.is_empty() && !overflow.contains(ActionCategoryId(9)));
	}

	#[test]
	fn documents_validate() {
		let ok = parse_action_categories(br#"{"action_categories": [{"id": "melee"}, {"id": "ranged", "description": "x"}]}"#)
			.unwrap();
		assert_eq!(ok.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["melee", "ranged"]);
		assert_eq!(action_category_id(&ok, "ranged"), Some(ActionCategoryId(1)));
		assert!(parse_action_categories(br#"{"action_categories": []}"#).unwrap().is_empty());
		let err = |bytes: &[u8]| parse_action_categories(bytes).unwrap_err().to_string();
		assert!(err(br#"{"action_categories": [{"id": "a"}, {"id": "a"}]}"#).contains("duplicate action category 'a'"));
		assert!(err(br#"{"action_categories": [{"id": ""}]}"#).contains("must not be empty"));
		assert!(err(br#"{"action_categories": [{"id": "a", "key": "x"}]}"#).starts_with("action_categories:"));
		let nine: Vec<String> = (0..9).map(|i| format!(r#"{{"id": "c{i}"}}"#)).collect();
		let nine = format!(r#"{{"action_categories": [{}]}}"#, nine.join(","));
		assert!(err(nine.as_bytes()).contains("more than 8"));
	}
}
