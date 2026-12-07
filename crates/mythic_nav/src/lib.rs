//! Upstream Recast / Detour / DetourCrowd behind a thin C shim (`shim/nav_shim.cpp`).
//!
//! The API is in **sim space**: right-handed Z-up, meters (see
//! marloth-rogue-godot docs/technical/features/platform/coordinates.md). Recast is right-handed Y-up; the
//! conversion lives only in this crate (`to_recast` / `from_recast`).
//!
//! One [`NavMesh`] owns the Detour navmesh, a query object and a crowd. It is a runtime
//! resource, not plain data: not `Clone`, freed on drop. See
//! marloth-rogue-godot docs/technical/features/platform/navigation.md.

use std::fmt;
use std::os::raw::c_int;
use std::ptr::NonNull;

/// Sim-space position or vector (RH Z-up, meters).
pub type Point = [f32; 3];

mod ffi {
	use std::os::raw::c_int;

	#[repr(C)]
	pub struct MnNav {
		_private: [u8; 0],
	}

	#[repr(C)]
	pub struct MnBuildConfig {
		pub cell_size: f32,
		pub cell_height: f32,
		pub agent_height: f32,
		pub agent_radius: f32,
		pub agent_max_climb: f32,
		pub agent_max_slope_deg: f32,
		pub region_min_size: f32,
		pub region_merge_size: f32,
		pub edge_max_len: f32,
		pub edge_max_error: f32,
		pub detail_sample_dist: f32,
		pub detail_sample_max_error: f32,
		pub max_agents: i32,
		pub max_agent_radius: f32,
	}

	extern "C" {
		pub fn mn_build(
			verts: *const f32,
			nverts: i32,
			tris: *const i32,
			ntris: i32,
			config: *const MnBuildConfig,
			out: *mut *mut MnNav,
		) -> c_int;
		pub fn mn_free(nav: *mut MnNav);
		pub fn mn_poly_count(nav: *const MnNav) -> i32;
		pub fn mn_nearest_point(nav: *const MnNav, pos: *const f32, half: *const f32, out: *mut f32) -> i32;
		pub fn mn_random_point_around(
			nav: *const MnNav,
			center: *const f32,
			radius: f32,
			rng: *mut u64,
			out: *mut f32,
		) -> i32;
		pub fn mn_raycast(nav: *const MnNav, from: *const f32, to: *const f32, out_t: *mut f32) -> i32;
		pub fn mn_debug_triangles(nav: *const MnNav, out: *mut f32, max_tris: i32) -> i32;
		pub fn mn_agent_add(
			nav: *mut MnNav,
			pos: *const f32,
			radius: f32,
			height: f32,
			max_speed: f32,
			max_accel: f32,
		) -> i32;
		pub fn mn_agent_remove(nav: *mut MnNav, idx: i32);
		pub fn mn_agent_sync(nav: *mut MnNav, idx: i32, pos: *const f32, vel: *const f32);
		pub fn mn_agent_set_max_speed(nav: *mut MnNav, idx: i32, max_speed: f32);
		pub fn mn_agent_request_move(nav: *mut MnNav, idx: i32, target: *const f32) -> i32;
		pub fn mn_agent_reset_move(nav: *mut MnNav, idx: i32);
		pub fn mn_agent_velocity(nav: *const MnNav, idx: i32, out: *mut f32);
		pub fn mn_agent_move_state(nav: *const MnNav, idx: i32) -> i32;
		pub fn mn_crowd_update(nav: *mut MnNav, dt: f32);
	}
}

/// Navmesh build settings, in meters (degrees for the slope).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavBuildConfig {
	pub cell_size: f32,
	pub cell_height: f32,
	pub agent_height: f32,
	pub agent_radius: f32,
	pub agent_max_climb: f32,
	pub agent_max_slope_deg: f32,
	/// Minimum region size, in cells (side length).
	pub region_min_size: f32,
	/// Regions smaller than this (cells, side length) merge into neighbours.
	pub region_merge_size: f32,
	pub edge_max_len: f32,
	pub edge_max_error: f32,
	/// Detail sampling distance, in cells.
	pub detail_sample_dist: f32,
	/// Detail max error, in cell heights.
	pub detail_sample_max_error: f32,
	/// Crowd capacity (agents).
	pub max_agents: u32,
	/// Largest crowd agent radius.
	pub max_agent_radius: f32,
}

impl Default for NavBuildConfig {
	/// Humanoid defaults matching the character capsule (radius 0.4, height 1.8).
	fn default() -> Self {
		Self {
			cell_size: 0.2,
			cell_height: 0.1,
			agent_height: 1.8,
			agent_radius: 0.4,
			agent_max_climb: 0.4,
			agent_max_slope_deg: 45.0,
			region_min_size: 8.0,
			region_merge_size: 20.0,
			edge_max_len: 12.0,
			edge_max_error: 1.3,
			detail_sample_dist: 6.0,
			detail_sample_max_error: 1.0,
			max_agents: 128,
			max_agent_radius: 0.6,
		}
	}
}

/// The Recast/Detour stage that failed a build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavBuildStage {
	Allocation,
	Heightfield,
	Rasterize,
	CompactHeightfield,
	Erode,
	DistanceField,
	Regions,
	Contours,
	PolyMesh,
	DetailMesh,
	NavMeshData,
	NavMeshInit,
	QueryInit,
	CrowdInit,
	TooManyPolyVerts,
	Unknown(i32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum NavError {
	/// Fewer than 3 vertices or no triangles.
	EmptyGeometry,
	/// A triangle index is out of range, or a coordinate is not finite.
	InvalidGeometry(String),
	/// The geometry has no walkable surface for the configured agent.
	NoWalkableSurface,
	/// A pipeline stage failed (usually allocation or limits).
	Build(NavBuildStage),
}

impl fmt::Display for NavError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			NavError::EmptyGeometry => f.write_str("navigation geometry is empty"),
			NavError::InvalidGeometry(why) => write!(f, "invalid navigation geometry: {why}"),
			NavError::NoWalkableSurface => f.write_str("navigation geometry has no walkable surface"),
			NavError::Build(stage) => write!(f, "navmesh build failed at {stage:?}"),
		}
	}
}

impl std::error::Error for NavError {}

/// A crowd agent slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AgentHandle(i32);

/// Crowd agent parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AgentParams {
	pub radius: f32,
	pub height: f32,
	pub max_speed: f32,
	pub max_acceleration: f32,
}

/// Where a crowd agent's move request stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveState {
	/// No target.
	None,
	/// Path search is queued or in progress.
	Pending,
	/// Following a path (possibly partial).
	Valid,
	/// The path search failed.
	Failed,
}

/// Navmesh + query + crowd for one level.
pub struct NavMesh {
	raw: NonNull<ffi::MnNav>,
}

// The C++ objects are only touched through `&self` / `&mut self`; Detour keeps no
// thread affinity, so moving the owner between threads is sound. Not `Sync`:
// queries reuse internal node pools.
unsafe impl Send for NavMesh {}

impl fmt::Debug for NavMesh {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("NavMesh").field("polys", &self.poly_count()).finish()
	}
}

impl Drop for NavMesh {
	fn drop(&mut self) {
		// SAFETY: `raw` came from `mn_build` and is freed exactly once.
		unsafe { ffi::mn_free(self.raw.as_ptr()) }
	}
}

/// Sim (x, y, z) Z-up → Recast (x, z, -y) Y-up. A proper rotation, so winding is kept.
pub fn to_recast(p: Point) -> Point {
	[p[0], p[2], -p[1]]
}

/// Recast Y-up → sim Z-up; inverse of [`to_recast`].
pub fn from_recast(p: Point) -> Point {
	[p[0], -p[2], p[1]]
}

impl NavMesh {
	/// Build from a sim-space triangle soup. Triangles should be counter-clockwise seen
	/// from above (normal +Z) to count as walkable floor.
	pub fn build(vertices: &[Point], triangles: &[[u32; 3]], config: &NavBuildConfig) -> Result<Self, NavError> {
		if vertices.len() < 3 || triangles.is_empty() {
			return Err(NavError::EmptyGeometry);
		}
		let too_many = i32::try_from(vertices.len()).is_err() || i32::try_from(triangles.len()).is_err();
		if too_many {
			return Err(NavError::InvalidGeometry("too many vertices or triangles".into()));
		}
		if let Some(v) = vertices.iter().position(|v| v.iter().any(|c| !c.is_finite())) {
			return Err(NavError::InvalidGeometry(format!("vertex {v} is not finite")));
		}
		let count = vertices.len() as u32;
		if let Some(t) = triangles.iter().position(|t| t.iter().any(|&i| i >= count)) {
			return Err(NavError::InvalidGeometry(format!("triangle {t} indexes past {count} vertices")));
		}

		let verts: Vec<f32> = vertices.iter().flat_map(|&v| to_recast(v)).collect();
		// `to_recast` is a proper rotation, so CCW-from-above sim floors stay CCW-from-above
		// in Recast, whose walkable test uses the right-hand normal (tested).
		let tris: Vec<i32> = triangles.iter().flat_map(|t| t.map(|i| i as i32)).collect();
		let raw_config = ffi::MnBuildConfig {
			cell_size: config.cell_size,
			cell_height: config.cell_height,
			agent_height: config.agent_height,
			agent_radius: config.agent_radius,
			agent_max_climb: config.agent_max_climb,
			agent_max_slope_deg: config.agent_max_slope_deg,
			region_min_size: config.region_min_size,
			region_merge_size: config.region_merge_size,
			edge_max_len: config.edge_max_len,
			edge_max_error: config.edge_max_error,
			detail_sample_dist: config.detail_sample_dist,
			detail_sample_max_error: config.detail_sample_max_error,
			max_agents: i32::try_from(config.max_agents).unwrap_or(i32::MAX),
			max_agent_radius: config.max_agent_radius,
		};
		let mut out: *mut ffi::MnNav = std::ptr::null_mut();
		// SAFETY: buffers outlive the call; lengths match; `out` is a valid out-pointer.
		let status = unsafe {
			ffi::mn_build(
				verts.as_ptr(),
				vertices.len() as i32,
				tris.as_ptr(),
				triangles.len() as i32,
				&raw_config,
				&mut out,
			)
		};
		match status {
			0 => NonNull::new(out)
				.map(|raw| NavMesh { raw })
				.ok_or(NavError::Build(NavBuildStage::Unknown(0))),
			1 => Err(NavError::EmptyGeometry),
			12 => Err(NavError::NoWalkableSurface),
			other => Err(NavError::Build(stage(other))),
		}
	}

	fn ptr(&self) -> *const ffi::MnNav {
		self.raw.as_ptr()
	}

	fn ptr_mut(&mut self) -> *mut ffi::MnNav {
		self.raw.as_ptr()
	}

	pub fn poly_count(&self) -> u32 {
		// SAFETY: valid handle.
		unsafe { ffi::mn_poly_count(self.ptr()) }.max(0) as u32
	}

	/// Closest navmesh point within `half_extents` (sim axes) of `p`.
	pub fn nearest_point(&self, p: Point, half_extents: Point) -> Option<Point> {
		let pos = to_recast(p);
		// Extents are magnitudes: swap axes without negating.
		let half = [half_extents[0], half_extents[2], half_extents[1]];
		let mut out = [0.0f32; 3];
		// SAFETY: valid handle and 3-float buffers.
		let found = unsafe { ffi::mn_nearest_point(self.ptr(), pos.as_ptr(), half.as_ptr(), out.as_mut_ptr()) };
		(found == 1).then(|| from_recast(out))
	}

	/// A random point reachable from the polygon nearest `center`, within about `radius`.
	/// `rng` is xorshift64 state (non-zero), advanced in place: same state, same point.
	pub fn random_point_around(&self, center: Point, radius: f32, rng: &mut u64) -> Option<Point> {
		if *rng == 0 {
			*rng = 0x9E37_79B9_7F4A_7C15;
		}
		let pos = to_recast(center);
		let mut out = [0.0f32; 3];
		// SAFETY: valid handle, buffers and rng pointer for the call's duration.
		let found =
			unsafe { ffi::mn_random_point_around(self.ptr(), pos.as_ptr(), radius, rng, out.as_mut_ptr()) };
		(found == 1).then(|| from_recast(out))
	}

	/// Walk a straight line over the navmesh surface from `from` toward `to`.
	/// `None` when `from` is off the mesh; otherwise whether the line reached `to`.
	pub fn raycast_clear(&self, from: Point, to: Point) -> Option<bool> {
		let a = to_recast(from);
		let b = to_recast(to);
		let mut t = 0.0f32;
		// SAFETY: valid handle and buffers.
		let ok = unsafe { ffi::mn_raycast(self.ptr(), a.as_ptr(), b.as_ptr(), &mut t) };
		(ok == 1).then_some(t >= 1.0)
	}

	/// Detail-mesh triangles (3 sim-space points each), for debug drawing.
	pub fn debug_triangles(&self) -> Vec<[Point; 3]> {
		// SAFETY: a null buffer only counts.
		let total = unsafe { ffi::mn_debug_triangles(self.ptr(), std::ptr::null_mut(), 0) }.max(0);
		let mut flat = vec![0.0f32; total as usize * 9];
		// SAFETY: `flat` holds `total` triangles.
		unsafe { ffi::mn_debug_triangles(self.ptr(), flat.as_mut_ptr(), total) };
		flat.as_chunks::<9>()
			.0
			.iter()
			.map(|c| {
				[
					from_recast([c[0], c[1], c[2]]),
					from_recast([c[3], c[4], c[5]]),
					from_recast([c[6], c[7], c[8]]),
				]
			})
			.collect()
	}

	/// Add a crowd agent at `p`. `None` when the crowd is full or `p` is off the mesh.
	pub fn add_agent(&mut self, p: Point, params: AgentParams) -> Option<AgentHandle> {
		let pos = to_recast(p);
		// SAFETY: valid handle and buffer.
		let idx = unsafe {
			ffi::mn_agent_add(
				self.ptr_mut(),
				pos.as_ptr(),
				params.radius,
				params.height,
				params.max_speed,
				params.max_acceleration,
			)
		};
		(idx >= 0).then_some(AgentHandle(idx))
	}

	pub fn remove_agent(&mut self, agent: AgentHandle) {
		// SAFETY: the shim ignores stale or inactive indices.
		unsafe { ffi::mn_agent_remove(self.ptr_mut(), agent.0) }
	}

	/// Move the agent to the body's real position and velocity (after physics), keeping
	/// its move request.
	pub fn sync_agent(&mut self, agent: AgentHandle, p: Point, velocity: Point) {
		let pos = to_recast(p);
		let vel = to_recast(velocity);
		// SAFETY: valid handle and buffers; the shim checks the index.
		unsafe { ffi::mn_agent_sync(self.ptr_mut(), agent.0, pos.as_ptr(), vel.as_ptr()) }
	}

	pub fn set_agent_max_speed(&mut self, agent: AgentHandle, max_speed: f32) {
		// SAFETY: valid handle; the shim checks the index.
		unsafe { ffi::mn_agent_set_max_speed(self.ptr_mut(), agent.0, max_speed) }
	}

	/// Queue a path to `target`. `false` when the target is off the mesh.
	pub fn request_move(&mut self, agent: AgentHandle, target: Point) -> bool {
		let pos = to_recast(target);
		// SAFETY: valid handle and buffer; the shim checks the index.
		unsafe { ffi::mn_agent_request_move(self.ptr_mut(), agent.0, pos.as_ptr()) == 1 }
	}

	pub fn reset_move(&mut self, agent: AgentHandle) {
		// SAFETY: valid handle; the shim checks the index.
		unsafe { ffi::mn_agent_reset_move(self.ptr_mut(), agent.0) }
	}

	/// Steering velocity from the last `update` (sim space, m/s): the desired velocity
	/// after avoidance, before the acceleration limit (the body accelerates itself).
	pub fn agent_velocity(&self, agent: AgentHandle) -> Point {
		let mut out = [0.0f32; 3];
		// SAFETY: valid handle and buffer.
		unsafe { ffi::mn_agent_velocity(self.ptr(), agent.0, out.as_mut_ptr()) };
		from_recast(out)
	}

	pub fn agent_move_state(&self, agent: AgentHandle) -> MoveState {
		// SAFETY: valid handle; the shim checks the index.
		match unsafe { ffi::mn_agent_move_state(self.ptr(), agent.0) } {
			1 => MoveState::Pending,
			2 => MoveState::Valid,
			3 => MoveState::Failed,
			_ => MoveState::None,
		}
	}

	/// Advance path requests, steering and avoidance by `dt` seconds. DetourCrowd caps the
	/// path-search iterations per update, so expensive searches spread across steps.
	pub fn update(&mut self, dt: f32) {
		// SAFETY: valid handle.
		unsafe { ffi::mn_crowd_update(self.ptr_mut(), dt) }
	}
}

fn stage(status: c_int) -> NavBuildStage {
	match status {
		2 => NavBuildStage::Allocation,
		3 => NavBuildStage::Heightfield,
		4 => NavBuildStage::Rasterize,
		5 => NavBuildStage::CompactHeightfield,
		6 => NavBuildStage::Erode,
		7 => NavBuildStage::DistanceField,
		8 => NavBuildStage::Regions,
		9 => NavBuildStage::Contours,
		10 => NavBuildStage::PolyMesh,
		11 => NavBuildStage::DetailMesh,
		13 => NavBuildStage::NavMeshData,
		14 => NavBuildStage::NavMeshInit,
		15 => NavBuildStage::QueryInit,
		16 => NavBuildStage::CrowdInit,
		17 => NavBuildStage::TooManyPolyVerts,
		other => NavBuildStage::Unknown(other),
	}
}

#[cfg(test)]
mod tests;
