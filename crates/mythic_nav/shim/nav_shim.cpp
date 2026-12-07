// Thin C ABI over upstream Recast / Detour / DetourCrowd. See nav_shim.h.
// Solo (single-tile) navmesh built with the standard Recast pipeline, plus one
// dtNavMeshQuery and one dtCrowd sharing it.

#include "nav_shim.h"

#include <DetourCommon.h>
#include <DetourCrowd.h>
#include <DetourNavMesh.h>
#include <DetourNavMeshBuilder.h>
#include <DetourNavMeshQuery.h>
#include <Recast.h>

#include <cfloat>
#include <cmath>
#include <cstring>
#include <vector>

struct MnNav {
	dtNavMesh *mesh = nullptr;
	dtNavMeshQuery *query = nullptr;
	dtCrowd *crowd = nullptr;
	dtQueryFilter filter;
	float half_extents[3] = {2.0f, 4.0f, 2.0f};

	~MnNav() {
		dtFreeCrowd(crowd);
		dtFreeNavMeshQuery(query);
		dtFreeNavMesh(mesh);
	}
};

namespace {

constexpr unsigned short kWalkableFlag = 1;
constexpr int kMaxQueryNodes = 2048;

// Owns the intermediate Recast objects for one build.
struct BuildScratch {
	rcHeightfield *solid = nullptr;
	rcCompactHeightfield *chf = nullptr;
	rcContourSet *cset = nullptr;
	rcPolyMesh *pmesh = nullptr;
	rcPolyMeshDetail *dmesh = nullptr;

	~BuildScratch() {
		rcFreeHeightField(solid);
		rcFreeCompactHeightfield(chf);
		rcFreeContourSet(cset);
		rcFreePolyMesh(pmesh);
		rcFreePolyMeshDetail(dmesh);
	}
};

// findRandomPointAroundCircle takes a context-free `float(*)()`, so the caller's
// xorshift state is reached through a thread-local for the duration of one call.
thread_local uint64_t *g_rng = nullptr;

float next_random() {
	uint64_t x = *g_rng;
	x ^= x << 13;
	x ^= x >> 7;
	x ^= x << 17;
	*g_rng = x;
	// 24 high bits -> [0, 1).
	return static_cast<float>(x >> 40) / static_cast<float>(1u << 24);
}

bool agent_ok(const MnNav *nav, int32_t idx) {
	if (!nav || !nav->crowd || idx < 0 || idx >= nav->crowd->getAgentCount()) {
		return false;
	}
	const dtCrowdAgent *agent = nav->crowd->getAgent(idx);
	return agent && agent->active;
}

} // namespace

extern "C" int32_t mn_build(const float *verts, int32_t nverts, const int32_t *tris, int32_t ntris,
		const MnBuildConfig *c, MnNav **out) {
	*out = nullptr;
	if (!verts || !tris || !c || nverts < 3 || ntris < 1) {
		return MN_EMPTY_INPUT;
	}

	rcContext ctx(false);
	rcConfig cfg;
	std::memset(&cfg, 0, sizeof(cfg));
	cfg.cs = c->cell_size;
	cfg.ch = c->cell_height;
	cfg.walkableSlopeAngle = c->agent_max_slope_deg;
	cfg.walkableHeight = static_cast<int>(std::ceil(c->agent_height / cfg.ch));
	cfg.walkableClimb = static_cast<int>(std::floor(c->agent_max_climb / cfg.ch));
	cfg.walkableRadius = static_cast<int>(std::ceil(c->agent_radius / cfg.cs));
	cfg.maxEdgeLen = static_cast<int>(c->edge_max_len / cfg.cs);
	cfg.maxSimplificationError = c->edge_max_error;
	cfg.minRegionArea = static_cast<int>(c->region_min_size * c->region_min_size);
	cfg.mergeRegionArea = static_cast<int>(c->region_merge_size * c->region_merge_size);
	cfg.maxVertsPerPoly = DT_VERTS_PER_POLYGON;
	cfg.detailSampleDist = c->detail_sample_dist < 0.9f ? 0.0f : cfg.cs * c->detail_sample_dist;
	cfg.detailSampleMaxError = cfg.ch * c->detail_sample_max_error;
	rcCalcBounds(verts, nverts, cfg.bmin, cfg.bmax);
	rcCalcGridSize(cfg.bmin, cfg.bmax, cfg.cs, &cfg.width, &cfg.height);

	BuildScratch s;
	s.solid = rcAllocHeightfield();
	if (!s.solid) {
		return MN_ALLOC;
	}
	if (!rcCreateHeightfield(&ctx, *s.solid, cfg.width, cfg.height, cfg.bmin, cfg.bmax, cfg.cs, cfg.ch)) {
		return MN_HEIGHTFIELD;
	}

	std::vector<unsigned char> areas(static_cast<size_t>(ntris), 0);
	rcMarkWalkableTriangles(&ctx, cfg.walkableSlopeAngle, verts, nverts, tris, ntris, areas.data());
	if (!rcRasterizeTriangles(&ctx, verts, nverts, tris, areas.data(), ntris, *s.solid, cfg.walkableClimb)) {
		return MN_RASTERIZE;
	}

	rcFilterLowHangingWalkableObstacles(&ctx, cfg.walkableClimb, *s.solid);
	rcFilterLedgeSpans(&ctx, cfg.walkableHeight, cfg.walkableClimb, *s.solid);
	rcFilterWalkableLowHeightSpans(&ctx, cfg.walkableHeight, *s.solid);

	s.chf = rcAllocCompactHeightfield();
	if (!s.chf) {
		return MN_ALLOC;
	}
	if (!rcBuildCompactHeightfield(&ctx, cfg.walkableHeight, cfg.walkableClimb, *s.solid, *s.chf)) {
		return MN_COMPACT;
	}
	if (!rcErodeWalkableArea(&ctx, cfg.walkableRadius, *s.chf)) {
		return MN_ERODE;
	}
	if (!rcBuildDistanceField(&ctx, *s.chf)) {
		return MN_DISTANCE_FIELD;
	}
	if (!rcBuildRegions(&ctx, *s.chf, 0, cfg.minRegionArea, cfg.mergeRegionArea)) {
		return MN_REGIONS;
	}

	s.cset = rcAllocContourSet();
	if (!s.cset) {
		return MN_ALLOC;
	}
	if (!rcBuildContours(&ctx, *s.chf, cfg.maxSimplificationError, cfg.maxEdgeLen, *s.cset)) {
		return MN_CONTOURS;
	}

	s.pmesh = rcAllocPolyMesh();
	if (!s.pmesh) {
		return MN_ALLOC;
	}
	if (!rcBuildPolyMesh(&ctx, *s.cset, cfg.maxVertsPerPoly, *s.pmesh)) {
		return MN_POLYMESH;
	}

	s.dmesh = rcAllocPolyMeshDetail();
	if (!s.dmesh) {
		return MN_ALLOC;
	}
	if (!rcBuildPolyMeshDetail(&ctx, *s.pmesh, *s.chf, cfg.detailSampleDist, cfg.detailSampleMaxError, *s.dmesh)) {
		return MN_DETAIL;
	}
	if (s.pmesh->npolys == 0) {
		return MN_NO_POLYGONS;
	}
	if (cfg.maxVertsPerPoly > DT_VERTS_PER_POLYGON || s.pmesh->nverts >= 0xffff) {
		return MN_TOO_MANY_POLY_VERTS;
	}

	for (int i = 0; i < s.pmesh->npolys; ++i) {
		if (s.pmesh->areas[i] == RC_WALKABLE_AREA) {
			s.pmesh->flags[i] = kWalkableFlag;
		}
	}

	dtNavMeshCreateParams params;
	std::memset(&params, 0, sizeof(params));
	params.verts = s.pmesh->verts;
	params.vertCount = s.pmesh->nverts;
	params.polys = s.pmesh->polys;
	params.polyAreas = s.pmesh->areas;
	params.polyFlags = s.pmesh->flags;
	params.polyCount = s.pmesh->npolys;
	params.nvp = s.pmesh->nvp;
	params.detailMeshes = s.dmesh->meshes;
	params.detailVerts = s.dmesh->verts;
	params.detailVertsCount = s.dmesh->nverts;
	params.detailTris = s.dmesh->tris;
	params.detailTriCount = s.dmesh->ntris;
	params.walkableHeight = c->agent_height;
	params.walkableRadius = c->agent_radius;
	params.walkableClimb = c->agent_max_climb;
	rcVcopy(params.bmin, s.pmesh->bmin);
	rcVcopy(params.bmax, s.pmesh->bmax);
	params.cs = cfg.cs;
	params.ch = cfg.ch;
	params.buildBvTree = true;

	unsigned char *data = nullptr;
	int data_size = 0;
	if (!dtCreateNavMeshData(&params, &data, &data_size)) {
		return MN_NAVMESH_DATA;
	}

	MnNav *nav = new MnNav();
	nav->mesh = dtAllocNavMesh();
	if (!nav->mesh) {
		dtFree(data);
		delete nav;
		return MN_ALLOC;
	}
	if (dtStatusFailed(nav->mesh->init(data, data_size, DT_TILE_FREE_DATA))) {
		dtFree(data);
		delete nav;
		return MN_NAVMESH_INIT;
	}
	nav->query = dtAllocNavMeshQuery();
	if (!nav->query || dtStatusFailed(nav->query->init(nav->mesh, kMaxQueryNodes))) {
		delete nav;
		return MN_QUERY_INIT;
	}
	nav->crowd = dtAllocCrowd();
	if (!nav->crowd || !nav->crowd->init(c->max_agents, c->max_agent_radius, nav->mesh)) {
		delete nav;
		return MN_CROWD_INIT;
	}
	nav->half_extents[0] = c->max_agent_radius * 2.0f;
	nav->half_extents[1] = c->agent_height;
	nav->half_extents[2] = c->max_agent_radius * 2.0f;
	*out = nav;
	return MN_OK;
}

extern "C" void mn_free(MnNav *nav) {
	delete nav;
}

extern "C" int32_t mn_poly_count(const MnNav *nav) {
	if (!nav) {
		return 0;
	}
	const dtNavMesh *mesh = nav->mesh;
	int32_t count = 0;
	for (int i = 0; i < mesh->getMaxTiles(); ++i) {
		const dtMeshTile *tile = mesh->getTile(i);
		if (tile && tile->header) {
			count += tile->header->polyCount;
		}
	}
	return count;
}

extern "C" int32_t mn_nearest_point(const MnNav *nav, const float *pos, const float *half_extents, float *out) {
	dtPolyRef ref = 0;
	if (dtStatusFailed(nav->query->findNearestPoly(pos, half_extents, &nav->filter, &ref, out)) || !ref) {
		return 0;
	}
	return 1;
}

extern "C" int32_t mn_random_point_around(const MnNav *nav, const float *center, float radius, uint64_t *rng,
		float *out) {
	if (!rng || *rng == 0) {
		return 0;
	}
	dtPolyRef start = 0;
	float start_pt[3];
	if (dtStatusFailed(nav->query->findNearestPoly(center, nav->half_extents, &nav->filter, &start, start_pt)) ||
			!start) {
		return 0;
	}
	g_rng = rng;
	dtPolyRef result = 0;
	const dtStatus status =
			nav->query->findRandomPointAroundCircle(start, start_pt, radius, &nav->filter, next_random, &result, out);
	g_rng = nullptr;
	return dtStatusSucceed(status) && result ? 1 : 0;
}

extern "C" int32_t mn_raycast(const MnNav *nav, const float *from, const float *to, float *out_t) {
	dtPolyRef start = 0;
	float start_pt[3];
	if (dtStatusFailed(nav->query->findNearestPoly(from, nav->half_extents, &nav->filter, &start, start_pt)) ||
			!start) {
		return 0;
	}
	float t = 0.0f;
	float normal[3];
	dtPolyRef path[64];
	int path_count = 0;
	if (dtStatusFailed(nav->query->raycast(start, start_pt, to, &nav->filter, &t, normal, path, &path_count, 64))) {
		return 0;
	}
	*out_t = t;
	return 1;
}

extern "C" int32_t mn_debug_triangles(const MnNav *nav, float *out, int32_t max_tris) {
	if (!nav) {
		return 0;
	}
	const dtNavMesh *mesh = nav->mesh;
	int32_t written = 0;
	int32_t total = 0;
	for (int ti = 0; ti < mesh->getMaxTiles(); ++ti) {
		const dtMeshTile *tile = mesh->getTile(ti);
		if (!tile || !tile->header) {
			continue;
		}
		for (int pi = 0; pi < tile->header->polyCount; ++pi) {
			const dtPoly &poly = tile->polys[pi];
			if (poly.getType() == DT_POLYTYPE_OFFMESH_CONNECTION) {
				continue;
			}
			const dtPolyDetail &detail = tile->detailMeshes[pi];
			for (int j = 0; j < detail.triCount; ++j) {
				++total;
				if (!out || written >= max_tris) {
					continue;
				}
				const unsigned char *t = &tile->detailTris[(detail.triBase + j) * 4];
				for (int k = 0; k < 3; ++k) {
					const float *v = t[k] < poly.vertCount
							? &tile->verts[poly.verts[t[k]] * 3]
							: &tile->detailVerts[(detail.vertBase + t[k] - poly.vertCount) * 3];
					dtVcopy(&out[written * 9 + k * 3], v);
				}
				++written;
			}
		}
	}
	return total;
}

extern "C" int32_t mn_agent_add(MnNav *nav, const float *pos, float radius, float height, float max_speed,
		float max_accel) {
	// dtCrowd accepts off-mesh agents as INVALID; refuse them so callers get an explicit outcome.
	dtPolyRef ref = 0;
	float nearest[3];
	if (dtStatusFailed(nav->query->findNearestPoly(pos, nav->half_extents, &nav->filter, &ref, nearest)) || !ref) {
		return -1;
	}
	dtCrowdAgentParams params;
	std::memset(&params, 0, sizeof(params));
	params.radius = radius;
	params.height = height;
	params.maxAcceleration = max_accel;
	params.maxSpeed = max_speed;
	params.collisionQueryRange = radius * 12.0f;
	params.pathOptimizationRange = radius * 30.0f;
	params.updateFlags = DT_CROWD_ANTICIPATE_TURNS | DT_CROWD_OPTIMIZE_VIS | DT_CROWD_OPTIMIZE_TOPO |
			DT_CROWD_OBSTACLE_AVOIDANCE | DT_CROWD_SEPARATION;
	params.obstacleAvoidanceType = 3;
	params.separationWeight = 2.0f;
	return nav->crowd->addAgent(pos, &params);
}

extern "C" void mn_agent_remove(MnNav *nav, int32_t idx) {
	if (agent_ok(nav, idx)) {
		nav->crowd->removeAgent(idx);
	}
}

extern "C" void mn_agent_sync(MnNav *nav, int32_t idx, const float *pos, const float *vel) {
	if (!agent_ok(nav, idx)) {
		return;
	}
	dtCrowdAgent *agent = nav->crowd->getEditableAgent(idx);
	dtVcopy(agent->vel, vel);
	// Small drift: slide the corridor along the surface. Large jumps (teleports,
	// physics pushes) or an agent that lost the mesh: re-anchor and replan.
	constexpr float kSlideLimitSq = 1.0f;
	if (agent->state == DT_CROWDAGENT_STATE_WALKING && dtVdistSqr(agent->npos, pos) <= kSlideLimitSq &&
			agent->corridor.movePosition(pos, nav->query, &nav->filter)) {
		dtVcopy(agent->npos, agent->corridor.getPos());
		return;
	}
	dtPolyRef ref = 0;
	float nearest[3];
	if (dtStatusFailed(nav->query->findNearestPoly(pos, nav->half_extents, &nav->filter, &ref, nearest)) || !ref) {
		agent->state = DT_CROWDAGENT_STATE_INVALID;
		return;
	}
	agent->corridor.reset(ref, nearest);
	agent->boundary.reset();
	dtVcopy(agent->npos, nearest);
	agent->state = DT_CROWDAGENT_STATE_WALKING;
	agent->topologyOptTime = 0.0f;
	if (agent->targetState != DT_CROWDAGENT_TARGET_NONE && agent->targetState != DT_CROWDAGENT_TARGET_FAILED &&
			agent->targetState != DT_CROWDAGENT_TARGET_VELOCITY) {
		const float target[3] = {agent->targetPos[0], agent->targetPos[1], agent->targetPos[2]};
		nav->crowd->requestMoveTarget(idx, agent->targetRef, target);
	}
}

extern "C" void mn_agent_set_max_speed(MnNav *nav, int32_t idx, float max_speed) {
	if (!agent_ok(nav, idx)) {
		return;
	}
	dtCrowdAgentParams params = nav->crowd->getAgent(idx)->params;
	params.maxSpeed = max_speed;
	nav->crowd->updateAgentParameters(idx, &params);
}

extern "C" int32_t mn_agent_request_move(MnNav *nav, int32_t idx, const float *target) {
	if (!agent_ok(nav, idx)) {
		return 0;
	}
	dtPolyRef ref = 0;
	float nearest[3];
	if (dtStatusFailed(nav->query->findNearestPoly(target, nav->half_extents, &nav->filter, &ref, nearest)) || !ref) {
		return 0;
	}
	return nav->crowd->requestMoveTarget(idx, ref, nearest) ? 1 : 0;
}

extern "C" void mn_agent_reset_move(MnNav *nav, int32_t idx) {
	if (agent_ok(nav, idx)) {
		nav->crowd->resetMoveTarget(idx);
	}
}

extern "C" void mn_agent_velocity(const MnNav *nav, int32_t idx, float *out) {
	if (!agent_ok(nav, idx)) {
		out[0] = out[1] = out[2] = 0.0f;
		return;
	}
	// Desired velocity after avoidance, before the acceleration limit: the body's
	// locomotion applies its own speed and acceleration, and the agent's `vel` is
	// overwritten from the body every step, so it never builds up.
	dtVcopy(out, nav->crowd->getAgent(idx)->nvel);
}

extern "C" int32_t mn_agent_move_state(const MnNav *nav, int32_t idx) {
	if (!agent_ok(nav, idx)) {
		return MN_MOVE_NONE;
	}
	switch (nav->crowd->getAgent(idx)->targetState) {
		case DT_CROWDAGENT_TARGET_NONE:
		case DT_CROWDAGENT_TARGET_VELOCITY:
			return MN_MOVE_NONE;
		case DT_CROWDAGENT_TARGET_FAILED:
			return MN_MOVE_FAILED;
		case DT_CROWDAGENT_TARGET_VALID:
			return MN_MOVE_VALID;
		default:
			return MN_MOVE_PENDING;
	}
}

extern "C" void mn_crowd_update(MnNav *nav, float dt) {
	if (nav && dt > 0.0f) {
		nav->crowd->update(dt, nullptr);
	}
}
