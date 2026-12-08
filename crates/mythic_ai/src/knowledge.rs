//! Perception: who this mind knows about and where it last saw them.
//! Stands in for Unreal's `UAIPerceptionComponent` + `FKnowledge`.

use super::{Knowledge, KnownCharacter, ThinkContext};
use mythic_ids::CharacterId;
use mythic_math::Vector3;
use mythic_nav::NavMesh;

/// Seconds after which an unseen character is forgotten.
pub const KNOWLEDGE_MAX_AGE: f64 = 10.0;

/// See every other embodied character within sight range and line of sight, except enemies
/// that are hidden (a `hidden` status); refresh their last-known location; forget the stale.
/// Unseen hidden enemies are forgotten like anyone unseen, and an attack on one is dropped
/// after its lost-target time.
pub fn perceive(knowledge: &mut Knowledge, ctx: &ThinkContext) {
	let me = &ctx.me;
	for other in ctx.others {
		if other.character == me.character {
			continue;
		}
		if other.hidden && mythic_factions::is_enemy(ctx.factions, me.faction, other.faction) {
			continue;
		}
		if me.position.distance(other.position) > me.profile.sight_range {
			continue;
		}
		if !line_of_sight(ctx.nav, me.position, other.position) {
			continue;
		}
		let seen = KnownCharacter {
			character: other.character,
			location: other.position,
			seen_at: ctx.now,
		};
		match knowledge.known.iter_mut().find(|k| k.character == other.character) {
			Some(known) => *known = seen,
			None => knowledge.known.push(seen),
		}
	}
	knowledge.known.retain(|k| ctx.now - k.seen_at <= KNOWLEDGE_MAX_AGE);
}

/// Approximate line of sight with a navmesh raycast: walls cut the mesh, so a clear
/// walk along the surface means a clear view. Without a navmesh, or when the viewer
/// is off the mesh (mid-jump), sight is assumed clear.
fn line_of_sight(nav: Option<&NavMesh>, from: Vector3, to: Vector3) -> bool {
	nav.and_then(|n| n.raycast_clear(from.to_array(), to.to_array())).unwrap_or(true)
}

/// Last-known location of `character`, if seen within `max_age` seconds of `now`
/// (Unreal `FKnowledge::getActorLocation`).
pub fn known_location(knowledge: &Knowledge, character: CharacterId, max_age: f64, now: f64) -> Option<Vector3> {
	knowledge
		.known
		.iter()
		.find(|k| k.character == character && now - k.seen_at <= max_age)
		.map(|k| k.location)
}

#[cfg(test)]
mod tests {
	use super::super::test_support::*;
	use super::*;
	use crate::AiProfile;

	#[test]
	fn sees_within_range_and_remembers_then_forgets() {
		let factions = factions();
		let others = [observed(1, 0.0, 0.0, MONSTERS), observed(2, 5.0, 0.0, PLAYER), observed(3, 50.0, 0.0, PLAYER)];
		let mut k = Knowledge::default();
		let mut ctx = context(observer(AiProfile::default()), &others, &factions, None);
		perceive(&mut k, &ctx);
		assert_eq!(k.known.len(), 1, "self and out-of-range are not known");
		assert_eq!(known_location(&k, CharacterId(2), 1.0, 0.0), Some(Vector3::new(5.0, 0.0, 0.0)));

		// Out of sight now: the last-known location stays until it is too old.
		let moved = [observed(2, 40.0, 0.0, PLAYER)];
		ctx.others = &moved;
		ctx.now = 2.0;
		perceive(&mut k, &ctx);
		assert_eq!(known_location(&k, CharacterId(2), 5.0, 2.0), Some(Vector3::new(5.0, 0.0, 0.0)));
		assert_eq!(known_location(&k, CharacterId(2), 1.0, 2.0), None);
		ctx.now = KNOWLEDGE_MAX_AGE + 1.0;
		perceive(&mut k, &ctx);
		assert!(k.known.is_empty());
	}

	#[test]
	fn hidden_enemies_are_not_seen_but_hidden_allies_and_neutrals_are() {
		let factions = factions();
		let hidden = |id, faction| crate::Observed {
			hidden: true,
			..observed(id, 5.0, 0.0, faction)
		};
		// The observer is a monster: player is an enemy, monsters allies, city neutral.
		let others = [hidden(2, PLAYER), hidden(3, MONSTERS), hidden(4, CITY), observed(5, 6.0, 0.0, PLAYER)];
		let mut k = Knowledge::default();
		perceive(&mut k, &context(observer(AiProfile::default()), &others, &factions, None));
		let mut seen: Vec<u32> = k.known.iter().map(|known| known.character.0).collect();
		seen.sort();
		assert_eq!(seen, vec![3, 4, 5]);
	}

	#[test]
	fn walls_block_sight() {
		// Two floors joined only far to the side: a straight line between them leaves the mesh.
		let nav = NavMesh::build(
			&[
				[-10.0, -10.0, 0.0], [10.0, -10.0, 0.0], [10.0, -2.0, 0.0], [-10.0, -2.0, 0.0],
				[-10.0, 2.0, 0.0], [10.0, 2.0, 0.0], [10.0, 10.0, 0.0], [-10.0, 10.0, 0.0],
				[8.0, -2.0, 0.0], [10.0, -2.0, 0.0], [10.0, 2.0, 0.0], [8.0, 2.0, 0.0],
			],
			&[[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7], [8, 9, 10], [8, 10, 11]],
			&mythic_nav::NavBuildConfig::default(),
		)
		.unwrap();
		let factions = factions();
		let mut me = observer(AiProfile::default());
		me.position = Vector3::new(-5.0, -6.0, 0.0);
		let others = [observed(2, -5.0, 6.0, PLAYER)];
		let mut k = Knowledge::default();
		perceive(&mut k, &context(me, &others, &factions, Some(&nav)));
		assert!(k.known.is_empty());
	}
}
