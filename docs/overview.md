# Mythic overview

## What Mythic is

**Mythic** is a suite of focused libraries that add high-level game functionality on top of an existing game engine: seeded randomness, math, distribution helpers, data-defined stats and resources, and future utilities in the same spirit. They are engine-agnostic, and each host decides how to bind them to its engine.

## Direction

Mythic is expanding from a thin set of general utilities into a specialized, high-level **game engine layer for 3D first-person ARPGs**, sitting between the host engine (Godot) and each game.

- **Two games, one core.** Marloth Rogue and CompuQuest have the same core gameplay and differ mainly in setting and content. The shared core lives here; each game repo keeps its setting, content, and the glue specific to it.
- **Source of the core.** Most of Marloth Rogue's game code (`marloth_sim` and the other crates under its `native/`) is expected to move here over time, as genre-level crates. CompuQuest is built on those crates rather than on a copy of Marloth's code.
- **Still engine-agnostic.** The crates keep to Rust with no engine APIs. Where shared Godot-side glue (GDExtension, scenes) should live is not decided yet; today it stays in each game.
- **Same crate policy.** Moved code is split into focused crates by concern, with no umbrella or facade crate, and anything setting-specific stays behind as data or game code.
- **First move (done).** Marloth Rogue's Godot-independent Rust crates came over as `mythic_nav` and `mythic_sim`. `mythic_sim` moved whole, as a transitional single crate: its modules depend on each other in cycles, so splitting it (for example world records, combat, AI, accessories) needs a design pass of its own. Marloth's `marloth_automation` and `marloth_ffi` stayed, because they are bound to Godot (playbooks drive Godot through a callback table, and the C ABI serves the GDExtension). Marloth Rogue's feature docs still describe the sim (`docs/technical/features/`); the code links to them.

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
| `mythic_math` | MythicSimulation | `Vector2i`, `Vector3i`, `Vector2`, `Vector3` (`f32`) |
| `mythic_dice` | MythicSimulation | `Dice`, `get_static_dice`, `psuedorandom` (`StdRng`, not bit-identical to C++ `std::mt19937`) |
| `mythic_distribution` | MythicSimulation | `shuffle_vec`, `select_many_ordered` (depends on `mythic_dice`) |
| `mythic_nav` | — (Marloth Rogue `marloth_nav`) | Upstream recastnavigation (Recast, Detour, DetourCrowd) compiled from `RECAST_ROOT` by `cc`, behind a thin C shim. Safe sim-space (right-handed Z-up) `NavMesh` and crowd; `to_recast` / `from_recast` convert to Recast's Y-up. |
| `mythic_sim` | — (Marloth Rogue `marloth_sim`) | The ARPG simulation: plain-data records in a `World` (players, characters, bodies, controllers), possession, locomotion, accessories, combat (attacks, missiles, damage, death and respawn), factions, AI (knowledge, decision, actuation, steering) and the navigation resource, with definitions loaded from host-supplied JSON. Hit detection is asked of the host through `services`. Tests use a fixture snapshot of Marloth's data (`fixtures/marloth/`). **Transitional:** one crate until it is split by concern (see [Direction](#direction)). |
| `mythic_resourceful` | Resourceful | `StatRegistry` built from caller data. Attributes are unbounded. Resources are clamped to `[0, max]`, where max is an attribute or absent. Each owner has a `StatBlock`. Modifiers combine as a pure fold, `(base + Σ add) × (1 + Σ percent / 100)`. Also `modify_resource`/`set_resource` returning `ResourceChange`, and atomic `can_pay`/`pay`. All values are `f64`, and NaN/∞ are rejected. No serde, no game stat names. |

The inline/fixed SmallVector containers from the C++ code are **not** reimplemented. Callers use `Vec` or arrays unless size semantics prove load-bearing.

### Consumers

| Repo | Uses |
|------|------|
| margen | `mythic_math`, `mythic_dice`, `mythic_distribution` (generation pipeline, `margen_ffi`) |
| marloth | `mythic_sim` (through `marloth_ffi`, its C ABI for Godot), which brings `mythic_nav` and `mythic_resourceful` |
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
