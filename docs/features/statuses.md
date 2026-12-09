# Statuses: tags granted by accessories

**A status is an accessory.** "Invisible", "burning" and "shielded" are ordinary (usually timed) accessories, added by `add_accessory` effects like any buff. Accessories are heavier than bare tags, but they scale to complex behaviour. A status's duration, stacking (`on_duplicate`), stat modifiers, addition and removal effects and skill-scaled length all come from the accessory system with no extra machinery.

**Tags are what accessories grant while held.** They are a fast, shareable index of a character's statuses. An accessory definition's `tags` are tags its holder has **while holding it**. The accessory controls the tag's lifetime: when it is removed or expires, its tags go with it. Nothing else can set a tag. Each held status also records **who applied it** (`Accessory.source`), so its periodic damage is credited to them ([hazards](hazards.md)). [Zones](hazards.md#hazard-zones-the-zone-effect) keep re-applying a status to those inside.

Related:
- [accessories](accessories.md): effects, conditions, recipients
- [damage types](damage-types.md): `amplified_by`
- [AI](ai.md): perception skips hidden enemies; minds holding an accessory that adds a `hidden` status use it first in combat ([abilities](ai.md#abilities))

Code:
- `mythic_definitions::tags`: `TagId`, `TagCounts`, `TagList`
- `mythic_accessories`: `derive_tags`, `conditions_met`, `is_hidden`, `amplification`, expiry on use, paused cooldowns

## Tag counts

`Character.tags` (`TagCounts`) is **derived** from the held accessories on every accessory change, alongside `modifiers`. It is never edited directly.

Each held accessory instance adds 1 to each of its tags. A tag is present while its count is above 0, so when several stacked accessories grant the same tag, it stays until the **last** of them is removed. That's the ref-counting of Marloth Unreal's `FStackableTagContainer`, by construction rather than by paired add and remove calls.

Tag names are interned at load (`Definitions.tags`) from every accessory definition's `tags`, in first-seen order.

```json
{ "id": "invisible", "tags": ["invisible"], "expires_on_use": true,
  "effects": [ { "trigger": "passive", "kind": "hidden" } ] }
```

Load fails on an empty tag, or a tag repeated on one accessory.

## Mechanisms

| Mechanism | Data | Rule |
|---|---|---|
| **`tags` condition** (Unreal `UTagCondition`) | `{ "kind": "tags", "tags": ["invisible"], "mode": "all" \| "any" \| "none" }` (`all` default; 1–8 tags) | The tested character's tags match. On recipient effects it tests the recipient; on passive `modifier`/`hidden` effects it tests the holder. Each listed tag must be granted by some accessory (catches typos). |
| **Conditional modifiers** | `conditions` on a passive `modifier` | The modifier counts only while the holder meets its conditions. Modifiers are re-derived after tags on every accessory change, so it switches exactly when the status starts or ends. |
| **`amplified_by`** (damage types) | `"amplified_by": ["ambush"]` on a damage type | The attacker's attributes, each a percent increase (several multiply), applied to that type's parts **when the attack fires**, after skill scaling. It mirrors `resisted_by`. |
| **`hidden`** passive kind | `{ "trigger": "passive", "kind": "hidden" }` (conditions allowed) | The holder is hidden from **enemies**: AI minds of an enemy faction don't perceive it. Allies and neutrals still do. A target lost this way is dropped after the AI's 2 s lost-target time, then forgotten. Views carry `hidden` for presentation. |
| **`expires_on_use`** (accessory field) | `"expires_on_use": true` | Removed (with its removal effects) when the holder successfully uses **any other** accessory. Its own adding use doesn't end it. The use's numbers are computed before the removal. |
| **`cooldown_paused_by`** (activated effects) | `"cooldown_paused_by": ["invisible"]` | That effect's cooldown doesn't count down while the holder has any of those tags. |

**Ordering in a use** (`use_accessory_result`):
1. Check, pay and start the cooldown.
2. Compute the effect as it applies (skills, amplification).
3. End the holder's other `expires_on_use` accessories.
4. Apply a holder effect.

The sim dispatches attacks with the kind from step 2, so the attack that breaks invisibility still gets the invisible-only bonus, as in Kotlin.

## Example: Kotlin's Ninja

```json
{ "damage_types": [ { "id": "physical", "resisted_by": ["armor"], "amplified_by": ["ambush"] } ] }
```
```json
{ "accessories": [
  { "id": "invisible", "tags": ["invisible"], "expires_on_use": true,
    "effects": [ { "trigger": "passive", "kind": "hidden" } ] },
  { "id": "invisibility", "category": "utility",
    "effects": [ { "trigger": "primary", "kind": "add_accessory", "accessory": "invisible", "duration": 5,
                   "skills": ["cunning"], "cooldown": 4, "cooldown_paused_by": ["invisible"] } ] },
  { "id": "backstab",
    "effects": [ { "trigger": "passive", "kind": "modifier", "stat": "ambush", "op": "add", "amount": 100,
                   "conditions": [ { "kind": "tags", "tags": ["invisible"] } ] } ] }
] }
```

Using invisibility hides the Ninja from enemies for 5 s, scaled by cunning. Its cooldown waits until the status ends. The next attack deals double damage and ends the status.

## Unreal and Kotlin mapping

| Origin | Here |
|---|---|
| Unreal `UCharacterState::tags` (`FStackableTagContainer`: tag + count), fed by `UAddTags` on accessory add/remove | `Character.tags` (`TagCounts`), derived from held accessories' `tags` |
| Unreal `UTagCondition` (all/none, on the target) | `tags` condition (all/any/none) |
| Unreal `Tag_Actor_Invisible_To_Enemies`, read in AI enemy selection (on the observer, a bug) | `hidden` passive kind, tested on the target |
| Kotlin `hasPassiveEffect(…, invisible)` / `isInvisible` | `hidden` and the `invisible` tag |
| Kotlin `backstab` passive (×2 while invisible, computed at fire time) | Conditional `modifier` on an attribute plus `amplified_by` |
| Kotlin `removeOnUseAny` | `expires_on_use` |
| Kotlin `cooldownDelayEffect` | `cooldown_paused_by` |
| Unreal tags from character definitions, volumes, AI goal state | Not ported: grant them through (permanent) accessories instead |
| Kotlin `isSlowed` (slow on hit) | Not ported: it was dormant in Kotlin |

## Testing

- **`mythic_definitions`:**
  - `tags::tests`: counts and lists
  - `status_tags_and_switches_parse`
  - `invalid_status_data_fails_with_context`: tags, modes, `hidden` trigger, `cooldown_paused_by`, `amplified_by`
- **`mythic_characters/tests/accessories.rs`:**
  - `a_tag_lasts_until_the_last_accessory_granting_it_is_removed`
  - `conditional_modifiers_follow_the_holders_tags`
  - `a_status_ends_on_another_use_and_pauses_its_cooldown_while_it_lasts`
- **`mythic_ai::knowledge`:** `hidden_enemies_are_not_seen_but_hidden_allies_and_neutrals_are`
- **`mythic_sim` `step_tests`:**
  - `backstab_doubles_the_attack_that_breaks_invisibility`
  - `hidden_players_are_unseen_by_enemy_ai_until_the_status_ends`
