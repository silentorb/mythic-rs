//! AI for characters whose body an AI controller possesses. A port of the Unreal
//! `Source/Intelligence` module: plain-data records (`Intellect` = knowledge +
//! decision + actuation) changed by free functions, one file per layer.
//!
//! Layers, in think order:
//! - `knowledge`: perception (who is where, last seen when).
//! - `decision`: strategic goal (`Goal`), routed in a fixed priority order.
//! - `actuation`: tactical; turns the goal into a `NavRequest` and a facing target.
//!
//! Steering (the crowd agent's velocity into a `MoveIntent`) is character-side:
//! `mythic_characters::steering`.
//!
//! `schedule` spreads thinks across steps; DetourCrowd's path queue spreads path
//! searches. See docs/features/ai.md.

pub mod actuation;
pub mod decision;
pub mod knowledge;
pub mod schedule;
pub mod timers;

use mythic_factions::{FactionId, Factions, Relationship};
use mythic_ids::{AccessoryId, CharacterId};
use mythic_math::Vector3;
use mythic_nav::{MoveState, NavMesh};
use timers::Timers;

/// AI tuning from a character definition's optional `"ai"` object.
/// See docs/features/ai.md.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AiProfile {
	/// Pursues known enemies (attack goal) instead of fleeing them.
	pub combatant: bool,
	/// Never flees (Unreal `Tag_Actor_Intelligence_Fearless`).
	pub fearless: bool,
	/// Perception radius, m.
	pub sight_range: f32,
	/// Maximum yaw rate, rad/s (Unreal `maxTurnRate`).
	pub turn_rate: f32,
	/// When it roams with nothing better to do (Kotlin `Personality.roaming`).
	pub roaming: Roaming,
}

/// When a mind with nothing better to do roams (Kotlin `Roaming`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Roaming {
	/// Always (Kotlin `roaming`).
	#[default]
	Always,
	/// Stands still until it first knows of an enemy, then roams for good (Kotlin
	/// `roamWhenAlerted`).
	WhenAlerted,
	/// Never: it stands where it is (Kotlin `none`).
	Never,
}

impl Default for AiProfile {
	fn default() -> Self {
		Self {
			combatant: false,
			fearless: false,
			sight_range: 25.0,
			turn_rate: std::f32::consts::TAU,
			roaming: Roaming::Always,
		}
	}
}

/// One AI controller's mind (Unreal `FIntellect`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Intellect {
	pub knowledge: Knowledge,
	pub decision: Decision,
	pub actuation: Actuation,
	/// Sim tick of the next think; `None` until first scheduled.
	pub next_think_tick: Option<u64>,
	/// Sim time of the last think; `None` before the first.
	pub last_think_time: Option<f64>,
}

/// What this mind has perceived (Unreal `FKnowledge` over `UAIPerceptionComponent`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Knowledge {
	pub known: Vec<KnownCharacter>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KnownCharacter {
	pub character: CharacterId,
	/// Where it was last seen.
	pub location: Vector3,
	/// Sim time it was last seen.
	pub seen_at: f64,
}

/// Strategic goal (Unreal `GoalType` + `FDecisionGoalState`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Goal {
	#[default]
	Idle,
	Roam {
		destination: Vector3,
	},
	Flee {
		from: CharacterId,
	},
	/// Chase and face `target`, using a ready weapon once in its range.
	Attack {
		target: CharacterId,
	},
	/// Heal `target` (itself or a wounded ally) with a ready heal, moving within its reach
	/// first (Kotlin `checkSelfHealing` / `checkHealing`).
	Heal {
		target: CharacterId,
	},
}

/// Same goal type, ignoring its data (Unreal compared `GoalType` only).
pub fn same_kind(a: &Goal, b: &Goal) -> bool {
	std::mem::discriminant(a) == std::mem::discriminant(b)
}

/// Unreal `FDecisionState`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Decision {
	pub goal: Goal,
	pub previous_goal: Goal,
	/// Cached because enemy presence disrupts every other decision.
	pub nearest_known_enemy: Option<CharacterId>,
	/// Seconds the current goal type has been held.
	pub reevaluation: f32,
	pub timers: Timers,
	/// Targets that could not be attacked; cleared every few seconds.
	pub attacking_blacklist: Vec<CharacterId>,
	/// It has known of an enemy at some point (Kotlin `isAlerted`; never cleared).
	pub alerted: bool,
}

/// Feedback from actuation to decision that the current goal cannot be met
/// (Unreal `ActuationGoalStatus`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GoalStatus {
	#[default]
	Pursuing,
	Completed,
	Unachievable,
}

/// Unreal `FActuation`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Actuation {
	pub status: GoalStatus,
	/// The location the last `NavRequest::MoveTo` asked for.
	pub move_target: Option<Vector3>,
	/// Steering turns the body toward this instead of its movement direction.
	pub face_target: Option<Vector3>,
	pub timers: Timers,
	/// Seconds of pause before actuating again (Unreal `shortTermThinking`).
	pub short_term_thinking: f32,
	/// An accessory use chosen by the last think; the sim takes it right after.
	pub action: Option<ActionRequest>,
}

/// Equip `accessory` and use its primary effect on `target` (the thinker itself for
/// self uses).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionRequest {
	pub accessory: AccessoryId,
	pub target: CharacterId,
}

/// One held weapon the thinker could use (built by the sim from activatable accessories
/// whose primary effect is an attack).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AttackOption {
	pub accessory: AccessoryId,
	/// Reach, m.
	pub range: f32,
	/// Off cooldown and affordable.
	pub ready: bool,
}

/// One held non-attack accessory the thinker could use, by what its primary effect does
/// (built by the sim, which reads the definitions). See docs/features/ai.md (Abilities).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AbilityOption {
	pub accessory: AccessoryId,
	/// Off cooldown and affordable.
	pub ready: bool,
	pub ability: Ability,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ability {
	/// Restores health. `own` / `allies`: whether it can heal the user / its allies.
	Heal { reach: HealReach, own: bool, allies: bool },
	/// Hides the user from enemies (adds a status with a `hidden` effect).
	Conceal,
	/// Summons a character in front of the user.
	Summon,
	/// Places a hazard zone.
	Zone(ZoneReach),
}

/// Whom a heal reaches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HealReach {
	/// The user only.
	Holder,
	/// One chosen character within `range` m.
	Target { range: f32 },
	/// Everyone within `range` m of the user.
	Area { range: f32 },
}

/// Where a zone lands relative to its target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ZoneReach {
	/// At the target's feet, wherever it is.
	AtTarget,
	/// At the user's feet, `radius` m wide.
	AtSelf { radius: f32 },
	/// Where the aim meets something within `range` m.
	Aimed { range: f32 },
}

/// What actuation asks of the character's crowd agent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NavRequest {
	MoveTo(Vector3),
	Stop,
}

/// The thinking character.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observer {
	pub character: CharacterId,
	/// Body position (feet).
	pub position: Vector3,
	pub faction: Option<FactionId>,
	pub profile: AiProfile,
	/// Where its master stands (a summon's, alive and embodied): it roams near there.
	pub master: Option<Vector3>,
	/// Its master, alive or not (a summon's).
	pub master_character: Option<CharacterId>,
	/// Health as a fraction of its maximum (0 to 1).
	pub health: f32,
	/// Hidden from enemies right now.
	pub hidden: bool,
}

/// Another embodied character this step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observed {
	pub character: CharacterId,
	pub position: Vector3,
	pub faction: Option<FactionId>,
	/// Hidden from enemies (a held `hidden` status): enemy minds do not perceive it.
	pub hidden: bool,
	/// Health as a fraction of its maximum (0 to 1).
	pub health: f32,
	/// Its master (a summon's).
	pub master: Option<CharacterId>,
}

/// Everything one think reads. Built by the sim; the AI never reads `World` directly.
pub struct ThinkContext<'a> {
	pub me: Observer,
	/// Every embodied character (may include `me`).
	pub others: &'a [Observed],
	pub factions: &'a Factions,
	/// The thinker's weapons.
	pub attacks: &'a [AttackOption],
	/// The thinker's other usable accessories.
	pub abilities: &'a [AbilityOption],
	pub nav: Option<&'a NavMesh>,
	/// State of this character's crowd move request.
	pub movement: MoveState,
	/// Sim time, s.
	pub now: f64,
	/// Seconds since this mind last thought.
	pub elapsed: f32,
}

impl ThinkContext<'_> {
	pub fn observed(&self, character: CharacterId) -> Option<&Observed> {
		self.others.iter().find(|o| o.character == character)
	}

	/// `other` is the thinker's ally: same or allied faction, or linked through a master
	/// (one is the other's, or both share one), matching the sim's harm and condition rule.
	pub fn is_ally(&self, other: &Observed) -> bool {
		let me = &self.me;
		if other.character == me.character {
			return false;
		}
		let linked = other.master == Some(me.character)
			|| me.master_character == Some(other.character)
			|| (other.master.is_some() && other.master == me.master_character);
		linked || mythic_factions::relationship(self.factions, me.faction, other.faction) == Relationship::Ally
	}
}

/// One think: perceive → decide → actuate. Returns the request for the crowd agent, if
/// it changes. `rng` is xorshift64 state shared by the sim.
pub fn think(intellect: &mut Intellect, ctx: &ThinkContext, rng: &mut u64) -> Option<NavRequest> {
	knowledge::perceive(&mut intellect.knowledge, ctx);
	decision::update_decision(intellect, ctx, rng);
	let changed = !same_kind(&intellect.decision.previous_goal, &intellect.decision.goal);
	let stop = changed.then(|| actuation::on_goal_changed(&mut intellect.actuation));
	actuation::actuate(intellect, ctx, rng).or(stop)
}

#[cfg(test)]
pub(crate) mod test_support {
	use super::*;
	use mythic_factions::parse_factions;

	pub fn factions() -> Factions {
		parse_factions(
			br#"{"factions": ["player", "monsters", "city"], "relationships": [
				{"first": "player", "second": "monsters", "type": "enemy"}
			]}"#,
		)
		.unwrap()
	}

	pub const PLAYER: Option<FactionId> = Some(FactionId(0));
	pub const MONSTERS: Option<FactionId> = Some(FactionId(1));
	pub const CITY: Option<FactionId> = Some(FactionId(2));

	pub fn observer(profile: AiProfile) -> Observer {
		Observer {
			character: CharacterId(1),
			position: Vector3::ZERO,
			faction: MONSTERS,
			profile,
			master: None,
			master_character: None,
			health: 1.0,
			hidden: false,
		}
	}

	pub fn observed(id: u32, x: f32, y: f32, faction: Option<FactionId>) -> Observed {
		Observed {
			character: CharacterId(id),
			position: Vector3::new(x, y, 0.0),
			faction,
			hidden: false,
			health: 1.0,
			master: None,
		}
	}

	pub fn context<'a>(
		me: Observer,
		others: &'a [Observed],
		factions: &'a Factions,
		nav: Option<&'a NavMesh>,
	) -> ThinkContext<'a> {
		ThinkContext {
			me,
			others,
			factions,
			attacks: &[],
			abilities: &[],
			nav,
			movement: MoveState::None,
			now: 0.0,
			elapsed: 0.1,
		}
	}

	/// 60 m square floor at z = 0 (CCW from above).
	pub fn flat_nav() -> NavMesh {
		let h = 30.0;
		NavMesh::build(
			&[[-h, -h, 0.0], [h, -h, 0.0], [h, h, 0.0], [-h, h, 0.0]],
			&[[0, 1, 2], [0, 2, 3]],
			&mythic_nav::NavBuildConfig::default(),
		)
		.expect("flat navmesh")
	}
}
