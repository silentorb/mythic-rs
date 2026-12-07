# Agent notes — mythic-rs

## Project

**Mythic** is a suite of focused, engine-agnostic **Rust** libraries that add high-level game functionality on top of existing game engines. This repo has no Godot or Unreal APIs and no C ABI of its own. Hosts wrap the crates in their own C ABI (marloth's `marloth_ffi`, margen's `margen_ffi`).

The name dates back to the author's earlier, self-built game engines. See [docs/overview.md](docs/overview.md).

**Direction:** Mythic is growing from a thin set of general utilities into a specialized, high-level game engine layer for **3D first-person ARPGs**. Marloth Rogue and CompuQuest share the same core gameplay and differ mainly in setting and content, so most of Marloth Rogue's game code (today in `marloth_sim` and its siblings) is expected to move here, and both games build on it. See [Direction](docs/overview.md#direction).

| Crate | Role |
|-------|------|
| `mythic_math` | Integer and `f32` vectors |
| `mythic_dice` | Seeded RNG (`Dice`), `psuedorandom` |
| `mythic_distribution` | `shuffle_vec`, `select_many_ordered` over `Dice` |
| `mythic_resourceful` | Attributes, bounded resources, modifier fold, payment (`f64`) |
| `mythic_nav` | Upstream Recast/Detour/DetourCrowd (C++ from `RECAST_ROOT`, built by `cc`) behind a thin C shim; sim-space (Z-up) navmesh + crowd |
| `mythic_sim` | The ARPG simulation moved from Marloth Rogue (`marloth_sim`): world records, possession, locomotion, accessories, combat, factions, AI, navigation resource, data-defined definitions. **Transitional single crate** (see Crate policy) |

## Consumers

Sibling repos take Cargo **path** dependencies on `../mythic-rs/crates/<crate>`:

- **margen**: world generation (`mythic_math`, `mythic_dice`, `mythic_distribution`)
- **marloth**: `native/crates/marloth_ffi` (`mythic_sim`, which brings `mythic_nav` and `mythic_resourceful`)
- **compuquest-godot** (planned): built on the same core as marloth

Changing a public API here can break both. Before declaring work done, run `cargo test` here **and** in each consumer whose dependencies you touched (margen: `cargo test`; marloth: `cargo test` in `native/`, and for `mythic_sim` / `mythic_nav` changes also its functional tests and Windows build, as its workspace says).

## Conventions

- **Rust style:** [docs/rust-style.md](docs/rust-style.md): plain data, free functions, flat steps, `Result` for expected failures.
- **Crate policy:** many small crates. Each Unreal module becomes at least one crate, and catch-alls such as MythicSimulation are split by concern. **Forbidden:** umbrella or facade crates (`mythic`, `mythic_simulation`). **Transitional exception:** `mythic_sim` arrived whole from Marloth Rogue and is still one crate with cyclic module dependencies (`records` ↔ `ai` / `combat` ↔ `definitions`). Split it by concern in follow-up plans; don't grow it into a facade, and put new, separable systems in their own crates.
- **Genre-specific, game-agnostic:** core first-person ARPG gameplay (the rules and systems both games share) belongs here. Setting and content don't: no game-specific names, data or tuning. Callers provide definitions as data, and each game repo keeps only what is specific to its setting and content.
- **Numbers:** prefer `f64` for game quantities (stats, resources, rates). Don't add integer fixed-point.
- **Dependencies:** declare third-party versions and inter-crate paths (only for crates something here depends on) in the root `[workspace.dependencies]`, and use `{ workspace = true }` in crates. Keep third-party dependencies minimal.
- **Coordinates:** spatial helpers assume **right-handed Z-up** (+X right, +Y north/forward, +Z up), the same as margen. Hosts convert at their boundary.
- **Line endings:** Unix (LF). See [`.gitattributes`](.gitattributes) and [`.editorconfig`](.editorconfig).

## Unreal reference policy

The Unreal **Mythic** plugins (in the marloth workspace: `unreal-marloth-plugins`, read-only) are a **behavioral reference**, not a template. Preserve what the feature does, and use idiomatic Rust for how it does it. Read them only when the task is porting from them.

## Build

```bash
cargo test
```

mythic-rs has its own toolchain image, [`docker/mythic-rs/`](docker/mythic-rs/Dockerfile) (stable Rust with clippy and rustfmt, nothing engine- or game-specific). In silentorb-workbench it runs as the `mythic-rs` service: `scripts/run -C ../mythic-rs mythic-rs cargo test` (from the workbench root). That, plus a clean `cargo clippy --all-targets`, is this repo's full verify; consumers then verify in their own images (margen and marloth: `cargo test` in `marloth-godot`). The service builds into a volume (`CARGO_TARGET_DIR`), not `target/`.
