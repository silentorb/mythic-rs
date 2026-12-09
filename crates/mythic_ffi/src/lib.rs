//! C ABI for the mythic simulation (`mythic_sim` and the gameplay crates): `include/mythic.h`.
//!
//! Engine-neutral: plain C structs, bulk arrays, right-handed Z-up. Hosts (mythic-godot)
//! convert to their engine at their own boundary.
//!
//! # Safety
//!
//! Every exported function takes raw pointers from the host. Callers pass either null (rejected
//! with `MYTHIC_ERR_INVALID_ARGUMENT`) or pointers valid for the documented lengths, and a
//! `MythicSim` only from `mythic_sim_create` until `mythic_sim_destroy`. Output buffers stay
//! valid until the next call of the same kind on the same thread (`include/mythic.h`).

#![allow(clippy::missing_safety_doc)] // one contract for the whole ABI, above and in mythic.h

use mythic_characters::intent::PlayerInput;
use mythic_characters::{lifecycle, possession};
use mythic_combat::services::{Hit, PhysicsQuery, PhysicsResult, QueryShape};
use mythic_data::DataDocument;
use mythic_definitions::action_categories::{CategoryMask, MAX_ACTION_CATEGORIES};
use mythic_ids::{BodyId, CharacterId, ControllerId, PlayerId};
use mythic_math::{Vector2, Vector3};
use mythic_nav::NavBuildConfig;
use mythic_resourceful::{resource_max, resource_value};
use mythic_sim::{BodyCommand, BodyReport, Sim, StepInput, VERSION};
use mythic_world::error::SimError;
use mythic_world::events::{ActivationKind, SimEvent};
use mythic_world::Pose;
use std::cell::RefCell;
use std::ffi::{c_char, CStr, CString};
use std::os::raw::c_int;
use std::ptr;
use std::slice;

const STATUS_OK: c_int = 0;
const STATUS_INVALID_ARGUMENT: c_int = 1;
const STATUS_FAILED: c_int = 2;

thread_local! {
    static LAST_ERROR: RefCell<Option<CString>> = const { RefCell::new(None) };
    static QUERY_BUF: RefCell<Vec<MythicPhysicsQuery>> = const { RefCell::new(Vec::new()) };
    static RESULT_SCRATCH: RefCell<Vec<PhysicsResult>> = const { RefCell::new(Vec::new()) };
    static EVENT_BUF: RefCell<Vec<MythicEvent>> = const { RefCell::new(Vec::new()) };
    static MISSILE_BUF: RefCell<Vec<MythicMissileView>> = const { RefCell::new(Vec::new()) };
    static ZONE_BUF: RefCell<Vec<MythicZoneView>> = const { RefCell::new(Vec::new()) };
    static OBSTACLE_BUF: RefCell<Vec<MythicObstacleView>> = const { RefCell::new(Vec::new()) };
    static SNAPSHOT_BUF: RefCell<Vec<MythicSnapshotEntity>> = const { RefCell::new(Vec::new()) };
    static COMMAND_BUF: RefCell<Vec<MythicBodyCommand>> = const { RefCell::new(Vec::new()) };
    static INPUT_SCRATCH: RefCell<Vec<PlayerInput>> = const { RefCell::new(Vec::new()) };
    static REPORT_SCRATCH: RefCell<Vec<BodyReport>> = const { RefCell::new(Vec::new()) };
    static NAV_DEBUG_BUF: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
}

fn set_last_error(message: &str) {
    LAST_ERROR.with(|slot| {
        *slot.borrow_mut() = Some(
            CString::new(message)
                .unwrap_or_else(|_| CString::new("invalid error message").expect("static")),
        );
    });
}

fn clear_last_error() {
    LAST_ERROR.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

fn invalid(message: &str) -> c_int {
    set_last_error(message);
    STATUS_INVALID_ARGUMENT
}

fn sim_status(result: Result<(), SimError>) -> c_int {
    match result {
        Ok(()) => STATUS_OK,
        Err(e) => {
            set_last_error(&e.to_string());
            STATUS_FAILED
        }
    }
}

#[no_mangle]
pub extern "C" fn mythic_version() -> *const c_char {
    static VERSION_C: std::sync::OnceLock<CString> = std::sync::OnceLock::new();
    VERSION_C
        .get_or_init(|| CString::new(VERSION).expect("version"))
        .as_ptr()
}

#[no_mangle]
pub extern "C" fn mythic_last_error() -> *const c_char {
    LAST_ERROR.with(|slot| match slot.borrow().as_ref() {
        Some(s) => s.as_ptr(),
        None => ptr::null(),
    })
}

pub struct MythicSim {
    inner: Sim,
    /// Accessory definition ids as C strings (index = definition index), rebuilt on load.
    accessory_ids: Vec<CString>,
    /// Character definition ids as C strings (index = definition index), rebuilt on load.
    character_ids: Vec<CString>,
    /// Damage type ids as C strings (index = `DamageTypeId`), rebuilt on load.
    damage_type_ids: Vec<CString>,
    /// Action category ids as C strings (index = `ActionCategoryId`), rebuilt on load.
    action_category_ids: Vec<CString>,
}

#[no_mangle]
pub unsafe extern "C" fn mythic_sim_create(out_sim: *mut *mut MythicSim) -> c_int {
    clear_last_error();
    if out_sim.is_null() {
        return invalid("out_sim is null");
    }
    *out_sim = Box::into_raw(Box::new(MythicSim {
        inner: Sim::new(),
        accessory_ids: Vec::new(),
        character_ids: Vec::new(),
        damage_type_ids: Vec::new(),
        action_category_ids: Vec::new(),
    }));
    STATUS_OK
}

#[no_mangle]
pub unsafe extern "C" fn mythic_sim_destroy(sim: *mut MythicSim) {
    if !sim.is_null() {
        drop(Box::from_raw(sim));
    }
}

// ---- Bulk step types (RH Z-up; hosts convert from their engine) ----

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MythicPose {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub yaw: f32,
    pub pitch: f32,
}

impl From<&MythicPose> for Pose {
    fn from(p: &MythicPose) -> Self {
        Pose {
            x: p.x,
            y: p.y,
            z: p.z,
            yaw: p.yaw,
            pitch: p.pitch,
        }
    }
}

pub const MYTHIC_BUTTON_JUMP: u32 = 1;
pub const MYTHIC_BODY_ON_FLOOR: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MythicPlayerInput {
    pub player_id: u32,
    pub move_x: f32,
    pub move_y: f32,
    pub buttons: u32,
    /// Action categories whose primary button is pressed or held (bit i = category i).
    pub use_primary_categories: u32,
    /// Action categories whose secondary button is pressed or held.
    pub use_secondary_categories: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MythicBodyReport {
    pub body_id: u32,
    pub pose: MythicPose,
    pub vel_x: f32,
    pub vel_y: f32,
    pub vel_z: f32,
    pub gravity_x: f32,
    pub gravity_y: f32,
    pub gravity_z: f32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MythicBodyCommand {
    pub body_id: u32,
    pub vel_x: f32,
    pub vel_y: f32,
    pub vel_z: f32,
    pub look_yaw_delta: f32,
    pub look_pitch_delta: f32,
}

impl From<&BodyCommand> for MythicBodyCommand {
    fn from(c: &BodyCommand) -> Self {
        MythicBodyCommand {
            body_id: c.body.0,
            vel_x: c.velocity.x,
            vel_y: c.velocity.y,
            vel_z: c.velocity.z,
            look_yaw_delta: c.look_yaw_delta,
            look_pitch_delta: c.look_pitch_delta,
        }
    }
}

#[repr(C)]
pub struct MythicStepInput {
    pub dt_seconds: f32,
    pub player_inputs: *const MythicPlayerInput,
    pub player_input_count: usize,
    pub body_reports: *const MythicBodyReport,
    pub body_report_count: usize,
}

#[repr(C)]
pub struct MythicSnapshotEntity {
    pub entity_id: u32,
    pub pos_x: f32,
    pub pos_y: f32,
    pub pos_z: f32,
    pub yaw: f32,
}

unsafe fn slice_or_empty<'a, T>(ptr: *const T, len: usize) -> Option<&'a [T]> {
    if len == 0 {
        Some(&[])
    } else if ptr.is_null() {
        None
    } else {
        Some(slice::from_raw_parts(ptr, len))
    }
}

// ---- Physics services (sim -> host queries, host -> sim results) ----

pub const MYTHIC_QUERY_RAY: u32 = 0;
pub const MYTHIC_QUERY_SPHERE: u32 = 1;
pub const MYTHIC_HIT_WORLD: u32 = 1;
pub const MYTHIC_HIT_BODY: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MythicPhysicsQuery {
    pub query_id: u32,
    pub kind: u32,
    /// Body to ignore; 0 = none.
    pub exclude_body_id: u32,
    /// Ray start, or sphere centre.
    pub ax: f32,
    pub ay: f32,
    pub az: f32,
    /// Ray end (unused for spheres).
    pub bx: f32,
    pub by: f32,
    pub bz: f32,
    /// Sphere radius (0 for rays).
    pub radius: f32,
}

impl From<&PhysicsQuery> for MythicPhysicsQuery {
    fn from(q: &PhysicsQuery) -> Self {
        let exclude_body_id = q.exclude.map_or(0, |b| b.0);
        match q.shape {
            QueryShape::Ray { from, to } => MythicPhysicsQuery {
                query_id: q.id,
                kind: MYTHIC_QUERY_RAY,
                exclude_body_id,
                ax: from.x,
                ay: from.y,
                az: from.z,
                bx: to.x,
                by: to.y,
                bz: to.z,
                radius: 0.0,
            },
            QueryShape::Sphere { center, radius } => MythicPhysicsQuery {
                query_id: q.id,
                kind: MYTHIC_QUERY_SPHERE,
                exclude_body_id,
                ax: center.x,
                ay: center.y,
                az: center.z,
                bx: 0.0,
                by: 0.0,
                bz: 0.0,
                radius,
            },
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MythicPhysicsResult {
    pub query_id: u32,
    /// MYTHIC_HIT_*
    pub hit: u32,
    /// For MYTHIC_HIT_BODY.
    pub body_id: u32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// Results for the previous step's queries; applied at the start of the next step.
/// A result with an unknown `hit` value is rejected (nothing is applied).
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_apply_service_reply(
    sim: *mut MythicSim,
    results: *const MythicPhysicsResult,
    count: usize,
) -> c_int {
    clear_last_error();
    if sim.is_null() {
        return invalid("sim is null");
    }
    let Some(raw) = slice_or_empty(results, count) else {
        return invalid("results null with non-zero count");
    };
    let status = RESULT_SCRATCH.with(|scratch| {
        let mut scratch = scratch.borrow_mut();
        scratch.clear();
        for r in raw {
            let hit = match r.hit {
                MYTHIC_HIT_WORLD => Hit::World,
                MYTHIC_HIT_BODY => Hit::Body(BodyId(r.body_id)),
                other => return invalid(&format!("unknown hit kind {other}")),
            };
            scratch.push(PhysicsResult {
                query: r.query_id,
                hit,
                point: Vector3::new(r.x, r.y, r.z),
            });
        }
        (*sim).inner.apply_service_reply(&scratch);
        STATUS_OK
    });
    status
}

/// Advance one step. Outputs point into thread-local buffers valid until the next step call.
/// `out_unknown_reports` counts reports for bodies the sim does not know (skipped, not fatal).
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_step(
    sim: *mut MythicSim,
    input: *const MythicStepInput,
    out_commands: *mut *const MythicBodyCommand,
    out_command_count: *mut usize,
    out_unknown_reports: *mut u32,
    out_queries: *mut *const MythicPhysicsQuery,
    out_query_count: *mut usize,
) -> c_int {
    clear_last_error();
    if sim.is_null()
        || input.is_null()
        || out_commands.is_null()
        || out_command_count.is_null()
        || out_unknown_reports.is_null()
        || out_queries.is_null()
        || out_query_count.is_null()
    {
        return invalid("null step argument");
    }
    let inp = &*input;
    let Some(raw_inputs) = slice_or_empty(inp.player_inputs, inp.player_input_count) else {
        return invalid("player_inputs null with non-zero count");
    };
    let Some(raw_reports) = slice_or_empty(inp.body_reports, inp.body_report_count) else {
        return invalid("body_reports null with non-zero count");
    };
    let sim = &mut (*sim).inner;
    let summary = INPUT_SCRATCH.with(|inputs| {
        REPORT_SCRATCH.with(|reports| {
            let mut inputs = inputs.borrow_mut();
            let mut reports = reports.borrow_mut();
            inputs.clear();
            inputs.extend(raw_inputs.iter().map(|i| {
                PlayerInput {
                    player: PlayerId(i.player_id),
                    move_local: Vector2::new(i.move_x, i.move_y),
                    jump: i.buttons & MYTHIC_BUTTON_JUMP != 0,
                    use_primary: CategoryMask((i.use_primary_categories & 0xFF) as u8),
                    use_secondary: CategoryMask((i.use_secondary_categories & 0xFF) as u8),
                }
            }));
            reports.clear();
            reports.extend(raw_reports.iter().map(|r| BodyReport {
                body: BodyId(r.body_id),
                pose: Pose::from(&r.pose),
                velocity: Vector3::new(r.vel_x, r.vel_y, r.vel_z),
                on_floor: r.flags & MYTHIC_BODY_ON_FLOOR != 0,
                gravity: Vector3::new(r.gravity_x, r.gravity_y, r.gravity_z),
            }));
            sim.step(&StepInput {
                dt: inp.dt_seconds,
                player_inputs: &inputs,
                body_reports: &reports,
            })
        })
    });
    *out_unknown_reports = summary.unknown_reports;
    // Accessory/combat failures indicate a bug (data is validated at load); surface the first one.
    if let Some((character, e)) = summary.errors.first() {
        set_last_error(&format!(
            "{} step error(s); first: character {}: {e}",
            summary.errors.len(),
            character.0
        ));
    } else if summary.unknown_results > 0 {
        set_last_error(&format!(
            "{} physics result(s) named no pending query",
            summary.unknown_results
        ));
    }
    COMMAND_BUF.with(|buf| {
        let mut b = buf.borrow_mut();
        b.clear();
        b.extend(sim.commands().iter().map(MythicBodyCommand::from));
        *out_commands = b.as_ptr();
        *out_command_count = b.len();
    });
    QUERY_BUF.with(|buf| {
        let mut b = buf.borrow_mut();
        b.clear();
        b.extend(sim.queries().iter().map(MythicPhysicsQuery::from));
        *out_queries = b.as_ptr();
        *out_query_count = b.len();
    });
    STATUS_OK
}

// ---- Events and views (read after a step) ----

pub const MYTHIC_EVENT_DAMAGED: u32 = 1;
pub const MYTHIC_EVENT_DIED: u32 = 2;
pub const MYTHIC_EVENT_BODY_SPAWNED: u32 = 3;
pub const MYTHIC_EVENT_BODY_REMOVED: u32 = 4;
pub const MYTHIC_EVENT_ACTIVATED: u32 = 5;
pub const MYTHIC_EVENT_MISSILE_IMPACT: u32 = 6;
pub const MYTHIC_EVENT_WOUNDED: u32 = 7;
pub const MYTHIC_EVENT_AFFECTED: u32 = 8;
pub const MYTHIC_EVENT_EXPLODED: u32 = 9;

/// `detail` of a DAMAGED event for untyped damage (debug, environment).
pub const MYTHIC_DAMAGE_UNTYPED: u32 = u32::MAX;

pub const MYTHIC_ACTIVATION_OTHER: u32 = 0;
pub const MYTHIC_ACTIVATION_MELEE: u32 = 1;
pub const MYTHIC_ACTIVATION_MISSILE: u32 = 2;

/// One step event; which fields are set depends on `kind` (see mythic.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MythicEvent {
    pub kind: u32,
    pub character_id: u32,
    pub body_id: u32,
    /// Damage source / killer character, or the activated accessory instance.
    pub other_id: u32,
    /// MYTHIC_ACTIVATION_* for activations; the damage type index (or
    /// MYTHIC_DAMAGE_UNTYPED) for DAMAGED.
    pub detail: u32,
    /// Damage dealt.
    pub amount: f32,
    /// Spawn pose, or impact point in x/y/z.
    pub pose: MythicPose,
}

fn zero_pose() -> MythicPose {
    MythicPose {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        yaw: 0.0,
        pitch: 0.0,
    }
}

impl From<&SimEvent> for MythicEvent {
    fn from(e: &SimEvent) -> Self {
        let mut out = MythicEvent {
            kind: 0,
            character_id: 0,
            body_id: 0,
            other_id: 0,
            detail: 0,
            amount: 0.0,
            pose: zero_pose(),
        };
        match *e {
            SimEvent::Damaged {
                target,
                source,
                damage_type,
                amount,
            } => {
                out.kind = MYTHIC_EVENT_DAMAGED;
                out.character_id = target.0;
                out.other_id = source.map_or(0, |s| s.0);
                out.detail = damage_type.map_or(MYTHIC_DAMAGE_UNTYPED, |t| u32::from(t.0));
                out.amount = amount as f32;
            }
            SimEvent::Exploded {
                source,
                point,
                radius,
                accessory,
            } => {
                out.kind = MYTHIC_EVENT_EXPLODED;
                out.other_id = source.0;
                out.detail = definition_detail(accessory);
                out.amount = radius;
                out.pose.x = point.x;
                out.pose.y = point.y;
                out.pose.z = point.z;
            }
            SimEvent::Affected {
                source,
                target,
                accessory,
            } => {
                out.kind = MYTHIC_EVENT_AFFECTED;
                out.character_id = target.0;
                out.other_id = source.0;
                out.detail = accessory as u32;
            }
            SimEvent::Died {
                character,
                body,
                killer,
            } => {
                out.kind = MYTHIC_EVENT_DIED;
                out.character_id = character.0;
                out.body_id = body.map_or(0, |b| b.0);
                out.other_id = killer.map_or(0, |k| k.0);
            }
            SimEvent::BodySpawned {
                body,
                character,
                pose,
            } => {
                out.kind = MYTHIC_EVENT_BODY_SPAWNED;
                out.character_id = character.0;
                out.body_id = body.0;
                out.pose = MythicPose {
                    x: pose.x,
                    y: pose.y,
                    z: pose.z,
                    yaw: pose.yaw,
                    pitch: pose.pitch,
                };
            }
            SimEvent::BodyRemoved { body } => {
                out.kind = MYTHIC_EVENT_BODY_REMOVED;
                out.body_id = body.0;
            }
            SimEvent::Activated {
                character,
                definition,
                kind,
                ..
            } => {
                out.kind = MYTHIC_EVENT_ACTIVATED;
                out.character_id = character.0;
                out.other_id = definition as u32;
                out.detail = match kind {
                    ActivationKind::Melee => MYTHIC_ACTIVATION_MELEE,
                    ActivationKind::Missile => MYTHIC_ACTIVATION_MISSILE,
                    ActivationKind::Other => MYTHIC_ACTIVATION_OTHER,
                };
            }
            SimEvent::MissileImpact { point, accessory } => {
                out.kind = MYTHIC_EVENT_MISSILE_IMPACT;
                out.detail = definition_detail(accessory);
                out.pose.x = point.x;
                out.pose.y = point.y;
                out.pose.z = point.z;
            }
            SimEvent::Wounded {
                target,
                point,
                direction,
            } => {
                out.kind = MYTHIC_EVENT_WOUNDED;
                out.character_id = target.0;
                // Direction as a look (yaw CCW about +Z from +Y, pitch up): the inverse of
                // `combat::look_direction`.
                out.pose = MythicPose {
                    x: point.x,
                    y: point.y,
                    z: point.z,
                    yaw: (-direction.x).atan2(direction.y),
                    pitch: direction.z.clamp(-1.0, 1.0).asin(),
                };
            }
        }
        out
    }
}

/// Events from the last step; valid until the next call on this thread.
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_events(
    sim: *const MythicSim,
    out_events: *mut *const MythicEvent,
    out_count: *mut usize,
) -> c_int {
    clear_last_error();
    if sim.is_null() || out_events.is_null() || out_count.is_null() {
        return invalid("null events argument");
    }
    EVENT_BUF.with(|buf| {
        let mut b = buf.borrow_mut();
        b.clear();
        let inner = &(*sim).inner;
        b.extend(inner.events().iter().map(|e| host_event(inner, e)));
        *out_events = b.as_ptr();
        *out_count = b.len();
    });
    STATUS_OK
}

/// `MythicEvent::from`, plus what only the sim knows: `BODY_SPAWNED` carries the character's
/// definition index in `detail` (`MYTHIC_NO_DEFINITION` when unknown).
fn host_event(sim: &Sim, event: &SimEvent) -> MythicEvent {
    let mut out = MythicEvent::from(event);
    match event {
        SimEvent::BodySpawned { character, .. } => {
            out.detail = definition_detail(character_definition_index(sim, *character));
        }
        SimEvent::Activated { character, .. } => {
            out.body_id = sim.world.character(*character).and_then(|c| c.body).map_or(0, |b| b.0);
        }
        _ => {}
    }
    out
}

/// `MythicEvent.detail` when an event has no definition.
pub const MYTHIC_NO_DEFINITION: u32 = u32::MAX;

fn definition_detail(index: Option<usize>) -> u32 {
    index.map_or(MYTHIC_NO_DEFINITION, |i| i as u32)
}

fn view_index(index: Option<usize>) -> i32 {
    index.map_or(-1, |i| i as i32)
}

/// Index into the character definitions of `character`'s definition.
fn character_definition_index(sim: &Sim, character: CharacterId) -> Option<usize> {
    let definition = &sim.world.character(character)?.definition;
    sim.definitions.as_ref()?.characters.iter().position(|d| &d.id == definition)
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MythicMissileView {
    pub missile_id: u32,
    /// The accessory definition that fired it, -1 if none.
    pub accessory_index: i32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub vel_x: f32,
    pub vel_y: f32,
    pub vel_z: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MythicZoneView {
    pub zone_id: u32,
    /// The character whose effect placed it.
    pub owner_id: u32,
    /// The accessory definition that placed it.
    pub accessory_index: i32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub radius: f32,
    /// Seconds left.
    pub remaining: f32,
}

/// Hazard zones in the world; valid until the next call on this thread.
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_zones(
    sim: *const MythicSim,
    out_zones: *mut *const MythicZoneView,
    out_count: *mut usize,
) -> c_int {
    clear_last_error();
    if sim.is_null() || out_zones.is_null() || out_count.is_null() {
        return invalid("null zones argument");
    }
    ZONE_BUF.with(|buf| {
        let mut b = buf.borrow_mut();
        b.clear();
        b.extend((*sim).inner.zones().iter().map(|z| MythicZoneView {
            zone_id: z.id.0,
            owner_id: z.owner.0,
            accessory_index: view_index(Some(z.accessory)),
            x: z.position.x,
            y: z.position.y,
            z: z.position.z,
            radius: z.radius,
            remaining: z.remaining as f32,
        }));
        *out_zones = b.as_ptr();
        *out_count = b.len();
    });
    STATUS_OK
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MythicObstacleView {
    pub obstacle_id: u32,
    /// The character whose effect placed it.
    pub owner_id: u32,
    /// Accessory definition index of the placing effect (`mythic_sim_accessory_definition_id`).
    pub accessory_index: i32,
    /// The middle of its base, on the ground.
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Facing, as a body's yaw: width across it, depth along it.
    pub yaw: f32,
    pub width: f32,
    pub height: f32,
    pub depth: f32,
    /// Seconds left.
    pub remaining: f32,
}

/// Timed obstacles in the world; valid until the next call on this thread.
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_obstacles(
    sim: *const MythicSim,
    out_obstacles: *mut *const MythicObstacleView,
    out_count: *mut usize,
) -> c_int {
    clear_last_error();
    if sim.is_null() || out_obstacles.is_null() || out_count.is_null() {
        return invalid("null obstacles argument");
    }
    OBSTACLE_BUF.with(|buf| {
        let mut b = buf.borrow_mut();
        b.clear();
        b.extend((*sim).inner.obstacles().iter().map(|o| MythicObstacleView {
            obstacle_id: o.id.0,
            owner_id: o.owner.0,
            accessory_index: o.accessory as i32,
            x: o.position.x,
            y: o.position.y,
            z: o.position.z,
            yaw: o.yaw,
            width: o.size[0],
            height: o.size[1],
            depth: o.size[2],
            remaining: o.remaining as f32,
        }));
        *out_obstacles = b.as_ptr();
        *out_count = b.len();
    });
    STATUS_OK
}

/// Missiles in flight; valid until the next call on this thread.
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_missiles(
    sim: *const MythicSim,
    out_missiles: *mut *const MythicMissileView,
    out_count: *mut usize,
) -> c_int {
    clear_last_error();
    if sim.is_null() || out_missiles.is_null() || out_count.is_null() {
        return invalid("null missiles argument");
    }
    MISSILE_BUF.with(|buf| {
        let mut b = buf.borrow_mut();
        b.clear();
        b.extend((*sim).inner.missiles().iter().map(|m| MythicMissileView {
            missile_id: m.id.0,
            accessory_index: view_index(m.accessory),
            x: m.position.x,
            y: m.position.y,
            z: m.position.z,
            vel_x: m.velocity.x,
            vel_y: m.velocity.y,
            vel_z: m.velocity.z,
        }));
        *out_missiles = b.as_ptr();
        *out_count = b.len();
    });
    STATUS_OK
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MythicCategoryView {
    /// The category's active accessory definition index; -1 = none held.
    pub definition: i32,
    /// Remaining cooldown fraction, 0 = ready.
    pub cooldown: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MythicPlayerView {
    /// 0 when the player has no character.
    pub character_id: u32,
    pub alive: u32,
    pub health: f32,
    pub health_max: f32,
    pub stamina: f32,
    pub stamina_max: f32,
    pub respawn_in: f32,
    /// Per action category in declaration order; the first `category_count` are used.
    pub categories: [MythicCategoryView; MAX_ACTION_CATEGORIES],
    pub category_count: u32,
    /// Wielded accessory definition index (the last used category's active one); -1 = none.
    pub wielded_definition: i32,
    /// The character is hidden from enemies (a held `hidden` status).
    pub hidden: u32,
}

fn definition_index(d: Option<usize>) -> i32 {
    d.map_or(-1, |i| i as i32)
}

/// HUD state for a player's character after the last step.
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_player_view(
    sim: *const MythicSim,
    player_id: u32,
    out_view: *mut MythicPlayerView,
) -> c_int {
    clear_last_error();
    if sim.is_null() || out_view.is_null() {
        return invalid("null player_view argument");
    }
    let sim = &(*sim).inner;
    if sim.definitions.is_none() {
        return sim_status(Err(SimError::DefinitionsNotLoaded));
    }
    let Some(view) = sim.player_view(PlayerId(player_id)) else {
        return sim_status(Err(SimError::UnknownPlayer));
    };
    *out_view = MythicPlayerView {
        character_id: view.character.map_or(0, |c| c.0),
        alive: u32::from(view.alive),
        health: view.health as f32,
        health_max: view.health_max as f32,
        stamina: view.stamina as f32,
        stamina_max: view.stamina_max as f32,
        respawn_in: view.respawn_in as f32,
        categories: view.categories.map(|c| MythicCategoryView {
            definition: definition_index(c.definition),
            cooldown: c.cooldown,
        }),
        category_count: view.category_count as u32,
        wielded_definition: definition_index(view.wielded),
        hidden: u32::from(view.hidden),
    };
    STATUS_OK
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MythicBodyView {
    pub character_id: u32,
    pub alive: u32,
    pub corpse: u32,
    pub health: f32,
    pub health_max: f32,
    /// The character is hidden from enemies (a held `hidden` status).
    pub hidden: u32,
    /// The character's definition (`mythic_sim_character_definition_id`), -1 if unknown.
    pub definition_index: i32,
}

/// A body's character state (presentation, automation and debug).
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_body_view(
    sim: *const MythicSim,
    body_id: u32,
    out_view: *mut MythicBodyView,
) -> c_int {
    clear_last_error();
    if sim.is_null() || out_view.is_null() {
        return invalid("null body_view argument");
    }
    let sim = &(*sim).inner;
    let Some(definitions) = sim.definitions.as_ref() else {
        return sim_status(Err(SimError::DefinitionsNotLoaded));
    };
    let Some(body) = sim.world.body(BodyId(body_id)) else {
        return sim_status(Err(SimError::UnknownBody));
    };
    let Some(character) = sim.world.character(body.character) else {
        return sim_status(Err(SimError::UnknownCharacter));
    };
    let health = definitions.core.health;
    let stats = &definitions.stats;
    *out_view = MythicBodyView {
        character_id: character.id.0,
        alive: u32::from(character.life.is_alive() && !body.is_corpse()),
        corpse: u32::from(body.is_corpse()),
        health: resource_value(&character.stats, stats, health).unwrap_or(0.0) as f32,
        health_max: resource_max(&character.stats, stats, health)
            .ok()
            .flatten()
            .unwrap_or(0.0) as f32,
        hidden: u32::from(sim.is_hidden(character.id)),
        definition_index: character_definition_index(sim, character.id).map_or(-1, |i| i as i32),
    };
    STATUS_OK
}

/// Character definition id (e.g. "wanderer") for a definition index from a body view or a
/// `BODY_SPAWNED` event; NULL when out of range. Valid while the sim lives and its
/// definitions are unchanged.
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_character_definition_id(
    sim: *const MythicSim,
    index: i32,
) -> *const c_char {
    if sim.is_null() || index < 0 {
        return ptr::null();
    }
    let sim = &*sim;
    sim.character_ids
        .get(index as usize)
        .map_or(ptr::null(), |id| id.as_ptr())
}

/// Accessory definition id (e.g. "sword") for a definition index from a view; NULL when out
/// of range. Valid while the sim lives and its definitions are unchanged.
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_accessory_definition_id(
    sim: *const MythicSim,
    index: i32,
) -> *const c_char {
    if sim.is_null() || index < 0 {
        return ptr::null();
    }
    let sim = &*sim;
    sim.accessory_ids
        .get(index as usize)
        .map_or(ptr::null(), |id| id.as_ptr())
}

/// Number of action categories (0 before definitions load). A host binds category i to
/// its input (Godot: the `use_<id>` action).
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_action_category_count(sim: *const MythicSim) -> u32 {
    if sim.is_null() {
        return 0;
    }
    let sim = &*sim;
    sim.action_category_ids.len() as u32
}

/// Action category id (e.g. "ranged") for index `index`; NULL when out of range. Valid
/// while the sim lives and its definitions are unchanged.
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_action_category_id(sim: *const MythicSim, index: u32) -> *const c_char {
    if sim.is_null() {
        return ptr::null();
    }
    let sim = &*sim;
    usize::try_from(index)
        .ok()
        .and_then(|i| sim.action_category_ids.get(i))
        .map_or(ptr::null(), |id| id.as_ptr())
}

/// Damage type id (e.g. "fire") for a DAMAGED event's `detail`; NULL for
/// MYTHIC_DAMAGE_UNTYPED or out of range. Valid while the sim lives and its definitions are
/// unchanged.
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_damage_type_id(sim: *const MythicSim, index: u32) -> *const c_char {
    if sim.is_null() {
        return ptr::null();
    }
    let sim = &*sim;
    usize::try_from(index)
        .ok()
        .and_then(|i| sim.damage_type_ids.get(i))
        .map_or(ptr::null(), |id| id.as_ptr())
}

/// Sourceless, untyped damage to a character (no resistance applies), applied at the start
/// of the next step (debug/automation).
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_debug_damage(
    sim: *mut MythicSim,
    character_id: u32,
    amount: f32,
) -> c_int {
    clear_last_error();
    if sim.is_null() {
        return invalid("sim is null");
    }
    let sim = &mut (*sim).inner;
    if sim.world.character(CharacterId(character_id)).is_none() {
        return sim_status(Err(SimError::UnknownCharacter));
    }
    if !(amount.is_finite() && amount >= 0.0) {
        return invalid("damage must be finite and non-negative");
    }
    sim.queue_damage(CharacterId(character_id), f64::from(amount));
    STATUS_OK
}

/// Give a character an accessory by definition id at the next step start (debug and
/// automation), for `duration` seconds (≤ 0: until removed).
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_debug_add_accessory(
    sim: *mut MythicSim,
    character_id: u32,
    accessory_id: *const c_char,
    duration: f32,
) -> c_int {
    clear_last_error();
    if sim.is_null() || accessory_id.is_null() {
        return invalid("sim or accessory id is null");
    }
    let Ok(id) = CStr::from_ptr(accessory_id).to_str() else {
        return invalid("accessory id is not UTF-8");
    };
    if !duration.is_finite() {
        return invalid("duration must be finite");
    }
    let duration = (duration > 0.0).then_some(f64::from(duration));
    sim_status((*sim).inner.debug_add_accessory(CharacterId(character_id), id, duration))
}

/// Where a player's character respawns after dying.
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_set_player_spawn(
    sim: *mut MythicSim,
    player_id: u32,
    pose: *const MythicPose,
) -> c_int {
    clear_last_error();
    if sim.is_null() || pose.is_null() {
        return invalid("null set_player_spawn argument");
    }
    sim_status(lifecycle::set_player_spawn(
        &mut (*sim).inner.world,
        PlayerId(player_id),
        Pose::from(&*pose),
    ))
}

#[no_mangle]
pub unsafe extern "C" fn mythic_sim_tick(sim: *const MythicSim, out_tick: *mut u64) -> c_int {
    clear_last_error();
    if sim.is_null() || out_tick.is_null() {
        return invalid("sim or out_tick is null");
    }
    *out_tick = (*sim).inner.tick();
    STATUS_OK
}

#[no_mangle]
pub unsafe extern "C" fn mythic_sim_snapshot(
    sim: *mut MythicSim,
    out_tick: *mut u64,
    out_entities: *mut *const MythicSnapshotEntity,
    out_entity_count: *mut usize,
) -> c_int {
    clear_last_error();
    if sim.is_null() || out_tick.is_null() || out_entities.is_null() || out_entity_count.is_null() {
        return invalid("null snapshot argument");
    }
    let snap = (*sim).inner.snapshot();
    *out_tick = snap.tick;
    SNAPSHOT_BUF.with(|buf| {
        let mut b = buf.borrow_mut();
        b.clear();
        b.extend(snap.entities.iter().map(|e| MythicSnapshotEntity {
            entity_id: e.entity_id,
            pos_x: e.pos_x,
            pos_y: e.pos_y,
            pos_z: e.pos_z,
            yaw: e.yaw,
        }));
        *out_entities = b.as_ptr();
        *out_entity_count = b.len();
    });
    STATUS_OK
}

// ---- Record setup (one-time calls, not per-frame) ----

#[no_mangle]
pub unsafe extern "C" fn mythic_sim_create_player(
    sim: *mut MythicSim,
    out_player_id: *mut u32,
    out_controller_id: *mut u32,
) -> c_int {
    clear_last_error();
    if sim.is_null() || out_player_id.is_null() || out_controller_id.is_null() {
        return invalid("null create_player argument");
    }
    let (player, controller) = lifecycle::create_player(&mut (*sim).inner.world);
    *out_player_id = player.0;
    *out_controller_id = controller.0;
    STATUS_OK
}

unsafe fn c_str_arg<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        None
    } else {
        CStr::from_ptr(ptr).to_str().ok()
    }
}

#[repr(C)]
pub struct MythicDataDocument {
    pub name: *const c_char,
    pub bytes: *const u8,
    pub len: usize,
}

/// Load the game definition documents (all-or-nothing). Refused once characters exist.
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_load_definitions(
    sim: *mut MythicSim,
    documents: *const MythicDataDocument,
    count: usize,
) -> c_int {
    clear_last_error();
    if sim.is_null() {
        return invalid("sim is null");
    }
    let Some(raw) = slice_or_empty(documents, count) else {
        return invalid("documents null with non-zero count");
    };
    let mut docs = Vec::with_capacity(raw.len());
    for doc in raw {
        let Some(name) = c_str_arg(doc.name) else {
            return invalid("document name null or not utf-8");
        };
        let Some(bytes) = slice_or_empty(doc.bytes, doc.len) else {
            return invalid("document bytes null with non-zero len");
        };
        docs.push(DataDocument { name, bytes });
    }
    let sim = &mut *sim;
    match sim.inner.load_definitions(&docs) {
        Ok(()) => {
            sim.accessory_ids = sim
                .inner
                .definitions
                .as_ref()
                .map(|d| {
                    d.accessories
                        .iter()
                        .map(|a| CString::new(a.id.as_str()).unwrap_or_default())
                        .collect()
                })
                .unwrap_or_default();
            sim.character_ids = sim
                .inner
                .definitions
                .as_ref()
                .map(|d| {
                    d.characters
                        .iter()
                        .map(|c| CString::new(c.id.as_str()).unwrap_or_default())
                        .collect()
                })
                .unwrap_or_default();
            sim.damage_type_ids = sim
                .inner
                .definitions
                .as_ref()
                .map(|d| {
                    d.damage_types
                        .iter()
                        .map(|t| CString::new(t.id.as_str()).unwrap_or_default())
                        .collect()
                })
                .unwrap_or_default();
            sim.action_category_ids = sim
                .inner
                .definitions
                .as_ref()
                .map(|d| {
                    d.action_categories
                        .iter()
                        .map(|c| CString::new(c.id.as_str()).unwrap_or_default())
                        .collect()
                })
                .unwrap_or_default();
            STATUS_OK
        }
        Err(e) => {
            set_last_error(&e.to_string());
            STATUS_FAILED
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn mythic_sim_create_character(
    sim: *mut MythicSim,
    definition_id: *const c_char,
    out_character_id: *mut u32,
) -> c_int {
    clear_last_error();
    if sim.is_null() || out_character_id.is_null() {
        return invalid("null create_character argument");
    }
    let Some(definition_id) = c_str_arg(definition_id) else {
        return invalid("definition_id null or not utf-8");
    };
    let sim = &mut (*sim).inner;
    let Some(definitions) = sim.definitions.as_ref() else {
        return sim_status(Err(SimError::DefinitionsNotLoaded));
    };
    match lifecycle::create_character(&mut sim.world, definitions, definition_id) {
        Ok(id) => {
            *out_character_id = id.0;
            STATUS_OK
        }
        Err(e) => {
            set_last_error(&format!("{e} '{definition_id}'"));
            STATUS_FAILED
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn mythic_sim_assign_character(
    sim: *mut MythicSim,
    player_id: u32,
    character_id: u32,
) -> c_int {
    clear_last_error();
    if sim.is_null() {
        return invalid("sim is null");
    }
    sim_status(lifecycle::assign_character(
        &mut (*sim).inner.world,
        PlayerId(player_id),
        CharacterId(character_id),
    ))
}

#[no_mangle]
pub unsafe extern "C" fn mythic_sim_create_ai_controller(
    sim: *mut MythicSim,
    out_controller_id: *mut u32,
) -> c_int {
    clear_last_error();
    if sim.is_null() || out_controller_id.is_null() {
        return invalid("null create_ai_controller argument");
    }
    *out_controller_id = lifecycle::create_ai_controller(&mut (*sim).inner.world).0;
    STATUS_OK
}

/// Navmesh build settings (meters, degrees); see `NavBuildConfig`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MythicNavConfig {
    pub cell_size: f32,
    pub cell_height: f32,
    pub agent_radius: f32,
    pub agent_height: f32,
    pub agent_max_climb: f32,
    pub agent_max_slope_deg: f32,
}

#[no_mangle]
pub unsafe extern "C" fn mythic_sim_build_navigation(
    sim: *mut MythicSim,
    vertices_zup: *const f32,
    vertex_count: u32,
    indices: *const u32,
    triangle_count: u32,
    config: *const MythicNavConfig,
    out_polygon_count: *mut u32,
) -> c_int {
    clear_last_error();
    if sim.is_null() || out_polygon_count.is_null() {
        return invalid("null build_navigation argument");
    }
    if (vertex_count > 0 && vertices_zup.is_null()) || (triangle_count > 0 && indices.is_null()) {
        return invalid("null navigation geometry buffer");
    }
    let flat = if vertex_count == 0 {
        &[][..]
    } else {
        slice::from_raw_parts(vertices_zup, vertex_count as usize * 3)
    };
    let vertices: Vec<Vector3> = flat
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| Vector3::new(c[0], c[1], c[2]))
        .collect();
    let index_slice = if triangle_count == 0 {
        &[][..]
    } else {
        slice::from_raw_parts(indices, triangle_count as usize * 3)
    };
    let triangles: Vec<[u32; 3]> = index_slice.as_chunks::<3>().0.to_vec();
    let mut nav_config = NavBuildConfig::default();
    if let Some(c) = config.as_ref() {
        nav_config.cell_size = c.cell_size;
        nav_config.cell_height = c.cell_height;
        nav_config.agent_radius = c.agent_radius;
        nav_config.agent_height = c.agent_height;
        nav_config.agent_max_climb = c.agent_max_climb;
        nav_config.agent_max_slope_deg = c.agent_max_slope_deg;
    }
    match (*sim)
        .inner
        .build_navigation(&vertices, &triangles, &nav_config)
    {
        Ok(stats) => {
            *out_polygon_count = stats.polygons;
            STATUS_OK
        }
        Err(e) => {
            set_last_error(&e.to_string());
            STATUS_FAILED
        }
    }
}

/// Navmesh detail triangles for debug drawing: `out_triangle_count` × 9 floats
/// (three Z-up points each). Valid until the next call on this thread. Zero
/// triangles when there is no navmesh.
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_nav_debug_triangles(
    sim: *const MythicSim,
    out_vertices_zup: *mut *const f32,
    out_triangle_count: *mut usize,
) -> c_int {
    clear_last_error();
    if sim.is_null() || out_vertices_zup.is_null() || out_triangle_count.is_null() {
        return invalid("null nav_debug_triangles argument");
    }
    let triangles = (*sim)
        .inner
        .navigation()
        .map(|n| n.mesh.debug_triangles())
        .unwrap_or_default();
    NAV_DEBUG_BUF.with(|buf| {
        let mut b = buf.borrow_mut();
        b.clear();
        b.extend(triangles.iter().flat_map(|t| t.iter().flatten().copied()));
        *out_vertices_zup = b.as_ptr();
        *out_triangle_count = triangles.len();
    });
    STATUS_OK
}

#[no_mangle]
pub unsafe extern "C" fn mythic_sim_spawn_body(
    sim: *mut MythicSim,
    character_id: u32,
    pose: *const MythicPose,
    out_body_id: *mut u32,
) -> c_int {
    clear_last_error();
    if sim.is_null() || pose.is_null() || out_body_id.is_null() {
        return invalid("null spawn_body argument");
    }
    match lifecycle::spawn_body(
        &mut (*sim).inner.world,
        CharacterId(character_id),
        Pose::from(&*pose),
    ) {
        Ok(body) => {
            *out_body_id = body.0;
            STATUS_OK
        }
        Err(e) => sim_status(Err(e)),
    }
}

#[no_mangle]
pub unsafe extern "C" fn mythic_sim_despawn_body(sim: *mut MythicSim, body_id: u32) -> c_int {
    clear_last_error();
    if sim.is_null() {
        return invalid("sim is null");
    }
    sim_status(lifecycle::despawn_body(
        &mut (*sim).inner.world,
        BodyId(body_id),
    ))
}

#[no_mangle]
pub unsafe extern "C" fn mythic_sim_possess(
    sim: *mut MythicSim,
    controller_id: u32,
    body_id: u32,
) -> c_int {
    clear_last_error();
    if sim.is_null() {
        return invalid("sim is null");
    }
    sim_status(possession::possess(
        &mut (*sim).inner.world,
        ControllerId(controller_id),
        BodyId(body_id),
    ))
}

#[no_mangle]
pub unsafe extern "C" fn mythic_sim_unpossess(sim: *mut MythicSim, controller_id: u32) -> c_int {
    clear_last_error();
    if sim.is_null() {
        return invalid("sim is null");
    }
    sim_status(possession::unpossess(
        &mut (*sim).inner.world,
        ControllerId(controller_id),
    ))
}

/// Body possessed by `controller_id`, or 0 when it has none.
#[no_mangle]
pub unsafe extern "C" fn mythic_sim_controller_body(
    sim: *const MythicSim,
    controller_id: u32,
    out_body_id: *mut u32,
) -> c_int {
    clear_last_error();
    if sim.is_null() || out_body_id.is_null() {
        return invalid("null controller_body argument");
    }
    match (*sim).inner.world.controller(ControllerId(controller_id)) {
        Some(controller) => {
            *out_body_id = controller.body.map_or(0, |b| b.0);
            STATUS_OK
        }
        None => sim_status(Err(SimError::UnknownController)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mythic_definitions::damage_types::DamageTypeId;
    use mythic_combat::look_direction;
    use mythic_math::Vector3;

    #[test]
    fn damaged_event_carries_its_damage_type() {
        let typed = MythicEvent::from(&SimEvent::Damaged {
            target: CharacterId(3),
            source: Some(CharacterId(5)),
            damage_type: Some(DamageTypeId(2)),
            amount: 7.5,
        });
        assert_eq!(typed.kind, MYTHIC_EVENT_DAMAGED);
        assert_eq!((typed.character_id, typed.other_id, typed.detail), (3, 5, 2));
        assert_eq!(typed.amount, 7.5);
        let untyped = MythicEvent::from(&SimEvent::Damaged {
            target: CharacterId(3),
            source: None,
            damage_type: None,
            amount: 1.0,
        });
        assert_eq!((untyped.other_id, untyped.detail), (0, MYTHIC_DAMAGE_UNTYPED));
    }

    #[test]
    fn exploded_event_carries_source_point_and_radius() {
        let event = MythicEvent::from(&SimEvent::Exploded {
            source: CharacterId(4),
            point: Vector3::new(1.0, 2.0, 3.0),
            radius: 5.0,
            accessory: Some(3),
        });
        assert_eq!(event.kind, MYTHIC_EVENT_EXPLODED);
        assert_eq!((event.other_id, event.amount, event.detail), (4, 5.0, 3));
        assert_eq!((event.pose.x, event.pose.y, event.pose.z), (1.0, 2.0, 3.0));
    }

    #[test]
    fn missile_impact_names_its_accessory() {
        let event = MythicEvent::from(&SimEvent::MissileImpact {
            point: Vector3::new(1.0, 2.0, 3.0),
            accessory: Some(2),
        });
        assert_eq!((event.kind, event.detail), (MYTHIC_EVENT_MISSILE_IMPACT, 2));
        let none = MythicEvent::from(&SimEvent::MissileImpact {
            point: Vector3::ZERO,
            accessory: None,
        });
        assert_eq!(none.detail, MYTHIC_NO_DEFINITION);
    }

    #[test]
    fn affected_event_names_recipient_source_and_accessory() {
        let event = MythicEvent::from(&SimEvent::Affected {
            source: CharacterId(2),
            target: CharacterId(5),
            accessory: 3,
        });
        assert_eq!(event.kind, MYTHIC_EVENT_AFFECTED);
        assert_eq!((event.character_id, event.other_id, event.detail), (5, 2, 3));
    }

    #[test]
    fn bodies_name_their_character_definition() {
        let fixture = mythic_definitions::shipped_documents();
        let names: Vec<CString> = fixture.iter().map(|d| CString::new(d.name).unwrap()).collect();
        let documents: Vec<MythicDataDocument> = fixture
            .iter()
            .zip(&names)
            .map(|(d, name)| MythicDataDocument {
                name: name.as_ptr(),
                bytes: d.bytes.as_ptr(),
                len: d.bytes.len(),
            })
            .collect();
        unsafe {
            let mut sim: *mut MythicSim = ptr::null_mut();
            assert_eq!(mythic_sim_create(&mut sim), STATUS_OK);
            assert_eq!(mythic_sim_load_definitions(sim, documents.as_ptr(), documents.len()), STATUS_OK);
            let spitter = CString::new("spitter").unwrap();
            let mut character = 0u32;
            assert_eq!(mythic_sim_create_character(sim, spitter.as_ptr(), &mut character), STATUS_OK);
            let pose = MythicPose { x: 1.0, y: 2.0, z: 0.0, yaw: 0.0, pitch: 0.0 };
            let mut body = 0u32;
            assert_eq!(mythic_sim_spawn_body(sim, character, &pose, &mut body), STATUS_OK);
            let mut view = std::mem::zeroed::<MythicBodyView>();
            assert_eq!(mythic_sim_body_view(sim, body, &mut view), STATUS_OK);
            let id = mythic_sim_character_definition_id(sim, view.definition_index);
            assert_eq!(std::ffi::CStr::from_ptr(id).to_str(), Ok("spitter"));
            assert!(mythic_sim_character_definition_id(sim, -1).is_null());
            assert!(mythic_sim_character_definition_id(sim, 99).is_null());

            let spawned = host_event(
                &(*sim).inner,
                &SimEvent::BodySpawned { body: BodyId(body), character: CharacterId(character), pose: Pose::default() },
            );
            assert_eq!(spawned.kind, MYTHIC_EVENT_BODY_SPAWNED);
            assert_eq!(spawned.detail, view.definition_index as u32);
            let unknown = host_event(
                &(*sim).inner,
                &SimEvent::BodySpawned { body: BodyId(body), character: CharacterId(999), pose: Pose::default() },
            );
            assert_eq!(unknown.detail, MYTHIC_NO_DEFINITION);

            // ACTIVATED names the accessory definition and the user's body.
            let activated = host_event(
                &(*sim).inner,
                &SimEvent::Activated {
                    character: CharacterId(character),
                    accessory: mythic_ids::AccessoryId(1),
                    definition: 4,
                    kind: ActivationKind::Melee,
                },
            );
            assert_eq!((activated.kind, activated.other_id, activated.body_id), (MYTHIC_EVENT_ACTIVATED, 4, body));

            // Debug accessories: known ids queue, unknown ones and null fail.
            let haste = CString::new("haste").unwrap();
            let nonsense = CString::new("nonsense").unwrap();
            assert_eq!(mythic_sim_debug_add_accessory(sim, character, haste.as_ptr(), 1.0), STATUS_OK);
            assert_ne!(mythic_sim_debug_add_accessory(sim, character, nonsense.as_ptr(), 0.0), STATUS_OK);
            assert_ne!(mythic_sim_debug_add_accessory(sim, character, ptr::null(), 0.0), STATUS_OK);
            mythic_sim_destroy(sim);
        }
    }

    #[test]
    fn damage_type_and_action_category_ids_resolve_after_loading() {
        let fixture = mythic_definitions::shipped_documents();
        let names: Vec<CString> = fixture.iter().map(|d| CString::new(d.name).unwrap()).collect();
        let documents: Vec<MythicDataDocument> = fixture
            .iter()
            .zip(&names)
            .map(|(d, name)| MythicDataDocument {
                name: name.as_ptr(),
                bytes: d.bytes.as_ptr(),
                len: d.bytes.len(),
            })
            .collect();
        unsafe {
            let mut sim: *mut MythicSim = ptr::null_mut();
            assert_eq!(mythic_sim_create(&mut sim), STATUS_OK);
            assert!(mythic_sim_damage_type_id(sim, 0).is_null(), "nothing before loading");
            assert_eq!(mythic_sim_load_definitions(sim, documents.as_ptr(), documents.len()), STATUS_OK);
            assert_eq!(mythic_sim_action_category_count(sim), 3);
            let ranged = mythic_sim_action_category_id(sim, 1);
            assert_eq!(std::ffi::CStr::from_ptr(ranged).to_str(), Ok("ranged"));
            assert!(mythic_sim_action_category_id(sim, 3).is_null());
            let physical = mythic_sim_damage_type_id(sim, 0);
            assert_eq!(std::ffi::CStr::from_ptr(physical).to_str(), Ok("physical"));
            assert!(mythic_sim_damage_type_id(sim, 1).is_null());
            assert!(mythic_sim_damage_type_id(sim, MYTHIC_DAMAGE_UNTYPED).is_null());
            mythic_sim_destroy(sim);
        }
    }

    #[test]
    fn obstacles_view_reports_each_obstacle() {
        unsafe {
            let mut sim: *mut MythicSim = ptr::null_mut();
            assert_eq!(mythic_sim_create(&mut sim), STATUS_OK);
            (*sim).inner.world.obstacles.push(mythic_world::Obstacle {
                id: mythic_ids::ObstacleId(7),
                owner: CharacterId(2),
                accessory: 3,
                effect: 0,
                position: Vector3::new(1.0, 2.0, 3.0),
                yaw: 0.5,
                size: [4.4, 1.7, 0.2],
                remaining: 4.5,
            });
            let mut views: *const MythicObstacleView = ptr::null();
            let mut count = 0usize;
            assert_eq!(mythic_sim_obstacles(sim, &mut views, &mut count), STATUS_OK);
            assert_eq!(count, 1);
            let view = *views;
            assert_eq!((view.obstacle_id, view.owner_id, view.accessory_index), (7, 2, 3));
            assert_eq!((view.x, view.y, view.z, view.yaw), (1.0, 2.0, 3.0, 0.5));
            assert_eq!((view.width, view.height, view.depth, view.remaining), (4.4, 1.7, 0.2, 4.5));
            assert_eq!(mythic_sim_obstacles(sim, ptr::null_mut(), &mut count), STATUS_INVALID_ARGUMENT);
            mythic_sim_destroy(sim);
        }
    }

    #[test]
    fn wounded_event_carries_the_blow_direction_as_a_look() {
        for (yaw, pitch) in [(0.0f32, 0.0f32), (1.2, -0.3), (-2.5, 0.4), (3.0, 0.0)] {
            let direction = look_direction(yaw, pitch);
            let event = MythicEvent::from(&SimEvent::Wounded {
                target: CharacterId(3),
                point: Vector3::new(1.0, 2.0, 3.0),
                direction,
            });
            assert_eq!(event.kind, MYTHIC_EVENT_WOUNDED);
            assert_eq!(event.character_id, 3);
            assert_eq!((event.pose.x, event.pose.y, event.pose.z), (1.0, 2.0, 3.0));
            let back = look_direction(event.pose.yaw, event.pose.pitch);
            assert!(
                back.distance(direction) < 1e-5,
                "{yaw},{pitch}: {back:?} vs {direction:?}"
            );
        }
    }
}
