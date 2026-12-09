# Accessories

**One uniform system for everything a character has or has on it**: items, equipment, buffs, debuffs, traits and abilities are all accessories. An accessory is an **effect container**. Each effect has one trigger (when it applies) and one kind (what it does), both defined in data. Accessories are the **only source of stat modifiers**.

Related: [stats-resources](stats-resources.md), [world and characters](world-and-characters.md) (records), [combat](combat.md) (attack kinds).

Code: `mythic_definitions::accessories` (parsing and validation) and the `mythic_accessories` crate (runtime). The machinery was ported from Unreal's `Source/Simulation/Accessories`; the accessories themselves are the host's data (the `accessories` document).

## Model

| Record | Fields |
|--------|--------|
| `AccessoryDefinition` (data) | `id`, `tags` (granted to the holder while held; [statuses](statuses.md)), `category`, `expires_on_use`, `on_duplicate`, `effects[]` |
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
| `primary` / `secondary` | When the holder uses that action: a player through the accessory's [action category](action-categories.md) buttons, AI directly |

| Kind | Params | Allowed triggers |
|------|--------|------------------|
| `modifier` | `stat` (attribute), `op` (`add`\|`percent`), `amount` | `passive` |
| `resource_rate` | `resource`, `per_second` (negative = drain) | `tick` |
| `modify_resource` | `resource`, `amount` | `addition`, `removal`, `primary`, `secondary` |
| `add_accessory` | `accessory`, `duration` (seconds, > 0; omit for permanent) | `addition`, `removal`, `primary`, `secondary` |
| `melee` | `damages` (1–4 typed parts `{type, amount > 0}`, [damage types](damage-types.md)), `range` (m, > 0), optional `arc` (degrees, (0, 360]: a horizontal slash) | `primary`, `secondary` |
| `missile` | `damages` (as for `melee`), `speed` (m/s, > 0), `range` (m, > 0); optional `pitch`, `gravity`, `blast_radius`, `fuse`, `falloff` ([hazards](hazards.md)) | `primary`, `secondary` |
| `hidden` | — (optional `conditions`, tested on the holder) | `passive`: hides the holder from enemies' AI ([statuses](statuses.md)) |
| `damage` | `damages`, `interval` (s, > 0) | `tick`: periodic damage through the damage pipeline, credited to the accessory's source ([hazards](hazards.md)) |
| `zone` | `radius`, `duration`, `status` (accessory), `refresh`, `place` (`self`/`aim` + `range`/`target`); optional `conditions` | `primary`, `secondary`: places a hazard zone ([hazards](hazards.md)) |
| `summon` | `character` (definition), `duration` (s, > 0), `range` (m, > 0) | `primary`, `secondary`: summons an AI character serving the user, in front of it ([summons](summons.md)) |
| `obstacle` | `size` (width, height, depth, m, > 0), `duration`, `range` | `primary`, `secondary`: stands a timed box in front of the user ([summons](summons.md)) |

`cost` (`[{resource, amount ≥ 0}]`) and `cooldown` (seconds ≥ 0) are only allowed on `primary`/`secondary` effects. `skills` (optional) names skills whose holder's levels scale the effect's damage, `modify_resource` amount, or timed `add_accessory`, `summon` or `obstacle` duration when it applies, on activation and on addition/removal ([skills](skills.md)). It isn't allowed on kinds with nothing to scale. Self kinds always apply to the holder. The attack kinds `melee` and `missile` act on the world: the accessory runtime only checks, pays and starts the cooldown, and the sim dispatches them ([combat](combat.md#attacks)). `EffectKind::attack_range()` gives their reach (AI weapon choice).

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

Starting accessories are listed per character in the `characters` document (`"accessories": [...]`) and are added permanently by `create_character`. An activatable accessory names the [action category](action-categories.md) whose buttons use it (`"category": "ranged"`).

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
- an unknown `category`, or a `category` on an accessory with no `primary`/`secondary` effect
- [status](statuses.md) data: empty or repeated `tags`, a `tags` condition or `cooldown_paused_by` naming a tag no accessory grants, `hidden` on a non-passive trigger, `cooldown_paused_by` on a non-activated effect
- in the `characters` document, an unknown starting accessory

## Runtime

All of these are free functions returning explicit `Result`s.

| Function | Effect |
|----------|--------|
| `add_accessory(world, defs, character, id, duration)` | Applies the duplicate policy, otherwise pushes the accessory, re-derives, and applies `addition` effects. Errors: `UnknownAccessoryDefinition`, `InvalidDuration`. |
| `remove_accessory(world, defs, character, accessory)` | Removes it, re-derives, and applies `removal` effects. Error: `UnknownAccessory`. |
| `update_all(world, defs, dt)` | For **every character, with or without a body**: count down `remaining`, remove the expired (with their removal effects), count down cooldowns (floored at 0), and apply `resource_rate × dt` (clamped). Returns per-character failures. |
| `use_accessory(character, defs, next_id, index, action, has_body)` | Uses held accessory `index`'s first effect with the action's trigger (Unreal `findEffectByTrigger`). Checks life, body, cooldown and cost **together**, then pays, starts the cooldown, and applies a self effect, skill-scaled (attack kinds are dispatched by the sim, skill-scaled through `scaled_effect_kind`). No such effect: `NothingToUse`. |
| `use_category` / `use_category_ability(world, …, category, action, has_body)` | A player's category button: `use_accessory` on the category's active accessory (the first held in it), and marks the category last used. None held: `NothingToUse` ([action categories](action-categories.md)). |
| `use_held_accessory(world, defs, character, accessory, action, has_body)` | `use_accessory` on a held accessory by id, whatever its category (AI). Error: `UnknownAccessory`. |
| `active_in_category(character, defs, category)` / `wielded(character, defs)` | The category's active accessory; the wielded one (last used category, else the first with one). |

`UseOutcome`:
- `Used { accessory, effect }`
- `NothingToUse`
- `Unmet(Unmet)`, where `Unmet` is a set of `DEAD | NO_BODY | COOLDOWN | COST`, so AI can see every blocking reason at once. On `Unmet`, nothing changes.

`update_character` skips tick effects while the character is dead (durations and cooldowns still count down).

## Categories and use

Players use accessories through [action categories](action-categories.md). Each category's buttons use its active accessory: the first held in that category. Nothing is selected or equipped, so removing an accessory needs no bookkeeping. `Character.last_used_category` records what the player wields. AI uses the accessory its `ActionRequest` names directly ([AI](ai.md#combat)).

### In the sim step

Each step (see [world and characters](world-and-characters.md#step-pipeline-once-per-physics-frame)) runs these phases in order:

1. Apply body reports (after last step's hits, see [combat](combat.md#step-order)).
2. Update accessories for every character (`update_all`).
3. **Activations:**
   - For each `PlayerInput`, each category whose bit is set in `use_primary` or `use_secondary` uses its active accessory, in category order, primary before secondary. A button pressed or held simply retries each step, so it fires when the cooldown ends.
   - The acting character is the one embodied by the body the player's controller possesses.
   - If the controller has no body, the player's assigned character acts instead, with `NO_BODY`.
4. Intents and locomotion, using the freshly derived stats, so `dash` speeds the body up on the same step.

`StepSummary.uses` lists every activation outcome. `StepSummary.errors` lists accessory failures, which indicate a bug because data is validated at load; hosts should surface them.

## Recipients and conditions

Who an effect reaches, and who it may reach. This is a "best of" Marloth Unreal's `EffectRecipient` and `UEffectCondition`, and CompuQuest Kotlin's range-limited raycast heal. It applies to `modify_resource` and `add_accessory`.

```json
{ "trigger": "primary", "kind": "modify_resource", "resource": "health", "amount": 25,
  "recipient": "raycast", "range": 6,
  "conditions": [ { "kind": "relationship", "is": ["ally"] } ], "skills": ["nature"], "cooldown": 1.5 }
```

| `recipient` | Who receives the effect | When |
|---|---|---|
| `self` (default) | The holder | At once, as before |
| `raycast` | The first living character along the user's aim within `range` m (walls block it). An AI user's chosen target receives it instead when within `range` (Kotlin's target-or-ray rule; Unreal `targetActor`). | Aim: next step, through a physics `Ray` (`Purpose::Raycast`). Chosen target: at once. |
| `area` | Every living character whose body is within `range` m of the user's body, the user included (Unreal's distance check, no line of sight) | At once |

**`conditions`** are checked against **every** recipient. They're also allowed on passive `modifier` and `hidden` effects, tested on the holder ([statuses](statuses.md)); Unreal checked them only for `area`. A recipient that fails one is skipped. The condition kind is:
- `relationship`: `"is"` lists `self`, `ally`, `neutral` and/or `enemy`. The relation is judged from the user to the recipient through the factions document. `ally` is the same or an allied faction, not counting the user itself.

- `tags`: the recipient's [status tags](statuses.md) match `all`, `any` or `none` of a list (Unreal `UTagCondition`).

**Runtime:**
- Using the effect checks and pays exactly as any use does, and the effect is skill-scaled by the **user's** skills.
- A `self` effect applies to the holder if the holder meets its conditions.
- `raycast` and `area` effects are not applied to the holder; the sim dispatches them (`mythic_combat::effects`). Each application emits `SimEvent::Affected { source, target, accessory }` (the C ABI's `MYTHIC_EVENT_AFFECTED`).
- **A miss does nothing**: no character on the ray, a wall, out of range, or a failed condition. The cost and cooldown are spent anyway, like a missed swing.
- **These effects are not damage.** A negative health `modify_resource` neither wounds nor kills. Harm goes through attacks and [damage types](damage-types.md).

**Validation:**
- an unknown recipient
- `raycast`/`area` without a positive `range`
- `range` on a `self` effect of these kinds
- `raycast`/`area` on a non-activated trigger (addition and removal run inside the accessory runtime, which has no world to search)
- a recipient or conditions on any other kind
- an unknown condition kind or relation, or an empty `is`

| Unreal / Kotlin | Here |
|---|---|
| Unreal `EffectRecipient::self` / `none` | `self` |
| Unreal `raycast` (10,000 units, no conditions); Kotlin `raycast` (use range, target-or-ray) | `raycast` with `range`, conditions, and a chosen target first |
| Unreal `targetActor` | A chosen target on `raycast` |
| Unreal `area` | `area` |
| Unreal and Kotlin `projectile` | Attacks (`missile`); area missiles come later |
| Unreal and Kotlin `inFront` | `summon` and `obstacle` placement, `range` m ahead ([summons](summons.md)) |
| Unreal `UEffectCondition` list | `conditions` (`relationship` now; tags later) |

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

- Homing missiles, bouncing missiles.
- Condition kinds beyond `relationship` and `tags` (e.g. Unreal's `UIsMovingCondition`).
- `population` triggers, montages/animation-timed hits, third-person attachment visuals, and AI using buffs and mobility (such as dash). The AI uses heals, concealment, summons and zones ([ai](ai.md#abilities)).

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
  - dash (the mobility category) pays, cools down and hastes
  - unmet conditions are reported together; the dead cannot use or regenerate
  - categories: see [action categories](action-categories.md#testing)
- `definitions`: melee/missile parameter validation, including typed `damages`; category validation
- `sim`: a primary mobility use (dash) hastes the body on the same step and expires after 3 s; use without a body reports `NO_BODY`.
