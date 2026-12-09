//! Creating and removing records while keeping associations consistent.

use mythic_definitions::{character_definition, Definitions};
use mythic_world::error::SimError;
use mythic_ids::{take_id, BodyId, CharacterId, ControllerId, PlayerId};
use mythic_math::Vector3;
use mythic_ai::Intellect;
use mythic_world::{Body, Character, Controller, ControllerKind, Life, Player, Pose, World};

/// Create a player together with its own Player controller (which starts with no body).
pub fn create_player(world: &mut World) -> (PlayerId, ControllerId) {
	let player_id = PlayerId(take_id(&mut world.ids.next_player));
	let controller_id = ControllerId(take_id(&mut world.ids.next_controller));
	world.controllers.push(Controller {
		id: controller_id,
		kind: ControllerKind::Player(player_id),
		body: None,
	});
	world.players.push(Player {
		id: player_id,
		controller: controller_id,
		character: None,
		spawn: None,
	});
	(player_id, controller_id)
}

/// Create a character with no body, its stats initialized from `definition_id`.
pub fn create_character(
	world: &mut World,
	definitions: &Definitions,
	definition_id: &str,
) -> Result<CharacterId, SimError> {
	let definition =
		character_definition(definitions, definition_id).ok_or(SimError::UnknownCharacterDefinition)?;
	let stats = mythic_resourceful::new_stat_block(
		&definitions.stats,
		&definition.base_overrides,
		&definition.resource_overrides,
	)?;
	let id = CharacterId(take_id(&mut world.ids.next_character));
	let mut character = Character {
		id,
		body: None,
		definition: definition.id.clone(),
		stats,
		accessories: Vec::new(),
		modifiers: Vec::new(),
		tags: Default::default(),
		faction: definition.faction,
		last_used_category: None,
		life: Life::Alive,
		master: None,
		lifetime: None,
	};
	let next_id = &mut world.ids.next_accessory;
	for &accessory in &definition.accessories {
		mythic_accessories::add_to_character(&mut character, definitions, next_id, accessory, None)?;
	}
	world.characters.push(character);
	Ok(id)
}

/// Set where `player`'s character respawns after dying.
pub fn set_player_spawn(world: &mut World, player: PlayerId, pose: Pose) -> Result<(), SimError> {
	let player = world.players.iter_mut().find(|p| p.id == player).ok_or(SimError::UnknownPlayer)?;
	player.spawn = Some(pose);
	Ok(())
}

/// Record which character a player plays (does not touch possession).
pub fn assign_character(
	world: &mut World,
	player: PlayerId,
	character: CharacterId,
) -> Result<(), SimError> {
	if world.character(character).is_none() {
		return Err(SimError::UnknownCharacter);
	}
	let player = world
		.players
		.iter_mut()
		.find(|p| p.id == player)
		.ok_or(SimError::UnknownPlayer)?;
	player.character = Some(character);
	Ok(())
}

/// Create an AI controller with no body.
pub fn create_ai_controller(world: &mut World) -> ControllerId {
	let id = ControllerId(take_id(&mut world.ids.next_controller));
	world.controllers.push(Controller {
		id,
		kind: ControllerKind::Ai(Intellect::default()),
		body: None,
	});
	id
}

/// Give `character` a body at `pose`. Fails if the character already has one.
pub fn spawn_body(world: &mut World, character: CharacterId, pose: Pose) -> Result<BodyId, SimError> {
	let record = world
		.characters
		.iter_mut()
		.find(|c| c.id == character)
		.ok_or(SimError::UnknownCharacter)?;
	if record.body.is_some() {
		return Err(SimError::CharacterAlreadyEmbodied);
	}
	let id = BodyId(take_id(&mut world.ids.next_body));
	record.body = Some(id);
	world.bodies.push(Body {
		id,
		character,
		pose,
		velocity: Vector3::ZERO,
		on_floor: false,
		gravity: Vector3::ZERO,
		corpse: None,
	});
	Ok(id)
}

/// Remove a body. Its character persists (with `body = None` if this was its current
/// body; a corpse left behind by a respawn is no longer it) and any controller
/// possessing it is left without a body.
pub fn despawn_body(world: &mut World, body: BodyId) -> Result<(), SimError> {
	let index = world
		.bodies
		.iter()
		.position(|b| b.id == body)
		.ok_or(SimError::UnknownBody)?;
	world.bodies.remove(index);
	for character in world.characters.iter_mut().filter(|c| c.body == Some(body)) {
		character.body = None;
	}
	for controller in world.controllers.iter_mut().filter(|c| c.body == Some(body)) {
		controller.body = None;
	}
	Ok(())
}

/// Remove a character with every body linked to it (its body and any corpse) and the AI
/// controllers possessing those bodies, minds included; a player controller is left
/// without a body. Returns the removed bodies, for the caller's `BodyRemoved` events.
/// Used to dismiss summons (`combat::summons`); other characters persist.
pub fn remove_character(world: &mut World, character: CharacterId) -> Result<Vec<BodyId>, SimError> {
	let index = world
		.characters
		.iter()
		.position(|c| c.id == character)
		.ok_or(SimError::UnknownCharacter)?;
	world.characters.remove(index);
	let bodies: Vec<BodyId> = world.bodies.iter().filter(|b| b.character == character).map(|b| b.id).collect();
	world.bodies.retain(|b| b.character != character);
	let possessing = |c: &Controller| c.body.is_some_and(|b| bodies.contains(&b));
	world
		.controllers
		.retain(|c| !(possessing(c) && matches!(c.kind, ControllerKind::Ai(_))));
	for controller in world.controllers.iter_mut().filter(|c| c.body.is_some_and(|b| bodies.contains(&b))) {
		controller.body = None;
	}
	Ok(bodies)
}

#[cfg(test)]
mod tests {
	use super::*;
	use mythic_definitions::shipped_definitions;
	use crate::possession::possess;

	#[test]
	fn create_player_makes_its_controller() {
		let mut world = World::default();
		let (player, controller) = create_player(&mut world);
		assert_eq!(player, PlayerId(1));
		assert_eq!(controller, ControllerId(1));
		assert_eq!(world.player(player).unwrap().controller, controller);
		let c = world.controller(controller).unwrap();
		assert_eq!(c.kind, ControllerKind::Player(player));
		assert_eq!(c.body, None);
	}

	#[test]
	fn spawn_body_links_both_ways() {
		let mut world = World::default();
		let character = create_character(&mut world, &shipped_definitions(), "player").unwrap();
		let body = spawn_body(&mut world, character, Pose::default()).unwrap();
		assert_eq!(world.character(character).unwrap().body, Some(body));
		assert_eq!(world.body(body).unwrap().character, character);
	}

	#[test]
	fn spawn_body_twice_fails() {
		let mut world = World::default();
		let character = create_character(&mut world, &shipped_definitions(), "player").unwrap();
		spawn_body(&mut world, character, Pose::default()).unwrap();
		assert_eq!(
			spawn_body(&mut world, character, Pose::default()),
			Err(SimError::CharacterAlreadyEmbodied)
		);
		assert_eq!(world.bodies.len(), 1);
	}

	#[test]
	fn spawn_body_unknown_character_fails() {
		let mut world = World::default();
		assert_eq!(
			spawn_body(&mut world, CharacterId(9), Pose::default()),
			Err(SimError::UnknownCharacter)
		);
	}

	#[test]
	fn character_persists_after_despawn_and_can_respawn() {
		let mut world = World::default();
		let (player, controller) = create_player(&mut world);
		let character = create_character(&mut world, &shipped_definitions(), "player").unwrap();
		assign_character(&mut world, player, character).unwrap();
		let body = spawn_body(&mut world, character, Pose::default()).unwrap();
		possess(&mut world, controller, body).unwrap();

		despawn_body(&mut world, body).unwrap();
		assert!(world.body(body).is_none());
		assert_eq!(world.character(character).unwrap().body, None);
		assert_eq!(world.player(player).unwrap().character, Some(character));
		assert_eq!(world.controller(controller).unwrap().body, None);

		let respawned = spawn_body(&mut world, character, Pose::default()).unwrap();
		assert_ne!(respawned, body);
		assert_eq!(world.character(character).unwrap().body, Some(respawned));
	}

	#[test]
	fn remove_character_takes_its_bodies_and_ai_controller() {
		let defs = shipped_definitions();
		let mut world = World::default();
		let kept = create_character(&mut world, &defs, "wanderer").unwrap();
		let kept_body = spawn_body(&mut world, kept, Pose::default()).unwrap();
		let character = create_character(&mut world, &defs, "wanderer").unwrap();
		let body = spawn_body(&mut world, character, Pose::default()).unwrap();
		let controller = create_ai_controller(&mut world);
		possess(&mut world, controller, body).unwrap();

		assert_eq!(remove_character(&mut world, character), Ok(vec![body]));
		assert!(world.character(character).is_none());
		assert!(world.body(body).is_none());
		assert!(world.controller(controller).is_none());
		assert_eq!(world.body(kept_body).unwrap().character, kept);
		assert_eq!(remove_character(&mut world, character), Err(SimError::UnknownCharacter));
	}

	#[test]
	fn despawn_unknown_body_fails() {
		let mut world = World::default();
		assert_eq!(despawn_body(&mut world, BodyId(1)), Err(SimError::UnknownBody));
	}

	#[test]
	fn assign_character_unknown_ids_fail() {
		let mut world = World::default();
		let (player, _) = create_player(&mut world);
		assert_eq!(
			assign_character(&mut world, player, CharacterId(5)),
			Err(SimError::UnknownCharacter)
		);
		let character = create_character(&mut world, &shipped_definitions(), "player").unwrap();
		assert_eq!(
			assign_character(&mut world, PlayerId(7), character),
			Err(SimError::UnknownPlayer)
		);
	}
}
