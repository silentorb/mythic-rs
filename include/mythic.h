#ifndef MYTHIC_H
#define MYTHIC_H

#include <stddef.h>
#include <stdint.h>

/* C ABI over the mythic simulation (crates/mythic_ffi). Engine-neutral. */

#ifdef __cplusplus
extern "C" {
#endif

#define MYTHIC_OK 0
#define MYTHIC_ERR_INVALID_ARGUMENT 1
#define MYTHIC_ERR_FAILED 2

typedef int32_t MythicStatus;

/* All positions, velocities, and angles below are right-handed Z-up:
 * +X right, +Y forward, +Z up; yaw is counter-clockwise about +Z (0 faces +Y);
 * pitch is positive looking up. Hosts convert to their engine (Godot: Y-up). */

typedef struct MythicPose {
	float x;
	float y;
	float z;
	float yaw;
	float pitch;
} MythicPose;

#define MYTHIC_BUTTON_JUMP 1u
#define MYTHIC_BODY_ON_FLOOR 1u
#define MYTHIC_MAX_ACTION_CATEGORIES 8

/* One human player's input for a step. move_x right, move_y forward, length <= 1.
 * Mouse/stick look is applied on the client and arrives via body reports.
 * Category buttons use the category's active accessory (the first held in it):
 * bit i = action category i (mythic_sim_action_category_id), pressed or held this step
 * (held: whenever ready). */
typedef struct MythicPlayerInput {
	uint32_t player_id;
	float move_x;
	float move_y;
	uint32_t buttons; /* MYTHIC_BUTTON_* (jump: pressed this step) */
	uint32_t use_primary_categories; /* primary effects */
	uint32_t use_secondary_categories; /* secondary effects */
} MythicPlayerInput;

/* Client -> sim: body state after the previous move_and_slide. */
typedef struct MythicBodyReport {
	uint32_t body_id;
	MythicPose pose;
	float vel_x;
	float vel_y;
	float vel_z;
	float gravity_x;
	float gravity_y;
	float gravity_z;
	uint32_t flags; /* MYTHIC_BODY_* */
} MythicBodyReport;

/* Sim -> client: apply before move_and_slide this step. */
typedef struct MythicBodyCommand {
	uint32_t body_id;
	float vel_x;
	float vel_y;
	float vel_z;
	float look_yaw_delta;
	float look_pitch_delta;
} MythicBodyCommand;

typedef struct MythicStepInput {
	float dt_seconds;
	const MythicPlayerInput *player_inputs;
	size_t player_input_count;
	const MythicBodyReport *body_reports;
	size_t body_report_count;
} MythicStepInput;

typedef struct MythicSnapshotEntity {
	uint32_t entity_id; /* body id */
	float pos_x;
	float pos_y;
	float pos_z;
	float yaw;
} MythicSnapshotEntity;

/* Physics services: the sim asks, the host (e.g. Godot/Jolt) answers before the next step.
 * docs/features/physics-services.md */
#define MYTHIC_QUERY_RAY 0u    /* first hit along a -> b; at most one result */
#define MYTHIC_QUERY_SPHERE 1u /* every character body overlapping the sphere (centre a, radius) */
#define MYTHIC_HIT_WORLD 1u
#define MYTHIC_HIT_BODY 2u

typedef struct MythicPhysicsQuery {
	uint32_t query_id;
	uint32_t kind; /* MYTHIC_QUERY_* */
	uint32_t exclude_body_id; /* 0 = none */
	float ax, ay, az; /* ray start or sphere centre */
	float bx, by, bz; /* ray end */
	float radius; /* sphere radius */
} MythicPhysicsQuery;

typedef struct MythicPhysicsResult {
	uint32_t query_id;
	uint32_t hit; /* MYTHIC_HIT_* */
	uint32_t body_id; /* MYTHIC_HIT_BODY */
	float x, y, z; /* ray contact point, or the body position for spheres */
} MythicPhysicsResult;

/* Step events (read with mythic_sim_events after each step). */
#define MYTHIC_EVENT_DAMAGED 1u        /* character_id hurt by other_id (0 = none) for amount of damage type detail
                                          (one event per typed part of a blow; MYTHIC_DAMAGE_UNTYPED = untyped) */
#define MYTHIC_EVENT_DIED 2u           /* character_id died; body_id is now a corpse; other_id = killer */
#define MYTHIC_EVENT_BODY_SPAWNED 3u   /* sim created body_id for character_id at pose: spawn its node; detail = character definition index (mythic_sim_character_definition_id) */
#define MYTHIC_EVENT_BODY_REMOVED 4u   /* sim removed body_id: free its node */
#define MYTHIC_EVENT_ACTIVATED 5u      /* character_id (body body_id, 0 if none) used an accessory of definition index other_id; detail = MYTHIC_ACTIVATION_* */
#define MYTHIC_EVENT_MISSILE_IMPACT 6u /* a missile hit at pose.x/y/z; detail = its accessory definition index, MYTHIC_NO_DEFINITION if none */
#define MYTHIC_EVENT_WOUNDED 7u        /* an attack hurt character_id at pose.x/y/z; the blow travelled along pose.yaw/pitch */
#define MYTHIC_EVENT_EXPLODED 9u       /* other_id's blast missile detonated at pose.x/y/z, radius in amount; detail = its accessory definition index, MYTHIC_NO_DEFINITION if none */
#define MYTHIC_EVENT_AFFECTED 8u       /* a raycast/area effect of other_id's accessory (definition index in detail) applied to character_id */

/* DAMAGED detail for untyped damage (debug, environment); otherwise a damage type index. */
/* An event's detail when it has no definition (e.g. BODY_SPAWNED for an unknown character). */
#define MYTHIC_NO_DEFINITION 0xFFFFFFFFu
#define MYTHIC_DAMAGE_UNTYPED 0xFFFFFFFFu

#define MYTHIC_ACTIVATION_OTHER 0u
#define MYTHIC_ACTIVATION_MELEE 1u
#define MYTHIC_ACTIVATION_MISSILE 2u

typedef struct MythicEvent {
	uint32_t kind;
	uint32_t character_id;
	uint32_t body_id;
	uint32_t other_id;
	uint32_t detail;
	float amount;
	MythicPose pose;
} MythicEvent;

typedef struct MythicMissileView {
	uint32_t missile_id;
	int32_t accessory_index; /* firing accessory definition (mythic_sim_accessory_definition_id), -1 = none */
	float x, y, z;
	float vel_x, vel_y, vel_z;
} MythicMissileView;

/* A hazard zone: it re-applies a status to those inside while remaining > 0. */
typedef struct MythicZoneView {
	uint32_t zone_id;
	uint32_t owner_id; /* the character whose effect placed it */
	int32_t accessory_index; /* placing accessory definition (mythic_sim_accessory_definition_id) */
	float x, y, z;
	float radius;
	float remaining; /* seconds left */
} MythicZoneView;

/* A timed obstacle (an "obstacle" effect's box): the host mirrors it as a world collider
 * while it is listed. */
typedef struct MythicObstacleView {
	uint32_t obstacle_id;
	uint32_t owner_id; /* the character whose effect placed it */
	int32_t accessory_index; /* placing accessory definition (mythic_sim_accessory_definition_id) */
	float x, y, z; /* the middle of its base, on the ground */
	float yaw; /* facing, as a body's yaw: width across it, depth along it */
	float width, height, depth;
	float remaining; /* seconds left */
} MythicObstacleView;

typedef struct MythicCategoryView {
	int32_t definition; /* the category's active accessory definition index, -1 = none held */
	float cooldown; /* remaining fraction, 0 = ready */
} MythicCategoryView;

typedef struct MythicPlayerView {
	uint32_t character_id; /* 0 = no character */
	uint32_t alive;
	float health;
	float health_max;
	float stamina;
	float stamina_max;
	float respawn_in; /* seconds while dead */
	MythicCategoryView categories[MYTHIC_MAX_ACTION_CATEGORIES]; /* declaration order */
	uint32_t category_count; /* categories used */
	int32_t wielded_definition; /* the last used category's active accessory, -1 = none */
	uint32_t hidden; /* hidden from enemies (a held "hidden" status) */
} MythicPlayerView;

typedef struct MythicBodyView {
	uint32_t character_id;
	uint32_t alive;
	uint32_t corpse;
	float health;
	float health_max;
	uint32_t hidden; /* hidden from enemies (a held "hidden" status) */
	int32_t definition_index; /* character definition (mythic_sim_character_definition_id); -1 if unknown */
} MythicBodyView;

typedef struct MythicSim MythicSim;

const char *mythic_version(void);
const char *mythic_last_error(void);

MythicStatus mythic_sim_create(MythicSim **out_sim);
void mythic_sim_destroy(MythicSim *sim);

/* Results for the previous step's queries (applied at the start of the next step).
 * A query with no results hit nothing. */
MythicStatus mythic_sim_apply_service_reply(
		MythicSim *sim,
		const MythicPhysicsResult *results,
		size_t count);

/* Advance one step. Output pointers stay valid until the next step call.
 * Reports for unknown bodies are skipped and counted in out_unknown_reports.
 * out_queries are this step's physics queries; answer them before the next step.
 * Returns MYTHIC_OK even if accessory/combat updates failed for some character (a bug, since
 * data is validated at load) or results named unknown queries; then mythic_last_error() is
 * non-null and describes it. */
MythicStatus mythic_sim_step(
		MythicSim *sim,
		const MythicStepInput *input,
		const MythicBodyCommand **out_commands,
		size_t *out_command_count,
		uint32_t *out_unknown_reports,
		const MythicPhysicsQuery **out_queries,
		size_t *out_query_count);

/* Events from the last step / missiles in flight; valid until the next call on this thread. */
MythicStatus mythic_sim_events(const MythicSim *sim, const MythicEvent **out_events, size_t *out_count);
MythicStatus mythic_sim_missiles(const MythicSim *sim, const MythicMissileView **out_missiles, size_t *out_count);
MythicStatus mythic_sim_zones(const MythicSim *sim, const MythicZoneView **out_zones, size_t *out_count);
MythicStatus mythic_sim_obstacles(const MythicSim *sim, const MythicObstacleView **out_obstacles, size_t *out_count);
/* HUD state for a player's character. */
MythicStatus mythic_sim_player_view(const MythicSim *sim, uint32_t player_id, MythicPlayerView *out_view);
/* A body's character state (presentation, automation). */
MythicStatus mythic_sim_body_view(const MythicSim *sim, uint32_t body_id, MythicBodyView *out_view);
/* Accessory definition id ("sword") for a view's definition index; NULL if out of range. */
const char *mythic_sim_accessory_definition_id(const MythicSim *sim, int32_t index);
/* Character definition id ("wanderer") for a body view's or BODY_SPAWNED's definition index; NULL if out of range. */
const char *mythic_sim_character_definition_id(const MythicSim *sim, int32_t index);
/* Action categories (the game's action buttons, in order); 0 / NULL before definitions load. */
uint32_t mythic_sim_action_category_count(const MythicSim *sim);
const char *mythic_sim_action_category_id(const MythicSim *sim, uint32_t index);
/* Damage type id ("fire") for a DAMAGED event's detail; NULL for MYTHIC_DAMAGE_UNTYPED or out of range. */
const char *mythic_sim_damage_type_id(const MythicSim *sim, uint32_t index);
/* Sourceless, untyped damage (no resistance applies), applied at the start of the next step (debug/automation). */
MythicStatus mythic_sim_debug_damage(MythicSim *sim, uint32_t character_id, float amount);
/* Debug/automation: give a character an accessory (e.g. a status) by definition id at the next
 * step start, for duration seconds (<= 0: until removed). Unknown ids or characters fail. */
MythicStatus mythic_sim_debug_add_accessory(MythicSim *sim, uint32_t character_id, const char *accessory_id, float duration);
/* Where a player's character respawns after dying. */
MythicStatus mythic_sim_set_player_spawn(MythicSim *sim, uint32_t player_id, const MythicPose *pose);

MythicStatus mythic_sim_tick(const MythicSim *sim, uint64_t *out_tick);

MythicStatus mythic_sim_snapshot(
		MythicSim *sim,
		uint64_t *out_tick,
		const MythicSnapshotEntity **out_entities,
		size_t *out_entity_count);

/* Record setup (one-time calls). Ids are never 0. */

/* Creates a player and its own player controller (no body yet). */
MythicStatus mythic_sim_create_player(MythicSim *sim, uint32_t *out_player_id, uint32_t *out_controller_id);
/* Game data documents (JSON), named "stats" / "damage_types" / "skills" / "action_categories" /
 * "accessories" / "factions" / "characters" (all required; the game supplies the bytes). */
typedef struct MythicDataDocument {
	const char *name;
	const uint8_t *bytes;
	size_t len;
} MythicDataDocument;

/* Load all definition documents at once (all-or-nothing). Must precede character creation;
 * refused once characters exist. Error text names the document and problem. */
MythicStatus mythic_sim_load_definitions(MythicSim *sim, const MythicDataDocument *documents, size_t count);
/* Creates a character from a loaded character definition id (e.g. "player"). */
MythicStatus mythic_sim_create_character(MythicSim *sim, const char *definition_id, uint32_t *out_character_id);
MythicStatus mythic_sim_assign_character(MythicSim *sim, uint32_t player_id, uint32_t character_id);
/* AI controller with a fresh mind (see docs/features/ai.md). */
MythicStatus mythic_sim_create_ai_controller(MythicSim *sim, uint32_t *out_controller_id);

/* Navigation (upstream Recast/DetourCrowd; docs/features/navigation.md). */
typedef struct MythicNavConfig {
	float cell_size;
	float cell_height;
	float agent_radius;
	float agent_height;
	float agent_max_climb;
	float agent_max_slope_deg;
} MythicNavConfig;

/* Build the level navmesh from a sim-space (RH Z-up) triangle soup: vertex_count × 3 floats,
 * triangle_count × 3 indices, triangles counter-clockwise seen from above. config may be NULL
 * (defaults). Replaces any previous navmesh; on failure the previous one is kept and the
 * error text names the problem. Without a navmesh AI characters idle. */
MythicStatus mythic_sim_build_navigation(
		MythicSim *sim,
		const float *vertices_zup,
		uint32_t vertex_count,
		const uint32_t *indices,
		uint32_t triangle_count,
		const MythicNavConfig *config,
		uint32_t *out_polygon_count);
/* Navmesh triangles for debug drawing: out_triangle_count × 9 floats (Z-up). Valid until the
 * next call on this thread; 0 triangles when there is no navmesh. */
MythicStatus mythic_sim_nav_debug_triangles(
		const MythicSim *sim,
		const float **out_vertices_zup,
		size_t *out_triangle_count);
/* Fails if the character already has a body. */
MythicStatus mythic_sim_spawn_body(
		MythicSim *sim,
		uint32_t character_id,
		const MythicPose *pose,
		uint32_t *out_body_id);
/* The character persists without a body. */
MythicStatus mythic_sim_despawn_body(MythicSim *sim, uint32_t body_id);
/* The controller takes the body from any previous controller and drops its own previous body. */
MythicStatus mythic_sim_possess(MythicSim *sim, uint32_t controller_id, uint32_t body_id);
MythicStatus mythic_sim_unpossess(MythicSim *sim, uint32_t controller_id);
/* out_body_id = 0 when the controller has no body. */
MythicStatus mythic_sim_controller_body(const MythicSim *sim, uint32_t controller_id, uint32_t *out_body_id);

#ifdef __cplusplus
}
#endif

#endif /* MYTHIC_H */
