# Rust style guide

Living style for the Mythic crates. margen follows the same principles (its own `docs/rust-style.md` adds world-generation specifics).

## Orientation

Prefer **lowest-common-denominator FP**: plain data, free functions, and many **simple flat steps** instead of a few deeply nested mutating steps. That keeps ownership and lifetimes obvious.

## Data vs functions

- Prefer plain `struct`s with public fields plus **free functions**.
- Keep inherent methods minimal (constructors, trivial accessors).
- Don't grow domain types with methods in every dependent crate. Dependents add free functions.

## Ownership and mutation

- Prefer **immutable inputs and owned outputs**.
- Mutate only in tight local steps. Avoid long-lived shared `&mut` bags across nested helpers.
- When the borrow checker fights simultaneous mutable borrows, **stage flat passes** (collect, then apply). Don't reach for interior mutability by default.
- Prefer **derived over mutated** state where it's cheap. For example, `mythic_resourceful` recomputes effective values from base plus modifiers instead of applying and undoing deltas.

## Collections

- Prefer **homogeneous** collections and normalized records (SQL-like).
- Default to `Vec`, `HashMap`/`BTreeMap`, `HashSet`/`BTreeSet`.
- Use `BTreeMap`/`BTreeSet` when iteration order must be deterministic across platforms.
- Don't reimplement Unreal `TInlineAllocator` SmallVectors unless size semantics are load-bearing.

## Numbers

- Game quantities (stats, resources, rates, timers) are `f64`. Reject non-finite input at API boundaries.
- Integer types are for identities, grid coordinates, and counts.

## Errors

- Return `Result` with a crate-local error enum for **expected** failures.
- Panic only for programmer invariants or documented fail-fast aborts.

## Game-agnostic

- No game-specific names, constants, or data. Callers pass definitions in as data.
- No engine APIs, no serialization formats baked into core types (callers own parsing), and no global mutable state beyond documented helpers such as `get_static_dice`.

## Porting from Unreal

- Preserve **behavior**, not structure. Express it in idiomatic Rust (snake_case APIs, flat free-function steps).
- **Unreal module ≡ Cargo crate** (minimum). Split catch-all modules into focused crates.
- **Forbidden:** collapsing multiple Unreal modules into one crate, and umbrella or facade crates (`mythic`, `mythic_simulation`). Extra focused crates are welcome.
- **Friction rule:** if an Unreal construct forces awkward Rust (UObject graphs, delegates, polymorphic editor subclasses, shared mutable bags), redesign it, or stop and report. Don't paste the UE shape into Rust.

## Naming and layout

- Crates live under `crates/` with **snake_case** names prefixed `mythic_`.
- Package metadata and dependency versions come from the root `[workspace.package]` and `[workspace.dependencies]`.
- Unix (LF) line endings. Follow `.editorconfig`.
