# AI

Related: [navigation](navigation.md) (pathfinding), [combat](combat.md), [locomotion](locomotion.md), [accessories](accessories.md), [statuses](statuses.md), [hazards](hazards.md), [summons](summons.md).

The AI drives a body through an **AI controller**, the same way a player drives one through a player controller ([records](world-and-characters.md)). This is a port of the Unreal `Source/Intelligence` module. Its design rules carry over:

1. **Plain data plus free functions.** AI state is plain records (`Intellect`). Free functions in `mythic_ai` change it (steering lives in `mythic_characters::steering`). There are no AI objects and no trait hierarchies.
2. **Flat.** The decision is a fixed-priority chain of `if`s over a `Goal` enum, and actuation is one `match` on that goal. Do not add behaviour trees, utility scoring or blackboards. Add a goal and a branch instead.
3. **Spread across frames.** Minds think on a schedule, not every step (see [Schedule](#schedule)).
4. **Layered.** Each layer reads the one before it, and later layers push feedback back only through plain fields (`GoalStatus`, the attack blacklist).

## Records (`mythic_ai`)

| Record | Unreal | Holds |
|---|---|---|
| `Intellect` | `FIntellect` | `knowledge`, `decision`, `actuation`, `next_think_tick`, `last_think_time` |
| `Knowledge` | `FKnowledge` + `UAIPerceptionComponent` | `known: Vec<KnownCharacter { character, location, seen_at }>` |
| `Decision` | `FDecisionState` | `goal`, `previous_goal`, `nearest_known_enemy`, `reevaluation` (seconds on the current goal type), `timers`, `attacking_blacklist`, `alerted` (it has known of an enemy; Kotlin `isAlerted`, never cleared) |
| `Goal` | `GoalType` + `FDecisionGoalState` | `Idle`, `Roam { destination }`, `Flee { from }`, `Attack { target }`, `Heal { target }` (itself or an ally; Kotlin's healing goals). Goal changes compare the variant only (`same_kind`), as Unreal compared `GoalType`. |
| `Actuation` | `FActuation` | `status: GoalStatus` (`Pursuing`/`Completed`/`Unachievable`), `move_target`, `face_target`, `timers`, `short_term_thinking` |
| `Timers` | `FIntellectTimers` | 4 slots keyed by `TimerId` (an enum, not `FName`). `with_timer` rate-limits. When every slot is full, the timer furthest through its duration is replaced. |

`ControllerKind::Ai(Intellect)`. `mythic_characters::lifecycle::create_ai_controller` makes a fresh mind.

The AI never reads `World`. Each think gets a `ThinkContext` built by the sim, which holds:

- `me`: an `Observer` (character, position, faction, `AiProfile`, its `master`'s position when it is a summon whose master is alive and embodied, `master_character`, `health` as a fraction of its maximum, and whether it is `hidden`)
- `others`: every embodied character as `Observed` (character, position, faction, `hidden`, `health` fraction, `master`)
- `factions`, and the navmesh (for queries)
- `attacks` and `abilities`: what its held accessories can do ([combat](#combat), [abilities](#abilities))
- `movement`: this body's crowd `MoveState`
- `now`, and `elapsed` (seconds since this mind last thought)

## Layers (think order)

`mythic_ai::think` runs `knowledge::perceive`, then `decision::update_decision`, then `actuation::on_goal_changed` (only if the goal type changed; it clears actuation timers and facing and requests `Stop`), then `actuation::actuate`. It returns at most one `NavRequest` (`MoveTo(point)` or `Stop`), which the sim hands to the body's crowd agent.

**Knowledge (`knowledge.rs`).** A character is seen when it is within `AiProfile.sight_range` and a **navmesh raycast** from the viewer reaches it. This approximates line of sight, because walls cut the navmesh. A viewer that is off the mesh (mid-jump) sees freely. **Hidden enemies** (characters holding a [`hidden` status](statuses.md) whose faction is an enemy of the viewer's) are skipped; allies and neutrals still see them. Seen characters update their last-known location and time. Characters unseen for 10 s are forgotten. `known_location(…, max_age)` is Unreal's `getActorLocation(actor, maxAge)`.

**Decision (`decision.rs`, port of `routeDeciding` with Kotlin's `updateGoals` order).**

1. Clear the attack blacklist every 3 s. Re-select `nearest_known_enemy` every 0.1 s, or when there is none. The nearest enemy is the closest known, embodied, non-blacklisted character whose faction is an **enemy** ([factions](#factions)). Finding one sets `alerted`.
2. **Heal itself** (Kotlin `checkSelfHealing`): at or below **⅔** health (`HEAL_BELOW`) with a ready heal that reaches itself, choose `Heal { me }`.
3. **Heal an ally** (Kotlin `checkHealing`): with a ready heal that reaches allies, choose `Heal { ally }` for the ally seen within 2 s with the lowest health fraction, if it is at or below ⅔. Allies are the same or an allied faction, or master-linked (`ThinkContext::is_ally`, the sim's rule).
4. If there is a nearest enemy and the character is a **combatant**, choose `Attack { nearest }`. `reevaluation` resets when the current target is still valid (embodied and seen within 2 s) or after 1 s.
5. Else, unless the character is **fearless**, choose `Flee { nearest }` when the nearest enemy is within **15 m**.
6. Else **roam**, as its profile's `roaming` allows: `always`; `when_alerted` once `alerted` (Kotlin `roamWhenAlerted`); `never`. A character that may not roam is `Idle`. A new destination (a random navmesh point within **70 m**, followed by a 0.5 s `short_term_thinking` pause) is chosen when the goal becomes roam or actuation reports the old one is not `Pursuing`. A character with a master roams near it instead (Kotlin `getAnchoredRoaming`): 2–10 m from the master in a random direction, snapped to the navmesh ([summons](summons.md)). With no navmesh, or no reachable point, the goal is `Idle`.

`reevaluation` grows while the goal type holds and resets when it changes. Dead characters' bodies are corpses, which are not observed and do not think ([combat](combat.md#death-corpses-respawn)), so a dead target drops out of `Attack`. Stuns and roots are not modelled yet, so "can fight" means `combatant` and "can move" is always true.

**Actuation (`actuation.rs`).** While `short_term_thinking > 0` it counts down and does nothing.

- **Roam.** Request `MoveTo(destination)` once. Within 1.5 m (horizontal), set `Completed` and stop. If the crowd reports the move `Failed`, or 20 s pass, set `Unachievable`. If the crowd dropped the request (`MoveState::None`, for example after a navmesh rebuild), ask again.
- **Flee** (port of `findFleeLocation`). Every 0.3 s, move to the navmesh point nearest a spot 20 m straight away from the pursuer. Otherwise move to a random reachable point within 40 m, as long as it is more than 3 m from the pursuer.
- **Attack** (`attack()`).
  - **Lost target.** If the target was not seen within 2 s, the mind goes `Idle`, blacklists the target, clears the nearest enemy and stops.
  - **Which location.** It tracks the target's real position when within 5 m of it, or when that position is within 5 m of the last-known one. Otherwise it tracks the last-known location.
  - **Range.** `attack_range(attacks)` = 0.9 × the longest weapon's reach (Unreal `getAttackRange`), or `ATTACK_RANGE` (2 m) without weapons.
  - **Facing.** It faces the target when in range or within 3 m.
  - **Firing** (see [combat](#combat) and [abilities](#abilities)). Every think, before the movement timer, when the target is currently observed.
  - **Movement.** It re-requests at a rate lerped from 0.05 s (close) to 0.3 s (far), and stops at `range − 0.75 m`. Only weapons set the range, so a character whose only abilities are summons or zones still closes to 2 m.
- **Heal** (`heal()`). On itself: request the heal at once. On an ally: walk toward it (re-requested every 0.3 s) until within 0.9 × the heal's reach (3D, as the sim checks), then stop, face it and request the heal. Without the ally or a ready heal it does nothing; the next decision picks another goal.

**Steering (`mythic_characters::steering`, every step).** `steer(pose, crowd_velocity, face_target, walk_speed, turn_rate, dt)` produces the same `MoveIntent` a player produces:

- `move_local` is the crowd velocity's direction in the body frame. Locomotion applies speed, strafe and backward multipliers, so AI and players share [locomotion](locomotion.md).
- The yaw delta turns toward `face_target`, otherwise toward the move direction. It is clamped to `turn_rate · dt`.
- Below 15% of walk speed the body stands still, because locomotion normalizes direction and would otherwise turn a tiny arrival velocity into full speed.

## Combat

The sim builds `ThinkContext.attacks: &[AttackOption { accessory, range, ready }]` for the thinker: one per held accessory whose `primary` effect is `melee` or `missile`. `ready` means off cooldown and affordable.

- `ready_attack(attacks, distance)` (Unreal `getReadyAttackAccessory`) picks the **ready** option with the **shortest** reach for which `distance ≤ 0.9 × range`. So a character holding both a short melee attack and a missile attacks in melee up close and fires from afar.
- `attack()` stores `ActionRequest { accessory, target }` in `Actuation.action`. The sim takes it right after the think and uses that accessory's primary directly through `mythic_accessories::use_held_accessory` (whatever its [action category](action-categories.md); nothing is equipped), aimed from the eye at the target body's torso ([combat](combat.md#attacks)).
- Line of sight: the target must be observed this think (perception already uses the navmesh raycast). There is no separate obstruction trace; walls stop missiles through the physics services.

## Abilities

The sim also builds `ThinkContext.abilities: &[AbilityOption { accessory, ready, ability }]`: the thinker's other held accessories the AI knows how to use, recognised from what their `primary` effect does (no data flags; `mythic_ai` cannot read definitions, so the sim classifies them):

| `Ability` | Recognised by | Used |
|---|---|---|
| `Heal { reach, own, allies }` | `modify_resource` raising **health**. `reach` from the recipient: `Holder`, `Target { range }` (raycast) or `Area { range }`. `own` / `allies`: whether its `relationship` conditions admit `self` / `ally` (no condition admits both; a holder heal is `own` only) | by the [heal goals](#layers-think-order) |
| `Conceal` | `add_accessory` to the holder of a status with a passive `hidden` effect ([statuses](statuses.md)) | in combat, on itself |
| `Summon` | `summon` ([summons](summons.md)) | in combat, in front of itself |
| `Zone(reach)` | `zone` ([hazards](hazards.md)): `AtTarget` (`place: target`), `AtSelf { radius }` (`place: self`), `Aimed { range }` (`place: aim`) | in combat, at its target |

Anything else (a buff such as `haste`, a harmful `modify_resource`, an obstacle) is not used by the AI.

In combat (`combat_action`, Kotlin `processCombatTarget`), each think picks the first of:

1. a ready **conceal** when it is not hidden, on itself. Its next use of anything ends the status (`expires_on_use`), so an assassin approaches unseen and its first strike breaks cover.
2. a ready **zone** that lands on the target: `AtTarget` always, `AtSelf` within 0.9 × its radius, `Aimed` within 0.9 × its range.
3. the ready **weapon** that reaches (`ready_attack`).
4. a ready **summon** (Kotlin chose a summon only when no attack won).

Self uses name the thinker as the `ActionRequest` target. Every use goes through the same path as a player's: costs, cooldowns, conditions and `expires_on_use` all apply.

## Schedule

`mythic_ai::schedule`:

- **Interval.** Each mind thinks once every `THINK_INTERVAL_TICKS` (6, about 0.1 s at 60 Hz). Its first think is at `tick + controller_id % 6`, so minds created together are spread across the interval.
- **Budget.** No step runs more than `MAX_THINKS_PER_STEP` (8) thinks. The most overdue run first, and anything over the budget runs on the next step. Every mind still thinks; it just thinks less often.
- **Elapsed time.** Each think gets the real seconds since its own last think, so timers and `reevaluation` are rate-independent.
- **Every step.** Steering runs every step for every AI body; it only reads the crowd.
- **Path searches.** DetourCrowd caps path-search iterations per update, which spreads them across steps ([navigation](navigation.md)).

## Sim step

`Sim::step` runs these stages ([step pipeline](world-and-characters.md#step-pipeline-once-per-physics-frame)):

1. reports
2. accessories
3. AI (`Sim::update_ai`):
   1. Reconcile crowd agents with living bodies (players included, so the AI avoids them; corpses have none).
   2. Think for the due minds (corpses excluded), apply their `NavRequest`s and collect their `ActionRequest`s.
   3. `crowd.update(dt)`.
   4. Steer every AI body.
   5. Apply the collected attacks ([combat](combat.md#step-order)).
4. intents (`intent::resolve` uses the steering intent for AI controllers)
5. locomotion
6. commands

Without definitions or a navmesh, AI bodies get an idle intent.

The sim owns one xorshift64 `rng` (fixed seed), which only AI point picks advance. Given the same inputs, a run replays exactly.

## Factions

The `factions` document lists faction names and symmetric `relationships` (`enemy` / `neutral` / `ally`). `mythic_factions` precomputes an N×N matrix at load. It follows Unreal `URelationshipUtility`:

- the same faction is `Ally`
- listed pairs apply both ways
- unlisted pairs are `Neutral`
- a character without a faction (unaligned) is `Neutral` to everyone

A summon copies its master's faction when it is summoned, so it targets and is targeted like its master. Effect conditions and the harm rule also treat master-linked characters as allies whatever their factions ([summons](summons.md)); target choice reads factions only.

The data is rejected when it has a duplicate faction or pair, an unknown name, a self-relationship, or an unknown type. Character definitions take an optional `"faction"`, copied into `Character.faction` at creation.

## Character AI profile

The optional `"ai"` object on a character definition becomes `AiProfile`:

| Key | Default | Meaning |
|---|---|---|
| `combatant` | `false` | Pursues known enemies (`Attack`) instead of fleeing them. |
| `fearless` | `false` | Never flees (Unreal `Tag_Actor_Intelligence_Fearless`). |
| `sight_range` | 25 m | Perception radius. Must be positive. |
| `turn_rate` | 2π rad/s | Steering yaw limit (Unreal `maxTurnRate`). Must be positive. |
| `roaming` | `always` | When it roams with nothing better to do (Kotlin `Personality.roaming`): `always`, `when_alerted` (stands still until it first knows of an enemy, then roams for good) or `never`. |

## Not ported yet

These are deferred to later sessions: resource gathering and delivery (`ResourceGathering*`), stealth damage (Unreal's draining stealth resource; hiding itself is the `hidden` status), the async obstruction trace before firing (perception's line of sight stands in), a random `accessoryOffset` when attacking, `isCharacterBusy` / `canMove` checks (they need stuns), the `Tag_State_Fighting` tag on goal change, Kotlin's parenting goal and scripted path destinations, and Kotlin's consumable food.

Not yet for [abilities](#abilities):

- Using buffs and mobility (`haste`, dash) or obstacles (the ice wall). Kotlin's AI never did.
- Recognising heals over time (a status that ticks health), and line of sight for zones placed at the target.
- Keeping distance (kiting): a character whose only abilities are summons or zones still closes in.
- Perceived health is exact (Kotlin also read it directly).

## Testing

Unit tests (`cargo test -p mythic_ai -p mythic_characters -p mythic_factions -p mythic_sim`; fixture data: a snapshot of Marloth's `data/`):

- timers (`mythic_ai::timers`)
- perception range, memory and forgetting, walls blocking sight (`mythic_ai::knowledge`)
- decision: attack nearest, flee near enemy only, fearless, neutral and ally ignored, blacklist, reevaluation, roam renewal, roaming near a master, healing itself below ⅔ (not above, not on cooldown), healing the most wounded ally (not whole allies, enemies or with a self-only heal), master-linked allies, roaming per profile (`mythic_ai::decision`)
- actuation: roam request and arrival, failed and timeout, pause, flee direction, attack approach and stop, losing the target, goal-change stop, weapon choice by range and readiness, firing in range, combat ability order and zone reach, walking to an ally then healing it, healing itself (`mythic_ai::actuation`)
- combat through whole steps, with fixture characters: the wanderer claws, the spitter spits then claws, the dead are ignored; with ability data: a medic heals itself, a healer walks to a wounded ally and mends it, an assassin vanishes and its strike ends the status, a sage summons a pet, a pyro rings the hero with fire, a sentry stands until alerted then roams (`mythic_sim` `step_tests`)
- ability classification of held accessories (`mythic_sim::sim` tests)
- steering yaw convention and local mapping (`mythic_characters::steering`)
- schedule spread and budget (`mythic_ai::schedule`)
- factions (`mythic_factions`)
- sim integration on a real navmesh (`mythic_sim::sim` tests): a lone AI roams at definition speed, a combatant chases a visible enemy and stops in range, an enemy behind an obstacle is not perceived, a non-combatant flees, a summon roams near its master, every mind thinks within one interval, and a failed navmesh build is explicit
