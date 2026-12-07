use super::*;

/// Test geometry builder: sim-space (Z-up) triangle soup with outward winding.
#[derive(Default)]
struct Soup {
	vertices: Vec<Point>,
	triangles: Vec<[u32; 3]>,
}

impl Soup {
	/// Quad `a b c d` (in order around its edge), wound so its normal points along `out`.
	fn quad(&mut self, a: Point, b: Point, c: Point, d: Point, out: Point) {
		let e0 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
		let e1 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
		let n = [
			e0[1] * e1[2] - e0[2] * e1[1],
			e0[2] * e1[0] - e0[0] * e1[2],
			e0[0] * e1[1] - e0[1] * e1[0],
		];
		let along = n[0] * out[0] + n[1] * out[1] + n[2] * out[2];
		let base = self.vertices.len() as u32;
		self.vertices.extend([a, b, c, d]);
		if along >= 0.0 {
			self.triangles.extend([[base, base + 1, base + 2], [base, base + 2, base + 3]]);
		} else {
			self.triangles.extend([[base, base + 2, base + 1], [base, base + 3, base + 2]]);
		}
	}

	/// Floor at z = 0 spanning ±half in x and y, facing `up`.
	fn floor(&mut self, half: f32, up: f32) {
		self.quad([-half, -half, 0.0], [half, -half, 0.0], [half, half, 0.0], [-half, half, 0.0], [0.0, 0.0, up]);
	}

	fn cuboid(&mut self, min: Point, max: Point) {
		let [x0, y0, z0] = min;
		let [x1, y1, z1] = max;
		self.quad([x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1], [0.0, 0.0, 1.0]);
		self.quad([x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0], [0.0, 0.0, -1.0]);
		self.quad([x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1], [0.0, -1.0, 0.0]);
		self.quad([x0, y1, z0], [x1, y1, z0], [x1, y1, z1], [x0, y1, z1], [0.0, 1.0, 0.0]);
		self.quad([x0, y0, z0], [x0, y1, z0], [x0, y1, z1], [x0, y0, z1], [-1.0, 0.0, 0.0]);
		self.quad([x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1], [1.0, 0.0, 0.0]);
	}

	fn build(&self) -> Result<NavMesh, NavError> {
		NavMesh::build(&self.vertices, &self.triangles, &NavBuildConfig::default())
	}
}

/// 20 m floor with a 4 m × 4 m, 2 m tall block in the middle.
fn floor_with_block() -> NavMesh {
	let mut soup = Soup::default();
	soup.floor(10.0, 1.0);
	soup.cuboid([-2.0, -2.0, 0.0], [2.0, 2.0, 2.0]);
	soup.build().expect("floor with block builds")
}

fn agent_params() -> AgentParams {
	AgentParams {
		radius: 0.4,
		height: 1.8,
		max_speed: 3.0,
		max_acceleration: 20.0,
	}
}

fn dist2d(a: Point, b: Point) -> f32 {
	((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

#[test]
fn coordinates_round_trip() {
	let p = [1.0, 2.0, 3.0];
	assert_eq!(to_recast(p), [1.0, 3.0, -2.0]);
	assert_eq!(from_recast(to_recast(p)), p);
}

#[test]
fn builds_floor_with_obstacle() {
	let nav = floor_with_block();
	assert!(nav.poly_count() > 0);
	assert!(!nav.debug_triangles().is_empty());
}

#[test]
fn empty_and_invalid_geometry_are_errors() {
	let config = NavBuildConfig::default();
	assert_eq!(NavMesh::build(&[], &[], &config).unwrap_err(), NavError::EmptyGeometry);
	let verts = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
	assert!(matches!(NavMesh::build(&verts, &[[0, 1, 3]], &config), Err(NavError::InvalidGeometry(_))));
	let bad = [[0.0, 0.0, 0.0], [f32::NAN, 0.0, 0.0], [0.0, 1.0, 0.0]];
	assert!(matches!(NavMesh::build(&bad, &[[0, 1, 2]], &config), Err(NavError::InvalidGeometry(_))));
}

#[test]
fn ceiling_winding_is_not_walkable() {
	let mut soup = Soup::default();
	soup.floor(10.0, -1.0);
	assert_eq!(soup.build().unwrap_err(), NavError::NoWalkableSurface);
}

#[test]
fn nearest_point_snaps_to_floor() {
	let nav = floor_with_block();
	let p = nav.nearest_point([5.0, 5.0, 1.0], [1.0, 1.0, 2.0]).expect("on mesh");
	assert!((p[0] - 5.0).abs() < 0.3 && (p[1] - 5.0).abs() < 0.3, "{p:?}");
	assert!(p[2].abs() < 0.3, "{p:?}");
	assert!(nav.nearest_point([50.0, 50.0, 0.0], [1.0, 1.0, 1.0]).is_none());
}

#[test]
fn random_point_is_nearby_on_mesh_and_deterministic() {
	let nav = floor_with_block();
	let center = [6.0, 6.0, 0.0];
	let mut rng_a = 12345u64;
	let mut rng_b = 12345u64;
	for _ in 0..20 {
		let a = nav.random_point_around(center, 3.0, &mut rng_a).expect("point");
		let b = nav.random_point_around(center, 3.0, &mut rng_b).expect("point");
		assert_eq!(a, b);
		assert!(a[2].abs() < 0.3, "{a:?}");
		// Detour may return a point on a polygon that only touches the circle.
		assert!(dist2d(a, center) < 20.0, "{a:?}");
		assert!(a[0].abs() <= 10.0 && a[1].abs() <= 10.0, "{a:?}");
	}
}

#[test]
fn raycast_is_blocked_by_obstacle() {
	let nav = floor_with_block();
	assert_eq!(nav.raycast_clear([-6.0, 0.0, 0.0], [6.0, 0.0, 0.0]), Some(false));
	assert_eq!(nav.raycast_clear([-6.0, 6.0, 0.0], [6.0, 6.0, 0.0]), Some(true));
	assert_eq!(nav.raycast_clear([40.0, 0.0, 0.0], [6.0, 0.0, 0.0]), None);
}

#[test]
fn crowd_agent_walks_around_obstacle() {
	let mut nav = floor_with_block();
	let mut pos = [-6.0, 0.0, 0.0];
	let target = [6.0, 0.0, 0.0];
	let agent = nav.add_agent(pos, agent_params()).expect("agent");
	assert!(nav.request_move(agent, target));
	let dt = 1.0 / 60.0;
	let mut reached = false;
	for _ in 0..(60 * 15) {
		nav.update(dt);
		let v = nav.agent_velocity(agent);
		// Stand-in for the physics body: integrate the steering velocity, then report back.
		pos = [pos[0] + v[0] * dt, pos[1] + v[1] * dt, 0.0];
		assert!(!(pos[0].abs() < 2.0 && pos[1].abs() < 2.0), "walked into the block at {pos:?}");
		nav.sync_agent(agent, pos, v);
		if dist2d(pos, target) < 0.5 {
			reached = true;
			break;
		}
	}
	assert!(reached, "agent stopped at {pos:?}");
	assert_eq!(nav.agent_move_state(agent), MoveState::Valid);
}

#[test]
fn off_mesh_requests_fail_explicitly() {
	let mut nav = floor_with_block();
	assert!(nav.add_agent([60.0, 0.0, 0.0], agent_params()).is_none());
	let agent = nav.add_agent([-6.0, 0.0, 0.0], agent_params()).expect("agent");
	assert!(!nav.request_move(agent, [60.0, 60.0, 0.0]));
	nav.remove_agent(agent);
	assert_eq!(nav.agent_move_state(agent), MoveState::None);
}
