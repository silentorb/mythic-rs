//! Combat through the whole sim step, with a stand-in for Godot's physics services that
//! answers queries against body capsules (and an optional wall plane).

use mythic_combat::life::{CORPSE_LIFETIME, PLAYER_RESPAWN_DELAY};
use mythic_ai::Goal;
use mythic_definitions::action_categories::{ActionCategoryId, CategoryMask};
use mythic_definitions::damage_types::{damage_type_id, DamageParts};
use mythic_definitions::shipped_documents;
use mythic_world::events::{ActivationKind, SimEvent};
use mythic_ids::{BodyId, CharacterId, PlayerId};
use mythic_characters::intent::PlayerInput;
use mythic_characters::lifecycle::{
	assign_character, create_ai_controller, create_character, create_player, set_player_spawn, spawn_body,
};
use mythic_math::{Vector2, Vector3};
use mythic_characters::possession::possess;
use mythic_world::{ControllerKind, Pose};
use mythic_combat::services::{Hit, PhysicsResult, QueryShape};
use crate::sim::{BodyReport, Sim, StepInput};
use mythic_nav::NavBuildConfig;
use mythic_resourceful::resource_value;

const DT: f32 = 1.0 / 60.0;

/// The fixture's action categories, in declaration order.
const MELEE: ActionCategoryId = ActionCategoryId(0);
const RANGED: ActionCategoryId = ActionCategoryId(1);
const MOBILITY: ActionCategoryId = ActionCategoryId(2);
const CAPSULE_RADIUS: f32 = 0.35;
const CAPSULE_HEIGHT: f32 = 1.8;

struct Arena {
	sim: Sim,
	player: PlayerId,
	hero: CharacterId,
	hero_body: BodyId,
	/// Rays crossing `y = wall` hit the world.
	wall: Option<f32>,
	/// Rays reaching `z = 0` from above hit the world (the floor).
	ground: bool,
}

fn arena() -> Arena {
	arena_with(&shipped_documents())
}

fn arena_with(documents: &[mythic_data::DataDocument]) -> Arena {
	let mut sim = Sim::new();
	sim.load_definitions(documents).unwrap();
	let defs = sim.definitions.clone().unwrap();
	let w = &mut sim.world;
	let (player, controller) = create_player(w);
	let hero = create_character(w, &defs, "player").unwrap();
	assign_character(w, player, hero).unwrap();
	set_player_spawn(w, player, Pose { x: -5.0, ..Pose::default() }).unwrap();
	let hero_body = spawn_body(w, hero, Pose::default()).unwrap();
	possess(w, controller, hero_body).unwrap();
	Arena {
		sim,
		player,
		hero,
		hero_body,
		wall: None,
		ground: false,
	}
}

impl Arena {
	/// A character of `definition` at (x, y); AI-controlled if `ai`.
	fn spawn(&mut self, definition: &str, x: f32, y: f32, ai: bool) -> (CharacterId, BodyId) {
		let defs = self.sim.definitions.clone().unwrap();
		let w = &mut self.sim.world;
		let character = create_character(w, &defs, definition).unwrap();
		let body = spawn_body(w, character, Pose { x, y, ..Pose::default() }).unwrap();
		if ai {
			let controller = create_ai_controller(w);
			possess(w, controller, body).unwrap();
		}
		(character, body)
	}

	fn health(&self, character: CharacterId) -> f64 {
		let defs = self.sim.definitions.as_ref().unwrap();
		resource_value(&self.sim.world.character(character).unwrap().stats, &defs.stats, defs.core.health).unwrap()
	}

	fn input(&self) -> PlayerInput {
		PlayerInput {
			player: self.player,
			move_local: Vector2::ZERO,
			jump: false,
			use_primary: CategoryMask::NONE,
			use_secondary: CategoryMask::NONE,
		}
	}

	/// Answer the last step's queries, then step with `input`; bodies stay where they
	/// are (grounded) unless `move_bodies`.
	fn step(&mut self, input: Option<PlayerInput>, move_bodies: bool) -> Vec<SimEvent> {
		let inputs: Vec<PlayerInput> = input.into_iter().collect();
		self.step_all(&inputs, move_bodies)
	}

	/// `step` with any number of players' inputs.
	fn step_all(&mut self, inputs: &[PlayerInput], move_bodies: bool) -> Vec<SimEvent> {
		let results = self.answer();
		self.sim.apply_service_reply(&results);
		let reports: Vec<BodyReport> = self
			.sim
			.world
			.bodies
			.iter()
			.map(|b| BodyReport {
				body: b.id,
				pose: b.pose,
				velocity: b.velocity,
				on_floor: true,
				gravity: Vector3::new(0.0, 0.0, -9.8),
			})
			.collect();
		let summary = self.sim.step(&StepInput {
			dt: DT,
			player_inputs: inputs,
			body_reports: &reports,
		});
		assert_eq!(summary.errors, vec![]);
		if move_bodies {
			for command in self.sim.commands().to_vec() {
				let body = self.sim.world.body_mut(command.body).unwrap();
				body.velocity = Vector3::new(command.velocity.x, command.velocity.y, 0.0);
				body.pose.x += command.velocity.x * DT;
				body.pose.y += command.velocity.y * DT;
				body.pose.yaw += command.look_yaw_delta;
			}
		}
		self.sim.events().to_vec()
	}

	fn run(&mut self, seconds: f32, move_bodies: bool) -> Vec<SimEvent> {
		let mut events = Vec::new();
		for _ in 0..(seconds / DT).round() as u32 {
			events.extend(self.step(None, move_bodies));
		}
		events
	}

	/// Distance from `p` to a body's capsule axis.
	fn capsule_distance(pose: &Pose, p: Vector3) -> f32 {
		let bottom = pose.z + CAPSULE_RADIUS;
		let top = pose.z + CAPSULE_HEIGHT - CAPSULE_RADIUS;
		let z = p.z.clamp(bottom, top);
		Vector3::new(pose.x, pose.y, z).distance(p)
	}

	fn answer(&self) -> Vec<PhysicsResult> {
		let mut results = Vec::new();
		for query in self.sim.queries() {
			let candidates = self
				.sim
				.world
				.bodies
				.iter()
				.filter(|b| !b.is_corpse() && Some(b.id) != query.exclude);
			match query.shape {
				QueryShape::Ray { from, to } => {
					let length = from.distance(to);
					let steps = (length / 0.02).ceil().max(1.0) as u32;
					'march: for i in 0..=steps {
						let t = i as f32 / steps as f32;
						let p = mythic_combat::along(from, Vector3::new(to.x - from.x, to.y - from.y, to.z - from.z), t);
						let on_ground = self.ground && from.z > 0.0 && p.z <= 0.0;
						if on_ground || self.wall.is_some_and(|y| (from.y - y) * (p.y - y) <= 0.0 && from.y != y) {
							results.push(PhysicsResult {
								query: query.id,
								hit: Hit::World,
								point: p,
							});
							break 'march;
						}
						for body in candidates.clone() {
							if Self::capsule_distance(&body.pose, p) <= CAPSULE_RADIUS {
								results.push(PhysicsResult {
									query: query.id,
									hit: Hit::Body(body.id),
									point: p,
								});
								break 'march;
							}
						}
					}
				}
				QueryShape::Sphere { center, radius } => {
					for body in candidates {
						if Self::capsule_distance(&body.pose, center) <= radius + CAPSULE_RADIUS {
							results.push(PhysicsResult {
								query: query.id,
								hit: Hit::Body(body.id),
								point: Vector3::new(body.pose.x, body.pose.y, body.pose.z),
							});
						}
					}
				}
			}
		}
		results
	}
}

fn died(events: &[SimEvent], character: CharacterId) -> bool {
	events.iter().any(|e| matches!(e, SimEvent::Died { character: c, .. } if *c == character))
}

/// The fixture with a `melee` skill (Kotlin's rule: 70% + 30% per level) on every melee and
/// missile attack, and the player at melee 2 (×1.3).
fn skilled_arena() -> Arena {
	patched_arena(|name, text| match name {
		"stats" => text.replacen("\"stats\": [", r#""stats": [ { "key": "melee", "kind": "attribute" },"#, 1),
		"skills" => r#"{"skills": [{"id": "melee"}],
			"scaling": {"base_percent": 70, "percent_per_level": 30, "combine": "mean_plus_lowest"}}"#
			.to_string(),
		"accessories" => text
			.replace(r#""kind": "melee","#, r#""kind": "melee", "skills": ["melee"],"#)
			.replace(r#""kind": "missile","#, r#""kind": "missile", "skills": ["melee"],"#),
		"characters" => text.replacen(r#""id": "player","#, r#""id": "player", "stats": { "melee": 2 },"#, 1),
		_ => text,
	})
}

/// An arena from the fixture documents, each passed through `patch(name, text)`.
fn patched_arena(patch: impl Fn(&str, String) -> String) -> Arena {
	let fixture = shipped_documents();
	let owned: Vec<(&str, String)> = fixture
		.iter()
		.map(|d| (d.name, patch(d.name, std::str::from_utf8(d.bytes).unwrap().to_string())))
		.collect();
	let documents: Vec<mythic_data::DataDocument> = owned
		.iter()
		.map(|(name, body)| mythic_data::DataDocument {
			name,
			bytes: body.as_bytes(),
		})
		.collect();
	arena_with(&documents)
}

#[test]
fn skills_scale_attack_damage_at_dispatch() {
	let mut a = skilled_arena();
	let (monster, _) = a.spawn("wanderer", 0.0, 1.5, false);
	let mut swing = a.input();
	swing.use_primary = CategoryMask::of(&[MELEE]);
	a.step(Some(swing), false);
	a.step(None, false);
	// Sword 25 × 1.3.
	assert!((a.health(monster) - 67.5).abs() < 1e-9, "{}", a.health(monster));
	// The missile wand's 20 launches as 26 and keeps it in flight.
	let mut wand = a.input();
	wand.use_primary = CategoryMask::of(&[RANGED]);
	a.step(Some(wand), false);
	let missile = a.sim.world.missiles.last().expect("a missile in flight");
	assert!((missile.damages.total() - 26.0).abs() < 1e-9);
}

#[test]
fn sword_swing_damages_an_enemy_in_front_next_step() {
	let mut a = arena();
	// Idle (uncontrolled) monster 1.5 m ahead (+Y); the hero faces +Y.
	let (monster, _) = a.spawn("wanderer", 0.0, 1.5, false);
	let mut swing = a.input();
	swing.use_primary = CategoryMask::of(&[MELEE]);
	let events = a.step(Some(swing), false);
	assert!(events.contains(&SimEvent::Activated {
		character: a.hero,
		accessory: a.sim.world.character(a.hero).unwrap().accessories[1].id, // the sword
		definition: a.sim.world.character(a.hero).unwrap().accessories[1].definition,
		kind: ActivationKind::Melee,
	}));
	assert_eq!(a.sim.queries().len(), 1);
	assert_eq!(a.health(monster), 100.0, "hits resolve the next step");
	let events = a.step(None, false);
	assert_eq!(a.health(monster), 75.0);
	let physical = damage_type_id(&a.sim.definitions.as_ref().unwrap().damage_types, "physical");
	assert!(physical.is_some());
	assert!(events.contains(&SimEvent::Damaged {
		target: monster,
		source: Some(a.hero),
		damage_type: physical,
		amount: 25.0
	}));
	// Cooldown 0.5 s: an immediate second swing is refused.
	let summary_events = a.step(Some(swing), false);
	assert!(!summary_events.iter().any(|e| matches!(e, SimEvent::Activated { .. })));
}

#[test]
fn sword_slash_strikes_across_its_arc_but_not_beside_or_behind() {
	let mut a = arena();
	// The hero faces +Y; the sword slashes a 120° arc (±60°) out to 2 m.
	let angle = 50f32.to_radians();
	let (left, _) = a.spawn("wanderer", -angle.sin() * 1.5, angle.cos() * 1.5, false);
	let (right, _) = a.spawn("wanderer", angle.sin() * 1.5, angle.cos() * 1.5, false);
	let (beside, _) = a.spawn("wanderer", 1.6, -0.3, false);
	let (behind, _) = a.spawn("wanderer", 0.0, -1.5, false);
	let (far, _) = a.spawn("wanderer", 0.0, 2.6, false);
	let mut swing = a.input();
	swing.use_primary = CategoryMask::of(&[MELEE]);
	a.step(Some(swing), false);
	a.step(None, false);
	assert_eq!(a.health(left), 75.0);
	assert_eq!(a.health(right), 75.0);
	assert_eq!(a.health(beside), 100.0);
	assert_eq!(a.health(behind), 100.0);
	assert_eq!(a.health(far), 100.0);
}

#[test]
fn held_primary_reactivates_as_soon_as_the_cooldown_ends() {
	let mut a = arena();
	let (monster, _) = a.spawn("wanderer", 0.0, 1.5, false);
	let mut hold = a.input();
	hold.use_primary = CategoryMask::of(&[MELEE]);
	// Held every step for 1.1 s: swings at 0, 0.5 and 1.0 s (0.5 s cooldown).
	let mut swings = 0;
	for _ in 0..(1.1 / DT).round() as u32 {
		let events = a.step(Some(hold), false);
		swings += events.iter().filter(|e| matches!(e, SimEvent::Activated { .. })).count();
	}
	a.step(None, false);
	assert_eq!(swings, 3);
	assert_eq!(a.health(monster), 25.0);
}

fn wounds(events: &[SimEvent], character: CharacterId) -> Vec<(Vector3, Vector3)> {
	events
		.iter()
		.filter_map(|e| match *e {
			SimEvent::Wounded { target, point, direction } if target == character => Some((point, direction)),
			_ => None,
		})
		.collect()
}

#[test]
fn sword_hit_wounds_on_the_torso_facing_the_attacker() {
	let mut a = arena();
	let (monster, _) = a.spawn("wanderer", 0.0, 1.5, false);
	let mut swing = a.input();
	swing.use_primary = CategoryMask::of(&[MELEE]);
	a.step(Some(swing), false);
	let events = a.step(None, false);
	let wounds = wounds(&events, monster);
	assert_eq!(wounds.len(), 1, "{events:?}");
	let (point, direction) = wounds[0];
	// The hero stands at the origin: the blow travels +Y and lands on the near side.
	assert!(direction.distance(Vector3::new(0.0, 1.0, 0.0)) < 1e-5, "{direction:?}");
	assert!(point.distance(Vector3::new(0.0, 1.5 - CAPSULE_RADIUS, 0.9)) < 1e-5, "{point:?}");
}

#[test]
fn missile_hit_wounds_at_the_impact_along_its_flight() {
	let mut a = arena();
	let (monster, _) = a.spawn("wanderer", 0.0, 10.0, false);
	let mut shoot = a.input();
	shoot.use_primary = CategoryMask::of(&[RANGED]);
	a.step(Some(shoot), false);
	let events = a.run(0.6, false);
	let impact = events.iter().find_map(|e| match *e {
		SimEvent::MissileImpact { point, .. } => Some(point),
		_ => None,
	});
	let wounds = wounds(&events, monster);
	assert_eq!(wounds.len(), 1, "{events:?}");
	assert_eq!(Some(wounds[0].0), impact);
	assert!(wounds[0].1.y > 0.99, "{:?}", wounds[0].1);
}

#[test]
fn sourceless_damage_does_not_wound() {
	let mut a = arena();
	let hero = a.hero;
	a.sim.queue_damage(hero, 10.0);
	let events = a.step(None, false);
	assert!(events
		.iter()
		.any(|e| matches!(e, SimEvent::Damaged { target, damage_type: None, .. } if *target == hero)));
	assert!(wounds(&events, hero).is_empty());
}

#[test]
fn sword_misses_an_enemy_behind() {
	let mut a = arena();
	let (monster, _) = a.spawn("wanderer", 0.0, -1.5, false);
	let mut swing = a.input();
	swing.use_primary = CategoryMask::of(&[MELEE]);
	a.step(Some(swing), false);
	a.step(None, false);
	assert_eq!(a.health(monster), 100.0);
}

#[test]
fn missiles_fly_hit_and_kill() {
	let mut a = arena();
	let (monster, monster_body) = a.spawn("wanderer", 0.0, 10.0, false);
	let mut shoot = a.input();
	shoot.use_primary = CategoryMask::of(&[RANGED]);
	let events = a.step(Some(shoot), false);
	let wand = events.iter().find_map(|e| match e {
		SimEvent::Activated { kind: ActivationKind::Missile, definition, .. } => Some(*definition),
		_ => None,
	});
	assert!(wand.is_some());
	assert_eq!(a.sim.missiles().len(), 1);
	assert_eq!(a.sim.missiles()[0].accessory, wand, "the missile names the accessory that fired it");
	// 20 m/s over 10 m (less the capsule radius): about half a second.
	let events = a.run(0.6, false);
	assert!(a.sim.missiles().is_empty());
	assert!(events.iter().any(|e| matches!(e, SimEvent::MissileImpact { accessory, .. } if *accessory == wand)));
	assert_eq!(a.health(monster), 80.0);
	// Four more (0.4 s cooldown, 10 stamina each) kill it.
	let mut kill_events = Vec::new();
	for _ in 0..4 {
		let mut shot = a.input();
		shot.use_primary = CategoryMask::of(&[RANGED]);
		kill_events.extend(a.step(Some(shot), false));
		kill_events.extend(a.run(0.6, false));
	}
	assert_eq!(a.health(monster), 0.0);
	assert!(died(&kill_events, monster));
	assert!(a.sim.world.body(monster_body).unwrap().is_corpse());
	// The corpse is removed after its lifetime.
	let events = a.run(CORPSE_LIFETIME as f32 + 0.1, false);
	assert!(events.contains(&SimEvent::BodyRemoved { body: monster_body }));
	assert!(a.sim.world.body(monster_body).is_none());
}

#[test]
fn walls_stop_missiles_without_damage() {
	let mut a = arena();
	a.wall = Some(5.0);
	let (monster, _) = a.spawn("wanderer", 0.0, 10.0, false);
	let mut shoot = a.input();
	shoot.use_primary = CategoryMask::of(&[RANGED]);
	a.step(Some(shoot), false);
	let events = a.run(1.0, false);
	assert!(a.sim.missiles().is_empty());
	let impact = events.iter().find_map(|e| match e {
		SimEvent::MissileImpact { point, .. } => Some(*point),
		_ => None,
	});
	assert!(impact.is_some_and(|p| (p.y - 5.0).abs() < 0.1), "{impact:?}");
	assert_eq!(a.health(monster), 100.0);
}

#[test]
fn unanswered_missiles_expire_at_their_range() {
	let mut a = arena();
	let mut shoot = a.input();
	shoot.use_primary = CategoryMask::of(&[RANGED]);
	a.sim.step(&StepInput {
		dt: DT,
		player_inputs: &[shoot],
		body_reports: &[],
	});
	// No host answers: 40 m at 20 m/s is 2 s.
	for _ in 0..119 {
		a.sim.step(&StepInput {
			dt: DT,
			player_inputs: &[],
			body_reports: &[],
		});
	}
	assert_eq!(a.sim.missiles().len(), 1);
	for _ in 0..2 {
		a.sim.step(&StepInput {
			dt: DT,
			player_inputs: &[],
			body_reports: &[],
		});
	}
	assert!(a.sim.missiles().is_empty());
}

#[test]
fn results_for_unknown_queries_are_counted() {
	let mut a = arena();
	a.sim.apply_service_reply(&[PhysicsResult {
		query: 999,
		hit: Hit::World,
		point: Vector3::ZERO,
	}]);
	let summary = a.sim.step(&StepInput {
		dt: DT,
		player_inputs: &[],
		body_reports: &[],
	});
	assert_eq!(summary.unknown_results, 1);
}

#[test]
fn dead_player_idles_then_respawns_at_spawn() {
	let mut a = arena();
	let (monster, _) = a.spawn("wanderer", 0.0, 1.5, false);
	let defs = a.sim.definitions.clone().unwrap();
	let mut events = Vec::new();
	mythic_combat::damage::apply_damage(&mut a.sim.world, &defs, a.hero, &DamageParts::single(None, 1000.0), Some(monster), &mut events)
		.unwrap();
	assert!(died(&events, a.hero));
	let view = a.sim.player_view(a.player).unwrap();
	assert!(!view.alive);
	assert_eq!(view.respawn_in, PLAYER_RESPAWN_DELAY);

	// A corpse ignores input: no movement, no attacks.
	let mut input = a.input();
	input.move_local = Vector2::new(0.0, 1.0);
	input.use_primary = CategoryMask::of(&[MELEE]);
	let events = a.step(Some(input), false);
	assert_eq!(a.sim.commands()[0].velocity.y, 0.0);
	assert!(!events.iter().any(|e| matches!(e, SimEvent::Activated { .. })));

	let events = a.run(PLAYER_RESPAWN_DELAY as f32, false);
	let spawned = events.iter().find_map(|e| match e {
		SimEvent::BodySpawned { body, character, pose } => Some((*body, *character, *pose)),
		_ => None,
	});
	let (body, character, pose) = spawned.expect("respawned");
	assert_eq!(character, a.hero);
	assert_ne!(body, a.hero_body);
	assert_eq!(pose.x, -5.0);
	let view = a.sim.player_view(a.player).unwrap();
	assert!(view.alive);
	assert_eq!(view.health, 100.0);
	// The new body walks again.
	a.step(Some(input), false);
	let command = a.sim.commands().iter().find(|c| c.body == body).unwrap();
	assert_eq!(command.velocity.y, 5.0);
}

/// A second local player (splitscreen): its own controller, character, body and spawn.
fn add_player(a: &mut Arena, spawn: Pose) -> (PlayerId, CharacterId, BodyId) {
	let defs = a.sim.definitions.clone().unwrap();
	let w = &mut a.sim.world;
	let (player, controller) = create_player(w);
	let character = create_character(w, &defs, "player").unwrap();
	assign_character(w, player, character).unwrap();
	set_player_spawn(w, player, spawn).unwrap();
	let body = spawn_body(w, character, spawn).unwrap();
	possess(w, controller, body).unwrap();
	(player, character, body)
}

#[test]
fn each_players_input_drives_only_its_own_body() {
	let mut a = arena();
	let (p2, _, p2_body) = add_player(&mut a, Pose { x: 2.0, ..Pose::default() });
	let mut first = a.input();
	first.move_local = Vector2::new(0.0, 1.0);
	let mut second = a.input();
	second.player = p2;
	second.move_local = Vector2::new(1.0, 0.0);
	a.step_all(&[first, second], false);
	let velocity = |a: &Arena, body: BodyId| a.sim.commands().iter().find(|c| c.body == body).unwrap().velocity;
	assert_eq!((velocity(&a, a.hero_body).x, velocity(&a, a.hero_body).y), (0.0, 5.0));
	assert_eq!((velocity(&a, p2_body).x, velocity(&a, p2_body).y), (5.0, 0.0));
	// Only the second player moves.
	a.step_all(&[second], false);
	assert_eq!(velocity(&a, a.hero_body).y, 0.0);
	assert_eq!(velocity(&a, p2_body).x, 5.0);
}

#[test]
fn each_player_respawns_at_its_own_spawn() {
	let mut a = arena();
	let (p2, p2_character, _) = add_player(&mut a, Pose { x: 2.0, y: 3.0, ..Pose::default() });
	let defs = a.sim.definitions.clone().unwrap();
	let mut events = Vec::new();
	for character in [a.hero, p2_character] {
		mythic_combat::damage::apply_damage(&mut a.sim.world, &defs, character, &DamageParts::single(None, 1000.0), None, &mut events).unwrap();
	}
	let events = a.run(PLAYER_RESPAWN_DELAY as f32 + 0.1, false);
	let spawn_of = |character: CharacterId| {
		events.iter().find_map(|e| match e {
			SimEvent::BodySpawned { character: c, pose, .. } if *c == character => Some(*pose),
			_ => None,
		})
	};
	assert_eq!(spawn_of(a.hero).map(|p| p.x), Some(-5.0));
	assert_eq!(spawn_of(p2_character).map(|p| (p.x, p.y)), Some((2.0, 3.0)));
	assert!(a.sim.player_view(a.player).unwrap().alive);
	assert!(a.sim.player_view(p2).unwrap().alive);
}

#[test]
fn player_view_shows_categories_wielded_and_cooldowns() {
	let mut a = arena();
	let defs = a.sim.definitions.clone().unwrap();
	let view = a.sim.player_view(a.player).unwrap();
	let name = |d: Option<usize>| d.map(|i| defs.accessories[i].id.as_str());
	assert_eq!(view.category_count, 3);
	assert_eq!(
		view.categories[..3].iter().map(|c| name(c.definition)).collect::<Vec<_>>(),
		vec![Some("sword"), Some("missile_wand"), Some("dash")]
	);
	assert_eq!(name(view.wielded), Some("sword"), "the first category before any use");
	assert_eq!((view.health, view.health_max, view.stamina_max), (100.0, 100.0, 100.0));
	let mut dash = a.input();
	dash.use_primary = CategoryMask::of(&[MOBILITY]);
	a.step(Some(dash), false);
	let view = a.sim.player_view(a.player).unwrap();
	assert_eq!(name(view.wielded), Some("dash"));
	assert_eq!(view.stamina, 70.0);
	// One 1/60 s step of the 5 s cooldown has not elapsed yet (cooldowns tick before use).
	assert_eq!(view.categories[2].cooldown, 1.0);
	assert_eq!(view.categories[0].cooldown, 0.0);
	// Two categories in one step both fire, in category order.
	let mut both = a.input();
	both.use_primary = CategoryMask::of(&[RANGED, MELEE]);
	a.step(Some(both), false);
	let view = a.sim.player_view(a.player).unwrap();
	assert_eq!(name(view.wielded), Some("missile_wand"));
	assert!(view.categories[0].cooldown > 0.0 && view.categories[1].cooldown > 0.0);
	assert!(a.sim.player_view(PlayerId(9)).is_none());
}

/// 60 m square floor at z = 0.
fn floor(sim: &mut Sim) {
	let h = 30.0;
	let vertices = [
		Vector3::new(-h, -h, 0.0),
		Vector3::new(h, -h, 0.0),
		Vector3::new(h, h, 0.0),
		Vector3::new(-h, h, 0.0),
	];
	sim.build_navigation(&vertices, &[[0, 1, 2], [0, 2, 3]], &NavBuildConfig::default()).expect("navmesh");
}

fn activations(events: &[SimEvent], character: CharacterId) -> Vec<ActivationKind> {
	events
		.iter()
		.filter_map(|e| match e {
			SimEvent::Activated { character: c, kind, .. } if *c == character => Some(*kind),
			_ => None,
		})
		.collect()
}

#[test]
fn wanderer_closes_in_and_claws_the_player() {
	let mut a = arena();
	floor(&mut a.sim);
	let (wanderer, _) = a.spawn("wanderer", 0.0, 8.0, true);
	let events = a.run(5.0, true);
	let kinds = activations(&events, wanderer);
	assert!(!kinds.is_empty(), "never attacked");
	assert!(kinds.iter().all(|k| *k == ActivationKind::Melee));
	// Claws: 10 damage, 1 s cooldown, so a few hits in the time left after closing in.
	let health = a.health(a.hero);
	assert!((60.0..100.0).contains(&health), "health {health}");
}

#[test]
fn spitter_spits_from_afar_and_claws_up_close() {
	let mut a = arena();
	floor(&mut a.sim);
	let (spitter, spitter_body) = a.spawn("spitter", 0.0, 15.0, true);
	let events = a.run(1.0, false);
	assert_eq!(activations(&events, spitter).first(), Some(&ActivationKind::Missile));
	// Up close (and with spit cooling down) it switches to its claws.
	a.sim.world.body_mut(spitter_body).unwrap().pose.y = 1.2;
	let events = a.run(1.0, false);
	assert!(activations(&events, spitter).contains(&ActivationKind::Melee), "{events:?}");
	assert!(a.health(a.hero) < 100.0);
}

#[test]
fn ai_ignores_the_dead() {
	let mut a = arena();
	floor(&mut a.sim);
	let (wanderer, _) = a.spawn("wanderer", 0.0, 1.2, true);
	let defs = a.sim.definitions.clone().unwrap();
	// No respawn for this test: forget the spawn.
	a.sim.world.players[0].spawn = None;
	let mut events = Vec::new();
	mythic_combat::damage::apply_damage(&mut a.sim.world, &defs, a.hero, &DamageParts::single(None, 1000.0), None, &mut events).unwrap();
	let events = a.run(2.0, false);
	assert!(activations(&events, wanderer).is_empty());
	let attacking_hero = a.sim.world.controllers.iter().any(|c| {
		matches!(&c.kind, ControllerKind::Ai(i) if i.decision.goal == Goal::Attack { target: a.hero })
	});
	assert!(!attacking_hero);
}

// ---- Recipient effects (docs/features/accessories.md, "Recipients and conditions") ----

/// Categories the recipient arena adds after the fixture's three.
const MEND: ActionCategoryId = ActionCategoryId(3);
const JINX: ActionCategoryId = ActionCategoryId(4);
const AURA: ActionCategoryId = ActionCategoryId(5);

/// The fixture plus three recipient accessories on the hero (each its own category) and an
/// `ally` definition (the hero's faction, no AI):
/// - `mend`: raycast heal +20, range 5, allies only, 1 s cooldown
/// - `jinx`: raycast `haste` for 2 s, range 5, enemies only
/// - `aura`: area heal +10, range 3, self and allies
fn recipient_arena() -> Arena {
	patched_arena(|name, text| match name {
		"action_categories" => text.replacen(
			r#"{ "id": "mobility""#,
			r#"{ "id": "mend" }, { "id": "jinx" }, { "id": "aura" }, { "id": "mobility""#,
			1,
		)
		// Keep mobility at index 2: the added ids go last.
		.replace(
			r#"{ "id": "mend" }, { "id": "jinx" }, { "id": "aura" }, { "id": "mobility", "description": "Movement abilities (Shift / B)." }"#,
			r#"{ "id": "mobility", "description": "Movement abilities (Shift / B)." }, { "id": "mend" }, { "id": "jinx" }, { "id": "aura" }"#,
		),
		"accessories" => text.replacen(
			r#""accessories": ["#,
			r#""accessories": [
				{ "id": "mend", "category": "mend", "effects": [ { "trigger": "primary", "kind": "modify_resource",
					"resource": "health", "amount": 20, "recipient": "raycast", "range": 5, "cooldown": 1,
					"conditions": [ { "kind": "relationship", "is": ["ally"] } ] } ] },
				{ "id": "jinx", "category": "jinx", "effects": [ { "trigger": "primary", "kind": "add_accessory",
					"accessory": "haste", "duration": 2, "recipient": "raycast", "range": 5,
					"conditions": [ { "kind": "relationship", "is": ["enemy"] } ] } ] },
				{ "id": "aura", "category": "aura", "effects": [ { "trigger": "primary", "kind": "modify_resource",
					"resource": "health", "amount": 10, "recipient": "area", "range": 3,
					"conditions": [ { "kind": "relationship", "is": ["self", "ally"] } ] } ] },"#,
			1,
		),
		"characters" => text
			.replacen(
				r#""accessories": ["stamina_regen", "sword", "missile_wand", "dash"]"#,
				r#""accessories": ["stamina_regen", "sword", "missile_wand", "dash", "mend", "jinx", "aura"]"#,
				1,
			)
			.replacen(r#""characters": ["#, r#""characters": [ { "id": "ally", "faction": "player" },"#, 1),
		_ => text,
	})
}

impl Arena {
	/// Untyped damage straight to `character` (to have something to heal).
	fn wound(&mut self, character: CharacterId, amount: f64) {
		let defs = self.sim.definitions.clone().unwrap();
		let mut events = Vec::new();
		mythic_combat::damage::apply_damage(&mut self.sim.world, &defs, character, &DamageParts::single(None, amount), None, &mut events)
			.unwrap();
	}

	fn press(&mut self, category: ActionCategoryId) -> Vec<SimEvent> {
		let mut input = self.input();
		input.use_primary = CategoryMask::of(&[category]);
		self.step(Some(input), false)
	}

	fn holds(&self, character: CharacterId, accessory: &str) -> Option<f64> {
		let defs = self.sim.definitions.as_ref().unwrap();
		let held = self.sim.world.character(character).unwrap().accessories.iter();
		held.clone().find(|a| defs.accessories[a.definition].id == accessory).map(|a| a.remaining.unwrap_or(f64::INFINITY))
	}
}

fn affected(events: &[SimEvent]) -> Vec<CharacterId> {
	events
		.iter()
		.filter_map(|e| match e {
			SimEvent::Affected { target, .. } => Some(*target),
			_ => None,
		})
		.collect()
}

#[test]
fn raycast_heal_reaches_an_ally_ahead_the_next_step() {
	let mut a = recipient_arena();
	let (ally, _) = a.spawn("ally", 0.0, 2.0, false);
	a.wound(ally, 50.0);
	a.wound(a.hero, 30.0);
	let events = a.press(MEND);
	assert!(affected(&events).is_empty(), "resolves next step");
	assert_eq!(a.health(ally), 50.0);
	let events = a.step(None, false);
	assert_eq!(affected(&events), vec![ally]);
	assert_eq!(a.health(ally), 70.0);
	assert_eq!(a.health(a.hero), 70.0, "the caster is not healed");
}

#[test]
fn raycast_conditions_range_and_walls_decide_who_receives() {
	// An enemy ahead fails the ally condition: nothing, but the cooldown is spent.
	let mut a = recipient_arena();
	let (enemy, _) = a.spawn("wanderer", 0.0, 2.0, false);
	a.wound(enemy, 50.0);
	a.press(MEND);
	let events = a.step(None, false);
	assert!(affected(&events).is_empty());
	assert_eq!(a.health(enemy), 50.0);
	assert!(a.sim.player_view(a.player).unwrap().categories[MEND.index()].cooldown > 0.0);
	// Out of range: nothing.
	let mut a = recipient_arena();
	let (far, _) = a.spawn("ally", 0.0, 8.0, false);
	a.wound(far, 50.0);
	a.press(MEND);
	a.step(None, false);
	assert_eq!(a.health(far), 50.0);
	// A wall in between: nothing.
	let mut a = recipient_arena();
	a.wall = Some(1.0);
	let (ally, _) = a.spawn("ally", 0.0, 2.0, false);
	a.wound(ally, 50.0);
	a.press(MEND);
	a.step(None, false);
	assert_eq!(a.health(ally), 50.0);
}

#[test]
fn raycast_accessories_land_on_the_recipient_for_their_duration() {
	let mut a = recipient_arena();
	let (enemy, _) = a.spawn("wanderer", 0.0, 2.0, false);
	a.press(JINX);
	let events = a.step(None, false);
	assert_eq!(affected(&events), vec![enemy]);
	let remaining = a.holds(enemy, "haste").expect("jinx gives the enemy haste");
	assert!((remaining - 2.0).abs() < 0.05, "{remaining}");
	assert_eq!(a.holds(a.hero, "haste"), None);
	// On an ally: nothing.
	let mut a = recipient_arena();
	let (ally, _) = a.spawn("ally", 0.0, 2.0, false);
	a.press(JINX);
	a.step(None, false);
	assert_eq!(a.holds(ally, "haste"), None);
}

#[test]
fn area_effects_reach_everyone_in_range_who_meets_the_conditions_at_once() {
	let mut a = recipient_arena();
	let (near_ally, _) = a.spawn("ally", 1.0, 0.0, false);
	let (far_ally, _) = a.spawn("ally", 0.0, 10.0, false);
	let (enemy, _) = a.spawn("wanderer", -1.0, 0.0, false);
	for c in [a.hero, near_ally, far_ally, enemy] {
		a.wound(c, 50.0);
	}
	let events = a.press(AURA);
	let mut hit = affected(&events);
	hit.sort();
	let mut expected = vec![a.hero, near_ally];
	expected.sort();
	assert_eq!(hit, expected);
	assert_eq!((a.health(a.hero), a.health(near_ally)), (60.0, 60.0));
	assert_eq!((a.health(far_ally), a.health(enemy)), (50.0, 50.0));
}

#[test]
fn a_chosen_target_in_range_receives_a_raycast_effect_directly() {
	let mut a = recipient_arena();
	let (ally, _) = a.spawn("ally", 3.0, 0.0, false);
	let (far, _) = a.spawn("ally", 9.0, 0.0, false);
	a.wound(ally, 50.0);
	a.wound(far, 50.0);
	let defs = a.sim.definitions.clone().unwrap();
	let mend = mythic_definitions::accessories::accessory_index(&defs.accessories, "mend").unwrap();
	let used = mythic_combat::effects::UsedEffect {
		source: a.hero,
		accessory: mend,
		effect: 0,
		kind: defs.accessories[mend].effects[0].kind,
	};
	let mut events = Vec::new();
	// Beside the hero (not along its aim), within range: applied at once.
	assert_eq!(mythic_combat::effects::apply_to_target(&mut a.sim.world, &defs, used, ally, 5.0, &mut events), Ok(true));
	assert_eq!(a.health(ally), 70.0);
	assert_eq!(mythic_combat::effects::apply_to_target(&mut a.sim.world, &defs, used, far, 5.0, &mut events), Ok(false));
	assert_eq!(a.health(far), 50.0);
	assert_eq!(affected(&events), vec![ally]);
}

// ---- Statuses (docs/features/statuses.md) ----

const SNEAK: ActionCategoryId = ActionCategoryId(3);

/// The fixture plus Kotlin's Ninja as data: an `ambush` attribute amplifying physical
/// damage; `invisibility` (category sneak) adds `invisible` (tag invisible, hidden, ends on
/// use) for 5 s; `backstab` gives +100 ambush while invisible. The hero holds both. (Allies'
/// AI still seeing a hidden character is covered by `mythic_ai::knowledge` tests.)
fn ninja_arena() -> Arena {
	patched_arena(|name, text| match name {
		"stats" => text.replacen("\"stats\": [", r#""stats": [ { "key": "ambush", "kind": "attribute" },"#, 1),
		"damage_types" => text.replacen(r#""resisted_by": ["armor"]"#, r#""resisted_by": ["armor"], "amplified_by": ["ambush"]"#, 1),
		"action_categories" => text.replacen(
			r#"{ "id": "mobility", "description": "Movement abilities (Shift / B)." }"#,
			r#"{ "id": "mobility", "description": "Movement abilities (Shift / B)." }, { "id": "sneak" }"#,
			1,
		),
		"accessories" => text.replacen(
			r#""accessories": ["#,
			r#""accessories": [
				{ "id": "invisible", "tags": ["invisible"], "expires_on_use": true,
				  "effects": [ { "trigger": "passive", "kind": "hidden" } ] },
				{ "id": "invisibility", "category": "sneak", "effects": [ { "trigger": "primary", "kind": "add_accessory",
					"accessory": "invisible", "duration": 5, "cooldown": 4, "cooldown_paused_by": ["invisible"] } ] },
				{ "id": "backstab", "effects": [ { "trigger": "passive", "kind": "modifier", "stat": "ambush", "op": "add",
					"amount": 100, "conditions": [ { "kind": "tags", "tags": ["invisible"] } ] } ] },"#,
			1,
		),
		"characters" => text.replacen(
			r#""accessories": ["stamina_regen", "sword", "missile_wand", "dash"]"#,
			r#""accessories": ["stamina_regen", "sword", "missile_wand", "dash", "invisibility", "backstab"]"#,
			1,
		),
		_ => text,
	})
}

#[test]
fn backstab_doubles_the_attack_that_breaks_invisibility() {
	let mut a = ninja_arena();
	let (monster, _) = a.spawn("wanderer", 0.0, 1.5, false);
	a.press(SNEAK);
	assert!(a.sim.player_view(a.player).unwrap().hidden);
	let events = a.press(MELEE);
	assert!(!a.sim.player_view(a.player).unwrap().hidden, "the swing ends invisibility");
	assert!(!events.is_empty());
	a.step(None, false);
	assert_eq!(a.health(monster), 50.0, "25 × (1 + 100%)");
	// The next swing (after the 0.5 s cooldown) is ordinary.
	a.run(0.6, false);
	a.press(MELEE);
	a.step(None, false);
	assert_eq!(a.health(monster), 25.0);
}

#[test]
fn debug_accessories_land_next_step_and_expire() {
	let mut a = ninja_arena();
	assert_eq!(
		a.sim.debug_add_accessory(a.hero, "nonsense", None),
		Err(mythic_world::error::SimError::UnknownAccessoryDefinition)
	);
	assert_eq!(a.sim.debug_add_accessory(CharacterId(999), "invisible", None), Err(mythic_world::error::SimError::UnknownCharacter));
	a.sim.debug_add_accessory(a.hero, "invisible", Some(0.5)).unwrap();
	assert!(!a.sim.player_view(a.player).unwrap().hidden, "queued until the next step");
	a.step(None, false);
	assert!(a.sim.player_view(a.player).unwrap().hidden);
	a.run(0.6, false);
	assert!(!a.sim.player_view(a.player).unwrap().hidden, "the duration ends it");
}

#[test]
fn hidden_players_are_unseen_by_enemy_ai_until_the_status_ends() {
	let attacking = |a: &Arena, ai: CharacterId| {
		a.sim.world.controllers.iter().any(|c| {
			c.body.and_then(|b| a.sim.world.body(b)).is_some_and(|b| b.character == ai)
				&& matches!(&c.kind, ControllerKind::Ai(i) if i.decision.goal == Goal::Attack { target: a.hero })
		})
	};
	let mut a = ninja_arena();
	floor(&mut a.sim);
	a.press(SNEAK);
	let (wanderer, _) = a.spawn("wanderer", 0.0, 6.0, true);
	a.run(1.0, false);
	assert!(a.sim.is_hidden(a.hero));
	assert!(!attacking(&a, wanderer), "a hidden enemy is not perceived");
	// Invisibility lasts 5 s; then the wanderer sees and attacks.
	a.run(5.0, false);
	assert!(!a.sim.is_hidden(a.hero));
	assert!(attacking(&a, wanderer));
}

// ---- Damage over time, hazard zones and area missiles (docs/features/hazards.md) ----

const HAZARD: ActionCategoryId = ActionCategoryId(3);
const GRENADE: ActionCategoryId = ActionCategoryId(4);
const IGNITE: ActionCategoryId = ActionCategoryId(5);
const PYRE: ActionCategoryId = ActionCategoryId(6);

/// The fixture plus:
/// - a `fire` type resisted by `fire_resistance`; `burning`: 4 fire per 1 s
/// - `ignite` (category ignite): raycast `burning` for 10 s on enemies within 5 m
/// - `ring` (category hazard): a zone of radius 3 at the user for 1 s applying `burning`
///   (refresh 0.5) to enemies
/// - `grenade` (category grenade): 40 physical, 10 m/s, 45° up, gravity 10, fuse 3, blast 4
///   with falloff 0.5 (from the eye it lands about 11 m ahead after about 1.6 s)
/// - an `ally` (the hero's faction)
fn hazard_arena() -> Arena {
	patched_arena(|name, text| match name {
		"stats" => text.replacen("\"stats\": [", r#""stats": [ { "key": "fire_resistance", "kind": "attribute" },"#, 1),
		"damage_types" => text.replacen(
			r#""damage_types": ["#,
			r#""damage_types": [ { "id": "fire", "resisted_by": ["fire_resistance"] },"#,
			1,
		),
		"action_categories" => text.replacen(
			r#"{ "id": "mobility", "description": "Movement abilities (Shift / B)." }"#,
			r#"{ "id": "mobility", "description": "Movement abilities (Shift / B)." }, { "id": "hazard" }, { "id": "grenade" }, { "id": "ignite" }, { "id": "pyre" }"#,
			1,
		),
		"accessories" => text.replacen(
			r#""accessories": ["#,
			r#""accessories": [
				{ "id": "burning", "tags": ["burning"], "effects": [ { "trigger": "tick", "kind": "damage",
					"damages": [ { "type": "fire", "amount": 4 } ], "interval": 1 } ] },
				{ "id": "ignite", "category": "ignite", "effects": [ { "trigger": "primary", "kind": "add_accessory",
					"accessory": "burning", "duration": 10, "recipient": "raycast", "range": 5,
					"conditions": [ { "kind": "relationship", "is": ["enemy"] } ] } ] },
				{ "id": "ring", "category": "hazard", "effects": [ { "trigger": "primary", "kind": "zone", "radius": 3,
					"duration": 1, "status": "burning", "refresh": 0.5,
					"conditions": [ { "kind": "relationship", "is": ["enemy"] } ] } ] },
				{ "id": "pyre", "category": "pyre", "effects": [ { "trigger": "primary", "kind": "zone", "radius": 1,
					"duration": 1, "status": "burning", "refresh": 0.5, "place": "aim", "range": 6 } ] },
				{ "id": "grenade", "category": "grenade", "effects": [ { "trigger": "primary", "kind": "missile",
					"damages": [ { "type": "physical", "amount": 40 } ], "speed": 10, "range": 60, "pitch": 45,
					"gravity": 10, "fuse": 3, "blast_radius": 4, "falloff": 0.5 } ] },"#,
			1,
		),
		"characters" => text
			.replacen(
				r#""accessories": ["stamina_regen", "sword", "missile_wand", "dash"]"#,
				r#""accessories": ["stamina_regen", "sword", "missile_wand", "dash", "ring", "grenade", "ignite", "pyre"]"#,
				1,
			)
			.replacen(r#""characters": ["#, r#""characters": [ { "id": "ally", "faction": "player" },"#, 1),
		_ => text,
	})
}

fn holds_burning(a: &Arena, character: CharacterId) -> bool {
	let defs = a.sim.definitions.as_ref().unwrap();
	let tag = mythic_definitions::tags::tag_id(&defs.tags, "burning").unwrap();
	a.sim.world.character(character).unwrap().tags.has(tag)
}

fn damaged_by(events: &[SimEvent], target: CharacterId) -> Vec<(Option<CharacterId>, f64)> {
	events
		.iter()
		.filter_map(|e| match e {
			SimEvent::Damaged { target: t, source, amount, .. } if *t == target => Some((*source, *amount)),
			_ => None,
		})
		.collect()
}

#[test]
fn burning_deals_fire_each_second_credited_to_its_applier() {
	let mut a = hazard_arena();
	let (enemy, _) = a.spawn("wanderer", 0.0, 2.0, false);
	a.press(IGNITE);
	a.step(None, false);
	assert!(holds_burning(&a, enemy));
	// 4 fire per second, credited to the hero.
	let events = a.run(2.05, false);
	assert_eq!(damaged_by(&events, enemy), vec![(Some(a.hero), 4.0), (Some(a.hero), 4.0)]);
	assert!((a.health(enemy) - 92.0).abs() < 1e-9);
	// Resisted like any fire: 50% fire resistance halves it.
	let defs = a.sim.definitions.clone().unwrap();
	let resist = mythic_resourceful::stat_id(&defs.stats, "fire_resistance").unwrap();
	let index = a.sim.world.characters.iter().position(|c| c.id == enemy).unwrap();
	a.sim.world.characters[index].stats.effective[resist.index()] = 50.0;
	a.run(1.0, false);
	assert!((a.health(enemy) - 90.0).abs() < 1e-9);
	// Burning kills.
	a.wound(enemy, 88.0);
	let events = a.run(1.0, false);
	assert!(died(&events, enemy));
}

#[test]
fn zones_keep_burning_enemies_inside_and_spare_allies() {
	let mut a = hazard_arena();
	let (enemy, _) = a.spawn("wanderer", 2.0, 0.0, false);
	let (ally, _) = a.spawn("ally", -2.0, 0.0, false);
	let (far, _) = a.spawn("wanderer", 0.0, 8.0, false);
	a.press(HAZARD);
	assert_eq!(a.sim.zones().len(), 1);
	a.step(None, false);
	assert!(holds_burning(&a, enemy));
	assert!(!holds_burning(&a, ally) && !holds_burning(&a, far) && !holds_burning(&a, a.hero));
	// The zone lasts 1 s; its status lapses `refresh` (0.5 s) later.
	a.run(1.1, false);
	assert!(a.sim.zones().is_empty());
	assert!(holds_burning(&a, enemy));
	a.run(0.6, false);
	assert!(!holds_burning(&a, enemy));
}

#[test]
fn grenades_arc_rest_on_the_floor_then_explode_with_falloff() {
	let mut a = hazard_arena();
	a.ground = true;
	let (ally, _) = a.spawn("ally", 1.0, 1.0, false);
	let events = a.press(GRENADE);
	let grenade = events.iter().find_map(|e| match e {
		SimEvent::Activated { kind: ActivationKind::Missile, definition, .. } => Some(*definition),
		_ => None,
	});
	assert!(grenade.is_some());
	// It arcs up and comes down onto the floor, then waits.
	let mut landed = None;
	for _ in 0..(2.5 / DT) as u32 {
		a.step(None, false);
		if let Some(m) = a.sim.missiles().first().filter(|m| m.resting) {
			landed = Some(m.position);
			break;
		}
	}
	let landed = landed.expect("the grenade comes to rest before its fuse");
	assert!(landed.z.abs() < 0.05 && landed.y > 2.0, "{landed:?}");
	// Put enemies at the blast centre's torso height and at 2 m (half the radius) away.
	let (near, near_body) = a.spawn("wanderer", landed.x, landed.y, false);
	let (mid, _) = a.spawn("wanderer", landed.x + 2.0, landed.y, false);
	let (outside, _) = a.spawn("wanderer", landed.x + 6.0, landed.y, false);
	let _ = near_body;
	let events = a.run(2.0, false);
	assert!(a.sim.missiles().is_empty());
	assert!(events.iter().any(|e| matches!(e, SimEvent::Exploded { source, radius, accessory, .. }
		if *source == a.hero && *radius == 4.0 && *accessory == grenade)));
	// Falloff 0.5^(d/4): the near one (torso 0.9 m above the blast) loses about 34.8, the
	// one 2 m out (about 2.19 m) about 27.4; outside the radius nothing.
	let lost = |c| 100.0 - a.health(c);
	let expected = |d: f64| 40.0 * 0.5f64.powf(d / 4.0);
	assert!((lost(near) - expected(0.9)).abs() < 0.5, "{}", lost(near));
	assert!((lost(mid) - expected((4.0f64 + 0.81).sqrt())).abs() < 0.5, "{}", lost(mid));
	assert_eq!(lost(outside), 0.0);
	assert!(events.iter().any(|e| matches!(e, SimEvent::Wounded { target, .. } if *target == near)));
	// Never the thrower or its allies.
	assert_eq!((a.health(a.hero), a.health(ally)), (100.0, 100.0));
}

#[test]
fn a_blast_missile_hitting_a_body_explodes_at_once() {
	let mut a = hazard_arena();
	a.ground = true;
	// On the grenade's descent (about 1.65 m up at 10 m out): it meets the enemy before the floor.
	let (enemy, _) = a.spawn("wanderer", 0.0, 10.0, false);
	let events = a.press(GRENADE);
	assert!(!events.iter().any(|e| matches!(e, SimEvent::Exploded { .. })));
	let mut exploded = false;
	for _ in 0..(2.0 / DT) as u32 {
		let events = a.step(None, false);
		assert!(a.sim.missiles().iter().all(|m| !m.resting), "it should not land first");
		if events.iter().any(|e| matches!(e, SimEvent::Exploded { .. })) {
			exploded = true;
			break;
		}
	}
	assert!(exploded, "a body hit detonates before the fuse");
	assert!(a.health(enemy) < 100.0);
}

#[test]
fn aimed_zones_land_where_the_ray_stops() {
	// A wall 4 m ahead: the zone lands on it (next step).
	let mut a = hazard_arena();
	a.wall = Some(4.0);
	a.press(PYRE);
	assert!(a.sim.zones().is_empty(), "placed when the ray resolves");
	a.step(None, false);
	let zone = a.sim.zones()[0];
	assert!((zone.position.y - 4.0).abs() < 0.05 && zone.owner == a.hero, "{zone:?}");
	// Nothing in the way: at the ray's end, 6 m out.
	let mut a = hazard_arena();
	a.press(PYRE);
	a.step(None, false);
	assert!((a.sim.zones()[0].position.y - 6.0).abs() < 0.05);
}

#[test]
fn burning_from_an_ally_does_not_hurt() {
	let mut a = hazard_arena();
	let (ally, _) = a.spawn("ally", 0.0, 2.0, false);
	let defs = a.sim.definitions.clone().unwrap();
	let burning = mythic_definitions::accessories::accessory_index(&defs.accessories, "burning").unwrap();
	let index = a.sim.world.characters.iter().position(|c| c.id == ally).unwrap();
	let hero = a.hero;
	let mythic_world::World { characters, ids, .. } = &mut a.sim.world;
	mythic_accessories::add_sourced(&mut characters[index], &defs, &mut ids.next_accessory, burning, Some(5.0), Some(hero))
		.unwrap();
	a.run(2.1, false);
	assert_eq!(a.health(ally), 100.0, "credited to an ally: harmless");
}

// ---- Summons and obstacles (docs/features/summons.md) ----

const SUMMON: ActionCategoryId = ActionCategoryId(3);
const WALL: ActionCategoryId = ActionCategoryId(4);

/// The fixture plus:
/// - `summon_pet` (category summon): a `pet` 1.6 m ahead for 2 s
/// - `ice_wall` (category wall): a 4 × 2 × 0.2 m obstacle 2 m ahead for 1 s
/// - a `pet` (no faction of its own; claws, combatant) and an unaligned `hermit`
fn summon_arena() -> Arena {
	patched_arena(|name, text| match name {
		"action_categories" => text.replacen(
			r#"{ "id": "mobility", "description": "Movement abilities (Shift / B)." }"#,
			r#"{ "id": "mobility", "description": "Movement abilities (Shift / B)." }, { "id": "summon" }, { "id": "wall" }"#,
			1,
		),
		"accessories" => text.replacen(
			r#""accessories": ["#,
			r#""accessories": [
				{ "id": "summon_pet", "category": "summon", "effects": [ { "trigger": "primary", "kind": "summon",
					"character": "pet", "duration": 2, "range": 1.6, "cooldown": 0.1 } ] },
				{ "id": "ice_wall", "category": "wall", "effects": [ { "trigger": "primary", "kind": "obstacle",
					"size": [4, 2, 0.2], "duration": 1, "range": 2 } ] },"#,
			1,
		),
		"characters" => text
			.replacen(
				r#""accessories": ["stamina_regen", "sword", "missile_wand", "dash"]"#,
				r#""accessories": ["stamina_regen", "sword", "missile_wand", "dash", "summon_pet", "ice_wall"]"#,
				1,
			)
			.replacen(
				r#""characters": ["#,
				r#""characters": [ { "id": "pet", "accessories": ["claws"], "ai": { "combatant": true } }, { "id": "hermit" },"#,
				1,
			),
		_ => text,
	})
}

/// Summon a pet (two steps: the use, then the placement ray's answer); returns it and its body.
fn summon_pet(a: &mut Arena) -> (CharacterId, BodyId) {
	let events = a.press(SUMMON);
	assert!(!events.iter().any(|e| matches!(e, SimEvent::BodySpawned { .. })), "placed when the ray resolves");
	let events = a.step(None, false);
	events
		.iter()
		.find_map(|e| match e {
			SimEvent::BodySpawned { character, body, .. } => Some((*character, *body)),
			_ => None,
		})
		.expect("a summon appears")
}

fn harms(a: &Arena, source: CharacterId, target: CharacterId) -> bool {
	mythic_combat::damage::can_harm(&a.sim.world, a.sim.definitions.as_ref().unwrap(), Some(source), target)
}

#[test]
fn a_summon_appears_in_front_of_its_master_and_serves_it() {
	let mut a = summon_arena();
	let (pet, body) = summon_pet(&mut a);
	let record = a.sim.world.character(pet).unwrap();
	assert_eq!(record.definition, "pet");
	assert_eq!(record.master, Some(a.hero));
	assert_eq!(record.faction, a.sim.world.character(a.hero).unwrap().faction);
	assert!(record.lifetime.is_some_and(|l| l > 1.9 && l <= 2.0), "{:?}", record.lifetime);
	let pose = a.sim.world.body(body).unwrap().pose;
	assert!(pose.x.abs() < 1e-4 && (pose.y - 1.6).abs() < 1e-4 && pose.z.abs() < 1e-4, "{pose:?}");
	assert!(a
		.sim
		.world
		.controllers
		.iter()
		.any(|c| c.body == Some(body) && matches!(c.kind, ControllerKind::Ai(_))));
}

#[test]
fn a_wall_in_the_way_clips_where_a_summon_appears() {
	let mut a = summon_arena();
	a.wall = Some(1.0);
	let (_, body) = summon_pet(&mut a);
	let y = a.sim.world.body(body).unwrap().pose.y;
	assert!((y - (1.0 - CAPSULE_RADIUS)).abs() < 0.03, "{y}");
}

#[test]
fn summons_are_dismissed_when_their_lifetime_ends() {
	let mut a = summon_arena();
	let (pet, body) = summon_pet(&mut a);
	a.run(1.8, false);
	assert!(a.sim.world.character(pet).is_some());
	let events = a.run(0.3, false);
	assert!(events.contains(&SimEvent::BodyRemoved { body }), "{events:?}");
	assert!(!died(&events, pet), "dismissed, not killed");
	assert!(a.sim.world.character(pet).is_none());
	assert!(a.sim.world.body(body).is_none());
	assert!(!a.sim.world.controllers.iter().any(|c| c.body == Some(body)));
	// Every AI controller left belongs to a character that still exists.
	assert_eq!(a.sim.world.controllers.len(), 1, "only the player's controller remains");
}

#[test]
fn a_dead_summon_waits_out_its_corpse_then_takes_its_records_with_it() {
	let mut a = summon_arena();
	let (pet, body) = summon_pet(&mut a);
	a.sim.queue_damage(pet, 1000.0);
	assert!(died(&a.step(None, false), pet));
	// Its 2 s lifetime doesn't run while dead: the corpse stays for CORPSE_LIFETIME.
	a.run(2.5, false);
	assert!(a.sim.world.body(body).is_some_and(|b| b.is_corpse()));
	let events = a.run((CORPSE_LIFETIME - 2.5) as f32 + 0.1, false);
	assert!(events.contains(&SimEvent::BodyRemoved { body }));
	assert!(a.sim.world.character(pet).is_none());
	assert_eq!(a.sim.world.controllers.len(), 1);
}

#[test]
fn master_linked_characters_never_harm_each_other() {
	let mut a = summon_arena();
	let (pet, pet_body) = summon_pet(&mut a);
	assert!(!harms(&a, a.hero, pet) && !harms(&a, pet, a.hero));
	// The hero's sword sweeps through its pet unharmed.
	a.sim.world.body_mut(pet_body).unwrap().pose.y = 1.2;
	let before = a.health(pet);
	a.press(MELEE);
	a.step(None, false);
	assert_eq!(a.health(pet), before);
	// The master's enemies are the pet's.
	let (monster, _) = a.spawn("wanderer", 5.0, 5.0, false);
	assert!(harms(&a, pet, monster) && harms(&a, monster, pet));
	// An unaligned master and its summons are allies too, and so are summons of one master.
	let (hermit, _) = a.spawn("hermit", -5.0, 0.0, false);
	let (first, _) = a.spawn("pet", -5.0, 2.0, false);
	let (second, _) = a.spawn("pet", -5.0, 4.0, false);
	for summon in [first, second] {
		a.sim.world.character_mut(summon).unwrap().master = Some(hermit);
	}
	let (stray, _) = a.spawn("pet", -5.0, 6.0, false);
	assert!(!harms(&a, hermit, first) && !harms(&a, first, hermit) && !harms(&a, first, second));
	assert!(harms(&a, hermit, stray), "unaligned strangers are neutral");
}

#[test]
fn dismissing_a_summon_leaves_what_it_owned_inert() {
	let mut a = summon_arena();
	let (pet, _) = summon_pet(&mut a);
	let defs = a.sim.definitions.clone().unwrap();
	let haste = mythic_definitions::accessories::accessory_index(&defs.accessories, "haste").unwrap();
	// A long zone the pet placed, and a status it applied to its master.
	a.sim.world.zones.push(mythic_world::Zone {
		id: mythic_ids::ZoneId(99),
		owner: pet,
		position: Vector3::new(20.0, 20.0, 0.0),
		radius: 1.0,
		remaining: 10.0,
		status: haste,
		refresh: 0.5,
		accessory: haste,
		effect: 0,
	});
	let mythic_world::World { characters, ids, .. } = &mut a.sim.world;
	let hero = characters.iter_mut().find(|c| c.id == a.hero).unwrap();
	mythic_accessories::add_sourced(hero, &defs, &mut ids.next_accessory, haste, Some(10.0), Some(pet)).unwrap();
	// `step` asserts no errors on every step.
	a.run(2.5, false);
	assert!(a.sim.world.character(pet).is_none());
	assert_eq!(a.sim.zones().len(), 1, "the zone runs out its time");
	assert!(a.holds(a.hero, "haste").is_some());
}

#[test]
fn obstacles_stand_in_front_facing_their_user_then_expire() {
	let mut a = summon_arena();
	a.sim.world.body_mut(a.hero_body).unwrap().pose.yaw = std::f32::consts::FRAC_PI_2;
	a.press(WALL);
	assert!(a.sim.obstacles().is_empty(), "placed when the ray resolves");
	a.step(None, false);
	let obstacle = a.sim.obstacles()[0];
	// Yaw π/2 faces −X.
	assert!((obstacle.position.x + 2.0).abs() < 1e-4 && obstacle.position.y.abs() < 1e-4, "{obstacle:?}");
	assert_eq!((obstacle.owner, obstacle.yaw, obstacle.size), (a.hero, std::f32::consts::FRAC_PI_2, [4.0, 2.0, 0.2]));
	a.run(1.0, false);
	assert!(a.sim.obstacles().is_empty());
}

#[test]
fn an_obstacle_stops_short_of_a_wall_by_half_its_depth() {
	let mut a = summon_arena();
	a.wall = Some(1.5);
	a.press(WALL);
	a.step(None, false);
	let y = a.sim.obstacles()[0].position.y;
	assert!((y - 1.4).abs() < 0.03, "{y}");
}

// ---- AI using abilities (docs/features/ai.md, "Abilities") ----

/// The fixture plus abilities the AI uses (none in a player category) and monsters holding
/// them, all of the `monsters` faction:
/// - `salve`: heal +30 to the user, 5 s cooldown; `medic` (salve, claws, combatant)
/// - `mend`: raycast heal +20, range 5, self and allies, 1 s cooldown; `healer` (mend,
///   never roams) and `patient` (nothing)
/// - `vanish`: `invisible` (hidden, ends on use) for 5 s; `assassin` (claws, vanish)
/// - `call_pet`: a `pet` (claws) 1.6 m ahead for 10 s, 3 s cooldown; `sage` (call_pet,
///   never roams)
/// - `flame_ring`: a zone of radius 2 at the target for 2 s applying `burning` to enemies,
///   5 s cooldown; `pyro` (flame_ring)
/// - `sentry`: fearless, roams once alerted
fn ability_arena() -> Arena {
	patched_arena(|name, text| match name {
		"accessories" => text.replacen(
			r#""accessories": ["#,
			r#""accessories": [
				{ "id": "salve", "effects": [ { "trigger": "primary", "kind": "modify_resource",
					"resource": "health", "amount": 30, "cooldown": 5 } ] },
				{ "id": "mend", "effects": [ { "trigger": "primary", "kind": "modify_resource",
					"resource": "health", "amount": 20, "recipient": "raycast", "range": 5, "cooldown": 1,
					"conditions": [ { "kind": "relationship", "is": ["self", "ally"] } ] } ] },
				{ "id": "invisible", "tags": ["invisible"], "expires_on_use": true,
				  "effects": [ { "trigger": "passive", "kind": "hidden" } ] },
				{ "id": "vanish", "effects": [ { "trigger": "primary", "kind": "add_accessory",
					"accessory": "invisible", "duration": 5, "cooldown": 4, "cooldown_paused_by": ["invisible"] } ] },
				{ "id": "call_pet", "effects": [ { "trigger": "primary", "kind": "summon",
					"character": "pet", "duration": 10, "range": 1.6, "cooldown": 3 } ] },
				{ "id": "burning", "tags": ["burning"], "effects": [ { "trigger": "tick", "kind": "damage",
					"damages": [ { "type": "physical", "amount": 4 } ], "interval": 1 } ] },
				{ "id": "flame_ring", "effects": [ { "trigger": "primary", "kind": "zone", "radius": 2,
					"duration": 2, "status": "burning", "refresh": 0.5, "place": "target", "cooldown": 5,
					"conditions": [ { "kind": "relationship", "is": ["enemy"] } ] } ] },"#,
			1,
		),
		"characters" => text.replacen(
			r#""characters": ["#,
			r#""characters": [
				{ "id": "medic", "faction": "monsters", "accessories": ["salve", "claws"], "ai": { "combatant": true } },
				{ "id": "healer", "faction": "monsters", "accessories": ["mend"], "ai": { "roaming": "never" } },
				{ "id": "patient", "faction": "monsters" },
				{ "id": "assassin", "faction": "monsters", "accessories": ["claws", "vanish"], "ai": { "combatant": true } },
				{ "id": "pet", "accessories": ["claws"], "ai": { "combatant": true } },
				{ "id": "sage", "faction": "monsters", "accessories": ["call_pet"],
				  "ai": { "combatant": true, "roaming": "never" } },
				{ "id": "pyro", "faction": "monsters", "accessories": ["flame_ring"], "ai": { "combatant": true } },
				{ "id": "sentry", "faction": "monsters", "accessories": ["plodding"],
				  "ai": { "fearless": true, "roaming": "when_alerted" } },"#,
			1,
		),
		_ => text,
	})
}

/// The goal of the AI mind possessing `character`'s body.
fn goal_of(a: &Arena, character: CharacterId) -> Goal {
	a.sim
		.world
		.controllers
		.iter()
		.find(|c| c.body.and_then(|b| a.sim.world.body(b)).is_some_and(|b| b.character == character))
		.and_then(|c| match &c.kind {
			ControllerKind::Ai(i) => Some(i.decision.goal),
			ControllerKind::Player(_) => None,
		})
		.expect("an AI mind")
}

#[test]
fn a_wounded_ai_heals_itself_below_two_thirds() {
	let mut a = ability_arena();
	floor(&mut a.sim);
	let (medic, _) = a.spawn("medic", 0.0, 20.0, true);
	a.wound(medic, 30.0);
	a.run(1.0, false);
	assert_eq!(a.health(medic), 70.0, "above two thirds: no heal");
	a.wound(medic, 20.0);
	a.run(1.0, false);
	assert_eq!(a.health(medic), 80.0, "salve +30");
}

#[test]
fn a_healer_walks_to_a_wounded_ally_and_mends_it() {
	let mut a = ability_arena();
	floor(&mut a.sim);
	// Out of the hero's sight (25 m).
	let (healer, _) = a.spawn("healer", -5.0, -27.0, true);
	let (patient, _) = a.spawn("patient", 5.0, -27.0, false);
	a.run(1.0, true);
	assert_eq!(goal_of(&a, healer), Goal::Idle, "a whole ally needs nothing");
	a.wound(patient, 60.0);
	a.run(1.0, false);
	assert_eq!(goal_of(&a, healer), Goal::Heal { target: patient });
	assert_eq!(a.health(patient), 40.0, "10 m away: out of reach");
	a.run(4.0, true);
	assert!(a.health(patient) >= 60.0, "mended: {}", a.health(patient));
}

#[test]
fn an_assassin_vanishes_then_its_attack_ends_the_status() {
	let mut a = ability_arena();
	floor(&mut a.sim);
	let (assassin, _) = a.spawn("assassin", 0.0, 1.5, true);
	let mut steps = 0;
	while !a.sim.is_hidden(assassin) {
		a.step(None, false);
		steps += 1;
		assert!(steps < 60, "never vanished");
	}
	assert_eq!(a.health(a.hero), 100.0, "concealing comes before attacking");
	while a.health(a.hero) == 100.0 {
		a.step(None, false);
		steps += 1;
		assert!(steps < 120, "never attacked");
	}
	assert!(!a.sim.is_hidden(assassin), "the attack ends invisibility (well before its 5 s)");
}

#[test]
fn a_sage_summons_a_pet_on_seeing_an_enemy() {
	let mut a = ability_arena();
	floor(&mut a.sim);
	let (sage, _) = a.spawn("sage", 0.0, 10.0, true);
	let events = a.run(1.0, false);
	let pet = events
		.iter()
		.find_map(|e| match e {
			SimEvent::BodySpawned { character, .. } if *character != sage => Some(*character),
			_ => None,
		})
		.expect("a pet appears");
	assert_eq!(a.sim.world.character(pet).unwrap().master, Some(sage));
	// One pet per cooldown (3 s).
	let spawned = |events: &[SimEvent]| events.iter().filter(|e| matches!(e, SimEvent::BodySpawned { .. })).count();
	assert_eq!(spawned(&events), 1);
}

#[test]
fn a_pyro_rings_its_target_with_fire() {
	let mut a = ability_arena();
	floor(&mut a.sim);
	let (pyro, _) = a.spawn("pyro", 0.0, 12.0, true);
	a.run(0.5, false);
	let zone = a.sim.zones().first().expect("a ring");
	assert_eq!(zone.owner, pyro);
	assert!(zone.position.horizontal_distance(Vector3::ZERO) < 0.01, "{:?}", zone.position);
	a.step(None, false);
	assert!(holds_burning(&a, a.hero));
}

#[test]
fn a_sentry_stands_until_alerted_then_roams() {
	let mut a = ability_arena();
	floor(&mut a.sim);
	let (sentry, body) = a.spawn("sentry", 0.0, 28.0, true);
	a.run(2.0, false);
	assert_eq!(goal_of(&a, sentry), Goal::Idle);
	// Seen the hero once (it is fearless, so it neither flees nor fights)…
	a.sim.world.body_mut(body).unwrap().pose.y = 10.0;
	a.run(0.5, false);
	// …and roams from then on, even out of sight.
	a.sim.world.body_mut(body).unwrap().pose.y = 28.0;
	a.run(1.0, false);
	assert!(matches!(goal_of(&a, sentry), Goal::Roam { .. }), "{:?}", goal_of(&a, sentry));
}
