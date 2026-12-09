# Damage types

**Damage types are data.** A game lists its types in the `damage_types` document, and each type names the attributes that resist it. Mythic knows no type by name: physical, fire or magic exist only because a game's data declares them.

Related:
- [combat](combat.md#damage): where damage is applied
- [accessories](accessories.md): attack kinds carry typed parts
- [stats and resources](stats-resources.md): resistances are ordinary attributes

Code:
- `mythic_definitions::damage_types`: parsing, `DamageTypeId`, `DamagePart`, `DamageParts`
- `mythic_combat::damage`: the arithmetic

## The `damage_types` document

```json
{ "damage_types": [
    { "id": "physical", "resisted_by": ["armor"], "description": "optional" },
    { "id": "fire", "resisted_by": ["fire_resistance"] },
    { "id": "holy" }
] }
```

- **`id`**: unique. `DamageTypeId` is the type's position in this list.
- **`resisted_by`** (optional, default none): attribute keys from the `stats` document, each listed at most once.
- **`amplified_by`** (optional, default none): attributes of the **attacker**, each a percent increase on that type's parts (several multiply), applied when the attack fires, after skill scaling. It mirrors `resisted_by`, and conditional modifiers on these attributes give status-dependent bonuses such as backstab ([statuses](statuses.md)).

The document is required. It loads right after `stats` (the attributes it names must exist) and before `accessories` (attacks name its types).

**Validation.** The load fails, naming the type, on:
- an empty list
- a duplicate id
- an unknown stat
- a resource where an attribute is required
- a stat repeated within one `resisted_by`
- an unknown field

## Typed parts

A blow is `DamageParts`: 1 to `MAX_DAMAGE_PARTS` (4) `DamagePart { damage_type: Option<DamageTypeId>, amount }`. The parts are stored inline, so attack records, `Purpose` and `Missile` stay `Copy`.

Attacks declare their parts in data:

```json
{ "trigger": "primary", "kind": "missile", "speed": 30, "range": 10,
  "damages": [ { "type": "fire", "amount": 30 }, { "type": "physical", "amount": 30 } ] }
```

The attack's parts are validated with the accessory and effect as context:
- `damages` must be present
- 1 to 4 parts
- each type must be known
- no type may repeat
- amounts must be positive and finite

The old single `damage` field is rejected as an unknown field. Melee hits deal the attack's parts. A missile carries its parts from launch to impact (or to its blast, scaled by falloff). Periodic `damage` effects deal their parts on each interval ([hazards](hazards.md)). When the attack names [skills](skills.md), every part is scaled by the attacker's skill multiplier at dispatch, before resistances.

**Untyped** parts (`damage_type: None`) can't be declared in data. They are for hosts and rules that deal damage outside the type system: `Sim::queue_damage` / `mythic_sim_debug_damage` (debug and automation), and later environment sources. No resistance applies to them.

## Resistance

For a part of type *t*, dealt to a character:

```
dealt = amount × Π over a in t.resisted_by of (1 − min(value(a), 100) / 100)
```

The result is floored at 0.
- Each resisting attribute is a **percent reduction**. 25 means 25% less.
- A **negative** value is a vulnerability: −50 means 50% more.
- 100 or more means immunity.
- Several resisting attributes **multiply**.

Resistances are ordinary attributes, so the existing machinery applies:
- default values in `stats`
- per-character base values in `characters` (`"stats": {"fire_resistance": 50}`)
- accessory `modifier` effects (a ring of fire resistance, a vulnerability curse)

A rule that needs a different curve adds a new attribute and type in data, not code.

## Applying a blow

`mythic_combat::damage::apply_damage(world, defs, target, &DamageParts, source, events)`:

1. `Ignored` when the target is dead, or the source can't harm it (self or ally, see [combat](combat.md#damage)).
2. Each part is reduced by its own type's resistances (`resisted_amount`). The total is the sum of the parts; `Ignored` when it is ≤ 0.
3. Health changes **once**, by the total, clamped at 0. A blow kills at most once.
4. **One `Damaged { target, source, damage_type, amount }` per part** that removed health. Each `amount` is that part's share of the health actually lost: when the clamp at 0 cuts the blow short, the parts share the clamped total in proportion to their resisted amounts.
5. Then `Died` if health reached 0.

`DamageOutcome::Dealt { amount }` is the total health lost.

## Hosts (C ABI)

- `MYTHIC_EVENT_DAMAGED` carries the type in `detail`: the `DamageTypeId` index, or `MYTHIC_DAMAGE_UNTYPED` (`0xFFFFFFFF`) for untyped damage. A blow with several types yields several `DAMAGED` events in the same step. A host that wants the per-hit total sums them.
- `mythic_sim_damage_type_id(sim, index)` returns the type's id string. It returns NULL for `MYTHIC_DAMAGE_UNTYPED`, for an index out of range, and before definitions load. The string stays valid until definitions change.
- `mythic_sim_debug_damage` deals untyped damage.

## Kotlin and Unreal mapping

| Origin | Here |
|---|---|
| CompuQuest (Kotlin) `DamageDefinition(type, amount)`, `damagesOf(...)` | `damages: [{type, amount}]` on attack effects |
| Kotlin `Destructible.damageMultipliers` (per type, 100 = normal) plus accessory modifiers | Resisting attributes (percent reductions): multiplier *m* is resistance `100 − m` |
| Marloth (Unreal) single armor percent | `physical` resisted by `armor`, in data |

## Testing

- **`mythic_definitions`**
  - `typed_damage_parts_load_in_order`
  - `invalid_damage_types_fail_with_context`: also covers stats without `armor`
  - `invalid_accessories_fail_with_context`: `damages` cases, plus the old `damage` key rejected
  - `missing_or_unknown_documents_fail`
- **`mythic_combat::damage`**
  - one physical part with armor (reduction, vulnerability, immunity)
  - untyped ignores resistances
  - each part resisted by its own type, with several resistances multiplying
  - a part reduced to nothing emits no event
  - a killing blow shares the clamped health in proportion, with one `Died`
  - self and ally immunity
- **`mythic_combat::missiles`**: parts are carried to impact.
- **`mythic_sim` `step_tests`**
  - the sword's `Damaged` carries `physical`
  - sourceless damage is untyped
- **`mythic_ffi`**
  - `damaged_event_carries_its_damage_type`
  - `damage_type_ids_resolve_after_loading`
