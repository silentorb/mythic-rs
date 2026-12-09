# Navigation

Pathfinding and crowd steering use **upstream [recastnavigation](https://github.com/recastnavigation/recastnavigation)** (Recast, Detour, DetourCrowd), compiled into `mythic_nav`. Hosts supply the level's triangles; engine navigation systems (such as Godot's NavigationServer) are not used. The AI that drives the crowd is in [ai](ai.md).

## Where the code lives

| Piece | Path | Role |
|---|---|---|
| Sources | `RECAST_ROOT` in the toolchain images | Cloned at image build (`ARG RECASTNAVIGATION_VERSION`, currently `v1.6.0`) in this repo's `docker/mythic-rs/Dockerfile` and in each consuming game's images, which pin the same version. Nothing is downloaded at build or run time. |
| `mythic_nav` | `crates/mythic_nav` | `build.rs` compiles `Recast/`, `Detour/` and `DetourCrowd/` `Source/*.cpp` plus `shim/nav_shim.cpp` with the `cc` crate (C++17; clang-cl under cargo-xwin). If `RECAST_ROOT` is missing, the build fails fast and says to rebuild the image. A thin `extern "C"` shim (opaque handle, no bindgen) sits behind a safe Rust `NavMesh`. |
| Sim resource | `mythic_sim::navigation` | `Navigation` holds the `NavMesh` and the crowd agent of each body. It lives in `Sim` beside the plain records, because it is a native resource: not `Clone`, freed on drop. |

To bump the version, change `RECASTNAVIGATION_VERSION` in `docker/mythic-rs/Dockerfile` and in every consuming game's images, then rebuild them.

## Coordinates

`mythic_nav`'s API is sim space: right-handed Z-up, meters. Recast is right-handed Y-up. `to_recast` maps (x, y, z) to (x, z, −y), and `from_recast` reverses it; this conversion exists **only** inside `mythic_nav`. Both maps are proper rotations, so winding survives: **walkable triangles are counter-clockwise seen from above (normal +Z)**. The test `ceiling_winding_is_not_walkable` guards this.

## NavMesh

`NavMesh::build(vertices, triangles, &NavBuildConfig) -> Result<NavMesh, NavError>`:

- **Pipeline.** It is a single-tile ("solo") Recast build: mark walkable, rasterize, filter (low obstacles, ledges, low height), compact heightfield, erode, distance field, regions, contours, poly mesh, detail mesh, `dtCreateNavMeshData`. Walkable polygons get flag 1.
- **Errors.** It returns an explicit `NavError`: `EmptyGeometry`, `InvalidGeometry` (bad index or non-finite vertex), `NoWalkableSurface`, or `Build(stage)` naming the stage that failed.
- **Defaults.** `NavBuildConfig::default()` targets the character capsule: cell 0.2 × 0.1 m, agent radius 0.4 m, height 1.8 m, climb 0.4 m, max slope 45°, crowd of 128 agents with radius ≤ 0.6 m.

Queries:

| Call | Detour | Use |
|---|---|---|
| `nearest_point(p, half_extents)` | `findNearestPoly` | Snap targets (flee, roaming near a master, grounding summons and obstacles). |
| `random_point_around(center, radius, &mut rng)` | `findRandomPointAroundCircle` | Roam and flee fallback. Deterministic: the shim draws from the caller's xorshift64 state. |
| `raycast_clear(from, to)` | `dtNavMeshQuery::raycast` | Line of sight (approximate: walls cut the mesh). `None` when `from` is off the mesh. |
| `debug_triangles()` | detail mesh | Debug overlay. |

## Crowd

One `dtCrowd` per navmesh:

- **Agents.** `add_agent` refuses points off the mesh, giving an explicit `None`. Agents use anticipate-turns, visibility and topology optimization, obstacle avoidance (quality 3) and separation.
- **Requests.** `request_move(agent, target)` returns `false` when the target is off the mesh; `reset_move` clears the request. `agent_move_state` reports `None`, `Pending`, `Valid` or `Failed`.
- **Updates.** `update(dt)` advances paths, steering and avoidance. DetourCrowd's internal path queue caps search iterations per update, so path searches are spread across steps.

The sim, not Detour, owns movement. The host moves bodies with collision, so each step:


1. `navigation::reconcile` drops agents of despawned bodies and adds agents for new bodies (players too, so the AI avoids them). Bodies off the mesh, such as those falling from high up, get an agent once they land within reach. It then calls `sync_agent(position, velocity)` with each body's **reported** state: small drift slides the agent's path corridor, while a jump of more than 1 m re-anchors the agent and replans its target. It also sets `max_speed` to the body's `walk_speed`.
2. The AI's `NavRequest`s go to `request_move` / `reset_move`. A rejected request reads as `Failed`.
3. `update(dt)`.
4. Steering reads `agent_velocity`. That is DetourCrowd's **desired velocity after avoidance (`nvel`), before its acceleration limit**: bodies accelerate through locomotion, and the agent's own velocity is overwritten from the body every step, so it would never build up.

## Not yet

- **Dynamic obstacles.** The navmesh is built once and never changes, so timed obstacles ([summons](summons.md)) don't carve it: AI paths ignore them, and crowd steering and the host's collision slide bodies along them. Carving them (for example DetourTileCache obstacles on a tiled build, or rebuilding the tiles they touch) is planned as its own step (CompuQuest porting gap C12).

## Testing

- **`cargo test -p mythic_nav`** (in the `mythic-rs` image, which has `RECAST_ROOT`):
  - coordinate round trip
  - a floor with a block builds
  - empty and invalid geometry give explicit errors
  - ceiling winding is not walkable
  - nearest point snaps to the floor
  - random points stay nearby and are deterministic
  - a raycast is blocked by the block
  - a crowd agent walks around the block without entering it
  - off-mesh agents and targets fail explicitly
- **`mythic_sim`:** perception through walls, and sim-level chase and flee on a real navmesh ([ai](ai.md#testing)).
