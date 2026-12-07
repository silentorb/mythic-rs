//! Integer and float vector math utilities, and scalar angle / stepping helpers.

mod angles;
mod vector2;
mod vector3;

pub use angles::{move_toward, wrap_angle};
pub use vector2::{Vector2, Vector2i};
pub use vector3::{Vector3, Vector3i};
