# Summons and obstacles

Two accessory effects that put something new into the world in front of their user:
- a **summon**: an AI character serving the user as its master, for a lifetime
- an **obstacle**: a timed box that the host stands in the world as a collider

They're a best-of CompuQuest Kotlin (`summon` with `spawnsCharacter` / `spawnsScene`, the `master` relationship, pets roaming near their master) and Marloth Unreal (`USummonEffect`'s yaw-only `inFront` placement `range` m ahead, `UCompanionEffect`'s inherited faction).

Related:
- [accessories](accessories.md): kinds, triggers, recipients
- [combat](combat.md): harm rules, death and corpses
- [ai](ai.md): the anchored roam
- [world and characters](world-and-characters.md): `master`, `lifetime`, character removal
- [navigation](navigation.md): obstacles don't carve the navmesh yet

Code:
- `mythic_combat::summons`: dispatch, placement, summoning, dismissal
- `mythic_characters::lifecycle::remove_character`
- `mythic_accessories::{relation, master_linked}`
- `mythic_ai::decision` (anchored roam)

## The effects

```json
{ "trigger": "primary", "kind": "summon",   "character": "fox", "duration": 19, "range": 1.6 }
{ "trigger": "primary", "kind": "obstacle", "size": [4.4, 1.7, 0.2], "duration": 5, "range": 1.6 }
```

| Field | Meaning |
|---|---|
| `character` (`summon`) | The character definition summoned. Summon effects may name characters declared anywhere in the `characters` document |
| `size` (`obstacle`) | Width, height and depth, m, all positive. Width runs across the user's facing, depth along it |
| `duration` | Seconds it lasts, positive. Skill-scaled like other durations when the effect names `skills`; scaled to nothing, nothing is placed |
| `range` | How far in front of the user it goes, m |

Both take the primary or secondary trigger only, with the usual `cost` and `cooldown`. Neither takes a recipient or conditions.

## Placement: in front of the user

1. On use, a ray goes out along the user's **yaw only** (pitch ignored, as in Unreal) from torso height, for `range` plus a clearance: a body's radius for a summon, half the depth for an obstacle (`Purpose::Place`).
2. Next step it resolves (`summons::resolve`): `range` m ahead, or short of the first hit by the clearance, so nothing appears through a wall or inside a body. Never behind the user.
3. The sim snaps that point to the ground: the nearest navmesh point within 0.5 m sideways and 2 m up or down. Off the navmesh, or without one, the point stays at the user's feet height.
4. The summon or obstacle faces the user's yaw. Nothing is placed if the user has died or gone meanwhile; the cost and cooldown were spent at use.

## Summons

**Summoning** (`summons::place`):
- creates a character of the definition
- sets its **master** to the user and copies the user's faction (Unreal's companion)
- sets its **lifetime** to the duration
- spawns its body at the placement, then gives it an AI controller
- emits `BodySpawned`, as a player respawn does: hosts present it with their body scene

A summon is an ordinary AI character of its definition: its profile, combat and perception are unchanged.

**Allegiance.** Master-linked characters are **allies** whatever their factions: a character and its master, and summons of the same master (`master_linked`). `mythic_accessories::relation` applies the rule, so it reaches both effect conditions and the harm rule (`can_harm`): an unaligned summoner and its pets can't hurt each other. Others relate to a summon through its copied faction, so the master's enemies are the summon's.

**Kills** are credited to whoever dealt the blow: `Died.killer` names the summon, not its master, as in Kotlin.

**Lifetime and dismissal** (`summons::update`, after zones):
- A living summon's lifetime counts down; a dead one's waits.
- When it runs out, the summon is **dismissed** (Kotlin deleted the entity): its body goes (`BodyRemoved`, no `Died`), and its character and AI controller are removed from the world (`lifecycle::remove_character`).
- A summon that dies leaves a corpse like any AI. When the corpse expires (`life::update`), its character and controller go with it, so summons never pile up.
- Only summons are removed; other characters persist (see [world and characters](world-and-characters.md)). Records naming a removed character keep working: zones it placed stay inert until they expire, statuses it applied keep their (now unknown) source, and every lookup tolerates a missing character. Ids are never reused.

There is no cap on summons, and nothing happens to them when their master dies, as in both predecessors: recasts stack, limited by the cooldown.

**Roaming near the master** (Kotlin `getAnchoredRoaming`): a character whose master is alive and embodied picks each roam destination 2–10 m from the master in a random direction, snapped to the navmesh, instead of anywhere within 70 m (`Observer.master`; see [ai](ai.md)). It fights what it sees as any combatant does. AI minds cast summons in combat when no weapon is ready in reach ([ai](ai.md#abilities)); the summon appears in front of the caster along its yaw.

## Obstacles

Placing one adds an `Obstacle { id, owner, accessory, effect, position, yaw, size, remaining }` to `World.obstacles`. The position is the middle of its base, on the ground. It counts down each step and goes when its time runs out.

The sim has no colliders: hosts mirror the view as a solid box for as long as it is listed (mythic-godot `sync_obstacles`). Through the host's physics, bodies collide with it, and rays and missiles hit it as world, placement rays included.

**It doesn't carve the navmesh yet.** AI paths ignore it, and crowd steering and collision slide them along it, as Kotlin's ice wall did. Navmesh obstacles are a planned later step (porting gap C12).

Hosts read obstacles through `Sim::obstacles()` / the C ABI's `mythic_sim_obstacles` (`MythicObstacleView { obstacle_id, owner_id, accessory_index, x, y, z, yaw, width, height, depth, remaining }`). `mythic_sim_accessory_definition_id` maps `accessory_index` to the accessory id, for choosing how it looks.

## Step order

These run inside the sim step ([combat](combat.md#step-order)):
1. hit resolution, then placing the resolved summons and obstacles (ground-snapped)
2. life (corpses, including summon corpses taking their records), accessories, periodic damage, zones, then summon lifetimes and obstacles
3. activations (which queue placement rays)

## Kotlin and Unreal mapping

| Origin | Here |
|---|---|
| Kotlin `summon` + `spawnsCharacter` (fox 19 s, squid 14 s) | `summon` with `character`, `duration` |
| Kotlin `summon` + `spawnsScene` (the ice wall) | `obstacle` with `size`; the host picks the scene per accessory |
| Kotlin `recipient = inFront` (1.6 m along the tool, pitch included) / Unreal `inFront` (`range` m, yaw only, `alignWithFloor`) | `range` m along the yaw, clipped by a ray, snapped to the navmesh |
| Kotlin `RelationshipType.master` (groups inherited through the master) / Unreal companion `factionName` | `master`, the copied faction, and master-linked allies |
| Kotlin summon timer (deletes the entity) | `lifetime` and dismissal |
| Kotlin `getAnchoredRoaming` (2–10 m around the master) | The anchored roam |
| Kotlin ice wall `StaticBody` (4.4 × 1.7 × 0.2 m, no navmesh effect) | The host's collider; navmesh carving later |

**The Kotlin content as Mythic data**, for the port:
- `summon_fox`: `summon` `fox`, duration 19, range 1.6, cooldown 5
- `summon_squid`: `summon` `squid`, duration 14, range 1.6, cooldown 5
- `summon_ice_wall`: `obstacle`, size [4.4, 1.7, 0.2], duration 5, range 1.6, cooldown 7

Kotlin's proficiencies on these did nothing to their lifetimes, so they leave `skills` off.

## Not yet

- Obstacles carving the navmesh (porting gap C12).
- AI placing obstacles (Kotlin's AI never cast the ice wall).
- A cap on summons, or dismissing them when their master dies.
- Kill credit to the master.
- Presentation per definition (summons share the host's body scene) and summon or dismissal effects.

## Testing

- **`mythic_definitions`:** `summons_and_obstacles_parse`, `invalid_summon_data_fails_with_context`
- **`mythic_characters`:**
  - `lifecycle`: `remove_character_takes_its_bodies_and_ai_controller`
  - `tests/accessories.rs`: `skills_scale_summon_and_obstacle_durations`
- **`mythic_combat::summons`:** placement ray resolution (`a_miss_places_at_range_at_feet_height`, `a_hit_pulls_back_by_the_clearance_and_never_behind_the_user`)
- **`mythic_ai::decision`:** `a_character_with_a_master_roams_near_it`
- **`mythic_sim`:**
  - `sim`: `a_summon_roams_near_its_master`, `placements_snap_to_the_navmesh_floor`
  - `step_tests`:
    - `a_summon_appears_in_front_of_its_master_and_serves_it`
    - `a_wall_in_the_way_clips_where_a_summon_appears`
    - `summons_are_dismissed_when_their_lifetime_ends`
    - `a_dead_summon_waits_out_its_corpse_then_takes_its_records_with_it`
    - `master_linked_characters_never_harm_each_other`
    - `dismissing_a_summon_leaves_what_it_owned_inert`
    - `obstacles_stand_in_front_facing_their_user_then_expire`
    - `an_obstacle_stops_short_of_a_wall_by_half_its_depth`
- **`mythic_ffi`:** `obstacles_view_reports_each_obstacle`
