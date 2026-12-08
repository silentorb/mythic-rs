# Agent notes — mythic-rs

## Project

**Mythic** is a suite of focused, engine-agnostic **Rust** libraries that add high-level game functionality on top of existing game engines. This repo has no Godot or Unreal APIs. Its one C ABI is **`mythic_ffi`** (`include/mythic.h`): engine-neutral plain structs and bulk arrays in right-handed Z-up, which engine hosts consume the way margen-godot consumes margen's `margen_ffi`. The Godot host is the sibling **mythic-godot** (a C++ library of Godot-side systems that games compile into their extension).

The name dates back to the author's earlier, self-built game engines. See [docs/overview.md](docs/overview.md).

**Feature contracts** for the gameplay crates are in [docs/features/](docs/features/README.md): skim its trigger rows, then read only the matching doc. Update the contract in the same change as the code it describes.

**Direction:** Mythic is growing from a thin set of general utilities into a specialized, high-level game engine layer for **3D first-person ARPGs**. Marloth Rogue and CompuQuest share the same core gameplay and differ mainly in setting and content, so most of Marloth Rogue's game code (its simulation already has: `marloth_sim` became the gameplay crates below) is expected to move here, and both games build on it. See [Direction](docs/overview.md#direction).

| Crate | Role |
|-------|------|
| `mythic_math` | Integer and `f32` vectors |
| `mythic_dice` | Seeded RNG (`Dice`), `psuedorandom` |
| `mythic_distribution` | `shuffle_vec`, `select_many_ordered` over `Dice` |
| `mythic_resourceful` | Attributes, bounded resources, modifier fold, payment (`f64`) |
| `mythic_nav` | Upstream Recast/Detour/DetourCrowd (C++ from `RECAST_ROOT`, built by `cc`) behind a thin C shim; sim-space (Z-up) navmesh + crowd |
| `mythic_ids` | Plain-data entity ids (`PlayerId`, `CharacterId`, `BodyId`, …) and their counters |
| `mythic_data` | Named JSON data documents a host supplies, and the contextual `DefinitionError` |
| `mythic_factions` | Factions and relationships, loaded from a data document |
| `mythic_ai` | AI minds: perception, goals, actuation, timers, think scheduling; `AiProfile` |
| `mythic_definitions` | The loaded definition set: stats, characters, accessory definitions (`accessories`), loadout size; Marloth test fixtures behind the `fixtures` feature |
| `mythic_world` | The plain-data `World`: players, characters, bodies, controllers, missiles; `events`, `error` |
| `mythic_accessories` | Accessory runtime: add, tick, use, expire, equip |
| `mythic_characters` | Character rules: lifecycle, possession, stat ops, locomotion, intent, steering |
| `mythic_combat` | Attacks, missiles, damage, death and respawn; the host physics-query protocol (`services`) |
| `mythic_sim` | The step pipeline composing the above, the navigation resource, and the host-facing views (`Sim`, snapshots) |
| `mythic_ffi` | The C ABI over `mythic_sim` and the gameplay crates (`include/mythic.h`, hand-written; cdylib `mythic_ffi`): records setup, the bulk step, physics services, events and views, navigation |

The gameplay crates (from `mythic_ids` to `mythic_sim`) came from Marloth Rogue's `marloth_sim`, and `mythic_ffi` from its `marloth_ffi`. They form a one-way stack in the order listed: each depends only on crates above it.

## Consumers

Sibling repos take Cargo **path** dependencies on `../mythic-rs/crates/<crate>`:

- **margen**: world generation (`mythic_math`, `mythic_dice`, `mythic_distribution`)
- **mythic-godot**: its C++ systems call `include/mythic.h`
- **marloth**: its extension build compiles and ships `mythic_ffi` (and its `native/` tests use `mythic_data`, `mythic_definitions`, `mythic_factions` to check the game's data)
- **compuquest-godot** (planned): built on the same core as marloth

Changing a public API here can break them. Before declaring work done, run `cargo test` here **and** in each consumer whose dependencies you touched (margen: `cargo test`; marloth: `cargo test` in `native/`, and for changes to the gameplay crates, `mythic_nav` or `mythic_ffi` also its functional tests and Windows build, as its workspace says). A `mythic.h` / `mythic_ffi` change reaches mythic-godot and every game in the same change.

## Conventions

- **Rust style:** [docs/rust-style.md](docs/rust-style.md): plain data, free functions, flat steps, `Result` for expected failures.
- **Crate policy:** many small crates. Each Unreal module becomes at least one crate, and catch-alls such as MythicSimulation are split by concern. **Forbidden:** umbrella or facade crates (`mythic`, `mythic_simulation`). No re-exports of other crates' items. `mythic_sim` is the composition layer (step order, views): put new systems in their own crate, or the existing crate for that concern, never into `mythic_sim`. Keep the gameplay stack one-way; a needed back-reference means a type is in the wrong crate.
- **Genre-specific, game-agnostic:** core first-person ARPG gameplay (the rules and systems both games share) belongs here. Setting and content don't: no game-specific names, data or tuning. Callers provide definitions as data, and each game repo keeps only what is specific to its setting and content.
- **Numbers:** prefer `f64` for game quantities (stats, resources, rates). Don't add integer fixed-point.
- **Dependencies:** declare third-party versions and inter-crate paths (only for crates something here depends on) in the root `[workspace.dependencies]`, and use `{ workspace = true }` in crates. Keep third-party dependencies minimal.
- **Coordinates:** spatial helpers assume **right-handed Z-up** (+X right, +Y north/forward, +Z up), the same as margen. Hosts convert at their boundary (for Godot, mythic-godot).
- **C ABI:** only in `mythic_ffi`, engine-neutral: no engine names, types or conventions cross it. Keep `include/mythic.h` and `crates/mythic_ffi` in step, and prefer bulk calls (input frames, report/command arrays, query/result arrays, event arrays) over chatty per-field calls.
- **Compose, don't extend:** Mythic is a library of harmonious systems, not a framework; integration happens at the surface (the host and the game), and interfaces are kept for heterogeneous lists and fringe cases (mythic-godot [design](../mythic-godot/docs/design.md)).
- **Line endings:** Unix (LF). See [`.gitattributes`](.gitattributes) and [`.editorconfig`](.editorconfig).

## Unreal reference policy

The Unreal **Mythic** plugins (in the marloth workspace: `unreal-marloth-plugins`, read-only) are a **behavioral reference**, not a template. Preserve what the feature does, and use idiomatic Rust for how it does it. Read them only when the task is porting from them.

## Build

```bash
cargo test
```

mythic-rs has its own toolchain image, [`docker/mythic-rs/`](docker/mythic-rs/Dockerfile) (stable Rust with clippy and rustfmt, nothing engine- or game-specific). In silentorb-workbench it runs as the `mythic-rs` service: `scripts/run -C ../mythic-rs mythic-rs cargo test` (from the workbench root). That, plus a clean `cargo clippy --all-targets`, is this repo's full verify; consumers then verify in their own images (margen and marloth: `cargo test` in `marloth-godot`). The service builds into a volume (`CARGO_TARGET_DIR`), not `target/`.
