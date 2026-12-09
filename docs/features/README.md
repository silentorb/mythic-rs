# Feature contracts (read on demand)

**Source of truth** for the gameplay crates' contracts: records, rules, data formats, step order and their unit tests. **Do not** open every file for general tasks.

1. Skim the **trigger** lines below.
2. If a trigger matches your current task, read **only** that file (and the docs it links to as needed).

Contracts are engine-agnostic: they say what the host supplies and receives, not how a particular engine does it. Hosts reach the crates through `mythic_ffi` (`include/mythic.h`). The Godot host is mythic-godot, whose [docs](../../../mythic-godot/docs/README.md) cover the Godot side (session and step exchange, physics services, input, presentation); each game documents its own side (its composition, scenes, data, playbooks) in its repo, for Marloth Rogue `marloth-rogue-godot/docs/technical/features/`.

| File | Read when… |
|------|------------|
| [world-and-characters.md](world-and-characters.md) | **Player / Character / Body / Controller** records and invariants (`mythic_world`), **possession** and player↔AI swap, the per-physics-frame **step pipeline** (`mythic_sim`), controllers and intents. |
| [stats-resources.md](stats-resources.md) | **Attributes / resources** (health, stamina, walk speed…), the `f64` model and modifier fold (`mythic_resourceful`), the `stats` / `characters` **data documents** and loading (the full document list) (`mythic_definitions`), core stats, character stat operations. |
| [accessories.md](accessories.md) | **Accessories** (items, equipment, buffs, debuffs, traits, abilities): effect triggers and kinds, the `accessories` document and its validation, duplicates, durations and cooldowns, use and `UseOutcome`/`Unmet`, **recipients** (self, raycast, area) and **conditions** for heals, buffs and debuffs on others (`mythic_accessories`, `mythic_combat::effects`). |
| [action-categories.md](action-categories.md) | **Action categories** (player action buttons) and why they replace quick slots: the `action_categories` document, accessories naming a category, the active (first held) accessory per category, category input masks, the wielded accessory, host bindings (`use_<id>`). |
| [ai.md](ai.md) | **AI** (`mythic_ai`): `Intellect` knowledge / decision / actuation, steering, goals (heal, attack, flee, roam), **abilities** the AI uses (heals, concealment, summons, zones), think **scheduling across frames**, **factions** (`mythic_factions`), character AI profiles, what is not ported yet. |
| [combat.md](combat.md) | **Combat** (`mythic_combat`): attack dispatch (melee spheres and slashes, missiles), hit resolution and wounds, damage and allies, death, corpses, respawn, step order, `Sim` views and events. |
| [damage-types.md](damage-types.md) | **Damage types** as data: the `damage_types` document, typed damage parts on attacks, resistances as attributes (armor included), per-part `Damaged` events, untyped debug damage, the C ABI's type ids. |
| [statuses.md](statuses.md) | **Statuses as accessories** and **tags** they grant (counted, so the last granting accessory ends a tag): the `tags` condition, conditional modifiers, damage `amplified_by`, the `hidden` kind (AI perception), `expires_on_use`, `cooldown_paused_by`; Kotlin's invisibility and backstab as data. |
| [hazards.md](hazards.md) | **Damage over time** (tick `damage` with intervals, sourced statuses), **hazard zones** (placed areas re-applying a status), **area missiles** (pitch, gravity, fuse, resting, blast with falloff), `Exploded` and the zones view. |
| [summons.md](summons.md) | **Summons** (AI characters serving a master for a lifetime: `summon`, placement in front, `master` and master-linked allies, dismissal and character removal, roaming near the master) and **obstacles** (timed boxes the host stands as colliders), the obstacles view. |
| [skills.md](skills.md) | **Skills** (Kotlin proficiencies): skills as attributes, the `skills` document and its data-defined scaling rule (base, per level, combine modes), effects naming skills, what scales (damage, resource amounts, durations) and when. |
| [locomotion.md](locomotion.md) | **Movement rules** (`mythic_characters::locomotion`): template-parity velocity, jump, strafe/backward multipliers, the sim-decides / host-collides split. |
| [navigation.md](navigation.md) | **Pathfinding / navmesh / crowd** (`mythic_nav`, `mythic_sim::navigation`): upstream Recast + DetourCrowd, `RECAST_ROOT`, the Z-up API, body↔agent sync. |
| [physics-services.md](physics-services.md) | **Physics services** (`mythic_combat::services`): the sim → host ray/sphere query protocol, one-step latency, result rules. |
