# Combat

Attacks, damage, death, corpses and respawn. All rules live in `mythic_combat` (with its `services` query protocol; events in `mythic_world::events`); the host answers hit queries and presents the results.

Related: [accessories](accessories.md) (attack effect kinds), [action categories](action-categories.md) (player use), [physics services](physics-services.md) (hit queries), [AI](ai.md#combat), [world and characters](world-and-characters.md).

Unreal inspiration (organization only): `Simulation/Combat` (`AttackEffect`, `Projectile`, `Attacking::meleeAttack`, `DamageApplication`), `UCharacterState::die`/`resurrect`, the player respawn timer, and Intelligence `getReadyAttackAccessory`.

## Modules

| Module | Role |
|--------|------|
| `mythic_combat` (crate root) | `Aim { origin, direction }`, `eye(pose)` (pose + `EYE_HEIGHT` 1.6 m), `look_direction(yaw, pitch)` = `(-sin y·cos p, cos y·cos p, sin p)`, `look_aim`, `aim_at`, `TORSO_HEIGHT` 0.9 m |
| `mythic_combat::attacks` | `dispatch` turns a used attack effect into a missile or a melee query; `resolve` applies last step's query results |
| `mythic_combat::missiles` | `launch`, `advance`, `detonate` for the `Missile` records (`World.missiles`, defined in `mythic_world`): arcs, fuses, blasts ([hazards](hazards.md)) |
| `mythic_combat::zones` | Hazard zones (`World.zones`): `place`, `dispatch_aimed`, `update` ([hazards](hazards.md)) |
| `mythic_combat::damage` | `apply_damage`, `can_harm` |
| `mythic_combat::life` | `kill`, `update` (corpse and respawn timers), `respawn` |
| `mythic_combat::services` | `PhysicsQuery` / `PhysicsResult` / `Purpose` |
| `mythic_world::events` | `SimEvent`, `ActivationKind` |

## Records

| Field | Meaning |
|-------|---------|
| `Character.life: Life` | `Alive` or `Dead { respawn_in: Option<f64> }` (`None` = stays dead) |
| `Character.last_used_category` | What the player wields; see [action categories](action-categories.md) |
| `Body.corpse: Option<f64>` | Seconds until the corpse is removed; `None` while alive |
| `Player.spawn: Option<Pose>` | Respawn pose (`mythic_characters::lifecycle::set_player_spawn`); the host sets it at bootstrap |
| `World.missiles: Vec<Missile>` | `{ id: MissileId, owner, owner_body, position, velocity, damages, remaining_range, gravity, fuse_remaining, blast, resting }` (`damages`: typed parts, [damage types](damage-types.md); the rest: [hazards](hazards.md#area-missiles-blast-parameters-on-missile)) |

`CoreStats` gains `health` (must be a resource). Resistances are data: each damage type names its resisting attributes ([damage types](damage-types.md)).

## Attacks

A player's category buttons (`use_category`) or an AI `ActionRequest` (`use_held_accessory`) go through `mythic_accessories::use_accessory` (life, body, cooldown and cost checks, payment, cooldown start). On `Used`, the sim looks up the effect kind and pushes `SimEvent::Activated { character, accessory, kind }`, then `attacks::dispatch`:

- **Aim.** Players: `look_aim(body.pose)` (eye, yaw and reported pitch). AI: `aim_at(body.pose, target body + TORSO_HEIGHT)`.
- **Melee** `{ damages, range, arc }`: without an `arc`, queues `Sphere { center: eye + aim·range/2, radius: range/2 }`; with one (a horizontal slash, e.g. the sword's 120°), queues `Sphere { center: eye, radius: range }` and records a `Sector` (eye XY, the aim's horizontal heading, `arc/2`). Either excludes the attacker's body, with `Purpose::Melee { attacker, damages, sector }`. An aim with no horizontal heading (straight up/down) slashes all round.
- **Missile** `{ damages, speed, range }`: `launch` at the eye with `velocity = aim · speed`; the missile carries the typed parts to impact.

Each step `missiles::advance`:
1. drops missiles whose `remaining_range` is spent (their last segment has been resolved);
2. moves each missile `min(speed·dt, remaining_range)` and queues `Ray { from, to }` over the swept segment, excluding the owner's body, with `Purpose::MissileSegment(id)`.

Missiles are points: there is no radius. The presentation sphere is cosmetic.

## Resolving hits

At the start of each step, `attacks::resolve` matches the stored results to last step's pending purposes:

- **Missile segment**: the first result removes the missile, pushes `MissileImpact { point, accessory }` (the firing accessory definition), and damages the hit body's character if it is a living body. A world hit does no damage. No result: the missile flies on.
- **Blast missile segment**: a body hit detonates at the hit; a world hit rests the missile there while its fuse lasts, else detonates ([hazards](hazards.md)).
- **Aimed zone** (`Purpose::PlaceZone`): the zone is placed at the first hit, or at the ray's end with no result.
- **Raycast effect** (`Purpose::Raycast`): the first result, if it is a living body, receives the used recipient effect when it meets the effect's conditions, and pushes `Affected` ([recipients](accessories.md#recipients-and-conditions)). It does no damage. A world hit, or no result, does nothing.
- **Melee**: every distinct living body hit is damaged once; with a sector, only bodies whose capsule circle (`BODY_RADIUS` 0.35 m around the body's current XY) reaches into the wedge (`Sector::reaches`).
- **Wounds**: an attack hit that deals damage (`DamageOutcome::Dealt`) also pushes `Wounded { target, point, direction }` after its `Damaged` (and any `Died`), for the blood effect. Missile: the impact point, along the missile's velocity. Melee: the torso surface facing the attacker (`TORSO_HEIGHT` up, `BODY_RADIUS` toward the attacker), travelling horizontally from the attacker's body to the target (the target's back-to-front facing if the attacker has no body). Damage that is not an attack hit (`queue_damage` / debug, and future minor sources) emits only `Damaged`: wounds are opt-in per damage path, not implied by `apply_damage`.
- Results naming no pending query are counted in `StepSummary.unknown_results` (a host desync, skipped; hosts should report it).
- Pending purposes always clear: a host that never answers simply makes missiles fly out their range and melee miss.

## Damage

`apply_damage(world, defs, target, damages: &DamageParts, source, events) -> Result<DamageOutcome, SimError>`. A blow is 1 to 4 typed parts; the types and their resistances are data ([damage types](damage-types.md)).

1. `Ignored` when the target is dead or `!can_harm(source, target)`: self, or an ally (`mythic_accessories::relation`: same or allied faction, or master-linked, as a summon and its master are; [summons](summons.md)). A `None` source (debug, environment) harms anyone.
2. Each part is reduced by its type's resisting attributes: `amount × Π (1 − min(r, 100) / 100)`, floored at 0. Untyped parts are not resisted. `Ignored` when the total is ≤ 0.
3. `mythic_characters::stat_ops::modify_resource(health, −total)` (clamped at 0), once per blow. Pushes one `Damaged { target, source, damage_type, amount }` per part that removed health; when health bottoms out, the parts share the clamped total in proportion.
4. `previous > 0 && current ≤ 0` calls `life::kill`, which returns `Dealt { amount, killed: true }`.

## Death, corpses, respawn

`kill`:
- `Life::Dead { respawn_in: Some(PLAYER_RESPAWN_DELAY = 3 s) }` when a player plays the character and has a spawn; otherwise `None`.
- The current body becomes a corpse (`corpse = Some(CORPSE_LIFETIME = 5 s)`). Its controller keeps possessing it (the camera stays).
- Pushes `Died { character, body, killer }`.

While dead or a corpse:
- `use_accessory` reports `Unmet::DEAD`.
- `mythic_accessories::update_character` still expires durations and counts cooldowns but skips tick effects (no regeneration).
- `build_commands` gives corpses an idle intent (they still fall).
- AI: corpses are not observed, do not think and have no crowd agent.

`life::update(dt)` each step (before accessories):
1. Counts down respawn timers and calls `respawn` for those due:
   - refill every bounded resource to its max, set `Alive`;
   - detach the corpse (`character.body = None`; the corpse keeps `Body.character` for presentation);
   - `spawn_body` at `Player.spawn`, `possess` with the player's controller;
   - push `BodySpawned { body, character, pose }`.
2. Counts down corpse timers and `despawn_body`s the expired, pushing `BodyRemoved { body }`. A summon's corpse takes its character and AI controller with it (`lifecycle::remove_character`; [summons](summons.md)).

`mythic_characters::lifecycle::despawn_body` clears `character.body` only if it still points at that body, so removing an old corpse never unlinks the respawned body.

## Step order

`Sim::step`:
1. clear events; `attacks::resolve` (last step's results), then placing resolved summons and obstacles ([summons](summons.md)); queued debug damage
2. apply body reports
3. `life::update`
4. `accessories::update_all_due`, then due periodic damage (`damage::apply_due`), then `zones::update` ([hazards](hazards.md)), then `summons::update` (summon lifetimes and dismissal, obstacles)
5. player category activations (dispatching attacks)
6. AI (`update_ai`; thinks may emit `ActionRequest`s), then AI activations
7. `missiles::advance` (gravity, fuses, resting, range-spent detonations)
8. intents and locomotion → commands
9. store this step's queries and pending purposes

## Views and events (host)

- `Sim::events()`: `SimEvent`s from the last step, including `Affected { source, target, accessory }` when a recipient effect lands.
- `Sim::missiles()`, `Sim::zones()` ([hazards](hazards.md)), `Sim::obstacles()` ([summons](summons.md)).
- `Sim::queries()`.
- `Sim::player_view(player) -> Option<PlayerView>`: `{ character, health, health_max, stamina, stamina_max, alive, respawn_in, categories[8] { definition, cooldown fraction }, category_count, wielded (definition index), hidden }`. `Sim::is_hidden(character)` tells whether any character holds a [`hidden` status](statuses.md). The cooldown fraction is the largest `remaining / cooldown` over the category's active accessory's activated effects ([action categories](action-categories.md#views)).
- `Sim::queue_damage(character, amount)`: sourceless, untyped damage at the next step start (automation and debug).
- `Sim::debug_add_accessory(character, definition_id, duration)`: give a character an accessory (e.g. a [status](statuses.md) such as `hidden`) at the next step start, as an `add_accessory` effect would; unknown ids or characters fail at once. C ABI `mythic_sim_debug_add_accessory` (duration ≤ 0: until removed). Automation and debug.

Through the C ABI (`include/mythic.h`), hosts present per definition:

- `mythic_sim_body_view` (`MythicBodyView`: character, alive, corpse, health, hidden, `definition_index`) and `BODY_SPAWNED` (`detail` = the character's definition index, `MYTHIC_NO_DEFINITION` when unknown) name the character definition; `mythic_sim_character_definition_id` maps the index to its id (e.g. `"wanderer"`), as `mythic_sim_accessory_definition_id` does for accessories.
- `Activated { character, accessory, definition, kind }`: the used accessory's instance and definition. `MYTHIC_EVENT_ACTIVATED` carries the definition index in `other_id`, the user's body in `body_id` and the kind in `detail`.
- Each missile carries the accessory definition that fired it (`Missile.accessory`, set by `attacks::dispatch`): `MythicMissileView.accessory_index` (-1 for none), and `detail` of `MYTHIC_EVENT_MISSILE_IMPACT` and `MYTHIC_EVENT_EXPLODED` (`MYTHIC_NO_DEFINITION` for none).

## Testing

Unit tests (`cargo test -p mythic_combat -p mythic_ai -p mythic_sim`; the whole-step tests use fixture characters from a snapshot of Marloth's `data/`):

- `mythic_combat::damage`: damage and kill once; resistances per type (reduction, vulnerability, immunity, multiplying, untyped unresisted); per-part events and the shared clamped total; self and ally immunity ([damage types](damage-types.md#testing))
- `mythic_combat::life`: AI corpse removal (stays dead), player respawn at spawn with full resources while the corpse lingers then goes
- `mythic_combat::missiles`: flight, range cap, ray per step excluding the owner
- `mythic_sim` `step_tests` (whole steps, with a stand-in physics service answering against body capsules and an optional wall):
  - sword swing damages an enemy in front on the next step, misses behind, respects cooldown
  - the sword slash strikes both sides of its 120° arc but not beside, behind or beyond reach
  - a held primary reactivates the step its cooldown ends
  - a sword hit wounds on the torso surface facing the attacker, along the swing; a missile hit wounds at its impact along its flight; sourceless damage does not wound
  - missiles hit and kill, carrying the accessory that fired them to the missile view and the impact; walls stop them without damage; unanswered missiles expire at their range
  - unknown results are counted
  - a dead player idles and cannot act, then respawns at its spawn
  - debug accessories land the next step and expire after their duration
  - `player_view` categories, wielded accessory and cooldowns
  - the wanderer closes in and claws; the spitter spits from afar and claws up close; AI ignores the dead
- `mythic_combat::services`: `Sector::reaches` inside the angle, outside unless the radius reaches in, full circle
- `mythic_ai::actuation`: weapon choice by range and readiness; an attacker in range requests its weapon
