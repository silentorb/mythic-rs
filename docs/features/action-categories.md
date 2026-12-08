# Action categories

**Each action button stands for one kind of action, not for whatever accessory sits in it.** A game declares its **action categories** in data (for example melee, ranged and mobility). Each accessory a player can use names one category. The category's buttons always use that category's **active accessory**: the first one the character holds in it. There is no slot to select and nothing to equip.

Related:
- [accessories](accessories.md): primary and secondary effects, `UseOutcome`
- [AI](ai.md#combat): AI uses accessories directly
- [world and characters](world-and-characters.md): `PlayerInput`, the step

Code:
- `mythic_definitions::action_categories`: the document, `ActionCategoryId`, `CategoryMask`
- `mythic_accessories`: `active_in_category`, `use_category`, `use_accessory`, `wielded`

## Why

Categories make it easier for players to switch between different loadouts of accessories in their heads. A fully open set of slots, where any action can sit anywhere, gives every loadout a different layout. Restricting each button to a common pattern of use means a button always means the same kind of action, whatever the loadout: melee is always melee, mobility is always mobility. Players keep one consistent mental model while juggling accessories.

## The `action_categories` document

```json
{ "action_categories": [
    { "id": "melee", "description": "optional" },
    { "id": "ranged" },
    { "id": "mobility" }
] }
```

- Ids are unique and non-empty. `ActionCategoryId` is the position in this list.
- At most `MAX_ACTION_CATEGORIES` (8) categories, because input masks and views are fixed-size.
- Order matters. It sets the order of the input bits, the view's category order (the HUD) and the fallback wielded accessory.
- A game with no player actions ships `{ "action_categories": [] }`.

The document is required. It loads after `skills` and before `accessories`.

## Accessories name a category

```json
{ "id": "missile_wand", "category": "ranged",
  "effects": [ { "trigger": "primary", "kind": "missile", "damages": [ { "type": "physical", "amount": 20 } ],
                 "speed": 20, "range": 40, "cooldown": 0.4 } ] }
```

- `category` (optional) names a declared category. It is only allowed on an accessory that has a `primary` or `secondary` effect. Anything else fails with "has a category but nothing to activate".
- An activatable accessory without a category can't be used by players. AI can still use its attacks.
- Characters simply hold accessories (`"accessories": [...]`). The old `slots` field is gone and is rejected as unknown.

## Active accessory, use and wielding

- **Active accessory** (`active_in_category`): the first accessory the character holds whose category matches, in the order acquired. It is derived on demand and never stored. So when the active one is removed or expires, the next one held in that category takes over, and dying or respawning needs no bookkeeping.
- **Use** (`use_category`): the category's active accessory, with its first effect for the action (`primary` or `secondary`). Life, body, cooldown and cost are checked, then it pays, starts the cooldown and applies the effect, skill-scaled, as `use_accessory` does ([accessories](accessories.md#runtime)). With no active accessory, or no effect for that action, the result is `NothingToUse`.
- **Wielded** (`wielded`): the active accessory of `Character.last_used_category`, which a successful category use sets. Before any use, or once that category is empty, it falls back to the first category that has an active accessory. It's what the player holds in view (the first-person view model). AI use doesn't change it.

## Input and the step

- `PlayerInput.use_primary` and `use_secondary` are `CategoryMask`s (bit *i* = category *i*): the category buttons pressed or held this step.
- Each step, for every category in declaration order, the primary use runs if its bit is set, then the secondary. Several categories in one step all fire.
- A held button simply retries each step, so it fires the moment the cooldown ends.
- The acting character is the one embodied by the body the player's controller possesses, as before ([accessories](accessories.md#in-the-sim-step)).

## Views

`Sim::player_view` reports:
- `categories[MAX_ACTION_CATEGORIES]`: `CategoryView { definition, cooldown }` per category (the active accessory's definition index, and the largest remaining-cooldown fraction of its activated effects)
- `category_count`
- `wielded`: the definition index

## Hosts

**C ABI:**
- `MythicPlayerInput.use_primary_categories` / `use_secondary_categories` (bit *i* = category *i*)
- `MythicPlayerView.categories[MYTHIC_MAX_ACTION_CATEGORIES]`, `category_count`, `wielded_definition`
- `mythic_sim_action_category_count` and `mythic_sim_action_category_id` name the categories so a host can bind them

**Godot** ([mythic-godot input](../../../mythic-godot/docs/input.md)): category `x` is bound to the input action `use_x`, plus an optional `use_x_secondary`. A missing `use_x` stops the session from starting, with an error naming the category.

## Kotlin and Marloth mapping

| Origin | Here |
|---|---|
| CompuQuest (Kotlin) `AccessorySlot` (primary, utility, mobility, consumable, passive) and a button per category | Data categories with per-category buttons. CompuQuest declares its own at the port. |
| Kotlin `activeAccessories` (the first held of each category) | `active_in_category` (derived, not stored) |
| Kotlin `equipPrevious` (restore the weapon after a utility use) | Not needed: nothing is equipped, so using one category never changes another |
| Marloth quick slots 1–4 and an equipped accessory | Removed. Marloth's placeholder loadout maps to melee, ranged and mobility. |

## Testing

- **`mythic_definitions`**
  - `action_categories::tests`: masks; document validation (duplicate, empty id, more than 8, unknown field)
  - `accessory_categories_are_validated`: unknown category, category without an activated effect, `slots` rejected
  - `missing_or_unknown_documents_fail`
  - `shipped_data_loads`: the fixture's categories
- **`mythic_characters/tests/accessories.rs`**
  - `each_category_has_its_first_held_accessory_active`
  - `each_category_button_uses_its_own_accessory`: primary vs secondary, `last_used_category`, wielded
  - `ai_uses_any_held_accessory_directly`
  - `removing_the_active_accessory_falls_back_to_the_next_held`
  - `uncategorised_accessories_are_not_player_usable`
- **`mythic_sim` `step_tests`**
  - `player_view_shows_categories_wielded_and_cooldowns`: also two categories in one step
  - the combat tests use category input
- **`mythic_ffi`**: `damage_type_and_action_category_ids_resolve_after_loading`
