# mythic-rs

**Mythic** is a suite of focused Rust libraries that add high-level game functionality on top of existing game engines: seeded dice, vector math, distribution helpers, data-defined stats and resources, and more as they are ported. It is growing into a high-level engine layer for 3D first-person ARPGs, holding the core gameplay that Marloth Rogue and CompuQuest share.

The libraries are engine-agnostic. They have no Godot or Unreal APIs, and hosts call them from their own Rust code or wrap them behind a C ABI.

## Crates

| Crate | Contents |
|-------|----------|
| [`mythic_math`](crates/mythic_math) | `Vector2i`, `Vector3i`, `Vector2`, `Vector3` |
| [`mythic_dice`](crates/mythic_dice) | Seeded RNG (`Dice`) and pseudo-random helpers |
| [`mythic_distribution`](crates/mythic_distribution) | Shuffle and ordered selection over `Dice` |
| [`mythic_resourceful`](crates/mythic_resourceful) | Data-defined `f64` attributes and bounded resources with derived modifiers |
| [`mythic_nav`](crates/mythic_nav) | Recast/Detour/DetourCrowd navmesh and crowd in sim space (needs `RECAST_ROOT`) |
| [`mythic_ids`](crates/mythic_ids) | Plain-data entity ids (`PlayerId`, `CharacterId`, `BodyId`, …) and their counters |
| [`mythic_data`](crates/mythic_data) | Named JSON data documents a host supplies, and the contextual `DefinitionError` |
| [`mythic_factions`](crates/mythic_factions) | Factions and relationships, loaded from a data document |
| [`mythic_ai`](crates/mythic_ai) | AI minds: perception, goals, actuation, timers, think scheduling; `AiProfile` |
| [`mythic_definitions`](crates/mythic_definitions) | The loaded definition set: stats, characters, accessory definitions (`accessories`), loadout size; Marloth test fixtures behind the `fixtures` feature |
| [`mythic_world`](crates/mythic_world) | The plain-data `World`: players, characters, bodies, controllers, missiles; `events`, `error` |
| [`mythic_accessories`](crates/mythic_accessories) | Accessory runtime: add, tick, use, expire, equip |
| [`mythic_characters`](crates/mythic_characters) | Character rules: lifecycle, possession, stat ops, locomotion, intent, steering |
| [`mythic_combat`](crates/mythic_combat) | Attacks, missiles, damage, death and respawn; the host physics-query protocol (`services`) |
| [`mythic_sim`](crates/mythic_sim) | The step pipeline composing the above, the navigation resource, and the host-facing views (`Sim`, snapshots) |

There is no umbrella `mythic` crate. Depend on the crates you need.

## Using it

The crates are not published to crates.io. Consumers check out this repo next to their own and take path dependencies:

```toml
[workspace.dependencies]
mythic_dice = { path = "../mythic-rs/crates/mythic_dice" }
```

Current consumers: **margen** (world generation) and **marloth** (`marloth_ffi`, on `mythic_sim` and the gameplay crates).

## Build

Requires a Rust toolchain, a C++17 compiler and recastnavigation sources at `RECAST_ROOT` (for `mythic_nav`), or use the repo's own image in [`docker/mythic-rs/`](docker/mythic-rs/Dockerfile), which has all three.

```bash
cargo test
```

## Docs

- [docs/overview.md](docs/overview.md): what Mythic is, its history, the crate map, and the porting plan
- [docs/features/](docs/features/README.md): feature contracts for the gameplay crates (world and characters, stats, accessories, AI, combat, locomotion, navigation, physics services)
- [docs/rust-style.md](docs/rust-style.md): Rust style for these crates
- [AGENTS.md](AGENTS.md): conventions for agents working in this repo
