//! Data-defined attributes and resources (port of the Unreal Mythic `Resourceful` module).
//!
//! - **Attribute**: unbounded value. Effective value is a pure fold of a base value and
//!   modifiers: `(base + Σ add) × (1 + Σ percent / 100)`.
//! - **Resource**: current value clamped to `[0, max]`, where `max` is an attribute (or
//!   absent for resources unbounded above).
//!
//! All values are `f64`. Non-finite numbers are rejected everywhere, so a `StatBlock`
//! never holds NaN or infinity. Game-agnostic: stat keys come from the caller's data.

mod block;
mod error;
mod registry;

pub use block::{
	attribute_value, can_pay, clamp_resources, derive_effective, modify_resource, new_stat_block,
	pay, refresh, remove_modifiers_by_source, resource_max, resource_value, set_resource, Cost,
	Modifier, ModifierOp, ResourceChange, StatBlock,
};
pub use error::{RegistryError, ResourcefulError};
pub use registry::{
	build_registry, stat_id, StatDefinition, StatDefinitionInput, StatId, StatKind, StatKindInput,
	StatRegistry,
};
