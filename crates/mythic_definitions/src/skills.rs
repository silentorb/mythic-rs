//! Skills (`data/skills.json`): which attributes are skills, and the data-defined rule by
//! which an effect's skills scale its numbers.
//!
//! A skill is an ordinary attribute (`mythic_resourceful`): characters set levels through
//! stat overrides and accessories modify them like any attribute. See docs/features/skills.md.

use mythic_data::DefinitionError;
use mythic_resourceful::{stat_id, StatId, StatKind, StatRegistry};
use serde::Deserialize;

pub const SKILLS_DOCUMENT: &str = "skills";

/// How the levels of an effect's several skills combine into one level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkillCombine {
	/// The average level.
	Mean,
	/// The lowest level.
	Lowest,
	/// The highest level.
	Highest,
	/// All levels added.
	Sum,
	/// CompuQuest (Kotlin) rule: (Σ levels + the lowest level when there are two or more
	/// skills) / the number of skills.
	MeanPlusLowest,
}

impl SkillCombine {
	/// Combine `levels`; `None` when empty.
	pub fn combine(self, levels: &[f64]) -> Option<f64> {
		if levels.is_empty() {
			return None;
		}
		let count = levels.len() as f64;
		let sum: f64 = levels.iter().sum();
		let lowest = levels.iter().copied().fold(f64::INFINITY, f64::min);
		let highest = levels.iter().copied().fold(f64::NEG_INFINITY, f64::max);
		Some(match self {
			SkillCombine::Mean => sum / count,
			SkillCombine::Lowest => lowest,
			SkillCombine::Highest => highest,
			SkillCombine::Sum => sum,
			SkillCombine::MeanPlusLowest => {
				let bonus = if levels.len() > 1 { lowest } else { 0.0 };
				(sum + bonus) / count
			}
		})
	}
}

/// `multiplier = max(0, base_percent + percent_per_level × combine(levels)) / 100`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkillScaling {
	pub base_percent: f64,
	pub percent_per_level: f64,
	pub combine: SkillCombine,
}

impl Default for SkillScaling {
	/// The identity: skills change nothing.
	fn default() -> Self {
		Self {
			base_percent: 100.0,
			percent_per_level: 0.0,
			combine: SkillCombine::Mean,
		}
	}
}

impl SkillScaling {
	/// The multiplier for an effect whose skills have these effective `levels`; 1 when the
	/// effect has no skills. Never negative.
	pub fn multiplier(&self, levels: &[f64]) -> f64 {
		match self.combine.combine(levels) {
			None => 1.0,
			Some(level) => ((self.base_percent + self.percent_per_level * level) / 100.0).max(0.0),
		}
	}
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkillsDefinition {
	/// The attributes that are skills.
	pub skills: Vec<StatId>,
	pub scaling: SkillScaling,
}

impl SkillsDefinition {
	pub fn is_skill(&self, stat: StatId) -> bool {
		self.skills.contains(&stat)
	}
}

// ---- Raw JSON ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDocument {
	skills: Vec<RawSkill>,
	scaling: Option<RawScaling>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSkill {
	id: String,
	#[allow(dead_code)]
	description: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawScaling {
	base_percent: Option<f64>,
	percent_per_level: Option<f64>,
	combine: Option<String>,
}

fn error(message: impl Into<String>) -> DefinitionError {
	DefinitionError {
		document: SKILLS_DOCUMENT.to_string(),
		message: message.into(),
	}
}

fn parse_combine(value: &str) -> Option<SkillCombine> {
	Some(match value {
		"mean" => SkillCombine::Mean,
		"lowest" => SkillCombine::Lowest,
		"highest" => SkillCombine::Highest,
		"sum" => SkillCombine::Sum,
		"mean_plus_lowest" => SkillCombine::MeanPlusLowest,
		_ => return None,
	})
}

pub fn parse_skills(bytes: &[u8], registry: &StatRegistry) -> Result<SkillsDefinition, DefinitionError> {
	let raw: RawDocument = serde_json::from_slice(bytes).map_err(|e| error(e.to_string()))?;
	let mut skills = Vec::with_capacity(raw.skills.len());
	for skill in &raw.skills {
		let id = stat_id(registry, &skill.id).ok_or_else(|| error(format!("skill '{}' is not a stat", skill.id)))?;
		if matches!(registry.definitions[id.index()].kind, StatKind::Resource { .. }) {
			return Err(error(format!("skill '{}' is not an attribute", skill.id)));
		}
		if skills.contains(&id) {
			return Err(error(format!("duplicate skill '{}'", skill.id)));
		}
		skills.push(id);
	}
	let mut scaling = SkillScaling::default();
	if let Some(raw) = raw.scaling {
		let finite = |field: &str, value: Option<f64>, default: f64| match value {
			None => Ok(default),
			Some(v) if v.is_finite() => Ok(v),
			Some(_) => Err(error(format!("scaling '{field}' must be finite"))),
		};
		scaling.base_percent = finite("base_percent", raw.base_percent, scaling.base_percent)?;
		scaling.percent_per_level = finite("percent_per_level", raw.percent_per_level, scaling.percent_per_level)?;
		if let Some(combine) = raw.combine {
			scaling.combine = parse_combine(&combine).ok_or_else(|| {
				error(format!(
					"unknown combine '{combine}' (expected mean, lowest, highest, sum or mean_plus_lowest)"
				))
			})?;
		}
	}
	Ok(SkillsDefinition { skills, scaling })
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn combine_modes() {
		let levels = [2.0, 1.0, 0.0];
		assert_eq!(SkillCombine::Mean.combine(&levels), Some(1.0));
		assert_eq!(SkillCombine::Lowest.combine(&levels), Some(0.0));
		assert_eq!(SkillCombine::Highest.combine(&levels), Some(2.0));
		assert_eq!(SkillCombine::Sum.combine(&levels), Some(3.0));
		assert_eq!(SkillCombine::MeanPlusLowest.combine(&levels), Some(1.0));
		// One skill: no lowest-level bonus.
		assert_eq!(SkillCombine::MeanPlusLowest.combine(&[2.0]), Some(2.0));
		assert_eq!(SkillCombine::Sum.combine(&[]), None);
	}

	#[test]
	fn kotlin_rule_reproduces_proficiency_examples() {
		let kotlin = SkillScaling {
			base_percent: 70.0,
			percent_per_level: 30.0,
			combine: SkillCombine::MeanPlusLowest,
		};
		let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
		// Viking sword: melee 2 → 130%.
		assert!(close(kotlin.multiplier(&[2.0]), 1.3));
		// Skeleton fire staff: ranged 1, magic 0 → 85%.
		assert!(close(kotlin.multiplier(&[1.0, 0.0]), 0.85));
		// Ninja sai: melee 1, cunning 1 → 115%.
		assert!(close(kotlin.multiplier(&[1.0, 1.0]), 1.15));
		// No skills: unscaled.
		assert_eq!(kotlin.multiplier(&[]), 1.0);
		// Floored at 0.
		assert_eq!(kotlin.multiplier(&[-5.0]), 0.0);
		assert_eq!(SkillScaling::default().multiplier(&[7.0]), 1.0);
	}
}
