//! Character-level resource operations: look up the character and delegate to
//! `mythic_resourceful`. Stat modifiers come only from accessories (`mythic_accessories`).

use mythic_definitions::Definitions;
use mythic_world::error::SimError;
use mythic_ids::CharacterId;
use mythic_world::{Character, World};
use mythic_resourceful::{Cost, ResourceChange, StatId};

fn character_mut(world: &mut World, id: CharacterId) -> Result<&mut Character, SimError> {
	world
		.characters
		.iter_mut()
		.find(|c| c.id == id)
		.ok_or(SimError::UnknownCharacter)
}

pub fn modify_resource(
	world: &mut World,
	definitions: &Definitions,
	character: CharacterId,
	stat: StatId,
	delta: f64,
) -> Result<ResourceChange, SimError> {
	let character = character_mut(world, character)?;
	Ok(mythic_resourceful::modify_resource(&mut character.stats, &definitions.stats, stat, delta)?)
}

pub fn set_resource(
	world: &mut World,
	definitions: &Definitions,
	character: CharacterId,
	stat: StatId,
	value: f64,
) -> Result<ResourceChange, SimError> {
	let character = character_mut(world, character)?;
	Ok(mythic_resourceful::set_resource(&mut character.stats, &definitions.stats, stat, value)?)
}

/// Pay every cost or nothing.
pub fn pay(
	world: &mut World,
	definitions: &Definitions,
	character: CharacterId,
	costs: &[Cost],
) -> Result<(), SimError> {
	let character = character_mut(world, character)?;
	Ok(mythic_resourceful::pay(&mut character.stats, &definitions.stats, costs)?)
}

#[cfg(test)]
mod tests {
	use super::*;
	use mythic_definitions::shipped_definitions;
	use crate::lifecycle::create_character;
	use mythic_resourceful::{stat_id, ResourcefulError};

	fn setup() -> (World, Definitions, CharacterId) {
		let defs = shipped_definitions();
		let mut world = World::default();
		let character = create_character(&mut world, &defs, "player").unwrap();
		(world, defs, character)
	}

	#[test]
	fn resource_ops_on_characters() {
		let (mut world, defs, id) = setup();
		let health = stat_id(&defs.stats, "health").unwrap();
		let gold = stat_id(&defs.stats, "gold").unwrap();
		assert_eq!(modify_resource(&mut world, &defs, id, health, -10.0).unwrap().current, 90.0);
		assert_eq!(set_resource(&mut world, &defs, id, gold, 3.0).unwrap().current, 3.0);
		assert_eq!(
			pay(
				&mut world,
				&defs,
				id,
				&[Cost {
					stat: gold,
					amount: 5.0
				}]
			),
			Err(SimError::Stats(ResourcefulError::Insufficient))
		);
		assert_eq!(
			modify_resource(&mut world, &defs, CharacterId(99), health, 1.0),
			Err(SimError::UnknownCharacter)
		);
	}
}
