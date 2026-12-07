//! Character rules over the world: creating and removing players, characters, bodies and
//! controllers (`lifecycle`), possession, stat operations, locomotion, movement intent and AI
//! steering. Positions are right-handed Z-up.

pub mod intent;
pub mod lifecycle;
pub mod locomotion;
pub mod possession;
pub mod stat_ops;
pub mod steering;
