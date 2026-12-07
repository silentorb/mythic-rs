# Locomotion

Body movement keeps the **feel of a stock kinematic first-person character** (Godot's `CharacterBody3D` template, which the rules match exactly at default stats). The work is split between the two sides:

- **The sim decides velocity** with the pure function `mythic_characters::locomotion::next_velocity`.
- **The host does collision**: it moves the body with sliding collision and reports whether it is on the floor.

Records and pipeline: [world and characters](world-and-characters.md). Stats: [stats-resources](stats-resources.md).

## Rules (template parity)

`next_velocity(params, intent, body, dt)` uses the body's last reported state (velocity, `on_floor`, and `gravity` as the host reports it). In the sim's RH Z-up frame:

1. If not on the floor: `velocity += gravity * dt`.
2. If `intent.jump` and on the floor: `velocity.z = jump_velocity`. Jump is an edge: the host sets it only on the press.
3. `direction = rotate_z(yaw) * scale(normalize(intent.move_local))`.
   - Any non-zero input is normalized, as in the template, so analog magnitude is discarded.
   - `scale` multiplies the sideways component by `strafe_speed`, and a backward component by `backward_speed` (Unreal's movement modifiers). At ×1.0 this is exactly the template.
   - Yaw is counter-clockwise about +Z with 0 facing +Y, so forward = (−sin yaw, cos yaw) and right = (cos yaw, sin yaw).
4. If the direction is non-zero: horizontal velocity = `direction * walk_speed`. Otherwise each horizontal component = `move_toward(v, 0, walk_speed)`. That's the template's per-frame `SPEED` step, so the body stops almost immediately.


Params come from the body's **character stats** (`LocomotionParams::from_stats`, see [stats-resources](stats-resources.md)), once per step. These values give exactly the template's movement:

| Param (stat) | Template value | Template name |
|-------|-------|---------------|
| `walk_speed` | 5.0 m/s | `SPEED` |
| `jump_velocity` | 4.5 m/s | `JUMP_VELOCITY` |
| `strafe_speed` | ×1.0 | (none) |
| `backward_speed` | ×1.0 | (none) |
| gravity | reported by the host | `get_gravity()` |

The host runs the step once per physics frame, in the template's order: the sim decides velocity from the previous move's result, then the host moves the body.

## Testing

Unit tests (`cargo test -p mythic_characters`, exact; fixture data: a snapshot of Marloth's `data/`):
- Forward reaches walk speed in one step.
- Strafe and back move at full speed.
- Diagonal and partial input are normalized.
- Yaw +90° maps forward → −X and right → +Y.
- With no input, the body stops via `move_toward`.
- Strafe/backward multipliers scale only their own axis.
- The fixture `player` gives exactly the template params, and `wanderer` gives 3.0 (its `plodding` accessory: −40%).
- Gravity applies only when airborne.
- Jump works only from the floor.
