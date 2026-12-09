//! Record ids. Plain `u32` newtypes; `0` is never issued (FFI uses it as "none").

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PlayerId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CharacterId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BodyId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ControllerId(pub u32);

/// One accessory instance on a character; also its stat-modifier `source`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccessoryId(pub u32);

/// A missile in flight (see `combat::missiles`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MissileId(pub u32);

/// A hazard zone in the world (see `combat::zones`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ZoneId(pub u32);

/// A timed obstacle in the world (see `combat::summons`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObstacleId(pub u32);

/// Monotonic per-kind id counters (ids start at 1 and are never reused).
#[derive(Clone, Debug)]
pub struct IdCounters {
	pub next_player: u32,
	pub next_character: u32,
	pub next_body: u32,
	pub next_controller: u32,
	pub next_accessory: u32,
	pub next_missile: u32,
	pub next_zone: u32,
	pub next_obstacle: u32,
	/// Physics service queries (`mythic_combat::services`).
	pub next_query: u32,
}

impl Default for IdCounters {
	fn default() -> Self {
		Self {
			next_player: 1,
			next_character: 1,
			next_body: 1,
			next_controller: 1,
			next_accessory: 1,
			next_missile: 1,
			next_zone: 1,
			next_obstacle: 1,
			next_query: 1,
		}
	}
}

/// Return the current value of `counter` and advance it.
pub fn take_id(counter: &mut u32) -> u32 {
	let id = *counter;
	*counter = counter.saturating_add(1);
	id
}
