//! Strategic layer: pick the goal. Port of Unreal `Decision.cpp` (`routeDeciding`),
//! `CombatDecision.cpp` and `RoamingDecision.cpp`, with Kotlin's healing goals
//! (`Healing.kt`) and roaming personality (`Movement.kt`). Unreal centimeters are meters here.

use super::knowledge::known_location;
use super::timers::{with_timer, TimerId};
use super::{same_kind, Ability, AbilityOption, Goal, GoalStatus, Intellect, Roaming, ThinkContext};
use mythic_factions::is_enemy;
use mythic_ids::CharacterId;

/// How long attack targets stay blacklisted, s.
pub const ATTACKING_BLACKLIST_LIFETIME: f32 = 3.0;
/// How often the nearest known enemy is re-selected, s.
pub const ENEMY_AWARENESS_INTERVAL: f32 = 0.1;
/// A known target older than this is no longer valid, s.
pub const KNOWN_TARGET_MAX_AGE: f64 = 2.0;
/// After this long on one goal, offense re-targets the nearest enemy, s.
pub const REEVALUATION_PERIOD: f32 = 1.0;
/// Non-combatants flee enemies closer than this, m (Unreal 1500 cm).
pub const FLEE_TRIGGER_DISTANCE: f32 = 15.0;
/// Roam destinations are drawn from this radius, m (Unreal 7000 cm).
pub const ROAM_RADIUS: f32 = 70.0;
/// A character with a master roams this near it, m (Kotlin `getAnchoredRoaming`: 2 to 10).
pub const ANCHOR_MIN_DISTANCE: f32 = 2.0;
pub const ANCHOR_MAX_DISTANCE: f32 = 10.0;
/// Pause after choosing a roam destination, s.
pub const NEW_DESTINATION_PAUSE: f32 = 0.5;
/// A character at or below this fraction of its health is healed (Kotlin's self-heal
/// threshold, applied to allies too).
pub const HEAL_BELOW: f32 = 2.0 / 3.0;

/// Unreal `updateDecision`.
pub fn update_decision(intellect: &mut Intellect, ctx: &ThinkContext, rng: &mut u64) {
	super::timers::update(&mut intellect.decision.timers, ctx.elapsed);
	intellect.decision.previous_goal = intellect.decision.goal;
	update_nearest_known_enemy(intellect, ctx);
	route_deciding(intellect, ctx, rng);
	let decision = &mut intellect.decision;
	if same_kind(&decision.previous_goal, &decision.goal) {
		decision.reevaluation += ctx.elapsed;
	} else {
		decision.reevaluation = 0.0;
	}
}

/// Fixed priority (Kotlin `updateGoals`): heal itself, else heal a wounded ally, else
/// fight a known enemy, else flee one, else roam.
fn route_deciding(intellect: &mut Intellect, ctx: &ThinkContext, rng: &mut u64) {
	if update_self_healing(intellect, ctx) || update_ally_healing(intellect, ctx) {
		return;
	}
	// A character that cannot fight or cannot move (stuns, roots) is not modelled yet.
	if intellect.decision.nearest_known_enemy.is_some() && ctx.me.profile.combatant && update_offense(intellect, ctx)
	{
		return;
	}
	if update_fleeing(intellect, ctx) {
		return;
	}
	update_roaming(intellect, ctx, rng);
}

fn update_nearest_known_enemy(intellect: &mut Intellect, ctx: &ThinkContext) {
	let decision = &mut intellect.decision;
	if with_timer(&mut decision.timers, TimerId::AttackingBlacklistLifetime, ATTACKING_BLACKLIST_LIFETIME) {
		decision.attacking_blacklist.clear();
	}
	let refresh = decision.nearest_known_enemy.is_none()
		|| with_timer(&mut decision.timers, TimerId::EnemyAwareness, ENEMY_AWARENESS_INTERVAL);
	if refresh {
		intellect.decision.nearest_known_enemy = nearest_known_enemy(intellect, ctx);
		if intellect.decision.nearest_known_enemy.is_some() {
			intellect.decision.alerted = true;
		}
	}
}

/// A ready heal that `fits` (by its own / allies reach), the one reaching farthest.
pub fn ready_heal(abilities: &[AbilityOption], fits: impl Fn(bool, bool) -> bool) -> Option<&AbilityOption> {
	abilities
		.iter()
		.filter(|a| a.ready && matches!(a.ability, Ability::Heal { own, allies, .. } if fits(own, allies)))
		.max_by(|a, b| heal_reach(a).total_cmp(&heal_reach(b)))
}

/// How far from its user a heal reaches someone else, m (0 for self-only heals).
pub fn heal_reach(option: &AbilityOption) -> f32 {
	match option.ability {
		Ability::Heal {
			reach: super::HealReach::Target { range } | super::HealReach::Area { range },
			..
		} => range,
		_ => 0.0,
	}
}

/// Kotlin `checkSelfHealing`: at or below `HEAL_BELOW` health with a ready heal that
/// reaches itself.
fn update_self_healing(intellect: &mut Intellect, ctx: &ThinkContext) -> bool {
	if ctx.me.health > HEAL_BELOW || ready_heal(ctx.abilities, |own, _| own).is_none() {
		return false;
	}
	intellect.decision.goal = Goal::Heal { target: ctx.me.character };
	true
}

/// Kotlin `checkHealing`: the ally seen lately with the lowest health fraction, if it is
/// at or below `HEAL_BELOW`, with a ready heal that reaches allies.
fn update_ally_healing(intellect: &mut Intellect, ctx: &ThinkContext) -> bool {
	if ready_heal(ctx.abilities, |_, allies| allies).is_none() {
		return false;
	}
	let wounded = intellect
		.knowledge
		.known
		.iter()
		.filter(|k| ctx.now - k.seen_at <= KNOWN_TARGET_MAX_AGE)
		.filter_map(|k| ctx.observed(k.character))
		.filter(|o| ctx.is_ally(o) && o.health <= HEAL_BELOW)
		.min_by(|a, b| a.health.total_cmp(&b.health));
	match wounded {
		Some(ally) => {
			intellect.decision.goal = Goal::Heal { target: ally.character };
			true
		}
		None => false,
	}
}

/// Closest (by last-known location) embodied enemy that is not blacklisted.
pub fn nearest_known_enemy(intellect: &Intellect, ctx: &ThinkContext) -> Option<CharacterId> {
	let me = &ctx.me;
	intellect
		.knowledge
		.known
		.iter()
		.filter(|k| !intellect.decision.attacking_blacklist.contains(&k.character))
		.filter(|k| ctx.observed(k.character).is_some_and(|o| is_enemy(ctx.factions, me.faction, o.faction)))
		.map(|k| (k.character, me.position.distance(k.location)))
		.min_by(|a, b| a.1.total_cmp(&b.1))
		.map(|(character, _)| character)
}

fn is_enemy_a_valid_target(intellect: &Intellect, ctx: &ThinkContext, target: CharacterId) -> bool {
	ctx.observed(target).is_some()
		&& known_location(&intellect.knowledge, target, KNOWN_TARGET_MAX_AGE, ctx.now).is_some()
}

/// Unreal `updateOffense`.
fn update_offense(intellect: &mut Intellect, ctx: &ThinkContext) -> bool {
	let current = match intellect.decision.goal {
		Goal::Attack { target } => Some(target),
		_ => None,
	};
	let valid = current.is_some_and(|t| is_enemy_a_valid_target(intellect, ctx, t));
	let decision = &mut intellect.decision;
	if valid || decision.reevaluation >= REEVALUATION_PERIOD {
		decision.reevaluation = 0.0;
	}
	match decision.nearest_known_enemy {
		Some(target) => {
			decision.goal = Goal::Attack { target };
			true
		}
		None => false,
	}
}

/// Unreal `updateFleeing`.
fn update_fleeing(intellect: &mut Intellect, ctx: &ThinkContext) -> bool {
	if ctx.me.profile.fearless {
		return false;
	}
	let decision = &mut intellect.decision;
	let Some(nearest) = decision.nearest_known_enemy else { return false };
	let Some(observed) = ctx.observed(nearest) else { return false };
	if ctx.me.position.horizontal_distance(observed.position) <= FLEE_TRIGGER_DISTANCE {
		decision.goal = Goal::Flee { from: nearest };
		true
	} else {
		false
	}
}

/// Unreal `updateRoaming`: a new destination when the goal changes to roam or
/// actuation finished (or gave up on) the current one. The profile's `roaming` keeps
/// some characters standing (Kotlin `checkRoaming`).
fn update_roaming(intellect: &mut Intellect, ctx: &ThinkContext, rng: &mut u64) {
	let stays = match ctx.me.profile.roaming {
		Roaming::Always => false,
		Roaming::WhenAlerted => !intellect.decision.alerted,
		Roaming::Never => true,
	};
	if stays {
		intellect.decision.goal = Goal::Idle;
		return;
	}
	let roaming = matches!(intellect.decision.goal, Goal::Roam { .. });
	if !roaming || intellect.actuation.status != GoalStatus::Pursuing {
		new_roaming_destination(intellect, ctx, rng);
	}
}

/// Unreal `newRoamingDestination`, anchored near the master when there is one (Kotlin
/// `getAnchoredRoaming`). Without a navmesh (or no reachable point) the character idles and
/// tries again next think.
fn new_roaming_destination(intellect: &mut Intellect, ctx: &ThinkContext, rng: &mut u64) {
	let destination = ctx.nav.and_then(|nav| match ctx.me.master {
		Some(master) => anchored_destination(nav, master, rng),
		None => nav
			.random_point_around(ctx.me.position.to_array(), ROAM_RADIUS, rng)
			.map(mythic_math::Vector3::from_array),
	});
	match destination {
		Some(destination) => {
			intellect.decision.goal = Goal::Roam { destination };
			intellect.actuation.status = GoalStatus::Pursuing;
			intellect.actuation.short_term_thinking = NEW_DESTINATION_PAUSE;
		}
		None => intellect.decision.goal = Goal::Idle,
	}
}

/// A navmesh point `ANCHOR_MIN_DISTANCE`..`ANCHOR_MAX_DISTANCE` m from `master` in a random
/// direction (snapped to the nearest navmesh point near there).
fn anchored_destination(nav: &mythic_nav::NavMesh, master: mythic_math::Vector3, rng: &mut u64) -> Option<mythic_math::Vector3> {
	let angle = next_unit(rng) * std::f32::consts::TAU;
	let distance = ANCHOR_MIN_DISTANCE + next_unit(rng) * (ANCHOR_MAX_DISTANCE - ANCHOR_MIN_DISTANCE);
	let candidate = [master.x + angle.cos() * distance, master.y + angle.sin() * distance, master.z];
	nav.nearest_point(candidate, ANCHOR_SNAP_EXTENTS)
		.map(mythic_math::Vector3::from_array)
}

/// How far an anchored destination may move to reach the navmesh, m (half extents).
const ANCHOR_SNAP_EXTENTS: [f32; 3] = [2.0, 2.0, 4.0];

/// The next value in [0, 1) from xorshift64 state `rng` (advanced in place).
fn next_unit(rng: &mut u64) -> f32 {
	if *rng == 0 {
		*rng = 0x9E37_79B9_7F4A_7C15;
	}
	let mut x = *rng;
	x ^= x << 13;
	x ^= x >> 7;
	x ^= x << 17;
	*rng = x;
	(x >> 40) as f32 / (1u64 << 24) as f32
}

#[cfg(test)]
mod tests {
	use super::super::knowledge::perceive;
	use super::super::test_support::*;
	use super::*;
	use crate::{AiProfile, Observer};
	use mythic_math::Vector3;

	fn decide(intellect: &mut Intellect, ctx: &ThinkContext) {
		// Derive the rng from the mind's state so repeated decisions draw different points.
		let mut rng = 7u64 + intellect.decision.reevaluation.to_bits() as u64 + intellect.actuation.status as u64;
		perceive(&mut intellect.knowledge, ctx);
		update_decision(intellect, ctx, &mut rng);
	}

	fn combatant() -> AiProfile {
		AiProfile {
			combatant: true,
			..AiProfile::default()
		}
	}

	#[test]
	fn combatant_attacks_nearest_enemy() {
		let factions = factions();
		let others = [observed(2, 10.0, 0.0, PLAYER), observed(3, 4.0, 0.0, PLAYER), observed(4, 2.0, 0.0, MONSTERS)];
		let mut i = Intellect::default();
		decide(&mut i, &context(observer(combatant()), &others, &factions, None));
		assert_eq!(i.decision.goal, Goal::Attack { target: CharacterId(3) });
	}

	#[test]
	fn non_combatant_flees_a_near_enemy_and_ignores_a_far_one() {
		let factions = factions();
		let near = [observed(2, 10.0, 0.0, PLAYER)];
		let mut i = Intellect::default();
		decide(&mut i, &context(observer(AiProfile::default()), &near, &factions, None));
		assert_eq!(i.decision.goal, Goal::Flee { from: CharacterId(2) });

		let far = [observed(2, 20.0, 0.0, PLAYER)];
		let mut i = Intellect::default();
		decide(&mut i, &context(observer(AiProfile::default()), &far, &factions, None));
		// No navmesh: roaming has nowhere to go.
		assert_eq!(i.decision.goal, Goal::Idle);
	}

	#[test]
	fn fearless_roams_and_neutrals_and_allies_are_ignored() {
		let factions = factions();
		let nav = flat_nav();
		let near = [observed(2, 5.0, 0.0, PLAYER)];
		let mut i = Intellect::default();
		let fearless = AiProfile {
			fearless: true,
			..AiProfile::default()
		};
		decide(&mut i, &context(observer(fearless), &near, &factions, Some(&nav)));
		assert!(matches!(i.decision.goal, Goal::Roam { .. }), "{:?}", i.decision.goal);

		let friends = [observed(2, 2.0, 0.0, CITY), observed(3, 2.0, 1.0, MONSTERS), observed(4, 3.0, 0.0, None)];
		let mut i = Intellect::default();
		decide(&mut i, &context(observer(combatant()), &friends, &factions, Some(&nav)));
		assert!(matches!(i.decision.goal, Goal::Roam { .. }), "{:?}", i.decision.goal);
		assert_eq!(i.decision.nearest_known_enemy, None);
	}

	#[test]
	fn blacklisted_enemy_is_skipped_until_the_blacklist_clears() {
		let factions = factions();
		let others = [observed(2, 4.0, 0.0, PLAYER), observed(3, 8.0, 0.0, PLAYER)];
		let mut i = Intellect::default();
		let mut ctx = context(observer(combatant()), &others, &factions, None);
		decide(&mut i, &ctx); // starts the blacklist lifetime timer
		i.decision.attacking_blacklist.push(CharacterId(2));
		i.decision.nearest_known_enemy = None;
		decide(&mut i, &ctx);
		assert_eq!(i.decision.goal, Goal::Attack { target: CharacterId(3) });
		ctx.elapsed = ATTACKING_BLACKLIST_LIFETIME;
		decide(&mut i, &ctx);
		assert!(i.decision.attacking_blacklist.is_empty());
		assert_eq!(i.decision.goal, Goal::Attack { target: CharacterId(2) });
	}

	#[test]
	fn reevaluation_accumulates_per_goal_type_and_resets_on_change() {
		let factions = factions();
		let near = [observed(2, 10.0, 0.0, PLAYER)];
		let mut i = Intellect::default();
		let ctx = context(observer(AiProfile::default()), &near, &factions, None);
		decide(&mut i, &ctx);
		assert_eq!(i.decision.reevaluation, 0.0);
		decide(&mut i, &ctx);
		decide(&mut i, &ctx);
		assert!((i.decision.reevaluation - 0.2).abs() < 1e-6);
		let none: [crate::Observed; 0] = [];
		let mut i2 = i.clone();
		i2.decision.nearest_known_enemy = None;
		i2.knowledge.known.clear();
		decide(&mut i2, &context(observer(AiProfile::default()), &none, &factions, None));
		assert_eq!(i2.decision.goal, Goal::Idle);
		assert_eq!(i2.decision.reevaluation, 0.0);
	}

	#[test]
	fn completed_roam_picks_a_new_destination() {
		let factions = factions();
		let nav = flat_nav();
		let none: [crate::Observed; 0] = [];
		let ctx = context(observer(AiProfile::default()), &none, &factions, Some(&nav));
		let mut i = Intellect::default();
		decide(&mut i, &ctx);
		let Goal::Roam { destination: first } = i.decision.goal else { panic!() };
		decide(&mut i, &ctx);
		assert_eq!(i.decision.goal, Goal::Roam { destination: first }, "pursuing keeps the destination");
		i.actuation.status = GoalStatus::Completed;
		decide(&mut i, &ctx);
		let Goal::Roam { destination: second } = i.decision.goal else { panic!() };
		assert_ne!(first, second);
		assert_eq!(i.actuation.status, GoalStatus::Pursuing);
	}

	#[test]
	fn a_character_with_a_master_roams_near_it() {
		let factions = factions();
		let nav = flat_nav();
		let master = Vector3::new(15.0, -10.0, 0.0);
		let me = Observer {
			master: Some(master),
			..observer(AiProfile::default())
		};
		let mut rng = 11u64;
		for _ in 0..50 {
			let mut i = Intellect::default();
			perceive(&mut i.knowledge, &context(me, &[], &factions, Some(&nav)));
			update_decision(&mut i, &context(me, &[], &factions, Some(&nav)), &mut rng);
			let Goal::Roam { destination } = i.decision.goal else { panic!("{:?}", i.decision.goal) };
			let distance = destination.horizontal_distance(master);
			assert!(
				(ANCHOR_MIN_DISTANCE - 0.01..=ANCHOR_MAX_DISTANCE + 0.01).contains(&distance),
				"{distance} m from the master"
			);
		}
	}

	fn heal_option(id: u32, reach: crate::HealReach, own: bool, allies: bool) -> crate::AbilityOption {
		crate::AbilityOption {
			accessory: mythic_ids::AccessoryId(id),
			ready: true,
			ability: Ability::Heal { reach, own, allies },
		}
	}

	#[test]
	fn a_wounded_character_heals_itself_with_a_ready_heal() {
		let factions = factions();
		let enemy = [observed(2, 5.0, 0.0, PLAYER)];
		let salve = [heal_option(9, crate::HealReach::Holder, true, false)];
		let me = Observer {
			health: 0.6,
			..observer(combatant())
		};
		let mut ctx = context(me, &enemy, &factions, None);
		ctx.abilities = &salve;
		let mut i = Intellect::default();
		decide(&mut i, &ctx);
		assert_eq!(i.decision.goal, Goal::Heal { target: CharacterId(1) });

		// Above the threshold, or with the heal cooling down, it fights instead.
		ctx.me.health = 0.7;
		decide(&mut i, &ctx);
		assert_eq!(i.decision.goal, Goal::Attack { target: CharacterId(2) });
		let cooling = [crate::AbilityOption { ready: false, ..salve[0] }];
		ctx.me.health = 0.2;
		ctx.abilities = &cooling;
		decide(&mut i, &ctx);
		assert_eq!(i.decision.goal, Goal::Attack { target: CharacterId(2) });
	}

	#[test]
	fn a_healer_heals_the_most_wounded_ally_and_ignores_others() {
		let factions = factions();
		let mut hurt = observed(3, 4.0, 0.0, MONSTERS);
		hurt.health = 0.5;
		let mut worst = observed(4, 6.0, 0.0, MONSTERS);
		worst.health = 0.3;
		let mut wounded_enemy = observed(5, 3.0, 0.0, CITY);
		wounded_enemy.health = 0.1;
		let whole = observed(6, 2.0, 0.0, MONSTERS);
		let others = [hurt, worst, wounded_enemy, whole];
		let mend = [heal_option(9, crate::HealReach::Target { range: 5.0 }, true, true)];
		let mut ctx = context(observer(AiProfile::default()), &others, &factions, None);
		ctx.abilities = &mend;
		let mut i = Intellect::default();
		decide(&mut i, &ctx);
		assert_eq!(i.decision.goal, Goal::Heal { target: CharacterId(4) });

		// Only allies above the threshold: nothing to heal.
		let others = [whole, wounded_enemy];
		let mut ctx = context(observer(AiProfile::default()), &others, &factions, None);
		ctx.abilities = &mend;
		let mut i = Intellect::default();
		decide(&mut i, &ctx);
		assert_eq!(i.decision.goal, Goal::Idle);

		// A self-only heal does not reach allies.
		let others = [worst];
		let salve = [heal_option(9, crate::HealReach::Holder, true, false)];
		let mut ctx = context(observer(AiProfile::default()), &others, &factions, None);
		ctx.abilities = &salve;
		let mut i = Intellect::default();
		decide(&mut i, &ctx);
		assert_eq!(i.decision.goal, Goal::Idle);
	}

	#[test]
	fn master_linked_characters_are_allies_whatever_their_factions() {
		let factions = factions();
		let mut pet = observed(3, 4.0, 0.0, None);
		pet.health = 0.2;
		pet.master = Some(CharacterId(1));
		let others = [pet];
		let mend = [heal_option(9, crate::HealReach::Area { range: 6.0 }, true, true)];
		let me = Observer {
			faction: None,
			..observer(AiProfile::default())
		};
		let mut ctx = context(me, &others, &factions, None);
		ctx.abilities = &mend;
		let mut i = Intellect::default();
		decide(&mut i, &ctx);
		assert_eq!(i.decision.goal, Goal::Heal { target: CharacterId(3) });
	}

	#[test]
	fn roaming_follows_the_profile() {
		let factions = factions();
		let nav = flat_nav();
		let none: [crate::Observed; 0] = [];
		let profile = |roaming| AiProfile {
			roaming,
			fearless: true,
			..AiProfile::default()
		};
		let never = observer(profile(Roaming::Never));
		let mut i = Intellect::default();
		decide(&mut i, &context(never, &none, &factions, Some(&nav)));
		assert_eq!(i.decision.goal, Goal::Idle);

		let sentry = observer(profile(Roaming::WhenAlerted));
		let mut i = Intellect::default();
		decide(&mut i, &context(sentry, &none, &factions, Some(&nav)));
		assert_eq!(i.decision.goal, Goal::Idle, "not alerted yet");
		let enemy = [observed(2, 20.0, 0.0, PLAYER)];
		decide(&mut i, &context(sentry, &enemy, &factions, Some(&nav)));
		assert!(i.decision.alerted);
		// The enemy is gone; the sentry roams from now on.
		i.knowledge.known.clear();
		i.decision.nearest_known_enemy = None;
		decide(&mut i, &context(sentry, &none, &factions, Some(&nav)));
		assert!(matches!(i.decision.goal, Goal::Roam { .. }), "{:?}", i.decision.goal);
	}
}
