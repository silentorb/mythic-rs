//! Per-owner stat values and the pure operations on them.

use crate::error::ResourcefulError;
use crate::registry::{StatId, StatKind, StatRegistry};

/// One owner's stats, each vector indexed by `StatId` and sized to the registry.
///
/// - `base`: attribute base values (unused for resources).
/// - `resources`: current resource values (unused for attributes).
/// - `effective`: cached attribute values from `derive_effective` (unused for resources).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatBlock {
	pub base: Vec<f64>,
	pub resources: Vec<f64>,
	pub effective: Vec<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModifierOp {
	/// Added to the base value.
	Add,
	/// Percent points; all percent modifiers on a stat are summed, then applied once.
	Percent,
}

/// A change to one attribute. `source` is an opaque caller-assigned tag used to remove
/// every modifier a source contributed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Modifier {
	pub stat: StatId,
	pub op: ModifierOp,
	pub amount: f64,
	pub source: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cost {
	pub stat: StatId,
	pub amount: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResourceChange {
	pub previous: f64,
	pub current: f64,
}

fn kind(registry: &StatRegistry, stat: StatId) -> Result<StatKind, ResourcefulError> {
	registry
		.definitions
		.get(stat.index())
		.map(|d| d.kind)
		.ok_or(ResourcefulError::UnknownStat)
}

fn finite(value: f64) -> Result<f64, ResourcefulError> {
	if value.is_finite() {
		Ok(value)
	} else {
		Err(ResourcefulError::NonFinite)
	}
}

fn require_resource(registry: &StatRegistry, stat: StatId) -> Result<Option<StatId>, ResourcefulError> {
	match kind(registry, stat)? {
		StatKind::Resource { max } => Ok(max),
		StatKind::Attribute { .. } => Err(ResourcefulError::NotAResource),
	}
}

fn clamp_value(value: f64, max: Option<f64>) -> f64 {
	let upper = match max {
		Some(max) => value.min(max),
		None => value,
	};
	upper.max(0.0)
}

/// Effective attribute values: `(base + Σ add) × (1 + Σ percent / 100)`. Pure.
/// Resource entries are 0. Fails without side effects on an invalid modifier.
pub fn derive_effective(
	registry: &StatRegistry,
	base: &[f64],
	modifiers: &[Modifier],
) -> Result<Vec<f64>, ResourcefulError> {
	let count = registry.definitions.len();
	let mut add = vec![0.0; count];
	let mut percent = vec![0.0; count];
	for modifier in modifiers {
		match kind(registry, modifier.stat)? {
			StatKind::Attribute { .. } => {}
			StatKind::Resource { .. } => return Err(ResourcefulError::NotAnAttribute),
		}
		let amount = finite(modifier.amount)?;
		match modifier.op {
			ModifierOp::Add => add[modifier.stat.index()] += amount,
			ModifierOp::Percent => percent[modifier.stat.index()] += amount,
		}
	}
	registry
		.definitions
		.iter()
		.enumerate()
		.map(|(i, definition)| match definition.kind {
			StatKind::Attribute { .. } => {
				let base = base.get(i).copied().unwrap_or(0.0);
				finite((base + add[i]) * (1.0 + percent[i] / 100.0))
			}
			StatKind::Resource { .. } => Ok(0.0),
		})
		.collect()
}

/// Clamp every resource to `[0, max]` using `effective` attribute values.
pub fn clamp_resources(registry: &StatRegistry, effective: &[f64], resources: &mut [f64]) {
	for (i, definition) in registry.definitions.iter().enumerate() {
		if let StatKind::Resource { max } = definition.kind {
			let max = max.map(|m| effective.get(m.index()).copied().unwrap_or(0.0));
			if let Some(value) = resources.get_mut(i) {
				*value = clamp_value(*value, max);
			}
		}
	}
}

/// Re-derive effective attributes from `modifiers`, then re-clamp resources.
/// On error the block is unchanged.
pub fn refresh(
	block: &mut StatBlock,
	registry: &StatRegistry,
	modifiers: &[Modifier],
) -> Result<(), ResourcefulError> {
	let effective = derive_effective(registry, &block.base, modifiers)?;
	clamp_resources(registry, &effective, &mut block.resources);
	block.effective = effective;
	Ok(())
}

/// A new block with no modifiers: attribute bases are their defaults unless overridden;
/// resources start at their override, else at max (bounded) or 0 (unbounded).
pub fn new_stat_block(
	registry: &StatRegistry,
	base_overrides: &[(StatId, f64)],
	resource_overrides: &[(StatId, f64)],
) -> Result<StatBlock, ResourcefulError> {
	let count = registry.definitions.len();
	let mut base: Vec<f64> = registry
		.definitions
		.iter()
		.map(|d| match d.kind {
			StatKind::Attribute { default } => default,
			StatKind::Resource { .. } => 0.0,
		})
		.collect();
	for &(stat, value) in base_overrides {
		match kind(registry, stat)? {
			StatKind::Attribute { .. } => base[stat.index()] = finite(value)?,
			StatKind::Resource { .. } => return Err(ResourcefulError::NotAnAttribute),
		}
	}
	let effective = derive_effective(registry, &base, &[])?;
	let mut resources = vec![0.0; count];
	for (i, definition) in registry.definitions.iter().enumerate() {
		if let StatKind::Resource { max: Some(max) } = definition.kind {
			resources[i] = effective[max.index()];
		}
	}
	for &(stat, value) in resource_overrides {
		require_resource(registry, stat)?;
		resources[stat.index()] = finite(value)?;
	}
	clamp_resources(registry, &effective, &mut resources);
	Ok(StatBlock {
		base,
		resources,
		effective,
	})
}

/// Effective value of an attribute.
pub fn attribute_value(block: &StatBlock, registry: &StatRegistry, stat: StatId) -> Result<f64, ResourcefulError> {
	match kind(registry, stat)? {
		StatKind::Attribute { .. } => Ok(block.effective.get(stat.index()).copied().unwrap_or(0.0)),
		StatKind::Resource { .. } => Err(ResourcefulError::NotAnAttribute),
	}
}

/// Current value of a resource.
pub fn resource_value(block: &StatBlock, registry: &StatRegistry, stat: StatId) -> Result<f64, ResourcefulError> {
	require_resource(registry, stat)?;
	Ok(block.resources.get(stat.index()).copied().unwrap_or(0.0))
}

/// Current max of a resource (`None` when unbounded above).
pub fn resource_max(
	block: &StatBlock,
	registry: &StatRegistry,
	stat: StatId,
) -> Result<Option<f64>, ResourcefulError> {
	Ok(require_resource(registry, stat)?.map(|m| block.effective.get(m.index()).copied().unwrap_or(0.0)))
}

/// Set a resource, clamped to `[0, max]`.
pub fn set_resource(
	block: &mut StatBlock,
	registry: &StatRegistry,
	stat: StatId,
	value: f64,
) -> Result<ResourceChange, ResourcefulError> {
	let max = resource_max(block, registry, stat)?;
	let value = finite(value)?;
	let slot = block
		.resources
		.get_mut(stat.index())
		.ok_or(ResourcefulError::UnknownStat)?;
	let previous = *slot;
	*slot = clamp_value(value, max);
	Ok(ResourceChange {
		previous,
		current: *slot,
	})
}

/// Add `delta` to a resource, clamped to `[0, max]`.
pub fn modify_resource(
	block: &mut StatBlock,
	registry: &StatRegistry,
	stat: StatId,
	delta: f64,
) -> Result<ResourceChange, ResourcefulError> {
	let current = resource_value(block, registry, stat)?;
	set_resource(block, registry, stat, current + finite(delta)?)
}

/// Whether every cost can be paid (costs on the same resource are summed).
pub fn can_pay(block: &StatBlock, registry: &StatRegistry, costs: &[Cost]) -> Result<bool, ResourcefulError> {
	let mut totals = vec![0.0; registry.definitions.len()];
	for cost in costs {
		require_resource(registry, cost.stat)?;
		let amount = finite(cost.amount)?;
		if amount < 0.0 {
			return Err(ResourcefulError::NegativeCost);
		}
		totals[cost.stat.index()] += amount;
	}
	Ok(totals
		.iter()
		.enumerate()
		.all(|(i, total)| *total <= block.resources.get(i).copied().unwrap_or(0.0)))
}

/// Pay every cost, or nothing: `Insufficient` leaves the block unchanged.
pub fn pay(block: &mut StatBlock, registry: &StatRegistry, costs: &[Cost]) -> Result<(), ResourcefulError> {
	if !can_pay(block, registry, costs)? {
		return Err(ResourcefulError::Insufficient);
	}
	for cost in costs {
		block.resources[cost.stat.index()] -= cost.amount;
	}
	Ok(())
}

/// Remove every modifier from `source`; returns how many were removed.
pub fn remove_modifiers_by_source(modifiers: &mut Vec<Modifier>, source: u64) -> usize {
	let before = modifiers.len();
	modifiers.retain(|m| m.source != source);
	before - modifiers.len()
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::registry::{build_registry, stat_id, StatDefinitionInput, StatKindInput};

	const EPS: f64 = 1e-9;

	fn registry() -> StatRegistry {
		let attribute = |key: &str, default: f64| StatDefinitionInput {
			key: key.into(),
			kind: StatKindInput::Attribute { default },
		};
		let resource = |key: &str, max: Option<&str>| StatDefinitionInput {
			key: key.into(),
			kind: StatKindInput::Resource {
				max: max.map(str::to_string),
			},
		};
		build_registry(vec![
			attribute("speed", 5.0),
			attribute("health_max", 100.0),
			resource("health", Some("health_max")),
			resource("gold", None),
		])
		.unwrap()
	}

	fn id(registry: &StatRegistry, key: &str) -> StatId {
		stat_id(registry, key).unwrap()
	}

	fn modifier(stat: StatId, op: ModifierOp, amount: f64, source: u64) -> Modifier {
		Modifier {
			stat,
			op,
			amount,
			source,
		}
	}

	fn close(a: f64, b: f64) -> bool {
		(a - b).abs() < EPS
	}

	#[test]
	fn fold_without_modifiers_is_base() {
		let r = registry();
		let block = new_stat_block(&r, &[], &[]).unwrap();
		assert_eq!(attribute_value(&block, &r, id(&r, "speed")), Ok(5.0));
	}

	#[test]
	fn fold_add_percent_and_stacking() {
		let r = registry();
		let speed = id(&r, "speed");
		let base = [5.0, 100.0, 0.0, 0.0];
		let eff = |mods: &[Modifier]| derive_effective(&r, &base, mods).unwrap()[speed.index()];
		assert!(close(eff(&[modifier(speed, ModifierOp::Add, 1.0, 1)]), 6.0));
		assert!(close(eff(&[modifier(speed, ModifierOp::Percent, 50.0, 1)]), 7.5));
		assert!(close(
			eff(&[
				modifier(speed, ModifierOp::Add, 1.0, 1),
				modifier(speed, ModifierOp::Percent, 50.0, 2)
			]),
			9.0
		));
		// Percents are additive with each other: +50 and -20 => x1.3.
		assert!(close(
			eff(&[
				modifier(speed, ModifierOp::Percent, 50.0, 1),
				modifier(speed, ModifierOp::Percent, -20.0, 2)
			]),
			6.5
		));
		// Results are not clamped.
		assert!(close(eff(&[modifier(speed, ModifierOp::Add, -8.0, 1)]), -3.0));
	}

	#[test]
	fn invalid_modifiers_fail_without_changes() {
		let r = registry();
		let mut block = new_stat_block(&r, &[], &[]).unwrap();
		let before = block.clone();
		let bad = [
			(modifier(id(&r, "health"), ModifierOp::Add, 1.0, 1), ResourcefulError::NotAnAttribute),
			(modifier(StatId(99), ModifierOp::Add, 1.0, 1), ResourcefulError::UnknownStat),
			(modifier(id(&r, "speed"), ModifierOp::Add, f64::INFINITY, 1), ResourcefulError::NonFinite),
		];
		for (m, err) in bad {
			assert_eq!(refresh(&mut block, &r, &[m]), Err(err));
			assert_eq!(block, before);
		}
	}

	#[test]
	fn resources_start_at_max_or_zero_and_accept_overrides() {
		let r = registry();
		let block = new_stat_block(&r, &[], &[]).unwrap();
		assert_eq!(resource_value(&block, &r, id(&r, "health")), Ok(100.0));
		assert_eq!(resource_max(&block, &r, id(&r, "health")), Ok(Some(100.0)));
		assert_eq!(resource_value(&block, &r, id(&r, "gold")), Ok(0.0));
		assert_eq!(resource_max(&block, &r, id(&r, "gold")), Ok(None));

		let custom = new_stat_block(
			&r,
			&[(id(&r, "health_max"), 50.0)],
			&[(id(&r, "health"), 20.5), (id(&r, "gold"), 7.0)],
		)
		.unwrap();
		assert_eq!(resource_value(&custom, &r, id(&r, "health")), Ok(20.5));
		assert_eq!(resource_value(&custom, &r, id(&r, "gold")), Ok(7.0));
		// Override above max is clamped.
		let over = new_stat_block(&r, &[], &[(id(&r, "health"), 500.0)]).unwrap();
		assert_eq!(resource_value(&over, &r, id(&r, "health")), Ok(100.0));
	}

	#[test]
	fn modify_and_set_clamp_and_report_change() {
		let r = registry();
		let health = id(&r, "health");
		let gold = id(&r, "gold");
		let mut block = new_stat_block(&r, &[], &[]).unwrap();
		assert_eq!(
			modify_resource(&mut block, &r, health, -30.5),
			Ok(ResourceChange {
				previous: 100.0,
				current: 69.5
			})
		);
		assert_eq!(modify_resource(&mut block, &r, health, 1000.0).unwrap().current, 100.0);
		assert_eq!(modify_resource(&mut block, &r, health, -1000.0).unwrap().current, 0.0);
		assert_eq!(set_resource(&mut block, &r, gold, 1e9).unwrap().current, 1e9);
		assert_eq!(set_resource(&mut block, &r, gold, -5.0).unwrap().current, 0.0);
		assert_eq!(
			modify_resource(&mut block, &r, id(&r, "speed"), 1.0),
			Err(ResourcefulError::NotAResource)
		);
		assert_eq!(modify_resource(&mut block, &r, StatId(99), 1.0), Err(ResourcefulError::UnknownStat));
		assert_eq!(modify_resource(&mut block, &r, health, f64::NAN), Err(ResourcefulError::NonFinite));
	}

	#[test]
	fn lowering_max_reclamps_and_removing_modifier_restores() {
		let r = registry();
		let health = id(&r, "health");
		let health_max = id(&r, "health_max");
		let mut block = new_stat_block(&r, &[], &[]).unwrap();
		let mut modifiers = vec![modifier(health_max, ModifierOp::Percent, -50.0, 7)];
		refresh(&mut block, &r, &modifiers).unwrap();
		assert_eq!(resource_max(&block, &r, health), Ok(Some(50.0)));
		assert_eq!(resource_value(&block, &r, health), Ok(50.0));

		assert_eq!(remove_modifiers_by_source(&mut modifiers, 99), 0);
		assert_eq!(remove_modifiers_by_source(&mut modifiers, 7), 1);
		refresh(&mut block, &r, &modifiers).unwrap();
		assert_eq!(resource_max(&block, &r, health), Ok(Some(100.0)));
		// The value lost to the clamp is not restored.
		assert_eq!(resource_value(&block, &r, health), Ok(50.0));
	}

	#[test]
	fn pay_is_all_or_nothing() {
		let r = registry();
		let health = id(&r, "health");
		let gold = id(&r, "gold");
		let mut block = new_stat_block(&r, &[], &[(gold, 10.0)]).unwrap();
		let affordable = [
			Cost {
				stat: gold,
				amount: 4.0,
			},
			Cost {
				stat: health,
				amount: 0.5,
			},
		];
		assert_eq!(pay(&mut block, &r, &affordable), Ok(()));
		assert_eq!(resource_value(&block, &r, gold), Ok(6.0));
		assert_eq!(resource_value(&block, &r, health), Ok(99.5));

		let before = block.clone();
		// Summed per resource: 4 + 4 > 6.
		let too_much = [
			Cost {
				stat: gold,
				amount: 4.0,
			},
			Cost {
				stat: gold,
				amount: 4.0,
			},
		];
		assert_eq!(can_pay(&block, &r, &too_much), Ok(false));
		assert_eq!(pay(&mut block, &r, &too_much), Err(ResourcefulError::Insufficient));
		assert_eq!(block, before);
		assert_eq!(
			pay(
				&mut block,
				&r,
				&[Cost {
					stat: gold,
					amount: -1.0
				}]
			),
			Err(ResourcefulError::NegativeCost)
		);
	}
}
