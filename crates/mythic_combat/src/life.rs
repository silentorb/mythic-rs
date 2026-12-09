//! Death, corpses and respawn (Unreal `UCharacterState::die` / `resurrect`, and the
//! player respawn timer).
//!
//! A dying character's body becomes a corpse: no control, no actions, removed after
//! `CORPSE_LIFETIME`. A player's character respawns after `PLAYER_RESPAWN_DELAY` at
//! the player's spawn pose in a new body, with its resources refilled.

use mythic_definitions::Definitions;
use mythic_world::error::SimError;
use mythic_world::events::SimEvent;
use mythic_ids::CharacterId;
use mythic_characters::lifecycle::{despawn_body, remove_character, spawn_body};
use mythic_characters::possession::possess;
use mythic_world::{Life, World};
use mythic_resourceful::{resource_max, set_resource, StatId, StatKind};

/// Seconds a corpse stays in the world.
pub const CORPSE_LIFETIME: f64 = 5.0;
/// Seconds before a player's character respawns.
pub const PLAYER_RESPAWN_DELAY: f64 = 3.0;

/// Mark `character` dead and its body a corpse. Players' characters (with a spawn pose)
/// get a respawn timer; others stay dead. Emits `Died`.
pub fn kill(world: &mut World, character: CharacterId, killer: Option<CharacterId>, events: &mut Vec<SimEvent>) {
	let respawns = world.players.iter().any(|p| p.character == Some(character) && p.spawn.is_some());
	let Some(record) = world.character_mut(character) else { return };
	if !record.life.is_alive() {
		return;
	}
	record.life = Life::Dead {
		respawn_in: respawns.then_some(PLAYER_RESPAWN_DELAY),
	};
	let body = record.body;
	if let Some(body) = body.and_then(|b| world.body_mut(b)) {
		body.corpse = Some(CORPSE_LIFETIME);
	}
	events.push(SimEvent::Died { character, body, killer });
}

/// Count down corpse and respawn timers: remove expired corpses (`BodyRemoved`) and
/// respawn due players' characters (`BodySpawned`). A summon's corpse takes its character
/// and controller with it (docs/features/summons.md).
pub fn update(
	world: &mut World,
	definitions: &Definitions,
	dt: f64,
	events: &mut Vec<SimEvent>,
) -> Vec<(CharacterId, SimError)> {
	let mut errors = Vec::new();
	let mut expired = Vec::new();
	for body in &mut world.bodies {
		if let Some(remaining) = body.corpse.as_mut() {
			*remaining -= dt;
			if *remaining <= 0.0 {
				expired.push(body.id);
			}
		}
	}
	let mut due = Vec::new();
	for character in &mut world.characters {
		if let Life::Dead {
			respawn_in: Some(remaining),
		} = &mut character.life
		{
			*remaining -= dt;
			if *remaining <= 0.0 {
				due.push(character.id);
			}
		}
	}
	// Respawn before removing corpses so a player's controller moves straight to its
	// new body even when both timers end on the same step.
	for character in due {
		if let Err(e) = respawn(world, definitions, character, events) {
			errors.push((character, e));
		}
	}
	for body in expired {
		let summon = world
			.body(body)
			.and_then(|b| world.character(b.character))
			.filter(|c| c.master.is_some())
			.map(|c| c.id);
		match summon {
			Some(character) => {
				if let Ok(bodies) = remove_character(world, character) {
					events.extend(bodies.into_iter().map(|body| SimEvent::BodyRemoved { body }));
				}
			}
			None => {
				if despawn_body(world, body).is_ok() {
					events.push(SimEvent::BodyRemoved { body });
				}
			}
		}
	}
	errors
}

/// Bring a dead player's character back: refill its bounded resources, leave the corpse
/// behind, spawn a new body at the player's spawn and hand it to the player's controller.
pub fn respawn(
	world: &mut World,
	definitions: &Definitions,
	character: CharacterId,
	events: &mut Vec<SimEvent>,
) -> Result<(), SimError> {
	let player = world
		.players
		.iter()
		.find(|p| p.character == Some(character))
		.ok_or(SimError::UnknownPlayer)?;
	let (controller, pose) = (player.controller, player.spawn.unwrap_or_default());
	let record = world.character_mut(character).ok_or(SimError::UnknownCharacter)?;
	resurrect(record, definitions)?;
	// The corpse stays (still linked to the character for presentation) until it expires.
	record.body = None;
	let body = spawn_body(world, character, pose)?;
	possess(world, controller, body)?;
	events.push(SimEvent::BodySpawned { body, character, pose });
	Ok(())
}

/// Alive again with every bounded resource at its max.
fn resurrect(character: &mut mythic_world::Character, definitions: &Definitions) -> Result<(), SimError> {
	for (index, stat) in definitions.stats.definitions.iter().enumerate() {
		if !matches!(stat.kind, StatKind::Resource { .. }) {
			continue;
		}
		let id = StatId(index as u16);
		if let Some(max) = resource_max(&character.stats, &definitions.stats, id)? {
			set_resource(&mut character.stats, &definitions.stats, id, max)?;
		}
	}
	character.life = Life::Alive;
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;
	use mythic_definitions::shipped_definitions;
	use mythic_characters::lifecycle::{assign_character, create_character, create_player, set_player_spawn};
	use mythic_world::Pose;
	use mythic_resourceful::resource_value;

	#[test]
	fn ai_corpse_is_removed_and_stays_dead() {
		let defs = shipped_definitions();
		let mut world = World::default();
		let monster = create_character(&mut world, &defs, "wanderer").unwrap();
		let body = spawn_body(&mut world, monster, Pose::default()).unwrap();
		let mut events = Vec::new();
		kill(&mut world, monster, None, &mut events);
		assert_eq!(world.character(monster).unwrap().life, Life::Dead { respawn_in: None });
		events.clear();
		assert!(update(&mut world, &defs, CORPSE_LIFETIME - 0.5, &mut events).is_empty());
		assert!(world.body(body).is_some());
		update(&mut world, &defs, 0.5, &mut events);
		assert!(world.body(body).is_none());
		assert_eq!(events, vec![SimEvent::BodyRemoved { body }]);
		assert!(!world.character(monster).unwrap().life.is_alive());
	}

	#[test]
	fn player_respawns_at_spawn_with_full_resources() {
		let defs = shipped_definitions();
		let mut world = World::default();
		let (player, controller) = create_player(&mut world);
		let character = create_character(&mut world, &defs, "player").unwrap();
		assign_character(&mut world, player, character).unwrap();
		let spawn = Pose {
			x: 4.0,
			y: 2.0,
			z: 1.0,
			..Pose::default()
		};
		set_player_spawn(&mut world, player, spawn).unwrap();
		let corpse = spawn_body(&mut world, character, Pose::default()).unwrap();
		possess(&mut world, controller, corpse).unwrap();
		mythic_characters::stat_ops::set_resource(&mut world, &defs, character, defs.core.health, 0.0).unwrap();

		let mut events = Vec::new();
		kill(&mut world, character, None, &mut events);
		events.clear();
		update(&mut world, &defs, PLAYER_RESPAWN_DELAY, &mut events);
		let record = world.character(character).unwrap();
		assert!(record.life.is_alive());
		let body = record.body.unwrap();
		assert_ne!(body, corpse);
		assert_eq!(world.body(body).unwrap().pose, spawn);
		assert_eq!(world.controller(controller).unwrap().body, Some(body));
		assert_eq!(resource_value(&record.stats, &defs.stats, defs.core.health), Ok(100.0));
		assert_eq!(events, vec![SimEvent::BodySpawned { body, character, pose: spawn }]);
		// The corpse lingers, then goes without touching the new body.
		assert!(world.body(corpse).unwrap().is_corpse());
		events.clear();
		update(&mut world, &defs, CORPSE_LIFETIME, &mut events);
		assert_eq!(events, vec![SimEvent::BodyRemoved { body: corpse }]);
		assert_eq!(world.character(character).unwrap().body, Some(body));
		assert_eq!(world.controller(controller).unwrap().body, Some(body));
	}
}
