//! Which controller drives which body.
//!
//! Invariant: a body has at most one controller and a controller has at most
//! one body. Swapping a body between player and AI is just `possess` with the
//! other controller.

use mythic_world::error::SimError;
use mythic_ids::{BodyId, ControllerId};
use mythic_world::World;

/// `controller` takes `body`. A previous controller of `body` loses it, and
/// `controller` drops whatever body it held before.
pub fn possess(world: &mut World, controller: ControllerId, body: BodyId) -> Result<(), SimError> {
	if world.body(body).is_none() {
		return Err(SimError::UnknownBody);
	}
	if world.controller(controller).is_none() {
		return Err(SimError::UnknownController);
	}
	for other in world.controllers.iter_mut() {
		if other.id == controller {
			other.body = Some(body);
		} else if other.body == Some(body) {
			other.body = None;
		}
	}
	Ok(())
}

/// `controller` lets go of its body (if any).
pub fn unpossess(world: &mut World, controller: ControllerId) -> Result<(), SimError> {
	let record = world
		.controllers
		.iter_mut()
		.find(|c| c.id == controller)
		.ok_or(SimError::UnknownController)?;
	record.body = None;
	Ok(())
}

/// The controller currently possessing `body`, if any.
pub fn controller_of(world: &World, body: BodyId) -> Option<ControllerId> {
	world
		.controllers
		.iter()
		.find(|c| c.body == Some(body))
		.map(|c| c.id)
}

#[cfg(test)]
mod tests {
	use super::*;
	use mythic_definitions::shipped_definitions;
	use crate::lifecycle::{create_ai_controller, create_character, create_player, spawn_body};
	use mythic_world::Pose;

	fn world_with_body() -> (World, ControllerId, ControllerId, BodyId) {
		let mut world = World::default();
		let (_, player_controller) = create_player(&mut world);
		let ai = create_ai_controller(&mut world);
		let character = create_character(&mut world, &shipped_definitions(), "player").unwrap();
		let body = spawn_body(&mut world, character, Pose::default()).unwrap();
		(world, player_controller, ai, body)
	}

	#[test]
	fn possess_links_controller_to_body() {
		let (mut world, player, _, body) = world_with_body();
		possess(&mut world, player, body).unwrap();
		assert_eq!(world.controller(player).unwrap().body, Some(body));
		assert_eq!(controller_of(&world, body), Some(player));
	}

	#[test]
	fn swap_player_and_ai_on_same_body() {
		let (mut world, player, ai, body) = world_with_body();
		possess(&mut world, player, body).unwrap();
		possess(&mut world, ai, body).unwrap();
		assert_eq!(world.controller(player).unwrap().body, None);
		assert_eq!(world.controller(ai).unwrap().body, Some(body));
		assert_eq!(controller_of(&world, body), Some(ai));

		possess(&mut world, player, body).unwrap();
		assert_eq!(world.controller(ai).unwrap().body, None);
		assert_eq!(controller_of(&world, body), Some(player));
	}

	#[test]
	fn possessing_new_body_drops_old_one() {
		let (mut world, player, _, first) = world_with_body();
		let other_character = create_character(&mut world, &shipped_definitions(), "player").unwrap();
		let second = spawn_body(&mut world, other_character, Pose::default()).unwrap();
		possess(&mut world, player, first).unwrap();
		possess(&mut world, player, second).unwrap();
		assert_eq!(controller_of(&world, first), None);
		assert_eq!(controller_of(&world, second), Some(player));
	}

	#[test]
	fn unpossess_clears_body() {
		let (mut world, player, _, body) = world_with_body();
		possess(&mut world, player, body).unwrap();
		unpossess(&mut world, player).unwrap();
		assert_eq!(controller_of(&world, body), None);
	}

	#[test]
	fn unknown_ids_fail_without_changes() {
		let (mut world, player, _, body) = world_with_body();
		assert_eq!(possess(&mut world, player, BodyId(99)), Err(SimError::UnknownBody));
		assert_eq!(
			possess(&mut world, ControllerId(99), body),
			Err(SimError::UnknownController)
		);
		assert_eq!(unpossess(&mut world, ControllerId(99)), Err(SimError::UnknownController));
		assert_eq!(controller_of(&world, body), None);
	}
}
