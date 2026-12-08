# Skills

**Skills scale what effects do by how good their user is.** A skill is an ordinary **attribute**. The `skills` document marks which attributes are skills and sets the scaling rule. Effects name the skills they use, and their damage, resource amount or duration scales with the holder's effective skill levels when they apply. Which skills exist and the whole curve are game data.

Related:
- [stats and resources](stats-resources.md): skills are attributes
- [accessories](accessories.md): effects name skills, and modifiers raise or lower them
- [damage types](damage-types.md): attack parts are scaled before dispatch

Code:
- `mythic_definitions::skills`: the document, `SkillScaling`, `SkillCombine`
- `mythic_accessories`: `skill_multiplier`, `scale_kind`, `scaled_effect_kind`

## Model: skills are attributes

A skill is declared in the `stats` document like any attribute, usually with default 0, so the resourceful machinery applies unchanged:
- **Levels per character:** `characters` → `"stats": { "melee": 2 }`.
- **Bonuses and penalties:** accessory `modifier` effects on the skill (`add` or `percent`). The effective level is the folded attribute, `(base + Σ add) × (1 + Σ% / 100)`. Equipping a "+1 melee" amulet raises every melee-scaled effect at once.
- There is no separate level store or progression system. Skill gain, when it comes, changes the attribute's base.

## The `skills` document

```json
{ "skills": [
    { "id": "melee", "description": "optional" },
    { "id": "nature" }
  ],
  "scaling": { "base_percent": 70, "percent_per_level": 30, "combine": "mean_plus_lowest" } }
```

- **`skills`**: attribute keys from `stats`, each once. An empty list is valid: a game without skills ships `{ "skills": [] }`.
- **`scaling`** (optional, and each field optional): the game's one rule. The default is the identity, `base_percent` 100, `percent_per_level` 0, `combine` `mean`, so skills change nothing.

The document is required. It loads after `stats` and `damage_types` and before `accessories`.

**Validation.** The load fails on:
- an unknown stat or a resource
- a duplicate skill
- an unknown `combine`
- a non-finite number
- an unknown field

## The multiplier

For an effect whose skills have the holder's effective levels L₁…Lₙ:

```
multiplier = max(0, base_percent + percent_per_level × combine(L₁…Lₙ)) / 100
```

An effect with no skills is ×1.

| `combine` | Level used |
|---|---|
| `mean` | Σ L / n |
| `lowest` | min L |
| `highest` | max L |
| `sum` | Σ L |
| `mean_plus_lowest` | (Σ L + min L when n ≥ 2) / n. This is CompuQuest's (Kotlin) rule: an effect needing several skills rewards being good at all of them. |

## Effects that name skills

```json
{ "trigger": "primary", "kind": "melee", "skills": ["melee", "cunning"],
  "damages": [ { "type": "physical", "amount": 30 } ], "range": 3 }
```

What scales:

| Kind | Scaled |
|---|---|
| `melee`, `missile` | Every damage part, before dispatch. A missile carries its scaled parts in flight. |
| `modify_resource` | The amount. Heals and drains alike. |
| `add_accessory` with a `duration` | The duration. If the scaled duration is 0 or less, nothing is added. |

- Costs, cooldowns, ranges and speeds don't scale.
- **Validation** (with the accessory and effect as context):
  - every skill must be declared in the `skills` document
  - each skill listed once
  - no `skills` on a kind with nothing to scale: `modifier`, `resource_rate`, or a permanent `add_accessory` ("kind 'x' has nothing for skills to scale")

**When.** Scaling uses the holder's effective levels at the moment an instant effect applies:
- on activation (`use_ability`; the sim gets the scaled attack through `scaled_effect_kind`)
- on `addition` and `removal` triggers

## Kotlin mapping

CompuQuest's Kotlin **proficiencies** are skills:
- `base_percent` 70, `percent_per_level` 30, `combine` `mean_plus_lowest` reproduce `getProficiencyModifier` exactly. For example, one skill at 2 gives 130%, two at 1 and 0 give 85%, and two at 1 and 1 give 115%.
- The eight proficiencies become the skills `business`, `cunning`, `magic`, `mechanics`, `melee` (Kotlin close combat), `nature`, `ranged` (Kotlin ranged combat) and `weirdness`.
- Kotlin scaled effect strength, damage and duration. Here, that's resource amounts, damage parts and durations.

## Testing

- **`mythic_definitions`**
  - `skills::tests`: combine modes, and the Kotlin examples including no-skills ×1 and the floor at 0
  - `skills_load_and_scale_by_their_rule`: declaration order, the identity default, an empty list
  - `invalid_skills_fail_with_context`: document errors, effect `skills` errors
  - `missing_or_unknown_documents_fail`
- **`mythic_characters/tests/accessories.rs`**
  - `skill_multiplier_follows_the_data_rule`
  - `skills_scale_resource_amounts_and_durations_on_use`: amount, duration, an accessory raising the skill, addition effects
  - `a_duration_scaled_to_nothing_adds_nothing`
- **`mythic_sim` `step_tests`**: `skills_scale_attack_damage_at_dispatch`, where the sword hits for 25 × 1.3 and the wand's missile carries 26
