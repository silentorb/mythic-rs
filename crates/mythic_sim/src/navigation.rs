//! The sim's navigation resource: one `mythic_nav::NavMesh` (navmesh + query + crowd)
//! and the crowd agent of each body. Runtime state, not plain data; it lives beside
//! the `World` records in `Sim`. See marloth-rogue-godot docs/technical/features/platform/navigation.md.

use mythic_ai::NavRequest;
use mythic_ids::BodyId;
use mythic_math::Vector3;
use mythic_world::World;
use mythic_nav::{AgentHandle, AgentParams, MoveState, NavMesh};
use std::collections::BTreeMap;

/// Crowd agent shape (matches the character capsule) and steering acceleration.
pub const AGENT_RADIUS: f32 = 0.4;
pub const AGENT_HEIGHT: f32 = 1.8;
pub const AGENT_MAX_ACCELERATION: f32 = 20.0;

#[derive(Debug)]
pub struct Navigation {
	pub mesh: NavMesh,
	agents: BTreeMap<BodyId, Agent>,
}

#[derive(Clone, Copy, Debug)]
struct Agent {
	handle: AgentHandle,
	max_speed: f32,
	/// The last `MoveTo` target was off the mesh.
	request_rejected: bool,
}

impl Navigation {
	pub fn new(mesh: NavMesh) -> Self {
		Self {
			mesh,
			agents: BTreeMap::new(),
		}
	}

	pub fn agent_count(&self) -> usize {
		self.agents.len()
	}
}

/// Bring crowd agents in line with the bodies: drop agents of despawned bodies, add
/// agents for new ones (players too, so the AI avoids them), and move every agent to
/// its body's reported position and velocity. `speed_of` gives a body's walk speed.
/// Bodies off the mesh (falling, mid-jump far from it) have no agent until they land.
/// Corpses have no agent (nothing steers or avoids them).
pub fn reconcile(nav: &mut Navigation, world: &World, speed_of: impl Fn(BodyId) -> f32) {
	let mesh = &mut nav.mesh;
	nav.agents.retain(|body, agent| {
		let alive = world.body(*body).is_some_and(|b| !b.is_corpse());
		if !alive {
			mesh.remove_agent(agent.handle);
		}
		alive
	});
	for body in world.bodies.iter().filter(|b| !b.is_corpse()) {
		let position = [body.pose.x, body.pose.y, body.pose.z];
		let velocity = body.velocity.to_array();
		let speed = speed_of(body.id);
		match nav.agents.get_mut(&body.id) {
			Some(agent) => {
				mesh.sync_agent(agent.handle, position, velocity);
				if agent.max_speed != speed {
					mesh.set_agent_max_speed(agent.handle, speed);
					agent.max_speed = speed;
				}
			}
			None => {
				let params = AgentParams {
					radius: AGENT_RADIUS,
					height: AGENT_HEIGHT,
					max_speed: speed,
					max_acceleration: AGENT_MAX_ACCELERATION,
				};
				if let Some(handle) = mesh.add_agent(position, params) {
					nav.agents.insert(
						body.id,
						Agent {
							handle,
							max_speed: speed,
							request_rejected: false,
						},
					);
				}
			}
		}
	}
}

/// Apply an actuation request to `body`'s agent. A body without an agent (off the mesh)
/// ignores it; the AI sees `MoveState::None` and asks again.
pub fn apply(nav: &mut Navigation, body: BodyId, request: NavRequest) {
	let Some(agent) = nav.agents.get_mut(&body) else { return };
	match request {
		NavRequest::MoveTo(target) => {
			agent.request_rejected = !nav.mesh.request_move(agent.handle, target.to_array());
		}
		NavRequest::Stop => {
			agent.request_rejected = false;
			nav.mesh.reset_move(agent.handle);
		}
	}
}

/// Where `body`'s move request stands; a rejected request reads as `Failed`.
pub fn movement(nav: &Navigation, body: BodyId) -> MoveState {
	match nav.agents.get(&body) {
		Some(agent) if agent.request_rejected => MoveState::Failed,
		Some(agent) => nav.mesh.agent_move_state(agent.handle),
		None => MoveState::None,
	}
}

/// The crowd's steering velocity for `body`, if it has an agent.
pub fn velocity(nav: &Navigation, body: BodyId) -> Option<Vector3> {
	nav.agents.get(&body).map(|agent| Vector3::from_array(nav.mesh.agent_velocity(agent.handle)))
}
