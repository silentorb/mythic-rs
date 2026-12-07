// Thin C ABI over upstream Recast / Detour / DetourCrowd for mythic_nav.
// Every position here is in Recast space (right-handed Y-up, meters); the Rust
// wrapper converts from sim space (right-handed Z-up).
#pragma once

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct MnNav MnNav;

typedef struct MnBuildConfig {
	float cell_size;
	float cell_height;
	float agent_height;
	float agent_radius;
	float agent_max_climb;
	float agent_max_slope_deg;
	float region_min_size;
	float region_merge_size;
	float edge_max_len;
	float edge_max_error;
	float detail_sample_dist;
	float detail_sample_max_error;
	int32_t max_agents;
	float max_agent_radius;
} MnBuildConfig;

/// Build outcome; one value per pipeline stage that can fail.
enum MnStatus {
	MN_OK = 0,
	MN_EMPTY_INPUT = 1,
	MN_ALLOC = 2,
	MN_HEIGHTFIELD = 3,
	MN_RASTERIZE = 4,
	MN_COMPACT = 5,
	MN_ERODE = 6,
	MN_DISTANCE_FIELD = 7,
	MN_REGIONS = 8,
	MN_CONTOURS = 9,
	MN_POLYMESH = 10,
	MN_DETAIL = 11,
	MN_NO_POLYGONS = 12,
	MN_NAVMESH_DATA = 13,
	MN_NAVMESH_INIT = 14,
	MN_QUERY_INIT = 15,
	MN_CROWD_INIT = 16,
	MN_TOO_MANY_POLY_VERTS = 17,
};

/// Movement request state of a crowd agent.
enum MnMoveState {
	MN_MOVE_NONE = 0,
	MN_MOVE_PENDING = 1,
	MN_MOVE_VALID = 2,
	MN_MOVE_FAILED = 3,
};

int32_t mn_build(const float *verts, int32_t nverts, const int32_t *tris, int32_t ntris,
		const MnBuildConfig *config, MnNav **out);
void mn_free(MnNav *nav);
int32_t mn_poly_count(const MnNav *nav);

/// 1 and writes `out` when a polygon lies within `half_extents` of `pos`.
int32_t mn_nearest_point(const MnNav *nav, const float *pos, const float *half_extents, float *out);
/// 1 and writes `out` with a random reachable point within `radius` of `center`'s polygon.
/// `rng` is xorshift64 state (non-zero), advanced in place.
int32_t mn_random_point_around(const MnNav *nav, const float *center, float radius, uint64_t *rng, float *out);
/// 1 when `from` is on the mesh; `out_t` is the hit fraction (>= 1 means unobstructed).
int32_t mn_raycast(const MnNav *nav, const float *from, const float *to, float *out_t);
/// Detail-mesh triangle count; when `out` is non-null writes up to `max_tris` triangles
/// as 9 floats each.
int32_t mn_debug_triangles(const MnNav *nav, float *out, int32_t max_tris);

/// Crowd agent index, or -1 when the crowd is full or `pos` is off the mesh.
int32_t mn_agent_add(MnNav *nav, const float *pos, float radius, float height, float max_speed, float max_accel);
void mn_agent_remove(MnNav *nav, int32_t idx);
/// Moves the agent to `pos` with velocity `vel` (the body's real state after physics),
/// keeping any move request.
void mn_agent_sync(MnNav *nav, int32_t idx, const float *pos, const float *vel);
void mn_agent_set_max_speed(MnNav *nav, int32_t idx, float max_speed);
/// 1 when the target snapped onto the mesh and the request was queued.
int32_t mn_agent_request_move(MnNav *nav, int32_t idx, const float *target);
void mn_agent_reset_move(MnNav *nav, int32_t idx);
/// Writes the agent's steering velocity: desired velocity after obstacle avoidance
/// and separation (`nvel`), before the acceleration limit.
void mn_agent_velocity(const MnNav *nav, int32_t idx, float *out);
int32_t mn_agent_move_state(const MnNav *nav, int32_t idx);
void mn_crowd_update(MnNav *nav, float dt);

#ifdef __cplusplus
}
#endif
