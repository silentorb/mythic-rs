# Stats and resources

Characters have data-defined **attributes** (unbounded numbers such as `walk_speed` or a game's `armor`) and **resources** (values bounded by `[0, max]`, such as `health` or `gold`). Adding a stat means adding a JSON entry, not writing code. Code reads a stat by name only when a rule needs it (see [Core stats](#core-stats)).

Related: [world and characters](world-and-characters.md) (records), [locomotion](locomotion.md) (movement), [accessories](accessories.md) (the only source of modifiers).

## Layers

| Layer | Where | Role |
|-------|-------|------|
| Generic machinery | `mythic_resourceful` (port of Unreal Mythic *Resourceful*) | Registry, `StatBlock`, modifier fold, clamping, resource changes, payment. No serde, no stat names. See [overview](../overview.md). |
| Definitions | `mythic_definitions` | JSON schema, character definitions, core stats, loading. |
| Character operations | `mythic_characters`: `stat_ops`, `locomotion` | Character-level operations, locomotion params. |
| Data | The host's data documents (`stats`, `damage_types`, `skills`, `action_categories`, `accessories`, `factions`, `characters`) | The actual stats, damage types ([damage types](damage-types.md)), skills ([skills](skills.md)), action categories ([action categories](action-categories.md)), accessories ([accessories](accessories.md)) and characters. |

## Numbers

- **Every value is `f64`**: one number type, JavaScript-style. Units are natural: m/s for speeds, and plain factors where 1.0 means unchanged.
- There is **no integer fixed-point and no accumulators**. Rates (accessory `resource_rate` effects, and later drains or movement costs) apply `rate × dt` directly to the resource value, with no carry-over state.
- NaN and ±∞ are rejected at load and in every operation, so they never get into a stat block.
- The values handed to the host's physics are converted to `f32` at the locomotion boundary.

## Model

- **Attribute:** `effective = (base + Σ add) × (1 + Σ percent / 100)`.
  - Percent modifiers add to each other (+50 and −20 give ×1.3).
  - There's no rounding, and the result is not clamped.
- **Resource:**
  - A current value clamped to `[0, max]`. `max` names an attribute (e.g. `health_max`); with no `max`, the resource is unbounded above (e.g. `gold`).
  - After every re-derivation, resources are clamped to their new max. Raising the max again doesn't give back what the clamp removed.
- **Modifier:** `{ stat (attribute only), op: Add | Percent, amount, source }`.
  - `source` is an opaque `u64`: the id of the accessory that contributes the modifier.
  - **Every modifier comes from an accessory's passive `modifier` effect** ([accessories](accessories.md)).
- **Per character:**
  - `Character.stats` (`StatBlock`): attribute bases, resource values, and the cached effective attributes.
  - `Character.modifiers`, which is derived from `Character.accessories` after every accessory change and never edited directly.
  - The effective values are only ever derived from bases plus modifiers (`refresh`); they're never edited directly.

## Data format

The `stats` document:

```json
{ "stats": [
    { "key": "walk_speed", "kind": "attribute", "default": 5.0, "description": "optional" },
    { "key": "health_max", "kind": "attribute", "default": 100.0 },
    { "key": "health", "kind": "resource", "max": "health_max" },
    { "key": "gold", "kind": "resource" }
] }
```

- `key` is unique. `kind` is `attribute` or `resource`.
- Attributes may have a `default` (0 if omitted) and no `max`.
- Resources may have a `max` (which must name an attribute) and no `default`.
- Unknown fields are errors.

The `characters` document:

```json
{ "characters": [
    { "id": "player", "resources": { "gold": 0.0 },
      "accessories": ["stamina_regen", "sword", "missile_wand", "dash"] },
    { "id": "boss", "faction": "monsters", "stats": { "health_max": 500 }, "accessories": ["plodding"],
      "ai": { "combatant": true } }
] }
```

- `stats` overrides **attribute** base values.
- `resources` sets **initial resource** values. Without one, a resource starts at its max, or at 0 if it's unbounded.
- `accessories` lists starting accessories, added permanently after the stat block is built ([accessories](accessories.md)).
- Players use held accessories through their [action categories](action-categories.md); there are no slots.
- `faction` (optional) names a faction from the `factions` document; without one the character is unaligned. `ai` (optional) tunes AI behaviour. Both: [ai](ai.md#factions).
- Ids are unique.

## Core stats

Code reads only these stats, resolved once at load. If one is missing, or is the wrong kind, the load fails.

| Stat | Kind | Read by |
|------|------|---------|
| `walk_speed`, `jump_velocity`, `strafe_speed`, `backward_speed` | attribute | `LocomotionParams::from_stats` ([locomotion](locomotion.md)) |
| `health` | resource | Damage and death ([combat](combat.md#damage)) |

Resistances are not core stats: each damage type names the attributes that resist it ([damage types](damage-types.md)), so `armor` is whatever a game's data makes it. Other stats (stamina, gold…) are data that accessories pay and change; `player_view` reads `health` and `stamina` for the HUD by name. Respawn refills every bounded resource.

## Loading

1. The host reads its data files and passes them to `Sim::load_definitions` (or `mythic_definitions::load_definitions`) as named documents (`stats`, `damage_types`, `skills`, `action_categories`, `accessories`, `factions`, `characters`, all required; `mythic_data::DataDocument`).
2. Loading is **all-or-nothing**. Errors name the document and the problem:
   - a JSON error
   - a duplicate key or id
   - an unknown kind, stat, or `max`
   - a `max` that isn't an attribute
   - an attribute/resource mismatch in a character
   - a missing core stat
   - a damage type naming an unknown stat or a resource ([damage types](damage-types.md#the-damage_types-document))
   - a skill that isn't an attribute, or an effect naming an undeclared skill ([skills](skills.md))
   - a missing or unknown document
3. On failure nothing is loaded; the host decides what that means (typically: no session).
4. Loading is refused once characters exist (`LoadDefinitionsError::InUse`). Each world session creates a fresh sim and loads again.

## Operations

These are character-level wrappers in `mythic_characters::stat_ops` over `mythic_resourceful`. All return `Result`. Errors include `SimError::Stats(ResourcefulError::{UnknownStat, NotAResource, NotAnAttribute, NonFinite, NegativeCost, Insufficient})`.

| Function | Effect |
|----------|--------|
| `create_character(world, defs, definition_id)` | New stat block from the definition. Fails with `UnknownCharacterDefinition` for an unknown id. |
| `add_accessory` / `remove_accessory` | The only way to change modifiers: the accessory's passive effects are re-derived into `Character.modifiers`, then refresh and re-clamp ([accessories](accessories.md)). |
| `modify_resource` / `set_resource` | Clamped. Returns `ResourceChange { previous, current }`. |
| `pay(costs)` | All or nothing. Costs on the same resource are summed. On `Insufficient`, nothing changes. |

## Testing

- **`mythic_resourceful`**, `cargo test -p mythic_resourceful`:
  - registry errors
  - the fold (add, percent, stacking, unclamped results)
  - invalid modifiers leave the block unchanged
  - initial resource values and clamping
  - `ResourceChange` values
  - re-clamping after the max drops
  - remove by source
  - all-or-nothing `pay`
- **`mythic_definitions` / `mythic_characters`** (fixture data: a snapshot of Marloth's `data/`):
  - the fixture documents load
  - every definition error class
  - load refused once characters exist
  - the fixture `player` gives exactly the template locomotion params, and `wanderer` gives 3.0 (via `plodding`)
  - accessory modifiers change a character's params, and removing the accessory restores them ([accessories](accessories.md#testing))
  - character resource operations
