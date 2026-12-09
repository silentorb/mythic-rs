//! Fixed-size named timers. Port of Unreal `FIntellectTimers` (IntellectTiming.cpp),
//! keyed by an enum instead of `FName`.

/// Timer names. Unreal used free-form `FName`s; every one in use is listed here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimerId {
	#[default]
	None,
	/// Decision: clear the attacking blacklist (Unreal `attackingBlacklistCacheLifetime`).
	AttackingBlacklistLifetime,
	/// Decision: refresh the nearest known enemy (Unreal `enemyAwareness`).
	EnemyAwareness,
	/// Actuation: re-request attack movement (Unreal `attack`).
	Attack,
	/// Actuation: pick a new flee location (Unreal `flee`).
	Flee,
	/// Actuation: give up on a roam destination (Unreal `roamTimeout`).
	RoamTimeout,
	/// Actuation: re-request movement toward an ally to heal.
	Heal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Timer {
	pub id: TimerId,
	pub elapsed: f32,
	pub duration: f32,
}

impl Timer {
	fn is_expired(&self) -> bool {
		self.elapsed >= self.duration
	}

	fn initialize(&mut self, id: TimerId, duration: f32) {
		*self = Timer {
			id,
			elapsed: 0.0,
			duration,
		};
	}
}

pub const MAX_TIMERS: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Timers {
	pub slots: [Timer; MAX_TIMERS],
}

/// Start (or restart) `id`. Reuses its slot, else a free (expired) slot, else replaces
/// the timer that is furthest through its duration.
pub fn set(timers: &mut Timers, id: TimerId, duration: f32) {
	if let Some(slot) = timers.slots.iter_mut().find(|t| t.id == id) {
		slot.initialize(id, duration);
		return;
	}
	if let Some(slot) = timers.slots.iter_mut().find(|t| t.is_expired()) {
		slot.initialize(id, duration);
		return;
	}
	let mut most = 0.0;
	let mut chosen = None;
	for (i, t) in timers.slots.iter().enumerate() {
		let progress = t.elapsed / t.duration;
		if progress > most {
			most = progress;
			chosen = Some(i);
		}
	}
	if let Some(i) = chosen {
		timers.slots[i].initialize(id, duration);
	}
}

/// Unknown timers count as expired.
pub fn is_expired(timers: &Timers, id: TimerId) -> bool {
	timers.slots.iter().find(|t| t.id == id).is_none_or(|t| t.is_expired())
}

/// When `id` has expired, restart it for `duration` and return true (a rate limiter).
pub fn with_timer(timers: &mut Timers, id: TimerId, duration: f32) -> bool {
	if !is_expired(timers, id) {
		return false;
	}
	set(timers, id, duration);
	true
}

pub fn update(timers: &mut Timers, delta: f32) {
	for t in &mut timers.slots {
		if t.elapsed < t.duration {
			t.elapsed = (t.elapsed + delta).min(t.duration);
		}
	}
}

pub fn clear(timers: &mut Timers) {
	*timers = Timers::default();
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn with_timer_rate_limits() {
		let mut t = Timers::default();
		assert!(with_timer(&mut t, TimerId::Flee, 0.3));
		assert!(!with_timer(&mut t, TimerId::Flee, 0.3));
		update(&mut t, 0.2);
		assert!(!with_timer(&mut t, TimerId::Flee, 0.3));
		update(&mut t, 0.1);
		assert!(with_timer(&mut t, TimerId::Flee, 0.3));
	}

	#[test]
	fn unknown_timer_is_expired_and_elapsed_clamps() {
		let mut t = Timers::default();
		assert!(is_expired(&t, TimerId::Attack));
		set(&mut t, TimerId::Attack, 1.0);
		update(&mut t, 5.0);
		assert_eq!(t.slots[0].elapsed, 1.0);
		assert!(is_expired(&t, TimerId::Attack));
	}

	#[test]
	fn full_set_replaces_the_most_complete_timer() {
		let mut t = Timers::default();
		set(&mut t, TimerId::Attack, 10.0);
		set(&mut t, TimerId::Flee, 4.0);
		set(&mut t, TimerId::RoamTimeout, 10.0);
		set(&mut t, TimerId::EnemyAwareness, 10.0);
		update(&mut t, 2.0); // Flee is 50% through, the rest 20%.
		set(&mut t, TimerId::AttackingBlacklistLifetime, 1.0);
		assert!(t.slots.iter().all(|s| s.id != TimerId::Flee));
		assert!(!is_expired(&t, TimerId::AttackingBlacklistLifetime));
		assert!(!is_expired(&t, TimerId::Attack));
	}

	#[test]
	fn clear_expires_everything() {
		let mut t = Timers::default();
		set(&mut t, TimerId::Attack, 10.0);
		clear(&mut t);
		assert!(is_expired(&t, TimerId::Attack));
	}
}
