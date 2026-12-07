//! Things that happened during a step, for presentation (HUD, body nodes, effects).
//! Rules never read these back; the host reads them after each step.

use mythic_ids::{AccessoryId, BodyId, CharacterId};
use mythic_math::Vector3;
use crate::Pose;

/// What an activation did, for view-model animation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivationKind {
	Melee,
	Missile,
	/// A self effect (e.g. `dash`).
	Other,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SimEvent {
	/// `amount` is the health actually lost (after armor and clamping).
	Damaged {
		target: CharacterId,
		source: Option<CharacterId>,
		amount: f64,
	},
	/// The character died; `body` became a corpse.
	Died {
		character: CharacterId,
		body: Option<BodyId>,
		killer: Option<CharacterId>,
	},
	/// The sim created a body (respawn); the host spawns its node.
	BodySpawned {
		body: BodyId,
		character: CharacterId,
		pose: Pose,
	},
	/// The sim removed a body (corpse expiry); the host frees its node.
	BodyRemoved { body: BodyId },
	Activated {
		character: CharacterId,
		accessory: AccessoryId,
		kind: ActivationKind,
	},
	/// A missile hit something at `point` and is gone.
	MissileImpact { point: Vector3 },
	/// An attack (melee or missile) hit `target` at `point` and dealt damage: a wound worth
	/// a blood effect. `direction` is the blow's unit direction of travel. Other damage
	/// (debug, and future minor sources) emits only `Damaged`.
	Wounded {
		target: CharacterId,
		point: Vector3,
		direction: Vector3,
	},
}
