//! Expected failures.

use std::fmt;

/// Invalid stat definitions passed to `build_registry`.
#[derive(Clone, Debug, PartialEq)]
pub enum RegistryError {
	DuplicateKey(String),
	/// A resource's `max` names no defined stat.
	UnknownMax { stat: String, max: String },
	/// A resource's `max` names a stat that is not an attribute.
	MaxNotAttribute { stat: String, max: String },
	NonFiniteDefault(String),
	/// More stats than `StatId` can index.
	TooManyStats,
}

impl fmt::Display for RegistryError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			RegistryError::DuplicateKey(key) => write!(f, "duplicate stat '{key}'"),
			RegistryError::UnknownMax { stat, max } => {
				write!(f, "resource '{stat}' has unknown max '{max}'")
			}
			RegistryError::MaxNotAttribute { stat, max } => {
				write!(f, "resource '{stat}' max '{max}' is not an attribute")
			}
			RegistryError::NonFiniteDefault(key) => write!(f, "attribute '{key}' default is not finite"),
			RegistryError::TooManyStats => write!(f, "too many stats"),
		}
	}
}

/// Invalid operations on a `StatBlock`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourcefulError {
	UnknownStat,
	NotAResource,
	NotAnAttribute,
	NonFinite,
	/// A cost amount was negative.
	NegativeCost,
	/// Not enough of a resource to pay a cost.
	Insufficient,
}

impl fmt::Display for ResourcefulError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(match self {
			ResourcefulError::UnknownStat => "unknown stat",
			ResourcefulError::NotAResource => "stat is not a resource",
			ResourcefulError::NotAnAttribute => "stat is not an attribute",
			ResourcefulError::NonFinite => "value is not finite",
			ResourcefulError::NegativeCost => "cost amount is negative",
			ResourcefulError::Insufficient => "insufficient resources",
		})
	}
}
