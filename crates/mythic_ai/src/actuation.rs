//! Tactical layer: carry out the goal. Port of Unreal `Actuation.cpp`, `Roaming.cpp`,
//! `Fleeing.cpp` and the movement half of `Attacking.cpp`, with Kotlin's healing and
//! combat ability choice (`Healing.kt`, `Combat.kt`). Movement goes through a
//! `NavRequest` to the character's DetourCrowd agent instead of `AAIController::MoveTo`.

use super::knowledge::known_location;
use super::timers::{self, is_expired, set, with_timer, TimerId};
use super::decision::{heal_reach, ready_heal};
use super::{
	Ability, ActionRequest, Actuation, AttackOption, Goal, GoalStatus, Intellect, NavRequest, ThinkContext, ZoneReach,
};
use mythic_ids::CharacterId;
use mythic_math::Vector3;
use mythic_nav::{MoveState, NavMesh};

/// Roam destinations count as reached within this, m (Unreal 300 cm / 2).
pub const ROAM_ACCEPTANCE_RADIUS: f32 = 1.5;
/// Give up on a roam destination after this long, s.
pub const ROAM_TIMEOUT: f32 = 20.0;
/// How often a fleeing character picks a new flee location, s.
pub const FLEE_REPLAN_INTERVAL: f32 = 0.3;
/// How far ahead (away from the pursuer) to look for a flee location, m (Unreal 2000 cm).
pub const FLEE_RANGE: f32 = 20.0;
/// A flee location must be at least this far from the pursuer, m (Unreal 300 cm).
pub const FLEE_MIN_DISTANCE: f32 = 3.0;
/// Attack reach for a combatant without weapons (it still closes in and faces), m.
pub const ATTACK_RANGE: f32 = 2.0;
/// Chase to this fraction of the longest weapon range (Unreal `getAttackRange`).
pub const ATTACK_RANGE_FACTOR: f32 = 0.9;
/// Approach as if the range were this much shorter, so targets at the edge of the
/// range do not cause stutter (Unreal `rangeMargin`), m.
pub const ATTACK_RANGE_MARGIN: f32 = 0.75;
/// Closer than this the attacker tracks the target's real position rather than its
/// last-known one (Unreal `heuristicAcquisitionRange`, 500 cm), m.
pub const HEURISTIC_ACQUISITION_RANGE: f32 = 5.0;
/// Within this the attacker turns to face its target even out of attack range, m.
pub const INTERACTION_RANGE: f32 = 3.0;
/// Attack re-request rate bounds, s (Unreal `getUpdateFrequency(…, 0.05, 0.3)`).
pub const ATTACK_UPDATE_MIN: f32 = 0.05;
pub const ATTACK_UPDATE_MAX: f32 = 0.3;
/// Heal from within this fraction of a heal's reach, m.
pub const HEAL_RANGE_FACTOR: f32 = 0.9;
/// How often a healer re-requests movement toward the ally it heals, s.
pub const HEAL_REPLAN_INTERVAL: f32 = 0.3;

/// Unreal `onGoalChanged`: drop timers and any facing, and stop the current move.
pub fn on_goal_changed(actuation: &mut Actuation) -> NavRequest {
	timers::clear(&mut actuation.timers);
	actuation.move_target = None;
	actuation.face_target = None;
	NavRequest::Stop
}

/// Unreal `actuate`. May push feedback into the decision (goal status, attack blacklist).
pub fn actuate(intellect: &mut Intellect, ctx: &ThinkContext, rng: &mut u64) -> Option<NavRequest> {
	let actuation = &mut intellect.actuation;
	timers::update(&mut actuation.timers, ctx.elapsed);
	if actuation.short_term_thinking > 0.0 {
		actuation.short_term_thinking = (actuation.short_term_thinking - ctx.elapsed).max(0.0);
		return None;
	}
	match intellect.decision.goal {
		Goal::Idle => None,
		Goal::Roam { destination } => roam(actuation, ctx, destination),
		Goal::Flee { from } => flee(intellect, ctx, from, rng),
		Goal::Attack { target } => attack(intellect, ctx, target),
		Goal::Heal { target } => heal(intellect, ctx, target),
	}
}

fn roam(actuation: &mut Actuation, ctx: &ThinkContext, destination: Vector3) -> Option<NavRequest> {
	if ctx.me.position.horizontal_distance(destination) <= ROAM_ACCEPTANCE_RADIUS {
		actuation.status = GoalStatus::Completed;
		actuation.move_target = None;
		return Some(NavRequest::Stop);
	}
	if actuation.move_target == Some(destination) {
		if ctx.movement == MoveState::Failed || is_expired(&actuation.timers, TimerId::RoamTimeout) {
			actuation.status = GoalStatus::Unachievable;
			actuation.move_target = None;
			return Some(NavRequest::Stop);
		}
		// The crowd dropped the request (e.g. the navmesh was rebuilt): ask again.
		return (ctx.movement == MoveState::None).then_some(NavRequest::MoveTo(destination));
	}
	actuation.move_target = Some(destination);
	set(&mut actuation.timers, TimerId::RoamTimeout, ROAM_TIMEOUT);
	Some(NavRequest::MoveTo(destination))
}

fn flee(intellect: &mut Intellect, ctx: &ThinkContext, from: CharacterId, rng: &mut u64) -> Option<NavRequest> {
	if !with_timer(&mut intellect.actuation.timers, TimerId::Flee, FLEE_REPLAN_INTERVAL) {
		return None;
	}
	let pursuer = known_location(&intellect.knowledge, from, f64::INFINITY, ctx.now)
		.or_else(|| ctx.observed(from).map(|o| o.position))?;
	let location = find_flee_location(ctx.nav?, ctx.me.position, pursuer, rng)?;
	intellect.actuation.move_target = Some(location);
	Some(NavRequest::MoveTo(location))
}

/// Unreal `findFleeLocation`: the navmesh point nearest a spot straight away from the
/// pursuer, else any reachable point, as long as it is not next to the pursuer.
pub fn find_flee_location(nav: &NavMesh, me: Vector3, pursuer: Vector3, rng: &mut u64) -> Option<Vector3> {
	let (dx, dy) = (me.x - pursuer.x, me.y - pursuer.y);
	let length = (dx * dx + dy * dy).sqrt();
	let (ax, ay) = if length > 1e-3 { (dx / length, dy / length) } else { (0.0, 1.0) };
	let ahead = Vector3::new(me.x + ax * FLEE_RANGE, me.y + ay * FLEE_RANGE, me.z);
	let far_enough = |p: Vector3| p.horizontal_distance(pursuer) > FLEE_MIN_DISTANCE;
	let extent = FLEE_RANGE * 2.0;
	nav.nearest_point(ahead.to_array(), [extent, extent, extent])
		.map(Vector3::from_array)
		.filter(|p| far_enough(*p))
		.or_else(|| {
			nav.random_point_around(me.to_array(), FLEE_RANGE * 2.0, rng)
				.map(Vector3::from_array)
				.filter(|p| far_enough(*p))
		})
}

/// How close to get: `ATTACK_RANGE_FACTOR` × the longest weapon's reach, or
/// `ATTACK_RANGE` without weapons.
pub fn attack_range(attacks: &[AttackOption]) -> f32 {
	attacks
		.iter()
		.map(|a| a.range * ATTACK_RANGE_FACTOR)
		.max_by(f32::total_cmp)
		.unwrap_or(ATTACK_RANGE)
}

/// Unreal `getReadyAttackAccessory`: the ready weapon with the shortest reach that still
/// covers `distance` (melee up close, missiles farther out).
pub fn ready_attack(attacks: &[AttackOption], distance: f32) -> Option<&AttackOption> {
	attacks
		.iter()
		.filter(|a| a.ready && distance <= a.range * ATTACK_RANGE_FACTOR)
		.min_by(|a, b| a.range.total_cmp(&b.range))
}

/// Unreal `getUpdateFrequency`: re-request faster the closer the target.
fn attack_update_interval(range: f32, distance: f32) -> f32 {
	let unit = distance.clamp(0.0, range) / range;
	ATTACK_UPDATE_MIN + (ATTACK_UPDATE_MAX - ATTACK_UPDATE_MIN) * unit
}

fn attack(intellect: &mut Intellect, ctx: &ThinkContext, target: CharacterId) -> Option<NavRequest> {
	let Some(known) = known_location(&intellect.knowledge, target, super::decision::KNOWN_TARGET_MAX_AGE, ctx.now)
	else {
		// Lost track of the target: give up on it for a while.
		let decision = &mut intellect.decision;
		decision.goal = Goal::Idle;
		decision.attacking_blacklist.push(target);
		decision.nearest_known_enemy = None;
		intellect.actuation.face_target = None;
		intellect.actuation.move_target = None;
		return Some(NavRequest::Stop);
	};
	let me = ctx.me.position;
	let actual = ctx.observed(target).map_or(known, |o| o.position);
	let use_actual = actual.horizontal_distance(known) < HEURISTIC_ACQUISITION_RANGE
		|| me.horizontal_distance(actual) < HEURISTIC_ACQUISITION_RANGE;
	let target_location = if use_actual { actual } else { known };
	let distance = me.horizontal_distance(target_location);

	let actuation = &mut intellect.actuation;
	let range = attack_range(ctx.attacks);
	let in_range = distance <= range;
	actuation.face_target = (in_range || distance < INTERACTION_RANGE).then_some(target_location);

	// Use an ability or fire a ready weapon that reaches (Unreal getReadyAttackAccessory →
	// tryUseAbilityEffect). The target is known, so perception's line of sight stands in for
	// Unreal's obstruction trace; walls still stop missiles.
	if ctx.observed(target).is_some() {
		if let Some(action) = combat_action(ctx, target, distance) {
			actuation.action = Some(action);
		}
	}

	let interval = attack_update_interval(range * 2.0, distance);
	if !with_timer(&mut actuation.timers, TimerId::Attack, interval) {
		return None;
	}
	let range_short = (range - ATTACK_RANGE_MARGIN).max(0.0);
	if distance > range_short {
		actuation.move_target = Some(target_location);
		Some(NavRequest::MoveTo(target_location))
	} else {
		actuation.move_target = None;
		Some(NavRequest::Stop)
	}
}

/// What to use on `target`, `distance` m away, in Kotlin's order (`processCombatTarget`):
/// conceal when not hidden, then a zone that lands on the target, then the ready weapon
/// that reaches, else a summon. Only ready options count.
pub fn combat_action(ctx: &ThinkContext, target: CharacterId, distance: f32) -> Option<ActionRequest> {
	let use_on = |accessory, target| Some(ActionRequest { accessory, target });
	let ready = |test: &dyn Fn(Ability) -> bool| ctx.abilities.iter().find(|a| a.ready && test(a.ability));
	if !ctx.me.hidden {
		if let Some(conceal) = ready(&|a| a == Ability::Conceal) {
			return use_on(conceal.accessory, ctx.me.character);
		}
	}
	if let Some(zone) = ready(&|a| matches!(a, Ability::Zone(reach) if zone_reaches(reach, distance))) {
		return use_on(zone.accessory, target);
	}
	if let Some(weapon) = ready_attack(ctx.attacks, distance) {
		return use_on(weapon.accessory, target);
	}
	ready(&|a| a == Ability::Summon).and_then(|summon| use_on(summon.accessory, target))
}

/// Whether a zone placed per `reach` covers a target `distance` m away.
fn zone_reaches(reach: ZoneReach, distance: f32) -> bool {
	match reach {
		ZoneReach::AtTarget => true,
		ZoneReach::AtSelf { radius } => distance <= radius * ATTACK_RANGE_FACTOR,
		ZoneReach::Aimed { range } => distance <= range * ATTACK_RANGE_FACTOR,
	}
}

/// Heal `target`: itself at once; an ally once within `HEAL_RANGE_FACTOR` of the heal's
/// reach, walking toward it until then and facing it to heal.
fn heal(intellect: &mut Intellect, ctx: &ThinkContext, target: CharacterId) -> Option<NavRequest> {
	let actuation = &mut intellect.actuation;
	if target == ctx.me.character {
		let option = ready_heal(ctx.abilities, |own, _| own)?;
		actuation.action = Some(ActionRequest {
			accessory: option.accessory,
			target,
		});
		return None;
	}
	let (Some(ally), Some(option)) = (ctx.observed(target), ready_heal(ctx.abilities, |_, allies| allies)) else {
		return None;
	};
	if ctx.me.position.distance(ally.position) <= heal_reach(option) * HEAL_RANGE_FACTOR {
		actuation.face_target = Some(ally.position);
		actuation.action = Some(ActionRequest {
			accessory: option.accessory,
			target,
		});
		return actuation.move_target.take().map(|_| NavRequest::Stop);
	}
	actuation.face_target = None;
	if !with_timer(&mut actuation.timers, TimerId::Heal, HEAL_REPLAN_INTERVAL) {
		return None;
	}
	actuation.move_target = Some(ally.position);
	Some(NavRequest::MoveTo(ally.position))
}

#[cfg(test)]
mod tests {
	use super::super::test_support::*;
	use super::super::{think, Observed};
	use super::*;
	use crate::AiProfile;

	#[test]
	fn roam_requests_once_then_completes_on_arrival() {
		let factions = factions();
		let none: [Observed; 0] = [];
		let mut ctx = context(observer(AiProfile::default()), &none, &factions, None);
		let mut i = Intellect::default();
		let destination = Vector3::new(10.0, 0.0, 0.0);
		i.decision.goal = Goal::Roam { destination };
		let mut rng = 1;
		assert_eq!(actuate(&mut i, &ctx, &mut rng), Some(NavRequest::MoveTo(destination)));
		ctx.movement = MoveState::Valid;
		assert_eq!(actuate(&mut i, &ctx, &mut rng), None);
		ctx.me.position = Vector3::new(9.0, 0.5, 0.0);
		assert_eq!(actuate(&mut i, &ctx, &mut rng), Some(NavRequest::Stop));
		assert_eq!(i.actuation.status, GoalStatus::Completed);
	}

	#[test]
	fn failed_or_timed_out_roam_is_unachievable() {
		let factions = factions();
		let none: [Observed; 0] = [];
		let mut ctx = context(observer(AiProfile::default()), &none, &factions, None);
		let mut i = Intellect::default();
		i.decision.goal = Goal::Roam {
			destination: Vector3::new(10.0, 0.0, 0.0),
		};
		let mut rng = 1;
		actuate(&mut i, &ctx, &mut rng);
		ctx.movement = MoveState::Failed;
		assert_eq!(actuate(&mut i, &ctx, &mut rng), Some(NavRequest::Stop));
		assert_eq!(i.actuation.status, GoalStatus::Unachievable);

		let mut i = Intellect::default();
		i.decision.goal = Goal::Roam {
			destination: Vector3::new(10.0, 0.0, 0.0),
		};
		ctx.movement = MoveState::Pending;
		actuate(&mut i, &ctx, &mut rng);
		ctx.elapsed = ROAM_TIMEOUT;
		assert_eq!(actuate(&mut i, &ctx, &mut rng), Some(NavRequest::Stop));
		assert_eq!(i.actuation.status, GoalStatus::Unachievable);
	}

	#[test]
	fn short_term_thinking_pauses_actuation() {
		let factions = factions();
		let none: [Observed; 0] = [];
		let ctx = context(observer(AiProfile::default()), &none, &factions, None);
		let mut i = Intellect::default();
		i.decision.goal = Goal::Roam {
			destination: Vector3::new(10.0, 0.0, 0.0),
		};
		i.actuation.short_term_thinking = 0.15;
		let mut rng = 1;
		assert_eq!(actuate(&mut i, &ctx, &mut rng), None);
		assert_eq!(actuate(&mut i, &ctx, &mut rng), None);
		assert!(matches!(actuate(&mut i, &ctx, &mut rng), Some(NavRequest::MoveTo(_))));
	}

	#[test]
	fn flee_location_is_away_from_the_pursuer() {
		let nav = flat_nav();
		let mut rng = 3;
		let me = Vector3::new(0.0, 0.0, 0.0);
		let pursuer = Vector3::new(-5.0, 0.0, 0.0);
		let p = find_flee_location(&nav, me, pursuer, &mut rng).unwrap();
		assert!(p.x > 15.0, "{p:?}");
		assert!(p.horizontal_distance(pursuer) > FLEE_MIN_DISTANCE);
	}

	#[test]
	fn attacker_closes_in_then_stops_and_faces() {
		let factions = factions();
		let mut me = observer(AiProfile {
			combatant: true,
			..AiProfile::default()
		});
		let far = [observed(2, 10.0, 0.0, PLAYER)];
		let mut i = Intellect::default();
		let mut rng = 1;
		let request = think(&mut i, &context(me, &far, &factions, None), &mut rng);
		assert_eq!(i.decision.goal, Goal::Attack { target: CharacterId(2) });
		assert_eq!(request, Some(NavRequest::MoveTo(Vector3::new(10.0, 0.0, 0.0))));
		assert_eq!(i.actuation.face_target, None);

		me.position = Vector3::new(9.0, 0.0, 0.0);
		let mut ctx = context(me, &far, &factions, None);
		ctx.elapsed = 1.0;
		assert_eq!(think(&mut i, &ctx, &mut rng), Some(NavRequest::Stop));
		assert_eq!(i.actuation.face_target, Some(Vector3::new(10.0, 0.0, 0.0)));
	}

	#[test]
	fn weapon_choice_follows_range_and_readiness() {
		use mythic_ids::AccessoryId;
		let claws = AttackOption {
			accessory: AccessoryId(1),
			range: 2.0,
			ready: true,
		};
		let spit = AttackOption {
			accessory: AccessoryId(2),
			range: 20.0,
			ready: true,
		};
		assert_eq!(attack_range(&[]), ATTACK_RANGE);
		assert_eq!(attack_range(&[claws, spit]), 18.0);
		assert_eq!(ready_attack(&[spit, claws], 1.0), Some(&claws));
		assert_eq!(ready_attack(&[spit, claws], 10.0), Some(&spit));
		assert_eq!(ready_attack(&[spit, claws], 19.0), None);
		let cooling = AttackOption { ready: false, ..claws };
		assert_eq!(ready_attack(&[spit, cooling], 1.0), Some(&spit));
	}

	#[test]
	fn attacker_in_range_requests_its_ready_weapon() {
		use mythic_ids::AccessoryId;
		let factions = factions();
		let mut me = observer(AiProfile {
			combatant: true,
			..AiProfile::default()
		});
		me.position = Vector3::new(9.0, 0.0, 0.0);
		let target = [observed(2, 10.0, 0.0, PLAYER)];
		let weapons = [AttackOption {
			accessory: AccessoryId(5),
			range: 2.0,
			ready: true,
		}];
		let mut ctx = context(me, &target, &factions, None);
		ctx.attacks = &weapons;
		let mut i = Intellect::default();
		think(&mut i, &ctx, &mut 1);
		assert_eq!(
			i.actuation.action,
			Some(ActionRequest {
				accessory: AccessoryId(5),
				target: CharacterId(2)
			})
		);
		// Out of range: no attack.
		ctx.me.position = Vector3::new(0.0, 0.0, 0.0);
		let mut i = Intellect::default();
		think(&mut i, &ctx, &mut 1);
		assert_eq!(i.actuation.action, None);
	}

	#[test]
	fn attacker_that_loses_its_target_blacklists_it() {
		let factions = factions();
		let me = observer(AiProfile {
			combatant: true,
			..AiProfile::default()
		});
		let mut i = Intellect::default();
		i.decision.goal = Goal::Attack { target: CharacterId(2) };
		i.decision.nearest_known_enemy = Some(CharacterId(2));
		let none: [Observed; 0] = [];
		let mut rng = 1;
		assert_eq!(actuate(&mut i, &context(me, &none, &factions, None), &mut rng), Some(NavRequest::Stop));
		assert_eq!(i.decision.goal, Goal::Idle);
		assert_eq!(i.decision.attacking_blacklist, vec![CharacterId(2)]);
		assert_eq!(i.decision.nearest_known_enemy, None);
	}

	#[test]
	fn goal_change_stops_and_clears() {
		let factions = factions();
		let near = [observed(2, 5.0, 0.0, PLAYER)];
		let mut i = Intellect::default();
		i.actuation.face_target = Some(Vector3::ZERO);
		let mut rng = 1;
		// Fleeing without a navmesh: no flee location, so the goal-change Stop stands.
		let ctx = context(observer(AiProfile::default()), &near, &factions, None);
		assert_eq!(think(&mut i, &ctx, &mut rng), Some(NavRequest::Stop));
		assert_eq!(i.decision.goal, Goal::Flee { from: CharacterId(2) });
		assert_eq!(i.actuation.face_target, None);
	}

	fn ability(id: u32, ability: Ability) -> crate::AbilityOption {
		crate::AbilityOption {
			accessory: mythic_ids::AccessoryId(id),
			ready: true,
			ability,
		}
	}

	#[test]
	fn combat_abilities_follow_kotlins_order() {
		use mythic_ids::AccessoryId;
		let factions = factions();
		let target = [observed(2, 10.0, 0.0, PLAYER)];
		let claws = [AttackOption {
			accessory: AccessoryId(1),
			range: 2.0,
			ready: true,
		}];
		let vanish = ability(2, Ability::Conceal);
		let ring = ability(3, Ability::Zone(ZoneReach::AtTarget));
		let pet = ability(4, Ability::Summon);
		let use_on = |accessory, target| Some(ActionRequest { accessory: AccessoryId(accessory), target: CharacterId(target) });
		let options = [pet, ring, vanish];
		let mut ctx = context(observer(AiProfile::default()), &target, &factions, None);
		ctx.attacks = &claws;
		ctx.abilities = &options;
		assert_eq!(combat_action(&ctx, CharacterId(2), 1.0), use_on(2, 1), "conceal first, on itself");
		ctx.me.hidden = true;
		assert_eq!(combat_action(&ctx, CharacterId(2), 1.0), use_on(3, 2), "then a zone at the target");
		let no_ring = [pet, vanish];
		ctx.abilities = &no_ring;
		assert_eq!(combat_action(&ctx, CharacterId(2), 1.0), use_on(1, 2), "then a weapon in reach");
		assert_eq!(combat_action(&ctx, CharacterId(2), 10.0), use_on(4, 2), "else a summon");
		let cooling = [crate::AbilityOption { ready: false, ..pet }];
		ctx.abilities = &cooling;
		assert_eq!(combat_action(&ctx, CharacterId(2), 10.0), None);

		// Zones placed at the user or along the aim count only when they reach.
		let ring_here = [ability(5, Ability::Zone(ZoneReach::AtSelf { radius: 4.0 }))];
		ctx.attacks = &[];
		ctx.abilities = &ring_here;
		assert_eq!(combat_action(&ctx, CharacterId(2), 3.0), use_on(5, 2));
		assert_eq!(combat_action(&ctx, CharacterId(2), 5.0), None);
		let lobbed = [ability(6, Ability::Zone(ZoneReach::Aimed { range: 20.0 }))];
		ctx.abilities = &lobbed;
		assert_eq!(combat_action(&ctx, CharacterId(2), 17.0), use_on(6, 2));
		assert_eq!(combat_action(&ctx, CharacterId(2), 19.0), None);
	}

	#[test]
	fn a_healer_walks_to_its_ally_then_heals_it() {
		let factions = factions();
		let mut ally = observed(3, 10.0, 0.0, MONSTERS);
		ally.health = 0.4;
		let others = [ally];
		let mend = [ability(
			7,
			Ability::Heal {
				reach: crate::HealReach::Target { range: 5.0 },
				own: true,
				allies: true,
			},
		)];
		let mut ctx = context(observer(AiProfile::default()), &others, &factions, None);
		ctx.abilities = &mend;
		let mut i = Intellect::default();
		let mut rng = 1;
		assert_eq!(think(&mut i, &ctx, &mut rng), Some(NavRequest::MoveTo(Vector3::new(10.0, 0.0, 0.0))));
		assert_eq!(i.decision.goal, Goal::Heal { target: CharacterId(3) });
		assert_eq!(i.actuation.action, None);

		ctx.me.position = Vector3::new(6.0, 0.0, 0.0);
		ctx.elapsed = 1.0;
		assert_eq!(think(&mut i, &ctx, &mut rng), Some(NavRequest::Stop));
		assert_eq!(
			i.actuation.action,
			Some(ActionRequest {
				accessory: mythic_ids::AccessoryId(7),
				target: CharacterId(3)
			})
		);
		assert_eq!(i.actuation.face_target, Some(Vector3::new(10.0, 0.0, 0.0)));
	}

	#[test]
	fn a_wounded_character_uses_its_heal_on_itself() {
		let factions = factions();
		let none: [Observed; 0] = [];
		let salve = [ability(
			8,
			Ability::Heal {
				reach: crate::HealReach::Holder,
				own: true,
				allies: false,
			},
		)];
		let mut me = observer(AiProfile::default());
		me.health = 0.5;
		let mut ctx = context(me, &none, &factions, None);
		ctx.abilities = &salve;
		let mut i = Intellect::default();
		think(&mut i, &ctx, &mut 1);
		assert_eq!(
			i.actuation.action,
			Some(ActionRequest {
				accessory: mythic_ids::AccessoryId(8),
				target: CharacterId(1)
			})
		);
	}
}
