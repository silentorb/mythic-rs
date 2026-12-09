//! The per-step pipeline: service replies (hits) → reports in → life timers →
//! accessories → category activations → AI (crowd sync, thinks and their
//! attacks, crowd update, steering) → missiles → intents → velocities → commands,
//! queries and events out.

use mythic_accessories::{self as accessories, Action, UseOutcome};
use mythic_definitions::accessories::{EffectCondition, EffectDefinition, EffectKind, Recipient, Relation, Trigger, ZonePlace};
use mythic_definitions::damage_types::DamageParts;
use mythic_ai::{Ability, AbilityOption, ActionRequest, AttackOption, HealReach, ZoneReach};
use mythic_combat::{self as combat, attacks, life};
use mythic_world::events::{ActivationKind, SimEvent};
use mythic_ids::AccessoryId;
use mythic_world::{Life};
use mythic_definitions::action_categories::{ActionCategoryId, MAX_ACTION_CATEGORIES};
use mythic_combat::services::{PhysicsQuery, PhysicsResult, Purpose};
use mythic_resourceful::{can_pay, resource_max, resource_value, stat_id};
use mythic_ai::schedule::{due_thinkers, first_think_tick, MAX_THINKS_PER_STEP, THINK_INTERVAL_TICKS};
use mythic_characters::steering::steer;
use mythic_ai::{self as ai, Observed, Observer, ThinkContext};
use mythic_definitions::{character_definition, load_definitions, Definitions};
use mythic_data::{DataDocument, DefinitionError};
use mythic_world::error::SimError;
use mythic_ids::{BodyId, CharacterId, ControllerId};
use mythic_characters::intent::{self as intent, MoveIntent, PlayerInput};
use mythic_characters::locomotion::{next_velocity, LocomotionParams};
use mythic_math::Vector3;
use crate::navigation::{self, Navigation};
use mythic_world::{Body, ControllerKind, Pose, World};
use mythic_nav::{NavBuildConfig, NavError, NavMesh};

/// Client → sim: a body's physical state after the previous `move_and_slide`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyReport {
	pub body: BodyId,
	pub pose: Pose,
	pub velocity: Vector3,
	pub on_floor: bool,
	pub gravity: Vector3,
}

/// Sim → client: what to apply to a body before `move_and_slide` this step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyCommand {
	pub body: BodyId,
	pub velocity: Vector3,
	pub look_yaw_delta: f32,
	pub look_pitch_delta: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct StepInput<'a> {
	pub dt: f32,
	pub player_inputs: &'a [PlayerInput],
	pub body_reports: &'a [BodyReport],
}

/// Explicit outcome of a step. Reports for unknown bodies are skipped and
/// counted so the host can log a desync without the whole step failing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepSummary {
	pub unknown_reports: u32,
	/// Activation outcomes this step (for UI/AI feedback and tests).
	pub uses: Vec<(CharacterId, Action, UseOutcome)>,
	/// Accessory/stat failures this step. Data is validated at load, so these indicate a bug;
	/// the step still completes for every other character.
	pub errors: Vec<(CharacterId, SimError)>,
	/// Service results that named no pending query (skipped).
	pub unknown_results: u32,
}

/// One body's transform for presentation snapshots (RH Z-up).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SnapshotEntity {
	pub entity_id: u32,
	pub pos_x: f32,
	pub pos_y: f32,
	pub pos_z: f32,
	pub yaw: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
	pub tick: u64,
	pub entities: Vec<SnapshotEntity>,
}

/// Per-step AI output: each AI body's steering intent, and the attacks its mind chose.
type AiStepOutput = (Vec<(BodyId, MoveIntent)>, Vec<(CharacterId, ActionRequest)>);

/// One action category as the HUD shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CategoryView {
	/// Definition index of the category's active accessory; `None` = none held.
	pub definition: Option<usize>,
	/// Longest remaining cooldown of its activated effects as a fraction of the full
	/// cooldown (0 = ready).
	pub cooldown: f32,
}

/// What a player's HUD shows, read after a step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerView {
	pub character: Option<CharacterId>,
	pub health: f64,
	pub health_max: f64,
	pub stamina: f64,
	pub stamina_max: f64,
	pub alive: bool,
	/// Seconds until respawn while dead; 0 otherwise.
	pub respawn_in: f64,
	/// Per action category, in declaration order (the first `category_count` are used).
	pub categories: [CategoryView; MAX_ACTION_CATEGORIES],
	pub category_count: usize,
	/// Definition index of the wielded accessory (the view model): the last used
	/// category's active accessory, else the first category's that has one.
	pub wielded: Option<usize>,
	/// The character is hidden from enemies (a held `hidden` status), for presentation.
	pub hidden: bool,
}

/// Why `Sim::load_definitions` refused a definition set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadDefinitionsError {
	/// Characters exist that were built from the current definitions.
	InUse,
	Invalid(DefinitionError),
}

impl std::fmt::Display for LoadDefinitionsError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			LoadDefinitionsError::InUse => f.write_str("definitions cannot change while characters exist"),
			LoadDefinitionsError::Invalid(e) => write!(f, "{e}"),
		}
	}
}

/// Outcome of a successful `Sim::build_navigation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavStats {
	pub polygons: u32,
}

/// Seed for the sim's xorshift64 state (AI roam/flee point picks).
pub const DEFAULT_RNG_SEED: u64 = 0x005E_ED0F_3A12_7C0D;

/// Authoritative state: the record tables plus step bookkeeping and the navigation
/// resource. Not `Clone`: the navmesh is a native resource.
#[derive(Debug)]
pub struct Sim {
	pub world: World,
	/// Game data; `None` until `load_definitions` succeeds.
	pub definitions: Option<Definitions>,
	tick: u64,
	/// Seconds simulated (sum of step `dt`).
	time: f64,
	/// xorshift64 state, advanced by AI point picks. Deterministic per seed.
	rng: u64,
	/// `None` until `build_navigation` succeeds; AI idles without it.
	navigation: Option<Navigation>,
	commands: Vec<BodyCommand>,
	/// Physics queries emitted by the last step.
	queries: Vec<PhysicsQuery>,
	/// Why each of `queries` was asked; resolved at the start of the next step.
	pending: Vec<(u32, Purpose)>,
	/// Results for `pending`, applied at the start of the next step.
	results: Vec<PhysicsResult>,
	/// Events from the last step.
	events: Vec<SimEvent>,
	/// Sourceless damage to apply at the start of the next step (debug/automation).
	queued_damage: Vec<(CharacterId, f64)>,
	/// Accessories to add at the start of the next step (debug/automation): character,
	/// definition id, duration.
	queued_accessories: Vec<(CharacterId, String, Option<f64>)>,
}

impl Default for Sim {
	fn default() -> Self {
		Self {
			world: World::default(),
			definitions: None,
			tick: 0,
			time: 0.0,
			rng: DEFAULT_RNG_SEED,
			navigation: None,
			commands: Vec::new(),
			queries: Vec::new(),
			pending: Vec::new(),
			results: Vec::new(),
			events: Vec::new(),
			queued_damage: Vec::new(),
			queued_accessories: Vec::new(),
		}
	}
}

impl Sim {
	pub fn new() -> Self {
		Self::default()
	}

	pub fn tick(&self) -> u64 {
		self.tick
	}

	/// Replace the definitions. All-or-nothing; refused once characters exist.
	pub fn load_definitions(&mut self, documents: &[DataDocument]) -> Result<(), LoadDefinitionsError> {
		if !self.world.characters.is_empty() {
			return Err(LoadDefinitionsError::InUse);
		}
		self.definitions = Some(load_definitions(documents).map_err(LoadDefinitionsError::Invalid)?);
		Ok(())
	}

	/// Build the level navmesh from a sim-space (Z-up) triangle soup, replacing any
	/// previous one (crowd agents are re-created next step). On error the previous
	/// navigation is kept.
	pub fn build_navigation(
		&mut self,
		vertices: &[Vector3],
		triangles: &[[u32; 3]],
		config: &NavBuildConfig,
	) -> Result<NavStats, NavError> {
		let points: Vec<[f32; 3]> = vertices.iter().map(|v| v.to_array()).collect();
		let mesh = NavMesh::build(&points, triangles, config)?;
		let stats = NavStats {
			polygons: mesh.poly_count(),
		};
		self.navigation = Some(Navigation::new(mesh));
		Ok(stats)
	}

	pub fn navigation(&self) -> Option<&Navigation> {
		self.navigation.as_ref()
	}

	/// Commands produced by the most recent `step`, one per body in body order.
	pub fn commands(&self) -> &[BodyCommand] {
		&self.commands
	}

	/// One step: last step's hits → reports → life timers → accessory update (every
	/// character) → category activations → AI → missiles → intents and
	/// locomotion (so stat changes apply on the same step) → commands, queries, events.
	pub fn step(&mut self, input: &StepInput) -> StepSummary {
		self.events.clear();
		let mut queries = Vec::new();
		let mut pending = Vec::new();
		let mut summary = StepSummary::default();
		if let Some(definitions) = self.definitions.as_ref() {
			let mut placements = Vec::new();
			let (unknown, errors) = attacks::resolve(
				&mut self.world,
				definitions,
				&self.pending,
				&self.results,
				&mut self.events,
				&mut placements,
			);
			summary.unknown_results = unknown;
			summary.errors.extend(errors);
			for placement in placements {
				let ground = ground_point(self.navigation.as_ref(), placement.point);
				if let Err(e) = combat::summons::place(&mut self.world, definitions, &placement, ground, &mut self.events) {
					summary.errors.push((placement.order.owner, e));
				}
			}
		}
		self.pending.clear();
		self.results.clear();
		if let Some(definitions) = self.definitions.as_ref() {
			for (character, amount) in self.queued_damage.drain(..) {
				if let Err(e) =
					combat::damage::apply_damage(
						&mut self.world,
						definitions,
						character,
						&DamageParts::single(None, amount),
						None,
						&mut self.events,
					)
				{
					summary.errors.push((character, e));
				}
			}
			for (character, id, duration) in self.queued_accessories.drain(..) {
				if let Err(e) = accessories::add_accessory(&mut self.world, definitions, character, &id, duration) {
					summary.errors.push((character, e));
				}
			}
		}
		summary.unknown_reports = apply_reports(&mut self.world, input.body_reports);
		let dt = f64::from(input.dt);
		if let Some(definitions) = self.definitions.as_ref() {
			summary.errors.extend(life::update(&mut self.world, definitions, dt, &mut self.events));
			let (errors, due) = accessories::update_all_due(&mut self.world, definitions, dt);
			summary.errors.extend(errors);
			// Periodic damage (burning…), then hazard zones re-applying their statuses.
			summary.errors.extend(combat::damage::apply_due(&mut self.world, definitions, &due, &mut self.events));
			summary.errors.extend(combat::zones::update(&mut self.world, definitions, dt));
			// Summons' lifetimes and obstacles.
			summary.errors.extend(combat::summons::update(&mut self.world, dt, &mut self.events));
			let mut out = ActivationOut {
				summary: &mut summary,
				queries: &mut queries,
				pending: &mut pending,
				events: &mut self.events,
			};
			apply_activations(&mut self.world, definitions, input.player_inputs, &mut out);
		}
		self.time += dt;
		let (ai_intents, actions) = self.update_ai(input.dt);
		if let Some(definitions) = self.definitions.as_ref() {
			let mut out = ActivationOut {
				summary: &mut summary,
				queries: &mut queries,
				pending: &mut pending,
				events: &mut self.events,
			};
			apply_ai_actions(&mut self.world, definitions, &actions, &mut out);
		}
		if let Some(definitions) = self.definitions.as_ref() {
			summary.errors.extend(combat::missiles::advance(
				&mut self.world,
				definitions,
				input.dt,
				&mut queries,
				&mut pending,
				&mut self.events,
			));
		}
		build_commands(
			&self.world,
			self.definitions.as_ref(),
			input.player_inputs,
			&ai_intents,
			input.dt,
			&mut self.commands,
		);
		self.queries = queries;
		self.pending = pending;
		self.tick = self.tick.saturating_add(1);
		summary
	}

	/// Results for the queries of the previous step (`queries`), applied at the start of
	/// the next step. Replaces any results not yet applied.
	pub fn apply_service_reply(&mut self, results: &[PhysicsResult]) {
		self.results.clear();
		self.results.extend_from_slice(results);
	}

	/// Deal sourceless, untyped `amount` damage (no resistance applies) to `character` at
	/// the start of the next step (debug and automation; events appear with that step).
	pub fn queue_damage(&mut self, character: CharacterId, amount: f64) {
		self.queued_damage.push((character, amount));
	}

	/// Give `character` an accessory of definition `definition_id` (for `duration` seconds,
	/// or until removed) at the start of the next step, as an `add_accessory` effect would
	/// (debug and automation, e.g. a status such as `hidden`). The definition must exist.
	pub fn debug_add_accessory(
		&mut self,
		character: CharacterId,
		definition_id: &str,
		duration: Option<f64>,
	) -> Result<(), SimError> {
		let definitions = self.definitions.as_ref().ok_or(SimError::UnknownAccessoryDefinition)?;
		mythic_definitions::accessories::accessory_index(&definitions.accessories, definition_id)
			.ok_or(SimError::UnknownAccessoryDefinition)?;
		self.world.character(character).ok_or(SimError::UnknownCharacter)?;
		self.queued_accessories.push((character, definition_id.to_string(), duration));
		Ok(())
	}

	/// Physics queries from the last step, for the host's physics services.
	pub fn queries(&self) -> &[PhysicsQuery] {
		&self.queries
	}

	/// Events from the last step.
	pub fn events(&self) -> &[SimEvent] {
		&self.events
	}

	/// Missiles in flight.
	pub fn missiles(&self) -> &[mythic_world::Missile] {
		&self.world.missiles
	}

	/// HUD state for `player`'s character. `None` for an unknown player or before
	/// definitions load; a player without a character gets the default view.
	/// Hazard zones in the world (see `mythic_combat::zones`).
	pub fn zones(&self) -> &[mythic_world::Zone] {
		&self.world.zones
	}

	/// Timed obstacles in the world (see `mythic_combat::summons`), for the host's colliders.
	pub fn obstacles(&self) -> &[mythic_world::Obstacle] {
		&self.world.obstacles
	}

	/// Is `character` hidden from enemies (a held `hidden` status)? False before definitions
	/// load or for an unknown character.
	pub fn is_hidden(&self, character: CharacterId) -> bool {
		match (self.definitions.as_ref(), self.world.character(character)) {
			(Some(definitions), Some(record)) => accessories::is_hidden(record, definitions),
			_ => false,
		}
	}

	pub fn player_view(&self, player: mythic_ids::PlayerId) -> Option<PlayerView> {
		let definitions = self.definitions.as_ref()?;
		let player = self.world.player(player)?;
		let Some(character) = player.character.and_then(|c| self.world.character(c)) else {
			return Some(PlayerView::default());
		};
		let stats = &definitions.stats;
		let value = |key: &str| {
			stat_id(stats, key)
				.and_then(|id| resource_value(&character.stats, stats, id).ok())
				.unwrap_or(0.0)
		};
		let max = |key: &str| {
			stat_id(stats, key)
				.and_then(|id| resource_max(&character.stats, stats, id).ok().flatten())
				.unwrap_or(0.0)
		};
		let mut categories = [CategoryView::default(); MAX_ACTION_CATEGORIES];
		let category_count = definitions.action_categories.len().min(MAX_ACTION_CATEGORIES);
		for (index, view) in categories.iter_mut().enumerate().take(category_count) {
			let category = ActionCategoryId(index as u8);
			let Some(active) = accessories::active_in_category(character, definitions, category) else {
				continue;
			};
			let held = &character.accessories[active];
			let effects = &definitions.accessories[held.definition].effects;
			let cooldown = effects
				.iter()
				.zip(&held.cooldowns)
				.filter(|(e, _)| e.cooldown > 0.0)
				.map(|(e, remaining)| (remaining / e.cooldown) as f32)
				.fold(0.0, f32::max);
			*view = CategoryView {
				definition: Some(held.definition),
				cooldown,
			};
		}
		Some(PlayerView {
			character: Some(character.id),
			health: value("health"),
			health_max: max("health"),
			stamina: value("stamina"),
			stamina_max: max("stamina"),
			alive: character.life.is_alive(),
			respawn_in: match character.life {
				Life::Dead {
					respawn_in: Some(t),
				} => t.max(0.0),
				_ => 0.0,
			},
			categories,
			category_count,
			wielded: accessories::wielded(character, definitions).map(|i| character.accessories[i].definition),
			hidden: accessories::is_hidden(character, definitions),
		})
	}

	/// AI for this step; returns each AI-driven body's steering intent.
	/// 1. Sync crowd agents to the reported bodies.
	/// 2. Think for the minds `schedule` says are due (perceive → decide → actuate) and
	///    hand their requests to the crowd.
	/// 3. Advance the crowd (paths, avoidance).
	/// 4. Steer every AI body from its agent's velocity.
	fn update_ai(&mut self, dt: f32) -> AiStepOutput {
		let Sim {
			world,
			definitions,
			navigation,
			rng,
			tick,
			time,
			..
		} = self;
		let (Some(nav), Some(defs)) = (navigation.as_mut(), definitions.as_ref()) else {
			return (Vec::new(), Vec::new());
		};
		navigation::reconcile(nav, world, |body| body_params_by_id(world, Some(defs), body).walk_speed);

		let others = observed_bodies(world, defs);
		for controller in &mut world.controllers {
			if let (ControllerKind::Ai(intellect), Some(_)) = (&mut controller.kind, controller.body) {
				if intellect.next_think_tick.is_none() {
					intellect.next_think_tick = Some(first_think_tick(*tick, controller.id, THINK_INTERVAL_TICKS));
				}
			}
		}
		// Corpses do not think.
		let living = |body: Option<BodyId>| body.and_then(|b| world.body(b)).is_some_and(|b| !b.is_corpse());
		let scheduled: Vec<(ControllerId, u64)> = world
			.controllers
			.iter()
			.filter(|c| living(c.body))
			.filter_map(|c| match &c.kind {
				ControllerKind::Ai(intellect) => intellect.next_think_tick.map(|next| (c.id, next)),
				ControllerKind::Player(_) => None,
			})
			.collect();
		let mut actions = Vec::new();
		for id in due_thinkers(*tick, &scheduled, MAX_THINKS_PER_STEP) {
			let Some((body, me)) = observer_for(world, defs, id) else { continue };
			let weapons = attack_options(world, defs, me.character);
			let abilities = ability_options(world, defs, me.character);
			let movement = navigation::movement(nav, body);
			let Some(controller) = world.controllers.iter_mut().find(|c| c.id == id) else { continue };
			let ControllerKind::Ai(intellect) = &mut controller.kind else { continue };
			let elapsed = intellect.last_think_time.map_or(0.0, |last| (*time - last) as f32);
			let ctx = ThinkContext {
				me,
				others: &others,
				factions: &defs.factions,
				attacks: &weapons,
				abilities: &abilities,
				nav: Some(&nav.mesh),
				movement,
				now: *time,
				elapsed,
			};
			let request = ai::think(intellect, &ctx, rng);
			intellect.next_think_tick = Some(*tick + THINK_INTERVAL_TICKS);
			intellect.last_think_time = Some(*time);
			if let Some(action) = intellect.actuation.action.take() {
				actions.push((me.character, action));
			}
			if let Some(request) = request {
				navigation::apply(nav, body, request);
			}
		}

		nav.mesh.update(dt);

		let mut intents = Vec::new();
		for controller in &world.controllers {
			let (ControllerKind::Ai(intellect), Some(body_id)) = (&controller.kind, controller.body) else {
				continue;
			};
			let (Some(body), Some(velocity)) = (world.body(body_id), navigation::velocity(nav, body_id)) else {
				continue;
			};
			let walk_speed = body_params(world, Some(defs), body).walk_speed;
			let turn_rate = profile_of(world, defs, body.character).turn_rate;
			let intent = steer(&body.pose, velocity, intellect.actuation.face_target, walk_speed, turn_rate, dt);
			intents.push((body_id, intent));
		}
		(intents, actions)
	}

	pub fn snapshot(&self) -> Snapshot {
		Snapshot {
			tick: self.tick,
			entities: self
				.world
				.bodies
				.iter()
				.map(|b| SnapshotEntity {
					entity_id: b.id.0,
					pos_x: b.pose.x,
					pos_y: b.pose.y,
					pos_z: b.pose.z,
					yaw: b.pose.yaw,
				})
				.collect(),
		}
	}
}

/// Returns how many reports named an unknown body.
fn apply_reports(world: &mut World, reports: &[BodyReport]) -> u32 {
	let mut unknown = 0;
	for report in reports {
		match world.bodies.iter_mut().find(|b| b.id == report.body) {
			Some(body) => {
				body.pose = report.pose;
				body.velocity = report.velocity;
				body.on_floor = report.on_floor;
				body.gravity = report.gravity;
			}
			None => unknown += 1,
		}
	}
	unknown
}

/// The character a player's actions apply to: the one embodied by the body its controller
/// possesses, else its assigned character (which then has no body to act with).
fn acting_character(world: &World, player: mythic_ids::PlayerId) -> Option<(CharacterId, bool)> {
	let player = world.player(player)?;
	let body = world.controller(player.controller).and_then(|c| c.body);
	match body.and_then(|b| world.body(b)) {
		Some(body) => Some((body.character, true)),
		None => player.character.map(|c| (c, false)),
	}
}

/// Where activations write their outcomes.
struct ActivationOut<'a> {
	summary: &'a mut StepSummary,
	queries: &'a mut Vec<PhysicsQuery>,
	pending: &'a mut Vec<(u32, Purpose)>,
	events: &'a mut Vec<SimEvent>,
}

/// Players' category buttons: each pressed or held category, in order, primary then
/// secondary, uses its active accessory.
fn apply_activations(world: &mut World, definitions: &Definitions, inputs: &[PlayerInput], out: &mut ActivationOut) {
	for input in inputs {
		for index in 0..definitions.action_categories.len().min(MAX_ACTION_CATEGORIES) {
			let category = ActionCategoryId(index as u8);
			for (mask, action) in [(input.use_primary, Action::Primary), (input.use_secondary, Action::Secondary)] {
				if !mask.contains(category) {
					continue;
				}
				let Some((character, has_body)) = acting_character(world, input.player) else {
					continue;
				};
				activate(world, definitions, character, Use::Category(category), action, has_body, None, out);
			}
		}
	}
}

/// AI attacks: use the chosen weapon (any held accessory, whatever its category) aimed at
/// the target's torso.
fn apply_ai_actions(
	world: &mut World,
	definitions: &Definitions,
	actions: &[(CharacterId, ActionRequest)],
	out: &mut ActivationOut,
) {
	for &(character, request) in actions {
		let target = world
			.character(request.target)
			.and_then(|t| t.body)
			.and_then(|b| world.body(b))
			.map(|b| Vector3::new(b.pose.x, b.pose.y, b.pose.z + combat::TORSO_HEIGHT));
		let Some(target) = target else { continue };
		let Some(record) = world.character(character) else { continue };
		let has_body = record.body.is_some();
		let using = Use::Held(request.accessory);
		activate(world, definitions, character, using, Action::Primary, has_body, Some((target, request.target)), out);
	}
}

/// What an activation uses.
#[derive(Clone, Copy)]
enum Use {
	/// A player's category button: the category's active accessory.
	Category(ActionCategoryId),
	/// A specific held accessory (AI).
	Held(AccessoryId),
}

/// Use an accessory's effect for `action`; a used attack is dispatched along the body's
/// look, or at `target` (point and character) when given (AI). Recipient effects go to
/// their recipients: a raycast to the chosen target (when given) or along the aim, an area
/// to everyone in range.
#[allow(clippy::too_many_arguments)]
fn activate(
	world: &mut World,
	definitions: &Definitions,
	character: CharacterId,
	using: Use,
	action: Action,
	has_body: bool,
	target: Option<(Vector3, CharacterId)>,
	out: &mut ActivationOut,
) {
	let used = match using {
		Use::Category(category) => {
			accessories::use_category_ability_result(world, definitions, character, category, action, has_body)
		}
		Use::Held(accessory) => {
			accessories::use_held_accessory_result(world, definitions, character, accessory, action, has_body)
		}
	};
	let result = match used {
		Ok(result) => result,
		Err(e) => {
			out.summary.errors.push((character, e));
			return;
		}
	};
	out.summary.uses.push((character, action, result.outcome));
	let UseOutcome::Used { accessory, effect } = result.outcome else { return };
	// The kind as it applied at use (skill-scaled, amplified, before any status it ended);
	// a missile keeps these numbers in flight.
	let Some((definition, kind)) = result.used else { return };
	let Some(record) = world.character(character) else { return };
	let activation = match kind {
		EffectKind::Melee { .. } => ActivationKind::Melee,
		EffectKind::Missile { .. } => ActivationKind::Missile,
		_ => ActivationKind::Other,
	};
	out.events.push(SimEvent::Activated {
		character,
		accessory,
		definition,
		kind: activation,
	});
	let recipient = definitions.accessories[definition].effects[effect].recipient;
	let used = combat::effects::UsedEffect {
		source: character,
		accessory: definition,
		effect,
		kind,
	};
	let body = record.body.and_then(|b| world.body(b));
	let Some(body) = body else { return };
	let aim = match target {
		Some((point, _)) => combat::aim_at(&body.pose, point),
		None => Some(combat::look_aim(&body.pose)),
	};
	let feet = Vector3::new(body.pose.x, body.pose.y, body.pose.z);
	let pose = body.pose;
	let body = body.id;
	if matches!(kind, EffectKind::Summon { .. } | EffectKind::Obstacle { .. }) {
		let order = combat::summons::SummonOrder {
			owner: character,
			accessory: definition,
			effect,
			kind,
		};
		combat::summons::dispatch(world, order, Some(body), &pose, out.queries, out.pending);
		return;
	}
	if let EffectKind::Zone { place, .. } = kind {
		let order = combat::zones::ZoneOrder {
			owner: character,
			accessory: definition,
			effect,
		};
		let placed = match place {
			ZonePlace::Holder => combat::zones::place(world, definitions, order, feet).map(|_| ()),
			// The AI's chosen target's feet; without one, nothing is placed (cost spent).
			ZonePlace::Target => match target
				.and_then(|(_, chosen)| world.character(chosen))
				.and_then(|c| c.body)
				.and_then(|b| world.body(b))
			{
				Some(target_body) => {
					let at = Vector3::new(target_body.pose.x, target_body.pose.y, target_body.pose.z);
					combat::zones::place(world, definitions, order, at).map(|_| ())
				}
				None => Ok(()),
			},
			ZonePlace::Aim { range } => {
				let Some(aim) = aim else { return };
				combat::zones::dispatch_aimed(world, order, Some(body), range, aim, out.queries, out.pending);
				Ok(())
			}
		};
		if let Err(e) = placed {
			out.summary.errors.push((character, e));
		}
		return;
	}
	let applied = match recipient {
		Recipient::Holder => {
			let Some(aim) = aim else { return };
			attacks::dispatch(world, character, Some(body), Some(definition), kind, aim, out.queries, out.pending);
			Ok(())
		}
		Recipient::Area { range } => {
			combat::effects::apply_area(world, definitions, used, range, out.events).map(|_| ())
		}
		Recipient::Raycast { range } => match target {
			// A chosen target (AI) is used directly when in range (Kotlin's raycast heal).
			Some((_, chosen)) => {
				combat::effects::apply_to_target(world, definitions, used, chosen, range, out.events).map(|_| ())
			}
			None => {
				let Some(aim) = aim else { return };
				combat::effects::dispatch_raycast(world, used, Some(body), range, aim, out.queries, out.pending);
				Ok(())
			}
		},
	};
	if let Err(e) = applied {
		out.summary.errors.push((character, e));
	}
}

/// `describe` applied to the primary effect (the one a use triggers) of each accessory
/// `character` holds, with whether it is ready (off cooldown and affordable).
fn primary_options<T>(
	world: &World,
	definitions: &Definitions,
	character: CharacterId,
	describe: impl Fn(&EffectDefinition) -> Option<T>,
) -> Vec<(AccessoryId, bool, T)> {
	let Some(record) = world.character(character) else { return Vec::new() };
	record
		.accessories
		.iter()
		.filter_map(|held| {
			let effects = &definitions.accessories[held.definition].effects;
			let index = effects.iter().position(|e| e.trigger == Trigger::Primary)?;
			let effect = &effects[index];
			let described = describe(effect)?;
			let ready = held.cooldowns[index] <= 0.0
				&& can_pay(&record.stats, &definitions.stats, &effect.cost).unwrap_or(false);
			Some((held.id, ready, described))
		})
		.collect()
}

/// The weapons (activatable accessories whose primary effect attacks) `character` holds.
fn attack_options(world: &World, definitions: &Definitions, character: CharacterId) -> Vec<AttackOption> {
	primary_options(world, definitions, character, |e| e.kind.attack_range())
		.into_iter()
		.map(|(accessory, ready, range)| AttackOption { accessory, range, ready })
		.collect()
}

/// The non-attack accessories `character` holds that the AI knows how to use, by what
/// their primary effect does. See docs/features/ai.md (Abilities).
fn ability_options(world: &World, definitions: &Definitions, character: CharacterId) -> Vec<AbilityOption> {
	primary_options(world, definitions, character, |e| ability_of(e, definitions))
		.into_iter()
		.map(|(accessory, ready, ability)| AbilityOption { accessory, ready, ability })
		.collect()
}

/// What an effect does, as far as the AI is concerned:
/// - a heal: `modify_resource` raising health; its recipient gives its reach, and its
///   `relationship` conditions whether it reaches the user and its allies;
/// - conceal: `add_accessory` to the holder of a status with a passive `hidden` effect;
/// - a summon; a zone, with where it lands.
fn ability_of(effect: &EffectDefinition, definitions: &Definitions) -> Option<Ability> {
	match effect.kind {
		EffectKind::ModifyResource { resource, amount } if resource == definitions.core.health && amount > 0.0 => {
			let allows = |relation| {
				effect.conditions.iter().all(|c| match c {
					EffectCondition::Relationship { is } => is.contains(relation),
					EffectCondition::Tags { .. } => true,
				})
			};
			let (reach, own, allies) = match effect.recipient {
				Recipient::Holder => (HealReach::Holder, true, false),
				Recipient::Raycast { range } => (HealReach::Target { range }, allows(Relation::Itself), allows(Relation::Ally)),
				Recipient::Area { range } => (HealReach::Area { range }, allows(Relation::Itself), allows(Relation::Ally)),
			};
			(own || allies).then_some(Ability::Heal { reach, own, allies })
		}
		EffectKind::AddAccessory { accessory, .. } if effect.recipient == Recipient::Holder => {
			let hides = definitions.accessories[accessory]
				.effects
				.iter()
				.any(|e| e.trigger == Trigger::Passive && e.kind == EffectKind::Hidden);
			hides.then_some(Ability::Conceal)
		}
		EffectKind::Summon { .. } => Some(Ability::Summon),
		EffectKind::Zone { place, radius, .. } => Some(Ability::Zone(match place {
			ZonePlace::Target => ZoneReach::AtTarget,
			ZonePlace::Holder => ZoneReach::AtSelf { radius },
			ZonePlace::Aim { range } => ZoneReach::Aimed { range },
		})),
		_ => None,
	}
}

/// `character`'s health as a fraction of its maximum (1 without a maximum).
fn health_fraction(character: &mythic_world::Character, definitions: &Definitions) -> f32 {
	let health = definitions.core.health;
	let value = resource_value(&character.stats, &definitions.stats, health).unwrap_or(0.0);
	match resource_max(&character.stats, &definitions.stats, health) {
		Ok(Some(max)) if max > 0.0 => (value / max).clamp(0.0, 1.0) as f32,
		_ => 1.0,
	}
}

/// Every embodied living character, for perception (corpses are not seen).
fn observed_bodies(world: &World, definitions: &Definitions) -> Vec<Observed> {
	world
		.bodies
		.iter()
		.filter(|body| !body.is_corpse())
		.filter_map(|body| {
			let character = world.character(body.character)?;
			Some(Observed {
				character: character.id,
				position: Vector3::new(body.pose.x, body.pose.y, body.pose.z),
				faction: character.faction,
				hidden: accessories::is_hidden(character, definitions),
				health: health_fraction(character, definitions),
				master: character.master,
			})
		})
		.collect()
}

fn profile_of(world: &World, defs: &Definitions, character: CharacterId) -> mythic_ai::AiProfile {
	world
		.character(character)
		.and_then(|c| character_definition(defs, &c.definition))
		.map(|d| d.ai)
		.unwrap_or_default()
}

/// Where a summon or obstacle placed at `point` (feet height) stands: the nearest navmesh
/// point close below or above it, or `point` itself off the navmesh or without one.
fn ground_point(navigation: Option<&Navigation>, point: Vector3) -> Vector3 {
	navigation
		.and_then(|nav| nav.mesh.nearest_point(point.to_array(), GROUND_SNAP_EXTENTS))
		.map_or(point, Vector3::from_array)
}

/// How far `ground_point` searches the navmesh, m (x, y, z half extents): little sideways,
/// a step or slope up or down.
const GROUND_SNAP_EXTENTS: [f32; 3] = [0.5, 0.5, 2.0];

/// Where `character`'s master stands, if it has one that is alive and embodied.
fn master_position(world: &World, character: &mythic_world::Character) -> Option<Vector3> {
	let master = world.character(character.master?).filter(|m| m.life.is_alive())?;
	let body = world.body(master.body?)?;
	Some(Vector3::new(body.pose.x, body.pose.y, body.pose.z))
}

/// The body and `Observer` for AI controller `id`, if it possesses a body.
fn observer_for(world: &World, defs: &Definitions, id: ControllerId) -> Option<(BodyId, Observer)> {
	let body = world.body(world.controller(id)?.body?)?;
	let character = world.character(body.character)?;
	Some((
		body.id,
		Observer {
			character: character.id,
			position: Vector3::new(body.pose.x, body.pose.y, body.pose.z),
			faction: character.faction,
			profile: profile_of(world, defs, character.id),
			master: master_position(world, character),
			master_character: character.master,
			health: health_fraction(character, defs),
			hidden: accessories::is_hidden(character, defs),
		},
	))
}

/// One command per body. Bodies without a controller, and corpses, get an idle
/// intent, so gravity and stopping still apply.
fn build_commands(
	world: &World,
	definitions: Option<&Definitions>,
	inputs: &[PlayerInput],
	ai_intents: &[(BodyId, MoveIntent)],
	dt: f32,
	out: &mut Vec<BodyCommand>,
) {
	out.clear();
	for body in &world.bodies {
		let params = body_params(world, definitions, body);
		let params = &params;
		let ai_intent = ai_intents.iter().find(|(b, _)| *b == body.id).map(|(_, i)| *i);
		let intent = world
			.controllers
			.iter()
			.find(|c| c.body == Some(body.id))
			.filter(|_| !body.is_corpse())
			.map(|c| intent::resolve(&c.kind, inputs, ai_intent))
			.unwrap_or_default();
		out.push(command_for(params, &intent, body, dt));
	}
}

/// Locomotion params from the body's character stats. Every body has a character
/// built from loaded definitions; the template defaults are only a fallback.
fn body_params_by_id(world: &World, definitions: Option<&Definitions>, body: BodyId) -> LocomotionParams {
	world.body(body).map_or_else(LocomotionParams::default, |b| body_params(world, definitions, b))
}

fn body_params(world: &World, definitions: Option<&Definitions>, body: &Body) -> LocomotionParams {
	match (definitions, world.character(body.character)) {
		(Some(defs), Some(character)) => LocomotionParams::from_stats(&defs.core, &character.stats),
		_ => LocomotionParams::default(),
	}
}

fn command_for(
	params: &LocomotionParams,
	intent: &MoveIntent,
	body: &mythic_world::Body,
	dt: f32,
) -> BodyCommand {
	BodyCommand {
		body: body.id,
		velocity: next_velocity(params, intent, body, dt),
		look_yaw_delta: intent.look_yaw_delta,
		look_pitch_delta: intent.look_pitch_delta,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use mythic_definitions::action_categories::CategoryMask;
	use mythic_definitions::shipped_documents;

	const MELEE: ActionCategoryId = ActionCategoryId(0);
	const MOBILITY: ActionCategoryId = ActionCategoryId(2);
	use mythic_ids::PlayerId;
	use mythic_characters::lifecycle::{create_ai_controller, create_character, create_player, spawn_body};
	use mythic_math::Vector2;
	use mythic_characters::possession::possess;

	const DT: f32 = 0.5;

	struct Fixture {
		sim: Sim,
		player: PlayerId,
		player_controller: mythic_ids::ControllerId,
		ai: mythic_ids::ControllerId,
		player_body: BodyId,
		ai_body: BodyId,
	}

	#[test]
	fn held_accessories_classify_into_ability_options() {
		let accessories = r#""accessories": [
			{ "id": "salve", "effects": [ { "trigger": "primary", "kind": "modify_resource", "resource": "health", "amount": 5 } ] },
			{ "id": "mend", "effects": [ { "trigger": "primary", "kind": "modify_resource", "resource": "health", "amount": 5,
				"recipient": "raycast", "range": 5, "conditions": [ { "kind": "relationship", "is": ["ally"] } ] } ] },
			{ "id": "aura", "effects": [ { "trigger": "primary", "kind": "modify_resource", "resource": "health", "amount": 5,
				"recipient": "area", "range": 3 } ] },
			{ "id": "drain", "effects": [ { "trigger": "primary", "kind": "modify_resource", "resource": "health", "amount": -5,
				"recipient": "raycast", "range": 5 } ] },
			{ "id": "invisible", "effects": [ { "trigger": "passive", "kind": "hidden" } ] },
			{ "id": "vanish", "effects": [ { "trigger": "primary", "kind": "add_accessory", "accessory": "invisible", "duration": 5 } ] },
			{ "id": "hasten", "effects": [ { "trigger": "primary", "kind": "add_accessory", "accessory": "haste", "duration": 5 } ] },
			{ "id": "call", "effects": [ { "trigger": "primary", "kind": "summon", "character": "wanderer", "duration": 5,
				"range": 2, "cooldown": 3 } ] },
			{ "id": "ring", "effects": [ { "trigger": "primary", "kind": "zone", "radius": 3, "duration": 1,
				"status": "haste", "refresh": 1 } ] },
			{ "id": "lob", "effects": [ { "trigger": "primary", "kind": "zone", "radius": 1, "duration": 1,
				"status": "haste", "refresh": 1, "place": "aim", "range": 8 } ] },
			{ "id": "fire_ring", "effects": [ { "trigger": "primary", "kind": "zone", "radius": 2, "duration": 1,
				"status": "haste", "refresh": 1, "place": "target" } ] },"#;
		let held = r#""salve", "mend", "aura", "drain", "vanish", "hasten", "call", "ring", "lob", "fire_ring", "claws""#;
		let fixture = shipped_documents();
		let owned: Vec<(&str, String)> = fixture
			.iter()
			.map(|d| {
				let text = std::str::from_utf8(d.bytes).unwrap();
				let text = match d.name {
					"accessories" => text.replacen(r#""accessories": ["#, accessories, 1),
					"characters" => text.replacen(
						r#""characters": ["#,
						&format!(r#""characters": [ {{ "id": "mage", "accessories": [{held}] }},"#),
						1,
					),
					_ => text.to_string(),
				};
				(d.name, text)
			})
			.collect();
		let documents: Vec<DataDocument> = owned.iter().map(|(name, text)| DataDocument { name, bytes: text.as_bytes() }).collect();
		let mut sim = Sim::new();
		sim.load_definitions(&documents).unwrap();
		let defs = sim.definitions.clone().unwrap();
		let mage = create_character(&mut sim.world, &defs, "mage").unwrap();
		let call_index = 6;
		sim.world.character_mut(mage).unwrap().accessories[call_index].cooldowns[0] = 1.0;
		let abilities: Vec<(bool, Ability)> =
			ability_options(&sim.world, &defs, mage).into_iter().map(|o| (o.ready, o.ability)).collect();
		assert_eq!(
			abilities,
			vec![
				(true, Ability::Heal { reach: HealReach::Holder, own: true, allies: false }),
				(true, Ability::Heal { reach: HealReach::Target { range: 5.0 }, own: false, allies: true }),
				(true, Ability::Heal { reach: HealReach::Area { range: 3.0 }, own: true, allies: true }),
				(true, Ability::Conceal),
				(false, Ability::Summon),
				(true, Ability::Zone(ZoneReach::AtSelf { radius: 3.0 })),
				(true, Ability::Zone(ZoneReach::Aimed { range: 8.0 })),
				(true, Ability::Zone(ZoneReach::AtTarget)),
			],
			"drain (harm) and hasten (a buff) are not abilities the AI knows"
		);
		assert_eq!(attack_options(&sim.world, &defs, mage).len(), 1, "claws stay a weapon");
	}

	fn loaded_sim() -> Sim {
		let mut sim = Sim::new();
		sim.load_definitions(&shipped_documents()).unwrap();
		sim
	}

	fn fixture() -> Fixture {
		let mut sim = loaded_sim();
		let defs = sim.definitions.clone().unwrap();
		let w = &mut sim.world;
		let (player, player_controller) = create_player(w);
		let c1 = create_character(w, &defs, "player").unwrap();
		mythic_characters::lifecycle::assign_character(w, player, c1).unwrap();
		let player_body = spawn_body(w, c1, Pose::default()).unwrap();
		possess(w, player_controller, player_body).unwrap();
		let ai = create_ai_controller(w);
		let c2 = create_character(w, &defs, "player").unwrap();
		let ai_body = spawn_body(w, c2, Pose::default()).unwrap();
		possess(w, ai, ai_body).unwrap();
		Fixture {
			sim,
			player,
			player_controller,
			ai,
			player_body,
			ai_body,
		}
	}

	fn grounded(body: BodyId) -> BodyReport {
		BodyReport {
			body,
			pose: Pose::default(),
			velocity: Vector3::ZERO,
			on_floor: true,
			gravity: Vector3::new(0.0, 0.0, -9.8),
		}
	}

	fn forward(player: PlayerId) -> PlayerInput {
		PlayerInput {
			player,
			move_local: Vector2::new(0.0, 1.0),
			jump: false,
			use_primary: CategoryMask::NONE,
			use_secondary: CategoryMask::NONE,
		}
	}

	#[test]
	fn step_emits_one_command_per_body_in_order() {
		let mut f = fixture();
		let inputs = [forward(f.player)];
		let reports = [grounded(f.player_body), grounded(f.ai_body)];
		let summary = f.sim.step(&StepInput {
			dt: DT,
			player_inputs: &inputs,
			body_reports: &reports,
		});
		assert_eq!(summary, StepSummary::default());
		assert_eq!(f.sim.tick(), 1);
		let cmds = f.sim.commands();
		assert_eq!(cmds.len(), 2);
		assert_eq!(cmds[0].body, f.player_body);
		assert_eq!(cmds[0].velocity, Vector3::new(0.0, 5.0, 0.0));
		assert_eq!(cmds[0].look_yaw_delta, 0.0);
		// No navmesh: the AI idles.
		assert_eq!(cmds[1].body, f.ai_body);
		assert_eq!(cmds[1].velocity, Vector3::ZERO);
		assert_eq!(cmds[1].look_yaw_delta, 0.0);
	}

	#[test]
	fn reports_update_body_records() {
		let mut f = fixture();
		let mut report = grounded(f.player_body);
		report.pose = Pose {
			x: 3.0,
			y: -1.0,
			z: 1.5,
			yaw: 1.0,
			pitch: 0.25,
		};
		report.on_floor = false;
		f.sim.step(&StepInput {
			dt: DT,
			player_inputs: &[],
			body_reports: &[report],
		});
		let body = f.sim.world.body(f.player_body).unwrap();
		assert_eq!(body.pose, report.pose);
		assert!(!body.on_floor);
		let snap = f.sim.snapshot();
		assert_eq!(snap.entities[0].entity_id, f.player_body.0);
		assert_eq!(snap.entities[0].pos_x, 3.0);
		assert_eq!(snap.entities[0].yaw, 1.0);
	}

	#[test]
	fn unknown_reports_are_counted_not_fatal() {
		let mut f = fixture();
		let summary = f.sim.step(&StepInput {
			dt: DT,
			player_inputs: &[],
			body_reports: &[grounded(BodyId(99)), grounded(f.ai_body)],
		});
		assert_eq!(summary.unknown_reports, 1);
		assert_eq!(f.sim.commands().len(), 2);
	}

	#[test]
	fn swapping_controller_changes_who_drives_the_body() {
		let mut f = fixture();
		// Hand the player's body to the AI: the player's input no longer moves it
		// (and without a navmesh the AI idles).
		possess(&mut f.sim.world, f.ai, f.player_body).unwrap();
		let inputs = [PlayerInput {
			player: f.player,
			move_local: Vector2::new(1.0, 0.0),
			jump: false,
			use_primary: CategoryMask::NONE,
			use_secondary: CategoryMask::NONE,
		}];
		f.sim.step(&StepInput {
			dt: DT,
			player_inputs: &inputs,
			body_reports: &[grounded(f.player_body), grounded(f.ai_body)],
		});
		let cmds = f.sim.commands();
		assert_eq!(cmds[0].velocity, Vector3::ZERO);
		assert_eq!(cmds[0].look_yaw_delta, 0.0);
		// The AI's former body is now uncontrolled: idle intent.
		assert_eq!(cmds[1].velocity, Vector3::ZERO);
		assert_eq!(cmds[1].look_yaw_delta, 0.0);

		possess(&mut f.sim.world, f.player_controller, f.player_body).unwrap();
		f.sim.step(&StepInput {
			dt: DT,
			player_inputs: &inputs,
			body_reports: &[grounded(f.player_body)],
		});
		assert_eq!(f.sim.commands()[0].velocity, Vector3::new(5.0, 0.0, 0.0));
	}

	#[test]
	fn uncontrolled_body_still_falls() {
		let mut sim = loaded_sim();
		let defs = sim.definitions.clone().unwrap();
		let character = create_character(&mut sim.world, &defs, "player").unwrap();
		let body = spawn_body(&mut sim.world, character, Pose::default()).unwrap();
		let mut report = grounded(body);
		report.on_floor = false;
		sim.step(&StepInput {
			dt: DT,
			player_inputs: &[],
			body_reports: &[report],
		});
		assert_eq!(sim.commands()[0].velocity, Vector3::new(0.0, 0.0, -9.8 * DT));
	}

	#[test]
	fn primary_use_hastes_the_body_on_the_same_step_and_expires() {
		let mut f = fixture();
		let mut input = forward(f.player);
		input.use_primary = CategoryMask::of(&[MOBILITY]);
		let summary = f.sim.step(&StepInput {
			dt: 0.5,
			player_inputs: &[input],
			body_reports: &[grounded(f.player_body)],
		});
		assert_eq!(summary.errors, vec![]);
		assert_eq!(summary.uses.len(), 1);
		assert!(matches!(summary.uses[0], (_, Action::Primary, UseOutcome::Used { .. })));
		assert_eq!(f.sim.commands()[0].velocity, Vector3::new(0.0, 7.5, 0.0));

		// Holding forward without re-using: haste lasts 3 s from use.
		let walk = forward(f.player);
		for _ in 0..5 {
			f.sim.step(&StepInput {
				dt: 0.5,
				player_inputs: &[walk],
				body_reports: &[grounded(f.player_body)],
			});
			assert_eq!(f.sim.commands()[0].velocity, Vector3::new(0.0, 7.5, 0.0));
		}
		f.sim.step(&StepInput {
			dt: 0.5,
			player_inputs: &[walk],
			body_reports: &[grounded(f.player_body)],
		});
		assert_eq!(f.sim.commands()[0].velocity, Vector3::new(0.0, 5.0, 0.0));
	}

	#[test]
	fn use_without_a_body_reports_no_body() {
		let mut f = fixture();
		// Hand the player's body to the AI; the player's character has no body to act with.
		possess(&mut f.sim.world, f.ai, f.player_body).unwrap();
		let mut input = forward(f.player);
		input.use_primary = CategoryMask::of(&[MELEE]);
		let summary = f.sim.step(&StepInput {
			dt: DT,
			player_inputs: &[input],
			body_reports: &[],
		});
		let (_, _, outcome) = summary.uses[0];
		let UseOutcome::Unmet(unmet) = outcome else { panic!("{outcome:?}") };
		assert!(unmet.contains(mythic_accessories::Unmet::NO_BODY));
	}

	/// 80 m square floor at z = 0 (CCW from above), with a 4 m block at (0, 20).
	fn floor_navigation(sim: &mut Sim) {
		let h = 40.0;
		let mut vertices = vec![
			Vector3::new(-h, -h, 0.0),
			Vector3::new(h, -h, 0.0),
			Vector3::new(h, h, 0.0),
			Vector3::new(-h, h, 0.0),
		];
		let mut triangles = vec![[0, 1, 2], [0, 2, 3]];
		// Block top only, 1 m up: too low to walk under (agents are 1.8 m tall) and too
		// high to climb onto, so the floor beneath it is cut out of the navmesh.
		vertices.extend([
			Vector3::new(-2.0, 18.0, 1.0),
			Vector3::new(2.0, 18.0, 1.0),
			Vector3::new(2.0, 22.0, 1.0),
			Vector3::new(-2.0, 22.0, 1.0),
		]);
		triangles.extend([[4, 5, 6], [4, 6, 7]]);
		let stats = sim.build_navigation(&vertices, &triangles, &NavBuildConfig::default()).expect("navmesh");
		assert!(stats.polygons > 0);
	}

	/// An AI-controlled character of `definition` standing at (x, y).
	fn spawn_ai(sim: &mut Sim, definition: &str, x: f32, y: f32) -> BodyId {
		let defs = sim.definitions.clone().unwrap();
		let w = &mut sim.world;
		let ai = create_ai_controller(w);
		let character = create_character(w, &defs, definition).unwrap();
		let body = spawn_body(w, character, Pose { x, y, ..Pose::default() }).unwrap();
		possess(w, ai, body).unwrap();
		body
	}

	/// A body with no controller at (x, y) (a stand-in for an idle player).
	fn spawn_idle(sim: &mut Sim, definition: &str, x: f32, y: f32) -> BodyId {
		let defs = sim.definitions.clone().unwrap();
		let character = create_character(&mut sim.world, &defs, definition).unwrap();
		spawn_body(&mut sim.world, character, Pose { x, y, ..Pose::default() }).unwrap()
	}

	/// Stand-in for Godot physics: apply each command's velocity and yaw on a flat floor.
	fn simulate(sim: &mut Sim, seconds: f32) {
		let dt = 1.0 / 60.0;
		for _ in 0..(seconds / dt) as u32 {
			let reports: Vec<BodyReport> = sim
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
			sim.step(&StepInput {
				dt,
				player_inputs: &[],
				body_reports: &reports,
			});
			let commands = sim.commands().to_vec();
			for command in commands {
				let body = sim.world.bodies.iter_mut().find(|b| b.id == command.body).unwrap();
				let v = Vector3::new(command.velocity.x, command.velocity.y, 0.0);
				body.velocity = v;
				body.pose.x += v.x * dt;
				body.pose.y += v.y * dt;
				body.pose.yaw += command.look_yaw_delta;
				assert!(
					!(body.pose.x.abs() < 1.6 && (body.pose.y - 20.0).abs() < 1.6),
					"body {:?} walked into the block at {:?}",
					body.id,
					body.pose
				);
			}
		}
	}

	fn position(sim: &Sim, body: BodyId) -> Vector3 {
		let pose = sim.world.body(body).unwrap().pose;
		Vector3::new(pose.x, pose.y, pose.z)
	}

	#[test]
	fn lone_ai_roams_at_its_definition_speed() {
		let mut sim = loaded_sim();
		floor_navigation(&mut sim);
		let body = spawn_ai(&mut sim, "wanderer", 0.0, 0.0);
		simulate(&mut sim, 3.0);
		assert!(position(&sim, body).horizontal_distance(Vector3::ZERO) > 3.0, "{:?}", position(&sim, body));
		// Wanderer walk_speed is 5 × 0.6 (plodding) = 3 m/s.
		let v = sim.world.body(body).unwrap().velocity;
		let speed = (v.x * v.x + v.y * v.y).sqrt();
		assert!(speed == 0.0 || (speed - 3.0).abs() < 1e-3, "speed {speed}");
	}

	fn goal_of(sim: &Sim, body: BodyId) -> mythic_ai::Goal {
		let controller = sim.world.controllers.iter().find(|c| c.body == Some(body)).unwrap();
		let ControllerKind::Ai(intellect) = &controller.kind else { panic!("not AI") };
		intellect.decision.goal
	}

	#[test]
	fn combatant_chases_a_visible_enemy_and_stops_in_range() {
		let mut sim = loaded_sim();
		floor_navigation(&mut sim);
		let chaser = spawn_ai(&mut sim, "wanderer", -10.0, -10.0);
		let target = spawn_idle(&mut sim, "player", 8.0, -10.0);
		simulate(&mut sim, 8.0);
		let gap = position(&sim, chaser).horizontal_distance(position(&sim, target));
		assert!(gap < mythic_ai::actuation::ATTACK_RANGE, "chaser stopped {gap} m away at {:?}", position(&sim, chaser));
		assert!(gap > 0.5, "chaser walked into its target ({gap} m)");
		assert!(matches!(goal_of(&sim, chaser), mythic_ai::Goal::Attack { .. }));
	}

	#[test]
	fn enemy_hidden_behind_an_obstacle_is_not_perceived() {
		let mut sim = loaded_sim();
		floor_navigation(&mut sim);
		let chaser = spawn_ai(&mut sim, "wanderer", 0.0, 13.0);
		spawn_idle(&mut sim, "player", 0.0, 27.0);
		simulate(&mut sim, 0.5);
		assert!(matches!(goal_of(&sim, chaser), mythic_ai::Goal::Roam { .. }), "{:?}", goal_of(&sim, chaser));
	}

	#[test]
	fn non_combatant_flees_an_enemy() {
		let mut sim = loaded_sim();
		floor_navigation(&mut sim);
		let skittish = spawn_ai(&mut sim, "skittish", 0.0, -10.0);
		let enemy = spawn_idle(&mut sim, "player", 0.0, -5.0);
		simulate(&mut sim, 5.0);
		let gap = position(&sim, skittish).horizontal_distance(position(&sim, enemy));
		assert!(gap > 12.0, "skittish is only {gap} m away at {:?}", position(&sim, skittish));
	}

	#[test]
	fn a_summon_roams_near_its_master() {
		let mut sim = loaded_sim();
		floor_navigation(&mut sim);
		let master_body = spawn_idle(&mut sim, "player", -20.0, -20.0);
		let master = sim.world.body(master_body).unwrap().character;
		let pet_body = spawn_ai(&mut sim, "wanderer", -20.0, -17.0);
		let pet = sim.world.body(pet_body).unwrap().character;
		let faction = sim.world.character(master).unwrap().faction;
		let record = sim.world.character_mut(pet).unwrap();
		record.master = Some(master);
		record.faction = faction;
		let anchor = position(&sim, master_body);
		let mut destinations = 0;
		for _ in 0..20 {
			simulate(&mut sim, 0.5);
			if let mythic_ai::Goal::Roam { destination } = goal_of(&sim, pet_body) {
				destinations += 1;
				let distance = destination.horizontal_distance(anchor);
				assert!(distance <= mythic_ai::decision::ANCHOR_MAX_DISTANCE + 0.1, "roams {distance} m from its master");
			}
			assert!(position(&sim, pet_body).horizontal_distance(anchor) < 13.0, "{:?}", position(&sim, pet_body));
		}
		assert!(destinations > 0, "never roamed");
	}

	#[test]
	fn placements_snap_to_the_navmesh_floor() {
		let mut sim = loaded_sim();
		assert_eq!(ground_point(sim.navigation(), Vector3::new(3.0, 4.0, 0.7)), Vector3::new(3.0, 4.0, 0.7));
		floor_navigation(&mut sim);
		let ground = ground_point(sim.navigation(), Vector3::new(3.0, 4.0, 0.7));
		assert!(ground.z.abs() < 0.3 && (ground.x - 3.0).abs() < 0.01 && (ground.y - 4.0).abs() < 0.01, "{ground:?}");
		// Far above anything walkable: the point itself.
		let air = Vector3::new(3.0, 4.0, 30.0);
		assert_eq!(ground_point(sim.navigation(), air), air);
	}

	#[test]
	fn every_mind_thinks_within_one_interval() {
		let mut sim = loaded_sim();
		floor_navigation(&mut sim);
		for i in 0..12 {
			spawn_ai(&mut sim, "wanderer", i as f32 * 3.0 - 18.0, -30.0);
		}
		simulate(&mut sim, (THINK_INTERVAL_TICKS + 1) as f32 / 60.0);
		for controller in &sim.world.controllers {
			let ControllerKind::Ai(intellect) = &controller.kind else { continue };
			assert!(intellect.last_think_time.is_some(), "{:?} never thought", controller.id);
		}
	}

	#[test]
	fn failed_navigation_build_is_explicit_and_keeps_none() {
		let mut sim = loaded_sim();
		assert_eq!(
			sim.build_navigation(&[], &[], &NavBuildConfig::default()),
			Err(NavError::EmptyGeometry)
		);
		assert!(sim.navigation().is_none());
	}

	#[test]
	fn definitions_load_once_characters_exist_is_refused() {
		let mut sim = loaded_sim();
		let defs = sim.definitions.clone().unwrap();
		sim.load_definitions(&shipped_documents()).expect("reload before characters is allowed");
		create_character(&mut sim.world, &defs, "player").unwrap();
		assert_eq!(sim.load_definitions(&shipped_documents()), Err(LoadDefinitionsError::InUse));
		let mut fresh = Sim::new();
		let bad = [DataDocument {
			name: "stats",
			bytes: b"{",
		}];
		assert!(matches!(fresh.load_definitions(&bad), Err(LoadDefinitionsError::Invalid(_))));
		assert!(fresh.definitions.is_none());
	}

	#[test]
	fn empty_sim_steps_without_queries() {
		let mut sim = Sim::new();
		sim.apply_service_reply(&[]);
		sim.step(&StepInput {
			dt: DT,
			player_inputs: &[],
			body_reports: &[],
		});
		assert!(sim.commands().is_empty());
		assert!(sim.snapshot().entities.is_empty());
		assert!(sim.queries().is_empty());
		assert!(sim.events().is_empty());
	}
}
