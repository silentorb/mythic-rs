# Physics services

The sim decides; the host's physics collides. When a rule needs spatial queries against the level and the bodies (attack hits), the sim **asks** through typed physics queries and the host **answers** before the next step. This is separate from the client surface (input, reports, commands).

Code: `mythic_combat::services`. Consumer: [combat](combat.md). Records and step: [world and characters](world-and-characters.md).

## Protocol

1. After `Sim::step`, `Sim::queries()` holds this step's `PhysicsQuery`s (valid until the next step). The host copies them.
2. Before the next step, the host answers every query and calls `Sim::apply_service_reply(results)`.
3. The sim applies the results at the **start** of that step.

So every hit lands one physics step after its query (about 17 ms at 60 Hz). A query with no results hit nothing. Results are only meaningful for the immediately preceding step's queries; anything else is counted as unknown and skipped.

## Queries (sim coordinates, RH Z-up)

| Shape | Fields | Results |
|------|--------|---------|
| `QueryShape::Ray` | `from` → `to`, `PhysicsQuery.exclude` | At most one: the first hit on world or a living body (missile segments and raycast recipient effects) |
| `QueryShape::Sphere` | `center`, `radius`, `PhysicsQuery.exclude` | One per living body overlapping (world is ignored) |

`PhysicsResult { query, hit: Hit::World | Hit::Body(body), point }`: the contact point for rays, the body position for spheres. Hosts must not report hits on corpses (they are not living bodies); the sim also ignores them.

## Testing

- `mythic_sim`'s `step_tests` answers queries with a stand-in (ray marching against body capsules and an optional wall plane) to test the protocol and rules exactly.
