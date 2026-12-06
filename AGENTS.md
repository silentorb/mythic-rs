# Agent notes — mythic-rs

## Project

**Mythic** is a suite of focused, engine-agnostic **Rust** libraries that add high-level game functionality on top of existing game engines. This repo has no Godot or Unreal APIs and no C ABI of its own. Hosts either use the crates directly (marloth's `marloth_sim`) or wrap them in their own C ABI (margen's `margen_ffi`).

The name dates back to the author's earlier, self-built game engines. See [docs/overview.md](docs/overview.md).

| Crate | Role |
|-------|------|
| `mythic_math` | Integer and `f32` vectors |
| `mythic_dice` | Seeded RNG (`Dice`), `psuedorandom` |
| `mythic_distribution` | `shuffle_vec`, `select_many_ordered` over `Dice` |
| `mythic_resourceful` | Attributes, bounded resources, modifier fold, payment (`f64`) |

## Consumers

Sibling repos take Cargo **path** dependencies on `../mythic-rs/crates/<crate>`:

- **margen**: world generation (`mythic_math`, `mythic_dice`, `mythic_distribution`)
- **marloth**: `native/crates/marloth_sim` (`mythic_resourceful`)

Changing a public API here can break both. Before declaring work done, run `cargo test` here **and** in each consumer whose dependencies you touched (margen: `cargo test`; marloth: `cargo test` in `native/`).

## Conventions

- **Rust style:** [docs/rust-style.md](docs/rust-style.md): plain data, free functions, flat steps, `Result` for expected failures.
- **Crate policy:** many small crates. Each Unreal module becomes at least one crate, and catch-alls such as MythicSimulation are split by concern. **Forbidden:** umbrella or facade crates (`mythic`, `mythic_simulation`).
- **Game-agnostic:** no game-specific names, data, or rules. Callers provide definitions as data. Game logic belongs in the game repo (for example marloth's `marloth_sim`).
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

In silentorb-workbench, run it in the Marloth Godot toolchain service: `scripts/run -C ../mythic-rs marloth-godot cargo test` (from the workbench root).
