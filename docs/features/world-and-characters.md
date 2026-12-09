# World and characters

The character rig separates **who a character is** (Character record), **where it is in the world** (Body), and **what drives it** (Controller), plus the **Player** who may play a character. All of them live in `mythic_world` as plain data in a `World`. Free functions in `mythic_characters` change them (`lifecycle`, `possession`), and so does `mythic_sim`'s per-step pipeline. None of them are engine objects: the host presents each Body as a kinematic character body and holds no other character state.

Related: [locomotion](locomotion.md) (movement rules), [stats-resources](stats-resources.md), [accessories](accessories.md), [ai](ai.md), [combat](combat.md). Coordinates are right-handed Z-up; hosts convert at their boundary.

## Records and associations

| Record | Fields (phase 1) | Association |
|--------|------------------|-------------|
| **Player** | `controller`, `character: Option` | Owns exactly one **Player controller** (created with it). Optionally names the Character it plays. |
| **Character** | `body: Option`, `definition`, `stats` (`StatBlock`), `accessories`, `modifiers` (derived from accessories), `faction: Option`, `master: Option`, `lifetime: Option` | The persistent record, created from a character definition (the `characters` data document). It survives with no body (`despawn_body`) and can get a new one (`spawn_body`). A summon has a `master` and a `lifetime`, and is removed when dismissed ([summons](summons.md)). Stats: [stats-resources](stats-resources.md). Accessories: [accessories](accessories.md). Faction: [ai](ai.md#factions). |
| **Body** | `character`, `pose {x,y,z,yaw,pitch}`, `velocity`, `on_floor`, `gravity` | Embodies exactly one Character. Holds the last state the client reported. |
| **Controller** | `kind: Player(PlayerId) \| Ai(Intellect)`, `body: Option` | Drives at most one Body. |


Ids are `u32` newtypes (`PlayerId`, `CharacterId`, `BodyId`, `ControllerId`; `mythic_ids`), start at 1, and are never reused, so hosts can use `0` as "none". Tables are `Vec`s, ready for several local players in one session.

### Invariants

- A character has at most one body. `spawn_body` on an embodied character fails with `CharacterAlreadyEmbodied`.
- A body has at most one controller, and a controller has at most one body. `possess(controller, body)` takes the body from any previous controller and drops the controller's own previous body.
- `despawn_body` removes the Body, sets `Character.body = None` if that was the character's current body (a corpse left behind by a respawn no longer is), and clears any controller's link to it. The Character, and the Player's link to it, persist.
- Characters persist, except summons: `lifecycle::remove_character` removes a dismissed summon (or one whose corpse expired) with every body linked to it and the AI controllers possessing them ([summons](summons.md)). Records naming it keep its id; lookups find nothing.
- A dead character's body is a **corpse** (`Body.corpse`) until removed; a respawned player character gets a new body while its corpse lingers ([combat](combat.md#death-corpses-respawn)).
- Unknown ids return explicit `SimError`s (`UnknownPlayer/Character/Body/Controller`). Nothing panics.

### Swapping control

Player and AI controllers are interchangeable. Handing a body from the player to the AI is one call, `possess(ai_controller, body)`, and handing it back is `possess(player_controller, body)`. The host's body never learns which controller drives it.

## Step pipeline (once per physics frame)

The host runs one bulk exchange per physics frame. It sends, in RH Z-up:

- **Reports:** one `BodyReport` per live body (pose, velocity, on-floor, gravity).
- **Service results:** the answers to last step's physics queries ([physics services](physics-services.md)).
- **Player input:** one `PlayerInput` per local player (move vector; jump edge; `use_primary`/`use_secondary` category masks, see [action categories](action-categories.md)).

`Sim::step` then:

- Apply last step's hits (damage, deaths) ([combat](combat.md#step-order)).
- Apply the reports to the Body records. Reports for unknown bodies are skipped and counted, which is an explicit outcome and not fatal.
- Count down corpse and respawn timers (removing corpses, respawning players).
- Update every character's accessories (durations, cooldowns, `rate × dt` effects), then apply the players' category activations ([accessories](accessories.md#in-the-sim-step)). Stat changes take effect in the same step; attacks queue queries or launch missiles.
- Run the AI ([ai](ai.md#sim-step)): sync crowd agents to the living bodies, think for the minds due this step, advance the DetourCrowd, steer each AI body from its agent's velocity, then apply the AI's attacks.
- Advance missiles (queueing a ray per missile).
- Resolve each possessing controller's `MoveIntent`. A Player controller passes its player's input through. An AI controller uses its steering intent (idle without a navmesh).
- Compute each body's velocity with `locomotion::next_velocity`.
- Bodies with no controller, and corpses, get an idle intent, so they still fall and stop.

It returns one `BodyCommand` per body, in body order, each carrying a velocity and look deltas (the host applies the look, sets the velocity and moves the body with collision), plus this step's events, missiles and physics queries for the host to present and answer.

Setup calls are made once per spawn, not per frame (`mythic_characters::lifecycle` / `possession`): `create_player`, `create_character`, `assign_character`, `create_ai_controller`, `spawn_body`, `despawn_body`, `possess`, `unpossess`.

### Controllers

| Kind | Logic | Where |
|------|-------|-------|
| `Player(PlayerId)` | Passes that player's `PlayerInput` (supplied by the host) through as the intent. Look is the host's: it applies player look to the body directly and reports it. | `mythic_characters::intent` |
| `Ai(Intellect)` | Knowledge → decision (idle / roam / flee / attack) → actuation → DetourCrowd → steering. See [ai](ai.md). | `mythic_ai`, `mythic_characters::steering`, `mythic_sim::navigation` |

Controllers are records only; hosts have no controller objects.

## Testing

Unit tests (`cargo test -p mythic_characters -p mythic_sim`):

- Lifecycle: create player/controller; spawn links both ways; double spawn fails; despawn keeps the character and respawn re-links; unknown ids fail. Death and respawn: [combat](combat.md#testing).
- Possession: possess, steal, swap player↔AI, unpossess, unknown ids.
- Intent: player passthrough; AI uses its steering intent or idles. AI layers: [ai](ai.md#testing).
- Step: one command per body in order, reports update records, unknown reports counted, swap changes the driver, uncontrolled bodies still fall.
