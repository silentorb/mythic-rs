# Accessories

**One uniform system for everything a character has or has on it**: items, equipment, buffs, debuffs, traits and abilities are all accessories. An accessory is an **effect container**. Each effect has one trigger (when it applies) and one kind (what it does), both defined in data. Accessories are the **only source of stat modifiers**.

Related: [stats-resources](stats-resources.md), [world and characters](world-and-characters.md) (records), [combat](combat.md) (attack kinds).

Code: `mythic_definitions::accessories` (parsing and validation) and the `mythic_accessories` crate (runtime). The machinery was ported from Unreal's `Source/Simulation/Accessories`; the accessories themselves are the host's data (the `accessories` document).

## Model

| Record | Fields |
|--------|--------|
| `AccessoryDefinition` (data) | `id`, `tags`, `on_duplicate`, `effects[]` |
| `EffectDefinition` (data) | `trigger`, `kind` (with params), `cost[]`, `cooldown`, `skills[]` ([skills](skills.md)) |
| `Accessory` (on `Character.accessories`) | `id: AccessoryId` (global, never reused), `definition`, `remaining: Option<f64>` (`None` = permanent), `cooldowns[]` (one per effect) |

`Character.modifiers` is **derived**: after every add or remove, it's rebuilt from the passive `modifier` effects of the held accessories, with `source` = accessory id. Then the stats are refreshed and resources re-clamped (`mythic_resourceful::refresh`). Nothing edits modifiers directly, so removing an accessory can't leave stale arithmetic behind.

All numbers are `f64`. Tick effects apply `rate × dt` directly, with **no accumulators**.

## Triggers and kinds

| Trigger | When |
|---------|------|
| `passive` | Always on while held |
| `tick` | Every sim step, scaled by `dt` |
| `addition` | Once, right after the accessory is added (after stats re-derive, so a max raised by the same accessory already applies) |
| `removal` | Once, right after removal or expiry (after stats re-derive) |
| `primary` / `secondary` | When the holder uses that action |

| Kind | Params | Allowed triggers |
|------|--------|------------------|
| `modifier` | `stat` (attribute), `op` (`add`\|`percent`), `amount` | `passive` |
| `resource_rate` | `resource`, `per_second` (negative = drain) | `tick` |
| `modify_resource` | `resource`, `amount` | `addition`, `removal`, `primary`, `secondary` |
| `add_accessory` | `accessory`, `duration` (seconds, > 0; omit for permanent) | `addition`, `removal`, `primary`, `secondary` |
| `melee` | `damages` (1–4 typed parts `{type, amount > 0}`, [damage types](damage-types.md)), `range` (m, > 0), optional `arc` (degrees, (0, 360]: a horizontal slash) | `primary`, `secondary` |
| `missile` | `damages` (as for `melee`), `speed` (m/s, > 0), `range` (m, > 0) | `primary`, `secondary` |

`cost` (`[{resource, amount ≥ 0}]`) and `cooldown` (seconds ≥ 0) are only allowed on `primary`/`secondary` effects. `skills` (optional) names skills whose holder's levels scale the effect's damage, `modify_resource` amount or timed `add_accessory` duration when it applies, on activation and on addition/removal ([skills](skills.md)). It isn't allowed on kinds with nothing to scale. Self kinds always apply to the holder. The attack kinds `melee` and `missile` act on the world: the accessory runtime only checks, pays and starts the cooldown, and the sim dispatches them ([combat](combat.md#attacks)). `EffectKind::attack_range()` gives their reach (AI weapon choice).

### Duplicates (`on_duplicate`)

| Value | Adding a definition already held |
|-------|----------------------------------|
| `extend` (default) | Keeps one instance. `remaining` becomes the longer of the two, and permanent beats any duration. Addition effects do not fire again. Returns `AddOutcome::Extended`. |
| `stack` | Adds another instance, whose effects (including modifiers) stack. |
| `ignore` | Keeps the existing instance unchanged. Returns `AddOutcome::Ignored`. |


## Data: the `accessories` document

```json
{ "accessories": [
    { "id": "haste", "tags": ["buff"], "on_duplicate": "extend", "description": "optional",
      "effects": [ { "trigger": "passive", "kind": "modifier", "stat": "walk_speed", "op": "percent", "amount": 50 } ] },
    { "id": "dash", "tags": ["ability"],
      "effects": [ { "trigger": "primary", "kind": "add_accessory", "accessory": "haste", "duration": 3.0,
                     "cost": [ { "resource": "stamina", "amount": 30 } ], "cooldown": 5.0 } ] },
    { "id": "sword", "tags": ["weapon"],
      "effects": [ { "trigger": "primary", "kind": "melee", "damages": [ { "type": "physical", "amount": 25 } ],
                     "range": 2.0, "arc": 120, "cooldown": 0.5 } ] }
] }
```

Starting accessories are listed per character in the `characters` document (`"accessories": [...]`) and are added permanently by `create_character`, followed by the optional `"slots"` ([slots](#slots-and-equipping)).

### Validation (all-or-nothing, document `accessories`)

The load fails, naming the accessory and effect index, on:
- a duplicate id or an unknown `on_duplicate`
- an unknown trigger or kind
- a missing parameter, or a parameter the kind doesn't take
- an unknown stat, resource, accessory or damage type
- `skills` that are undeclared, repeated, or on a kind with nothing to scale
- attack `damages` that are empty, have more than 4 parts, repeat a type, or have a non-positive amount
- a `modifier` on a resource, or a `resource_rate`/`modify_resource`/cost on an attribute
- a kind/trigger mismatch
- cost or cooldown on a non-activated trigger
- non-finite values, a negative cost or cooldown, or a duration ≤ 0
- a **cycle of `addition`-triggered `add_accessory`**, which would recurse forever. Loops through other triggers are fine: they can't recurse within one add.
- in the `characters` document, an unknown starting accessory; more than 4 `slots`, or a slot accessory that is unknown or has no `primary`/`secondary` effect

## Runtime

All of these are free functions returning explicit `Result`s.

| Function | Effect |
|----------|--------|
| `add_accessory(world, defs, character, id, duration)` | Applies the duplicate policy, otherwise pushes the accessory, re-derives, and applies `addition` effects. Errors: `UnknownAccessoryDefinition`, `InvalidDuration`. |
| `remove_accessory(world, defs, character, accessory)` | Removes it, re-derives, and applies `removal` effects. Error: `UnknownAccessory`. |
| `update_all(world, defs, dt)` | For **every character, with or without a body**: count down `remaining`, remove the expired (with their removal effects), count down cooldowns (floored at 0), and apply `resource_rate × dt` (clamped). Returns per-character failures. |
| `use_ability(world, defs, character, action, has_body)` | Uses the **equipped** accessory's first effect with the action's trigger (Unreal `findEffectByTrigger` on the wielded accessory). Checks life, body, cooldown and cost **together**, then pays, starts the cooldown, and applies a self effect, skill-scaled (attack kinds are dispatched by the sim, skill-scaled through `scaled_effect_kind`). Nothing equipped, or no such effect: `NothingToUse`. |
| `select_slot(character, slot)` | Equips quick slot `slot` (0-based). `SlotOutcome::Equipped(id)`, or `Empty` (empty or out of range: nothing changes). |
| `equip(character, defs, accessory)` | Equips any held activatable accessory (AI). Errors: `UnknownAccessory`, `NotActivatable`. |
| `default_equipped(character, defs)` | First slotted accessory, else the first held activatable one (Unreal `initializeCharacterAccessories`). |

`UseOutcome`:
- `Used { accessory, effect }`
- `NothingToUse`
- `Unmet(Unmet)`, where `Unmet` is a set of `DEAD | NO_BODY | COOLDOWN | COST`, so AI can see every blocking reason at once. On `Unmet`, nothing changes.

`update_character` skips tick effects while the character is dead (durations and cooldowns still count down).

## Slots and equipping

- `Character.slots: [Option<AccessoryId>; 4]` (player quick slots) and `Character.equipped: Option<AccessoryId>` (the wielded accessory).
- `create_character` adds the definition's `slots` accessories permanently, in order, after the starting accessories, and assigns them to slots 1.. (an `extend` duplicate reuses the existing instance). Then `equipped = default_equipped`.
- Removing an accessory clears any slot holding it, and `equipped` if it was equipped.
- Players select slots with `PlayerInput.select_slot` (applied before activations, ignored while dead). AI equips through `ActionRequest`s ([AI](ai.md#combat)).

### In the sim step

Each step (see [world and characters](world-and-characters.md#step-pipeline-once-per-physics-frame)) runs these phases in order:

1. Apply body reports (after last step's hits, see [combat](combat.md#step-order)).
2. Update accessories for every character (`update_all`).
3. **Slot selects, then activations:**
   - For each `PlayerInput` with `use_primary`/`use_secondary` set (pressed or held; a held use simply retries each step and fires when the cooldown ends), the acting character is the one embodied by the body the player's controller possesses.
   - If the controller has no body, the player's assigned character acts instead, with `NO_BODY`.
4. Intents and locomotion, using the freshly derived stats, so `dash` speeds the body up on the same step.

`StepSummary.uses` lists every activation outcome. `StepSummary.errors` lists accessory failures, which indicate a bug because data is validated at load; hosts should surface them.

## Unreal mapping

| Unreal | Here |
|--------|------|
| `UAccessoryDefinition` / `FAccessoryEffectDefinition` | `AccessoryDefinition` / `EffectDefinition` (JSON) |
| Polymorphic, per-instance-mutable `UEffectApplication` subclasses | Closed `EffectKind` enum applied by pure functions. The only per-instance state is `remaining` and `cooldowns`. |
| `onAdd` / `onRemove` mutating attributes (`UAttributeEffect`, `UModifyMotionAttributes`) | Passive `modifier` effects → derived modifiers. Unreal's swapped base/percent branches can't happen. |
| `UResourceRegeneration` (interval accumulator) | `resource_rate` (`per_second × dt`) |
| `UModifyResource`, `UAddAccessoryEffect` | `modify_resource`, `add_accessory` |
| `FAccessory.duration` (0 = permanent, <0 = remove) | `remaining: Option<f64>` (`None` = permanent) |
| `addAccessory` extends duplicates | `on_duplicate: extend` (default), plus `stack` and `ignore` (Unreal's `OnDuplicate` enum) |
| `UnmetConditions` bitflags | `Unmet` set inside `UseOutcome` |

## Not yet

- Targeted recipients (`targetActor`), raycast and area effects, homing missiles.
- Conditions beyond life/body/cooldown/cost, and tags as gameplay state (`UAddTags`, `UTagCondition`).
- `population` triggers, montages/animation-timed hits, third-person attachment visuals, and AI using non-attack abilities (such as dash).

## Testing

Unit tests:

- accessory definition validation, through `mythic_definitions`' `invalid_accessories_fail_with_context`
- the runtime (`mythic_characters`' `tests/accessories.rs`, since it goes through character creation; fixture data: a snapshot of Marloth's `data/`):
  - starting accessories, with the wanderer at 3.0 via `plodding`
  - add/remove restores stats
  - the three duplicate policies
  - addition/removal effects fire once, including on expiry
  - expiry re-derives stats
  - `resource_rate × dt` with no carry-over
  - bodiless characters still tick
  - dash (equipped from slot 3) pays, cools down and hastes
  - unmet conditions are reported together; the dead cannot use or regenerate
  - slots fill in order with slot 1 equipped; selecting slots changes what primary uses, empty slots change nothing
  - AI equips its first activatable accessory and can switch; `equip` rejects non-activatable and unknown accessories
  - removing the equipped accessory clears it and its slot
- `definitions`: melee/missile parameter validation, including typed `damages`; slot validation
- `sim`: a primary use (dash selected) hastes the body on the same step and expires after 3 s; use without a body reports `NO_BODY`.
