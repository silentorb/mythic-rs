//! Turning used attack effects into world state and physics queries (`dispatch`), and
//! applying the query results the next step (`resolve`).

use super::damage::{apply_damage, DamageOutcome};
use super::missiles::{launch, Launch};
use super::{along, Aim, BODY_RADIUS, TORSO_HEIGHT};
use mythic_definitions::accessories::EffectKind;
use mythic_definitions::damage_types::DamageParts;
use mythic_definitions::Definitions;
use mythic_world::error::SimError;
use mythic_world::events::SimEvent;
use mythic_ids::{take_id, BodyId, CharacterId};
use mythic_world::World;
use mythic_math::{Vector2, Vector3};
use crate::services::{Hit, PhysicsQuery, PhysicsResult, Purpose, QueryShape, Sector};

/// Start an attack `kind` by `attacker` (acting through `body`) along `aim`. Melee
/// queues a sphere overlap of radius `range / 2` centred `range / 2` along the aim, or,
/// with an arc, of radius `range` at the aim origin, filtered to the horizontal sector
/// around the aim's heading when resolved; a missile launches from the aim origin, tagged
/// with `accessory` (the definition used). Other kinds do nothing here.
#[allow(clippy::too_many_arguments)]
pub fn dispatch(
	world: &mut World,
	attacker: CharacterId,
	body: Option<BodyId>,
	accessory: Option<usize>,
	kind: EffectKind,
	aim: Aim,
	queries: &mut Vec<PhysicsQuery>,
	pending: &mut Vec<(u32, Purpose)>,
) {
	match kind {
		EffectKind::Melee { damages, range, arc } => {
			let id = take_id(&mut world.ids.next_query);
			let (shape, sector) = match arc {
				None => (
					QueryShape::Sphere {
						center: along(aim.origin, aim.direction, range / 2.0),
						radius: range / 2.0,
					},
					None,
				),
				Some(arc) => (
					QueryShape::Sphere {
						center: aim.origin,
						radius: range,
					},
					slash_sector(aim, arc),
				),
			};
			queries.push(PhysicsQuery {
				id,
				shape,
				exclude: body,
			});
			pending.push((
				id,
				Purpose::Melee {
					attacker,
					damages,
					sector,
				},
			));
		}
		EffectKind::Missile {
			damages,
			speed,
			range,
			pitch,
			gravity,
			fuse,
			blast,
		} => {
			launch(
				world,
				Launch {
					owner: attacker,
					owner_body: body,
					origin: aim.origin,
					direction: aim.direction,
					speed,
					range,
					damages,
					pitch,
					gravity,
					fuse,
					blast,
					accessory,
				},
			);
		}
		_ => {}
	}
}

/// The horizontal wedge a slash of `arc` radians along `aim` sweeps. An aim straight up
/// or down has no heading; the slash then strikes all round.
fn slash_sector(aim: Aim, arc: f32) -> Option<Sector> {
	let length = (aim.direction.x * aim.direction.x + aim.direction.y * aim.direction.y).sqrt();
	(length > 1e-4).then(|| Sector {
		origin: Vector2::new(aim.origin.x, aim.origin.y),
		heading: Vector2::new(aim.direction.x / length, aim.direction.y / length),
		half_angle: arc / 2.0,
	})
}

/// One attack hit to apply.
struct Blow {
	target: CharacterId,
	source: CharacterId,
	damages: DamageParts,
	point: Vector3,
	direction: Vector3,
}

fn unit_or(v: Vector3, fallback: Vector3) -> Vector3 {
	let length = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
	if length > 1e-4 {
		Vector3::new(v.x / length, v.y / length, v.z / length)
	} else {
		fallback
	}
}

/// Where and which way a melee blow by `attacker` lands on `body`: on the torso surface
/// facing the attacker, travelling horizontally from the attacker to the body. `None`
/// when the body is gone. An attacker without a body (or standing inside the target)
/// strikes along the target's facing.
fn melee_wound(world: &World, attacker: CharacterId, body: BodyId) -> Option<(Vector3, Vector3)> {
	let target = world.body(body)?;
	let from = world
		.character(attacker)
		.and_then(|c| c.body)
		.and_then(|b| world.body(b))
		.map(|b| (b.pose.x, b.pose.y));
	let facing = super::look_direction(target.pose.yaw, 0.0);
	let away = from.map_or(Vector3::new(-facing.x, -facing.y, 0.0), |(x, y)| {
		Vector3::new(target.pose.x - x, target.pose.y - y, 0.0)
	});
	let direction = unit_or(away, Vector3::new(-facing.x, -facing.y, 0.0));
	let point = Vector3::new(
		target.pose.x - direction.x * BODY_RADIUS,
		target.pose.y - direction.y * BODY_RADIUS,
		target.pose.z + TORSO_HEIGHT,
	);
	Some((point, direction))
}

/// The living character a body hit belongs to (corpses take no hits).
fn struck(world: &World, body: BodyId) -> Option<CharacterId> {
	world.body(body).filter(|b| !b.is_corpse()).map(|b| b.character)
}

/// Apply last step's query results; summon and obstacle placements go to `placements` for
/// the caller to ground and place. Returns how many results named no pending query (a host
/// desync; skipped) and any damage failures (bugs).
pub fn resolve(
	world: &mut World,
	definitions: &Definitions,
	pending: &[(u32, Purpose)],
	results: &[PhysicsResult],
	events: &mut Vec<SimEvent>,
	placements: &mut Vec<crate::summons::Placement>,
) -> (u32, Vec<(CharacterId, SimError)>) {
	let mut errors = Vec::new();
	// Recipient-effect and blast failures (kept apart: `hurt` borrows `errors`).
	let mut effect_errors = Vec::new();
	let mut blast_errors = Vec::new();
	// Damage `target`; a blow that deals damage also wounds at `point` along `direction`.
	let mut hurt = |world: &mut World, blow: Blow, events: &mut Vec<SimEvent>| {
		match apply_damage(world, definitions, blow.target, &blow.damages, Some(blow.source), events) {
			Ok(DamageOutcome::Dealt { .. }) => events.push(SimEvent::Wounded {
				target: blow.target,
				point: blow.point,
				direction: blow.direction,
			}),
			Ok(DamageOutcome::Ignored) => {}
			Err(e) => errors.push((blow.target, e)),
		}
	};
	for &(query, purpose) in pending {
		let mut hits = results.iter().filter(|r| r.query == query);
		match purpose {
			Purpose::MissileSegment(missile) => {
				let Some(hit) = hits.next() else { continue };
				let Some(index) = world.missiles.iter().position(|m| m.id == missile) else { continue };
				events.push(SimEvent::MissileImpact {
					point: hit.point,
					accessory: world.missiles[index].accessory,
				});
				if world.missiles[index].blast.is_some() {
					// A blast missile hitting level geometry with fuse left rests there;
					// otherwise (a body, or no fuse left) it detonates at the hit.
					let on_world = !matches!(hit.hit, Hit::Body(b) if struck(world, b).is_some());
					let fuse_left = world.missiles[index].fuse_remaining.is_some_and(|f| f > 0.0);
					if on_world && fuse_left {
						let resting = &mut world.missiles[index];
						resting.position = hit.point;
						resting.velocity = Vector3::ZERO;
						resting.resting = true;
					} else {
						let missile = world.missiles.remove(index);
						blast_errors.extend(crate::missiles::detonate(world, definitions, &missile, hit.point, events));
					}
					continue;
				}
				let missile = world.missiles.remove(index);
				if let Hit::Body(body) = hit.hit {
					if let Some(target) = struck(world, body) {
						let blow = Blow {
							target,
							source: missile.owner,
							damages: missile.damages,
							point: hit.point,
							direction: unit_or(missile.velocity, Vector3::new(0.0, 1.0, 0.0)),
						};
						hurt(world, blow, events);
					}
				}
			}
			Purpose::PlaceZone { order, end } => {
				let point = hits.next().map_or(end, |hit| hit.point);
				if let Err(e) = crate::zones::place(world, definitions, order, point) {
					effect_errors.push((order.owner, e));
				}
			}
			// Summons and obstacles need the ground (the sim's navmesh): handed back to place.
			Purpose::Place(ray) => placements.push(crate::summons::resolve(&ray, hits.next().map(|hit| hit.point))),
			Purpose::Raycast(used) => {
				let Some(hit) = hits.next() else { continue };
				let Hit::Body(body) = hit.hit else { continue };
				let Some(target) = struck(world, body) else { continue };
				if let Err(e) = crate::effects::apply_to(world, definitions, used, target, events) {
					effect_errors.push((target, e));
				}
			}
			Purpose::Melee { attacker, damages, sector } => {
				let mut seen: Vec<BodyId> = Vec::new();
				for hit in hits {
					let Hit::Body(body) = hit.hit else { continue };
					if seen.contains(&body) {
						continue;
					}
					seen.push(body);
					let in_slash = |s: &Sector| {
						world
							.body(body)
							.is_some_and(|b| s.reaches(Vector2::new(b.pose.x, b.pose.y), BODY_RADIUS))
					};
					if sector.as_ref().is_some_and(|s| !in_slash(s)) {
						continue;
					}
					let Some(target) = struck(world, body) else { continue };
					if let Some((point, direction)) = melee_wound(world, attacker, body) {
						let blow = Blow {
							target,
							source: attacker,
							damages,
							point,
							direction,
						};
						hurt(world, blow, events);
					}
				}
			}
		}
	}
	let unknown = results.iter().filter(|r| !pending.iter().any(|(q, _)| *q == r.query)).count() as u32;
	errors.extend(effect_errors);
	errors.extend(blast_errors);
	(unknown, errors)
}
