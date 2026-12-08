# Mythic overview

## What Mythic is

**Mythic** is a suite of focused libraries that add high-level game functionality on top of an existing game engine: seeded randomness, math, distribution helpers, data-defined stats and resources, and future utilities in the same spirit. They are engine-agnostic, and each host decides how to bind them to its engine.

## Direction

Mythic is expanding from a thin set of general utilities into a specialized, high-level **game engine layer for 3D first-person ARPGs**, sitting between the host engine (Godot) and each game.

- **Two games, one core.** Marloth Rogue and CompuQuest have the same core gameplay and differ mainly in setting and content. The shared core lives here; each game repo keeps its setting, content, and the glue specific to it.
- **Source of the core.** Most of Marloth Rogue's game code (`marloth_sim` and the other crates under its `native/`) is expected to move here over time, as genre-level crates. CompuQuest is built on those crates rather than on a copy of Marloth's code.
- **Still engine-agnostic.** The crates keep to Rust with no engine APIs; hosts reach them through `mythic_ffi`, an engine-neutral C ABI. Shared Godot-side glue lives in the sibling **mythic-godot**: a C++ library of systems (session and step exchange, bodies, physics services, input, navigation, splitscreen, HUD, view model, automation host) that each game compiles into its own GDExtension and composes itself.
- **Libraries, not frameworks.** Mythic and mythic-godot offer systems to compose; each game writes its own frame and integration at its surface instead of extending base classes or hooks.
- **Same crate policy.** Moved code is split into focused crates by concern, with no umbrella or facade crate, and anything setting-specific stays behind as data or game code.
- **First move (done).** Marloth Rogue's Godot-independent Rust crates came over: `marloth_nav` as `mythic_nav`, and `marloth_sim`, split by concern into the gameplay crates in the [crate map](#crate-map) (`mythic_ids` … `mythic_sim`). Breaking its module cycles took five moves: `AiProfile` into `mythic_ai`, AI steering into `mythic_characters`, the `Missile` record into `mythic_world`, `SLOT_COUNT` into `mythic_definitions` (since replaced by action categories), and the data-document types into `mythic_data`. The sim's own `Vec2`/`Vec3` folded into `mythic_math`. Marloth's `marloth_automation` and `marloth_ffi` stayed at first. Their contracts are in [features/](features/README.md); Marloth Rogue's docs keep only its host side.
- **Second move (done).** The C ABI came over as `mythic_ffi` (`include/mythic.h`, formerly Marloth's `marloth_ffi` minus automation, renamed `mythic_*`), and Marloth's Godot plumbing moved to mythic-godot, including the automation host; Marloth keeps its scenes, data, playbooks and a thin composition of the systems.

## History

"Mythic" was originally the name of entire game engines. Over the years there were several Mythic implementations, each a self-built engine. When development moved to existing engines (first Unreal, now Godot), Mythic became a thinner layer of reusable game functionality that sits on top of the engine instead of replacing it.

In Unreal, that layer was the **Mythic** plugin family:

| Plugin | Modules |
|--------|---------|
| Mythic | MythicSimulation, MythicClient, Resourceful, ResourcefulClient, ResourcefulEditor |
| MythicTesting | MythicTesting |

**mythic-rs** is the Rust implementation. The crates started in the **margen** repo while world generation was being ported, and moved here so that margen and marloth can depend on them as peers.

## Crate map

Each Unreal module becomes at least one Cargo crate. **MythicSimulation** was already a catch-all, so its ported surface is split by concern. There is no `mythic` or `mythic_simulation` facade crate.

| Crate | Unreal source | Contents |
|-------|---------------|----------|
| `mythic_math` | MythicSimulation | `Vector2i`, `Vector3i`, `Vector2`, `Vector3` (`f32`), `wrap_angle`, `move_toward` |
| `mythic_dice` | MythicSimulation | `Dice`, `get_static_dice`, `psuedorandom` (`StdRng`, not bit-identical to C++ `std::mt19937`) |
| `mythic_distribution` | MythicSimulation | `shuffle_vec`, `select_many_ordered` (depends on `mythic_dice`) |
| `mythic_nav` | — (Marloth Rogue `marloth_nav`) | Upstream recastnavigation (Recast, Detour, DetourCrowd) compiled from `RECAST_ROOT` by `cc`, behind a thin C shim. Safe sim-space (right-handed Z-up) `NavMesh` and crowd; `to_recast` / `from_recast` convert to Recast's Y-up. |
| `mythic_ids` | — (Marloth Rogue `marloth_sim`) | Plain-data entity ids (`PlayerId`, `CharacterId`, `BodyId`, …) and their counters. |
| `mythic_data` | — (Marloth Rogue `marloth_sim`) | Named JSON data documents a host supplies, and the contextual `DefinitionError`. |
| `mythic_factions` | — (Marloth Rogue `marloth_sim`) | Factions and relationships, loaded from a data document. |
| `mythic_ai` | — (Marloth Rogue `marloth_sim`) | AI minds: perception, goals, actuation, timers, think scheduling; `AiProfile`. |
| `mythic_definitions` | — (Marloth Rogue `marloth_sim`) | The loaded definition set: stats, characters, accessory definitions (`accessories`), loadout size; Marloth test fixtures behind the `fixtures` feature. |
| `mythic_world` | — (Marloth Rogue `marloth_sim`) | The plain-data `World`: players, characters, bodies, controllers, missiles; `events`, `error`. |
| `mythic_accessories` | — (Marloth Rogue `marloth_sim`) | Accessory runtime: add, tick, use (by action category or directly), expire. |
| `mythic_characters` | — (Marloth Rogue `marloth_sim`) | Character rules: lifecycle, possession, stat ops, locomotion, intent, steering. |
| `mythic_combat` | — (Marloth Rogue `marloth_sim`) | Attacks, missiles, damage, death and respawn; the host physics-query protocol (`services`). |
| `mythic_sim` | — (Marloth Rogue `marloth_sim`) | The step pipeline composing the above, the navigation resource, and the host-facing views (`Sim`, snapshots). |
| `mythic_ffi` | — (Marloth Rogue `marloth_ffi`) | The engine-neutral C ABI (`include/mythic.h`) over `mythic_sim` and the gameplay crates. |
| `mythic_resourceful` | Resourceful | `StatRegistry` built from caller data. Attributes are unbounded. Resources are clamped to `[0, max]`, where max is an attribute or absent. Each owner has a `StatBlock`. Modifiers combine as a pure fold, `(base + Σ add) × (1 + Σ percent / 100)`. Also `modify_resource`/`set_resource` returning `ResourceChange`, and atomic `can_pay`/`pay`. All values are `f64`, and NaN/∞ are rejected. No serde, no game stat names. |

The inline/fixed SmallVector containers from the C++ code are **not** reimplemented. Callers use `Vec` or arrays unless size semantics prove load-bearing.

### Consumers

| Repo | Uses |
|------|------|
| margen | `mythic_math`, `mythic_dice`, `mythic_distribution` (generation pipeline, `margen_ffi`) |
| mythic-godot | `include/mythic.h` (the `mythic_ffi` C ABI), from its C++ systems |
| marloth | `mythic_ffi` (built into its extension's runtime libraries), through mythic-godot; `mythic_data`, `mythic_definitions`, `mythic_factions` in its data test |
| compuquest-godot | Planned: the same core as marloth (see [Direction](#direction)) |

## Not ported yet

New crates get added when a consumer needs them.

| Future crate | Unreal source | Notes |
|--------------|---------------|-------|
| `mythic_client` | MythicClient | Mostly UI-bound, so much of it may stay in engine hosts |
| `mythic_dotenv` | DotEnv | Engine-agnostic candidate |
| `mythic_testing` | MythicTesting | Only the engine-agnostic parts |
| — | ActorBounds, raycasting, meshes, gizmos, editor | Stay in engine integrators |

## `mythic_resourceful` port notes

Unreal's Resourceful stored an `int32` base and a percentage per attribute, mutated them in place, and broadcast `changed` delegates (`FAttribute`, `UIntValue`). The port differs on purpose:

- **`f64` everywhere.** Integer fixed-point and the accumulators that worked around it are not ported. Rates such as regen apply `rate × dt` directly.
- **Derived, not mutated.** Effective values are recomputed from base values plus the owner's modifier list (`refresh`). To remove a modifier, take it out of the list and refresh. There's no paired "undo" arithmetic to keep in sync.
- **Returned changes instead of delegates.** Resource operations return `ResourceChange { previous, current }`.
- **Resources clamp at 0** as well as at max. Unreal clamped only at max, with max 0 meaning unbounded. Here "no max" means unbounded.
- Not ported, because nothing consumes them yet: `UResourceDefinition` visualization (UI), weight, conversions, and transfers between containers.
