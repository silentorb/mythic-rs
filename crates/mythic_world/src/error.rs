//! Expected failures for record and association APIs.

use mythic_resourceful::ResourcefulError;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimError {
	UnknownPlayer,
	UnknownCharacter,
	UnknownBody,
	UnknownController,
	/// The character already has a body; despawn it first.
	CharacterAlreadyEmbodied,
	/// No definitions have been loaded yet.
	DefinitionsNotLoaded,
	/// Definitions cannot be replaced while characters exist.
	DefinitionsInUse,
	UnknownCharacterDefinition,
	UnknownAccessory,
	UnknownAccessoryDefinition,
	/// A damage part names a type the definitions don't have.
	UnknownDamageType,
	/// The accessory has no primary/secondary effect, so it cannot be equipped.
	NotActivatable,
	/// A duration or time step was not a finite positive (or, for steps, non-negative) number.
	InvalidDuration,
	/// A stat operation failed (unknown stat, not a resource, non-finite, insufficient…).
	Stats(ResourcefulError),
}

impl From<ResourcefulError> for SimError {
	fn from(e: ResourcefulError) -> Self {
		SimError::Stats(e)
	}
}

impl fmt::Display for SimError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			SimError::UnknownPlayer => f.write_str("unknown player"),
			SimError::UnknownCharacter => f.write_str("unknown character"),
			SimError::UnknownBody => f.write_str("unknown body"),
			SimError::UnknownController => f.write_str("unknown controller"),
			SimError::CharacterAlreadyEmbodied => f.write_str("character already has a body"),
			SimError::DefinitionsNotLoaded => f.write_str("definitions not loaded"),
			SimError::DefinitionsInUse => f.write_str("definitions cannot change while characters exist"),
			SimError::UnknownCharacterDefinition => f.write_str("unknown character definition"),
			SimError::UnknownAccessory => f.write_str("unknown accessory"),
			SimError::UnknownAccessoryDefinition => f.write_str("unknown accessory definition"),
			SimError::UnknownDamageType => f.write_str("unknown damage type"),
			SimError::NotActivatable => f.write_str("accessory has no primary/secondary effect"),
			SimError::InvalidDuration => f.write_str("invalid duration"),
			SimError::Stats(e) => write!(f, "stats: {e}"),
		}
	}
}
