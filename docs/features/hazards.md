# Hazards: damage over time, zones and area missiles

Three data-driven mechanisms for harm that isn't a single instant blow. Each takes the better half of CompuQuest Kotlin and Marloth Unreal.

Related:
- [statuses](statuses.md): burning is a status accessory
- [accessories](accessories.md): kinds, triggers, recipients, conditions
- [combat](combat.md): attacks, missiles, damage and harm rules
- [damage types](damage-types.md)

Code:
- `mythic_accessories`: `update_all_due`, `DueDamage`, `add_sourced`
- `mythic_combat`: `damage::apply_due`, `zones`, `missiles`

## Damage over time: tick `damage`

```json
{ "id": "burning", "tags": ["burning"],
  "effects": [ { "trigger": "tick", "kind": "damage", "damages": [ { "type": "fire", "amount": 4 } ], "interval": 1 } ] }
```

- **Timing.** Each held instance has its own timer: the effect's cooldown slot, started at `interval` when the accessory is added. Each time the timer passes 0, one hit is **due**, and the timer is reset by adding `interval`, so remainders carry over (Unreal `UPeriodicApplication`). The first hit comes one interval after the status is gained. The dead take no ticks, and their timers wait.
- **Damage.** Due hits go through `apply_damage` (`combat::damage::apply_due`): typed parts, resistances, `Damaged` events, and death. They don't wound.
- **Attribution.** Every held accessory records **who applied it**: `Accessory.source`, set when another character's effect or zone adds it, and `None` when it's self-applied or environmental. An `extend` duplicate takes the newer source.
  - Periodic damage is credited to that source and follows the harm rules: burning applied by an ally does nothing, and sourceless burning hurts anyone.
  - This fixes Kotlin's burning, which dealt 0 (no `damages`) and credited the victim.
- Tick `damage` isn't skill-scaled. Validation requires `damages` and a positive `interval`, on the `tick` trigger only.

## Hazard zones: the `zone` effect

```json
{ "trigger": "primary", "kind": "zone", "radius": 3, "duration": 4, "status": "burning", "refresh": 0.5,
  "place": "target", "conditions": [ { "kind": "relationship", "is": ["enemy", "neutral"] } ] }
```

Using it places a **zone** (`World.zones`, owned by the user) of `radius` m for `duration` s.

**`place`:**

| `place` | Where |
|---|---|
| `self` (default) | The user's feet, at once |
| `aim` (needs `range`) | Where a ray along the aim within `range` first hits (a wall, a body), or the ray's end on a miss. It resolves next step (`Purpose::PlaceZone`). |
| `target` | The AI user's chosen target's feet, at once. Without a target nothing is placed, but the cost is spent. AI minds cast such zones at their attack target whenever ready ([ai](ai.md#abilities)). |

**Every step** (`combat::zones::update`, after periodic damage):
1. Zones count down; the expired go.
2. Each zone re-adds its `status` accessory for `refresh` s to every living character with a body within `radius` (feet distance, no line of sight). Only characters meeting the effect's `conditions`, judged from the owner, are affected. The added status's source is the owner.

With the status's default `on_duplicate: extend`, standing in the zone keeps one instance topped up, and it lingers `refresh` s after leaving or after the zone ends. This is Unreal's `UAuraEffect` refresh applied to Kotlin's fire ring, and it fixes Kotlin's ring, which stacked a new permanent burning every frame. A zone can apply any status: a heal-over-time for allies, a slow, or cover.

Hosts read zones through `Sim::zones()` / the C ABI's `mythic_sim_zones` (`MythicZoneView { zone_id, owner_id, accessory_index, x, y, z, radius, remaining }`; `accessory_index` is the placing accessory definition, for choosing how it looks).

## Area missiles: blast parameters on `missile`

```json
{ "trigger": "primary", "kind": "missile", "damages": [ { "type": "fire", "amount": 30 }, { "type": "physical", "amount": 30 } ],
  "speed": 30, "range": 40, "pitch": 36, "gravity": 98, "fuse": 1.5, "blast_radius": 5, "falloff": 0.8 }
```

| Field | Effect |
|---|---|
| `pitch` (degrees in [-90, 90], default 0) | Raises the launch elevation above the aim, keeping the heading |
| `gravity` (m/s² ≥ 0, default 0) | Each step the missile falls by `gravity × dt`, then sweeps its segment (one ray), so it arcs |
| `blast_radius` (m) | It **detonates** instead of hitting one body |
| `fuse` (s, needs a blast) | Detonates when the fuse runs out, wherever it is. On hitting level geometry first, it **rests** there (no bounce) until then |
| `falloff` (0–1, default 1, needs a blast) | The fraction dealt at the edge: each body takes `falloff^(distance / radius)` of the damage |

**When it detonates:** on hitting a living body, when its fuse runs out, or when its range is spent. With no fuse it detonates on any impact, level geometry included. Missiles without `blast_radius` behave exactly as before: one body, damage, wound.

**The blast** (`missiles::detonate`):
1. Emits `Exploded { source, point, radius, accessory }` (C ABI `MYTHIC_EVENT_EXPLODED`, the firing accessory definition in `detail`).
2. Every living character whose torso (`TORSO_HEIGHT` above the feet) is within the radius takes the scaled damage through `apply_damage`, with the owner as source. Under Mythic's harm rules that is never the thrower or its allies, unlike Kotlin, where grenades hurt everyone.
3. Each body hurt is wounded at its torso, along the direction away from the blast.

There's no line-of-sight check, as in Kotlin and Unreal.

## Step order

These run inside the sim step ([combat](combat.md#step-order)):
1. accessories, then periodic damage, then zones
2. activations (which place zones)
3. missile flight (fuses, rests, range-spent detonations)
4. next step: hit resolution (body or impact detonations, rests, aimed zone placement)

## Kotlin and Unreal mapping

| Origin | Here |
|---|---|
| Kotlin `burning` (passive damage, global per-second step; dealt 0, self-credited) | Tick `damage` with its own interval, sourced |
| Unreal `UPeriodicApplication` (frequency accumulator) | The per-instance interval timer with remainder carry |
| Kotlin `FireRing` (radius 3, 4 s, summoned at the AI target, permanent burning each frame) | `zone` with `place: target` and refreshed status |
| Unreal `UAuraEffect` (re-adds a 0.1 s status each tick) | `refresh` |
| Kotlin grenade/mortar (RigidBody, gravity scale 10, 30–36° up, bounce, 1.5 s fuse, `0.8^(d/r)` over 5/3 m, hits everyone) | `pitch`, `gravity`, `fuse` with rest instead of bounce, `blast_radius`, `falloff`, under harm rules |
| Unreal `UProjectile` (straight, homing) | Missiles (homing not ported) |

**The Kotlin content as Mythic data**, for the port:
- `burning`: as above (fire 4 every 1 s)
- fire ring: `zone` radius 3, duration 4, status `burning`, refresh 0.5, `place: target`, cooldown 8
- grenade: as above
- mortar: fire 10 + physical 10, speed 40, pitch 30, gravity 98, fuse 1.5, blast 3, falloff 0.8

## Not yet

- True bounces (they need hit normals in the physics protocol).
- Line of sight for blasts and zones.
- Homing missiles.
- The AI accounting for arcs when choosing weapons.
- Presentation (explosion and zone scenes).

## Testing

- **`mythic_definitions`:**
  - `periodic_damage_zones_and_area_missiles_parse`
  - `invalid_hazard_data_fails_with_context`
- **`mythic_characters/tests/accessories.rs`:**
  - `periodic_damage_comes_due_each_interval_per_instance`: remainder carry, separate timers, sources, the dead
  - `an_extended_status_takes_its_newest_source`
- **`mythic_combat::missiles`:**
  - straight flight and range
  - `pitch_raises_the_aim_and_gravity_bends_the_flight`
- **`mythic_sim` `step_tests`:**
  - `burning_deals_fire_each_second_credited_to_its_applier`: also resistance and death
  - `burning_from_an_ally_does_not_hurt`
  - `zones_keep_burning_enemies_inside_and_spare_allies`
  - `aimed_zones_land_where_the_ray_stops`
  - `grenades_arc_rest_on_the_floor_then_explode_with_falloff`
  - `a_blast_missile_hitting_a_body_explodes_at_once`
- **`mythic_ffi`:** `exploded_event_carries_source_point_and_radius`
