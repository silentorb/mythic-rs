//! Things that happened during a step, for presentation (HUD, body nodes, effects).
//! Rules never read these back; the host reads them after each step.

use mythic_definitions::damage_types::DamageTypeId;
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
	/// One per typed part of a blow that removed health: `amount` is the health that part
	/// actually removed (after its type's resistances and clamping; when health bottoms
	/// out, the parts share the clamped total in proportion). `damage_type: None` is
	/// untyped damage (debug, environment).
	Damaged {
		target: CharacterId,
		source: Option<CharacterId>,
		damage_type: Option<DamageTypeId>,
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
	/// `character` used accessory `accessory` (an instance) of definition `definition`.
	Activated {
		character: CharacterId,
		accessory: AccessoryId,
		definition: usize,
		kind: ActivationKind,
	},
	/// A recipient effect (raycast or area) landed: `source` used accessory definition
	/// `accessory`, and its effect applied to `target`. Self effects emit nothing.
	Affected {
		source: CharacterId,
		target: CharacterId,
		accessory: usize,
	},
	/// A blast missile detonated at `point` (radius `radius` m), owned by `source` and fired
	/// by accessory definition `accessory`.
	Exploded {
		source: CharacterId,
		point: Vector3,
		radius: f32,
		accessory: Option<usize>,
	},
	/// A missile fired by accessory definition `accessory` hit something at `point`.
	MissileImpact { point: Vector3, accessory: Option<usize> },
	/// An attack (melee or missile) hit `target` at `point` and dealt damage: a wound worth
	/// a blood effect. `direction` is the blow's unit direction of travel. Other damage
	/// (debug, and future minor sources) emits only `Damaged`.
	Wounded {
		target: CharacterId,
		point: Vector3,
		direction: Vector3,
	},
}
