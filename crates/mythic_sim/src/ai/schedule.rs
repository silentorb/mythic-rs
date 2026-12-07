//! Spreads AI thinks across steps. Each mind thinks once every
//! `THINK_INTERVAL_TICKS`, phase-offset by its controller id so minds created together
//! do not all think on the same step, and no step runs more than
//! `MAX_THINKS_PER_STEP` (the most overdue go first; the rest run next step).
//! Steering still runs every step; it only reads the crowd.

use crate::ids::ControllerId;

/// ~0.1 s at the 60 Hz physics tick.
pub const THINK_INTERVAL_TICKS: u64 = 6;
pub const MAX_THINKS_PER_STEP: usize = 8;

/// When a newly scheduled mind first thinks.
pub fn first_think_tick(tick: u64, controller: ControllerId, interval: u64) -> u64 {
	tick + u64::from(controller.0) % interval.max(1)
}

/// Controllers due to think at `tick`, most overdue first (ties by id), at most `budget`.
/// `scheduled` pairs each controller with its next think tick.
pub fn due_thinkers(tick: u64, scheduled: &[(ControllerId, u64)], budget: usize) -> Vec<ControllerId> {
	let mut due: Vec<(u64, ControllerId)> =
		scheduled.iter().filter(|(_, next)| *next <= tick).map(|&(id, next)| (next, id)).collect();
	due.sort();
	due.into_iter().take(budget).map(|(_, id)| id).collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Drive the schedule the way `Sim::step` does.
	fn run(count: u32, interval: u64, budget: usize, ticks: u64) -> (Vec<usize>, Vec<u32>) {
		let mut scheduled: Vec<(ControllerId, u64)> =
			(1..=count).map(|i| (ControllerId(i), first_think_tick(0, ControllerId(i), interval))).collect();
		let mut per_step = Vec::new();
		let mut per_mind = vec![0u32; count as usize];
		for tick in 0..ticks {
			let due = due_thinkers(tick, &scheduled, budget);
			per_step.push(due.len());
			for id in due {
				per_mind[(id.0 - 1) as usize] += 1;
				let entry = scheduled.iter_mut().find(|(c, _)| *c == id).unwrap();
				entry.1 = tick + interval;
			}
		}
		(per_step, per_mind)
	}

	#[test]
	fn thinks_are_spread_evenly_and_each_mind_thinks_once_per_interval() {
		let (per_step, per_mind) = run(12, 6, 8, 60);
		assert!(per_step.iter().all(|&n| n == 2), "{per_step:?}");
		assert!(per_mind.iter().all(|&n| n == 10), "{per_mind:?}");
	}

	#[test]
	fn budget_caps_a_step_and_overdue_minds_catch_up() {
		let (per_step, per_mind) = run(60, 6, 8, 600);
		assert!(per_step.iter().all(|&n| n <= 8));
		// 60 minds × 1/6 per tick = 10 wanted per step but 8 allowed (80 thinks each over
		// 600 ticks): everyone still thinks, just less often; no one starves.
		let min = *per_mind.iter().min().unwrap();
		assert!(min >= 70, "{per_mind:?}");
	}
}
