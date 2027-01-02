//! The C ABI between the server and a mod library (see docs/MOD-ABI.md).
//!
//! Everything here is `#[repr(C)]` and calls are `extern "C"`, so a mod and the server need not
//! come from the same compiler or build. Nothing allocated on one side is freed on the other:
//! data is borrowed for the length of a call, and bytes going back to the server are copied
//! through a [`Sink`].
//!
//! Compatibility: [`ABI_VERSION`] changes only for breaking changes. New host functions are
//! appended to [`HostApi`]; `HostApi::size` tells a mod which ones the running server has.

use std::ffi::c_void;

/// Major version. The server refuses a library whose `MODDEDMC_ABI` differs.
pub const ABI_VERSION: u32 = 1;
/// `static MODDEDMC_ABI: u32` exported by every mod library.
pub const ABI_SYMBOL: &[u8] = b"MODDEDMC_ABI\0";
/// `static MODDEDMC_ID: Str`, the mod's id: namespace of everything it adds and name of its
/// data folder. Read before the mod is started.
pub const ID_SYMBOL: &[u8] = b"MODDEDMC_ID\0";
/// `extern "C" fn moddedmc_mod(host: *const HostApi) -> *const ModApi`, null on failure.
pub const ENTRY_SYMBOL: &[u8] = b"moddedmc_mod\0";

/// Borrowed bytes (UTF-8 where a string is meant). Valid for the call it is passed in, unless
/// documented otherwise.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Str {
    pub ptr: *const u8,
    pub len: usize,
}

impl Str {
    pub const EMPTY: Self = Self::new(&[]);

    pub const fn new(bytes: &[u8]) -> Self {
        Self {
            ptr: bytes.as_ptr(),
            len: bytes.len(),
        }
    }

    /// # Safety
    /// `ptr` must point to `len` readable bytes that outlive `'a`.
    pub const unsafe fn bytes<'a>(self) -> &'a [u8] {
        if self.len == 0 {
            &[]
        } else {
            // SAFETY: the caller's contract.
            unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
        }
    }

    /// Invalid UTF-8 reads as an empty string.
    ///
    /// # Safety
    /// As for [`Str::bytes`].
    pub unsafe fn str<'a>(self) -> &'a str {
        // SAFETY: the caller's contract.
        std::str::from_utf8(unsafe { self.bytes() }).unwrap_or_default()
    }
}

// SAFETY: a Str is a read-only borrow; whoever hands one out keeps the bytes alive and unchanged.
unsafe impl Send for Str {}
// SAFETY: as above.
unsafe impl Sync for Str {}

impl From<&str> for Str {
    fn from(s: &str) -> Self {
        Self::new(s.as_bytes())
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Pos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

/// An online player, valid only during the call it was passed in. Null means "no player".
#[repr(transparent)]
#[derive(Clone, Copy, Debug)]
pub struct PlayerRef(pub *const c_void);

/// Bytes handed back to the server, which copies them before `put` returns.
#[repr(C)]
pub struct Sink {
    pub ctx: *mut c_void,
    pub put: unsafe extern "C" fn(ctx: *mut c_void, key: u64, value: Str),
}

#[repr(C)]
pub struct MenuButton {
    pub label: Str,
    pub tooltip: Str,
    /// Sent back to every mod's `menu_click` when the player picks this button.
    pub action: Str,
}

/// Language folder requested by the player in this callback, if well-formed.
pub const PLAYER_LOCALE: &str = "moddedmc:player_locale";

/// Independent optional query; does not extend any already published table.
#[repr(C)]
pub struct PlayerLocaleV1 {
    /// Size in bytes of this named v1 table.
    pub size: usize,
    /// Copies at most 16 canonical ASCII bytes to the caller; zero means unavailable.
    pub read: unsafe extern "C" fn(PlayerRef, *mut [u8; 16]) -> u8,
}

/// Optional layout for vanilla menu dialogs.
pub const MENU_LAYOUT: &str = "moddedmc:menu_layout";

/// Show a button menu with an explicit grid layout.
#[repr(C)]
pub struct MenuLayoutV1 {
    /// Size of this table in bytes.
    pub size: usize,
    /// Show borrowed buttons with the specified column count and button width.
    pub show: unsafe extern "C" fn(PlayerRef, Str, Str, *const MenuButton, usize, u8, u16),
}

#[repr(C)]
pub struct TickEntry {
    pub entity_type: u32,
    pub pos: Pos,
    pub state: Str,
}

#[repr(C)]
pub struct BlockCall {
    pub entity_type: u32,
    pub pos: Pos,
    pub dimension: Str,
    pub state: Str,
    pub player: PlayerRef,
}

#[repr(C)]
pub struct CommandCall {
    /// Pass to `HostApi::reply`.
    pub source: *const c_void,
    /// Null when the console ran the command.
    pub player: PlayerRef,
    /// The whole command line, without the leading `/`.
    pub input: Str,
}

/// Registration handle, valid only during `ModApi::register`.
pub type Reg = *mut c_void;

/// Registration results: 0 is success.
pub mod code {
    pub const OK: i32 = 0;
    pub const INVALID_DEFINITION: i32 = 1;
    pub const DUPLICATE_ID: i32 = 2;
    pub const UNKNOWN_ENTITY_TYPE: i32 = 3;
    pub const UNSUPPORTED_STAND_IN: i32 = 4;
    /// The mod panicked.
    pub const PANICKED: i32 = 255;
}

/// Log levels for `HostApi::log`.
pub mod level {
    pub const ERROR: u32 = 0;
    pub const WARN: u32 = 1;
    pub const INFO: u32 = 2;
}

/// The server, as seen by a mod. Lives for the whole process. Every function may be called from
/// any thread.
#[repr(C)]
pub struct HostApi {
    pub abi_version: u32,
    /// `size_of::<HostApi>()` on the server; fields past a mod's own size do not exist there.
    pub size: usize,
    pub log: unsafe extern "C" fn(level: u32, message: Str),
    /// `<server>/config/<mod id>`, already created. Static.
    pub data_dir: Str,
    /// `tick_interval` 0 means event-driven only. Writes the entity type index to `out_index`.
    pub add_block_entity: unsafe extern "C" fn(
        reg: Reg,
        id: Str,
        state_version: u32,
        initial_state: Str,
        tick_interval: u32,
        out_index: *mut u32,
    ) -> i32,
    /// `block_entity` is the id of a block entity type this mod registered.
    pub add_block: unsafe extern "C" fn(
        reg: Reg,
        id: Str,
        display_name: Str,
        stand_in: Str,
        block_entity: Str,
    ) -> i32,
    /// A root command open to every player. `ModApi::command` gets `tag` and the whole input.
    pub add_command: unsafe extern "C" fn(reg: Reg, name: Str, description: Str, tag: u64) -> i32,
    /// Valid as long as the player reference.
    pub player_name: unsafe extern "C" fn(player: PlayerRef) -> Str,
    /// e.g. `minecraft:overworld`. Static.
    pub player_dimension: unsafe extern "C" fn(player: PlayerRef) -> Str,
    /// x, y, z, yaw, pitch.
    pub player_position: unsafe extern "C" fn(player: PlayerRef, out: *mut [f64; 5]),
    pub send_message: unsafe extern "C" fn(player: PlayerRef, text: Str, action_bar: bool),
    /// Answers a command's source, player or console.
    pub reply: unsafe extern "C" fn(source: *const c_void, text: Str),
    /// Puts the item that places `block_id` in the player's hand. False if no such block.
    pub give_block: unsafe extern "C" fn(player: PlayerRef, block_id: Str) -> bool,
    /// True if the move was accepted (a move to another dimension finishes shortly after).
    /// NaN yaw or pitch keeps the current one. False if no such dimension.
    pub teleport: unsafe extern "C" fn(
        player: PlayerRef,
        dimension: Str,
        x: f64,
        y: f64,
        z: f64,
        yaw: f32,
        pitch: f32,
    ) -> bool,
    pub show_menu: unsafe extern "C" fn(
        player: PlayerRef,
        title: Str,
        body: Str,
        buttons: *const MenuButton,
        count: usize,
    ),
    pub tick_count: unsafe extern "C" fn() -> u64,
    /// The n-th loaded dimension, or an empty string past the end. Static.
    pub dimension: unsafe extern "C" fn(index: usize) -> Str,
    /// Finds a process-lifetime interface table by exact name and version, or returns null.
    pub get_interface: unsafe extern "C" fn(name: Str, version: u32) -> *const c_void,
    /// Native carrier goal and attack-target control (optional ABI 1 suffix).
    pub mob_goal_control: *const MobGoalControlV1,
    /// Native navigation malus at a block for this actor; NaN if unavailable.
    pub actor_path_malus: unsafe extern "C" fn(actor: EntityRef, x: i32, y: i32, z: i32) -> f32,
}

/// Native goal classes, independent of Pumpkin's Rust types.
pub mod native_goal_kind {
    pub const SWIM: u32 = 0;
    pub const MELEE_ATTACK: u32 = 1;
    pub const WANDER: u32 = 2;
    pub const LOOK_AROUND: u32 = 3;
    pub const LEAP_AT_TARGET: u32 = 4;
    pub const REVENGE: u32 = 5;
    pub const ACTIVE_TARGET: u32 = 6;
    pub const ESCAPE_DANGER: u32 = 7;
    pub const FOLLOW_PARENT: u32 = 8;
    pub const RANDOM_SWIMMING: u32 = 9;
    pub const MOVE_TOWARDS_RESTRICTION: u32 = 10;
    pub const ZOMBIE_ATTACK: u32 = 11;
    pub const LOOK_AT_ENTITY: u32 = 12;
    pub const WATER_AVOIDING_WANDER: u32 = 13;
    /// Native crossbow attack at speed 1, with the supplied range in blocks.
    pub const RANGED_CROSSBOW_ATTACK: u32 = 14;
    pub const OPEN_DOOR: u32 = 15;
    // Registration-time goals in moddedmc:mob_goals.
    pub const SIT_WHEN_ORDERED_TO: u32 = 16;
    pub const FOLLOW_OWNER: u32 = 17;
    pub const BEG: u32 = 18;
    pub const OWNER_HURT_BY_TARGET: u32 = 19;
    pub const OWNER_HURT_TARGET: u32 = 20;
    pub const UNTAMED_TARGET: u32 = 21;
    /// Staged navigation only. Test age when starting a panic route.
    pub const BABY_ESCAPE_DANGER: u32 = 22;
    /// Registration only. Seek the first water block in reach when stranded.
    pub const TRY_FIND_WATER: u32 = 23;
    /// Registration only. Revenge with a bounded list of exact logical mob IDs in target.
    pub const FAMILY_REVENGE: u32 = 24;
}

/// Native checks of a loaded candidate, returned by `MobGoalControlV1::target_predicates`.
pub mod native_target_predicate {
    pub const VALID: u32 = 1;
    pub const CAN_ATTACK: u32 = 1 << 1;
    pub const IN_MELEE_RANGE: u32 = 1 << 2;
    pub const WITHIN_HOME: u32 = 1 << 3;
    pub const INVISIBLE: u32 = 1 << 4;
    pub const ANGRY_AT: u32 = 1 << 5;
    pub const LINE_OF_SIGHT: u32 = 1 << 6;
}

pub type TargetChangedCallback = unsafe extern "C" fn(WorldRef, EntityRef, i32, i32);

pub const MOB_GOALS: &str = "moddedmc:mob_goals";

/// One native goal staged for every instance of a registered logical species.
#[repr(C)]
pub struct NativeGoalDefinition {
    pub goal: u32,
    pub priority: u8,
    pub option: bool,
    pub speed: f64,
    pub distance: f32,
    pub stop_distance: f32,
    pub target: Str,
}

/// Registration-time native goals for fresh and restored logical mobs.
#[repr(C)]
pub struct MobGoalsV1 {
    pub size: usize,
    pub add: unsafe extern "C" fn(Reg, Str, *const NativeGoalDefinition) -> i32,
}

/// Timed native goals for every fresh and restored logical mob.
#[repr(C)]
pub struct MobGoalsV2 {
    pub size: usize,
    pub add_target: unsafe extern "C" fn(Reg, Str, u8, Str, u16, bool, bool) -> i32,
    pub add_stroll: unsafe extern "C" fn(Reg, Str, u8, f64, i32) -> i32,
}

/// Per-goal state stays in its defining mod. A non-null instance is exclusively
/// owned by one selector, may move between threads and must be destroyed once.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GoalFactory {
    pub create: unsafe extern "C" fn() -> *mut c_void,
    pub call: unsafe extern "C" fn(*mut c_void, u32, WorldRef, EntityRef) -> bool,
    pub destroy: unsafe extern "C" fn(*mut c_void),
}

/// Register factories for custom selector entries on logical mobs.
#[repr(C)]
pub struct MobGoalsV3 {
    pub size: usize,
    pub add: unsafe extern "C" fn(Reg, Str, u64, u8, u32, *const GoalFactory) -> i32,
}

#[test]
fn mob_goals_v3_layout() {
    use std::mem::offset_of;
    assert_eq!(offset_of!(MobGoalsV3, size), 0);
    assert_eq!(offset_of!(MobGoalsV3, add), 8);
    assert_eq!(size_of::<MobGoalsV3>(), 16);
    assert_eq!(offset_of!(GoalFactory, create), 0);
    assert_eq!(offset_of!(GoalFactory, call), 8);
    assert_eq!(offset_of!(GoalFactory, destroy), 16);
    assert_eq!(size_of::<GoalFactory>(), 24);
}

#[test]
fn mob_goals_v2_layout() {
    use std::mem::offset_of;
    assert_eq!(offset_of!(MobGoalsV2, size), 0);
    assert_eq!(offset_of!(MobGoalsV2, add_target), 8);
    assert_eq!(offset_of!(MobGoalsV2, add_stroll), 16);
    assert_eq!(size_of::<MobGoalsV2>(), 24);
}

#[test]
fn mob_goals_v1_layout() {
    use std::mem::offset_of;
    assert_eq!(offset_of!(MobGoalsV1, size), 0);
    assert_eq!(offset_of!(MobGoalsV1, add), 8);
    assert_eq!(size_of::<MobGoalsV1>(), 16);
    assert_eq!(offset_of!(NativeGoalDefinition, goal), 0);
    assert_eq!(offset_of!(NativeGoalDefinition, priority), 4);
    assert_eq!(offset_of!(NativeGoalDefinition, option), 5);
    assert_eq!(offset_of!(NativeGoalDefinition, speed), 8);
    assert_eq!(offset_of!(NativeGoalDefinition, distance), 16);
    assert_eq!(offset_of!(NativeGoalDefinition, stop_distance), 20);
    assert_eq!(offset_of!(NativeGoalDefinition, target), 24);
    assert_eq!(size_of::<NativeGoalDefinition>(), 40);
}

pub const MOB_TARGET_VETO: &str = "moddedmc:mob_target_veto";

/// Stable reasons for a proposed attack target. Direct setters use UNKNOWN.
pub mod target_reason {
    pub const UNKNOWN: u32 = 0;
    pub const CLOSEST_PLAYER: u32 = 1;
    pub const CLOSEST_ENTITY: u32 = 2;
    pub const RANDOM_TARGET: u32 = 3;
    pub const RETALIATION: u32 = 4;
    pub const ALLY_RETALIATION: u32 = 5;
    pub const OWNER_DEFENSE: u32 = 6;
    pub const OWNER_ATTACK: u32 = 7;
    pub const PIGLIN_ALERT: u32 = 8;
    pub const ANGRY: u32 = 9;
}

pub type TargetVetoCallback = unsafe extern "C" fn(WorldRef, EntityRef, EntityRef, u32) -> bool;

#[repr(C)]
pub struct MobTargetVetoV1 {
    pub size: usize,
    /// One synchronous read-only filter per mod; false retains the prior target.
    pub register: unsafe extern "C" fn(Reg, TargetVetoCallback) -> i32,
    /// Filter each proactive target candidate and an active goal's current target.
    pub register_active_filter: unsafe extern "C" fn(Reg, Str, TargetVetoCallback) -> i32,
}

#[repr(C)]
pub struct MobGoalControlV1 {
    pub size: usize,
    /// Add a native goal at priority. Speed applies to melee/wander/leap;
    /// target_type names the vanilla entity type for ACTIVE_TARGET (empty means any)
    /// or LOOK_AT_ENTITY (required; speed is the look range).
    pub add: unsafe extern "C" fn(EntityRef, u32, u8, f64, Str) -> bool,
    /// Remove matching native registrations; priority -1 matches every priority.
    pub remove: unsafe extern "C" fn(EntityRef, u32, i32) -> usize,
    /// Clear one native selector, preserving mod callback goals.
    pub clear: unsafe extern "C" fn(EntityRef, bool) -> usize,
    /// Set a valid loaded attack target, or clear with -1.
    pub set_target: unsafe extern "C" fn(WorldRef, EntityRef, i32) -> bool,
    pub target: unsafe extern "C" fn(EntityRef) -> i32,
    /// Register a committed target change observer for a mod mob type.
    pub on_target_changed: unsafe extern "C" fn(Reg, Str, TargetChangedCallback) -> i32,
    /// Evaluate native combat predicates on a loaded candidate in the mob's world.
    pub target_predicates: unsafe extern "C" fn(EntityRef, i32) -> u32,
}

pub const WORLD: &str = "moddedmc:world";
pub const SCOREBOARD: &str = "moddedmc:scoreboard";
pub const SCOREBOARD_UNAVAILABLE: i32 = -1;
pub const SCOREBOARD_MISSING: i32 = 0;
pub const SCOREBOARD_FOUND: i32 = 1;

/// Borrowed holder name and signed score from a snapshot. Called inline after releasing
/// the scoreboard lock; the visitor must not unwind or retain the name.
pub type ScoreRowVisit = unsafe extern "C" fn(ctx: *mut c_void, holder: Str, value: i32);

#[repr(C)]
pub struct ScoreboardV1 {
    pub size: usize,
    /// Native server scoreboard rows, including offline/fake holders, sorted by holder name.
    /// FOUND with no visits means the objective exists and is empty; MISSING is distinct.
    pub rows: unsafe extern "C" fn(Str, *mut c_void, ScoreRowVisit) -> i32,
    /// Create a dummy objective, or accept an existing dummy without changing its metadata.
    /// Reject an existing objective with a different criterion.
    pub ensure_dummy: unsafe extern "C" fn(Str, Str) -> bool,
    /// Set an existing dummy objective's score, retaining the row's display metadata.
    pub set_dummy_score: unsafe extern "C" fn(Str, Str, i32) -> bool,
    /// Snapshot online player scoreboard names and a registered vanilla statistic.
    /// False for an unavailable server or unknown category/statistic; zero is a valid value.
    pub online_statistics: unsafe extern "C" fn(Str, Str, *mut c_void, ScoreRowVisit) -> bool,
    /// Set only the friendly-invisibility option; an empty team name selects every existing team.
    pub set_friendly_invisibles: unsafe extern "C" fn(Str, bool) -> bool,
    /// Return FOUND, MISSING or UNAVAILABLE for a native team.
    pub team_exists: unsafe extern "C" fn(Str) -> i32,
    /// Create or update a team and reconcile its named player holders. Entity UUID
    /// holders are retained. The borrowed player array is valid for this call only.
    pub sync_team: unsafe extern "C" fn(Str, Str, u8, u8, *const Str, usize) -> bool,
    /// Join a holder to an existing team, or remove it only from that team.
    pub set_team_member: unsafe extern "C" fn(Str, Str, bool) -> bool,
    /// Remove a team if present; missing teams are a successful no-op.
    pub remove_team: unsafe extern "C" fn(Str) -> bool,
    /// Set only the friendly-fire option; an empty team name selects every existing team.
    pub set_friendly_fire: unsafe extern "C" fn(Str, bool) -> bool,
    /// Persist the native scoreboard before acknowledging a cross-store update.
    pub flush: unsafe extern "C" fn() -> bool,
}

pub const CHUNKS: &str = "moddedmc:chunks";
pub const COMMANDS: &str = "moddedmc:commands";
pub const LIFECYCLE: &str = "moddedmc:lifecycle";
pub const WORLD_LIFECYCLE: &str = "moddedmc:world_lifecycle";
pub const TEMPORARY_BEDS: &str = "moddedmc:temporary_beds";

#[repr(C)]
pub struct WorldV1 {
    pub size: usize,
    /// The n-th loaded dimension, or empty past the end. Static.
    pub dimension: unsafe extern "C" fn(index: usize) -> Str,
    /// The command source's dimension, or empty if it has none. Static.
    pub command_dimension: unsafe extern "C" fn(source: *const c_void) -> Str,
    /// Read spawn and border parameters for an already loaded dimension.
    pub selection_bounds: unsafe extern "C" fn(Str, *mut DimensionBounds) -> bool,
    /// Check whether at least this many players are online across loaded dimensions.
    pub has_online_players: unsafe extern "C" fn(usize) -> bool,
}

/// Finite block-coordinate bounds for a dimension.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DimensionBounds {
    pub spawn: Pos,
    pub border_center_x: f64,
    pub border_center_z: f64,
    pub border_diameter: f64,
}

pub const LOADED_WORLDS: &str = "moddedmc:loaded_worlds";

/// The world is borrowed only until the visitor returns. The visitor must not unwind.
pub type LoadedWorldVisit = unsafe extern "C" fn(ctx: *mut c_void, world: WorldRef);

#[repr(C)]
pub struct LoadedWorldsV1 {
    pub size: usize,
    /// Visit a uniquely matched loaded world by its canonical namespaced ID.
    /// Calls the visitor once inline on success and returns true. Returns false without
    /// calling it for invalid IDs or unavailable worlds. The lookup never loads chunks.
    pub with_world:
        unsafe extern "C" fn(dimension: Str, ctx: *mut c_void, visit: LoadedWorldVisit) -> bool,
}

/// Called exactly once for every accepted request. May run before the submit call returns.
pub type ChunkCompletion = unsafe extern "C" fn(ctx: *mut c_void, generated: bool);
pub type ChunkRequest = unsafe extern "C" fn(
    dimension: Str,
    x: i32,
    z: i32,
    ctx: *mut c_void,
    completed: ChunkCompletion,
) -> bool;

pub type RegionQuery = unsafe extern "C" fn(
    dimension: Str,
    region_x: i32,
    region_z: i32,
    ctx: *mut c_void,
    complete: unsafe extern "C" fn(*mut c_void, Str),
) -> bool;

#[repr(C)]
pub struct ChunksV1 {
    pub size: usize,
    /// Submit an async check for a loaded or saved chunk. False means rejected; no callback.
    pub is_generated: ChunkRequest,
    /// Check first, then generate/load if missing. Reports false if the job is interrupted.
    pub ensure_generated: ChunkRequest,
    /// List saved region coordinates. Each sink value contains x and z as little-endian i32s.
    pub saved_regions: unsafe extern "C" fn(dimension: Str, out: Sink) -> bool,
    /// Read one region asynchronously. The borrowed result is 1024 row-major status bytes.
    pub region_status: unsafe extern "C" fn(
        dimension: Str,
        region_x: i32,
        region_z: i32,
        ctx: *mut c_void,
        complete: unsafe extern "C" fn(*mut c_void, Str),
    ) -> bool,
    /// Load/generate a chunk to full even if a partial image already exists.
    pub generate_full: ChunkRequest,
    /// Delete an unloaded saved chunk and its saved entities during dimension maintenance.
    /// A successful callback indicates removal. No generation or ticket acquisition.
    pub trim_saved:
        unsafe extern "C" fn(Str, i32, i32, ChunkTrim, *mut c_void, ChunkCompletion) -> bool,
    /// Same callback lifetime and row order as region_status. Each byte contains
    /// a status in the low two bits and the REGION_* metadata flags below.
    pub region_metadata: RegionQuery,
}

/// Bounds and age threshold for a saved chunk trim request.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ChunkTrim {
    pub min_inhabited_ticks: u64,
    pub max_inhabited_ticks: u64,
    /// Zero disables the timestamp check.
    pub modified_at_or_before: u64,
}

pub const REGION_STATUS_UNKNOWN: u8 = 0;
pub const REGION_STATUS_EMPTY: u8 = 1;
pub const REGION_STATUS_PARTIAL: u8 = 2;
pub const REGION_STATUS_FULL: u8 = 3;
pub const REGION_STATUS_MASK: u8 = 3;
/// The saved NBT contains isLightOn, including when its value is false.
pub const REGION_LIGHT_TAG: u8 = 1 << 2;
/// The saved NBT contains a positive LastUpdate long.
pub const REGION_POSITIVE_UPDATE: u8 = 1 << 3;
/// Saved DataVersion is at least the host's current version.
pub const REGION_CURRENT_VERSION: u8 = 1 << 4;
/// Native PUMP header. No Java NBT save tags are implied.
pub const REGION_PUMP: u8 = 1 << 5;
/// A loaded or queued chunk supersedes disk. No saved fields are implied.
pub const REGION_IN_MEMORY: u8 = 1 << 6;

pub const CHUNK_TICKETS: &str = "moddedmc:chunk_tickets";

#[repr(C)]
pub struct ChunkTicketsV1 {
    pub size: usize,
    /// Retain the square of chunks around the center. Zero means rejected.
    pub acquire: unsafe extern "C" fn(Str, Str, i32, i32, u8, bool) -> u64,
    pub release: unsafe extern "C" fn(Str, u64) -> bool,
    pub count: unsafe extern "C" fn(Str) -> usize,
}

pub const DIMENSION_TRAVEL: &str = "moddedmc:dimension_travel";

#[repr(C)]
pub struct DimensionTravelV1 {
    pub size: usize,
    /// Submit a dimension transfer. Accepted requests complete exactly once.
    pub teleport:
        unsafe extern "C" fn(EntityRef, Str, Vec3, f32, f32, *mut c_void, ChunkCompletion) -> bool,
}

#[repr(C)]
pub struct DimensionTravelV2 {
    pub v1: DimensionTravelV1,
    /// Move a live player in their current world and debit exact experience points.
    /// The validation callback runs after the native teleport event and before either change.
    pub guarded_local: unsafe extern "C" fn(
        PlayerRef,
        Vec3,
        f32,
        f32,
        i32,
        i32,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void) -> bool,
    ) -> bool,
}

/// Exact held-stack preimage and replacement for a guarded relocation.
#[repr(C)]
pub struct TravelHandEdit {
    pub main_hand: bool,
    pub expected: Str,
    pub replacement: Str,
}

#[repr(C)]
pub struct DimensionTravelV3 {
    pub v2: DimensionTravelV2,
    /// Commit a guarded local move with the exact XP debit and held stack edit.
    pub guarded_local_hand: unsafe extern "C" fn(
        PlayerRef,
        Vec3,
        f32,
        f32,
        i32,
        i32,
        *const TravelHandEdit,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void) -> bool,
    ) -> bool,
}

#[repr(C)]
pub struct DimensionTravelV4 {
    pub v3: DimensionTravelV3,
    /// Guarded asynchronous move to another dimension. Accepted requests own their context
    /// until completion. The validation callback borrows the exact player and both worlds.
    pub guarded_dimension: GuardedDimensionTravelFn,
}
/// A guarded cross-dimension operation accepting one asynchronous completion.
pub type GuardedDimensionTravelFn = unsafe extern "C" fn(
    PlayerRef,
    Str,
    Vec3,
    f32,
    f32,
    i32,
    i32,
    *const TravelHandEdit,
    *mut c_void,
    unsafe extern "C" fn(*mut c_void, PlayerRef, WorldRef, WorldRef) -> bool,
    ChunkCompletion,
) -> bool;

#[repr(C)]
pub struct DimensionTravelV5 {
    pub v4: DimensionTravelV4,
    /// Journal the player's destination, costs and optional other participants before arrival.
    pub journaled_dimension: unsafe extern "C" fn(
        PlayerRef,
        Str,
        Vec3,
        f32,
        f32,
        i32,
        i32,
        *const TravelHandEdit,
        *const TravelArrivalParticipants,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, PlayerRef, WorldRef, WorldRef) -> bool,
        ChunkCompletion,
    ) -> bool,
}

/// Dimension travel with a journaled non-player entity tree.
#[repr(C)]
pub struct DimensionTravelV6 {
    pub v5: DimensionTravelV5,
    /// Journal a non-player entity tree and an optional exact source cell.
    pub journaled_entity_tree: unsafe extern "C" fn(
        EntityRef,
        Str,
        Vec3,
        f32,
        f32,
        *const ContentEntityEdit,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, EntityRef, WorldRef, WorldRef) -> bool,
        ChunkCompletion,
    ) -> bool,
}

/// Dimension travel with exact player inventory edits.
#[repr(C)]
pub struct DimensionTravelV7 {
    pub v6: DimensionTravelV6,
    /// Journal player slot edits with the destination and the other arrival participants.
    pub journaled_dimension_slots: unsafe extern "C" fn(
        PlayerRef,
        Str,
        Vec3,
        f32,
        f32,
        i32,
        i32,
        *const TravelHandEdit,
        *const TravelArrivalParticipants,
        *const PlayerSlotEdit,
        usize,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, PlayerRef, WorldRef, WorldRef) -> bool,
        ChunkCompletion,
    ) -> bool,
}

/// Dimension travel that also settles health and food costs.
#[repr(C)]
pub struct DimensionTravelV8 {
    pub v7: DimensionTravelV7,
    /// Journal health and hunger debits with an exact arrival.
    pub journaled_dimension_vitals: unsafe extern "C" fn(
        PlayerRef,
        Str,
        Vec3,
        f32,
        f32,
        i32,
        i32,
        *const TravelHandEdit,
        *const TravelArrivalParticipants,
        *const PlayerSlotEdit,
        usize,
        TravelVitalCosts,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, PlayerRef, WorldRef, WorldRef) -> bool,
        ChunkCompletion,
    ) -> bool,
}

/// Dimension travel with an additional archive participant.
#[repr(C)]
pub struct DimensionTravelV9 {
    pub v8: DimensionTravelV8,
    /// Journal a second named saved-data archive with the arrival.
    pub journaled_dimension_archives: unsafe extern "C" fn(
        PlayerRef,
        Str,
        Vec3,
        f32,
        f32,
        i32,
        i32,
        *const TravelArrivalUpdate,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, PlayerRef, WorldRef, WorldRef) -> bool,
        ChunkCompletion,
    ) -> bool,
}

pub const MAX_TRAVEL_FOLLOWERS: usize = 6;

/// The live runtime and persisted identities of a follower root.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TravelFollower {
    pub entity: i32,
    pub uuid: [u8; 16],
}

/// Dimension travel that also settles bounded follower trees.
#[repr(C)]
pub struct DimensionTravelV10 {
    pub v9: DimensionTravelV9,
    /// Add exact live non-player roots to the same cross-dimension journal decision.
    pub journaled_dimension_followers: unsafe extern "C" fn(
        PlayerRef,
        Str,
        Vec3,
        f32,
        f32,
        i32,
        i32,
        *const TravelArrivalUpdate,
        *const TravelFollower,
        usize,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, PlayerRef, WorldRef, WorldRef) -> bool,
        ChunkCompletion,
    ) -> bool,
}

/// Exact participant edits for a journaled player arrival.
#[repr(C)]
pub struct TravelArrivalUpdate {
    pub hand: *const TravelHandEdit,
    pub participants: *const TravelArrivalParticipants,
    pub slots: *const PlayerSlotEdit,
    pub slot_count: usize,
    pub vitals: TravelVitalCosts,
    pub extra_archive: *const OutputArchiveEdit,
}

/// Health and food to debit on committed arrival.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TravelVitalCosts {
    /// Nonnegative health points. A debit must leave the player alive.
    pub health: f32,
    /// Nonnegative food points, up to the native maximum.
    pub food: u32,
}

/// Optional preimages and replacements copied during travel submission.
#[repr(C)]
pub struct TravelArrivalParticipants {
    pub cell: *const ContentEntityEdit,
    pub archive: *const OutputArchiveEdit,
}

pub const PORTAL_TRAVEL: &str = "moddedmc:portal_travel";

/// Borrowed source contact and resolved exit. The mod owns the link and its lifetime.
#[repr(C)]
pub struct PortalContact {
    pub world: WorldRef,
    pub min: Vec3,
    pub max: Vec3,
    pub dimension: Str,
    pub position: Vec3,
}

/// Ticketed travel through a mod-owned portal with native contact and cooldown checks.
#[repr(C)]
pub struct PortalTravelV1 {
    pub size: usize,
    /// Submit travel for a live entity intersecting the portal while off cooldown.
    pub enter:
        unsafe extern "C" fn(EntityRef, *const PortalContact, *mut c_void, ChunkCompletion) -> bool,
}

pub const SAVED_CHUNK_SNAPSHOTS: &str = "moddedmc:saved_chunk_snapshots";
pub const SAVED_CHUNK_MAX_IN_FLIGHT: usize = 16;
pub const SAVED_CHUNK_MAX_POSITIONS: usize = 256;
pub const SAVED_CHUNK_UNKNOWN: u32 = 0;
pub const SAVED_CHUNK_MISSING: u32 = 1;
pub const SAVED_CHUNK_PRESENT: u32 = 2;

/// One input position's result. NBT is borrowed only for the completion call.
/// `state` is the canonical named-root block-state compound (Name, Properties).
/// `entity` is the complete named-root block-entity compound (id, x/y/z, data),
/// or empty for a state known not to have a block entity.
#[repr(C)]
pub struct SavedChunkCell {
    pub pos: Pos,
    pub status: u32,
    pub state: Str,
    pub entity: Str,
}

pub type SavedChunkCompletion = unsafe extern "C" fn(
    ctx: *mut c_void,
    dimension: Str,
    cells: *const SavedChunkCell,
    count: usize,
);

#[repr(C)]
pub struct SavedChunkSnapshotsV1 {
    pub size: usize,
    /// All positions must belong to one chunk. A rejected request never calls
    /// back; each accepted request completes exactly once in input order.
    /// No tickets, generation, or publication into the loaded chunk map.
    pub request: unsafe extern "C" fn(
        dimension: Str,
        positions: *const Pos,
        count: usize,
        ctx: *mut c_void,
        completed: SavedChunkCompletion,
    ) -> bool,
}

pub const COMMAND_ROOT: u32 = u32::MAX;
pub const COMMAND_LITERAL: u32 = 0;
pub const COMMAND_INTEGER: u32 = 1;
pub const COMMAND_STRING: u32 = 2;
pub const COMMAND_ENTITY: u32 = 3;
pub const COMMAND_ENTITIES: u32 = 4;
pub const COMMAND_PLAYER: u32 = 5;
pub const COMMAND_PLAYERS: u32 = 6;
pub const COMMAND_FLOAT: u32 = 7;
pub const COMMAND_WORD: u32 = 8;
pub const COMMAND_UUID: u32 = 9;
pub const COMMAND_IDENTIFIER: u32 = 10;
pub const COMMAND_GREEDY: u32 = 11;

pub type CommandEntityVisit = unsafe extern "C" fn(*mut c_void, WorldRef, EntityRef, Str);

/// A child in a command tree. Parents come before children.
#[repr(C)]
pub struct CommandNode {
    pub name: Str,
    /// Index in the same array, or COMMAND_ROOT for a direct child of the root.
    pub parent: u32,
    pub kind: u32,
    /// Inclusive bounds for an integer argument.
    pub min: i32,
    pub max: i32,
    /// Executable nodes call ModApi::command with tag.
    pub executable: bool,
    pub tag: u64,
}

/// Extended command node; the original CommandNode layout remains frozen.
#[repr(C)]
pub struct CommandBranch {
    pub node: CommandNode,
    /// Minimum operator level for this branch, in addition to its ancestors.
    pub op_level: u8,
}

#[repr(C)]
pub struct CommandsV1 {
    pub size: usize,
    /// Register a root literal with typed children and a default operator level (0 through 4).
    pub add: unsafe extern "C" fn(
        reg: Reg,
        name: Str,
        description: Str,
        op_level: u8,
        nodes: *const CommandNode,
        count: usize,
    ) -> i32,
    /// Read a parsed integer argument. False if it isn't present.
    pub integer: unsafe extern "C" fn(source: *const c_void, name: Str, out: *mut i32) -> bool,
    /// Send feedback, respecting the command source's feedback settings.
    pub feedback: unsafe extern "C" fn(source: *const c_void, message: Str),
    /// Copy a parsed string, word or resource identifier through the sink.
    pub string: unsafe extern "C" fn(source: *const c_void, name: Str, out: Sink) -> bool,
    /// Resolve a selector using its declared kind and visit borrowed entities and names.
    pub select: unsafe extern "C" fn(
        source: *const c_void,
        name: Str,
        kind: u32,
        ctx: *mut c_void,
        visit: CommandEntityVisit,
    ) -> bool,
    /// Find an online player by name or UUID across dimensions.
    pub online_player: unsafe extern "C" fn(
        source: *const c_void,
        name: Str,
        ctx: *mut c_void,
        visit: CommandEntityVisit,
    ) -> bool,
    pub failure: unsafe extern "C" fn(source: *const c_void, message: Str),
    /// Register branches with independent permission levels and float bounds (IEEE f32 bits).
    pub add_branches: unsafe extern "C" fn(
        reg: Reg,
        name: Str,
        description: Str,
        op_level: u8,
        nodes: *const CommandBranch,
        count: usize,
    ) -> i32,
    pub float: unsafe extern "C" fn(source: *const c_void, name: Str, out: *mut f32) -> bool,
    /// Register a tree with word and UUID arguments and an optional executable root.
    pub add_tree: unsafe extern "C" fn(
        reg: Reg,
        name: Str,
        description: Str,
        op_level: u8,
        root_executable: bool,
        root_tag: u64,
        nodes: *const CommandBranch,
        count: usize,
    ) -> i32,
    /// Read a parsed UUID in network byte order.
    pub uuid: unsafe extern "C" fn(source: *const c_void, name: Str, out: *mut [u8; 16]) -> bool,
    /// Resolve a name in the live server profile cache without a network lookup.
    pub cached_player_uuid:
        unsafe extern "C" fn(source: *const c_void, name: Str, out: *mut [u8; 16]) -> bool,
    /// The resolved command position and [yaw, pitch], including execute overrides.
    pub origin:
        unsafe extern "C" fn(source: *const c_void, pos: *mut Vec3, angles: *mut [f32; 2]) -> bool,
    /// Lookup a cached profile name without an external lookup.
    pub cached_player_name: unsafe extern "C" fn(*const c_void, *const [u8; 16], Sink) -> bool,
}

pub type StopCallback = unsafe extern "C" fn();
/// Returns true if the mod applied its configuration, false if it retained the old one.
pub type ConfigReloadCallback = unsafe extern "C" fn() -> bool;
/// The UUID, world and player are borrowed for this callback only.
pub type PlayerJoinCallback = unsafe extern "C" fn(WorldRef, PlayerRef, *const [u8; 16]);

#[repr(C)]
pub struct LifecycleV1 {
    pub size: usize,
    /// Register one callback, run on a blocking thread at shutdown before worlds save.
    pub on_stopping: unsafe extern "C" fn(reg: Reg, callback: StopCallback) -> i32,
    /// Register one callback for players entering the server after login.
    pub on_player_join: unsafe extern "C" fn(reg: Reg, callback: PlayerJoinCallback) -> i32,
    /// Send a modern Minecraft JSON text component; false for invalid input.
    pub send_component: unsafe extern "C" fn(PlayerRef, Str, bool) -> bool,
    /// Register one callback, run synchronously at the next server tick after an operator reload.
    pub on_config_reload: unsafe extern "C" fn(reg: Reg, callback: ConfigReloadCallback) -> i32,
    /// Register one callback to run once after all modules register and the worlds are ready.
    pub on_started: unsafe extern "C" fn(reg: Reg, callback: StopCallback) -> i32,
}

/// A native night skip, expressed as absolute world day time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct NightSkip {
    pub from: i64,
    pub to: i64,
}

pub mod raid_phase {
    pub const STARTED: u32 = 0;
    pub const WAVE: u32 = 1;
    pub const VICTORY: u32 = 2;
    pub const LOSS: u32 = 3;
    pub const STOPPED: u32 = 4;
}

/// Snapshot of a native raid transition, borrowed by its observer.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct RaidTransition {
    pub id: i32,
    pub center: Pos,
    pub waves_spawned: i32,
    pub phase: u32,
}

pub type SleepObserver = unsafe extern "C" fn(WorldRef, EntityRef, Pos, bool);
pub type NightSkipVeto = unsafe extern "C" fn(WorldRef, NightSkip) -> bool;
pub type NightSkipObserver = unsafe extern "C" fn(WorldRef, NightSkip);
pub type RaidObserver = unsafe extern "C" fn(WorldRef, RaidTransition);

/// Fixed v1 callback set. Null entries opt out of that event.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct WorldLifecycleCallbacks {
    /// Called after the native player or mob starts or stops sleeping.
    pub sleep: Option<SleepObserver>,
    /// True vetoes the proposed night skip for this tick.
    pub veto_night_skip: Option<NightSkipVeto>,
    /// Called after a successful night skip.
    pub night_skipped: Option<NightSkipObserver>,
    /// Called on the world tick for newly created raids, spawned waves and terminal results.
    pub raid: Option<RaidObserver>,
}

/// Two loaded halves of the same native content block, with the states the caller checked.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SleepingPlace {
    pub head: Pos,
    pub foot: Pos,
    pub head_state: u32,
    pub foot_state: u32,
}

/// Player rest on a temporary bed, without binding a respawn position.
#[repr(C)]
pub struct TemporaryBedsV1 {
    pub size: usize,
    pub safe: unsafe extern "C" fn(PlayerRef, SleepingPlace) -> bool,
    pub start: unsafe extern "C" fn(PlayerRef, SleepingPlace) -> bool,
    pub occupied: unsafe extern "C" fn(WorldRef, Pos) -> bool,
    pub wake: unsafe extern "C" fn(WorldRef, Pos) -> bool,
}

#[test]
fn temporary_beds_layout() {
    use std::mem::offset_of;
    assert_eq!(size_of::<SleepingPlace>(), 32);
    assert_eq!(offset_of!(SleepingPlace, head), 0);
    assert_eq!(offset_of!(SleepingPlace, foot), 12);
    assert_eq!(offset_of!(SleepingPlace, head_state), 24);
    assert_eq!(offset_of!(SleepingPlace, foot_state), 28);
    assert_eq!(size_of::<TemporaryBedsV1>(), 40);
    assert_eq!(offset_of!(TemporaryBedsV1, size), 0);
    assert_eq!(offset_of!(TemporaryBedsV1, safe), 8);
    assert_eq!(offset_of!(TemporaryBedsV1, start), 16);
    assert_eq!(offset_of!(TemporaryBedsV1, occupied), 24);
    assert_eq!(offset_of!(TemporaryBedsV1, wake), 32);
}

/// Native sleep, night skip and raid lifecycle subscriptions.
#[repr(C)]
pub struct WorldLifecycleV1 {
    pub size: usize,
    /// Register one callback set per mod. Handles are borrowed for each notification.
    pub subscribe: unsafe extern "C" fn(Reg, WorldLifecycleCallbacks) -> i32,
}

/// A mod, as seen by the server. Returned by `moddedmc_mod`; lives for the whole process. Calls
/// may come from several threads at once.
#[repr(C)]
pub struct ModApi {
    pub abi_version: u32,
    pub size: usize,
    /// Static.
    pub version: Str,
    pub instance: *const c_void,
    /// Once, on the server's first tick. Returns a [`code`].
    pub register: unsafe extern "C" fn(instance: *const c_void, reg: Reg) -> i32,
    /// Due block entities of one dimension. Sink key = entry index, value = new state.
    pub tick: unsafe extern "C" fn(
        instance: *const c_void,
        tick: u64,
        dimension: Str,
        entries: *const TickEntry,
        count: usize,
        out: Sink,
    ),
    /// Sink key 0 = new state, key 1 = action-bar message.
    pub use_block: unsafe extern "C" fn(instance: *const c_void, call: *const BlockCall, out: Sink),
    /// Sink key 0 = replacement for the initial state.
    pub place_block:
        unsafe extern "C" fn(instance: *const c_void, call: *const BlockCall, out: Sink),
    pub break_block: unsafe extern "C" fn(instance: *const c_void, call: *const BlockCall),
    /// Returns the command's result (0 = nothing happened).
    pub command:
        unsafe extern "C" fn(instance: *const c_void, tag: u64, call: *const CommandCall) -> i32,
    /// Every mod sees every menu click; act only on your own action ids.
    pub menu_click: unsafe extern "C" fn(instance: *const c_void, player: PlayerRef, action: Str),
}

// SAFETY: a ModApi is immutable after creation and its instance is `Send + Sync` (see `Mod`).
unsafe impl Send for ModApi {}
// SAFETY: as above.
unsafe impl Sync for ModApi {}
// SAFETY: a HostApi is immutable and its functions are thread-safe.
unsafe impl Send for HostApi {}
// SAFETY: as above.
unsafe impl Sync for HostApi {}

pub const CONTENT: &str = "moddedmc:content";
pub const BLOCK_WORLD: &str = "moddedmc:block_world";
pub const FLUID_WORLD: &str = "moddedmc:fluid_world";
pub const FLUID_REACTIONS: &str = "moddedmc:fluid_reactions";
pub const BOAT_PHYSICS: &str = "moddedmc:boat_physics";
pub const ITEMS: &str = "moddedmc:items";
pub const ITEM_DEFAULTS: &str = "moddedmc:item_defaults";

pub const MINING_OVERFLOW: &str = "moddedmc:mining_overflow";

/// Native per-item storage for mining drops that exceed player inventory space.
#[repr(C)]
pub struct MiningOverflowV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, Str, u8) -> i32,
}
pub const COMPOSTABILITY: &str = "moddedmc:compostability";
pub const VANILLA_ITEM_OVERRIDES: &str = "moddedmc:vanilla_item_overrides";

pub const ANVIL_RULES: &str = "moddedmc:anvil_rules";
pub const ANVIL_RECIPES: &str = "moddedmc:anvil_recipes";
pub const STACK_INTERACTIONS: &str = "moddedmc:stack_interactions";
pub const NATIVE_BLOCK_RULES: &str = "moddedmc:native_block_rules";

pub type StackInteractionEmitFn =
    unsafe extern "C" fn(ctx: *mut c_void, stack: Str, other: Str, event: u32) -> bool;
pub type StackInteractionFn = unsafe extern "C" fn(
    stack: Str,
    other: Str,
    on_cursor: bool,
    secondary: bool,
    ctx: *mut c_void,
    emit: StackInteractionEmitFn,
);
pub type StackInteractionEventFn = unsafe extern "C" fn(WorldRef, EntityRef, u32);

/// Register ordinary cursor and slot interactions for an item, with post-commit feedback.
#[repr(C)]
pub struct StackInteractionsV1 {
    pub size: usize,
    pub register:
        unsafe extern "C" fn(Reg, Str, StackInteractionFn, StackInteractionEventFn) -> i32,
}

/// Pure archive-backed item proposal for one genuine secondary click on ordinary player storage.
/// Inputs are the server's canonical cursor/slot and the exact archive of the registrar.
/// Return 0 to defer to vanilla, 1 to refuse without change, or 2 after one successful emit.
pub type InventoryArchiveClickFn = unsafe extern "C" fn(
    Str,
    u32,
    Str,
    Str,
    bool,
    bool,
    Str,
    *mut c_void,
    InventoryArchiveEmitFn,
) -> u8;
pub type InventoryArchiveEmitFn = unsafe extern "C" fn(*mut c_void, Str, Str, Str) -> bool;

/// Registers an ordinary player-inventory proposal against an item and archive owned by the same module.
#[repr(C)]
pub struct StackInteractionsV2 {
    pub v1: StackInteractionsV1,
    pub register_archive: unsafe extern "C" fn(Reg, Str, u64, InventoryArchiveClickFn) -> i32,
}

/// Binds two declared fresh singleton items on an ordered ordinary cursor/slot press.
#[repr(C)]
pub struct StackInteractionsV3 {
    pub v2: StackInteractionsV2,
    pub register_fresh_pair:
        unsafe extern "C" fn(Reg, Str, Str, u64, InventoryArchiveClickFn) -> i32,
}

/// An archive owner may bind a fresh peer only inside that peer registrar's exact grant.
#[repr(C)]
pub struct StackInteractionsV4 {
    pub v3: StackInteractionsV3,
    pub allow_archive_binding: unsafe extern "C" fn(Reg, Str, Str, u32, u32) -> i32,
    pub register_archive_binding:
        unsafe extern "C" fn(Reg, Str, Str, u64, InventoryArchiveClickFn) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(StackInteractionsV4, v3) == 0);
    assert!(
        std::mem::offset_of!(StackInteractionsV4, allow_archive_binding)
            == size_of::<StackInteractionsV3>()
    );
    assert!(
        std::mem::offset_of!(StackInteractionsV4, register_archive_binding)
            == size_of::<StackInteractionsV3>() + size_of::<usize>()
    );
};

/// Observation of a committed ordinary inventory archive gesture, after its locks are gone.
pub type InventoryArchiveCommittedFn = unsafe extern "C" fn(WorldRef, EntityRef, u64, Str, Str);

/// Adds post-commit observation for owned ordinary-inventory archive gestures.
#[repr(C)]
pub struct StackInteractionsV5 {
    pub v4: StackInteractionsV4,
    pub on_archive_committed: unsafe extern "C" fn(Reg, u64, InventoryArchiveCommittedFn) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(StackInteractionsV5, v4) == 0);
    assert!(
        std::mem::offset_of!(StackInteractionsV5, on_archive_committed)
            == size_of::<StackInteractionsV4>()
    );
};

/// Like an archive press, also carrying one computed singleton of the owned item.
pub type InventoryArchiveSplitClickFn = unsafe extern "C" fn(
    Str,
    u32,
    Str,
    Str,
    bool,
    bool,
    Str,
    *mut c_void,
    InventoryArchiveSplitEmitFn,
) -> u8;
pub type InventoryArchiveSplitEmitFn =
    unsafe extern "C" fn(*mut c_void, Str, Str, Str, Str) -> bool;

/// Publishes one paid singleton from an owned ordinary-inventory stack split.
#[repr(C)]
pub struct StackInteractionsV6 {
    pub v5: StackInteractionsV5,
    pub register_archive_split:
        unsafe extern "C" fn(Reg, Str, Str, u64, InventoryArchiveSplitClickFn) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(StackInteractionsV6, v5) == 0);
    assert!(
        std::mem::offset_of!(StackInteractionsV6, register_archive_split)
            == size_of::<StackInteractionsV5>()
    );
};

/// Read-only proposal for a live player inventory trial with its actor's world.
pub type WorldStackInteractionFn =
    unsafe extern "C" fn(WorldRef, Str, Str, bool, bool, *mut c_void, StackInteractionEmitFn);

/// Like the owned archive proposal, with the real clicking player's world.
pub type WorldInventoryArchiveClickFn = unsafe extern "C" fn(
    WorldRef,
    Str,
    u32,
    Str,
    Str,
    bool,
    bool,
    Str,
    *mut c_void,
    InventoryArchiveEmitFn,
) -> u8;

/// Exact inline and archived stack proposals with the clicking player's borrowed world.
#[repr(C)]
pub struct StackInteractionsV7 {
    pub v6: StackInteractionsV6,
    pub register_world:
        unsafe extern "C" fn(Reg, Str, WorldStackInteractionFn, StackInteractionEventFn) -> i32,
    pub register_world_archive:
        unsafe extern "C" fn(Reg, Str, u64, WorldInventoryArchiveClickFn) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(StackInteractionsV7, v6) == 0);
    assert!(
        std::mem::offset_of!(StackInteractionsV7, register_world)
            == size_of::<StackInteractionsV6>()
    );
    assert!(
        std::mem::offset_of!(StackInteractionsV7, register_world_archive)
            == size_of::<StackInteractionsV6>() + size_of::<usize>()
    );
};

/// A split-capable fresh peer binding for a granted item and owned archive.
#[repr(C)]
pub struct StackInteractionsV8 {
    pub v7: StackInteractionsV7,
    /// The proposal emits the two transformed singleton images in cursor/slot
    /// order and the archive. The host derives original stack remainders and
    /// any paid deliveries; the callback cannot supply extra items.
    pub register_archive_split_binding:
        unsafe extern "C" fn(Reg, Str, Str, u64, InventoryArchiveClickFn) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(StackInteractionsV8, v7) == 0);
    assert!(
        std::mem::offset_of!(StackInteractionsV8, register_archive_split_binding)
            == size_of::<StackInteractionsV7>()
    );
};

/// A verified archive gesture observed after its native source guards are gone.
#[repr(C)]
pub struct InventoryArchiveFeedback {
    pub world: WorldRef,
    pub player: EntityRef,
    pub key: u64,
    pub actor_id: Str,
    pub physical_slot: u32,
    pub cursor_before: Str,
    pub slot_before: Str,
    pub registered_on_cursor: bool,
    pub paid: bool,
    pub archive_present: bool,
    /// The exact image lent to the original proposal; never a new write authority.
    pub archive_before: Str,
}

pub type InventoryArchiveFeedbackFn = unsafe extern "C" fn(*const InventoryArchiveFeedback);

/// A reason-bearing refusal, distinct from invalid result/stale/panic no-ops.
pub const INVENTORY_ARCHIVE_REFUSAL: u8 = 3;

/// Opt-in presentation of actual archive gestures and separately granted peer domains.
#[repr(C)]
pub struct StackInteractionsV9 {
    pub v8: StackInteractionsV8,
    pub allow_additional_archive_binding: unsafe extern "C" fn(Reg, Str, Str, u32, u32) -> i32,
    pub on_archive_feedback: unsafe extern "C" fn(Reg, u64, Str, InventoryArchiveFeedbackFn) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(StackInteractionsV9, v8) == 0);
    assert!(
        std::mem::offset_of!(StackInteractionsV9, allow_additional_archive_binding)
            == size_of::<StackInteractionsV8>()
    );
    assert!(
        std::mem::offset_of!(StackInteractionsV9, on_archive_feedback)
            == size_of::<StackInteractionsV8>() + size_of::<usize>()
    );
};

#[test]
fn stack_interactions_v1_layout() {
    assert_eq!(std::mem::offset_of!(StackInteractionsV1, size), 0);
    assert_eq!(std::mem::offset_of!(StackInteractionsV1, register), 8);
    assert_eq!(std::mem::size_of::<StackInteractionsV1>(), 16);
}

/// Startup rules for native block environmental checks and sponge absorption.
#[repr(C)]
pub struct NativeBlockRulesV1 {
    pub size: usize,
    pub support: unsafe extern "C" fn(Reg, u8, Str, bool) -> i32,
    pub sponge_limits: unsafe extern "C" fn(Reg, u8, u16) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeBlockRulesV1, size) == 0);
    assert!(std::mem::offset_of!(NativeBlockRulesV1, support) == 8);
    assert!(std::mem::offset_of!(NativeBlockRulesV1, sponge_limits) == 16);
    assert!(std::mem::size_of::<NativeBlockRulesV1>() == 24);
};

/// Pre-world registration of anvil material replacements and block wear exemptions.
#[repr(C)]
pub struct AnvilRulesV1 {
    pub size: usize,
    pub repair_material: unsafe extern "C" fn(Reg, item: Str, material: Str) -> i32,
    pub prevent_wear: unsafe extern "C" fn(Reg, right_item_tag: Str) -> i32,
}

pub type AnvilPreviewFn = unsafe extern "C" fn(
    base: Str,
    addition: Str,
    rename: bool,
    name: Str,
    ctx: *mut c_void,
    emit: AnvilCommitFn,
);

pub type AnvilTakenFn =
    unsafe extern "C" fn(player: EntityRef, base: Str, addition: Str, output: Str);

/// Register a pure two-input anvil preview and a callback for completed takes.
#[repr(C)]
pub struct AnvilRecipesV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, AnvilPreviewFn, AnvilTakenFn) -> i32,
}

#[test]
fn anvil_recipes_v1_layout() {
    assert_eq!(std::mem::offset_of!(AnvilRecipesV1, size), 0);
    assert_eq!(std::mem::offset_of!(AnvilRecipesV1, register), 8);
    assert_eq!(std::mem::size_of::<AnvilRecipesV1>(), 16);
}

const _: () = {
    assert!(std::mem::offset_of!(AnvilRulesV1, size) == 0);
    assert!(std::mem::offset_of!(AnvilRulesV1, repair_material) == 8);
    assert!(std::mem::offset_of!(AnvilRulesV1, prevent_wear) == 16);
    assert!(std::mem::size_of::<AnvilRulesV1>() == 24);
};
pub const WANDERING_TRADES: &str = "moddedmc:wandering_trades";

#[repr(C)]
pub struct CompostabilityV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, Str, f32) -> i32,
}

#[repr(C)]
pub struct VanillaItemOverridesV1 {
    pub size: usize,
    pub compost: unsafe extern "C" fn(Reg, Str, f32) -> i32,
    pub fuel: unsafe extern "C" fn(Reg, Str, u16) -> i32,
    /// Empty remainder explicitly suppresses the native remainder.
    pub remainder: unsafe extern "C" fn(Reg, Str, Str) -> i32,
}

#[repr(C)]
/// Append-only vanilla item override table with saved default-component staging.
pub struct VanillaItemOverridesV1Components {
    pub base: VanillaItemOverridesV1,
    /// A saved one-count stack supplies the component changes for this item.
    pub components: unsafe extern "C" fn(Reg, Str, Str) -> i32,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(std::mem::offset_of!(VanillaItemOverridesV1, size) == 0);
    assert!(std::mem::offset_of!(VanillaItemOverridesV1, compost) == 8);
    assert!(std::mem::offset_of!(VanillaItemOverridesV1, fuel) == 16);
    assert!(std::mem::offset_of!(VanillaItemOverridesV1, remainder) == 24);
    assert!(std::mem::size_of::<VanillaItemOverridesV1>() == 32);
    assert!(std::mem::offset_of!(VanillaItemOverridesV1Components, components) == 32);
    assert!(std::mem::size_of::<VanillaItemOverridesV1Components>() == 40);
};

#[repr(C)]
pub struct WanderingTradeDefinition {
    pub cost: Str,
    pub result: Str,
    pub cost_count: u8,
    pub result_count: u8,
    /// 0: common (generic), 1: uncommon (rare).
    pub pool: u8,
    pub max_uses: i32,
    pub xp: i32,
    pub price_multiplier: f32,
}

#[repr(C)]
pub struct WanderingTradesV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, *const WanderingTradeDefinition) -> i32,
}

pub const VILLAGER_TRADES: &str = "moddedmc:villager_trades";

#[repr(C)]
pub struct VillagerTradeDefinition {
    pub profession: Str,
    pub cost: Str,
    pub result: Str,
    /// Native career level, from 1 (novice) to 5 (master).
    pub level: u8,
    pub cost_count: u8,
    pub result_count: u8,
    pub max_uses: i32,
    pub xp: i32,
    pub price_multiplier: f32,
}

#[repr(C)]
pub struct VillagerTradesV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, *const VillagerTradeDefinition) -> i32,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(std::mem::offset_of!(VillagerTradesV1, size) == 0);
    assert!(std::mem::offset_of!(VillagerTradesV1, register) == 8);
    assert!(std::mem::size_of::<VillagerTradesV1>() == 16);
};

pub const WEATHERING_COPPER: &str = "moddedmc:weathering_copper";

#[repr(C)]
pub struct WeatheringCopperV1 {
    pub size: usize,
    /// Eight staged block IDs, first unwaxed and then waxed, each from unaffected to oxidized.
    pub register: unsafe extern "C" fn(Reg, *const [Str; 8]) -> i32,
}

#[repr(C)]
pub struct ItemDefaultsV1 {
    pub size: usize,
    /// The named-root ItemStack NBT describes a one-count stack of the vanilla carrier.
    /// Its explicit persistent components become the custom item's default overrides.
    pub add_item: unsafe extern "C" fn(Reg, *const ContentItemDefinition, Str) -> i32,
}
#[repr(C)]
pub struct ItemDefaultsV1Block {
    pub base: ItemDefaultsV1,
    /// Set default components on an already-staged, owned block item.
    /// Named-root one-count paper stack NBT, with explicit overrides only.
    pub set_block: unsafe extern "C" fn(Reg, Str, Str) -> i32,
}
/// Item defaults v1 extended with explicit component removals.
#[repr(C)]
pub struct ItemDefaultsV1Removals {
    pub base: ItemDefaultsV1Block,
    /// Like add_item, but explicit component removals are also supported.
    pub add_item_with_removals: unsafe extern "C" fn(Reg, *const ContentItemDefinition, Str) -> i32,
}

/// Append-only registration policy. Earlier prefixes retain their layouts.
#[repr(C)]
pub struct ItemDefaultsV1FixedPotion {
    pub base: ItemDefaultsV1Removals,
    /// Require registered potion contents and count a use only at this item's native in-hand finish.
    pub fixed_potion: unsafe extern "C" fn(Reg, Str) -> i32,
}
const _: () = {
    assert!(std::mem::offset_of!(ItemDefaultsV1FixedPotion, base) == 0);
    assert!(
        std::mem::offset_of!(ItemDefaultsV1FixedPotion, fixed_potion)
            == std::mem::size_of::<ItemDefaultsV1Removals>()
    );
};

pub const PLAYER_FOOD: &str = "moddedmc:player_food";
#[repr(C)]
pub struct PlayerFoodV1 {
    pub size: usize,
    /// Native food acceptance, hunger and saturation, plus an optional custom stat.
    /// saturation_modifier is multiplied by twice nutrition. Empty stat means none.
    pub eat: unsafe extern "C" fn(EntityRef, u8, f32, bool, Str) -> bool,
}

#[repr(C)]
pub struct PlayerFoodV2 {
    pub base: PlayerFoodV1,
    /// Complete a detached one-count consumable on a living entity.
    /// Return its canonical remainder at sink key zero (empty means none).
    pub finish_consumable: unsafe extern "C" fn(EntityRef, Str, Sink) -> bool,
}

/// A pure planner puts one replacement archive at key 0. Return 1 when
/// it includes the native remainder, 2 to give or drop it, or 0 to reject.
pub type FoodArchivePlanFn = unsafe extern "C" fn(*mut c_void, Str, Sink) -> i32;

/// Native food use with an archive participant in the same checkpoint.
#[repr(C)]
pub struct PlayerFoodV3 {
    pub base: PlayerFoodV2,
    /// Checkpoint a detached food and archive together. Returns 1 on commit,
    /// 0 on native rejection, -1 for unsupported effects, -2 on a failed save.
    pub finish_archive: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        Str,
        u64,
        Str,
        *mut c_void,
        FoodArchivePlanFn,
    ) -> i32,
}

/// Player food and potion operations with a journaled archive participant.
#[repr(C)]
pub struct PlayerFoodV4 {
    pub base: PlayerFoodV3,
    /// Complete a side-effect-free vanilla potion projection with an exact archive edit.
    pub finish_potion_archive:
        unsafe extern "C" fn(WorldRef, EntityRef, Str, bool, *const OutputArchiveEdit) -> bool,
}

/// Detached consumables with exact duration, remainder and archive settlement.
#[repr(C)]
pub struct PlayerFoodV5 {
    pub base: PlayerFoodV4,
    /// Return the native use duration and exact noncreative remainder of one supported item.
    pub describe_consumable: unsafe extern "C" fn(Str, *mut u32, Sink) -> bool,
    pub finish_consumable_archive:
        unsafe extern "C" fn(WorldRef, EntityRef, Str, bool, *const OutputArchiveEdit) -> bool,
}

pub const PLACED_CONSUMABLE: &str = "moddedmc:placed_consumable";

/// Settle detached player consumption with the exact placed source record.
#[repr(C)]
pub struct PlacedConsumableV1 {
    pub size: usize,
    /// Consume one item and journal the supplied exact content entity edit.
    pub finish: unsafe extern "C" fn(WorldRef, EntityRef, Str, *const ContentEntityEdit) -> bool,
}

/// Pin every cell of a placed source and optionally return a food container to the player.
#[repr(C)]
pub struct PlacedConsumableV2 {
    pub base: PlacedConsumableV1,
    pub finish_cells: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        Str,
        *const ContentEntityEdit,
        usize,
        bool,
    ) -> bool,
}

/// Consume from an existing owned archive while exact placed sources remain loaded.
#[repr(C)]
pub struct PlacedConsumableV3 {
    pub base: PlacedConsumableV2,
    /// Commit the archive debit and native consumption together; cells are read-only guards.
    pub finish_archive_cells: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        Str,
        *const ContentEntityEdit,
        usize,
        *const OutputArchiveEdit,
        bool,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(PlacedConsumableV1, size) == 0);
    assert!(std::mem::offset_of!(PlacedConsumableV1, finish) == size_of::<usize>());
    assert!(size_of::<PlacedConsumableV1>() == 2 * size_of::<usize>());
    assert!(std::mem::offset_of!(PlacedConsumableV2, base) == 0);
    assert!(
        std::mem::offset_of!(PlacedConsumableV2, finish_cells) == size_of::<PlacedConsumableV1>()
    );
    assert!(size_of::<PlacedConsumableV2>() == 3 * size_of::<usize>());
    assert!(std::mem::offset_of!(PlacedConsumableV3, base) == 0);
    assert!(
        std::mem::offset_of!(PlacedConsumableV3, finish_archive_cells)
            == size_of::<PlacedConsumableV2>()
    );
    assert!(size_of::<PlacedConsumableV3>() == 4 * size_of::<usize>());
};

pub const STUCK_MOVEMENT: &str = "moddedmc:stuck_movement";
#[repr(C)]
pub struct StuckMovementV1 {
    pub size: usize,
    /// Native stuck-in-block movement, using a valid runtime state and finite vector.
    pub apply: unsafe extern "C" fn(EntityRef, u32, Vec3) -> bool,
}

pub const UNLOADED_STATE: u32 = u32::MAX;
pub const MAX_WORLD_BATCH: usize = 4096;

pub const UPDATE_NEIGHBORS: u8 = 1;
pub const UPDATE_CLIENTS: u8 = 2;
pub const UPDATE_ALL: u8 = UPDATE_NEIGHBORS | UPDATE_CLIENTS;
/// Vanilla `UPDATE_MOVE_BY_PISTON | UPDATE_SUPPRESS_DROPS`, and the replaced block entity is
/// removed without its side effects, so a captured container doesn't scatter. Hosts before it
/// reject the whole batch.
pub const UPDATE_MOVED: u8 = 4;
/// Skip neighbour shape updates. Requires the fluid world tick-control extension.
pub const UPDATE_KNOWN_SHAPE: u8 = 8;
/// Resolve the new state's neighbor shapes just before placing it in the batch.
pub const UPDATE_FROM_NEIGHBOR_SHAPES: u8 = 16;

#[repr(C)]
pub struct StateDefinition {
    /// Comma-separated name=value pairs, in any order.
    pub properties: Str,
    /// Vanilla state selector used for physics and sound.
    pub physical: Str,
    /// Static block model and optional rotating display model.
    pub model: Str,
    pub rotating_model: Str,
    /// Static model rotation in degrees about Y, then X.
    pub x: i16,
    pub y: i16,
    /// Initial orientation for the rotating model, as an XYZW unit quaternion.
    pub orientation: [f32; 4],
    /// Optional replacement for physics and outline boxes, in sixteenths of a block.
    pub shape: *const ShapeBox,
    pub shape_count: usize,
}

/// A collision box in blocks, relative to the block's minimum corner.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CollisionBox {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

pub const BLOCK_SELECTION_SHAPE: &str = "moddedmc:block_selection_shape";

pub type ReadBlockShape = unsafe extern "C" fn(WorldRef, Pos, *mut CollisionBox, usize) -> i32;

/// Loaded, block-local outline boxes for player selection without fluids.
#[repr(C)]
pub struct BlockSelectionShapeV1 {
    pub size: usize,
    /// Block-local selection boxes with position offsets, excluding fluids.
    /// Writes up to capacity and returns the full count, or -1 when unavailable.
    pub read: ReadBlockShape,
}

const _: () = {
    assert!(std::mem::offset_of!(BlockSelectionShapeV1, size) == 0);
    assert!(std::mem::offset_of!(BlockSelectionShapeV1, read) == size_of::<usize>());
    assert!(size_of::<BlockSelectionShapeV1>() == 2 * size_of::<usize>());
};

pub const LOADED_VOLUME: &str = "moddedmc:loaded_volume";

/// Water in a world-space box, together with native block collision.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LoadedVolumeResult {
    pub blocked: bool,
    /// Intersecting water volume in cubic blocks (waterlogged cells included).
    pub water_volume: f64,
    /// Highest intersecting water surface, meaningful only if water_volume > 0.
    pub water_surface: f64,
}

#[repr(C)]
pub struct LoadedVolumeV1 {
    pub size: usize,
    /// Absolute world-space bounds, unlike a block-relative CollisionBox.
    /// False for unavailable terrain, invalid bounds or unknown excluded blocks.
    pub inspect: unsafe extern "C" fn(
        WorldRef,
        CollisionBox,
        ignored_blocks: *const Str,
        ignored_count: usize,
        out: *mut LoadedVolumeResult,
    ) -> bool,
}

/// Version 2 retains the axis-aligned query and adds a yaw-rotated cuboid.
#[repr(C)]
pub struct LoadedVolumeV2 {
    pub size: usize,
    pub inspect: unsafe extern "C" fn(
        WorldRef,
        CollisionBox,
        ignored_blocks: *const Str,
        ignored_count: usize,
        out: *mut LoadedVolumeResult,
    ) -> bool,
    /// Rotate around the box's vertical center axis, in degrees.
    pub inspect_rotated: unsafe extern "C" fn(
        WorldRef,
        CollisionBox,
        yaw_degrees: f64,
        ignored_blocks: *const Str,
        ignored_count: usize,
        out: *mut LoadedVolumeResult,
    ) -> bool,
}

/// Version 3 adds native movement shapes for an entity's collision context.
#[repr(C)]
pub struct LoadedVolumeV3 {
    pub size: usize,
    pub inspect: unsafe extern "C" fn(
        WorldRef,
        CollisionBox,
        ignored_blocks: *const Str,
        ignored_count: usize,
        out: *mut LoadedVolumeResult,
    ) -> bool,
    /// Rotate around the box's vertical center axis, in degrees.
    pub inspect_rotated: unsafe extern "C" fn(
        WorldRef,
        CollisionBox,
        yaw_degrees: f64,
        ignored_blocks: *const Str,
        ignored_count: usize,
        out: *mut LoadedVolumeResult,
    ) -> bool,
    /// Return absolute block shape boxes intersecting bounds. Count may exceed
    /// capacity. usize::MAX means invalid input or unavailable terrain.
    pub block_collisions: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        CollisionBox,
        ignored_blocks: *const Str,
        ignored_count: usize,
        out: *mut CollisionBox,
        capacity: usize,
    ) -> usize,
}

pub const VOLUME_CONTACTS: &str = "moddedmc:volume_contacts";

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VolumeCell {
    pub pos: Pos,
    pub state: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RotatedBox {
    pub bounds: CollisionBox,
    pub yaw_degrees: f64,
}

#[repr(C)]
pub struct VolumeContactsV1 {
    pub size: usize,
    /// Matching block cells, including blocks without collision shapes.
    /// Returns the total count, or usize::MAX for unavailable/invalid input.
    pub blocks: unsafe extern "C" fn(
        WorldRef,
        RotatedBox,
        blocks: *const Str,
        block_count: usize,
        out: *mut VolumeCell,
        capacity: usize,
    ) -> usize,
    /// Loaded live non-spectator entities intersecting the cuboid's native
    /// physical boxes, except the given ID. Same count/failure convention.
    pub entities: unsafe extern "C" fn(
        WorldRef,
        RotatedBox,
        except: i32,
        out: *mut i32,
        capacity: usize,
    ) -> usize,
}

pub const LOADED_CELL_REPLACE: &str = "moddedmc:loaded_cell_replace";

#[repr(C)]
pub struct LoadedCellReplaceV1 {
    pub size: usize,
    /// Atomically replace a loaded cell only if the observed state still matches.
    /// Runs normal block replacement and neighbor notifications, without mining loot.
    pub replace: unsafe extern "C" fn(WorldRef, VolumeCell, next_state: u32) -> bool,
}

pub const ACTOR_LEASHES: &str = "moddedmc:actor_leashes";
pub const LEASH_NONE: i32 = 0;
pub const LEASH_EXPIRED: i32 = -1;
pub const LEASH_INVALID: i32 = -2;

/// Authorize clearing a saved rope record from its NBT and the live holder.
/// Both the holder UUID and the optional knot position are borrowed.
pub type ActorLeashShearFn =
    unsafe extern "C" fn(saved: Str, holder_uuid: *const [u8; 16], knot: *const Pos) -> bool;

#[repr(C)]
pub struct ActorLeashesV1 {
    pub size: usize,
    /// Positive holder entity ID, or one of LEASH_*.
    pub holder: unsafe extern "C" fn(EntityRef) -> i32,
    /// Attach when unbound or transfer from the exact observed holder.
    pub attach: unsafe extern "C" fn(EntityRef, expected: i32, holder: i32) -> bool,
    /// Attach to an existing or new knot on a loaded fence.
    pub attach_fence: unsafe extern "C" fn(EntityRef, expected: i32, Pos) -> bool,
    /// Detach only the observed holder (including LEASH_EXPIRED).
    pub detach: unsafe extern "C" fn(EntityRef, expected: i32, drop_lead: bool) -> bool,
    /// Return the live knot ID (or LEASH_NONE) and send nearby actor IDs as sink keys.
    /// Actors must be held by the clicking player or this exact knot. LEASH_INVALID on rejection.
    pub fence_actors: unsafe extern "C" fn(player: EntityRef, Pos, reach: f64, Sink) -> i32,
    /// Transfer native mobs held by the player within seven blocks of a fence block's bounds.
    /// A positive knot ID requires that exact knot. LEASH_NONE permits creating one.
    /// True claims the click once eligible mobs are found, including a rejected transfer.
    pub bind_fence_mobs: unsafe extern "C" fn(player: EntityRef, Pos, knot: i32) -> bool,
    /// Attach at this active fence and return its knot ID, or LEASH_INVALID.
    /// A positive knot ID requires that exact knot. LEASH_NONE permits reuse or creation.
    /// Optional entity data uses the same key and NBT as EntitiesV1::set_data.
    /// Both strings empty omit the update.
    pub attach_fence_exact:
        unsafe extern "C" fn(EntityRef, expected: i32, Pos, knot: i32, key: Str, data: Str) -> i32,
    /// Register an actor-owned record to clear when native shears cut the live leash.
    /// The validator runs under native guards and must not reenter the host or block.
    pub on_shear: unsafe extern "C" fn(Reg, key: Str, ActorLeashShearFn) -> i32,
}

pub const REMOTE_VIEW: &str = "moddedmc:remote_view";

/// Companion camera attachment and input for a same-world player and subject.
#[repr(C)]
pub struct RemoteViewV1 {
    pub size: usize,
    pub begin: unsafe extern "C" fn(EntityRef, EntityRef) -> bool,
    /// -1 for a closed lease, 0 while waiting on the client, 1 with valid input.
    pub input: unsafe extern "C" fn(EntityRef, EntityRef, *mut RemoteViewInput) -> i32,
    pub end: unsafe extern "C" fn(EntityRef, EntityRef) -> bool,
}

/// The latest look angles and aimed entity from an active camera attachment.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RemoteViewInput {
    pub yaw: f32,
    pub pitch: f32,
    pub aimed_entity: i32,
}

pub const BORROWED_CAMERA: &str = "moddedmc:borrowed_camera";

/// An exclusive Java camera lease separate from a player's moving spectator camera.
/// No companion handshake or client-authored camera target is required.
#[repr(C)]
pub struct BorrowedCameraV1 {
    pub size: usize,
    /// Attach an idle Java view to a live same-world subject, leaving the player body in Survival.
    pub begin: unsafe extern "C" fn(EntityRef, EntityRef) -> bool,
    /// Renew the exact lease and read held stock WASD/jump input; -1 means the lease ended.
    pub movement_keys: unsafe extern "C" fn(EntityRef, EntityRef) -> i32,
    /// Return the view to the original player only for this exact lease.
    pub end: unsafe extern "C" fn(EntityRef, EntityRef) -> bool,
}

pub const ACTOR_CONTROLS: &str = "moddedmc:actor_controls";

#[repr(C)]
pub struct ActorControlsV1 {
    pub size: usize,
    /// Submit PLAYER_INPUT_* bits for a living, non-player direct rider.
    /// Valid through the next world tick.
    pub submit: unsafe extern "C" fn(actor: EntityRef, rider: EntityRef, keys: i32) -> bool,
    /// Read current keys of a direct rider. -1 means invalid or no fresh input.
    pub input: unsafe extern "C" fn(actor: EntityRef, rider: EntityRef) -> i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ShapeBox {
    pub min: [i16; 3],
    pub max: [i16; 3],
}

/// Borrowed entity context for a native movement collision query.
#[repr(C)]
pub struct CollisionContext {
    pub world: WorldRef,
    pub entity: EntityRef,
    pub position: Pos,
    pub state: u32,
    pub feet_y: f64,
    pub sneaking: bool,
    pub is_player: bool,
}

/// Write block-local boxes into the provided buffer (at most capacity).
/// Return usize::MAX to use the static collision shape, or zero for no collision.
pub type ContentCollisionShape = unsafe extern "C" fn(
    context: *const CollisionContext,
    out: *mut CollisionBox,
    capacity: usize,
) -> usize;

#[repr(C)]
pub struct ContentBlockDefinition {
    pub id: Str,
    pub display_name: Str,
    /// Empty for a block with no persistent block entity.
    pub entity: Str,
    pub item_model: Str,
    pub states: *const StateDefinition,
    pub count: usize,
    pub on_place: Option<ContentPlacement>,
}

pub type WorldRef = *const c_void;

pub const NATIVE_MOB_LIFECYCLE: &str = "moddedmc:native_mob_lifecycle";

/// The native variant component and its exact released identifier.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeMobAppearance {
    pub component: Str,
    pub variant: Str,
}

/// Position, facing and explicit initial growth for one native hatch.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeMobHatch {
    pub position: Vec3,
    pub yaw: f32,
    pub age: i32,
    pub appearance: NativeMobAppearance,
}

pub type NativeMobTickFn = unsafe extern "C" fn(WorldRef, EntityRef);

/// Loaded vanilla mob observation and pre-publication initialization.
#[repr(C)]
pub struct NativeMobLifecycleV1 {
    pub size: usize,
    pub on_tick: unsafe extern "C" fn(Reg, Str, NativeMobTickFn) -> i32,
    pub hatch: unsafe extern "C" fn(WorldRef, Str, *const NativeMobHatch) -> i32,
    pub variant: unsafe extern "C" fn(EntityRef, Str, Sink) -> bool,
    pub opposite_hand: unsafe extern "C" fn(WorldRef, EntityRef, EntityRef, StackRef, Sink) -> bool,
    pub consume_opposite_hand:
        unsafe extern "C" fn(WorldRef, EntityRef, EntityRef, StackRef, Str) -> bool,
}

#[repr(C)]
pub struct Placement {
    pub world: WorldRef,
    pub state: u32,
    pub position: Pos,
    /// Vanilla directions in order down, up, north, south, west, east.
    pub face: u8,
    pub sneak: bool,
    pub yaw: f32,
    pub pitch: f32,
}

pub type ContentPlacement = unsafe extern "C" fn(placement: *const Placement) -> u32;

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlockUpdate {
    pub position: Pos,
    pub state: u32,
    pub flags: u8,
}

pub const STATE_CHANGED: u8 = 0;
pub const NEIGHBOR_CHANGED: u8 = 1;
pub const LOADED: u8 = 2;
pub const UNLOADED: u8 = 3;
/// Replaced by an `UPDATE_MOVED` write, so a mod can detach the block without breaking it.
pub const MOVED_STATE_CHANGED: u8 = 4;
/// A committed external NBT edit of an owned live content block entity.
/// Only callbacks registered through `on_tick_with_external_nbt` receive it.
pub const EXTERNAL_NBT_CHANGED: u8 = 5;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ContentEvent {
    pub position: Pos,
    pub previous: u32,
    pub state: u32,
    pub reason: u8,
}

pub type ContentTick =
    unsafe extern "C" fn(world: WorldRef, tick: u64, events: *const ContentEvent, count: usize);

/// Serial post-simulation callback for a live, active content block entity.
pub type ContentActiveEntityTickEnd =
    unsafe extern "C" fn(world: WorldRef, game_time: i64, pos: Pos, state: u32, incarnation: u64);

pub type ContentRandomTick = unsafe extern "C" fn(world: WorldRef, pos: Pos, state: u32);

/// Synchronous read-only analog query. Return a strength from 0 to 15.
pub type ContentComparatorOutput =
    unsafe extern "C" fn(world: WorldRef, pos: Pos, state: u32) -> u8;

pub type ContentReplaced = unsafe extern "C" fn(world: WorldRef, event: *const ContentEvent);

/// Send consecutive keys starting at zero. False keeps the original stack.
pub type ContentBlockLootFn = unsafe extern "C" fn(
    world: WorldRef,
    pos: Pos,
    state: u32,
    block_entity: Str,
    stack: Str,
    out: Sink,
) -> bool;

/// Transform one fully rolled native block loot stack. Return 0 to keep it,
/// 1 to replace it through the sink, or 2 to discard it.
pub type NativeBlockLoot = unsafe extern "C" fn(
    world: WorldRef,
    pos: Pos,
    state: u32,
    block_entity: Str,
    stack: Str,
    out: Sink,
) -> u8;
/// Borrowed synchronous neighbor-shape query; direction points from the block to its neighbor.
#[repr(C)]
pub struct NeighborShape {
    pub world: WorldRef,
    pub position: Pos,
    pub state: u32,
    pub neighbor_position: Pos,
    pub neighbor_state: u32,
    pub direction: u8,
}

/// Return the new state, or the original state to keep it.
pub type ContentNeighborShape = unsafe extern "C" fn(query: *const NeighborShape) -> u32;

/// Inspect the candidate state and its surroundings without mutating the world.
pub type ContentCanSurvive = unsafe extern "C" fn(world: WorldRef, pos: Pos, state: u32) -> bool;

/// Read-only pick-block query: 0 uses the default, 1 emits a saved stack,
/// 2 suppresses the pick entirely.
pub type ContentCloneItem = unsafe extern "C" fn(
    world: WorldRef,
    pos: Pos,
    state: u32,
    include_data: bool,
    out: Sink,
) -> u8;

#[repr(C)]
pub struct ContentMaterialDefinition {
    pub template: Str,
    pub map_color: Str,
    pub hardness: f32,
    pub override_hardness: bool,
}

/// Maximum octave count accepted by `set_model_position_noise_tint`.
pub const MODEL_TINT_NOISE_MAX_OCTAVES: usize = 16;

/// Declarative position-noise-to-HSB model tint evaluated by the companion.
/// `item_fallback`: 0 uses `item_rgb`; 1 samples the targeted block, then the
/// local player's block position, and finally `item_rgb` when no position exists.
#[repr(C)]
pub struct ContentModelPositionNoiseTint {
    pub seed: i64,
    pub octave_count: u8,
    pub octaves: [i8; MODEL_TINT_NOISE_MAX_OCTAVES],
    pub position_scale: f32,
    pub domain_warp: f32,
    pub vertical_phase: f32,
    pub hue_scale: f32,
    pub hue_offset: f32,
    pub saturation: f32,
    pub brightness: f32,
    pub item_fallback: u8,
    pub item_rgb: u32,
}

#[repr(C)]
pub struct ContentV1 {
    pub size: usize,
    pub add_block: unsafe extern "C" fn(reg: Reg, def: *const ContentBlockDefinition) -> i32,
    /// Exact name[single=value,...] selector. Missing definitions return UNLOADED_STATE.
    pub state: unsafe extern "C" fn(selector: Str) -> u32,
    pub on_tick: unsafe extern "C" fn(reg: Reg, callback: ContentTick) -> i32,
    /// Appended. Called after the state write, before the old block entity is removed.
    pub on_replaced: unsafe extern "C" fn(reg: Reg, callback: ContentReplaced) -> i32,
    /// Sets the comparator output of a state already staged by this mod.
    pub set_comparator_output: unsafe extern "C" fn(reg: Reg, selector: Str, strength: u8) -> i32,
    pub on_random_tick:
        unsafe extern "C" fn(reg: Reg, block: Str, callback: ContentRandomTick) -> i32,
    pub set_block_material: unsafe extern "C" fn(
        reg: Reg,
        block: Str,
        material: *const ContentMaterialDefinition,
    ) -> i32,
    /// Trigger breeding criteria with two adult types and an optional juvenile type (empty for eggs).
    pub trigger_bred_animals:
        unsafe extern "C" fn(player: EntityRef, parent: Str, partner: Str, child: Str) -> bool,
    /// Set the 0xRRGGBB beacon color of a staged block or an exact state selector.
    pub set_beacon_color: unsafe extern "C" fn(reg: Reg, selector: Str, rgb: u32) -> i32,
    pub on_native_block_loot: unsafe extern "C" fn(reg: Reg, callback: NativeBlockLoot) -> i32,
    /// Appended. Register one synchronous neighbor-shape callback per mod.
    pub on_neighbor_shape: unsafe extern "C" fn(reg: Reg, callback: ContentNeighborShape) -> i32,
    /// Register one model tint index on a staged block; kind 0=fixed, 1=grass, 2=foliage, 3=water.
    pub set_model_tint: unsafe extern "C" fn(
        reg: Reg,
        block: Str,
        index: u8,
        kind: u8,
        rgb: u32,
        item_rgb: u32,
    ) -> i32,
    /// Glass-like rendering for a staged block: 0=cutout, 1=translucent.
    pub set_glass_render: unsafe extern "C" fn(reg: Reg, block: Str, layer: u8) -> i32,
    /// Register one survival predicate per mod.
    pub on_can_survive: unsafe extern "C" fn(reg: Reg, callback: ContentCanSurvive) -> i32,
    /// Replace both shapes of an exact staged state, in block units, optionally
    /// overriding collision for entity movement.
    pub set_state_shapes: unsafe extern "C" fn(
        reg: Reg,
        selector: Str,
        collision: *const CollisionBox,
        collision_count: usize,
        outline: *const CollisionBox,
        outline_count: usize,
        callback: Option<ContentCollisionShape>,
    ) -> i32,
    /// Suppress the staged block's generated item; empty alias means air.
    pub set_block_itemless: unsafe extern "C" fn(reg: Reg, block: Str, alias: Str) -> i32,
    /// Opt a staged block into use while sneaking with either hand occupied.
    pub allow_sneak_use: unsafe extern "C" fn(reg: Reg, block: Str) -> i32,
    /// Enable live comparator output for every state of a staged block.
    pub on_comparator_output:
        unsafe extern "C" fn(reg: Reg, block: Str, callback: ContentComparatorOutput) -> i32,
    /// Appended. Register a generic position-noise HSB model tint for one index.
    pub set_model_position_noise_tint: unsafe extern "C" fn(
        reg: Reg,
        block: Str,
        index: u8,
        definition: *const ContentModelPositionNoiseTint,
    ) -> i32,
    /// Register the normal content tick with opt-in external NBT invalidation events.
    pub on_tick_with_external_nbt: unsafe extern "C" fn(reg: Reg, callback: ContentTick) -> i32,
    /// Override the clone stack of a block owned by this mod.
    pub on_clone_item: unsafe extern "C" fn(reg: Reg, callback: ContentCloneItem) -> i32,
    /// Suppress the implicit block entity for a staged block.
    pub set_block_entityless: unsafe extern "C" fn(reg: Reg, block: Str) -> i32,
    /// Bind an itemless custom flower pot to the plant held by the player.
    pub set_potted_plant: unsafe extern "C" fn(reg: Reg, block: Str, plant: Str) -> i32,
    /// Override the map color of one staged block state.
    pub set_state_map_color: unsafe extern "C" fn(reg: Reg, state: Str, color: Str) -> i32,
    /// Bind a native axe stripping target to a staged block.
    pub set_axe_stripped: unsafe extern "C" fn(reg: Reg, source: Str, stripped: Str) -> i32,
    /// Connect a staged vanilla-backed sign to its registered wall form.
    pub set_sign_pair: unsafe extern "C" fn(reg: Reg, sign: Str, wall: Str) -> i32,
    /// Replace a rolled stack for a block owned by this mod with zero or more saved stacks.
    pub on_content_block_loot: unsafe extern "C" fn(Reg, ContentBlockLootFn) -> i32,
    /// Opt a staged content block entity into serial ticks after world simulation.
    pub on_active_entity_tick_end:
        unsafe extern "C" fn(reg: Reg, block: Str, callback: ContentActiveEntityTickEnd) -> i32,
    /// Render this block with the multipart blockstate in its resource pack.
    pub set_multipart_model: unsafe extern "C" fn(reg: Reg, block: Str) -> i32,
    /// Evaluate breeding criteria with live participants. A null child represents egg-laying.
    pub trigger_bred_entities: unsafe extern "C" fn(
        player: EntityRef,
        parent: EntityRef,
        partner: EntityRef,
        child: EntityRef,
    ) -> bool,
    /// Enlarge the movement search for one exact state's contextual collision callback.
    pub set_collision_envelope:
        unsafe extern "C" fn(reg: Reg, state: Str, envelope: *const CollisionBox) -> i32,
    /// Set one side's text color on newly placed native signs.
    pub set_sign_text_color:
        unsafe extern "C" fn(reg: Reg, sign: Str, front: bool, dye: Str) -> i32,
    /// Opt a staged block out of chunk-load and tick-event observation tracking.
    pub skip_tick_events: unsafe extern "C" fn(reg: Reg, block: Str) -> i32,
    /// Publish exact-state player collision prediction for the client companion only.
    pub set_client_player_collision:
        unsafe extern "C" fn(reg: Reg, state: Str, boxes: *const CollisionBox, count: usize) -> i32,
}

pub const CONTENT_V1_BASE_SIZE: usize = std::mem::offset_of!(ContentV1, on_replaced);

#[repr(C)]
pub struct ContentItemDefinition {
    pub id: Str,
    pub display_name: Str,
    /// Vanilla item to copy components from (stack size, food, tool). Stock clients see it, drawn
    /// with `model`.
    pub carrier: Str,
    pub model: Str,
}

/// Client-only integer gauge backed by a synchronized custom-data field.
#[repr(C)]
pub struct ItemGaugeDefinition {
    pub data_key: Str,
    pub capacity: i32,
    pub bar_color: u32,
    pub text_color: u32,
    pub unit: Str,
}

/// Presentation-only unsigned little-endian wear in a versioned custom-data byte array.
#[repr(C)]
pub struct ItemWearGaugeDefinition {
    pub data_key: Str,
    pub prefix: Str,
    pub capacity: i32,
    pub offset: u16,
}

/// Presentation-only long energy value and positive configuration capacity.
#[repr(C)]
pub struct ItemEnergyGaugeDefinition {
    pub data_key: Str,
    pub capacity: i64,
    /// Optional caller-owned translation key; empty uses the built-in fallback.
    pub tooltip_key: Str,
}

#[repr(C)]
pub struct ItemsV1 {
    pub size: usize,
    pub add_item: unsafe extern "C" fn(reg: Reg, def: *const ContentItemDefinition) -> i32,
    /// Set the maximum damage on a registered standalone, single-stack item.
    pub item_durability: unsafe extern "C" fn(reg: Reg, item: Str, max_damage: u16) -> i32,
    /// Set the crafting remainder of an already staged standalone item.
    pub crafting_remainder: unsafe extern "C" fn(reg: Reg, item: Str, remainder: Str) -> i32,
    /// Set native ranged behavior for a staged bow or crossbow carrier.
    pub ranged_profile:
        unsafe extern "C" fn(reg: Reg, item: Str, pull_ticks: i32, projectile_speed: f32) -> i32,
    /// Publish a presentation-only gauge for an already staged standalone item.
    pub item_gauge:
        unsafe extern "C" fn(reg: Reg, item: Str, definition: *const ItemGaugeDefinition) -> i32,
    /// Draw vanilla durability width and color without making the item damageable.
    pub item_wear_gauge: unsafe extern "C" fn(
        reg: Reg,
        item: Str,
        definition: *const ItemWearGaugeDefinition,
    ) -> i32,
    /// Omit an owned standalone item from the server's Creative catalog.
    pub hide_from_creative: unsafe extern "C" fn(reg: Reg, item: Str) -> i32,
    /// Read-only long energy presentation, distinct from legacy compact and wear gauges.
    pub item_energy_gauge: unsafe extern "C" fn(
        reg: Reg,
        item: Str,
        definition: *const ItemEnergyGaugeDefinition,
    ) -> i32,
}

pub const ITEMS_V1_BASE_SIZE: usize = std::mem::offset_of!(ItemsV1, item_durability);

#[repr(C)]
pub struct BlockWorldV1 {
    pub size: usize,
    pub read:
        unsafe extern "C" fn(world: WorldRef, pos: *const Pos, out: *mut u32, count: usize) -> bool,
    /// Validate every entry, then apply in input order. Returns the count applied.
    pub write:
        unsafe extern "C" fn(world: WorldRef, updates: *const BlockUpdate, count: usize) -> usize,
    pub command_world: unsafe extern "C" fn(source: *const c_void) -> WorldRef,
    /// Read/write Java named-root binary NBT for a custom block entity.
    pub read_entity: unsafe extern "C" fn(world: WorldRef, pos: Pos, out: Sink) -> bool,
    pub write_entity: unsafe extern "C" fn(world: WorldRef, pos: Pos, nbt: Str) -> bool,
    /// Rotation rate in RPM about positive X (0), Y (1), or Z (2).
    pub rotate: unsafe extern "C" fn(world: WorldRef, pos: Pos, axis: u8, rpm: f32) -> bool,
    // Fields below were appended after the first ABI 1 release; check `size` before reading them.
    /// Vanilla `Level.hasNeighborSignal`. False for unloaded positions.
    pub has_neighbor_signal: unsafe extern "C" fn(world: WorldRef, pos: Pos) -> bool,
    /// Vanilla `Level.destroyBlock(pos, drop)`: break particles, loot when `drop`, then air or the
    /// block's water. False when nothing was broken.
    pub destroy: unsafe extern "C" fn(world: WorldRef, pos: Pos, drop: bool) -> bool,
    /// Vanilla `BlockState.isFaceSturdy(level, pos, face)`, face in down, up, north, south, west,
    /// east order. False for unloaded positions.
    pub face_sturdy: unsafe extern "C" fn(world: WorldRef, pos: Pos, face: u8) -> bool,
    /// Vanilla `BlockState.getCollisionShape(level, pos)` with an empty collision context, as
    /// boxes including the block's random offset. Writes up to `capacity` boxes to `out` and
    /// returns how many there are; -1 for unloaded positions.
    pub collision_shape: unsafe extern "C" fn(
        world: WorldRef,
        pos: Pos,
        out: *mut CollisionBox,
        capacity: usize,
    ) -> i32,
    /// The state's full `namespace:block[key=value,...]` selector, the form `Content::state`
    /// reads, with every property. False for an unknown state.
    pub describe_state: unsafe extern "C" fn(state: u32, out: Sink) -> bool,
    /// Vanilla `FluidState.getType()` registry id at the position, including the water in
    /// waterlogged and aquatic blocks, `minecraft:empty` for none. False for unloaded positions.
    pub fluid_id: unsafe extern "C" fn(world: WorldRef, pos: Pos, out: Sink) -> bool,
    /// The block entity's full saved NBT as Java named-root binary NBT, vanilla's
    /// `saveWithFullMetadata`: type id, position and fields, for any block entity. False when
    /// there is none or the position is unloaded.
    pub read_block_entity: unsafe extern "C" fn(world: WorldRef, pos: Pos, out: Sink) -> bool,
    /// Replaces the block entity at the position with saved NBT from `read_block_entity`, after
    /// the destination block is placed. The saved id must match the destination's block entity;
    /// the saved position is ignored. Marks the chunk dirty and sends clients the new data.
    /// False for unloaded positions, a mismatched id or invalid NBT.
    pub restore_block_entity: unsafe extern "C" fn(world: WorldRef, pos: Pos, nbt: Str) -> bool,
    /// Vanilla `Block.getDrops(state, level, pos, blockEntity, null, tool)` for the loaded block:
    /// one saved stack per sink call, without changing the block or spawning anything. An empty
    /// `tool` is an empty hand. False when unloaded or the tool can't be read.
    pub block_drops: unsafe extern "C" fn(world: WorldRef, pos: Pos, tool: Str, out: Sink) -> bool,
    /// The overworld clock's total ticks, vanilla 26.3 `Level.getOverworldClockTime()`, which is
    /// the day time every dimension shared in 1.21.1, and whether this dimension has a fixed time.
    /// False when the world is gone.
    pub day_time: unsafe extern "C" fn(world: WorldRef, out: *mut DayTime) -> bool,
    /// Vanilla `BlockState.getDestroySpeed(level, pos)` for the loaded state: its hardness,
    /// negative for unbreakable blocks. False for unloaded positions.
    pub destroy_speed: unsafe extern "C" fn(world: WorldRef, pos: Pos, out: *mut f32) -> bool,
    /// Vanilla `BlockState.canSurvive(level, pos)` for `state` as if it stood at `pos`, without
    /// changing the world. 1 or 0, or -1 for an unknown state or an unloaded position.
    pub can_survive: unsafe extern "C" fn(world: WorldRef, pos: Pos, state: u32) -> i32,
    /// Vanilla `Block.asItem()` for the state's block as a namespaced item id, `minecraft:air`
    /// when the block has no item. False for an unknown state.
    pub block_item: unsafe extern "C" fn(state: u32, out: Sink) -> bool,
    /// The world's canonical dimension registry id. Static, or empty for an invalid handle.
    pub dimension_id: unsafe extern "C" fn(world: WorldRef) -> Str,
    pub is_thundering: unsafe extern "C" fn(world: WorldRef) -> bool,
    /// Vanilla `Level.getBestNeighborSignal`. Gives 0 for unloaded positions.
    pub best_neighbor_signal: unsafe extern "C" fn(world: WorldRef, pos: Pos) -> u8,
    /// Vanilla raw brightness with explicit sky darkening; -1 when unloaded.
    pub raw_brightness: unsafe extern "C" fn(world: WorldRef, pos: Pos, sky_darken: u8) -> i32,
    /// Apply a tool's block transformer along a one-block outline ray from the origin's center.
    pub apply_block_transformer:
        unsafe extern "C" fn(world: WorldRef, origin: Pos, direction: u8, tool: Str) -> bool,
    /// -1 when unloaded, 1 if the state conducts redstone, 0 otherwise.
    pub redstone_conductor: unsafe extern "C" fn(world: WorldRef, pos: Pos) -> i32,
    /// Roll block loot with the saved tool and an unspawned player-typed actor.
    pub block_drops_with_player_actor:
        unsafe extern "C" fn(world: WorldRef, pos: Pos, tool: Str, out: Sink) -> bool,
    /// Like `write`, with `UPDATE_FROM_NEIGHBOR_SHAPES` supported per entry.
    pub write_with_neighbor_shapes:
        unsafe extern "C" fn(world: WorldRef, updates: *const BlockUpdate, count: usize) -> usize,
    /// Vanilla chest obstruction (solid block above or a sitting cat).
    /// -1 for unloaded positions, 0 for clear, 1 for blocked.
    pub chest_blocked: unsafe extern "C" fn(world: WorldRef, pos: Pos) -> i32,
    /// Snapshot a custom block entity and its process-local incarnation.
    pub content_entity_snapshot: unsafe extern "C" fn(
        world: WorldRef,
        pos: Pos,
        state: *mut u32,
        incarnation: *mut u64,
        out: Sink,
    ) -> bool,
    /// Compare the exact state, incarnation and full NBT before replacing custom fields.
    pub compare_content_entity: unsafe extern "C" fn(
        world: WorldRef,
        pos: Pos,
        state: u32,
        incarnation: u64,
        expected: Str,
        replacement: Str,
    ) -> bool,
    /// Persisted global game-tick clock shared by dimensions (overworld `getGameTime()`).
    /// Unlike `day_time`, not affected by a player's `/time set` or daylight-cycle gamerule.
    pub game_time: unsafe extern "C" fn(world: WorldRef, ticks: *mut i64) -> bool,
    /// Identity-guarded no-drop custom block/entity replacement. When the new
    /// state has no block entity the replacement NBT must be empty; otherwise
    /// it must be a complete named-root entity NBT of the destination type.
    pub compare_replace_content_entity: unsafe extern "C" fn(
        world: WorldRef,
        pos: Pos,
        expected_state: u32,
        incarnation: u64,
        expected: Str,
        destination: u32,
        replacement: Str,
    ) -> bool,
    /// Whether the loaded biome at `pos` is `biomes`, a biome id or a `#tag`: 1 or 0, or -1
    /// when the chunk isn't loaded.
    pub in_biome: unsafe extern "C" fn(world: WorldRef, pos: Pos, biomes: Str) -> i32,
    /// Vanilla `Level.getHeight(heightmap, x, z)`: the y above the column's top block for a
    /// [`heightmap`] type. `i32::MIN` for an unknown type or an unloaded chunk.
    pub surface_height: unsafe extern "C" fn(world: WorldRef, x: i32, z: i32, heightmap: u8) -> i32,
    /// Vanilla `Level.canSeeSky(pos)`: full sky light inside the build height.
    pub can_see_sky: unsafe extern "C" fn(world: WorldRef, pos: Pos) -> bool,
    /// Set weather using clear/rain/thunder mode (0/1/2), for a positive number of ticks.
    pub set_weather: unsafe extern "C" fn(world: WorldRef, mode: u8, ticks: i32) -> bool,
    /// Collider ray, ignoring fluids. Writes first block (if any) and nearest hit entity before it.
    /// Returns -1 for invalid input, 0 for no block, 1 for a block. Entity id -1 means no entity.
    pub raycast: unsafe extern "C" fn(
        world: WorldRef,
        from: Vec3,
        to: Vec3,
        except: i32,
        block: *mut Pos,
        entity: *mut i32,
    ) -> i32,
    /// Read the raw weather flags, remaining timers and cycle gamerule.
    pub weather_state: unsafe extern "C" fn(world: WorldRef, out: *mut WeatherState) -> bool,
    /// Set raw weather flags and independent nonnegative timers.
    pub set_weather_state: unsafe extern "C" fn(world: WorldRef, state: WeatherState) -> bool,
    /// Vanilla `Level.getSignal(pos, direction)`, direction in down, up, north, south, west, east
    /// order. Gives 0 for unloaded positions or an invalid direction.
    pub signal: unsafe extern "C" fn(world: WorldRef, pos: Pos, direction: u8) -> u8,
    /// Vanilla `Level.updateNeighborsAt(pos, block)` with the block now at `pos`. False when
    /// unloaded.
    pub update_neighbors: unsafe extern "C" fn(world: WorldRef, pos: Pos) -> bool,
    /// Atomically compare and change a loaded block's state within the same block type.
    /// Preserves the existing block entity and notifies listeners and neighbors.
    pub compare_state:
        unsafe extern "C" fn(world: WorldRef, pos: Pos, expected: u32, next: u32) -> bool,
    /// Clean oxidation (preserving wax and properties) and activate unpowered buttons,
    /// levers and lightning rods at loaded positions; no lightning entity is spawned.
    pub lightning_interact:
        unsafe extern "C" fn(world: WorldRef, positions: *const Pos, count: usize) -> usize,
    /// Vanilla BlockState.isSolid; -1 for an unloaded position.
    pub block_solid: unsafe extern "C" fn(world: WorldRef, pos: Pos) -> i32,
    /// Vanilla non-peaceful and monster light predicate, independently of spawn floor.
    pub monster_spawn_dark: unsafe extern "C" fn(world: WorldRef, pos: Pos) -> bool,
    /// Whether a loaded jukebox is actively playing in the inclusive position cube.
    /// Radius must be 0..=32; no chunks are loaded by the query.
    pub playing_jukebox_nearby:
        unsafe extern "C" fn(world: WorldRef, center: Pos, radius: i32) -> bool,
    /// Open or close a loaded door through its normal block behavior.
    pub set_door_open: unsafe extern "C" fn(world: WorldRef, pos: Pos, open: bool) -> bool,
    /// Read vanilla movement properties for the loaded block at this position.
    pub block_movement_properties:
        unsafe extern "C" fn(world: WorldRef, pos: Pos, out: *mut BlockMovementProperties) -> bool,
    /// Raw sky-channel light (0..=15), independent of block light and time.
    /// Returns -1 outside loaded build-height positions.
    pub sky_light: unsafe extern "C" fn(world: WorldRef, pos: Pos) -> i32,
    /// Current world sky darkening (0..=15), including weather; -1 for an invalid world.
    pub sky_darken: unsafe extern "C" fn(world: WorldRef) -> i32,
    /// The loaded block's explosion resistance (without fluid resistance).
    /// False for an unloaded/out-of-height position or invalid handle.
    pub blast_resistance: unsafe extern "C" fn(world: WorldRef, pos: Pos, out: *mut f32) -> bool,
    /// Dispatch a source-less TNT-style explosion in the loaded world, with optional fire.
    /// False for invalid coordinates, unloaded center, or power outside (0, 64].
    pub tnt_explosion:
        unsafe extern "C" fn(world: WorldRef, center: Vec3, power: f32, fire: bool) -> bool,
    /// Atomically replace an exact unsupported loaded block with a native falling entity.
    /// Returns the entity ID, or -1 if no transition occurred.
    pub fall_block: unsafe extern "C" fn(world: WorldRef, pos: Pos, expected: u32) -> i32,
    /// Tag-filtered block outline ray, ignoring fluids and entities.
    /// False for invalid inputs, unknown tag or unloaded cells; writes hit or miss on success.
    pub filtered_outline: unsafe extern "C" fn(
        world: WorldRef,
        from: Vec3,
        to: Vec3,
        tag: Str,
        out: *mut OutlineHit,
    ) -> bool,
    /// Packed 0xRRGGBB water color of the loaded biome; -1 if unavailable.
    pub biome_water_color: unsafe extern "C" fn(world: WorldRef, pos: Pos) -> i32,
    /// Normal resistance, owner attribution and MOB explosion gamerules.
    pub mob_explosion_from: unsafe extern "C" fn(WorldRef, EntityRef, Vec3, f32, bool) -> bool,
    /// Run native bonemeal behavior on a loaded block matching the expected state.
    pub bonemeal: unsafe extern "C" fn(WorldRef, Pos, u32) -> bool,
    /// Whether a loaded position is inside any generated structure piece.
    /// Returns 1 for inside, 0 for outside, -1 if unavailable.
    pub has_structure_piece_at: unsafe extern "C" fn(WorldRef, Pos) -> i32,
    /// Replace all 64 quart-biome cells of the loaded section containing pos.
    /// IDs are in x-fastest, then z, then y order. No chunk is loaded.
    pub set_biome_section: unsafe extern "C" fn(WorldRef, Pos, *const Str, usize) -> bool,
    /// Highest safe standing Y in one generated column; i32::MIN if unavailable or unsafe.
    pub safe_landing_y: unsafe extern "C" fn(WorldRef, i32, i32) -> i32,
    /// Vanilla BlockState.isSolidRender; -1 for an unavailable position.
    pub block_solid_render: unsafe extern "C" fn(WorldRef, Pos) -> i32,
    /// Entity-attributed cancellable destruction of an exact loaded state.
    /// 1 broken, 0 vetoed or changed, -1 unavailable.
    pub break_block_as_entity: unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32, bool) -> i32,
    /// Durable exact compare of a custom entity and registered archive together.
    pub compare_content_entity_archive:
        unsafe extern "C" fn(WorldRef, *const ContentEntityEdit, *const OutputArchiveEdit) -> bool,
    /// Durable no-drop custom cell replacement with a saved-data owner.
    pub compare_replace_content_entity_archive:
        unsafe extern "C" fn(WorldRef, *const OutputCellEdit, *const OutputArchiveEdit) -> bool,
    /// Durable raw custom entity write paired with a registered saved-data archive edit.
    pub write_entity_archive:
        unsafe extern "C" fn(WorldRef, Pos, Str, *const OutputArchiveEdit) -> bool,
    /// Whether a loaded position is in a piece of the specified registered structure.
    /// Returns 1 for inside, 0 for outside, -1 for unavailable or unknown structure.
    pub has_named_structure_piece_at: unsafe extern "C" fn(WorldRef, Pos, Str) -> i32,
    /// Current difficulty: 0 peaceful, 1 easy, 2 normal, 3 hard; -1 unavailable.
    pub difficulty: unsafe extern "C" fn(WorldRef) -> i32,
    /// Generator sea level; i32::MIN if unavailable.
    pub sea_level: unsafe extern "C" fn(WorldRef) -> i32,
    /// Vanilla BlockState.canOcclude: 1 true, 0 false, -1 unavailable.
    pub block_can_occlude: unsafe extern "C" fn(WorldRef, Pos) -> i32,
    /// Highest safe standing Y in an already loaded column; never fetches chunks.
    /// Returns i32::MIN if unavailable or unsafe.
    pub safe_landing_y_loaded: unsafe extern "C" fn(WorldRef, i32, i32) -> i32,
    /// Snapshot an occupied loaded lectern: state, incarnation, page and serialized book stack.
    pub lectern_book_snapshot:
        unsafe extern "C" fn(WorldRef, Pos, *mut u32, *mut u64, *mut i32, Sink) -> bool,
    /// Compare the complete snapshot and replace the live book, clamping the requested page.
    pub compare_lectern_book:
        unsafe extern "C" fn(WorldRef, Pos, u32, u64, i32, Str, Str, i32) -> bool,
    /// Read the indexed generated start referenced by the loaded chunk. Returns total piece
    /// count (writes up to capacity), -1 unavailable, -2 generation disabled, -3 no such start.
    pub structure_bounds_at: unsafe extern "C" fn(
        WorldRef,
        Pos,
        Str,
        usize,
        *mut StructureBounds,
        *mut StructureBounds,
        usize,
    ) -> i32,
    /// Conditional loaded block replacement, including across block types, then optional game event.
    /// Empty event means none; source -1 means no entity.
    pub compare_transition:
        unsafe extern "C" fn(WorldRef, BlockUpdate, u32, Str, Vec3, i32) -> bool,
    /// Notify comparators adjacent to or one solid block away from a loaded position.
    pub update_comparator_output: unsafe extern "C" fn(WorldRef, Pos) -> bool,
    /// First unfiltered empty-context block outline, ignoring fluids and entities.
    /// False for invalid inputs or unloaded cells; writes hit or miss on success.
    pub outline: unsafe extern "C" fn(WorldRef, Vec3, Vec3, *mut OutlineHit) -> bool,
    /// Snapshot a loaded entity's identity and one namespaced opaque metadata value.
    /// An empty sink value denotes absence; nonempty values are bounded bytes.
    pub native_block_metadata_snapshot:
        unsafe extern "C" fn(WorldRef, Pos, Str, Str, *mut u32, *mut u64, Sink) -> bool,
    /// Replace or remove metadata if the state, live identity and value still match.
    /// Empty expected/replacement values mean absent/delete respectively.
    pub compare_native_block_metadata:
        unsafe extern "C" fn(WorldRef, Pos, u32, u64, Str, Str, Str, Str) -> bool,
    /// Snapshot one raw and filtered sign row (sink keys 0 and 1), on either face.
    pub native_sign_line_snapshot:
        unsafe extern "C" fn(WorldRef, Pos, bool, u8, *mut u32, *mut u64, Sink) -> bool,
    /// Compare the live sign identity and exact raw/filtered row, then write literal text.
    pub compare_native_sign_line:
        unsafe extern "C" fn(WorldRef, Pos, u32, u64, bool, u8, Str, Str, Str) -> bool,
    /// Place one exact block item at this loaded cell using a non-connected actor.
    /// Face uses the vanilla packet direction; hit is relative to the cell.
    /// Does not debit an inventory; returns false when placement is rejected.
    pub place_block_item: unsafe extern "C" fn(WorldRef, Pos, u8, Vec3, f32, f32, Str) -> bool,
    /// Native placement and exact source-entity debit in one durable decision.
    /// Unsupported placement behaviours reject without changing any participant.
    pub place_block_item_journaled: unsafe extern "C" fn(
        WorldRef,
        Pos,
        u8,
        Vec3,
        f32,
        f32,
        Str,
        *const ContentEntityEdit,
        usize,
    ) -> bool,
    /// Native multi-cell placement with replayable block-entity images.
    /// Unknown placement effects reject before any source settlement.
    pub place_block_item_plan_journaled: unsafe extern "C" fn(
        WorldRef,
        Pos,
        u8,
        Vec3,
        f32,
        f32,
        Str,
        *const ContentEntityEdit,
        usize,
    ) -> bool,
    /// Minimum build Y of the live dimension; i32::MIN for an invalid world.
    pub min_y: unsafe extern "C" fn(WorldRef) -> i32,
    /// Nearest safe standing Y to the hint in a loaded column, preferring higher ties.
    /// MIN means unavailable; MAX means no safe position.
    pub safe_landing_near_loaded: unsafe extern "C" fn(WorldRef, i32, i32, i32) -> i32,
    /// Java-compatible world gameplay RNG; invalid bound or world returns -1.
    pub random_int: unsafe extern "C" fn(WorldRef, i32) -> i32,
    /// World gameplay RNG in [0, 1); NaN for an invalid world.
    pub random_double: unsafe extern "C" fn(WorldRef) -> f64,
    /// Test a stack's native block transformation without changing the world.
    /// Returns 1 for a match, 0 for no match, -1 for an unavailable cell or invalid input.
    pub can_transform_block: unsafe extern "C" fn(WorldRef, Pos, u8, Str) -> i32,
    /// Block support face shape, extruded along the face normal. -1 if unavailable.
    pub support_face_shape:
        unsafe extern "C" fn(WorldRef, Pos, u8, *mut CollisionBox, usize) -> i32,
    /// Vanilla SupportType.CENTER; -1 when unavailable, otherwise 0 or 1.
    pub center_support: unsafe extern "C" fn(WorldRef, Pos, u8) -> i32,
    /// Vanilla Block.canSupportCenter, including unstable-bottom-center exclusion.
    pub can_support_center: unsafe extern "C" fn(WorldRef, Pos, u8) -> i32,
    /// Harvest a loaded crop and reset it to another state of the same block.
    /// Uses the player's live hand, reserves one crop item and enforces block permissions.
    pub harvest_replant: unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32, u32, bool) -> bool,
    /// World gameplay RNG in [0, 1) at native float precision.
    pub random_float: unsafe extern "C" fn(WorldRef) -> f32,
    /// Standard normal draw from the same world gameplay RNG, including its cached sample.
    pub random_gaussian: unsafe extern "C" fn(WorldRef) -> f64,
    /// First block outline or fluid shape, including flowing and waterlogged states.
    pub outline_with_fluids: unsafe extern "C" fn(WorldRef, Vec3, Vec3, *mut OutlineHit) -> bool,
    /// Native rain exposure at a loaded cell. -1 unavailable, 0 dry, 1 rain.
    pub raining_at: unsafe extern "C" fn(WorldRef, Pos) -> i32,
    /// Turn an unsupported exact loaded block into a falling entity moving toward the ceiling.
    pub fall_block_upward: unsafe extern "C" fn(WorldRef, Pos, u32) -> i32,
    /// Raycast against loaded collision shapes, ignoring entities and fluids.
    pub clip_colliders: unsafe extern "C" fn(WorldRef, Vec3, Vec3, *mut OutlineHit) -> bool,
    /// Reset a matching native hive and release its bees, returning the honey level.
    pub harvest_beehive: unsafe extern "C" fn(WorldRef, Pos, u32, EntityRef, f64, i32, i32) -> i32,
    /// First Y above the highest matching block in a noise column, without loading terrain.
    pub noise_column_top: unsafe extern "C" fn(WorldRef, i32, i32, Str, *mut i32) -> bool,
    /// Current world's native generation seed.
    pub generation_seed: unsafe extern "C" fn(WorldRef, *mut u64) -> bool,
    /// Sample unshaded map RGB at loaded surface columns. -1 means unavailable.
    pub surface_map_colors:
        unsafe extern "C" fn(WorldRef, *const [i32; 2], *mut i32, usize) -> bool,
    /// Compare and replace a loaded replaceable cell, with native entity placement admission.
    pub replace_for_entity: unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32, u32, bool) -> bool,
    /// Native snow exposure at a loaded cell. -1 unavailable, 0 dry/rain, 1 snow.
    pub snowing_at: unsafe extern "C" fn(WorldRef, Pos) -> i32,
    /// Ring an exact loaded native bell in a horizontal direction.
    pub ring_bell: unsafe extern "C" fn(WorldRef, Pos, u32, u8) -> bool,
    /// Whether the chunk is both loaded and active for entity simulation. Does not load chunks.
    pub entity_ticking: unsafe extern "C" fn(WorldRef, Pos) -> bool,
    /// Light emitted by the registered logical block state, before any propagation.
    /// Returns 0..=15, or -1 for an invalid or unavailable state id.
    pub state_light_emission: unsafe extern "C" fn(u32) -> i32,
    /// Bottle one full native hive only if the caller's synchronous cargo payment commits.
    /// Its existing occupants are released normally without a raider after payment.
    pub bottle_full_beehive:
        unsafe extern "C" fn(WorldRef, Pos, u32, HiveBottlePayment, *mut std::ffi::c_void) -> bool,
    /// Find the nearest loaded block matching a block tag within horizontal Chebyshev radius
    /// across `y_offsets`, ordered by `(radius, offset_idx, dx, dz)`.
    /// Returns 1 when found (writing `*out`), 0 when absent, or -1 on invalid/unavailable input.
    pub find_tagged_block: unsafe extern "C" fn(
        world: WorldRef,
        origin: Pos,
        radius: i32,
        y_offsets: *const i32,
        y_offset_count: usize,
        tag: Str,
        out: *mut Pos,
    ) -> i32,
}

/// Synchronous local container payment; false refuses the world action.
pub type HiveBottlePayment = unsafe extern "C" fn(*mut std::ffi::c_void) -> bool;

#[test]
fn block_world_entity_ticking_layout() {
    use std::mem::offset_of;
    assert_eq!(offset_of!(BlockWorldV1, ring_bell), 840);
    assert_eq!(offset_of!(BlockWorldV1, entity_ticking), 848);
    assert_eq!(offset_of!(BlockWorldV1, find_tagged_block), 872);
}

pub const MAX_SURFACE_MAP_COLORS: usize = 512;

/// Maximum opaque metadata value, excluding its namespace and key.
pub const MAX_BLOCK_ENTITY_METADATA_BYTES: usize = 16 * 1024;
/// Maximum serialized sign row used for a conditional preimage.
pub const MAX_SIGN_LINE_COMPONENT_BYTES: usize = 64 * 1024;

/// Inclusive integer block bounds of a structure start or piece.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StructureBounds {
    pub min: Pos,
    pub max: Pos,
}

/// Result of a block outline or collider trace, including the endpoint on a miss.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OutlineHit {
    pub location: Vec3,
    pub block: Pos,
    /// Down, up, north, south, west, east (0..=5).
    pub face: u8,
    pub hit: bool,
    pub inside: bool,
    /// Whether the returned position belongs to the filter tag (false for an unfiltered trace).
    pub tagged: bool,
}

pub const PISTON_REACTION_NORMAL: u8 = 0;
pub const PISTON_REACTION_DESTROY: u8 = 1;
pub const PISTON_REACTION_BLOCK: u8 = 2;
pub const PISTON_REACTION_IGNORE: u8 = 3;
pub const PISTON_REACTION_PUSH_ONLY: u8 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlockMovementProperties {
    pub piston_reaction: u8,
    pub replaceable: bool,
    pub has_block_entity: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WeatherState {
    pub clear_time: i32,
    pub rain_time: i32,
    pub thunder_time: i32,
    pub raining: bool,
    pub thundering: bool,
    /// Read-only; setting weather does not change the gamerule.
    pub cycle_enabled: bool,
}

/// `BlockWorldV1::surface_height` types: the vanilla `Heightmap.Types` the server keeps live.
pub mod heightmap {
    pub const WORLD_SURFACE: u8 = 0;
    pub const MOTION_BLOCKING: u8 = 1;
    pub const MOTION_BLOCKING_NO_LEAVES: u8 = 2;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DayTime {
    pub ticks: i64,
    /// Vanilla `DimensionType.hasFixedTime()`. In vanilla it holds exactly for the dimensions
    /// 1.21.1 called not `natural` (the Nether and the End).
    pub fixed_time: bool,
}

/// Size of the block world table before `has_neighbor_signal` was appended.
pub const BLOCK_WORLD_V1_BASE_SIZE: usize = std::mem::offset_of!(BlockWorldV1, has_neighbor_signal);

pub const FLUID_SOURCE: u32 = 1;
pub const FLUID_REPLACEABLE: u32 = 2;
pub const FLUID_HAS_WATERLOGGED: u32 = 4;
pub const FLUID_WATERLOGGED: u32 = 8;
pub const FLUID_LIQUID_BLOCK: u32 = 16;
pub const FLUID_BLOCKS_MOTION: u32 = 32;
/// Request the fluid's normal delay for the dimension.
pub const DEFAULT_FLUID_TICK_DELAY: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FluidCell {
    pub state: u32,
    pub flags: u32,
}

/// Passive velocity and optional displacement when a boat enters water.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct BoatPhysicsStep {
    pub motion: Vec3,
    /// Vertical displacement to try before applying the ordinary motion.
    pub entry: f64,
    /// The sampled eye position is below the local water surface.
    pub eye_submerged: bool,
    pub airborne: bool,
}

/// Loaded-world passive movement for custom boat bodies.
#[repr(C)]
pub struct BoatPhysicsV1 {
    pub size: usize,
    pub step: unsafe extern "C" fn(
        WorldRef,
        CollisionBox,
        Vec3,
        bool,
        Vec3,
        *mut BoatPhysicsStep,
    ) -> bool,
}

#[repr(C)]
pub struct FluidWorldV1 {
    pub size: usize,
    /// Return the loaded cell's block state and flags. The sink gets the still-fluid registry id
    /// once when there is fluid. An empty loaded cell succeeds without calling the sink.
    pub inspect:
        unsafe extern "C" fn(world: WorldRef, pos: Pos, cell: *mut FluidCell, fluid: Sink) -> bool,
    pub schedule_tick:
        unsafe extern "C" fn(world: WorldRef, pos: Pos, fluid: Str, delay: u32) -> bool,
    /// Source conversion for a hypothetical flowing block. Returns -1 if unavailable.
    pub would_regenerate_source: unsafe extern "C" fn(world: WorldRef, pos: Pos, fluid: Str) -> i32,
    /// Vanilla 26.3 WATER_EVAPORATES environment attribute.
    pub water_evaporates: unsafe extern "C" fn(world: WorldRef, pos: Pos) -> bool,
}

#[repr(C)]
pub struct FluidWorldV1TickControl {
    pub base: FluidWorldV1,
    /// Clear pending fluid ticks at a loaded position.
    pub clear_ticks: unsafe extern "C" fn(world: WorldRef, pos: Pos) -> bool,
}

#[repr(C)]
pub struct FluidWorldV1Flow {
    pub base: FluidWorldV1TickControl,
    /// Read the flow vector of a loaded cell. Loaded dry cells return a zero vector.
    pub velocity: unsafe extern "C" fn(world: WorldRef, pos: Pos, out: *mut Vec3) -> bool,
}

#[repr(C)]
pub struct FluidWorldV1Registry {
    pub base: FluidWorldV1Flow,
    /// Live numeric registry ID of a canonical fluid identifier; -1 if unknown.
    pub registry_id: unsafe extern "C" fn(Str) -> i32,
    /// Canonical namespaced fluid identifier for a live numeric ID; false if unknown.
    pub registry_name: unsafe extern "C" fn(u32, Sink) -> bool,
}

#[repr(C)]
pub struct FluidWorldV1Registration {
    pub base: FluidWorldV1Registry,
    /// Declare source and flowing registry names for a staged filled bucket item.
    pub register_pair:
        unsafe extern "C" fn(reg: Reg, source: Str, flowing: Str, bucket: Str) -> i32,
    /// Lookup committed identities. Sink keys 0, 1 and 2 are source, flowing and bucket.
    pub identity: unsafe extern "C" fn(id: Str, by_bucket: bool, out: Sink) -> bool,
}

/// Vanilla fluid heights in block units.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FluidHeights {
    pub own: f32,
    pub height: f32,
}

#[repr(C)]
pub struct FluidWorldV1Geometry {
    pub base: FluidWorldV1Registration,
    /// Loaded cell heights; both zero for an empty fluid.
    pub heights: unsafe extern "C" fn(WorldRef, Pos, *mut FluidHeights) -> bool,
    /// Clip an absolute segment against this cell's fluid shape. False on miss or unavailable.
    pub clip: unsafe extern "C" fn(WorldRef, Pos, Vec3, Vec3, *mut Vec3) -> bool,
}

/// Parameters of a registered liquid. Viscosity and density are mod metadata;
/// the explicit tick delay, level decrease and slope distance control spreading.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeFluidProperties {
    pub viscosity: u32,
    pub density: i32,
    pub blast_resistance: f32,
    pub tint_rgb: u32,
    pub tick_delay: u8,
    pub level_decrease: u8,
    pub slope_find_distance: u8,
    pub source_conversion: bool,
}

impl Default for NativeFluidProperties {
    fn default() -> Self {
        Self {
            viscosity: 1000,
            density: 1000,
            blast_resistance: 100.0,
            tint_rgb: 0xffffff,
            tick_delay: 5,
            level_decrease: 1,
            slope_find_distance: 4,
            source_conversion: false,
        }
    }
}

/// Appended native-fluid physics metadata. `base` preserves the complete v1 property layout.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeFluidPropertiesV2 {
    pub base: NativeFluidProperties,
    pub light_level: u8,
    pub fall_distance_modifier: f32,
    pub can_push_entity: bool,
    pub can_swim: bool,
    pub can_drown: bool,
    pub experience_vaporize_on_placement: bool,
}

impl Default for NativeFluidPropertiesV2 {
    fn default() -> Self {
        Self {
            base: NativeFluidProperties::default(),
            light_level: 0,
            fall_distance_modifier: 1.0,
            can_push_entity: true,
            can_swim: true,
            can_drown: false,
            experience_vaporize_on_placement: false,
        }
    }
}

#[repr(C)]
pub struct NativeFluidDefinition {
    pub source: Str,
    pub flowing: Str,
    pub block: Str,
    pub bucket: Str,
    pub still_texture: Str,
    pub flow_texture: Str,
    pub properties: NativeFluidProperties,
}

/// Native-fluid registration with physics metadata and a pure placement decision callback.
#[repr(C)]
pub struct NativeFluidDefinitionV2 {
    pub source: Str,
    pub flowing: Str,
    pub block: Str,
    pub bucket: Str,
    pub still_texture: Str,
    pub flow_texture: Str,
    pub properties: NativeFluidPropertiesV2,
    pub placement: Option<NativeFluidPlacementFn>,
}

pub const NATIVE_FLUID_PLACE_PASS: u8 = 0;
pub const NATIVE_FLUID_PLACE_HANDLED: u8 = 1;
pub const NATIVE_FLUID_PLACE_REFUSE: u8 = 2;

/// A placement callback's plan. The host validates and commits the plan's effects.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NativeFluidPlacementPlan {
    /// One of `NATIVE_FLUID_PLACE_*`.
    pub action: u8,
    /// Exact offered millibuckets consumed by a handled placement; zero for pass/refuse.
    pub accepted: u32,
    /// Total experience points to spawn as orbs on a handled placement.
    pub experience: u32,
    /// Optional registered sound event id, played at the target in the blocks category.
    pub sound: Str,
    pub volume: f32,
    pub pitch: f32,
}

impl Default for NativeFluidPlacementPlan {
    fn default() -> Self {
        Self {
            action: NATIVE_FLUID_PLACE_PASS,
            accepted: 0,
            experience: 0,
            sound: Str::EMPTY,
            volume: 0.0,
            pitch: 0.0,
        }
    }
}

/// Placement sources, passed to a native fluid's placement callback.
pub const NATIVE_FLUID_SOURCE_PLAYER_BUCKET: u8 = 0;
pub const NATIVE_FLUID_SOURCE_DISPENSER: u8 = 1;
pub const NATIVE_FLUID_SOURCE_API: u8 = 2;

/// A placement callback is a pure decision function. The host calls it twice and requires
/// identical plans before applying the returned sound/experience. `player` is null when the
/// placement comes from a dispenser or the direct API.
pub type NativeFluidPlacementFn =
    unsafe extern "C" fn(Pos, Str, u32, u8, PlayerRef, *mut NativeFluidPlacementPlan) -> bool;

pub const NATIVE_FLUID_OUTCOME_PLACED: u8 = 0;
pub const NATIVE_FLUID_OUTCOME_HANDLED: u8 = 1;
pub const NATIVE_FLUID_OUTCOME_REFUSED: u8 = 2;

/// Result of the host's authoritative native-fluid placement operation.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NativeFluidPlacementOutcome {
    /// One of `NATIVE_FLUID_OUTCOME_*`.
    pub status: u8,
    /// Millibuckets accepted. Zero on refusal.
    pub amount: u32,
}

#[repr(C)]
pub struct FluidWorldV1Native {
    pub base: FluidWorldV1Geometry,
    /// Stage a liquid block and a source/flowing pair for an already staged bucket.
    pub register: unsafe extern "C" fn(Reg, *const NativeFluidDefinition) -> i32,
    /// Lookup a native pair by either fluid id. Sink keys are block, still and flow textures.
    pub definition: unsafe extern "C" fn(Str, *mut NativeFluidProperties, Sink) -> bool,
}

/// Source outline and exact fluid contact queries.
#[repr(C)]
pub struct FluidWorldV1Contact {
    pub base: FluidWorldV1Native,
    pub source_outline: unsafe extern "C" fn(WorldRef, Vec3, Vec3, *mut OutlineHit) -> bool,
    pub volume: unsafe extern "C" fn(WorldRef, Str, CollisionBox, *mut f64) -> bool,
}

/// Return true after handling a filled bucket without placing its fluid.
pub type FluidBucketVaporizeFn = unsafe extern "C" fn(WorldRef, Pos) -> bool;

/// Native bucket placement can invoke a registered vaporization callback.
#[repr(C)]
pub struct FluidWorldV1BucketVaporize {
    pub base: FluidWorldV1Contact,
    pub set_bucket_vaporize: unsafe extern "C" fn(Reg, Str, FluidBucketVaporizeFn) -> i32,
}

/// Append-only native placement registration and transaction operations.
#[repr(C)]
pub struct FluidWorldV1Placement {
    pub base: FluidWorldV1BucketVaporize,
    /// Stage a native fluid with v2 metadata and an optional placement decision callback.
    pub register_v2: unsafe extern "C" fn(Reg, *const NativeFluidDefinitionV2) -> i32,
    /// Lookup v2 metadata by either canonical fluid id. Sink keys are block, still and flow textures.
    pub definition_v2: unsafe extern "C" fn(Str, *mut NativeFluidPropertiesV2, Sink) -> bool,
    /// Simulate or commit placement of an exact native-fluid quantity in a loaded cell.
    pub place: unsafe extern "C" fn(
        WorldRef,
        Str,
        Pos,
        u32,
        u8,
        bool,
        *mut NativeFluidPlacementOutcome,
    ) -> bool,
}

/// Append-only registration for exact source-bearing solid block states.
#[repr(C)]
pub struct FluidWorldV1RetainedSources {
    pub base: FluidWorldV1Placement,
    /// Declare an owner's dry/wet state pair and its canonical still fluid.
    pub register_retained_source: unsafe extern "C" fn(Reg, Str, Str, Str) -> i32,
}

/// Read the exact fire state of a borrowed native living actor.
pub const LIVING_FIRE_STATE: &str = "moddedmc:living_fire_state";

/// Standalone, read-only fire state lookup, including registered logical mobs.
#[repr(C)]
pub struct LivingFireStateV1 {
    pub size: usize,
    /// -1 for unavailable/removed/nonliving, 0 for clear, 1 for native
    /// on-fire state or positive remaining native fire ticks.
    pub burning: unsafe extern "C" fn(EntityRef) -> i32,
}
const _: () = {
    assert!(std::mem::offset_of!(LivingFireStateV1, burning) == std::mem::size_of::<usize>());
};

/// Apply a short list of ordinary status effects to each other living entity
/// in the emitter's inflated collision box. Lists and handles are borrowed
/// only during the call. No change to the existing entities table.
pub const LIVING_AREA_EFFECTS: &str = "moddedmc:living_area_effects";
pub const MAX_LIVING_AREA_EFFECTS: usize = 8;
pub const MAX_LIVING_EFFECT_INFLATION: f64 = 16.0;

/// A standalone sized table for a single validated living-actor pulse.
#[repr(C)]
pub struct LivingAreaEffectsV1 {
    pub size: usize,
    /// True when the whole request was admitted, even if no living body was in range.
    pub apply: unsafe extern "C" fn(
        emitter: EntityRef,
        expansion: Vec3,
        names: *const Str,
        count: usize,
        duration: i32,
        amplifier: u8,
        ambient: bool,
        visible: bool,
    ) -> bool,
}

pub const ENTITIES: &str = "moddedmc:entities";

pub type FluidResidentAfterUpdate = unsafe extern "C" fn(WorldRef, Pos);

/// React a loaded liquid block on placement or neighbor update. Source and
/// flowing states share the registered family. Waterlogged solids are not
/// residents and a liquid below the resident does not qualify as a neighbor.
#[repr(C)]
pub struct FluidReactionsV1 {
    pub size: usize,
    /// resident family, neighbor family, default block-state product.
    pub register: unsafe extern "C" fn(Reg, Str, Str, Str) -> i32,
    /// Register the owned native fluid's own post-update callback. It runs even
    /// when the preceding reaction replaced the fluid at this position.
    pub after_update: unsafe extern "C" fn(Reg, Str, FluidResidentAfterUpdate) -> i32,
}

/// Append source-versus-flowing products while preserving the complete v1 prefix.
#[repr(C)]
pub struct FluidReactionsV2 {
    pub base: FluidReactionsV1,
    /// resident family, neighbor family, source product, flowing product.
    pub register_by_state: unsafe extern "C" fn(Reg, Str, Str, Str, Str) -> i32,
}

/// An entity borrowed for one callback.
pub type EntityRef = *const c_void;

pub const ENTITY_PLAYER: u8 = 1;
pub const ENTITY_LIVING: u8 = 2;
pub const ENTITY_ITEM: u8 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EntityView {
    /// `ENTITY_*` bits.
    pub kind: u8,
    pub on_ground: bool,
    pub position: [f64; 3],
    pub motion: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub head_yaw: f32,
    pub body_yaw: f32,
}

/// A vector passed by value; bare arrays aren't FFI-safe arguments.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3(pub [f64; 3]);

/// An entity's collision box and its movement input (vanilla `xxa`, `yya`, `zza`; zero for
/// entities that aren't living). A player's comes from the movement keys their client last sent.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EntityBody {
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub input: [f64; 3],
}

pub const SET_MOTION: u32 = 1;
pub const SET_YAW: u32 = 2;
pub const SET_HEAD_YAW: u32 = 4;
pub const SET_BODY_YAW: u32 = 8;
pub const SET_ON_GROUND: u32 = 16;

/// Fields to change on an entity; `mask` (`SET_*` bits) says which ones apply.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EntityChange {
    pub mask: u32,
    pub on_ground: bool,
    pub motion: [f64; 3],
    pub yaw: f32,
    pub head_yaw: f32,
    pub body_yaw: f32,
}

/// Vanilla `Block.entityInside` for one of the mod's content blocks: the entity's box overlaps
/// the block at `pos`, which has `state`.
pub type EntityInside =
    unsafe extern "C" fn(world: WorldRef, pos: Pos, state: u32, entity: EntityRef);

#[repr(C)]
pub struct EntitiesV1 {
    pub size: usize,
    /// One callback per mod, staged during registration.
    pub on_entity_inside: unsafe extern "C" fn(reg: Reg, callback: EntityInside) -> i32,
    pub view: unsafe extern "C" fn(entity: EntityRef, out: *mut EntityView) -> bool,
    /// The entity type's resource name, such as `minecraft:zombie`. Static.
    pub type_id: unsafe extern "C" fn(entity: EntityRef) -> Str,
    /// Apply an `EntityChange`; motion changes are sent to clients like vanilla `hurtMarked`.
    pub change: unsafe extern "C" fn(entity: EntityRef, change: *const EntityChange) -> bool,
    /// Appended after the first release: ids, lookup and movement. Require
    /// `EntitiesExtension::Movement`.
    pub id: unsafe extern "C" fn(entity: EntityRef) -> i32,
    /// Call `visit` with the loaded entity `id` in `world`, valid only during that call. Returns
    /// false when there is no such entity.
    pub with_entity: unsafe extern "C" fn(
        world: WorldRef,
        id: i32,
        ctx: *mut c_void,
        visit: unsafe extern "C" fn(ctx: *mut c_void, entity: EntityRef),
    ) -> bool,
    /// `ENTITY_ALIVE`, `ENTITY_SNEAKING`, `ENTITY_FLYING`, `ENTITY_HANGING` and
    /// `ENTITY_PUSH_IGNORED` bits.
    pub flags: unsafe extern "C" fn(entity: EntityRef) -> u32,
    /// Vanilla `Entity.move(MoverType.SELF, delta)`: collide with blocks and step up.
    pub move_by: unsafe extern "C" fn(entity: EntityRef, delta: Vec3),
    pub set_position: unsafe extern "C" fn(entity: EntityRef, position: Vec3),
    pub body: unsafe extern "C" fn(entity: EntityRef, out: *mut EntityBody) -> bool,
    pub reset_fall_distance: unsafe extern "C" fn(entity: EntityRef),
    /// Vanilla `LivingEntity.addEffect` for a status effect id such as `minecraft:slowness`.
    /// False when the entity isn't living or the effect is unknown.
    pub add_effect: unsafe extern "C" fn(
        entity: EntityRef,
        effect: Str,
        duration: i32,
        amplifier: u8,
        ambient: bool,
        visible: bool,
    ) -> bool,
    /// The `minecraft:step_height` base value, or NaN when the entity isn't living.
    pub step_height: unsafe extern "C" fn(entity: EntityRef) -> f64,
    pub set_step_height: unsafe extern "C" fn(entity: EntityRef, value: f64),
    /// Ids of the entities whose boxes intersect `min..max`, except `except`. Returns how many
    /// there are, which can exceed `capacity`.
    pub entities_in: unsafe extern "C" fn(
        world: WorldRef,
        min: Vec3,
        max: Vec3,
        except: i32,
        out: *mut i32,
        capacity: usize,
    ) -> usize,
    /// Vanilla `Entity.hasIndirectPassenger`: `other` rides `entity`, directly or further up.
    pub has_indirect_passenger: unsafe extern "C" fn(entity: EntityRef, other: i32) -> bool,
    /// Appended after `has_indirect_passenger`: mod data saved with the entity, the counterpart
    /// of NeoForge `Entity.getPersistentData()`. Require `EntitiesExtension::Data`.
    /// The compound saved under `key` as Java named-root NBT; false when there is none.
    pub data: unsafe extern "C" fn(entity: EntityRef, key: Str, out: Sink) -> bool,
    /// Replace the compound under `key` with Java named-root NBT of at most
    /// `MAX_ENTITY_DATA_BYTES`; empty removes it.
    pub set_data: unsafe extern "C" fn(entity: EntityRef, key: Str, nbt: Str) -> bool,
    /// Vanilla `Player.mayBuild()`: false for other entities and for Adventure and Spectator
    /// players.
    pub may_build: unsafe extern "C" fn(entity: EntityRef) -> bool,
    /// Appended after `may_build`: carriers, discarding and riding. Require
    /// `EntitiesExtension::Carriers`.
    /// Spawn a saved, non-living `CARRIER_*` entity at `position`, with Java named-root NBT
    /// `nbt` stored under mod data `key` before it is added (an empty key stores nothing).
    /// Returns its id, or -1 for an unknown kind, invalid input or an unloaded position.
    pub spawn_carrier:
        unsafe extern "C" fn(world: WorldRef, kind: u8, position: Vec3, key: Str, nbt: Str) -> i32,
    /// Vanilla `Entity.discard()`: removed without drops or a save, its riders dismounted. False
    /// for players and for entities already removed.
    pub discard: unsafe extern "C" fn(entity: EntityRef) -> bool,
    /// Vanilla `Entity.startRiding(vehicle, force)`: dismounts from any current vehicle first and
    /// sends the passenger list. Without `force` the rider must not be sneaking and the vehicle
    /// must have no passengers. False for an unloaded vehicle, its current vehicle, a cycle or a
    /// cancelled mount event.
    pub start_riding: unsafe extern "C" fn(entity: EntityRef, vehicle: i32, force: bool) -> bool,
    /// Vanilla `Entity.stopRiding()`, placing a living rider at its dismount position. False when
    /// it wasn't riding.
    pub stop_riding: unsafe extern "C" fn(entity: EntityRef) -> bool,
    /// The id of the entity this one rides, 0 when it rides none.
    pub vehicle: unsafe extern "C" fn(entity: EntityRef) -> i32,
    /// `entities_in`, skipping entities that have any of the `exclude` flag bits before counting,
    /// and leaving out the first `skip` matches. Returns how many match after `skip`, which can
    /// exceed `capacity`; call again with a larger `skip` for the rest.
    pub entities_matching: unsafe extern "C" fn(
        world: WorldRef,
        min: Vec3,
        max: Vec3,
        except: i32,
        exclude: u32,
        skip: usize,
        out: *mut i32,
        capacity: usize,
    ) -> usize,
    /// Borrow a player handle from an entity for the same callback lifetime.
    pub as_player: unsafe extern "C" fn(entity: EntityRef) -> PlayerRef,
    pub with_player_context: unsafe extern "C" fn(
        player: PlayerRef,
        context: *mut c_void,
        visit: unsafe extern "C" fn(*mut c_void, WorldRef, EntityRef),
    ) -> bool,
    /// Hurt this entity with a registered, unattributed damage type.
    pub hurt: unsafe extern "C" fn(entity: EntityRef, damage_type: Str, amount: f32) -> bool,
    /// Whether the entity has this vanilla scoreboard tag.
    pub has_scoreboard_tag: unsafe extern "C" fn(entity: EntityRef, tag: Str) -> bool,
    /// Ids of the world's players, spectators and dead ones included. Returns how many there
    /// are, which can exceed `capacity`.
    pub players: unsafe extern "C" fn(world: WorldRef, out: *mut i32, capacity: usize) -> usize,
    /// Vanilla Entity.tickCount, including non-living entities; -1 for an invalid handle.
    pub age: unsafe extern "C" fn(entity: EntityRef) -> i32,
    /// Damage attributed to the loaded attacker in the target's world.
    pub hurt_by: unsafe extern "C" fn(
        entity: EntityRef,
        attacker: i32,
        damage_type: Str,
        amount: f32,
    ) -> bool,
    /// Remove an active vanilla status effect; false if absent or invalid.
    pub remove_effect: unsafe extern "C" fn(entity: EntityRef, effect: Str) -> bool,
    /// Computed attribute value, or NaN if the entity or id is invalid.
    pub attribute_value: unsafe extern "C" fn(entity: EntityRef, attribute: Str) -> f64,
    pub ticks_frozen: unsafe extern "C" fn(entity: EntityRef) -> i32,
    pub set_ticks_frozen: unsafe extern "C" fn(entity: EntityRef, ticks: i32) -> bool,
    /// Spawn a supported vanilla projectile. Target is required for a shulker bullet.
    /// Returns -1 on failure. The owner and optional target are loaded entity ids.
    pub spawn_projectile: unsafe extern "C" fn(
        world: WorldRef,
        kind: Str,
        owner: i32,
        target: i32,
        position: Vec3,
        velocity: Vec3,
    ) -> i32,
    /// Loaded owner id, or -1 when absent.
    pub projectile_owner: unsafe extern "C" fn(entity: EntityRef) -> i32,
    /// Vanilla freeze eligibility; false for an invalid handle.
    pub can_freeze: unsafe extern "C" fn(entity: EntityRef) -> bool,
    /// The shulker bullet's loaded target id, or -1 when absent or not a shulker bullet.
    pub shulker_bullet_target: unsafe extern "C" fn(entity: EntityRef) -> i32,
    /// Read a nonempty player inventory slot's namespaced item ID (0..=40).
    pub player_inventory_item:
        unsafe extern "C" fn(entity: EntityRef, slot: u32, out: Sink) -> bool,
    /// Read the same slot as Java named-root stack NBT. False for empty/invalid slots.
    pub player_inventory_stack:
        unsafe extern "C" fn(entity: EntityRef, slot: u32, out: Sink) -> bool,
    /// Whether this player is fall-flying.
    pub player_fall_flying: unsafe extern "C" fn(entity: EntityRef) -> bool,
    /// Start or stop mod-controlled fall-flying, independent of elytra equipment.
    pub set_player_fall_flying: unsafe extern "C" fn(entity: EntityRef, flying: bool) -> bool,
    /// Ask the companion to apply vanilla firework-style acceleration for a number of ticks.
    pub player_flight_boost: unsafe extern "C" fn(entity: EntityRef, ticks: u32) -> bool,
    /// Authoritative selected hotbar slot (0..=8), or -1 for nonplayers.
    pub player_selected_slot: unsafe extern "C" fn(entity: EntityRef) -> i32,
    /// Check native collision (including world border) at the translated bounding box.
    pub can_move_by: unsafe extern "C" fn(entity: EntityRef, delta: Vec3) -> bool,
    /// Test item cooldown; if ready, optionally start it for ticks > 0.
    pub player_item_cooldown:
        unsafe extern "C" fn(entity: EntityRef, item: Str, ticks: u32) -> bool,
    pub player_damage_held_item: unsafe extern "C" fn(entity: EntityRef, amount: u32) -> bool,
    pub player_reset_attack: unsafe extern "C" fn(entity: EntityRef) -> bool,
    /// Whether a living entity may be selected as an attack target.
    pub is_attackable: unsafe extern "C" fn(entity: EntityRef) -> bool,
    /// Broadcast a Java entity event byte to tracking clients and the entity itself.
    pub broadcast_event: unsafe extern "C" fn(entity: EntityRef, event: u8) -> bool,
    /// Remove every active effect from a living entity; false if none were removed.
    pub remove_all_effects: unsafe extern "C" fn(entity: EntityRef) -> bool,
    /// Set a custom name from a JSON text component; false for invalid input.
    pub set_custom_name: unsafe extern "C" fn(entity: EntityRef, json: Str) -> bool,
    /// Player fall distance and whether ordinary falling is possible.
    pub player_fall_state:
        unsafe extern "C" fn(entity: EntityRef, out: *mut PlayerFallState) -> bool,
    /// Observe recent vanilla game events near a mod mob. Returns the latest event cursor.
    pub game_events: unsafe extern "C" fn(
        world: WorldRef,
        mob: EntityRef,
        radius: f64,
        after: u64,
        context: *mut c_void,
        visit: GameEventVisit,
    ) -> u64,
    /// Observe a permanently destroyed dropped stack; not pickup or chunk unload.
    pub on_item_destroyed: unsafe extern "C" fn(reg: Reg, callback: ItemDestroyedFn) -> i32,
    /// Register native dimensions and collision policy for an already staged mob type.
    pub mob_geometry: unsafe extern "C" fn(
        reg: Reg,
        kind: Str,
        width: f32,
        height: f32,
        eyes: f32,
        immovable: bool,
        pass_through: Str,
    ) -> i32,
    /// Check a registered mob's adult bounding box at a proposed feet position.
    pub mob_spawn_clear: unsafe extern "C" fn(world: WorldRef, kind: Str, position: Vec3) -> bool,
    /// Current native eye height, or NaN for an invalid entity.
    pub eye_height: unsafe extern "C" fn(entity: EntityRef) -> f64,
    /// Visit a loaded entity and its actual dimension without loading chunks.
    pub with_entity_uuid: unsafe extern "C" fn(
        WorldRef,
        *const [u8; 16],
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, WorldRef, EntityRef),
    ) -> bool,
    /// Replace the raw amount of the current pre-mitigation mob hurt callback.
    pub set_incoming_damage: unsafe extern "C" fn(amount: f32) -> bool,
    /// Test a proposed absolute collision box and require its anchor chunk loaded.
    pub collision_box_clear:
        unsafe extern "C" fn(entity: EntityRef, anchor: Vec3, min: Vec3, max: Vec3) -> bool,
    /// Set a mob's pitch in degrees, clamped to [-90, 90].
    pub set_pitch: unsafe extern "C" fn(EntityRef, f32) -> bool,
    /// Read the signed air supply of a living entity into out.
    pub air_supply: unsafe extern "C" fn(EntityRef, *mut i32) -> bool,
    /// Set a living entity's signed air supply.
    pub set_air_supply: unsafe extern "C" fn(EntityRef, i32) -> bool,
    /// Snapshot the mob's native path navigation state.
    pub navigation_state: unsafe extern "C" fn(EntityRef, *mut NavigationState) -> bool,
    /// Identify native projectiles even when they have no loaded owner.
    pub is_projectile: unsafe extern "C" fn(entity: EntityRef) -> bool,
    /// Register an observer for accepted living hits after native damage is applied.
    pub on_damage_accepted:
        unsafe extern "C" fn(reg: Reg, kind: Str, callback: DamageAcceptedFn) -> i32,
    pub drop_damage_loot:
        unsafe extern "C" fn(entity: EntityRef, table: Str, damage_type: Str) -> bool,
    pub previous_position: unsafe extern "C" fn(entity: EntityRef, out: *mut Vec3) -> bool,
    pub on_damage_observed:
        unsafe extern "C" fn(reg: Reg, kind: Str, callback: DamageObservedFn) -> i32,
    /// Observe a native living hit returning false, with the original source.
    pub on_damage_rejected:
        unsafe extern "C" fn(reg: Reg, kind: Str, callback: DamageRejectedFn) -> i32,
    /// Native visibility, projectile classification and previous-tick position.
    pub perception_state: unsafe extern "C" fn(EntityRef, *mut EntityPerceptionState) -> bool,
    /// Native body water contact (bit 0), underwater including eye immersion (bit 1),
    /// and body lava contact (bit 2). Negative for an invalid entity.
    pub water_contact: unsafe extern "C" fn(EntityRef) -> i32,
    /// Veto native item damage, age despawn or void removal before mutation.
    pub on_item_loss: unsafe extern "C" fn(Reg, ItemLossFn) -> i32,
    /// Read a player's native burning, sprinting and active block destruction flags.
    /// False for a non-player or null handle/output.
    pub player_activity: unsafe extern "C" fn(EntityRef, *mut PlayerActivity) -> bool,
    /// True skips both explosion damage and knockback for the dropped stack.
    pub on_item_explosion_immunity: unsafe extern "C" fn(Reg, ItemExplosionImmunityFn) -> i32,
    /// Native horizontal collision flag: 1 true, 0 false, -1 unknown.
    pub entity_horizontal_collision: unsafe extern "C" fn(EntityRef) -> i32,
    /// Native suffocating wall overlap: 1 true, 0 false, -1 unknown.
    pub entity_in_wall: unsafe extern "C" fn(EntityRef) -> i32,
    /// Same-world mounted teleport with a companion snap and optional portal trail.
    /// Calls the borrowed callback after vehicle sync, with the vehicle's silent flag.
    pub teleport_with_passengers: unsafe extern "C" fn(
        EntityRef,
        Vec3,
        u8,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, bool),
    ) -> bool,
    /// Atomically discard a saved root entity and credit a registered archive.
    /// The pure planner receives the complete saved entity NBT and emits one
    /// replacement archive value at sink key zero.
    pub discard_journaled: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        u64,
        bool,
        Str,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, Str, Sink) -> bool,
    ) -> bool,
    /// Journal an exact custom compound replacement with a registered archive replacement.
    pub compare_data_archive: unsafe extern "C" fn(EntityRef, Str, Str, Str, u64, Str, Str) -> bool,
    /// Native entity type arthropod tag: 1 true, 0 false, -1 unavailable.
    pub is_arthropod: unsafe extern "C" fn(EntityRef) -> i32,
    /// Copy the live display name as plain UTF-8 to sink key zero.
    pub display_name: unsafe extern "C" fn(EntityRef, Sink) -> bool,
    /// Vanilla ON_GROUND placement for a vanilla entity type at a loaded position.
    pub on_ground_spawn_position: unsafe extern "C" fn(WorldRef, Str, Pos) -> bool,
    /// Discard loaded, non-pickup native arrows/tridents grounded longer than the threshold.
    pub clean_grounded_arrows: unsafe extern "C" fn(WorldRef, u32) -> usize,
    /// Register one global policy per mod for resetting the living entity's hurt cooldown.
    pub on_hurt_cooldown: unsafe extern "C" fn(Reg, HurtCooldownFn) -> i32,
    /// Discard a vanilla villager and release home/meeting POIs and optionally its job site.
    pub discard_villager: unsafe extern "C" fn(EntityRef, bool) -> bool,
    /// A burning dropped item matching the native raid captain banner, including count and components.
    pub burning_raid_banner: unsafe extern "C" fn(EntityRef) -> bool,
    /// Native hit selection eligibility, including nonliving entities; excludes spectators.
    pub is_pickable: unsafe extern "C" fn(EntityRef) -> bool,
    /// Live numeric permission level (0 through 4), or -1 if unavailable.
    pub player_permission_level: unsafe extern "C" fn(player: PlayerRef) -> i32,
    /// Operator-list membership (1 or 0), or -1 if unavailable.
    pub player_is_listed_operator: unsafe extern "C" fn(player: PlayerRef) -> i32,
    /// Resolve a named permission against live grants, defaults and permission hooks.
    /// Returns 1 when allowed, 0 when denied, or -1 if the query is unavailable.
    pub player_has_named_permission: unsafe extern "C" fn(player: PlayerRef, name: Str) -> i32,
    /// Native vertical collision flag: 1 true, 0 false, -1 unknown.
    pub entity_vertical_collision: unsafe extern "C" fn(EntityRef) -> i32,
    /// Read-only sweep along current motion with a borrowed entity filter.
    /// Returns 0 miss, 1 block (position and face), 2 entity (ID), -1 invalid.
    pub trace_motion: unsafe extern "C" fn(
        EntityRef,
        *const c_void,
        ProjectileFilter,
        *mut Pos,
        *mut u8,
        *mut i32,
    ) -> i32,
    /// Direct rider occupying the stable seat index, or -1 when vacant or unavailable.
    pub seat_occupant: unsafe extern "C" fn(EntityRef, usize) -> i32,
    /// The vehicle's native controlling passenger, or -1 when absent.
    pub controlling_passenger: unsafe extern "C" fn(EntityRef) -> i32,
    /// Native Animal class of the carrier. -1 when unavailable.
    pub is_animal: unsafe extern "C" fn(EntityRef) -> i32,
    /// Native Enemy classification of the carrier. -1 when unavailable.
    pub is_enemy: unsafe extern "C" fn(EntityRef) -> i32,
    /// Actual crouching pose, independent of sneak input. -1 when unavailable.
    pub is_crouching: unsafe extern "C" fn(EntityRef) -> i32,
    /// Draw from the entity's current world's gameplay stream. Returns -1 for invalid inputs.
    pub world_random_int: unsafe extern "C" fn(entity: EntityRef, bound: i32) -> i32,
    /// Draw from the entity's native combat stream. -1 for an invalid bound/handle.
    pub combat_random_int: unsafe extern "C" fn(EntityRef, i32) -> i32,
    /// Native [0, 1) draw. NaN for an invalid handle.
    pub combat_random_float: unsafe extern "C" fn(EntityRef) -> f32,
    /// Native standard normal draw, with cached pair. NaN for an invalid handle.
    pub combat_random_gaussian: unsafe extern "C" fn(EntityRef) -> f64,
    /// Living entity's main arm: 0 left, 1 right, -1 unavailable.
    pub dominant_arm: unsafe extern "C" fn(EntityRef) -> i32,
    /// Whether the loaded entity implements the native abstract horse class.
    pub is_equine: unsafe extern "C" fn(EntityRef) -> bool,
    /// Change equine AI and, when speed is nonnegative, clear standing/eating and set gait.
    pub equine_control: unsafe extern "C" fn(EntityRef, bool, f32) -> bool,
    /// Send the native arrow hit notification to a player who hit another player.
    pub notify_arrow_hit: unsafe extern "C" fn(EntityRef, EntityRef) -> bool,
    /// Whether the server owns the player's simulated client.
    pub is_simulated_player: unsafe extern "C" fn(EntityRef) -> bool,
    /// Detach from this exact vehicle, place at a nearby launch point and impart motion.
    pub launch_from_vehicle:
        unsafe extern "C" fn(rider: EntityRef, vehicle: EntityRef, Vec3, Vec3, u8) -> bool,
    /// A loaded item frame's supporting block, outward face and displayed stack.
    pub item_frame: unsafe extern "C" fn(EntityRef, *mut Pos, *mut u8, Sink) -> bool,
    /// Record use and apply durability damage to the player's active blocking stack.
    pub damage_blocking_item: unsafe extern "C" fn(EntityRef, u32) -> bool,
    /// Fully qualified entity carrier registry key.
    pub registry_id: unsafe extern "C" fn(EntityRef) -> Str,
    /// Read mod-owned bytes stored as a native NBT byte array.
    pub opaque_data: unsafe extern "C" fn(EntityRef, Str, Sink) -> bool,
    /// Write mod-owned bytes as a native NBT byte array. Empty removes the key.
    pub set_opaque_data: unsafe extern "C" fn(EntityRef, Str, Str) -> bool,
    /// Refresh a registered mod mob's native adult dimensions for this instance.
    pub set_mob_dimensions: unsafe extern "C" fn(EntityRef, f32, f32, f32) -> bool,
    /// Most recent native water and lava immersion depths, in blocks.
    pub fluid_depths: unsafe extern "C" fn(EntityRef, *mut [f64; 2]) -> bool,
    /// Native yaw captured with the previous position at the last movement tick.
    pub previous_yaw: unsafe extern "C" fn(EntityRef, *mut f32) -> bool,
    /// Stored native projectile owner, even while the owner entity is unloaded.
    pub projectile_owner_uuid: unsafe extern "C" fn(EntityRef, *mut [u8; 16]) -> bool,
    /// Enable or disable native movement collision for any loaded non-player mob.
    pub set_mob_collision_disabled: unsafe extern "C" fn(EntityRef, bool) -> bool,
    /// Reset a player's floating checks for server-controlled movement, without granting flight.
    pub reset_player_floating_ticks: unsafe extern "C" fn(EntityRef) -> bool,
    /// Whether any nonempty player inventory slot (0..=40) has a namespaced item ID starting with `prefix`.
    pub player_has_item_prefix: unsafe extern "C" fn(entity: EntityRef, prefix: Str) -> bool,
    /// Native fire immunity from the entity type and its registered override; -1 if unavailable.
    pub fire_immune: unsafe extern "C" fn(EntityRef) -> i32,
    /// Set a loaded player's actual look and synchronize it to their Java client.
    pub set_player_look: unsafe extern "C" fn(EntityRef, f32, f32) -> bool,
    /// Ask native equipped-glider admission without installing a mod flight lease.
    pub try_start_player_glide: unsafe extern "C" fn(EntityRef) -> bool,
    /// Native validated hit-region index for this exact hurt callback target, or -1.
    pub incoming_hit_region: unsafe extern "C" fn(EntityRef) -> i32,
    /// Attack from a loaded entity after disabling only a genuinely blocking player item.
    pub hurt_by_disabling_shield: unsafe extern "C" fn(EntityRef, i32, Str, f32, u32) -> bool,
    /// Observe native incoming living damage after immunity gates and before shield/mitigation.
    /// The callback is non-vetoing and receives the exact scoped source via MobAiV1.
    pub on_incoming_damage: unsafe extern "C" fn(Reg, DamageObservedFn) -> i32,
    /// Register juvenile proportions for an already-staged owned logical body.
    /// On success writes an opaque capability usable after registration commits.
    pub register_juvenile_geometry: unsafe extern "C" fn(Reg, Str, f32, *mut u64) -> i32,
    /// Publish a persistent -24000-age offspring of that exact registered logical body.
    pub spawn_registered_juvenile: unsafe extern "C" fn(WorldRef, u64, Vec3) -> i32,
}

#[cfg(all(test, target_pointer_width = "64"))]
#[test]
fn incoming_damage_observer_extends_entities_without_changing_existing_tail() {
    assert_eq!(
        std::mem::offset_of!(EntitiesV1, hurt_by_disabling_shield),
        1024
    );
    assert_eq!(std::mem::offset_of!(EntitiesV1, on_incoming_damage), 1032);
    assert_eq!(
        std::mem::offset_of!(EntitiesV1, register_juvenile_geometry),
        1040
    );
    assert_eq!(
        std::mem::offset_of!(EntitiesV1, spawn_registered_juvenile),
        1048
    );
    assert_eq!(std::mem::size_of::<EntitiesV1>(), 1056);
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerActivity {
    pub burning: bool,
    pub sprinting: bool,
    pub mining: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EntityPerceptionState {
    pub invisible: bool,
    pub projectile: bool,
    pub age: i32,
    pub previous: [f64; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavigationState {
    pub done: bool,
    pub path_found: bool,
    pub can_reach: bool,
    pub stuck: bool,
    pub idle: bool,
}

/// Original hit amount after pre-hit overrides, health loss and absorbed damage.
pub type DamageAcceptedFn = unsafe extern "C" fn(WorldRef, EntityRef, Str, f32, f32, f32);
pub type DamageObservedFn = unsafe extern "C" fn(WorldRef, EntityRef, Str, f32);
pub type DamageRejectedFn = unsafe extern "C" fn(WorldRef, EntityRef, Str, f32);
/// The damage message ID (not registry key); true resets the current hurt cooldown.
pub type HurtCooldownFn = unsafe extern "C" fn(WorldRef, EntityRef, Str) -> bool;

/// Saved stack NBT, and the damage-type registry key or "despawn".
pub type ItemDestroyedFn = unsafe extern "C" fn(WorldRef, Str, Str);
/// Saved stack NBT and a damage registry key, "despawn" or "void". True vetoes.
pub type ItemLossFn = unsafe extern "C" fn(WorldRef, Str, Str) -> bool;
/// Borrowed saved dropped-stack NBT. True ignores the explosion.
pub type ItemExplosionImmunityFn = unsafe extern "C" fn(WorldRef, Str) -> bool;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerFallState {
    pub distance: f32,
    pub falling: bool,
    pub movement: [f64; 3],
}

/// An event kind, position, optional source ID and UUID, source flags and world tick.
pub type GameEventVisit =
    unsafe extern "C" fn(*mut c_void, Str, Vec3, i32, *const [u8; 16], u32, i64);

pub const GAME_EVENT_SOURCE_SNEAKING: u32 = 1;
pub const GAME_EVENT_SOURCE_SILENT: u32 = 2;
pub const GAME_EVENT_SOURCE_SPECTATOR: u32 = 4;

/// A vanilla `minecraft:marker`: saved, never sent to clients.
pub const CARRIER_MARKER: u8 = 0;
/// An empty `minecraft:item_display`: saved and invisible, with its passenger seat at its own
/// position, so clients draw a rider sitting there.
pub const CARRIER_SEAT: u8 = 1;
/// The same seat with native sitting-pose transitions for domesticated riders.
pub const CARRIER_TAMEABLE_SEAT: u8 = 2;

pub const NATIVE_MINECARTS: &str = "moddedmc:native_minecarts";

/// Native rail vehicles carrying a registered variant identifier and a displayed block.
#[repr(C)]
pub struct NativeMinecartsV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, Str, Str) -> i32,
    pub place: unsafe extern "C" fn(WorldRef, EntityRef, Pos, Str, Str) -> bool,
    /// Opt in to the displayed crafting table or jukebox's native interaction.
    pub enable_block_use: unsafe extern "C" fn(Reg, Str) -> i32,
    /// Observe real native cart passage on an owned straight content rail.
    pub register_straight_rail: unsafe extern "C" fn(Reg, Str, NativeRailPassFn) -> i32,
    /// Register the owner of an exact persisted cart marker and cargo archive.
    pub register_pre_destroy: unsafe extern "C" fn(Reg, Str, u64, NativeCartPreDestroyFn) -> i32,
    /// Apply the marked owner's bounded cargo cells and archive as one transfer.
    pub settle_mounted_cells: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        Pos,
        u8,
        *const OutputCellEdit,
        usize,
        *const OutputArchiveEdit,
    ) -> bool,
    /// Install the pre-ride pickup planner for an existing cargo archive owner.
    pub register_portable: unsafe extern "C" fn(Reg, Str, Str, NativeCartPortableFn) -> i32,
    /// Use only from the portable item's genuine on-block interaction on a loaded rail.
    pub place_portable: unsafe extern "C" fn(EntityRef) -> bool,
    /// Observe a live, owned Furnace Minecart during its cargo owner's world tick.
    pub furnace_state:
        unsafe extern "C" fn(WorldRef, EntityRef, u64, *mut NativeFurnaceState) -> bool,
    /// Fund the exact low-fuel reservoir with the owner's matching archive debit.
    pub refill_furnace:
        unsafe extern "C" fn(WorldRef, EntityRef, i16, *const OutputArchiveEdit) -> bool,
    /// Observe real native cart interactions with two owned registered tools.
    pub on_cart_click: unsafe extern "C" fn(Reg, Str, Str, u64, NativeCartClickFn) -> i32,
    /// Inspect the actual rail and propulsion of a linked native cart.
    pub coupled_cart:
        unsafe extern "C" fn(WorldRef, EntityRef, u64, *mut NativeCoupledCart) -> bool,
    /// Apply a small linked-cart correction through native collision handling.
    pub move_coupled_cart: unsafe extern "C" fn(WorldRef, EntityRef, u64, Vec3) -> bool,
    /// Settle one structure only while both real marked carts are admitted.
    pub settle_mounted_pair: unsafe extern "C" fn(
        WorldRef,
        *const NativeCartPair,
        *const OutputCellEdit,
        usize,
        *const OutputArchiveEdit,
    ) -> bool,
    /// Register the rideable, chest and furnace portable chassis for one cargo owner.
    pub register_portable_family:
        unsafe extern "C" fn(Reg, Str, Str, Str, Str, NativeCartPortableFn) -> i32,
    /// Enable ordinary Dispenser use and notify the owner only after a cart is published.
    pub enable_portable_dispenser: unsafe extern "C" fn(Reg, NativePortablePlacedFn) -> i32,
    /// Apply the owner's nested storage rule and report a real committed Wrench pickup.
    pub configure_portable_survival: unsafe extern "C" fn(Reg, bool, NativePortablePickupFn) -> i32,
    /// Observe destruction of an unmarked native cart for the existing click archive owner.
    pub register_coupling_removal: unsafe extern "C" fn(Reg, u64, NativeCartPreDestroyFn) -> i32,
    /// Settle the supported loaded subset of at most two linked peers.
    /// Zero refuses; otherwise the committed peer mask plus one.
    pub settle_coupling_removal:
        unsafe extern "C" fn(WorldRef, EntityRef, *const NativeCartCouplingRemoval) -> u8,
}

/// Exact existing link archive and at most two reciprocal peer UUIDs.
/// Replacement index 0 retires peer 0, 1 retires peer 1, and 2 retires both.
#[repr(C)]
pub struct NativeCartCouplingRemoval {
    pub archive: u64,
    pub expected: Str,
    pub peers: *const [u8; 16],
    pub count: usize,
    pub replacements: [Str; 3],
}

/// Borrowed world of a successfully dispensed portable cart, not a loose fallback item.
pub type NativePortablePlacedFn = unsafe extern "C" fn(WorldRef);

/// Borrowed real player and the actual packed body after its funded pickup.
pub type NativePortablePickupFn = unsafe extern "C" fn(EntityRef, Str);

/// Two distinct borrowed native carts and their expected loaded rail cells.
#[repr(C)]
pub struct NativeCartPair {
    pub anchor_cart: EntityRef,
    pub peer: EntityRef,
    pub anchor: Pos,
    pub peer_cell: Pos,
    pub action: u8,
}

/// Native rail tangent, movement budget, and furnace propulsion for a real cart.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeCoupledCart {
    /// Zero when off rails, otherwise the rail's horizontal unit tangent.
    pub rail_axis: [f64; 3],
    pub speed: f64,
    pub has_furnace_push: bool,
}

/// Borrowed native cart click with the actual held tool and physical inventory slot.
#[repr(C)]
pub struct NativeCartClick {
    pub world: WorldRef,
    pub player: EntityRef,
    pub cart: EntityRef,
    pub item: Str,
    pub slot: u32,
    pub creative: bool,
}

/// True consumes the interaction before ordinary minecart riding or inventory access.
pub type NativeCartClickFn = unsafe extern "C" fn(*const NativeCartClick) -> bool;

/// Current fuel ticks and rail contact of an admitted, marked furnace cart.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeFurnaceState {
    pub fuel: i16,
    pub on_rail: bool,
}

/// A byte-only proposal: the host owns the player, both entities, the item and the registered key.
#[repr(C)]
pub struct NativePortableCart {
    pub placing: bool,
    pub creative: bool,
    /// Authoritative cardinal placement yaw, vanilla quarter turns (0 south, 1 west, 2 north, 3 east).
    pub facing: u8,
    pub cart: [u8; 16],
    pub dimension: Str,
    pub position: Pos,
    pub archive_present: bool,
    pub archive: Str,
    /// Empty at pickup; the physical portable item's registered data at placement.
    pub payload: Str,
}

/// Result 0 refuses; result 1 supplies the new archive (field 0) and, on pickup, the payload (1).
pub type NativeCartPortableFn = unsafe extern "C" fn(*const NativePortableCart, Sink) -> bool;
/// The marked owner's final decision before accepted ordinary native minecart removal.
pub type NativeCartPreDestroyFn = unsafe extern "C" fn(WorldRef, EntityRef) -> bool;

/// Native mounted structure budget, independent of the small generic CAS.
pub const MAX_NATIVE_CART_STRUCTURE_CELLS: usize = 2048;
/// Maximum plain loaded terrain cells in one atomic native actor takeoff.
pub const MAX_NATIVE_TERRAIN_CAPTURE_CELLS: usize = 300;
/// Separate capped physical outputs for one settled captured terrain cohort.
pub const MAX_NATIVE_TERRAIN_LANDING_DROPS: usize = 1024;
/// Furthest cell from the rail anchor on each axis. Payload cells are above it.
pub const NATIVE_CART_STRUCTURE_REACH: u32 = 16;

/// Capture nonempty cells into the already reserved native cart archive.
pub const NATIVE_CART_CAPTURE: u8 = 0;
/// Replace clear loaded cells as the native cart archive releases ownership.
pub const NATIVE_CART_PLACE: u8 = 1;
/// Release an existing mounted load in-place on its archive owner's tick.
pub const NATIVE_CART_UNHOOK: u8 = 2;

/// Read-only witness valid for queuing work on an ordinary later world tick.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NativeRailPass {
    /// Session-local identity, equal to the borrowed world's SDK `World::id()`.
    pub world: usize,
    pub pos: Pos,
    pub state: u32,
    pub incarnation: u64,
    pub cart: [u8; 16],
    pub axis: u8,
    /// Negative/zero/positive actual displacement along the rail's axis.
    pub direction: i8,
}

/// East-west straight rail axis; positive passage goes east.
pub const NATIVE_RAIL_X: u8 = 0;
/// North-south straight rail axis; positive passage goes south.
pub const NATIVE_RAIL_Z: u8 = 1;

/// Borrowed passage; copy the record if needed, with no world mutations during the callback.
pub type NativeRailPassFn = unsafe extern "C" fn(*const NativeRailPass);

/// Largest compound `EntitiesV1::set_data` accepts.
pub const MAX_ENTITY_DATA_BYTES: usize = 64 << 10;
/// Longest `EntitiesV1::data` key.
pub const MAX_ENTITY_DATA_KEY: usize = 64;
/// Largest `restore_block_entity` input, vanilla's 2 MiB network NBT budget.
pub const MAX_BLOCK_ENTITY_BYTES: usize = 2 << 20;

/// Size of the entities table before `id` was appended.
pub const ENTITIES_V1_BASE_SIZE: usize = std::mem::offset_of!(EntitiesV1, id);

pub const ENTITY_ALIVE: u32 = 1;
pub const ENTITY_SNEAKING: u32 = 2;
pub const ENTITY_FLYING: u32 = 4;
/// A vanilla `HangingEntity`: a painting or an item frame.
pub const ENTITY_HANGING: u32 = 8;
/// Vanilla `getPistonPushReaction()` is `IGNORE_ENTITY`: markers, displays, interactions, area
/// effect clouds, ominous item spawners and marker armor stands.
pub const ENTITY_PUSH_IGNORED: u32 = 16;
/// Vanilla `Entity.noPhysics`. Hosts set it only with `EntitiesExtension::Carriers`.
pub const ENTITY_NO_PHYSICS: u32 = 32;
/// The entity rides another one. Hosts set it only with `EntitiesExtension::Carriers`.
pub const ENTITY_PASSENGER: u32 = 64;
/// Native water contact. Hosts set it with `EntitiesExtension::PlayerFlight`.
pub const ENTITY_IN_WATER: u32 = 128;
/// Native climbable contact. Hosts set it with `EntitiesExtension::PlayerFlight`.
pub const ENTITY_ON_CLIMBABLE: u32 = 256;
/// A living entity actively blocking with an item, after its blocking delay.
pub const ENTITY_BLOCKING: u32 = 512;
/// A mob whose native attacking flag is set.
pub const ENTITY_AGGRESSIVE: u32 = 1024;
/// The native entity can be pushed by other entities.
pub const ENTITY_PUSHABLE: u32 = 2048;
/// The entity is not a living entity (e.g., item, XP orb, projectile, display, marker).
pub const ENTITY_NON_LIVING: u32 = 4096;
/// The entity is a player.
pub const ENTITY_IS_PLAYER: u32 = 8192;
/// A non-player living entity whose equipment map is empty (no held items or worn armor).
pub const ENTITY_NO_EQUIPMENT: u32 = 16384;
/// A non-player living entity whose equipment contains no non-vanilla (modded) items.
pub const ENTITY_NO_MOD_EQUIPMENT: u32 = 32768;
/// A live vanilla zombie villager ready to begin curing (weak and not already
/// converting). Older hosts leave the bit clear; this check never starts a cure.
pub const ENTITY_ZOMBIE_CURE_READY: u32 = 1 << 16;
/// A live native non-player living entity in its own burning state.
pub const ENTITY_NONPLAYER_BURNING: u32 = 1 << 17;
/// A live native non-player living entity in its own sprinting state.
pub const ENTITY_NONPLAYER_SPRINTING: u32 = 1 << 18;

pub const INTERACTION: &str = "moddedmc:interaction";

pub const TIMED_USE_ANIMATION: &str = "moddedmc:timed_use_animation";
pub const TIMED_USE_EAT: u8 = 0;
pub const TIMED_USE_BOW: u8 = 1;

/// Client-only timed-use presentation for an owned registered item.
/// The server's existing use callback still supplies its timer and result.
#[repr(C)]
pub struct TimedUseAnimationV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, Str, u16, u8) -> i32,
}
const _: () = {
    assert!(std::mem::offset_of!(TimedUseAnimationV1, register) == size_of::<usize>());
    assert!(size_of::<TimedUseAnimationV1>() == 2 * size_of::<usize>());
};

/// The player's held stack, borrowed for one callback.
pub type StackRef = *mut c_void;

pub const USE_PASS: i32 = 0;
pub const USE_SUCCESS: i32 = 1;
pub const USE_CONSUME: i32 = 2;
pub const USE_FAIL: i32 = 3;
/// Only for pre-use-on-block callbacks: skip the clicked block's interaction.
pub const USE_SKIP_BLOCK_USE: i32 = 5;

/// Vanilla `UseOnContext` for one of the mod's items.
#[repr(C)]
pub struct UseOnBlock {
    /// The held content item's id.
    pub item: Str,
    pub position: Pos,
    /// Vanilla directions in order down, up, north, south, west, east.
    pub face: u8,
    /// Hit point inside the clicked block, each axis 0 to 1.
    pub hit: [f32; 3],
    pub sneaking: bool,
    pub creative: bool,
}

/// Returns a `USE_*` code. `PASS` lets the server place the item's block, if it has one.
pub type UseOnBlockFn = unsafe extern "C" fn(
    world: WorldRef,
    player: EntityRef,
    stack: StackRef,
    context: *const UseOnBlock,
) -> i32;

pub const ITEM_USE_START: u8 = 0;
pub const ITEM_USE_FINISH: u8 = 1;
pub const ITEM_USE_RELEASE: u8 = 2;
pub const ITEM_USE_TICK: u8 = 3;

pub const ITEM_USE_STOP: i32 = -2;

/// The held item and ray hit from a normal item-use action.
#[repr(C)]
pub struct ItemUseContext {
    pub item: Str,
    pub hit: [f64; 3],
    pub phase: u8,
    pub main_hand: bool,
    pub creative: bool,
}

/// Return zero to pass, -1 to handle without starting a timer, or a positive duration on START.
pub type ItemUseFn = unsafe extern "C" fn(
    world: WorldRef,
    player: EntityRef,
    stack: StackRef,
    other_hand: StackRef,
    context: *const ItemUseContext,
) -> i32;

/// Opt-in lifecycle callback, including every use tick and elapsed ticks since start.
/// Tick 1 is the first server tick after start. Only START can begin a timer.
pub type ItemUseStagesFn = unsafe extern "C" fn(
    world: WorldRef,
    player: EntityRef,
    stack: StackRef,
    other_hand: StackRef,
    context: *const ItemUseContext,
    elapsed_ticks: u16,
) -> i32;

/// Like staged item use, with full elapsed ticks and an explicit stop result.
pub type ItemUseControlFn = unsafe extern "C" fn(
    world: WorldRef,
    player: EntityRef,
    stack: StackRef,
    other_hand: StackRef,
    context: *const ItemUseContext,
    elapsed_ticks: u32,
) -> i32;

#[repr(C)]
pub struct InteractionV1 {
    pub size: usize,
    /// One callback per mod for all of its content items, staged during registration.
    pub on_use_on_block: unsafe extern "C" fn(reg: Reg, callback: UseOnBlockFn) -> i32,
    pub stack_count: unsafe extern "C" fn(stack: StackRef) -> u32,
    pub stack_shrink: unsafe extern "C" fn(stack: StackRef, count: u32),
    /// Copy the stack's mod data into `out`. Returns its length, which can exceed `capacity`,
    /// or `usize::MAX` when the stack has none.
    pub stack_data: unsafe extern "C" fn(stack: StackRef, out: *mut u8, capacity: usize) -> usize,
    /// Replace the stack's mod data, at most `MAX_STACK_DATA` bytes. Empty removes it.
    pub set_stack_data: unsafe extern "C" fn(stack: StackRef, data: *const u8, len: usize) -> bool,
    /// Vanilla `ItemCooldowns.addCooldown` for the item's cooldown group.
    pub cooldown: unsafe extern "C" fn(player: EntityRef, item: Str, ticks: u32),
    // Appended after the first release: require `InteractionExtension::BlockUse`.
    /// One callback per mod for its content blocks, staged during registration.
    pub on_use_block: unsafe extern "C" fn(reg: Reg, callback: UseBlockFn) -> i32,
    /// The stack as saved NBT (vanilla `ItemStack.CODEC`). False when it is empty.
    pub stack_read: unsafe extern "C" fn(stack: StackRef, out: Sink) -> bool,
    /// Replace the stack from saved NBT; empty clears it.
    pub stack_write: unsafe extern "C" fn(stack: StackRef, nbt: Str) -> bool,
    /// Vanilla `Inventory.placeItemBackInInventory`: add a saved stack to the player's inventory
    /// and drop what doesn't fit.
    pub give: unsafe extern "C" fn(player: EntityRef, stack: Str) -> bool,
    // Appended later: require `InteractionExtension::PlayerWillDestroy`.
    /// One callback per mod for its content blocks, staged during registration.
    pub on_player_will_destroy:
        unsafe extern "C" fn(reg: Reg, callback: PlayerWillDestroyFn) -> i32,
    // Appended later: require `InteractionExtension::Redstone`.
    /// One pair per mod for its content blocks, staged during registration.
    pub on_redstone: unsafe extern "C" fn(
        reg: Reg,
        signal: RedstoneSignalFn,
        connects: RedstoneConnectsFn,
    ) -> i32,
    /// One callback per mod, before the vanilla item behaviour. PASS continues dispatch.
    pub on_vanilla_use_on_block: unsafe extern "C" fn(reg: Reg, callback: UseOnBlockFn) -> i32,
    /// Place the current hand's block through normal player placement. The caller spends items.
    pub place_held_block: unsafe extern "C" fn(player: EntityRef, clicked: Pos, face: u8) -> bool,
    /// One callback per mod for normal uses of its content items.
    pub on_item_use: unsafe extern "C" fn(reg: Reg, callback: ItemUseFn) -> i32,
    /// Give a registered item stock-client held-use prediction for the given tick duration.
    pub item_use_animation: unsafe extern "C" fn(reg: Reg, item: Str, ticks: u16) -> i32,
    /// Show a short status message to the player in an interaction callback.
    pub action_bar: unsafe extern "C" fn(player: EntityRef, text: Str),
    // Appended later: require `InteractionExtension::MobUse`.
    /// During registration: vanilla `Mob.mobInteract` for a mod mob type (`moddedmc:mobs`) or vanilla villager,
    /// one callback per type. A result other than `USE_PASS` ends the click there.
    pub on_use_mob: unsafe extern "C" fn(reg: Reg, kind: Str, callback: UseMobFn) -> i32,
    /// During registration: one direct melee modifier for the mod's content items.
    pub on_melee_damage: unsafe extern "C" fn(reg: Reg, callback: MeleeDamageFn) -> i32,
    /// One Item.use callback per mod, staged during registration.
    pub on_use_item: unsafe extern "C" fn(reg: Reg, callback: UseItemFn) -> i32,
    pub on_player_placed: unsafe extern "C" fn(reg: Reg, callback: PlayerPlacedFn) -> i32,
    /// Vanilla Player.causeFoodExhaustion.
    pub add_exhaustion: unsafe extern "C" fn(player: EntityRef, amount: f32),
    /// Read the player's actual sneaking state during an immediate item callback.
    pub player_sneaking: unsafe extern "C" fn(player: EntityRef) -> bool,
    /// Replace mod data and lodestone tracker on the callback's borrowed stack.
    /// An empty dimension clears the target. Does not acquire player inventory locks.
    pub stack_set_lodestone:
        unsafe extern "C" fn(stack: StackRef, data: Str, dimension: Str, pos: Pos) -> bool,
    /// Observe the stack a player takes from a brewing stand bottle slot.
    pub on_brewed_potion: unsafe extern "C" fn(reg: Reg, callback: BrewedPotionFn) -> i32,
    /// One callback per mod for its content items, before the clicked block's interaction.
    /// PASS leaves normal block and item dispatch intact. USE_SKIP_BLOCK_USE
    /// skips the clicked block's interaction and continues normal item use.
    pub on_pre_use_on_block: unsafe extern "C" fn(reg: Reg, callback: UseOnBlockFn) -> i32,
    /// After a player successfully removes one of the mod's blocks; state is the old state.
    pub on_player_destroyed: unsafe extern "C" fn(reg: Reg, callback: PlayerWillDestroyFn) -> i32,
    /// Right-click on this mod's registered native actor, before its legacy Used event.
    pub on_use_actor: unsafe extern "C" fn(reg: Reg, callback: UseMobFn) -> i32,
    /// Before a player places or destroys one of this mod's native blocks.
    pub on_player_block_permission:
        unsafe extern "C" fn(reg: Reg, callback: PlayerBlockPermissionFn) -> i32,
    /// Before bone meal growth on vanilla blocks or the registering mod's blocks. True spends one item.
    pub on_bonemeal: unsafe extern "C" fn(reg: Reg, callback: BonemealFn) -> i32,
    /// Observe a player's start-dig action before the held tool is evaluated.
    pub on_pre_mine: unsafe extern "C" fn(reg: Reg, callback: PreMineFn) -> i32,
    /// Observe a direct player attack before the held weapon is evaluated.
    pub on_pre_attack: unsafe extern "C" fn(reg: Reg, callback: PreAttackFn) -> i32,
    /// Durable exact compare of the active block-use hand and clicked custom block entity.
    /// Only valid during useItemOn; empty stack bytes represent an empty hand.
    pub compare_hand_block: unsafe extern "C" fn(
        player: EntityRef,
        stack: StackRef,
        expected: Str,
        replacement: Str,
        cell: *const ContentEntityEdit,
    ) -> bool,
    /// Durable replacement of the active borrowed hand and a saved-data owner.
    pub stack_write_journaled: unsafe extern "C" fn(
        world: WorldRef,
        player: EntityRef,
        stack: StackRef,
        expected: Str,
        replacement: Str,
        archive: *const OutputArchiveEdit,
    ) -> bool,
    /// Durable compare of the active entity-use hand and clicked entity's opaque payload.
    pub compare_hand_entity: unsafe extern "C" fn(
        player: EntityRef,
        stack: StackRef,
        target: EntityRef,
        expected: Str,
        replacement: Str,
        payload: *const ActorPayloadEdit,
    ) -> bool,
    /// Right-click with this mod's content item on a living entity, before target interaction.
    pub on_use_living: unsafe extern "C" fn(reg: Reg, callback: UseMobFn) -> i32,
    /// Successful placement of an owned block item, after decrement and before hand sync.
    pub on_block_item_placed: unsafe extern "C" fn(reg: Reg, callback: BlockItemPlacedFn) -> i32,
    /// Alternative to on_item_use; legacy callbacks never receive TICK.
    pub on_item_use_stages: unsafe extern "C" fn(reg: Reg, callback: ItemUseStagesFn) -> i32,
    /// Global Java start-dig callback. True handles the attack and prevents mining.
    pub on_block_attack_start: unsafe extern "C" fn(Reg, BlockAttackStartFn) -> i32,
    /// Global right-click on a living target, before item and target ownership dispatch.
    pub on_pre_use_living: unsafe extern "C" fn(reg: Reg, callback: UseMobFn) -> i32,
    /// Global opt-in right-click ray before native block or item use.
    pub on_pre_use_ray: unsafe extern "C" fn(Reg, PreUseRayFn) -> i32,
    /// Global player placement and destruction admission, including vanilla blocks.
    pub on_global_block_permission: unsafe extern "C" fn(Reg, GlobalBlockPermissionFn) -> i32,
    /// Filter affected explosion positions before block effects and fire.
    pub on_explosion_blocks: unsafe extern "C" fn(Reg, ExplosionBlocksFn) -> i32,
    pub on_item_use_control: unsafe extern "C" fn(Reg, ItemUseControlFn) -> i32,
    /// Journal replacement of a clicked custom block and its entity with the borrowed hand.
    pub compare_hand_block_state: unsafe extern "C" fn(
        player: EntityRef,
        stack: StackRef,
        expected: Str,
        replacement: Str,
        cell: *const ContentEntityEdit,
        destination: u32,
    ) -> bool,
    /// Observe actual player recipe result takes after the native screen unlocks.
    pub on_recipe_taken: unsafe extern "C" fn(Reg, RecipeTakenFn) -> i32,
    /// Supply additional cell resistance once before explosion rays are traced.
    pub on_explosion_resistance: unsafe extern "C" fn(Reg, ExplosionResistanceFn) -> i32,
    /// Read-only crafting/smithing admission for each nonempty input and the result.
    pub on_recipe_permission: unsafe extern "C" fn(Reg, RecipePermissionFn) -> i32,
    /// Observe the actual spawned item when a crafting or smithing result is thrown.
    pub on_recipe_dropped: unsafe extern "C" fn(Reg, RecipeDroppedFn) -> i32,
    /// Start timed use of the borrowed held stack from a content block interaction.
    pub start_held_block_use: unsafe extern "C" fn(EntityRef, StackRef) -> bool,
    /// Elapsed, one-based ticks during the repeated callback, zero on direct interaction.
    pub held_block_use_ticks: unsafe extern "C" fn(StackRef) -> u32,
    /// Read-only veto of non-player placement. A null entity denotes detached placement.
    pub on_entity_block_placement: unsafe extern "C" fn(Reg, EntityBlockPlacementFn) -> i32,
    /// Intercept drops from a committed player break for a specific tool item.
    pub on_player_mined_loot: unsafe extern "C" fn(Reg, Str, PlayerMinedLootFn) -> i32,
    /// Journal removal of the clicked mob and creation of a single stack in an empty main slot.
    pub capture_mob:
        unsafe extern "C" fn(EntityRef, StackRef, EntityRef, *mut c_void, CaptureMobFn) -> bool,
    /// Exchange one exact held item at an unchanged, accessible target.
    pub exchange_at_use_ray:
        unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32, bool, Str, Str) -> bool,
    /// Journal capture of a visible live mob in the player's entity reach.
    pub capture_target_mob:
        unsafe extern "C" fn(EntityRef, EntityRef, *mut c_void, CaptureMobFn) -> bool,
    /// Publish a saved mob and debit one item from the borrowed physical hand.
    pub restore_held_mob: unsafe extern "C" fn(EntityRef, StackRef, Str, Str, Vec3) -> bool,
    /// The physical side of an active block-use hand: -1 unavailable, 0 left, 1 right.
    pub block_use_hand_side: unsafe extern "C" fn(StackRef) -> i32,
    /// Block use requires the world border and normally spawn protection admission.
    pub block_use_allowed: unsafe extern "C" fn(WorldRef, EntityRef, Pos, bool) -> bool,
    /// Relative hit and native target facing of this authenticated interact-at callback only.
    pub entity_use_hit: unsafe extern "C" fn(EntityRef, StackRef, *mut EntityUseHit) -> bool,
    /// Read-only admission for direct player attacks and native arm swings.
    pub on_player_melee_action: unsafe extern "C" fn(Reg, PlayerMeleeActionFn) -> i32,
    /// Pay one item from the authenticated use ray for one cell and an optional
    /// dropped stack at the native point of contact, then emit plant growth.
    pub settle_growth_at_use_ray:
        unsafe extern "C" fn(WorldRef, EntityRef, *const UseRayGrowth) -> bool,
    /// An owned held item can opt into the ordinary Java entity packet's block-range fallback.
    /// Only a failed vanilla range check may fall back; native target validation is unchanged.
    pub register_entity_reach_from_blocks: unsafe extern "C" fn(Reg, Str) -> i32,
}

/// A paid physical-hand growth attempt on the active native use ray.
#[repr(C)]
pub struct UseRayGrowth {
    pub state: u32,
    pub replacement_state: u32,
    pub expected_hand: Str,
    /// Empty when growth replaces the cell without dropping an item, or the
    /// released duplication roll accepts the action without an output.
    pub output: Str,
}

pub const HOTBAR_PLACEMENT: &str = "moddedmc:hotbar_placement";

/// Native block placement from a hotbar slot during an admitted item click.
#[repr(C)]
pub struct HotbarPlacementV1 {
    pub size: usize,
    /// The item has a native block placement.
    pub is_block_item: unsafe extern "C" fn(Str) -> bool,
    /// Use the active item click to place a block from a different hotbar slot.
    pub place: unsafe extern "C" fn(EntityRef, StackRef, *const HotbarPlacementEdit) -> bool,
}

/// Exact source and active-hand stack preimages and replacement for placement.
#[repr(C)]
pub struct HotbarPlacementEdit {
    pub source_slot: u32,
    pub source_expected: Str,
    pub hand_expected: Str,
    pub hand_replacement: Str,
}

pub const STORED_ITEM_PLACEMENT: &str = "moddedmc:stored_item_placement";
pub const MAX_STORED_PLACEMENTS: usize = 256;

/// Native placements from an item held inside the active hand stack.
#[repr(C)]
pub struct StoredItemPlacementV1 {
    pub size: usize,
    pub place: unsafe extern "C" fn(EntityRef, StackRef, *const StoredItemPlacement) -> usize,
    pub insert:
        unsafe extern "C" fn(EntityRef, StackRef, u8, Str, *const StoredItemInsert, usize) -> usize,
}

/// One checked destination slot and the resulting hand if the entire offer fits.
#[repr(C)]
pub struct StoredItemInsert {
    pub slot: u32,
    pub expected: Str,
    pub offered: Str,
    pub hand_after: Str,
}

/// Clicked positions in attempt order, and hand images indexed by successful placements.
#[repr(C)]
pub struct StoredItemPlacement {
    pub source: Str,
    pub hand_expected: Str,
    pub positions: *const Pos,
    pub position_count: usize,
    pub hand_after: *const Str,
    pub hand_count: usize,
}

#[test]
fn stored_item_placement_v1_layout() {
    assert_eq!(std::mem::offset_of!(StoredItemPlacementV1, size), 0);
    assert_eq!(std::mem::offset_of!(StoredItemPlacementV1, place), 8);
    assert_eq!(std::mem::offset_of!(StoredItemPlacementV1, insert), 16);
    assert_eq!(std::mem::size_of::<StoredItemPlacementV1>(), 24);
    assert_eq!(std::mem::offset_of!(StoredItemInsert, slot), 0);
    assert_eq!(std::mem::offset_of!(StoredItemInsert, expected), 8);
    assert_eq!(std::mem::offset_of!(StoredItemInsert, offered), 24);
    assert_eq!(std::mem::offset_of!(StoredItemInsert, hand_after), 40);
    assert_eq!(std::mem::size_of::<StoredItemInsert>(), 56);
    assert_eq!(std::mem::offset_of!(StoredItemPlacement, source), 0);
    assert_eq!(std::mem::offset_of!(StoredItemPlacement, hand_expected), 16);
    assert_eq!(std::mem::offset_of!(StoredItemPlacement, positions), 32);
    assert_eq!(
        std::mem::offset_of!(StoredItemPlacement, position_count),
        40
    );
    assert_eq!(std::mem::offset_of!(StoredItemPlacement, hand_after), 48);
    assert_eq!(std::mem::offset_of!(StoredItemPlacement, hand_count), 56);
    assert_eq!(std::mem::size_of::<StoredItemPlacement>(), 64);
}

/// Replace one 3 by 3 plane of identical entityless owned states during a real block use.
pub const HELD_FACE_PATTERN: &str = "moddedmc:held_face_pattern";

/// One destination of a bounded face-aligned replacement.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FacePatternCell {
    pub position: Pos,
    pub state: u32,
}

/// Atomically pay the current held item and replace the actual clicked plane.
#[repr(C)]
pub struct HeldFacePatternV1 {
    pub size: usize,
    /// Exactly nine destination states on the plane centered on the actual clicked face.
    /// The active hand is debited by one on success (unchanged in Creative).
    pub replace: unsafe extern "C" fn(EntityRef, StackRef, *const [FacePatternCell; 9]) -> bool,
}

pub const HELD_MAP_WAYPOINT: &str = "moddedmc:held_map_waypoint";

/// Toggle one waypoint on the real filled map used at an owned block.
#[repr(C)]
pub struct HeldMapWaypointV1 {
    pub size: usize,
    /// Active player, hand, position to draw the marker, owner-local sprite key, and plain caption.
    pub toggle: unsafe extern "C" fn(EntityRef, StackRef, Pos, Str, Str) -> bool,
}

pub mod map_waypoint_source {
    pub const UNAVAILABLE: u8 = 0;
    pub const MISSING: u8 = 1;
    pub const PRESENT: u8 = 2;
}

/// Inspect the loaded source of an existing map marker. PRESENT writes an
/// anchor and its plain caption; MISSING removes it; UNAVAILABLE keeps it.
pub type MapWaypointSourceFn = unsafe extern "C" fn(WorldRef, Pos, *mut Pos, Sink) -> u8;

#[repr(C)]
/// Append owner-source refresh to native v1 when a map samples its saved target.
pub struct HeldMapWaypointV1SourceRefresh {
    pub base: HeldMapWaypointV1,
    pub register_source: unsafe extern "C" fn(Reg, Str, MapWaypointSourceFn) -> i32,
}

pub const BLOCK_REPLACEMENT_SELECTION: &str = "moddedmc:block_replacement_selection";

/// Select a held block's native placement state without performing placement.
#[repr(C)]
pub struct BlockReplacementSelectionV1 {
    pub size: usize,
    /// Active block-use hand, selector cell, clicked face and absolute hit.
    /// Returns the selected state, default entity NBT (or empty) and place
    /// sound ID. Survival is checked at the original clicked cell.
    pub select:
        unsafe extern "C" fn(EntityRef, StackRef, Pos, u8, Vec3, *mut u32, Sink, Sink) -> bool,
}

/// A guarded native plain-block selector for a loaded explicit destination.
#[repr(C)]
pub struct BlockReplacementSelectionV1Destination {
    pub base: BlockReplacementSelectionV1,
    /// Use the active hand and clicked face with an exact destination preimage.
    /// Verify the destination and survival; never change blocks or payment.
    pub select_plain_at: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const PlainBlockReplacement,
        *mut u32,
        Sink,
    ) -> bool,
}

/// Exact snapshots from the active server-clipped use ray.
#[repr(C)]
pub struct PlainBlockReplacement {
    pub position: Pos,
    pub clicked_state: u32,
    pub expected: u32,
    pub absolute_hit: Vec3,
    pub held_stack: Str,
}

const _: () = {
    assert!(
        std::mem::offset_of!(BlockReplacementSelectionV1Destination, select_plain_at)
            == size_of::<BlockReplacementSelectionV1>()
    );
    assert!(std::mem::offset_of!(BlockReplacementSelectionV1, select) == size_of::<usize>());
    assert!(size_of::<BlockReplacementSelectionV1>() == 2 * size_of::<usize>());
};

pub type RecipeTakenFn = unsafe extern "C" fn(WorldRef, EntityRef, Str);
pub type RecipePermissionFn = unsafe extern "C" fn(WorldRef, EntityRef, Str, Str) -> bool;
/// The host initializes consumed counts to zero. Return true only after
/// the matching inventory receive commits. Counts are bounded by each stack.
pub type PlayerMinedLootFn =
    unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32, Str, *const Str, *mut u8, usize) -> bool;

pub type EntityBlockPlacementFn = unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32) -> bool;

/// Encode one saved item stack (sink key zero) from the fenced native entity record.
pub type CaptureMobFn = unsafe extern "C" fn(*mut c_void, Str, Sink) -> bool;

pub type RecipeDroppedFn = unsafe extern "C" fn(WorldRef, EntityRef, EntityRef, Str);
pub type ExplosionResistanceFn = unsafe extern "C" fn(
    WorldRef,
    *mut std::ffi::c_void,
    unsafe extern "C" fn(*mut std::ffi::c_void, Pos, f32),
);

/// Borrowed synchronous, read-only placement or destruction decision.
#[repr(C)]
pub struct GlobalBlockPermissionContext {
    pub world: WorldRef,
    pub player: EntityRef,
    pub position: Pos,
    pub state: u32,
    pub placing: bool,
    pub creative: bool,
    pub sneaking: bool,
    pub creative_operator: bool,
}

/// False denies the action.
pub type GlobalBlockPermissionFn =
    unsafe extern "C" fn(*const GlobalBlockPermissionContext) -> bool;
/// Positions and admission bytes are borrowed arrays of equal length. Set bytes to zero
/// to remove positions; false denies all positions. Source may be null.
pub type ExplosionBlocksFn =
    unsafe extern "C" fn(WorldRef, EntityRef, bool, *const Pos, *mut u8, usize) -> bool;

/// True handles the click; false continues native dispatch.
pub type PreUseRayFn = unsafe extern "C" fn(*const PreUseRayContext) -> bool;

#[repr(C)]
pub struct PreUseRayContext {
    pub world: WorldRef,
    pub player: EntityRef,
    pub stack: Str,
    pub eye: [f64; 3],
    pub end: [f64; 3],
    pub reach: f64,
    pub block: Pos,
    pub face: u8,
    pub block_hit: bool,
    pub main_hand: bool,
    pub sneaking: bool,
    pub may_build: bool,
}

/// Borrowed world, player and canonical main-hand stack NBT (empty for an empty hand).
/// Face is the validated vanilla direction index. True suppresses native mining.
pub type BlockAttackStartFn = unsafe extern "C" fn(*const BlockAttackStartContext) -> bool;

/// Borrowed context for synchronous block attack dispatch.
#[repr(C)]
pub struct BlockAttackStartContext {
    pub world: WorldRef,
    pub player: EntityRef,
    pub position: Pos,
    pub state: u32,
    pub face: u8,
    pub stack: Str,
    pub sneaking: bool,
}

/// The actor is null for dispenser use. True skips vanilla growth.
pub type BonemealFn = unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32) -> bool;

/// The world, player and target are borrowed for the synchronous callbacks.
pub type PreMineFn = unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32);
pub type PreAttackFn = unsafe extern "C" fn(WorldRef, EntityRef, EntityRef);

/// The borrowed state before a direct attack or arm swing can change the player or target.
#[repr(C)]
pub struct PlayerMeleeAction {
    pub world: WorldRef,
    pub player: EntityRef,
    /// Non-null for a direct attack; null for an arm swing.
    pub target: EntityRef,
    /// Native attack recovery sampled at partial tick zero.
    pub attack_strength: f64,
    pub swing_progress: f32,
    pub main_hand: bool,
}

pub mod player_melee_action {
    pub const VANILLA: u8 = 0;
    pub const SUPPRESS: u8 = 1;
    pub const RESTART: u8 = 2;
}

pub type PlayerMeleeActionFn = unsafe extern "C" fn(*const PlayerMeleeAction) -> u8;

#[cfg(all(test, target_pointer_width = "64"))]
#[test]
fn player_melee_admission_extends_interaction_after_entity_hit() {
    assert_eq!(std::mem::offset_of!(InteractionV1, entity_use_hit), 480);
    assert_eq!(
        std::mem::offset_of!(InteractionV1, on_player_melee_action),
        488
    );
    assert_eq!(
        std::mem::offset_of!(InteractionV1, settle_growth_at_use_ray),
        496
    );
    assert_eq!(
        std::mem::offset_of!(InteractionV1, register_entity_reach_from_blocks),
        504
    );
    assert_eq!(std::mem::size_of::<InteractionV1>(), 512);
}

/// Return false to veto the action. State is the intended placement or existing destruction
/// state; the world and player are borrowed for this synchronous, read-only decision.
pub type PlayerBlockPermissionFn = unsafe extern "C" fn(
    world: WorldRef,
    player: EntityRef,
    position: Pos,
    state: u32,
    placing: bool,
    creative: bool,
    sneaking: bool,
) -> bool;

/// The item identifier and saved stack NBT are borrowed for the callback.
pub type BrewedPotionFn = unsafe extern "C" fn(WorldRef, EntityRef, Str, Str);

/// A content item used in the air, with the rotation sent for that action.
#[repr(C)]
pub struct UseItem {
    pub item: Str,
    pub yaw: f32,
    pub pitch: f32,
}

pub type PlayerPlacedFn = unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32);

/// The original stack is saved NBT; the mutable stack is the remaining hand stack.
pub type BlockItemPlacedFn =
    unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32, StackRef, Str, bool);

pub type UseItemFn = unsafe extern "C" fn(
    world: WorldRef,
    player: EntityRef,
    stack: StackRef,
    context: *const UseItem,
) -> i32;

/// Returns replacement damage before defenses. Empty `target_kind` means a vanilla entity.
pub type MeleeDamageFn = unsafe extern "C" fn(item: Str, target_kind: Str, damage: f32) -> f32;

pub const VANILLA_TARGET_MELEE: &str = "moddedmc:vanilla_target_melee";

/// Optional target-owner modifier for direct primary hits with a nonempty vanilla item.
#[repr(C)]
pub struct VanillaTargetMeleeV1 {
    pub size: usize,
    /// The kind must be a mob staged by this mod. At most one callback per kind.
    pub on_hit: unsafe extern "C" fn(reg: Reg, kind: Str, callback: MeleeDamageFn) -> i32,
}

/// Optional target-owner modifier for direct primary hits with any nonempty
/// item. Existing generic item-owner and equipment modifiers run first;
/// an already-invoked generic modifier owned by this same module is not duplicated.
pub const TARGET_PRIMARY_MELEE: &str = "moddedmc:target_primary_melee";

/// Optional target-owner modifier for direct primary hits with a nonempty item.
/// Shares the registered callback slot with the older vanilla-only interface.
#[repr(C)]
pub struct TargetPrimaryMeleeV1 {
    pub size: usize,
    /// The kind must be staged by this mod. Shares the single callback slot
    /// with the older vanilla-only interface.
    pub on_hit: unsafe extern "C" fn(reg: Reg, kind: Str, callback: MeleeDamageFn) -> i32,
}

pub const SEEDED_BLOCK_BIOME: &str = "moddedmc:seeded_block_biome";

/// Standalone capability, intentionally not an extension of BlockWorldV1.
#[repr(C)]
pub struct SeededBlockBiomeV1 {
    pub size: usize,
    /// 1=match, 0=no match, -1=unavailable. Never loads or generates a chunk.
    pub contains: unsafe extern "C" fn(WorldRef, Pos, Str) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(SeededBlockBiomeV1, size) == 0);
    assert!(std::mem::offset_of!(SeededBlockBiomeV1, contains) == size_of::<usize>());
};

/// A player right-clicking a mod mob with one hand.
#[repr(C)]
pub struct UseMob {
    pub sneaking: bool,
    pub creative: bool,
    pub main_hand: bool,
}

/// The active InteractAt hit and target facing, sampled from the native carrier.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct EntityUseHit {
    pub relative: Vec3,
    /// Native torso yaw when tracked separately from the head, otherwise the target look yaw.
    pub target_yaw: f32,
    pub target_pitch: f32,
}

/// Returns a `USE_*` code. `stack` is the stack in the hand used, possibly empty.
pub type UseMobFn = unsafe extern "C" fn(
    world: WorldRef,
    player: EntityRef,
    stack: StackRef,
    mob: EntityRef,
    context: *const UseMob,
) -> i32;

/// Vanilla `BlockState.getSignal(level, pos, direction)`, or `getDirectSignal` when `direct`, for
/// one of the mod's content blocks: 0 to 15. `direction` is vanilla's argument, in order down, up,
/// north, south, west, east.
pub type RedstoneSignalFn =
    unsafe extern "C" fn(world: WorldRef, pos: Pos, state: u32, direction: u8, direct: bool) -> u8;
/// Vanilla `isSignalSource()` together with NeoForge `canConnectRedstone(direction)` for the
/// state: whether redstone treats it as a source on that side. Pure: it gets no world.
pub type RedstoneConnectsFn = unsafe extern "C" fn(state: u32, direction: u8) -> bool;

/// Vanilla `Block.playerWillDestroy`: a player is about to break one of the mod's blocks, after
/// the break was accepted and before drops and removal. `creative` is the player's game mode.
pub type PlayerWillDestroyFn = unsafe extern "C" fn(
    world: WorldRef,
    player: EntityRef,
    position: Pos,
    state: u32,
    creative: bool,
);

/// Size of the interaction table before `on_use_block` was appended.
pub const INTERACTION_V1_BASE_SIZE: usize = std::mem::offset_of!(InteractionV1, on_use_block);

/// From `useItemOn`: try `useWithoutItem` next (vanilla `TRY_WITH_EMPTY_HAND`).
pub const USE_TRY_EMPTY_HAND: i32 = 4;

/// A player using one of the mod's content blocks.
#[repr(C)]
pub struct UseBlock {
    pub position: Pos,
    pub state: u32,
    /// Vanilla directions in order down, up, north, south, west, east.
    pub face: u8,
    /// Hit point inside the block, each axis 0 to 1.
    pub hit: [f32; 3],
    pub sneaking: bool,
    pub creative: bool,
    pub main_hand: bool,
    /// True for vanilla `useItemOn` (the held stack, possibly empty), false for `useWithoutItem`
    /// (an empty stack).
    pub with_item: bool,
}

/// Returns a `USE_*` code.
pub type UseBlockFn = unsafe extern "C" fn(
    world: WorldRef,
    player: EntityRef,
    stack: StackRef,
    context: *const UseBlock,
) -> i32;

pub const EFFECTS: &str = "moddedmc:effects";
pub const EFFECT_BREATHING: &str = "moddedmc:effect_breathing";

pub const EFFECT_PREVENTS_AIR_RECOVERY: u8 = 1;
pub const EFFECT_IMMUNE_TO_ORDINARY_CURES: u8 = 2;

/// The native signed air counter and the living entity's current breathing rules.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BreathingState {
    pub air: i32,
    pub maximum: i32,
    pub can_breathe_underwater: bool,
    pub water_breathing_effect: bool,
    pub invulnerable_player: bool,
}

/// Opt-in registered effect policies and signed native living air access.
#[repr(C)]
pub struct EffectBreathingV1 {
    pub size: usize,
    pub configure: unsafe extern "C" fn(Reg, Str, u8) -> i32,
    pub state: unsafe extern "C" fn(EntityRef, *mut BreathingState) -> bool,
    pub set_signed_air: unsafe extern "C" fn(EntityRef, i32) -> bool,
}
pub const WORLD_EXPLOSION: &str = "moddedmc:world_explosion";
pub const LIGHTNING: &str = "moddedmc:lightning";
/// Observe an actual pending lightning response for one registered vanilla species.
pub const VANILLA_LIGHTNING_VICTIM: &str = "moddedmc:vanilla_lightning_victim";

/// Synchronous world, actual struck entity, and bolt; true consumes its ordinary response.
pub type VanillaLightningVictimFn = unsafe extern "C" fn(WorldRef, EntityRef, EntityRef) -> bool;

/// Separate opt-in table for default-preserving, per-victim lightning.
#[repr(C)]
pub struct VanillaLightningVictimV1 {
    /// Byte length of this table.
    pub size: usize,
    /// Before an actual victim's vanilla response. A true result consumes only that response.
    pub register: unsafe extern "C" fn(Reg, Str, VanillaLightningVictimFn) -> i32,
}
pub const PRIVATE_MESH: &str = "moddedmc:private_mesh";
pub const WORLD_MESH: &str = "moddedmc:world_mesh";
pub const PLACEMENT_PRESENTATION: &str = "moddedmc:placement_presentation";

/// Native explosions centered in a world with no source entity.
#[repr(C)]
pub struct WorldExplosionV1 {
    pub size: usize,
    /// Run a source-free native explosion that preserves blocks.
    pub explode_keep: unsafe extern "C" fn(WorldRef, Vec3, f32) -> bool,
}

/// Additive world-blast suffix for attacks that supply their own entity effects.
#[repr(C)]
pub struct WorldExplosionV2 {
    /// Unchanged v1 source-free explosion table.
    pub base: WorldExplosionV1,
    /// Affect dry terrain with decay while passing through intact fluid, using a
    /// block stop tag. This applies no native entity damage or knockback.
    pub fluid_transparent_terrain: unsafe extern "C" fn(WorldRef, Vec3, f32, Str) -> bool,
}

/// Additive exact-cell suffix. The explosion position and power are callback
/// context, not another area blast.
#[repr(C)]
pub struct WorldExplosionV3 {
    pub base: WorldExplosionV2,
    /// Apply native destruction and the block's own explosion callback only
    /// to the given loaded expected state, with no ordinary loot or area damage.
    pub exact_cell_without_loot: unsafe extern "C" fn(WorldRef, Pos, u32, Vec3, f32) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(WorldExplosionV3, base) == 0);
    assert!(
        std::mem::offset_of!(WorldExplosionV3, exact_cell_without_loot)
            == size_of::<WorldExplosionV2>()
    );
};

/// Four textured vertices in winding order: local x, y, z, u, v.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PrivateMeshQuad {
    pub vertices: [[f32; 5]; 4],
}

/// Public mesh quad, with optional per-vertex interpolation between two light anchors.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct WorldMeshQuad {
    pub quad: PrivateMeshQuad,
    pub light_weights: [f32; 4],
}

pub const WORLD_MESH_FULLBRIGHT: u8 = 0;
pub const WORLD_MESH_VERTEX_LIGHT: u8 = 1;
pub const WORLD_MESH_ANCHOR_LIGHT: u8 = 2;
pub const WORLD_MESH_BLOCK_FULLBRIGHT: u8 = 3;
pub const WORLD_MESH_QUAD_LIGHT: u8 = 4;

/// Stable public geometry delivered to players tracking either loaded anchor.
#[repr(C)]
pub struct WorldMeshV1 {
    pub size: usize,
    /// Replace a world-scoped, namespaced mesh. Both anchors must be loaded.
    pub publish: unsafe extern "C" fn(
        WorldRef,
        Str,
        Pos,
        Pos,
        u16,
        Str,
        Vec3,
        u32,
        u8,
        *const WorldMeshQuad,
        usize,
    ) -> bool,
    /// Remove a named mesh, including when its anchors are no longer loaded.
    pub clear: unsafe extern "C" fn(WorldRef, Str) -> bool,
}

/// Tracked public geometry with one origin-relative world-light sample per quad.
#[repr(C)]
pub struct WorldMeshV2 {
    pub size: usize,
    /// Replace a mesh using the same tracking and lifetime rules as v1.
    pub publish: unsafe extern "C" fn(
        WorldRef,
        Str,
        Pos,
        Pos,
        u16,
        Str,
        Vec3,
        u32,
        *const PrivateMeshQuad,
        *const [f64; 3],
        usize,
    ) -> bool,
    pub clear: unsafe extern "C" fn(WorldRef, Str) -> bool,
}

#[repr(C)]
pub struct PrivateMeshV1 {
    pub size: usize,
    /// Replace one viewer-local mesh. TTL zero clears the named lease.
    pub show: unsafe extern "C" fn(
        WorldRef,
        i32,
        Str,
        Str,
        Vec3,
        u32,
        u8,
        bool,
        *const PrivateMeshQuad,
        usize,
    ) -> bool,
}

/// Per-viewer client animation and HUD direction for a server-authorized placement target.
#[repr(C)]
pub struct PlacementPresentationV1 {
    pub size: usize,
    /// Refresh or clear a named placement lease. Cue is 0 (disabled), 1 (triangle), or 2 (texture).
    /// Pulse selects the 2500 ms breathing opacity wave; opacity scales that wave and the activation fade.
    pub show: unsafe extern "C" fn(WorldRef, i32, Str, Vec3, u8, bool, u8, Str, f32, bool) -> bool,
}

/// Private mesh v2 flags (independent of the v1 boolean ABI).
pub const PRIVATE_MESH_FIRST_PERSON: u8 = 1;
pub const PRIVATE_MESH_WORLD_LIGHT: u8 = 2;
pub const PRIVATE_MESH_INTERPOLATE: u8 = 4;
/// Sample each strip endpoint at the midpoint of vertices 0/1 and 2/3.
/// Crossed strips with the same centerline receive identical endpoint light.
pub const PRIVATE_MESH_STRIP_LIGHT: u8 = 8;

/// Per-viewer private meshes with world lighting and continuous interpolation.
#[repr(C)]
pub struct PrivateMeshV2 {
    pub size: usize,
    /// Same bounded lease as v1, with explicit rendering flags. TTL zero clears.
    pub show: unsafe extern "C" fn(
        WorldRef,
        i32,
        Str,
        Str,
        Vec3,
        u32,
        u8,
        u8,
        *const PrivateMeshQuad,
        usize,
    ) -> bool,
}

/// Per-quad light samples for viewer-private meshes. The sample is relative to the mesh origin.
#[repr(C)]
pub struct PrivateMeshV3 {
    pub size: usize,
    /// Each quad has one sample shared by its four vertices. TTL zero clears the lease.
    pub show: unsafe extern "C" fn(
        WorldRef,
        i32,
        Str,
        Str,
        Vec3,
        u32,
        u8,
        u8,
        *const PrivateMeshQuad,
        *const [f64; 3],
        usize,
    ) -> bool,
}

pub type RodVisit = unsafe extern "C" fn(*mut c_void, Pos);
/// Marker presence is separate from its value: every u64, including zero, is valid.
pub type FirstStrikeFn = unsafe extern "C" fn(WorldRef, Vec3, bool, u64);

#[repr(C)]
pub struct LightningV1 {
    pub size: usize,
    /// Bit 0: skylight; bit 1: ceiling.
    pub dimension_flags: unsafe extern "C" fn(WorldRef) -> u8,
    /// Visit loaded lightning rod POIs within a three-dimensional radius (0..=128).
    pub rods: unsafe extern "C" fn(WorldRef, Pos, u32, *mut c_void, RodVisit) -> bool,
    /// Spawn a real bolt with the supplied origin marker.
    pub spawn: unsafe extern "C" fn(WorldRef, Vec3, u64) -> bool,
    /// Stage one first-strike observer per mod.
    pub on_first_strike: unsafe extern "C" fn(Reg, FirstStrikeFn) -> i32,
}

/// Vanilla `SoundSource` ids, in declaration order.
pub const SOUND_MASTER: u8 = 0;
pub const SOUND_RECORDS: u8 = 2;
pub const SOUND_BLOCKS: u8 = 4;
pub const SOUND_HOSTILE: u8 = 5;
pub const SOUND_NEUTRAL: u8 = 6;
pub const SOUND_PLAYERS: u8 = 7;
pub const SOUND_AMBIENT: u8 = 8;

pub const PARTICLE_SIMPLE: u32 = 0;
pub const PARTICLE_ITEM: u32 = 1;
pub const PARTICLE_BLOCK: u32 = 2;
pub const PARTICLE_DUST: u32 = 3;
pub const PARTICLE_ENTITY_EFFECT: u32 = 4;

/// Options for a parameterized particle. Only fields selected by `kind` are read.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ParticleOptions {
    pub item: Str,
    pub kind: u32,
    pub block_state: u32,
    /// Packed 0xRRGGBB for dust, or 0xAARRGGBB for entity effects.
    pub rgb: u32,
    pub scale: f32,
}

/// A mount-local camera pose while an advertised action is held.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MountedView {
    pub offset: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub forward: f32,
}

#[repr(C)]
pub struct EffectsV1 {
    pub size: usize,
    /// Vanilla `Level.playSound(null, ...)` for players in range. `sound` is a sound event id;
    /// ids outside `minecraft:` play from the resource pack. False for an unknown source.
    pub play_sound: unsafe extern "C" fn(
        world: WorldRef,
        position: Vec3,
        sound: Str,
        source: u8,
        volume: f32,
        pitch: f32,
    ) -> bool,
    /// Vanilla `ServerLevel.sendParticles` for a particle type without options. False for an
    /// unknown particle.
    pub particles: unsafe extern "C" fn(
        world: WorldRef,
        particle: Str,
        position: Vec3,
        spread: Vec3,
        speed: f32,
        count: u32,
    ) -> bool,
    /// Play a sound on an entity for its Java trackers. Removing the entity stops the sound.
    pub play_entity_sound: unsafe extern "C" fn(
        world: WorldRef,
        entity: i32,
        sound: Str,
        source: u8,
        volume: f32,
        pitch: f32,
    ) -> bool,
    /// Simple, item, block/falling_dust, or dust particles. -1 broadcasts; otherwise only
    /// the loaded player with this entity id receives the packet.
    pub particles_with_options: unsafe extern "C" fn(
        world: WorldRef,
        particle: Str,
        position: Vec3,
        spread: Vec3,
        speed: f32,
        count: u32,
        options: ParticleOptions,
        viewer: i32,
    ) -> bool,
    /// Register a mod mob's effect admission callback. False from the callback vetoes the effect.
    pub on_effect: unsafe extern "C" fn(reg: Reg, kind: Str, callback: EffectCallback) -> i32,
    /// Upsert a per-player boss bar. Title is a JSON text component, ttl is in ticks.
    pub boss_bar: unsafe extern "C" fn(
        world: WorldRef,
        player: i32,
        id: Str,
        title: Str,
        progress: f32,
        color: u8,
        style: u8,
        ttl: u32,
    ) -> bool,
    pub remove_boss_bar: unsafe extern "C" fn(world: WorldRef, player: i32, id: Str) -> bool,
    /// Refresh a per-player looping sound lease; fade rates are normalized gain per tick.
    pub loop_music: unsafe extern "C" fn(
        world: WorldRef,
        player: i32,
        key: Str,
        volume: f32,
        fade_in: f32,
        fade_out: f32,
        ttl: u32,
    ) -> bool,
    pub stop_music: unsafe extern "C" fn(world: WorldRef, player: i32, key: Str) -> bool,
    /// Set a loaded block overlay's companion animation clip (empty selects its default).
    pub block_animation: unsafe extern "C" fn(world: WorldRef, pos: Pos, clip: Str) -> bool,
    /// Start or replace a timed, optionally looping sound attached to an entity.
    pub start_entity_audio: unsafe extern "C" fn(
        world: WorldRef,
        entity: i32,
        key: Str,
        source: u8,
        volume: f32,
        pitch: f32,
        duration: u32,
        looping: bool,
    ) -> bool,
    pub stop_entity_audio: unsafe extern "C" fn(world: WorldRef, entity: i32, key: Str) -> bool,
    /// Set the vanilla carrier's silent flag, independently of explicit mod audio.
    pub set_entity_silent: unsafe extern "C" fn(world: WorldRef, entity: i32, silent: bool) -> bool,
    /// Enumerate active effect ids. Sink keys: 0 beneficial, 1 harmful, 2 neutral.
    pub active_effects: unsafe extern "C" fn(entity: EntityRef, out: Sink) -> bool,
    /// Current accumulated fall distance; NaN when the entity is not living.
    pub fall_distance: unsafe extern "C" fn(entity: EntityRef) -> f32,
    /// Refresh an overhead translated text and optional voice sound on tracking clients.
    /// Empty key or zero ttl clears the display.
    pub entity_chatter: unsafe extern "C" fn(
        world: WorldRef,
        entity: i32,
        key: Str,
        name: Str,
        sound: Str,
        ttl: u32,
    ) -> bool,
    /// Apply a vanilla effect with independent particle and inventory icon visibility.
    pub add_effect_with_flags: unsafe extern "C" fn(
        entity: EntityRef,
        effect: Str,
        duration: i32,
        amplifier: u8,
        ambient: bool,
        show_particles: bool,
        show_icon: bool,
    ) -> bool,
    /// Whether a loaded living entity currently has this vanilla effect.
    pub has_effect: unsafe extern "C" fn(entity: EntityRef, effect: Str) -> bool,
    /// Transient proximity-scaled camera translation on the source's tracking clients.
    pub camera_impulse: unsafe extern "C" fn(
        world: WorldRef,
        entity: i32,
        origin: Vec3,
        radius: f32,
        intensity: f32,
        duration: u32,
    ) -> bool,
    /// Entity-local camera tremor with a held amount or linear per-tick decay.
    pub screen_shake: unsafe extern "C" fn(
        world: WorldRef,
        entity: i32,
        radius: f32,
        intensity: f32,
        hold: u32,
        decay: f32,
    ) -> bool,
    /// Send a bounded diagnostic overlay payload to one player.
    pub debug_overlay: unsafe extern "C" fn(WorldRef, i32, Str) -> bool,
    /// True for a player who can use game-master blocks (creative, operator level 2+).
    pub debug_allowed: unsafe extern "C" fn(EntityRef) -> bool,
    /// Read the current native navigation path as a bounded JSON snapshot.
    pub debug_ground_path: unsafe extern "C" fn(EntityRef, Sink) -> bool,
    /// Read the native registered goal states without invoking their callbacks.
    pub debug_goals: unsafe extern "C" fn(EntityRef, Sink) -> bool,
    /// Vanilla experience reward for a killed mob (zero for non-mobs).
    pub mob_experience_reward: unsafe extern "C" fn(EntityRef) -> u32,
    /// Value of a live experience orb after its pickup grace period, or zero.
    pub experience_orb_value: unsafe extern "C" fn(EntityRef) -> u32,
    /// Bind native ammunition lifecycle callbacks after ArrowAmmoV1::bind.
    pub arrow_lifecycle: unsafe extern "C" fn(Reg, Str, ArrowTickFn, ArrowImpactFn) -> i32,
    /// Player echo trail: profile 0 captures motion, profile 1 uses a fixed segment.
    pub player_afterimage: unsafe extern "C" fn(
        world: WorldRef,
        entity: i32,
        profile: u8,
        origin: Vec3,
        destination: Vec3,
    ) -> bool,
    /// Source-attributed explosion with zero resistance except immune block types
    /// (identified by default state IDs), and damage immunity for listed entities.
    pub custom_explosion: unsafe extern "C" fn(
        source: EntityRef,
        position: Vec3,
        power: f32,
        destroy: bool,
        immune_states: *const u32,
        immune_count: usize,
        protected: *const i32,
        protected_count: usize,
    ) -> bool,
    /// Register a server-side status effect with native duration/attribute lifecycle.
    pub register_custom_effect: unsafe extern "C" fn(
        Reg,
        Str,
        u8,
        u32,
        *const EffectModifier,
        usize,
        CustomEffectTickFn,
    ) -> i32,
    /// Active duration (-1 infinite), amplifier and flags. False if absent.
    pub effect_instance: unsafe extern "C" fn(EntityRef, Str, *mut EffectInstance) -> bool,
    /// Emit a vanilla game event at a position, with a loaded source entity ID or -1.
    pub emit_game_event: unsafe extern "C" fn(WorldRef, Str, Vec3, i32) -> bool,
    /// Replace a staged mob's ambient, hurt, death and step sounds. Empty keys suppress.
    pub mob_sounds: unsafe extern "C" fn(Reg, Str, Str, Str, Str, Str) -> i32,
    /// A positional sound packet delivered only to the named live player.
    pub play_player_sound: unsafe extern "C" fn(EntityRef, Vec3, Str, u8, f32, f32) -> bool,
    /// Native mob explosion; source is a loaded entity ID or -1.
    pub mob_explosion: unsafe extern "C" fn(WorldRef, Vec3, f32, bool, i32) -> bool,
    /// Native scoreboard friendly-fire admission for two loaded entities.
    pub teams_allow_damage: unsafe extern "C" fn(WorldRef, i32, i32) -> bool,
    /// Test owner/vehicle clearance of an expanded projectile sweep.
    pub projectile_left_owner: unsafe extern "C" fn(WorldRef, i32, Vec3, Vec3) -> bool,
    /// True when the target may be hit given native collision and owner-group rules.
    pub projectile_can_hit: unsafe extern "C" fn(WorldRef, i32, i32, bool) -> bool,
    /// Native fire placement or lighting of a fixture at a loaded position.
    pub ignite_at: unsafe extern "C" fn(WorldRef, Pos, f32) -> bool,
    /// Consume an eligible orb of the expected XP value exactly once.
    pub absorb_experience_orb: unsafe extern "C" fn(EntityRef, u32) -> bool,
    /// Custom explosion with an independent native fire flag.
    pub custom_explosion_with_fire: unsafe extern "C" fn(
        EntityRef,
        Vec3,
        f32,
        bool,
        bool,
        *const u32,
        usize,
        *const i32,
        usize,
    ) -> bool,
    /// Spawn a vanilla lightning bolt with its visual-only flag (no damage or fire).
    pub spawn_visual_lightning: unsafe extern "C" fn(WorldRef, Vec3) -> bool,
    /// Force a resource-pack custom particle on viewers within the given radius.
    pub custom_particles: unsafe extern "C" fn(WorldRef, Str, Vec3, Vec3, f32, u32, f32) -> bool,
    /// Effective PvP permission in this world, including the server configuration.
    pub pvp_allowed: unsafe extern "C" fn(WorldRef) -> bool,
    /// PvP and scoreboard friendly-fire admission for two loaded players.
    pub can_harm_player: unsafe extern "C" fn(WorldRef, i32, i32) -> bool,
    /// Read a live orb regardless of its spawn grace period.
    pub experience_orb_snapshot:
        unsafe extern "C" fn(EntityRef, *mut ExperienceOrbSnapshot) -> bool,
    /// Debit exact XP only if the entire live snapshot still matches.
    pub debit_experience_orb: unsafe extern "C" fn(EntityRef, ExperienceOrbSnapshot, u64) -> bool,
    /// Emit a native item particle using canonical named-root saved stack NBT.
    /// Viewer -1 broadcasts; otherwise only the specified live player receives it.
    pub item_stack_particles:
        unsafe extern "C" fn(WorldRef, Str, Vec3, Vec3, f32, u32, i32) -> bool,
    /// Native source-less explosion with block drop decay and a damage type.
    pub block_explosion: unsafe extern "C" fn(WorldRef, Vec3, f32, bool, Str) -> bool,
    /// Let players carrying a custom effect use food even at full hunger.
    pub enable_full_hunger_food_use: unsafe extern "C" fn(Reg, Str) -> i32,
    /// Whether the player's world enables the natural regeneration gamerule.
    pub natural_regeneration: unsafe extern "C" fn(EntityRef) -> bool,
    /// Set a player's exhaustion to a finite nonnegative value.
    pub set_food_exhaustion: unsafe extern "C" fn(EntityRef, f32) -> bool,
    /// Give the current vanilla boat driver a short-lived acceleration factor.
    pub boat_acceleration: unsafe extern "C" fn(EntityRef, f32) -> bool,
    /// Publish a short camera pose for the player while the named action is held.
    pub mounted_view: unsafe extern "C" fn(EntityRef, Str, *const MountedView) -> bool,
    /// Play the given runtime block state's material break sound at a precise position.
    pub play_block_break_sound: unsafe extern "C" fn(WorldRef, Vec3, u32, u8, f32, f32) -> bool,
    /// Whether the effective datapack tag contains the named status effect.
    pub status_effect_in_tag: unsafe extern "C" fn(EntityRef, Str, Str) -> bool,
    /// Send one directional pack particle to this player only.
    pub private_custom_particle: unsafe extern "C" fn(EntityRef, Str, Vec3, Vec3) -> bool,
    /// Briefly allow the current mount's action to capture the player's Use gesture.
    pub offer_mounted_use: unsafe extern "C" fn(EntityRef, Str) -> bool,
    /// Check both entities' native scoreboard collision rules.
    pub teams_allow_collision: unsafe extern "C" fn(EntityRef, EntityRef) -> bool,
    /// Durably accept a large native MOB explosion under a caller-supplied UUID.
    pub queue_mob_explosion:
        unsafe extern "C" fn(WorldRef, *const [u8; 16], Vec3, f32, bool, *const [u8; 16]) -> bool,
    /// Stage independent sound overrides and a contextual hurt sound.
    pub mob_sound_profile: unsafe extern "C" fn(Reg, Str, *const MobSoundProfile) -> i32,
    /// Refresh a native boss bar associated with a live entity.
    pub tracked_boss_bar:
        unsafe extern "C" fn(WorldRef, EntityRef, Str, Str, f32, u8, u8, u8) -> bool,
    /// Configure a staged mob's alternate ambient and step sounds.
    pub alternate_mob_sounds: unsafe extern "C" fn(Reg, Str, Str, bool, u32, Str, Str) -> i32,
    /// Entity-attributed native explosion with explicit damage and no block destruction.
    pub entity_explosion_keep: unsafe extern "C" fn(EntityRef, Vec3, f32, Str) -> bool,
    /// Play the given runtime block state's material hit sound at a precise position.
    pub play_block_hit_sound: unsafe extern "C" fn(WorldRef, Vec3, u32, u8, f32, f32) -> bool,
    /// Trigger a companion animation on one of the player's held items.
    pub held_item_animation: unsafe extern "C" fn(EntityRef, Str, bool) -> bool,
    /// Configure ordinary heal admission and consumable clear-all cure immunity for a staged effect.
    pub custom_effect_policy: unsafe extern "C" fn(Reg, Str, CustomEffectHealFn, bool) -> i32,
    /// Directly set a live living entity's positive health, bypassing heal admission.
    pub set_living_health: unsafe extern "C" fn(EntityRef, f32) -> bool,
    /// Publish a cloud applying a registered effect, never loading an absent chunk.
    pub spawn_registered_cloud:
        unsafe extern "C" fn(WorldRef, Vec3, Str, *const RegisteredCloudSpec) -> bool,
    /// Direct living mob, bounded power, and a block tag that stops the rays.
    pub fluid_transparent_mob_explosion: unsafe extern "C" fn(EntityRef, f32, Str) -> bool,
    /// The same blast with one positional, Blocks-category sound in place of the generic cue.
    pub fluid_transparent_mob_explosion_sound:
        unsafe extern "C" fn(EntityRef, f32, Str, *const ExplosionSound) -> bool,
    /// Publish one native cloud with bounded timed effects and a stock particle family.
    pub spawn_registered_cloud_group: unsafe extern "C" fn(
        WorldRef,
        Vec3,
        *const RegisteredCloudGroupSpec,
        *const CloudTimedEffect,
        usize,
    ) -> bool,
}

/// A positional explosion's audio only. The pitch is
/// (1 + (random - random) * pitch_spread) * base_pitch.
#[repr(C)]
pub struct ExplosionSound {
    pub id: Str,
    pub volume: f32,
    pub base_pitch: f32,
    pub pitch_spread: f32,
}

/// Bounded lifetime, radius and timed status for one native registered-effect cloud.
#[repr(C)]
pub struct RegisteredCloudSpec {
    pub color: u32,
    pub effect_ticks: i32,
    pub lifetime: i32,
    pub radius: f32,
    pub wait: i32,
    pub reapply: i32,
    pub amplifier: u8,
}

/// Timed status in a native cloud; the ID is borrowed only during publication.
#[repr(C)]
pub struct CloudTimedEffect {
    pub id: Str,
    pub ticks: i32,
    pub amplifier: u8,
}

pub const CLOUD_PARTICLE_COLORED_EFFECT: u8 = 0;
pub const CLOUD_PARTICLE_SQUID_INK: u8 = 1;
pub const CLOUD_PARTICLE_GLOW_SQUID_INK: u8 = 2;
pub const MAX_CLOUD_EFFECTS: usize = 8;

/// One shared stock actor, lifetime, horizontal radius and reapplication interval.
#[repr(C)]
pub struct RegisteredCloudGroupSpec {
    pub color: u32,
    pub lifetime: i32,
    pub radius: f32,
    pub wait: i32,
    pub reapply: i32,
    pub particle: u8,
}

/// A null pointer with zero length inherits the carrier or ordinary hurt cue.
/// A nonnull empty key suppresses that cue. Other keys are sound resource IDs.
#[repr(C)]
pub struct MobSoundProfile {
    pub ambient: Str,
    pub hurt: Str,
    pub death: Str,
    pub step: Str,
    pub blocking_hurt: Str,
    pub voice_volume: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExperienceOrbSnapshot {
    pub value: u32,
    pub count: u32,
    pub total: u64,
}

#[repr(C)]
pub struct EffectModifier {
    pub attribute: Str,
    pub id: Str,
    pub amount: f64,
    pub operation: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct EffectInstance {
    pub duration: i32,
    pub amplifier: u8,
    pub ambient: bool,
    pub show_particles: bool,
    pub show_icon: bool,
}

pub type CustomEffectTickFn =
    unsafe extern "C" fn(WorldRef, EntityRef, Str, EffectInstance) -> bool;
pub type CustomEffectHealFn = unsafe extern "C" fn(WorldRef, EntityRef, Str, f32) -> bool;

pub type ArrowTickFn = unsafe extern "C" fn(WorldRef, EntityRef, bool);
pub type ArrowImpactFn = unsafe extern "C" fn(WorldRef, EntityRef, EntityRef) -> bool;

/// A pending mob effect, before it is stored or applied.
pub type EffectCallback = unsafe extern "C" fn(
    world: WorldRef,
    mob: EntityRef,
    effect: Str,
    duration: i32,
    amplifier: u8,
) -> bool;

pub const MAX_STACK_DATA: usize = 128 * 1024;

pub const STACK_DATA_CAPACITY: &str = "moddedmc:stack_data_capacity";

#[repr(C)]
pub struct StackDataCapacityV1 {
    pub size: usize,
    pub mod_bytes: usize,
    pub saved_stack_bytes: usize,
}

pub const ITEM_STACKS: &str = "moddedmc:item_stacks";

/// Optional finite pickup delay on a newly published item. The ordinary item table is unchanged.
pub const DELAYED_ITEM_DROP: &str = "moddedmc:delayed_item_drop";

/// Optional spawn operation for one saved ground stack with a finite pickup delay.
#[repr(C)]
pub struct DelayedItemDropV1 {
    /// Byte length of this table.
    pub size: usize,
    /// Publish a single saved stack with the supplied motion and a 0–255 tick delay.
    /// Returns the new item entity ID, or zero if validation or publication fails.
    pub spawn: unsafe extern "C" fn(WorldRef, Vec3, Vec3, Str, u8) -> i32,
}

pub const GROUND_ENTITIES: &str = "moddedmc:ground_entities";

/// Ground item and experience-orb access. IDs are resolved with Entities::with_entity.
#[repr(C)]
pub struct GroundEntitiesV1 {
    pub size: usize,
    /// Live intersecting item or XP orb IDs; returns the total before truncation.
    pub query: unsafe extern "C" fn(WorldRef, Vec3, Vec3, bool, *mut i32, usize) -> usize,
    /// Exact vanilla pickup delay, including 32767 (never pickup).
    pub pickup_delay: unsafe extern "C" fn(EntityRef, *mut i32) -> bool,
    /// Debit count from the exact saved item stack, never from a never-pickup item.
    pub take_items: unsafe extern "C" fn(EntityRef, Str, u32, bool) -> bool,
    /// Called before native void removal. True vetoes removal for this tick.
    pub on_void: unsafe extern "C" fn(Reg, GroundVoidFn) -> i32,
    /// Before the native tick of a matching item strictly below the given block Y.
    /// True consumes the entire item entity.
    pub on_tick_below: unsafe extern "C" fn(Reg, Str, i32, GroundVoidFn) -> i32,
    /// Register a pre-tick observer for a staged item below an exclusive Y limit.
    pub on_item_tick: unsafe extern "C" fn(Reg, Str, f64, GroundItemTickFn) -> i32,
}

pub type GroundVoidFn = unsafe extern "C" fn(WorldRef, EntityRef) -> bool;

/// Live world and item, item registry key, position and nullable thrower UUID.
pub type GroundItemTickFn = unsafe extern "C" fn(WorldRef, EntityRef, Str, Vec3, *const [u8; 16]);

pub const CARRIED_ITEM_TICKS: &str = "moddedmc:carried_item_ticks";

/// Observe a registered item during the server-side player inventory tick.
#[repr(C)]
pub struct CarriedItemTicksV1 {
    pub register: unsafe extern "C" fn(Reg, Str, CarriedItemTickFn) -> i32,
}

/// Borrowed world, player entity, canonical item ID, inventory slot and stack count.
pub type CarriedItemTickFn = unsafe extern "C" fn(WorldRef, EntityRef, Str, u32, u32);

/// Explicit one-level, physically worn chest container wearer effects.
pub const NESTED_WEARER_OBSERVERS: &str = "moddedmc:nested_wearer_observers";

/// The exact nested stack is an immutable saved NBT image, never a virtual
/// ordinary player slot. Only a registered item owner's observer receives it.
pub type NestedWearerObserverFn = unsafe extern "C" fn(WorldRef, EntityRef, Str, Str, u32);

/// Registers physical worn chest containers and their immutable nested wearer observers.
#[repr(C)]
pub struct NestedWearerObserversV1 {
    pub size: usize,
    pub register_observer: unsafe extern "C" fn(Reg, Str, NestedWearerObserverFn) -> i32,
    pub register_container: unsafe extern "C" fn(Reg, Str, u8) -> i32,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(NestedWearerObserversV1, register_observer) == word);
    assert!(std::mem::offset_of!(NestedWearerObserversV1, register_container) == 2 * word);
    assert!(size_of::<NestedWearerObserversV1>() == 3 * word);
};

pub const JOURNALED_GROUND_TAKE: &str = "moddedmc:journaled_ground_take";

#[repr(C)]
pub struct JournaledGroundTakeV1 {
    pub size: usize,
    /// Debit one item from the exact entity stack and credit a registered
    /// saved-data key whose current stack equals the destination preimage.
    pub take_one: unsafe extern "C" fn(EntityRef, u64, Str, Str) -> bool,
}

#[repr(C)]
pub struct JournaledGroundTakeV1Archive {
    pub base: JournaledGroundTakeV1,
    /// Debit an exact count from a saved item stack and journal the opaque
    /// archive preimage and replacement alongside the entity. The mod accounts
    /// for the credited items inside its archive.
    pub compare_archive: unsafe extern "C" fn(EntityRef, u64, Str, u32, Str, Str) -> bool,
}

#[repr(C)]
pub struct JournaledGroundTakeV1Experience {
    pub base: JournaledGroundTakeV1Archive,
    /// Debit an exact amount of experience and journal an opaque archive credit.
    /// The remainder must fit in one vanilla orb record.
    pub compare_experience:
        unsafe extern "C" fn(EntityRef, u64, ExperienceOrbSnapshot, u64, Str, Str) -> bool,
}

#[repr(C)]
pub struct JournaledGroundTakeV1Custody {
    pub base: JournaledGroundTakeV1Experience,
    /// Same fields as archive_item_transfer.snapshot_player, plus index 43
    /// containing a one-use, 16-byte live player and menu custody token.
    pub snapshot_custody: unsafe extern "C" fn(EntityRef, Sink) -> bool,
    /// Debit an orb and credit the archive only while the exact captured
    /// player inventory, cursor, selection and live menu remain current.
    pub compare_guarded_experience: unsafe extern "C" fn(
        EntityRef,
        EntityRef,
        u64,
        ExperienceOrbSnapshot,
        u64,
        Str,
        Str,
        *const [u8; 16],
    ) -> bool,
}

#[repr(C)]
pub struct JournaledGroundTakeV1ItemCustody {
    pub base: JournaledGroundTakeV1Custody,
    /// Debit an exact ground stack while the captured player custody remains current.
    pub compare_guarded_item: unsafe extern "C" fn(
        EntityRef,
        EntityRef,
        u64,
        Str,
        u32,
        Str,
        Str,
        *const [u8; 16],
    ) -> bool,
}

#[repr(C)]
pub struct JournaledGroundTakeV1Placed {
    pub base: JournaledGroundTakeV1ItemCustody,
    /// Exact ground debit, archive credit and loaded placed-storage cell compare.
    pub compare_placed_item: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const ContentEntityEdit,
        u64,
        Str,
        u32,
        Str,
        Str,
    ) -> bool,
    pub compare_placed_experience: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const ContentEntityEdit,
        u64,
        ExperienceOrbSnapshot,
        u64,
        Str,
        Str,
    ) -> bool,
}

pub const GROUND_ITEM_CELLS: &str = "moddedmc:ground_item_cells";

/// Journal an item pickup with a saved archive and a loaded group of cells.
#[repr(C)]
pub struct GroundItemCellsV1 {
    pub size: usize,
    /// Debit an exact item stack and compare an archive and 1..=8 loaded block entities.
    pub compare: unsafe extern "C" fn(
        world: WorldRef,
        entity: EntityRef,
        cells: *const ContentEntityEdit,
        cell_count: usize,
        key: u64,
        stack: Str,
        count: u32,
        expected: Str,
        replacement: Str,
    ) -> bool,
}

pub type GroundItemCellsFn = unsafe extern "C" fn(
    world: WorldRef,
    entity: EntityRef,
    cells: *const ContentEntityEdit,
    cell_count: usize,
    key: u64,
    stack: Str,
    count: u32,
    expected: Str,
    replacement: Str,
) -> bool;

/// Physical contact may also collect items with the never-pickup sentinel.
#[repr(C)]
pub struct GroundItemCellsV2 {
    pub base: GroundItemCellsV1,
    pub compare_contact: GroundItemCellsFn,
}

/// Pay one exact ground debit, pinning one real member and its unchanged canonical archive.
pub type GroundArchiveDebitFn = unsafe extern "C" fn(
    world: WorldRef,
    entity: EntityRef,
    member: *const ContentEntityEdit,
    stack: Str,
    count: u32,
    archive: *const GuardedArchiveWitness,
) -> bool;

/// An already-admitted destructive offer borrows the canonical archive without writing it.
#[repr(C)]
pub struct GroundItemCellsV3 {
    pub base: GroundItemCellsV2,
    /// The actual owned ground scan cannot consume the never-pickup sentinel remotely.
    pub debit_archive: GroundArchiveDebitFn,
    /// Physical overlap with the bound member admits the contact pickup policy.
    pub debit_contact_archive: GroundArchiveDebitFn,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(GroundItemCellsV1, size) == 0);
    assert!(std::mem::offset_of!(GroundItemCellsV1, compare) == word);
    assert!(std::mem::size_of::<GroundItemCellsV1>() == 2 * word);
    assert!(std::mem::offset_of!(GroundItemCellsV2, base) == 0);
    assert!(std::mem::offset_of!(GroundItemCellsV2, compare_contact) == 2 * word);
    assert!(std::mem::size_of::<GroundItemCellsV2>() == 3 * word);
    assert!(std::mem::offset_of!(GroundItemCellsV3, base) == 0);
    assert!(std::mem::offset_of!(GroundItemCellsV3, debit_archive) == 3 * word);
    assert!(std::mem::offset_of!(GroundItemCellsV3, debit_contact_archive) == 4 * word);
    assert!(std::mem::size_of::<GroundItemCellsV3>() == 5 * word);
};

/// Longest saved stack the host accepts.
pub const MAX_STACK_BYTES: usize = 160 * 1024;

/// Stacks cross this interface as vanilla `ItemStack.CODEC` NBT: Java named-root binary with
/// `id`, `count` and `components`.
#[repr(C)]
pub struct ItemStacksV1 {
    pub size: usize,
    /// The stack an item entity carries. False when the entity isn't an item or holds nothing.
    pub entity_stack: unsafe extern "C" fn(entity: EntityRef, out: Sink) -> bool,
    /// Replace an item entity's stack. An empty `stack` discards the entity.
    pub set_entity_stack: unsafe extern "C" fn(entity: EntityRef, stack: Str) -> bool,
    /// Vanilla `new ItemEntity(level, x, y, z, stack)`, `setDeltaMovement(motion)`,
    /// `setDefaultPickUpDelay()` and `addFreshEntity`. Returns the entity id, 0 when nothing
    /// spawned.
    pub spawn:
        unsafe extern "C" fn(world: WorldRef, position: Vec3, motion: Vec3, stack: Str) -> i32,
    /// False for a stack the host can't read.
    pub info: unsafe extern "C" fn(stack: Str, out: *mut StackInfo) -> bool,
    // Fields below were appended after the first ABI 1 release; check `size` before reading them.
    /// The stack's effective component, its patch over the item's defaults, as named-root NBT
    /// `{value: <component>}`. An empty root means the component is present but has no value
    /// (unit components, or ones Pumpkin doesn't encode yet). False when absent, for an unknown
    /// component id or an unreadable stack.
    pub component: unsafe extern "C" fn(stack: Str, component: Str, out: Sink) -> bool,
}

/// Size of the item stack table before `component` was appended.
pub const ITEM_STACKS_V1_BASE_SIZE: usize = std::mem::offset_of!(ItemStacksV1, component);

#[repr(C)]
pub struct ItemStacksV1Fuel {
    pub base: ItemStacksV1,
    /// Effective furnace fuel ticks. The sink receives the saved crafting remainder, if any.
    pub fuel: unsafe extern "C" fn(stack: Str, remainder: Sink) -> u32,
}

#[repr(C)]
pub struct ItemStacksV1MaxEnchantment {
    pub base: ItemStacksV1Fuel,
    /// Whether an applied enchantment reaches its defined maximum level.
    pub has_maxed_enchantment: unsafe extern "C" fn(stack: Str) -> bool,
}

#[repr(C)]
pub struct ItemStacksV1Damage {
    pub base: ItemStacksV1MaxEnchantment,
    /// Apply native durability damage; a successful empty output means the stack broke.
    pub damage: unsafe extern "C" fn(Str, i32, Sink) -> bool,
}

/// Read-only native stack and player predicates for inventory automation.
pub const ITEM_INSPECTION: &str = "moddedmc:item_inspection";

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FoodInfo {
    pub nutrition: i32,
    pub saturation: f32,
    pub always_edible: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HungerInfo {
    pub food: u8,
    pub saturation: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToolInfo {
    pub speed: f32,
    pub correct_for_drops: bool,
    pub requires_correct_tool: bool,
}

pub type PotionEffectVisitor = unsafe extern "C" fn(*mut c_void, Str, i32, u8);

#[repr(C)]
pub struct ItemInspectionV1 {
    pub size: usize,
    pub food: unsafe extern "C" fn(Str, *mut FoodInfo) -> bool,
    pub hunger: unsafe extern "C" fn(EntityRef, *mut HungerInfo) -> bool,
    pub tool: unsafe extern "C" fn(Str, u32, *mut ToolInfo) -> bool,
    /// Effective base potion plus custom effects in native order, unscaled.
    pub potion_effects: unsafe extern "C" fn(Str, *mut c_void, PotionEffectVisitor) -> bool,
}

#[repr(C)]
pub struct ItemInspectionV1Mending {
    pub base: ItemInspectionV1,
    /// Pure proposal: emit a repaired native stack and return the durability
    /// restored for an item with the native Mending enchantment; zero on failure.
    pub mending_repair: unsafe extern "C" fn(Str, i32, Sink) -> i32,
}

/// Item inspection with native mining rules.
#[repr(C)]
pub struct ItemInspectionV1Mining {
    pub base: ItemInspectionV1Mending,
    /// Destroy progress for the exact loaded block and stack, in live or neutral player context.
    pub mining_progress: unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32, Str, bool) -> f32,
}

#[repr(C)]
pub struct ItemStacksV1Portable {
    pub base: ItemStacksV1Damage,
    /// Attach a full saved custom block entity to its matching single block item.
    pub portable_block_entity: unsafe extern "C" fn(Str, Str, Sink) -> bool,
}

#[repr(C)]
pub struct ItemStacksV1Pickup {
    pub base: ItemStacksV1Damage,
    pub portable_block_entity: unsafe extern "C" fn(Str, Str, Sink) -> bool,
    /// UUID of the entity that threw a dropped item, if recorded.
    pub thrower: unsafe extern "C" fn(EntityRef, *mut [u8; 16]) -> bool,
    /// Atomically take one item if the entity still holds the expected saved stack.
    pub take_one: unsafe extern "C" fn(EntityRef, Str, Sink) -> bool,
}

#[repr(C)]
pub struct ItemStacksV1Match {
    pub base: ItemStacksV1Pickup,
    /// Compare effective component maps; optionally compare damage values too.
    /// Returns -1 for invalid stacks, 0 for different, 1 for equal.
    pub match_components: unsafe extern "C" fn(Str, Str, bool, bool) -> i32,
    /// Current item tag membership; -1 for an invalid stack.
    pub in_tag: unsafe extern "C" fn(Str, Str) -> i32,
    /// Live numeric registry ID of a canonical namespaced item identifier; -1 if unknown.
    pub registry_id: unsafe extern "C" fn(Str) -> i32,
    /// Canonical namespaced item identifier for a live numeric registry ID; false if unknown.
    pub registry_name: unsafe extern "C" fn(u32, Sink) -> bool,
    /// Native crafting remainder of a stack, including non-fuel ingredients.
    pub crafting_remainder: unsafe extern "C" fn(Str, Sink) -> bool,
    /// Whether the effective component map is empty, not just its serialized patch.
    /// Returns -1 for an invalid stack.
    pub components_empty: unsafe extern "C" fn(Str) -> i32,
    /// Spawn a physical item entity with optional glowing and finite extended-lifetime flags.
    /// The normal pickup delay, gravity and supplied position/motion are preserved.
    /// Returns the entity id, or 0 if validation or publication fails.
    pub spawn_with_flags: unsafe extern "C" fn(WorldRef, Vec3, Vec3, Str, u8) -> i32,
}

pub const GROUND_ARCHIVE_SPAWN: &str = "moddedmc:ground_archive_spawn";

/// Durable archive debit and deferred item entity publication.
#[repr(C)]
pub struct GroundArchiveSpawnV1 {
    pub size: usize,
    pub spawn: unsafe extern "C" fn(WorldRef, Vec3, Vec3, Str, *const OutputArchiveEdit) -> bool,
}

pub const GROUND_ITEM_OUTPUTS: &str = "moddedmc:ground_item_outputs";

#[repr(C)]
pub struct GroundItemDrop {
    pub stack: Str,
    pub motion: Vec3,
}

/// Durable replacement of a ground stack and publication of its outputs.
#[repr(C)]
pub struct GroundItemOutputsV1 {
    pub size: usize,
    pub replace: unsafe extern "C" fn(EntityRef, Str, Str, *const GroundItemDrop, usize) -> bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StackInfo {
    pub count: u32,
    /// Vanilla `ItemStack.getMaxStackSize`.
    pub max_count: u32,
    /// The item places a block (vanilla `BlockItem`).
    pub block: bool,
}

pub const DISPLAYS: &str = "moddedmc:displays";

/// Where and how an item display is drawn.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemDisplay {
    pub position: [f64; 3],
    /// XYZW unit quaternion, vanilla `Display.left_rotation`.
    pub rotation: [f32; 4],
    pub scale: f32,
    /// Vanilla `ItemDisplayContext` id: 0 none, 1 and 2 third person, 3 and 4 first person,
    /// 5 head, 6 gui, 7 ground, 8 fixed, 9 on shelf.
    pub context: u8,
    /// Ticks clients take to move to a new position, vanilla `teleport_duration`, 0 to 59.
    pub interpolation: i32,
}

/// Item displays a mod draws for things that aren't entities, such as items on a belt. They are
/// never saved; the id stops working when the display's chunk unloads.
#[repr(C)]
pub struct DisplaysV1 {
    pub size: usize,
    /// Returns the display's id, 0 when nothing spawned.
    pub spawn_item:
        unsafe extern "C" fn(world: WorldRef, stack: Str, display: *const ItemDisplay) -> i32,
    /// False when the id no longer names a live display; spawn a new one then.
    pub update: unsafe extern "C" fn(world: WorldRef, id: i32, display: *const ItemDisplay) -> bool,
    /// Replace the displayed stack.
    pub set_item: unsafe extern "C" fn(world: WorldRef, id: i32, stack: Str) -> bool,
    pub remove: unsafe extern "C" fn(world: WorldRef, id: i32),
}

pub const ITEM_DISPLAY_ALTERNATIVES: &str = "moddedmc:item_display_alternatives";

/// Alternate pose for a fixed item display when a viewer disables a preference.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemDisplayAlternative {
    /// Offset from the normal display origin in world axes.
    pub translation: [f32; 3],
    /// Replacement left rotation as an XYZW unit quaternion.
    pub rotation: [f32; 4],
    /// Replacement uniform scale.
    pub scale: f32,
    /// Replacement vanilla `ItemDisplayContext` ID.
    pub context: u8,
}

/// Encodes client display metadata on a copy of a saved item stack.
#[repr(C)]
pub struct ItemDisplayAlternativesV1 {
    pub size: usize,
    pub decorate: unsafe extern "C" fn(
        stack: Str,
        preference: Str,
        alternative: *const ItemDisplayAlternative,
        out: Sink,
    ) -> bool,
}

/// A transient text display's complete visual settings.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextDisplay {
    pub transform: BlockDisplay,
    /// Vanilla billboard: 0 fixed, 1 vertical, 2 horizontal, 3 center.
    pub billboard: u8,
    /// Vanilla text alignment: 0 center, 1 left, 2 right.
    pub alignment: u8,
    pub opacity: u8,
    /// Bit 0 shadow, bit 1 see-through, bit 2 default background.
    pub flags: u8,
    /// ARGB background, zero for transparent.
    pub background: u32,
    pub line_width: i32,
}

/// Opaque capability returned only to the spawning mod.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TextDisplayHandle(pub [u8; 16]);

#[repr(C)]
pub struct DisplaysV1Text {
    pub base: DisplaysV1,
    /// Literal UTF-8 text (at most 4096 bytes), RGB color, and visual settings.
    pub spawn_text: unsafe extern "C" fn(
        world: WorldRef,
        text: Str,
        color: u32,
        display: *const TextDisplay,
        out: *mut TextDisplayHandle,
    ) -> bool,
    pub update_text: unsafe extern "C" fn(
        world: WorldRef,
        id: TextDisplayHandle,
        display: *const TextDisplay,
    ) -> bool,
    pub set_text:
        unsafe extern "C" fn(world: WorldRef, id: TextDisplayHandle, text: Str, color: u32) -> bool,
    pub remove_text: unsafe extern "C" fn(world: WorldRef, id: TextDisplayHandle) -> bool,
}

/// Optional camera-facing orientation for a transient item display.
#[repr(C)]
pub struct DisplaysV1ItemBillboard {
    pub base: DisplaysV1Text,
    /// 0 fixed, 1 vertical, 2 horizontal, 3 center.
    pub set_item_billboard: unsafe extern "C" fn(WorldRef, i32, u8) -> bool,
}

/// Optional independent transform interpolation for transient item displays.
#[repr(C)]
pub struct DisplaysV1ItemInterpolation {
    pub base: DisplaysV1ItemBillboard,
    /// Update a live same-world display and restart its transform blend at delay zero.
    /// Duration is 0..=1200 ticks, independent of position interpolation.
    pub update_item_interpolated:
        unsafe extern "C" fn(WorldRef, i32, *const ItemDisplay, i32) -> bool,
}

/// Spawn an item display with the complete vanilla display transform.
#[repr(C)]
pub struct DisplaysV1ItemTransform {
    pub base: DisplaysV1ItemInterpolation,
    pub spawn_item_transformed: unsafe extern "C" fn(WorldRef, Str, *const BlockDisplay, u8) -> i32,
}

const _: () = {
    assert!(
        std::mem::offset_of!(DisplaysV1ItemTransform, spawn_item_transformed)
            == size_of::<DisplaysV1ItemInterpolation>()
    );
    assert!(
        std::mem::offset_of!(DisplaysV1ItemInterpolation, update_item_interpolated)
            == size_of::<DisplaysV1ItemBillboard>()
    );
    assert!(
        std::mem::offset_of!(DisplaysV1ItemBillboard, set_item_billboard)
            == size_of::<DisplaysV1Text>()
    );
    assert!(std::mem::offset_of!(DisplaysV1Text, spawn_text) == std::mem::size_of::<DisplaysV1>());
    assert!(
        std::mem::offset_of!(DisplaysV1Text, update_text)
            == std::mem::size_of::<DisplaysV1>() + std::mem::size_of::<usize>()
    );
    assert!(
        std::mem::size_of::<DisplaysV1Text>()
            == std::mem::size_of::<DisplaysV1>() + 4 * std::mem::size_of::<usize>()
    );
};

pub const CRAFTING: &str = "moddedmc:crafting";
pub const MAX_CRAFTING_SIDE: u8 = 9;
pub const MAX_CRAFTING_CHOICES: u16 = 64;

/// The engine's crafting matcher and effective crafting remainders.
#[repr(C)]
pub struct CraftingV1 {
    pub size: usize,
    /// The grid is width * height saved-stack slices in row order. Empty slices mean empty slots.
    /// Each side is 1..=MAX_CRAFTING_SIDE. On success the sink receives the saved result (key 0),
    /// a recipe id if known (key 1), and a serializer id (key 2).
    pub match_recipe: unsafe extern "C" fn(
        world: WorldRef,
        width: u8,
        height: u8,
        grid: *const Str,
        out: Sink,
    ) -> bool,
    /// The ingredient's default crafting remainder as saved stack NBT, if any.
    pub remainder: unsafe extern "C" fn(stack: Str, out: Sink) -> bool,
    /// Bounded enumeration in the exact engine order used by ordinary crafting.
    /// The callback's key is `index * 3 + field`: 0 saved result stack, 1 recipe
    /// id (if known), 2 serializer id. Each result is delivered synchronously;
    /// `index` is zero-based. The low 15 return bits are the complete number of
    /// emitted choices, bit 15 means another matching recipe existed. A zero
    /// limit, invalid grid or serialization failure returns zero. The caller
    /// must check `size` before accessing this appended function pointer.
    pub enumerate_recipes: unsafe extern "C" fn(
        world: WorldRef,
        width: u8,
        height: u8,
        grid: *const Str,
        limit: u16,
        out: Sink,
    ) -> u16,
    /// Enumerate the active player's 2x2 or 3x3 crafting grid against the
    /// current world's recipes. The return format adds bit 14 (0x4000) when a
    /// crafting menu is available, even if it has no recipe. Zero otherwise.
    /// The low 14 bits hold the number of matches; bit 15 marks truncation.
    /// Never opens a UI or mutates the player's ingredients.
    pub current_choices: unsafe extern "C" fn(player: PlayerRef, limit: u16, out: Sink) -> u16,
    /// Select an index from `current_choices` in the player's current menu.
    /// The engine pins the selection to the exact input stack snapshot,
    /// invalidates it on any input edit, and synchronizes the result slot.
    /// False leaves the menu and all inventories unchanged.
    pub select_recipe: unsafe extern "C" fn(player: PlayerRef, index: u16) -> bool,
    /// Enable stock-client right-click cycling on the crafting result slot.
    /// Append-only capability; without the Polymorph mod, normal vanilla
    /// result-click semantics remain active. Returns false if unavailable.
    pub enable_result_cycle: unsafe extern "C" fn() -> bool,
    /// Enumerate recipes for the genuine placed Crafter whose stock 3x3 menu
    /// the player currently has open. Shares current_choices' bit flags.
    /// Append-only: older hosts intentionally do not expose machine selection.
    pub current_machine_choices:
        unsafe extern "C" fn(player: PlayerRef, limit: u16, out: Sink) -> u16,
    /// Set this machine's durable recipe identity without consuming inputs.
    /// Invalid/stale grids and spectator menus fail closed.
    pub select_machine_recipe: unsafe extern "C" fn(player: PlayerRef, index: u16) -> bool,
    /// Finish one of the mod's own datapack crafting recipes, by id, after it matches.
    /// The recipe id's namespace must be the mod id. Call during `register`.
    pub finish_recipe: unsafe extern "C" fn(Reg, recipe: Str, CraftingFinishFn) -> i32,
    /// The stonecutter's results for one input stack, in the engine's recipe order. The sink's
    /// key is the zero-based index and its value the saved result stack. Returns how many were
    /// emitted, at most `limit`; zero for an empty or invalid input.
    pub stonecutting_results:
        unsafe extern "C" fn(world: WorldRef, input: Str, limit: u16, out: Sink) -> u16,
    /// The smithing table's result for a template, base and addition, as saved stack NBT (key 0).
    /// False when no transform or trim recipe applies.
    pub smithing_result: unsafe extern "C" fn(
        world: WorldRef,
        template: Str,
        base: Str,
        addition: Str,
        out: Sink,
    ) -> bool,
    /// Native cooking recipe: kind 0 smelting, 1 smoking, 2 blasting.
    /// Sink keys: 0 result NBT, 1 recipe ID, 2 LE u32 ticks, 3 LE f32 XP.
    pub cooking_recipe: unsafe extern "C" fn(WorldRef, u8, Str, Sink) -> bool,
    /// Native fuel duration for the same cooking kind; key 0 is the remainder.
    pub cooking_fuel: unsafe extern "C" fn(u8, Str, Sink) -> u32,
    /// Native anvil preview or paid transaction. Empty addition means no second input.
    /// When rename is false, preserve the input name. Otherwise name may be empty to clear it.
    /// The callback receives result, level cost, and both consumed counts. With pay=true,
    /// a true callback commits the caller's record and the host debits the player's levels.
    pub anvil: unsafe extern "C" fn(
        PlayerRef,
        Str,
        Str,
        bool,
        Str,
        bool,
        *mut c_void,
        AnvilCommitFn,
    ) -> bool,
    /// Match the live positioned grid. Keys 0, 1 and 2 match `match_recipe`.
    /// For each row-major cell i, key 3 + 2*i is repeated for each ordered
    /// ingredient alternative (registered item ID); key 4 + 2*i is remainder NBT.
    /// Optional `CRAFTING_PLACEMENT_VANILLA_SOURCE_KEY` is the original generated
    /// vanilla recipe ID for the exact winning definition; it does not replace key 1.
    /// Empty cells emit neither key. False means no match or invalid input.
    pub match_placement: unsafe extern "C" fn(WorldRef, u8, u8, *const Str, Sink) -> bool,
    /// Whether a saved stack is accepted by the live smithing recipes for role
    /// 0 (template), 1 (base), or 2 (addition). Invalid inputs return false.
    pub smithing_ingredient: unsafe extern "C" fn(WorldRef, u8, Str) -> bool,
    /// Match the unique live definition with this ID, serializer and saved result.
    /// Uses the same positioned sink as match_placement; emits nothing on failure.
    pub match_selected_placement:
        unsafe extern "C" fn(WorldRef, u8, u8, *const Str, Str, Str, Str, Sink) -> bool,
    /// Discover a live shaped/shapeless recipe for an output item ID and 1..=9
    /// candidate saved stacks (templates, not quantities). First matching
    /// candidate per ingredient wins; every distinct input item must be used.
    /// Optional serializer tag and recipe ID suffix exclude automation recipes.
    /// Keys 0..=2 are the saved result, recipe ID and serializer; key 3 contains
    /// [width, height, shaped (0/1)]. Keys 4+i contain the exact candidate bytes
    /// for cell i (empty cells emit nothing). False emits nothing.
    pub discover_recipe:
        unsafe extern "C" fn(WorldRef, Str, u8, *const Str, Str, Str, Sink) -> bool,
    /// Register a finisher for an exact non-vanilla recipe in the mod's embedded datapack.
    pub finish_packaged_recipe: unsafe extern "C" fn(Reg, Str, CraftingFinishFn) -> i32,
    /// Live server recipe admission when a menu's filter has no world handle.
    pub smithing_menu_ingredient: unsafe extern "C" fn(u8, Str) -> bool,
    /// Register a native datapack serializer with an optional required item ID.
    pub register_native_serializer: unsafe extern "C" fn(Reg, Str, Str, CraftingMatchFn) -> i32,
    /// Snapshot active fixed-input crafting, smelting, blasting, smoking and
    /// smithing definitions. Key 0 starts a recipe with [kind, width, height, cells]
    /// followed by its UTF-8 ID. Kind 0 through 4 follows the order above.
    /// Width and height are zero for unshaped recipes. Keys 1..=cells carry
    /// repeated UTF-8 item IDs. An empty value marks an unoccupied cell.
    /// A recipe with zero cells is special and has no fixed ingredient layout.
    /// Key 256 carries a fixed crafting output ID when present.
    pub recipe_catalog: unsafe extern "C" fn(Sink) -> bool,
    /// Same grid contract, with no default remainder in omitted slots.
    pub register_native_serializer_exact:
        unsafe extern "C" fn(Reg, Str, Str, CraftingMatchFn) -> i32,
    /// Ephemeral token for the player's active menu and recipe catalog revision. Zero if unavailable.
    pub menu_context: unsafe extern "C" fn(PlayerRef) -> u64,
    /// Pin an exact live recipe ID in the specified open crafting, Crafter, smithing or cooking menu.
    pub select_recipe_id: unsafe extern "C" fn(PlayerRef, u8, Str) -> bool,
    /// Register a native serializer that matches only when no regular recipe does.
    /// Hosts with this field also emit fixed crafting output IDs in the catalog.
    pub register_fallback_serializer: unsafe extern "C" fn(Reg, Str, Str, CraftingMatchFn) -> i32,
    /// Return the current cooking experience for an exact active recipe ID.
    /// False for absent, non-cooking, or unavailable recipes; leaves out untouched.
    pub cooking_experience_by_id: unsafe extern "C" fn(WorldRef, Str, *mut f32) -> bool,
    /// Enroll one exact native recipe, its physically paid anchor item and the
    /// owner's saved archive. Normal recipes and previews never publish a plan.
    pub register_paid_recipe:
        unsafe extern "C" fn(Reg, Str, Str, u64, CraftingMatchFn, PaidCraftingPlanFn) -> i32,
    /// Opt an ordinary packaged recipe into a paid override for a physically present anchor.
    /// The host matches its real shape and required output before the preview is called.
    pub register_matched_paid_recipe: unsafe extern "C" fn(
        Reg,
        Str,
        Str,
        Str,
        u64,
        MatchedPaidCraftingPreviewFn,
        PaidCraftingPlanFn,
    ) -> i32,
}

/// Match and assemble a native recipe. Grid contains width * height saved stacks in row order.
/// Output keys are identical to CraftingFinishFn. False means the grid does not match.
pub type CraftingMatchFn = unsafe extern "C" fn(Str, Str, u8, u8, *const Str, Sink) -> bool;

/// Borrowed source images for a real native crafting result take.
#[repr(C)]
pub struct PaidCraftingRequest {
    pub recipe: Str,
    pub player: [u8; 16],
    pub width: u8,
    pub height: u8,
    pub grid: *const Str,
    /// An empty span signifies an absent owner archive.
    pub archive: Str,
}

/// The planner emits the normal finished result and per-input remainders, plus
/// the complete archive postimage at the designated key. It performs no writes.
pub type PaidCraftingPlanFn = unsafe extern "C" fn(*const PaidCraftingRequest, Sink) -> bool;
pub const PAID_CRAFTING_ARCHIVE_KEY: u64 = 128;

/// Leave this match to the usual ordinary finisher.
pub const MATCHED_CRAFT_ORDINARY: i32 = 0;
/// The physical anchor is not eligible for any result.
pub const MATCHED_CRAFT_REJECTED: i32 = 1;
/// Publish the supplied result only as a native paid preview.
pub const MATCHED_CRAFT_PAID: i32 = 2;

/// Same exact ordinary match input and result sink as `CraftingFinishFn`, with
/// one of the three `MATCHED_CRAFT_*` dispositions instead of a boolean.
pub type MatchedPaidCraftingPreviewFn = unsafe extern "C" fn(
    recipe: Str,
    grid: *const Str,
    count: usize,
    result: Str,
    out: Sink,
) -> i32;

/// Called synchronously at most once. False must leave the caller's record unchanged.
pub type AnvilCommitFn = unsafe extern "C" fn(*mut c_void, Str, i32, u8, u8) -> bool;

/// Finishes a matched crafting recipe like a Java recipe overriding `assemble` and
/// `getRemainingItems`. `grid` holds `count` saved stacks in slot order (empty for an
/// empty slot) and `result` the plain recipe result. Write the finished result to key 0
/// and a remainder for slot `i` to key `1 + i`. Return false to reject the match.
pub type CraftingFinishFn = unsafe extern "C" fn(
    recipe: Str,
    grid: *const Str,
    count: usize,
    result: Str,
    out: Sink,
) -> bool;

/// Size of the crafting table before `enumerate_recipes` was appended.
pub const CRAFTING_V1_BASE_SIZE: usize = std::mem::offset_of!(CraftingV1, enumerate_recipes);
pub const RECIPE_CATALOG_OUTPUT_KEY: u64 = 256;
/// Optional fixed crafting catalog provenance and ordered ingredient proof.
/// Old sinks ignore this key (legacy ingredient keys are at most 255).
/// Version 1: version, source (0 compiled, 1 native dynamic), cell count,
/// then each cell's LE u16 item count (0 empty, MAX unavailable) and that
/// many length-prefixed UTF-8 item identifiers (LE u16 length).
pub const RECIPE_CATALOG_ORDERED_SOURCE_KEY: u64 = 257;
pub const RECIPE_CATALOG_ORDER_MAX_BYTES: usize = 1024 * 1024;
pub const RECIPE_CATALOG_ORDER_MAX_MEMBERS: usize = 4096;
pub const RECIPE_CATALOG_ORDER_MAX_ID_BYTES: usize = 256;
pub const CRAFTING_PLACEMENT_VANILLA_SOURCE_KEY: u64 = 256;

/// Bounded, opt-in exclusions for a packaged mod's own recipes, re-evaluated on datapack load.
pub const PACK_RECIPE_RELOAD: &str = "moddedmc:pack_recipe_reload";

/// Maximum recipes affected by one package rule, independent of the number of available recipes.
pub const MAX_PACK_RECIPE_RELOAD_IDS: usize = 8192;
/// Limit one shared preparation input before any package consumes it.
pub const MAX_PACK_RECIPE_RELOAD_BYTES: usize = 256 * 1024;

/// Read one complete configuration value into sink key zero; false means unavailable.
pub type RecipeReloadSource = unsafe extern "C" fn(Sink) -> bool;
/// Emit only registered recipe IDs excluded by these exact input bytes.
pub type RecipeReloadExclusions = unsafe extern "C" fn(Str, Sink) -> bool;

/// Associate one prepared source and a bounded set of own packaged recipe IDs.
#[repr(C)]
pub struct PackRecipeReloadV1 {
    pub size: usize,
    /// `source_id` shares one input image between participating packages for this generation.
    pub register: unsafe extern "C" fn(
        Reg,
        Str,
        *const Str,
        usize,
        RecipeReloadSource,
        RecipeReloadExclusions,
    ) -> i32,
}

pub const RESOURCES: &str = "moddedmc:resources";

/// The largest datapack file `ResourcesV1::read` returns.
pub const MAX_RESOURCE_BYTES: usize = 4 << 20;
/// Largest source accepted by the data-only SNBT compound decoder.
pub const MAX_RESOURCE_SNBT_BYTES: usize = 32 << 10;
/// Maximum entries and total payload bytes in one ordered resource stack.
pub const MAX_RESOURCE_STACK_ENTRIES: usize = 256;
pub const MAX_RESOURCE_STACK_BYTES: usize = 16 << 20;
pub const MAX_RESOURCE_PACK_ID_BYTES: usize = 1024;

/// The server's merged datapack files: mod data, the world's datapacks and Pumpkin's bundled
/// packs, as vanilla `ResourceManager` sees them. Calls read the disk, so cache what you parse
/// and reparse when `generation` changes.
#[repr(C)]
pub struct ResourcesV1 {
    pub size: usize,
    /// Vanilla `listResources(directory, ...)`: every file under `data/<namespace>/<directory>/`
    /// as a `namespace:directory/...` id, each once and sorted, one `out` call per id. False for
    /// an invalid directory or before datapacks load.
    pub list: unsafe extern "C" fn(directory: Str, out: Sink) -> bool,
    /// The bytes of the highest-priority pack's file for a `list` id, in one `out` call. False
    /// when no pack has it or it is larger than `MAX_RESOURCE_BYTES`.
    pub read: unsafe extern "C" fn(id: Str, out: Sink) -> bool,
    /// 0 before datapacks first load, then a new value after every load, `/reload` included.
    pub generation: unsafe extern "C" fn() -> u64,
    /// Exclude this structure set from natural generation at world construction.
    pub disable_structure_set: unsafe extern "C" fn(Reg, Str) -> i32,
    /// All files for this ID, lowest priority first, at the requested completed
    /// generation. Key 2*i is the pack ID; key 2*i+1 is its file bytes.
    /// False (no sink calls) for missing IDs, stale generations or exceeded limits.
    pub read_stack: unsafe extern "C" fn(id: Str, generation: u64, out: Sink) -> bool,
    /// Exclude an item from this mod's packaged recipes, item tags and loot entries.
    pub disable_pack_item: unsafe extern "C" fn(Reg, Str) -> i32,
    /// Exclude one namespaced file from this mod's packaged datapack.
    pub disable_pack_resource: unsafe extern "C" fn(Reg, Str) -> i32,
    /// Whether native mod discovery found a valid package manifest with this ID.
    pub packaged_mod_present: unsafe extern "C" fn(Str) -> bool,
    /// Parse one entire UTF-8 SNBT compound to ordinary binary NBT, with
    /// source and nesting bounds. It cannot read files or execute commands.
    pub parse_snbt_compound: unsafe extern "C" fn(source: Str, out: Sink) -> bool,
    /// Publish settings-only SNBT into this online player's generated save datapack.
    /// The host derives the directory and namespace; the caller supplies only a logical name.
    pub publish_settings_template: unsafe extern "C" fn(WorldRef, PlayerRef, Str, Str) -> bool,
    /// The settings-template catalogue revision, including live exports. Does not
    /// reload or change the generation of recipes or other datapack resources.
    pub settings_template_generation: unsafe extern "C" fn() -> u64,
}

pub const CONTAINERS: &str = "moddedmc:containers";

pub const JOURNALED_CONTAINER_INSERT: &str = "moddedmc:journaled_container_insert";

/// Pure receiver plan: offer one item and the exact saved receiver image.
/// Return true and emit one complete replacement entity NBT at key zero.
pub type ContainerInsertPlanFn =
    unsafe extern "C" fn(state: u32, face: u8, entity: Str, stack: Str, out: Sink) -> bool;

#[repr(C)]
pub struct JournaledContainerInsertV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, Str, ContainerInsertPlanFn) -> i32,
    /// Debit one item from the registered source key and update the receiver.
    /// `u32::MAX` selects stacked insertion; otherwise select the ingress slot.
    pub insert: unsafe extern "C" fn(WorldRef, Pos, u8, u32, u64, Str) -> bool,
}

pub const JOURNALED_CONTAINER_EXTRACT: &str = "moddedmc:journaled_container_extract";

/// Pure source plan: return the replacement entity at sink key zero and
/// exactly one saved item at key one, or reject without effects.
pub type ContainerExtractPlanFn =
    unsafe extern "C" fn(state: u32, face: u8, slot: u32, entity: Str, out: Sink) -> bool;

#[repr(C)]
pub struct JournaledContainerExtractV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, Str, ContainerExtractPlanFn) -> i32,
    /// Credit one item to the registered destination key and update the source.
    pub extract: unsafe extern "C" fn(WorldRef, Pos, u8, u32, u64, Str) -> bool,
}

pub const CONTAINER_ITEM_PLANS: &str = "moddedmc:container_item_plans";

/// Plan an exact native-sized stack against an opted-in content container's saved image.
/// A caller must journal the returned entity replacement with its own debit
/// or credit; this interface never mutates a provider.
#[repr(C)]
pub struct ContainerItemPlansV1 {
    pub size: usize,
    pub insert: unsafe extern "C" fn(WorldRef, Pos, u8, u32, Str, Str, Sink) -> bool,
    pub extract: unsafe extern "C" fn(WorldRef, Pos, u8, u32, u32, u8, Str, Sink) -> bool,
}

/// Pure sided sparse view of a single, saved provider cell. No world or mod
/// callback state is supplied. Return its logical slot count and emit occupied
/// stacks keyed by slot, or return -1 for an unsupported image.
pub type ContainerSnapshotViewFn = unsafe extern "C" fn(u32, u8, Str, Sink) -> i32;

/// Append-only pure sided snapshots and quotes for an opted-in provider.
#[repr(C)]
pub struct ContainerItemPlansV2 {
    pub base: ContainerItemPlansV1,
    pub register_snapshot_view: unsafe extern "C" fn(Reg, Str, ContainerSnapshotViewFn) -> i32,
    pub view_snapshot: unsafe extern "C" fn(WorldRef, Pos, u8, u32, u64, Str, Sink) -> i32,
    pub insert_snapshot: unsafe extern "C" fn(WorldRef, Pos, u8, u32, u64, Str, Str, Sink) -> bool,
    pub extract_snapshot:
        unsafe extern "C" fn(WorldRef, Pos, u8, u32, u64, u32, u8, Str, Sink) -> bool,
}

/// Exact one-unit capacity classification for an opted-in pure provider.
pub type ContainerSnapshotCapacityFn = unsafe extern "C" fn(u32, u8, Str, Str) -> i32;

pub const SNAPSHOT_CAPACITY_UNKNOWN: i32 = 0;
pub const SNAPSHOT_CAPACITY_ACCEPTS_ONE: i32 = 1;
pub const SNAPSHOT_CAPACITY_FULL: i32 = 2;

/// v3 appends opt-in exact one-unit physical capacity to the pure snapshot prefix.
#[repr(C)]
pub struct ContainerItemPlansV3 {
    pub base: ContainerItemPlansV2,
    pub register_capacity: unsafe extern "C" fn(Reg, Str, ContainerSnapshotCapacityFn) -> i32,
    pub capacity: unsafe extern "C" fn(*const ItemCapacityWitness, Str) -> i32,
}

/// Exact loaded foreign sided provider cell, lent to a pure plan or capacity query.
#[repr(C)]
pub struct ItemCapacityWitness {
    pub world: WorldRef,
    pub position: Pos,
    pub face: u8,
    pub state: u32,
    pub incarnation: u64,
    pub expected: Str,
}

pub const LINKED_OVERFLOW_DEBIT: &str = "moddedmc:linked_overflow_debit";

/// Exact physical donor debit with a foreign provider capacity witness and read-only route cells.
#[repr(C)]
pub struct LinkedOverflowDebitV1 {
    pub size: usize,
    pub compare: unsafe extern "C" fn(
        WorldRef,
        *const LinkedItemSlot,
        Str,
        *const ItemCapacityWitness,
        *const ContentEntityEdit,
        usize,
        *const ContentEntityEdit,
        usize,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(JournaledContainerExtractV1, size) == 0);
    assert!(std::mem::offset_of!(JournaledContainerExtractV1, register) == size_of::<usize>());
    assert!(std::mem::offset_of!(JournaledContainerExtractV1, extract) == 2 * size_of::<usize>());
};

/// The side for a container lookup without one, NeoForge's `null` side: every slot, no face rules.
pub const NO_FACE: u8 = 6;

/// Live furnace-like counters, after the requested operation.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FurnaceHeat {
    /// 1 furnace, 2 smoker, 3 blast furnace.
    pub kind: u8,
    pub reached_end: bool,
    pub progress: u16,
    pub total: u16,
    pub lit: u16,
    pub lit_duration: u16,
}

/// Vanilla block containers (chests, barrels, hoppers, furnaces, shulker boxes, the composter and
/// the rest a hopper sees) as NeoForge's `IItemHandler`, so ported mod code that moves items keeps
/// its slot-by-slot semantics. `face` is the container's side being accessed, in vanilla order
/// down, up, north, south, west, east, or `NO_FACE`; a sided container then shows only that face's
/// slots. Stacks are saved `ItemStack` NBT as in `moddedmc:item_stacks`.
#[repr(C)]
pub struct ContainersV1 {
    pub size: usize,
    /// `getSlots`, or -1 when there is no container at the position.
    pub slots: unsafe extern "C" fn(world: WorldRef, position: Pos, face: u8) -> i32,
    /// `getStackInSlot`, one `out` call. False for an empty slot or no container.
    pub stack: unsafe extern "C" fn(
        world: WorldRef,
        position: Pos,
        face: u8,
        slot: u32,
        out: Sink,
    ) -> bool,
    /// `getSlotLimit`, 0 when there is no such slot.
    pub slot_limit:
        unsafe extern "C" fn(world: WorldRef, position: Pos, face: u8, slot: u32) -> u32,
    /// `insertItem`: what didn't go in goes to `out`, nothing when all of it did. False, leaving
    /// the stack with the caller, for no container or an unreadable stack.
    pub insert: unsafe extern "C" fn(
        world: WorldRef,
        position: Pos,
        face: u8,
        slot: u32,
        stack: Str,
        simulate: bool,
        out: Sink,
    ) -> bool,
    /// `ItemHandlerHelper.insertItemStacked`: matching stacks first, then empty slots, in one call.
    /// The remainder goes to `out` as for `insert`.
    pub insert_stacked: unsafe extern "C" fn(
        world: WorldRef,
        position: Pos,
        face: u8,
        stack: Str,
        simulate: bool,
        out: Sink,
    ) -> bool,
    /// `extractItem`: the stack taken goes to `out`. False when nothing could be taken.
    pub extract: unsafe extern "C" fn(
        world: WorldRef,
        position: Pos,
        face: u8,
        slot: u32,
        amount: u32,
        simulate: bool,
        out: Sink,
    ) -> bool,
    /// Read (both increments zero) or advance a loaded furnace on the world tick.
    /// Progress never crosses total - 1; lit time is raised to at least min_lit.
    pub furnace_heat: unsafe extern "C" fn(
        world: WorldRef,
        position: Pos,
        boost: u16,
        min_lit: u16,
        out: *mut FurnaceHeat,
    ) -> bool,
    /// Read at most MAX_CONTAINER_PAGE_SLOTS logical slots, emitting occupied
    /// slot IDs and complete saved stacks. Returns the next slot, or -1 if unavailable.
    pub page: unsafe extern "C" fn(WorldRef, Pos, u8, u32, u32, Sink) -> i32,
    /// Keep a loaded native chest (including both valid double-chest halves) open for bounded game ticks.
    pub open_chest_for: unsafe extern "C" fn(WorldRef, Pos, u16) -> bool,
    /// Validate loaded position, player reach and native interaction permissions.
    pub player_may_access: unsafe extern "C" fn(WorldRef, EntityRef, Pos) -> bool,
    /// Loaded native inventory or registered content item handler. Does not run provider callbacks.
    pub has_handler: unsafe extern "C" fn(WorldRef, Pos, u8) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(ContainersV1, has_handler) == 11 * size_of::<usize>());
    assert!(size_of::<ContainersV1>() == 12 * size_of::<usize>());
};

pub const MAX_CONTAINER_PAGE_SLOTS: u32 = 256;

pub const CONTAINER_TRANSFER: &str = "moddedmc:container_transfer";

/// Live atomic transfer of an exact source-slot preimage into one destination slot.
/// Zero means no mutation. Both endpoints must be supported loaded inventories.
#[repr(C)]
pub struct ContainerTransferV1 {
    pub size: usize,
    pub transfer: unsafe extern "C" fn(
        world: WorldRef,
        source: Pos,
        source_face: u8,
        source_slot: u32,
        expected: Str,
        destination: Pos,
        destination_face: u8,
        destination_slot: u32,
        amount: u32,
    ) -> u32,
}

/// Crash-durable transfer of an exact positive count between two native slots.
/// Both complete stack preimages must match; no partial transfer is allowed.
#[repr(C)]
pub struct ContainerTransferV2 {
    pub size: usize,
    pub transfer: unsafe extern "C" fn(
        world: WorldRef,
        source: Pos,
        source_face: u8,
        source_slot: u32,
        expected: Str,
        destination: Pos,
        destination_face: u8,
        destination_slot: u32,
        destination_expected: Str,
        amount: u32,
    ) -> bool,
}

pub const CONTAINER_ARCHIVE_STACKED_INSERT: &str = "moddedmc:container_archive_stacked_insert";

/// Durable insertion of an entire offered stack from a registered archive.
#[repr(C)]
pub struct ContainerArchiveStackedInsertV1 {
    pub size: usize,
    pub insert_stacked: unsafe extern "C" fn(
        world: WorldRef,
        destination: Pos,
        face: u8,
        offered: Str,
        archive: *const OutputArchiveEdit,
    ) -> bool,
}

pub const PLAYER_ITEM_TRANSACTION: &str = "moddedmc:player_item_transaction";

pub const CONTAINER_ARCHIVE_INSERT: &str = "moddedmc:container_archive_insert";

pub const GROUND_CONTAINER_INSERT: &str = "moddedmc:ground_container_insert";

/// Atomic ground item debit and exact container credit.
#[repr(C)]
pub struct GroundContainerInsertV1 {
    pub size: usize,
    pub native: unsafe extern "C" fn(WorldRef, Pos, u8, u32, EntityRef, Str, Str, u32) -> bool,
    pub custom: unsafe extern "C" fn(WorldRef, Pos, u8, u32, EntityRef, Str, u32) -> bool,
}

/// Atomic ground item debit and credit to one owned block entity.
#[repr(C)]
pub struct GroundContainerInsertV1BlockEntity {
    pub base: GroundContainerInsertV1,
    pub block_entity:
        unsafe extern "C" fn(WorldRef, EntityRef, Str, u32, *const ContentEntityEdit) -> bool,
}

/// Durable insertion of an exact offered stack from a registered archive.
#[repr(C)]
pub struct ContainerArchiveInsertV1 {
    pub size: usize,
    pub insert: unsafe extern "C" fn(
        world: WorldRef,
        destination: Pos,
        face: u8,
        slot: u32,
        expected: Str,
        offered: Str,
        archive: *const OutputArchiveEdit,
    ) -> bool,
}

/// Native container transfers coupled to an exact archive update.
#[repr(C)]
pub struct ContainerArchiveInsertV2 {
    pub base: ContainerArchiveInsertV1,
    /// Whether the loaded logical slot maps to a supported native checkpoint participant.
    pub checkpointable: unsafe extern "C" fn(WorldRef, Pos, u8, u32) -> bool,
    /// Debit an exact native slot together with one opaque saved archive replacement.
    pub extract:
        unsafe extern "C" fn(WorldRef, Pos, u8, u32, Str, u8, *const OutputArchiveEdit) -> bool,
}

/// The v2 layout with native hopper and cooking inventory checkpoints enabled.
#[repr(C)]
pub struct ContainerArchiveInsertV3 {
    pub base: ContainerArchiveInsertV1,
    pub checkpointable: unsafe extern "C" fn(WorldRef, Pos, u8, u32) -> bool,
    pub extract:
        unsafe extern "C" fn(WorldRef, Pos, u8, u32, Str, u8, *const OutputArchiveEdit) -> bool,
}

const _: () = {
    assert!(size_of::<ContainerArchiveInsertV2>() == size_of::<ContainerArchiveInsertV3>());
    assert!(
        std::mem::offset_of!(ContainerArchiveInsertV3, checkpointable)
            == std::mem::offset_of!(ContainerArchiveInsertV2, checkpointable)
    );
    assert!(
        std::mem::offset_of!(ContainerArchiveInsertV3, extract)
            == std::mem::offset_of!(ContainerArchiveInsertV2, extract)
    );
};

pub const CONTAINER_MOB_EXTRACT: &str = "moddedmc:container_mob_extract";

/// Durably debit an exact native block inventory slot and replace opaque mod mob state.
#[repr(C)]
pub struct ContainerMobExtractV1 {
    pub size: usize,
    pub extract: unsafe extern "C" fn(EntityRef, Pos, u8, u32, Str, u32, Str, Str) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(ContainerMobExtractV1, extract) == size_of::<usize>());
    assert!(size_of::<ContainerMobExtractV1>() == 2 * size_of::<usize>());
};

/// Complete v1 prefix with the optional reverse transfer.
#[repr(C)]
pub struct ContainerMobExtractV1Insert {
    pub base: ContainerMobExtractV1,
    pub insert: unsafe extern "C" fn(EntityRef, Pos, u8, u32, Str, Str, Str, Str) -> bool,
}

/// Atomic single-item transfer from a mod mob to a registered pure content receiver.
#[repr(C)]
pub struct ContainerMobExtractV1Planned {
    pub base: ContainerMobExtractV1Insert,
    pub planned_receiver: unsafe extern "C" fn(EntityRef, Pos, u8) -> bool,
    pub insert_planned: unsafe extern "C" fn(EntityRef, Pos, u8, Str, Str, Str) -> bool,
}

pub const ENTITY_CONTAINER_MOB_EXTRACT: &str = "moddedmc:entity_container_mob_extract";

/// Inspect a loaded entity inventory and journal an exact debit into a registered mob.
#[repr(C)]
pub struct EntityContainerMobExtractV1 {
    pub size: usize,
    pub slots: unsafe extern "C" fn(EntityRef) -> u32,
    pub stack: unsafe extern "C" fn(EntityRef, u32, Sink) -> bool,
    pub extract: unsafe extern "C" fn(EntityRef, EntityRef, u32, Str, u32, Str, Str) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(EntityContainerMobExtractV1, slots) == size_of::<usize>());
    assert!(std::mem::offset_of!(EntityContainerMobExtractV1, stack) == 2 * size_of::<usize>());
    assert!(std::mem::offset_of!(EntityContainerMobExtractV1, extract) == 3 * size_of::<usize>());
    assert!(size_of::<EntityContainerMobExtractV1>() == 4 * size_of::<usize>());
};

/// Native villager gossip reputation for a loaded player.
pub const VILLAGER_REPUTATION: &str = "moddedmc:villager_reputation";

#[repr(C)]
pub struct VillagerReputationV1 {
    pub size: usize,
    pub reputation: unsafe extern "C" fn(EntityRef, EntityRef, *mut i32) -> bool,
}

pub const MERCHANT_OFFERS: &str = "moddedmc:merchant_offers";

/// Receive exact base cost and result stack NBT for one offer. True admits a use.
pub type MerchantOfferAccept = unsafe extern "C" fn(*mut c_void, Str, Str) -> bool;

/// Inspect native merchant offers and conditionally commit an offer use.
#[repr(C)]
pub struct MerchantOffersV1 {
    pub size: usize,
    pub count: unsafe extern "C" fn(EntityRef) -> usize,
    pub accept_use:
        unsafe extern "C" fn(EntityRef, usize, *mut c_void, MerchantOfferAccept) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(VillagerReputationV1, reputation) == size_of::<usize>());
    assert!(size_of::<VillagerReputationV1>() == 2 * size_of::<usize>());
};

/// Compare and replace one saved inventory slot for each of two players.
pub const PLAYER_SLOT_OUTPUTS: &str = "moddedmc:player_slot_outputs";

/// Replace one occupied physical player slot and durably queue native drops.
#[repr(C)]
pub struct PlayerSlotOutputsV1 {
    pub size: usize,
    pub replace: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const PlayerSlotEdit,
        *const GroundItemDrop,
        usize,
    ) -> bool,
}

pub const PLAYER_PAIR_SLOTS: &str = "moddedmc:player_pair_slots";

/// A durable slot transaction spanning two live players.
#[repr(C)]
pub struct PlayerPairSlotsV1 {
    /// Size of this table in bytes.
    pub size: usize,
    /// Commit both exact edits in one journal decision.
    pub compare: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const PlayerSlotEdit,
        EntityRef,
        *const PlayerSlotEdit,
    ) -> bool,
}

/// Durable paired inventory edits spanning loaded dimensions of one save.
pub const CROSS_WORLD_PLAYER_PAIR_SLOTS: &str = "moddedmc:cross_world_player_pair_slots";

/// Version 1 table for atomic inventory edits across two loaded worlds.
#[repr(C)]
pub struct CrossWorldPlayerPairSlotsV1 {
    pub size: usize,
    /// Compare one exact slot per distinct live player, in their own worlds.
    /// Both worlds must belong to the same server and save. The edits share
    /// one journal decision even when the world handles differ.
    pub compare: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const PlayerSlotEdit,
        WorldRef,
        EntityRef,
        *const PlayerSlotEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(CrossWorldPlayerPairSlotsV1, compare) == size_of::<usize>());
    assert!(size_of::<CrossWorldPlayerPairSlotsV1>() == 2 * size_of::<usize>());
};

/// One real managed control can pay a same-save owned task edit with a physical device slot.
pub const LINKED_MANAGED_SLOT_EDIT: &str = "moddedmc:linked_managed_slot_edit";

#[repr(C)]
/// One actual held-slot fee and one remote managed-menu cell edit.
pub struct LinkedManagedSlotEdit {
    pub kind: u64,
    pub inventory: u64,
    pub control: u8,
    pub reserved: [u8; 7],
    pub device: PlayerSlotEdit,
    /// Two exact, unchanged local cells.
    pub local: *const ContentEntityEdit,
    /// Two exact, unchanged remote cells followed by one changed remote cell.
    pub remote: *const ContentEntityEdit,
}

/// Version 1 table for a bounded control/slot/cell payment.
#[repr(C)]
pub struct LinkedManagedSlotEditV1 {
    pub size: usize,
    /// Opt in ordinary read-only controls of the player's actual open view.
    pub allow: unsafe extern "C" fn(PlayerRef, u64, u64, u64) -> bool,
    /// Pay the live device and one remote cell under the actual left Pickup.
    pub compare:
        unsafe extern "C" fn(PlayerRef, WorldRef, WorldRef, *const LinkedManagedSlotEdit) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(LinkedManagedSlotEditV1, compare) == 2 * size_of::<usize>());
    assert!(size_of::<LinkedManagedSlotEditV1>() == 3 * size_of::<usize>());
};

/// Version 2 adds one exact unchanged local guard without changing V1's arity.
/// The changed remote cell remains the third remote participant.
#[repr(C)]
pub struct LinkedManagedSlotEditV2Request {
    pub kind: u64,
    pub inventory: u64,
    pub control: u8,
    pub reserved: [u8; 7],
    pub device: PlayerSlotEdit,
    /// Exactly three distinct, unchanged local cells.
    pub local: *const ContentEntityEdit,
    /// Two unchanged cells followed by one changed cell, all distinct.
    pub remote: *const ContentEntityEdit,
}

/// Optional V2 linked managed-slot settlement table; V1 remains unchanged.
#[repr(C)]
pub struct LinkedManagedSlotEditV2 {
    pub size: usize,
    pub allow: unsafe extern "C" fn(PlayerRef, u64, u64, u64) -> bool,
    pub compare: unsafe extern "C" fn(
        PlayerRef,
        WorldRef,
        WorldRef,
        *const LinkedManagedSlotEditV2Request,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(LinkedManagedSlotEditV2, compare) == 2 * size_of::<usize>());
    assert!(size_of::<LinkedManagedSlotEditV2>() == 3 * size_of::<usize>());
    assert!(size_of::<LinkedManagedSlotEditV2Request>() == size_of::<LinkedManagedSlotEdit>());
};

/// Before native item pickup or a survival block pick with no matching slot.
pub const ITEM_TRANSFER_HOOKS: &str = "moddedmc:item_transfer_hooks";
pub type ItemPickupFn = unsafe extern "C" fn(WorldRef, EntityRef, EntityRef, Str) -> bool;
pub type BlockPickFn = unsafe extern "C" fn(WorldRef, EntityRef, Str) -> bool;
/// A journaled block-pick callback may submit one exact archive/player plan.
/// The context and commit function are valid only during the callback.
pub type BlockPickCommitFn =
    unsafe extern "C" fn(*mut std::ffi::c_void, *const ArchiveItemEdit) -> bool;
pub type JournaledBlockPickFn = unsafe extern "C" fn(
    WorldRef,
    EntityRef,
    Str,
    *mut std::ffi::c_void,
    BlockPickCommitFn,
) -> bool;

#[repr(C)]
pub struct ItemTransferHooksV1 {
    pub size: usize,
    pub on_pickup: unsafe extern "C" fn(Reg, ItemPickupFn) -> i32,
    pub on_block_pick: unsafe extern "C" fn(Reg, BlockPickFn) -> i32,
}

/// A read-only pickup proposal returning a registered saved-data key, or zero
/// to decline. The host transfers the entire offered stack into that key.
pub type JournaledItemPickupFn = unsafe extern "C" fn(WorldRef, EntityRef, Str) -> u64;

#[repr(C)]
pub struct ItemTransferHooksV1Journaled {
    pub base: ItemTransferHooksV1,
    pub on_journaled_pickup: unsafe extern "C" fn(Reg, JournaledItemPickupFn) -> i32,
    /// Appended opt-in callback whose archive/player edit is committed by the host journal.
    pub on_block_pick_journaled: unsafe extern "C" fn(Reg, JournaledBlockPickFn) -> i32,
}

pub const ITEM_CUSTODY_AUDIT: &str = "moddedmc:item_custody_audit";

pub type ItemCustodyConflictFn = unsafe extern "C" fn(*mut c_void, Str) -> bool;

/// Search loaded and persisted storage for stacks that would conflict with a custody claim.
#[repr(C)]
pub struct ItemCustodyAuditV1 {
    pub size: usize,
    /// Scan live and saved non-player storage across the save's worlds, and player Ender chests.
    /// False indicates a matching stack or an unavailable storage image. This may read region files.
    pub clear: unsafe extern "C" fn(WorldRef, *mut c_void, ItemCustodyConflictFn) -> bool,
}

/// Includes foreign save-global archives in the physical custody audit.
#[repr(C)]
pub struct ItemCustodyAuditV2 {
    pub base: ItemCustodyAuditV1,
    /// Exclude the caller's own archive key, whose references it audits itself.
    pub clear_external:
        unsafe extern "C" fn(WorldRef, u64, *mut c_void, ItemCustodyConflictFn) -> bool,
}

pub const ARCHIVE_ITEM_TRANSFER: &str = "moddedmc:archive_item_transfer";

pub const EQUIPPED_ARCHIVE_TRANSACTION: &str = "moddedmc:equipped_archive_transaction";

/// Owner-aware equipped slot compare; the archive and complete player image
/// share one durable decision. The request contains 1..=41 slots and may
/// guard selection, but cannot change selection, cursor or a dropped item.
#[repr(C)]
pub struct EquippedArchiveTransactionV1 {
    pub size: usize,
    pub compare: unsafe extern "C" fn(WorldRef, EntityRef, *const ArchiveItemEdit) -> bool,
    /// Opt-in compare during legacy or phased content item-use callbacks.
    pub compare_item_use: unsafe extern "C" fn(WorldRef, EntityRef, *const ArchiveItemEdit) -> bool,
}

#[repr(C)]
pub struct StackCompare {
    pub expected: Str,
    pub replacement: Str,
}

#[repr(C)]
pub struct DroppedItemCompare {
    pub entity: EntityRef,
    pub uuid: [u8; 16],
    pub stack: StackCompare,
}

#[repr(C)]
pub struct ArchiveItemEdit {
    pub key: u64,
    pub expected_present: bool,
    pub expected: Str,
    pub replacement: Str,
    pub slots: *const PlayerSlotEdit,
    pub slot_count: usize,
    /// -1 ignores selection; 0..=8 compares the selected hotbar slot.
    pub selected: i32,
    /// -1 preserves selection; otherwise the journaled replacement (0..=8).
    pub selected_after: i32,
    pub cursor: *const StackCompare,
    pub item: *const DroppedItemCompare,
}

#[repr(C)]
pub struct ArchiveItemTransferV1 {
    pub size: usize,
    pub compare: unsafe extern "C" fn(WorldRef, EntityRef, *const ArchiveItemEdit) -> bool,
    /// 0 unavailable, 1 absent, 2 present (including empty).
    pub read_archive: unsafe extern "C" fn(WorldRef, u64, Sink) -> u8,
    /// Sink indices 0..=40 physical slots, 41 cursor, 42 selected (one byte).
    pub snapshot_player: unsafe extern "C" fn(EntityRef, Sink) -> bool,
}

/// Complete loaded cell transition. Zero incarnation and empty expected NBT
/// denote a cell without an entity; state is still compared exactly.
#[repr(C)]
pub struct ArchiveCellEdit {
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
    pub expected: Str,
    pub replacement_state: u32,
    pub replacement: Str,
}

#[repr(C)]
pub struct ArchiveItemTransferV2 {
    pub size: usize,
    pub compare: unsafe extern "C" fn(WorldRef, EntityRef, *const ArchiveItemEdit) -> bool,
    pub read_archive: unsafe extern "C" fn(WorldRef, u64, Sink) -> u8,
    pub snapshot_player: unsafe extern "C" fn(EntityRef, Sink) -> bool,
    pub compare_cell: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const ArchiveItemEdit,
        *const ArchiveCellEdit,
    ) -> bool,
}

/// Read-only carrier conflict admission against all saved player identities.
/// The visitor returns true for a conflicting stack. Any unavailable image
/// rejects admission. The current transaction's player may be excluded.
#[repr(C)]
pub struct ArchiveItemTransferV3 {
    pub base: ArchiveItemTransferV2,
    pub foreign_player_clear: unsafe extern "C" fn(
        WorldRef,
        i32,
        *mut std::ffi::c_void,
        unsafe extern "C" fn(*mut std::ffi::c_void, Str) -> bool,
    ) -> bool,
}

#[repr(C)]
pub struct ArchiveItemTransferV4 {
    pub base: ArchiveItemTransferV3,
    /// As compare, with explicit admission of finite dropped-item pickup delays.
    pub compare_with_delay:
        unsafe extern "C" fn(WorldRef, EntityRef, *const ArchiveItemEdit, bool) -> bool,
}

/// Journal a player's placement into an exact replaceable cell.
#[repr(C)]
pub struct ArchiveItemTransferV5 {
    pub base: ArchiveItemTransferV4,
    pub compare_placement: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const ArchiveItemEdit,
        *const ArchiveCellEdit,
    ) -> bool,
}

/// Journal a carried or placed archive update together with native experience.
#[repr(C)]
pub struct ArchiveItemTransferV6 {
    pub base: ArchiveItemTransferV5,
    pub compare_levels: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const ArchiveItemEdit,
        *const ArchiveCellEdit,
        i32,
    ) -> bool,
    pub compare_points: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const ArchiveItemEdit,
        *const ArchiveCellEdit,
        i32,
        i32,
    ) -> bool,
}

/// A physical player inventory slot, with full saved stack NBT on either
/// side. Empty bytes denote an empty slot. Armor slots 36..=39 require
/// compare_equipped.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlayerSlotEdit {
    pub slot: u32,
    pub expected: Str,
    pub replacement: Str,
}

/// An optional custom block-entity participant, guarded by its loaded
/// state, process-local incarnation and complete saved entity NBT.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ContentEntityEdit {
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
    pub expected: Str,
    pub replacement: Str,
}

pub const ARCHIVED_CELL_TRANSITION: &str = "moddedmc:archived_cell_transition";

/// Commit a plain block transition guarded by an exact content cell and archive.
#[repr(C)]
pub struct ArchivedCellTransitionV1 {
    pub size: usize,
    /// Compare an unchanged content cell, a plain cell and the caller's saved archive.
    pub compare: unsafe extern "C" fn(
        WorldRef,
        *const OutputCellGuard,
        Pos,
        u32,
        u32,
        *const OutputArchiveEdit,
    ) -> bool,
}

/// Update the properties of several owned content cells without changing
/// their block identities or saved entity data. The archive changes with them.
#[repr(C)]
pub struct ArchivedCellTransitionV2 {
    pub base: ArchivedCellTransitionV1,
    pub compare_states: unsafe extern "C" fn(
        WorldRef,
        *const OutputCellEdit,
        usize,
        *const OutputArchiveEdit,
    ) -> bool,
}

/// Guard a group of loaded plain cells with one owned stationary carrier and archive.
#[repr(C)]
pub struct ArchivedCellTransitionV3 {
    pub base: ArchivedCellTransitionV2,
    /// Compare and place several plain cells without publishing a partial placement.
    pub compare_cells: unsafe extern "C" fn(
        WorldRef,
        *const OutputCellGuard,
        *const OutputCellEdit,
        usize,
        *const OutputArchiveEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(ArchivedCellTransitionV2, base) == 0);
    assert!(
        std::mem::offset_of!(ArchivedCellTransitionV2, compare_states)
            == size_of::<ArchivedCellTransitionV1>()
    );
    assert!(
        size_of::<ArchivedCellTransitionV2>()
            == size_of::<ArchivedCellTransitionV1>() + size_of::<usize>()
    );
};

const _: () = {
    assert!(std::mem::offset_of!(ArchivedCellTransitionV3, base) == 0);
    assert!(
        std::mem::offset_of!(ArchivedCellTransitionV3, compare_cells)
            == size_of::<ArchivedCellTransitionV2>()
    );
};

/// Place one new registered entity owned by the running stationary machine.
#[repr(C)]
pub struct ArchivedCellTransitionV4 {
    pub base: ArchivedCellTransitionV3,
    /// Atomically compare a plain destination and create its owned entity.
    pub compare_owned_cell: unsafe extern "C" fn(
        WorldRef,
        *const OutputCellGuard,
        *const OutputCellEdit,
        *const OutputArchiveEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(ArchivedCellTransitionV4, base) == 0);
    assert!(
        std::mem::offset_of!(ArchivedCellTransitionV4, compare_owned_cell)
            == size_of::<ArchivedCellTransitionV3>()
    );
};

pub const MULTI_ENTITY_CAS: &str = "moddedmc:multi_entity_cas";
pub const MAX_MULTI_ENTITY_CAS_PARTICIPANTS: usize = 8;

#[repr(C)]
pub struct MultiEntityCasV1 {
    pub size: usize,
    /// Durably compare and replace 1â€“8 distinct loaded content block entities
    /// in one world. False means no decision committed. State and incarnation
    /// are preserved; expected and replacement are complete saved entity NBT.
    pub compare: unsafe extern "C" fn(
        world: WorldRef,
        entities: *const ContentEntityEdit,
        count: usize,
    ) -> bool,
}

pub const MIXED_ITEM_TRANSFER: &str = "moddedmc:mixed_item_transfer";

pub type MixedItemCompare = unsafe extern "C" fn(
    world: WorldRef,
    position: Pos,
    face: u8,
    slot: u32,
    expected_state: u32,
    expected: Str,
    moved: Str,
    insert: bool,
    entities: *const ContentEntityEdit,
    count: usize,
) -> bool;

#[repr(C)]
pub struct MixedItemTransferV1 {
    pub size: usize,
    /// Commit an exact native logical slot transfer and 1â€“8 registered content
    /// entity edits in one world. Empty expected bytes mean an empty slot.
    /// The nonempty moved stack specifies the exact accepted count/components;
    /// partial acceptance is never silently substituted. False means rejected.
    pub compare: unsafe extern "C" fn(
        world: WorldRef,
        position: Pos,
        face: u8,
        slot: u32,
        expected_state: u32,
        expected: Str,
        moved: Str,
        insert: bool,
        entities: *const ContentEntityEdit,
        count: usize,
    ) -> bool,
}

pub const ACTOR_HOPPER: &str = "moddedmc:actor_hopper";

/// One hopper transaction against a live native actor.
#[repr(C)]
pub struct ActorHopperEvent {
    pub world: WorldRef,
    pub actor: EntityRef,
    pub hopper: Pos,
    pub push: bool,
    pub transaction: *const c_void,
}

/// Return 0 for a non-container actor, 1 for no movement, and 2 for success.
pub type ActorHopperFn = unsafe extern "C" fn(*const ActorHopperEvent) -> u8;

/// Registration and settlement of native actor hopper transfers.
#[repr(C)]
pub struct ActorHopperV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, ActorHopperFn) -> i32,
    /// Move one item. For push, supply the exact native stack and its slot.
    /// For pull, supply the single offered item and the native destination slot. The archive
    /// comparison and the live actor payload guard belong to the same call.
    pub transfer:
        unsafe extern "C" fn(*const c_void, u32, Str, Str, *const OutputArchiveEdit) -> bool,
}

/// Adds automation for dropper pushes and hopper minecart suction.
#[repr(C)]
pub struct ActorHopperV2 {
    pub base: ActorHopperV1,
    /// Physical slot count; a dropper only offers its selected slot.
    pub slots: unsafe extern "C" fn(*const c_void) -> u32,
    pub stack: unsafe extern "C" fn(*const c_void, u32, Sink) -> bool,
    pub accepts: unsafe extern "C" fn(*const c_void, u32, Str) -> bool,
}

pub const LINKED_ITEM_TRANSFER: &str = "moddedmc:linked_item_transfer";

/// A sided logical slot. Empty bytes denote an empty slot.
#[repr(C)]
pub struct LinkedItemSlot {
    pub position: Pos,
    pub state: u32,
    pub slot: u32,
    pub face: u8,
    pub expected: Str,
}

/// One exact item movement across two different loaded dimensions of a save.
#[repr(C)]
pub struct LinkedItemTransferV1 {
    pub size: usize,
    /// Supply exactly one non-null descriptor per endpoint. Each cell edit
    /// must account for the full moved stack in its own storage format.
    pub compare: unsafe extern "C" fn(
        source: WorldRef,
        debit: *const LinkedItemSlot,
        source_cell: *const ContentEntityEdit,
        destination: WorldRef,
        credit: *const LinkedItemSlot,
        destination_cell: *const ContentEntityEdit,
        moved: Str,
    ) -> bool,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(LinkedItemSlot, position) == 0);
    assert!(std::mem::offset_of!(LinkedItemSlot, state) == 12);
    assert!(std::mem::offset_of!(LinkedItemSlot, slot) == 16);
    assert!(std::mem::offset_of!(LinkedItemSlot, face) == 20);
    assert!(std::mem::offset_of!(LinkedItemSlot, expected) == 24);
    assert!(size_of::<LinkedItemSlot>() == 24 + 2 * word);
    assert!(std::mem::offset_of!(LinkedItemTransferV1, size) == 0);
    assert!(std::mem::offset_of!(LinkedItemTransferV1, compare) == word);
    assert!(size_of::<LinkedItemTransferV1>() == 2 * word);
};

pub const LINKED_ITEM_ACTIONS: &str = "moddedmc:linked_item_actions";

/// Join one linked storage edit to a player placement or live pickup.
#[repr(C)]
pub struct LinkedItemActionsV1 {
    pub size: usize,
    /// Place a single stored block in the player's current dimension.
    pub place: unsafe extern "C" fn(
        source: WorldRef,
        debit: *const LinkedItemSlot,
        cell: *const ContentEntityEdit,
        moved: Str,
        player: PlayerRef,
        position: Pos,
        before: u32,
        after: u32,
    ) -> bool,
    /// Only during the active pickup callback for this exact ground entity.
    pub collect: unsafe extern "C" fn(
        source: WorldRef,
        entity: EntityRef,
        expected: Str,
        amount: u32,
        destination: WorldRef,
        credit: *const LinkedItemSlot,
        cell: *const ContentEntityEdit,
    ) -> bool,
}

/// Pay the fitting prefix of the real ground pickup into one opted-in foreign provider.
#[repr(C)]
pub struct LinkedItemActionsV2 {
    pub base: LinkedItemActionsV1,
    pub collect_provider: unsafe extern "C" fn(
        source: WorldRef,
        entity: EntityRef,
        expected: Str,
        limit: u32,
        provider: *const ItemCapacityWitness,
        local_guards: *const ContentEntityEdit,
        local_count: usize,
        remote_guards: *const ContentEntityEdit,
        remote_count: usize,
    ) -> u32,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(LinkedItemActionsV1, size) == 0);
    assert!(std::mem::offset_of!(LinkedItemActionsV1, place) == word);
    assert!(std::mem::offset_of!(LinkedItemActionsV1, collect) == 2 * word);
    assert!(size_of::<LinkedItemActionsV1>() == 3 * word);
    assert!(std::mem::offset_of!(LinkedItemActionsV2, base) == 0);
    assert!(
        std::mem::offset_of!(LinkedItemActionsV2, collect_provider)
            == size_of::<LinkedItemActionsV1>()
    );
    assert!(size_of::<LinkedItemActionsV2>() == size_of::<LinkedItemActionsV1>() + word);
};

pub const LINKED_INVENTORY_TRANSFER: &str = "moddedmc:linked_inventory_transfer";

/// Explicit same-save menu and archive access across loaded dimensions.
/// Each member is an embedded table with its own size word.
#[repr(C)]
pub struct LinkedInventoryTransferV1 {
    pub size: usize,
    pub deposit: NativeContainerDepositV1,
    pub withdraw: NativeContainerWithdrawV1,
    pub content: ContentInventoryTransferV1,
    pub archive: ContainerArchiveInsertV2,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(LinkedInventoryTransferV1, size) == 0);
    assert!(std::mem::offset_of!(LinkedInventoryTransferV1, deposit) == word);
    assert!(std::mem::offset_of!(LinkedInventoryTransferV1, withdraw) == 3 * word);
    assert!(std::mem::offset_of!(LinkedInventoryTransferV1, content) == 5 * word);
    assert!(std::mem::offset_of!(LinkedInventoryTransferV1, archive) == 10 * word);
    assert!(size_of::<LinkedInventoryTransferV1>() == 14 * word);
};

pub const CONTENT_INVENTORY_TRANSFER: &str = "moddedmc:content_inventory_transfer";

/// Settle an exact content inventory image with a player or block placement.
#[repr(C)]
pub struct ContentInventoryTransferV1 {
    /// Byte size of this table.
    pub size: usize,
    /// Debit the exact cursor (-1) or a physical player slot (0..35) into the cell.
    pub deposit: unsafe extern "C" fn(
        world: WorldRef,
        player: PlayerRef,
        menu_kind: u64,
        inventory: u64,
        cell: *const ContentEntityEdit,
        expected_cursor: Str,
        player_slot: i32,
        expected_slot: Str,
        count: u8,
    ) -> bool,
    /// Credit the given stack from the cell to the exact cursor or player inventory.
    pub withdraw: unsafe extern "C" fn(
        world: WorldRef,
        player: PlayerRef,
        menu_kind: u64,
        inventory: u64,
        cell: *const ContentEntityEdit,
        expected_cursor: Str,
        moved: Str,
        into_inventory: bool,
    ) -> bool,
    /// Deliver a stack to a player in the same save, without a menu.
    pub to_inventory: unsafe extern "C" fn(
        source: WorldRef,
        player: PlayerRef,
        cell: *const ContentEntityEdit,
        moved: Str,
    ) -> bool,
    /// Place one matching block after player admission, without a menu.
    pub place: unsafe extern "C" fn(
        world: WorldRef,
        player: PlayerRef,
        cell: *const ContentEntityEdit,
        moved: Str,
        position: Pos,
        before: u32,
        after: u32,
    ) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(ContentInventoryTransferV1, size) == 0);
    assert!(std::mem::offset_of!(ContentInventoryTransferV1, deposit) == word);
    assert!(std::mem::offset_of!(ContentInventoryTransferV1, withdraw) == 2 * word);
    assert!(std::mem::offset_of!(ContentInventoryTransferV1, to_inventory) == 3 * word);
    assert!(std::mem::offset_of!(ContentInventoryTransferV1, place) == 4 * word);
    assert!(std::mem::size_of::<ContentInventoryTransferV1>() == 5 * word);
};

/// A 3x3 recipe can leave at most one extra stack per ingredient.
pub const MAX_RESULT_REMAINDERS: usize = 9;

/// Extends v1 with a managed result and its inventory remainders.
#[repr(C)]
pub struct ContentInventoryTransferV2 {
    pub base: ContentInventoryTransferV1,
    /// Settle an exact cell edit, a result and any remainders in one decision.
    pub withdraw_result: unsafe extern "C" fn(
        world: WorldRef,
        player: PlayerRef,
        menu_kind: u64,
        inventory: u64,
        cell: *const ContentEntityEdit,
        expected_cursor: Str,
        result: Str,
        into_inventory: bool,
        remainders: *const Str,
        remainder_count: usize,
    ) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(ContentInventoryTransferV2, base) == 0);
    assert!(std::mem::offset_of!(ContentInventoryTransferV2, withdraw_result) == 5 * word);
    assert!(std::mem::size_of::<ContentInventoryTransferV2>() == 6 * word);
};

pub const CAMPFIRE_INPUTS: &str = "moddedmc:campfire_inputs";

/// One native cooking ingredient and its owned paying machine.
#[repr(C)]
pub struct CampfireInputsV1 {
    pub size: usize,
    pub matches: unsafe extern "C" fn(u32) -> bool,
    /// Pure quote against the currently loaded Campfire and live recipe set.
    pub accepts: unsafe extern "C" fn(WorldRef, Pos, u32, Str) -> bool,
    /// Fill one real free slot and settle the same owned paying cell.
    pub insert: unsafe extern "C" fn(WorldRef, Pos, u32, Str, *const ContentEntityEdit) -> bool,
}

pub const JUKEBOX_RECORDS: &str = "moddedmc:jukebox_records";

/// A typed native record slot and one participating owned content cell.
#[repr(C)]
pub struct JukeboxRecordsV1 {
    pub size: usize,
    /// Read the exact record; a nonempty offer tests whether this loaded box accepts it.
    pub inspect: unsafe extern "C" fn(WorldRef, Pos, u32, Str, Sink) -> bool,
    /// Insert or withdraw one exact physical record with the owned cell's payment.
    pub compare:
        unsafe extern "C" fn(WorldRef, Pos, u32, Str, Str, *const ContentEntityEdit) -> bool,
}

const _: () = assert!(size_of::<JukeboxRecordsV1>() == 3 * size_of::<usize>());

pub const NATIVE_INVENTORY_TRANSFER: &str = "moddedmc:native_inventory_transfer";

/// Transfer between a native slot and player inventory, optionally updating
/// a separate stack's components in the same decision.
#[repr(C)]
pub struct NativeInventoryTransferV1 {
    pub size: usize,
    pub deposit: unsafe extern "C" fn(
        WorldRef,
        PlayerRef,
        *const NativeContainerCredit,
        u32,
        Str,
        *const PlayerSlotEdit,
    ) -> bool,
    pub withdraw: unsafe extern "C" fn(
        WorldRef,
        PlayerRef,
        *const NativeContainerDebit,
        *const PlayerSlotEdit,
    ) -> bool,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(NativeInventoryTransferV1, size) == 0);
    assert!(std::mem::offset_of!(NativeInventoryTransferV1, deposit) == word);
    assert!(std::mem::offset_of!(NativeInventoryTransferV1, withdraw) == 2 * word);
    assert!(size_of::<NativeInventoryTransferV1>() == 3 * word);
};

pub const CATALOGUE_TO_INVENTORY: i32 = -3;
pub const CATALOGUE_TO_CURSOR: i32 = -2;
pub const CATALOGUE_FROM_CURSOR: i32 = -1;

/// Extends v1 with an exact open catalogue, cursor and optional device cost.
#[repr(C)]
pub struct NativeInventoryTransferV2 {
    pub base: NativeInventoryTransferV1,
    /// Supply one storage participant. Nonnegative player ends debit a main slot.
    pub transfer_menu: unsafe extern "C" fn(
        world: WorldRef,
        player: PlayerRef,
        menu_kind: u64,
        inventory: u64,
        cursor: Str,
        native: *const LinkedItemSlot,
        cell: *const ContentEntityEdit,
        moved: Str,
        player_end: i32,
        expected_slot: Str,
        device: *const PlayerSlotEdit,
    ) -> bool,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(NativeInventoryTransferV2, base) == 0);
    assert!(std::mem::offset_of!(NativeInventoryTransferV2, transfer_menu) == 3 * word);
    assert!(size_of::<NativeInventoryTransferV2>() == 4 * word);
};

/// Extends v2 with a physical carried-source deposit without an open menu.
#[repr(C)]
pub struct NativeInventoryTransferV3 {
    pub base: NativeInventoryTransferV2,
    /// Supply one loaded storage endpoint in the same save, an exact carried
    /// slot (0..=35 or offhand 40) and its full preimage.
    pub deposit_carried: unsafe extern "C" fn(
        world: WorldRef,
        player: PlayerRef,
        native: *const LinkedItemSlot,
        cell: *const ContentEntityEdit,
        moved: Str,
        source_slot: u8,
        source: Str,
    ) -> bool,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(NativeInventoryTransferV3, base) == 0);
    assert!(std::mem::offset_of!(NativeInventoryTransferV3, deposit_carried) == 4 * word);
    assert!(size_of::<NativeInventoryTransferV3>() == 5 * word);
};

/// One genuine managed result can fill a plain sided bucket from the same owner's storage cells.
#[repr(C)]
pub struct NativeInventoryTransferV4 {
    pub base: NativeInventoryTransferV3,
    pub fill_catalogue_bucket: unsafe extern "C" fn(
        world: WorldRef,
        player: PlayerRef,
        kind: u64,
        inventory: u64,
        source: *const LinkedItemSlot,
        cells: *const ContentEntityEdit,
        cell_count: usize,
        fluid: Str,
        into_inventory: bool,
        device: *const PlayerSlotEdit,
    ) -> bool,
    /// Check the currently loaded native container without triggering its loot table.
    pub can_inspect_native:
        unsafe extern "C" fn(world: WorldRef, position: Pos, state: u32) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV4, base) == 0);
    assert!(
        std::mem::offset_of!(NativeInventoryTransferV4, fill_catalogue_bucket)
            == size_of::<NativeInventoryTransferV3>()
    );
    assert!(
        std::mem::offset_of!(NativeInventoryTransferV4, can_inspect_native)
            == size_of::<NativeInventoryTransferV3>() + size_of::<usize>()
    );
};

/// Fill a bucket from an owned world interaction without a managed inventory view.
#[repr(C)]
pub struct NativeInventoryTransferV5 {
    pub base: NativeInventoryTransferV4,
    /// Settle the exact bucket payer, owned fluid cells, and inventory-or-ground result together.
    pub fill_player_bucket: unsafe extern "C" fn(
        world: WorldRef,
        player: EntityRef,
        source: *const LinkedItemSlot,
        cells: *const ContentEntityEdit,
        cell_count: usize,
        fluid: Str,
        carried: bool,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV5, base) == 0);
    assert!(
        std::mem::offset_of!(NativeInventoryTransferV5, fill_player_bucket)
            == size_of::<NativeInventoryTransferV4>()
    );
    assert!(
        size_of::<NativeInventoryTransferV5>()
            == size_of::<NativeInventoryTransferV4>() + size_of::<usize>()
    );
};

/// A typed managed bucket result sourced from another world in the same save.
#[repr(C)]
pub struct NativeInventoryTransferV6 {
    pub base: NativeInventoryTransferV5,
    /// Pay one actual plain carried bucket and deliver one filled bucket with the owned fluid edits.
    pub fill_linked_carried_catalogue_bucket: unsafe extern "C" fn(
        source: WorldRef,
        player: PlayerRef,
        menu_kind: u64,
        inventory: u64,
        cursor: Str,
        cells: *const ContentEntityEdit,
        cell_count: usize,
        fluid: Str,
        quick: bool,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV6, base) == 0);
    assert!(
        std::mem::offset_of!(
            NativeInventoryTransferV6,
            fill_linked_carried_catalogue_bucket
        ) == size_of::<NativeInventoryTransferV5>()
    );
    assert!(
        size_of::<NativeInventoryTransferV6>()
            == size_of::<NativeInventoryTransferV5>() + size_of::<usize>()
    );
};

/// Return a paid native water/lava bucket to same-save remote owned cells.
#[repr(C)]
pub struct NativeInventoryTransferV7 {
    pub base: NativeInventoryTransferV6,
    pub deposit_linked_carried_catalogue_bucket: unsafe extern "C" fn(
        destination: WorldRef,
        player: PlayerRef,
        menu_kind: u64,
        inventory: u64,
        cursor: Str,
        cells: *const ContentEntityEdit,
        cell_count: usize,
        fluid: Str,
        source_slot: i32,
        expected_slot: Str,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV7, base) == 0);
    assert!(
        std::mem::offset_of!(
            NativeInventoryTransferV7,
            deposit_linked_carried_catalogue_bucket
        ) == size_of::<NativeInventoryTransferV6>()
    );
    assert!(
        size_of::<NativeInventoryTransferV7>()
            == size_of::<NativeInventoryTransferV6>() + size_of::<usize>()
    );
};

/// One qualified fluid item moved by the current typed catalogue gesture.
#[repr(C)]
pub struct LinkedFluidContainerEdit {
    pub fluid: Str,
    pub components: Str,
    pub amount: u32,
    pub fill_container: bool,
    /// -1 transforms the cursor; 0 through 35 transform the clicked main slot.
    pub source_slot: i32,
    pub expected_slot: Str,
}

/// Exchange a registered singleton fluid container with another dimension of the same save.
#[repr(C)]
pub struct NativeInventoryTransferV8 {
    pub base: NativeInventoryTransferV7,
    pub exchange_linked_catalogue_fluid_container: unsafe extern "C" fn(
        remote: WorldRef,
        player: PlayerRef,
        menu_kind: u64,
        inventory: u64,
        cursor: Str,
        cells: *const ContentEntityEdit,
        cell_count: usize,
        payment: *const LinkedFluidContainerEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV8, base) == 0);
    assert!(
        std::mem::offset_of!(
            NativeInventoryTransferV8,
            exchange_linked_catalogue_fluid_container
        ) == size_of::<NativeInventoryTransferV7>()
    );
    assert!(
        size_of::<NativeInventoryTransferV8>()
            == size_of::<NativeInventoryTransferV7>() + size_of::<usize>()
    );
};

/// Pay one actual native bucket using the linked network rather than a carried bucket.
#[repr(C)]
pub struct NativeInventoryTransferV9 {
    pub base: NativeInventoryTransferV8,
    pub fill_linked_network_catalogue_bucket: unsafe extern "C" fn(
        remote: WorldRef,
        player: PlayerRef,
        menu_kind: u64,
        inventory: u64,
        cursor: Str,
        cells: *const ContentEntityEdit,
        cell_count: usize,
        fluid: Str,
        quick: bool,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV9, base) == 0);
    assert!(
        std::mem::offset_of!(
            NativeInventoryTransferV9,
            fill_linked_network_catalogue_bucket
        ) == size_of::<NativeInventoryTransferV8>()
    );
    assert!(
        size_of::<NativeInventoryTransferV9>()
            == size_of::<NativeInventoryTransferV8>() + size_of::<usize>()
    );
};

/// Exchange one authenticated registered container with a linked sided provider.
/// The provider stages its own grouped/archived preimages; cells belong to the menu owner.
#[repr(C)]
pub struct NativeInventoryTransferV10 {
    pub base: NativeInventoryTransferV9,
    pub supports_linked_fluid_provider: unsafe extern "C" fn(WorldRef, Pos, u8) -> bool,
    pub quote_linked_fluid_provider:
        unsafe extern "C" fn(WorldRef, *const FluidProviderEdit) -> LiveFluidQuote,
    pub exchange_linked_provider_container: unsafe extern "C" fn(
        remote: WorldRef,
        player: PlayerRef,
        menu_kind: u64,
        inventory: u64,
        cursor: Str,
        cells: *const ContentEntityEdit,
        cell_count: usize,
        payment: *const LinkedFluidContainerEdit,
        provider: *const FluidProviderEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV10, base) == 0);
    assert!(
        std::mem::offset_of!(NativeInventoryTransferV10, supports_linked_fluid_provider)
            == size_of::<NativeInventoryTransferV9>()
    );
    assert!(
        size_of::<NativeInventoryTransferV10>()
            == size_of::<NativeInventoryTransferV9>() + 3 * size_of::<usize>()
    );
};

/// A genuine ordinary water or lava bucket in the same linked provider payment.
#[repr(C)]
pub struct NativeInventoryTransferV11 {
    pub base: NativeInventoryTransferV10,
    pub exchange_linked_provider_bucket: unsafe extern "C" fn(
        remote: WorldRef,
        player: PlayerRef,
        menu_kind: u64,
        inventory: u64,
        cursor: Str,
        cells: *const ContentEntityEdit,
        cell_count: usize,
        payment: *const LinkedFluidContainerEdit,
        provider: *const FluidProviderEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV11, base) == 0);
    assert!(
        std::mem::offset_of!(NativeInventoryTransferV11, exchange_linked_provider_bucket)
            == size_of::<NativeInventoryTransferV10>()
    );
    assert!(
        size_of::<NativeInventoryTransferV11>()
            == size_of::<NativeInventoryTransferV10>() + size_of::<usize>()
    );
};

/// A live remote catalogue item operation with one exact owned cell and charged player slot.
#[repr(C)]
pub struct NativeInventoryTransferV12 {
    pub base: NativeInventoryTransferV11,
    pub transfer_linked_catalogue_device: unsafe extern "C" fn(
        WorldRef,
        PlayerRef,
        u64,
        u64,
        Str,
        *const ContentEntityEdit,
        Str,
        i32,
        Str,
        *const PlayerSlotEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV12, base) == 0);
    assert!(
        std::mem::offset_of!(NativeInventoryTransferV12, transfer_linked_catalogue_device)
            == size_of::<NativeInventoryTransferV11>()
    );
    assert!(
        size_of::<NativeInventoryTransferV12>()
            == size_of::<NativeInventoryTransferV11>() + size_of::<usize>()
    );
};

/// One real typed, charged catalogue gesture with loaded route and bank witnesses.
#[repr(C)]
pub struct LinkedCatalogueCohortEdit {
    pub local_guards: *const ContentEntityEdit,
    pub local_count: usize,
    pub remote_cells: *const ContentEntityEdit,
    pub remote_count: usize,
    pub moved: Str,
    pub end: i32,
    pub expected_slot: Str,
    pub device: PlayerSlotEdit,
}

/// Version 13 negotiates one charged gesture spanning an owned banking cohort.
#[repr(C)]
pub struct NativeInventoryTransferV13 {
    pub base: NativeInventoryTransferV12,
    pub transfer_linked_catalogue_cohort: unsafe extern "C" fn(
        WorldRef,
        PlayerRef,
        u64,
        u64,
        Str,
        *const LinkedCatalogueCohortEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV13, base) == 0);
    assert!(
        std::mem::offset_of!(NativeInventoryTransferV13, transfer_linked_catalogue_cohort)
            == size_of::<NativeInventoryTransferV12>()
    );
};

/// One exact registered singleton payer and a bounded linked fluid-bank route.
#[repr(C)]
pub struct LinkedRegisteredBucketEdit {
    pub local_guards: *const ContentEntityEdit,
    pub local_count: usize,
    pub remote_cells: *const ContentEntityEdit,
    pub remote_count: usize,
    pub provider: ItemCapacityWitness,
    pub slot: u32,
    pub fluid: Str,
    pub quick_move: bool,
}

/// Version 14 adds an opted-in registered plain bucket as the linked network payer.
#[repr(C)]
pub struct NativeInventoryTransferV14 {
    pub base: NativeInventoryTransferV13,
    pub fill_linked_registered_bucket: unsafe extern "C" fn(
        WorldRef,
        PlayerRef,
        u64,
        u64,
        Str,
        *const LinkedRegisteredBucketEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV14, base) == 0);
    assert!(
        std::mem::offset_of!(NativeInventoryTransferV14, fill_linked_registered_bucket)
            == size_of::<NativeInventoryTransferV13>()
    );
    assert!(
        size_of::<NativeInventoryTransferV14>()
            == size_of::<NativeInventoryTransferV13>() + size_of::<usize>()
    );
};

/// One real carried bucket, an opted-in physical reservoir, and owned fluid cells.
#[repr(C)]
pub struct PlayerBucketProviderEdit {
    pub provider: FluidProviderEdit,
    pub local_guards: *const ContentEntityEdit,
    pub local_count: usize,
    pub cells: *const ContentEntityEdit,
    pub cell_count: usize,
    pub owned_amount: u32,
}

/// Version 15 adds one same-world physical provider to a carried bucket payout.
#[repr(C)]
pub struct NativeInventoryTransferV15 {
    pub base: NativeInventoryTransferV14,
    pub fill_player_bucket_provider:
        unsafe extern "C" fn(WorldRef, EntityRef, *const PlayerBucketProviderEdit) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV15, base) == 0);
    assert!(
        std::mem::offset_of!(NativeInventoryTransferV15, fill_player_bucket_provider)
            == size_of::<NativeInventoryTransferV14>()
    );
    assert!(
        size_of::<NativeInventoryTransferV15>()
            == size_of::<NativeInventoryTransferV14>() + size_of::<usize>()
    );
};

/// One plain bucket gesture and exact opening-device charge from a linked menu.
#[repr(C)]
pub struct LinkedCatalogueBucketDeviceEdit {
    pub local_guards: *const ContentEntityEdit,
    pub local_count: usize,
    pub remote_cells: *const ContentEntityEdit,
    pub remote_count: usize,
    pub fluid: Str,
    pub end: i32,
    pub expected_slot: Str,
    pub device: PlayerSlotEdit,
}

/// Version 16 adds charged linked plain bucket pickup, return and quick-move.
#[repr(C)]
pub struct NativeInventoryTransferV16 {
    pub base: NativeInventoryTransferV15,
    pub transfer_linked_catalogue_bucket_device: unsafe extern "C" fn(
        WorldRef,
        PlayerRef,
        u64,
        u64,
        Str,
        *const LinkedCatalogueBucketDeviceEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV16, base) == 0);
    assert!(
        std::mem::offset_of!(
            NativeInventoryTransferV16,
            transfer_linked_catalogue_bucket_device
        ) == size_of::<NativeInventoryTransferV15>()
    );
    assert!(
        size_of::<NativeInventoryTransferV16>()
            == size_of::<NativeInventoryTransferV15>() + size_of::<usize>()
    );
};

/// One genuine ordinary carried bucket gesture and two bounded owned digital cohorts.
#[repr(C)]
pub struct LinkedCatalogueBucketCohortEdit {
    pub local_cells: *const ContentEntityEdit,
    pub local_count: usize,
    pub remote_cells: *const ContentEntityEdit,
    pub remote_count: usize,
    pub fluid: Str,
    pub end: i32,
    pub expected_slot: Str,
}

/// Version 17 adds ordinary carried bucket gestures paid by both loaded worlds.
#[repr(C)]
pub struct NativeInventoryTransferV17 {
    pub base: NativeInventoryTransferV16,
    pub transfer_linked_catalogue_bucket_cohort: unsafe extern "C" fn(
        WorldRef,
        PlayerRef,
        u64,
        u64,
        Str,
        *const LinkedCatalogueBucketCohortEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV17, base) == 0);
    assert!(
        std::mem::offset_of!(
            NativeInventoryTransferV17,
            transfer_linked_catalogue_bucket_cohort
        ) == size_of::<NativeInventoryTransferV16>()
    );
    assert!(
        size_of::<NativeInventoryTransferV17>()
            == size_of::<NativeInventoryTransferV16>() + size_of::<usize>()
    );
};

/// One genuine charged item gesture with bounded owned banks and route witnesses.
#[repr(C)]
pub struct LinkedCatalogueDeviceSplitEdit {
    pub local_cells: *const ContentEntityEdit,
    pub local_count: usize,
    pub remote_cells: *const ContentEntityEdit,
    pub remote_count: usize,
    pub moved: Str,
    pub end: i32,
    pub expected_slot: Str,
    pub device: PlayerSlotEdit,
}

/// Version 18 adds charged item gestures that use an owned Receiver-side bank.
#[repr(C)]
pub struct NativeInventoryTransferV18 {
    pub base: NativeInventoryTransferV17,
    pub transfer_linked_catalogue_device_split: unsafe extern "C" fn(
        WorldRef,
        PlayerRef,
        u64,
        u64,
        Str,
        *const LinkedCatalogueDeviceSplitEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV18, base) == 0);
    assert!(
        std::mem::offset_of!(
            NativeInventoryTransferV18,
            transfer_linked_catalogue_device_split
        ) == size_of::<NativeInventoryTransferV17>()
    );
    assert!(
        size_of::<NativeInventoryTransferV18>()
            == size_of::<NativeInventoryTransferV17>() + size_of::<usize>()
    );
};

/// One paid ordinary carried bucket gesture with two owned digital cohorts.
#[repr(C)]
pub struct LinkedCatalogueBucketDeviceSplitEdit {
    pub bucket: LinkedCatalogueBucketCohortEdit,
    pub device: PlayerSlotEdit,
}

/// Version 19 charges the real opening device for a two-owned-world bucket gesture.
#[repr(C)]
pub struct NativeInventoryTransferV19 {
    pub base: NativeInventoryTransferV18,
    pub transfer_linked_catalogue_bucket_device_split: unsafe extern "C" fn(
        WorldRef,
        PlayerRef,
        u64,
        u64,
        Str,
        *const LinkedCatalogueBucketDeviceSplitEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV19, base) == 0);
    assert!(
        std::mem::offset_of!(
            NativeInventoryTransferV19,
            transfer_linked_catalogue_bucket_device_split
        ) == size_of::<NativeInventoryTransferV18>()
    );
    assert!(
        size_of::<NativeInventoryTransferV19>()
            == size_of::<NativeInventoryTransferV18>() + size_of::<usize>()
    );
};

/// One native item catalogue gesture after a direct two-leg same-save relay.
#[repr(C)]
pub struct RelayedCatalogueEdit {
    pub local: [ContentEntityEdit; 5],
    pub transit: [ContentEntityEdit; 2],
    pub moved: Str,
    pub end: i32,
    pub expected_slot: Str,
}

/// The ordinary opening device and payer share a world; the other world is read-only.
#[repr(C)]
pub struct NativeInventoryTransferV20 {
    pub base: NativeInventoryTransferV19,
    pub transfer_relayed_catalogue: unsafe extern "C" fn(
        WorldRef,
        PlayerRef,
        u64,
        u64,
        Str,
        *const RelayedCatalogueEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV20, base) == 0);
    assert!(
        std::mem::offset_of!(NativeInventoryTransferV20, transfer_relayed_catalogue)
            == size_of::<NativeInventoryTransferV19>()
    );
    assert!(
        size_of::<NativeInventoryTransferV20>()
            == size_of::<NativeInventoryTransferV19>() + size_of::<usize>()
    );
};

/// One monitored bucket funded by a registered item site plus a physical fluid site and owned cells.
#[repr(C)]
pub struct PlayerRegisteredBucketProviderEdit {
    pub provider: FluidProviderEdit,
    pub payer: ItemCapacityWitness,
    pub slot: u32,
    pub guards: [ContentEntityEdit; 4],
    pub cells: *const ContentEntityEdit,
    pub cell_count: usize,
    pub owned_amount: u32,
}

/// Version 21 pays a same-world front use from two distinct opted-in provider cells.
#[repr(C)]
pub struct NativeInventoryTransferV21 {
    pub base: NativeInventoryTransferV20,
    pub fill_player_registered_bucket_provider: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const PlayerRegisteredBucketProviderEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV21, base) == 0);
    assert!(
        std::mem::offset_of!(
            NativeInventoryTransferV21,
            fill_player_registered_bucket_provider
        ) == size_of::<NativeInventoryTransferV20>()
    );
    assert!(
        size_of::<NativeInventoryTransferV21>()
            == size_of::<NativeInventoryTransferV20>() + size_of::<usize>()
    );
};

/// An ordinary network-owned or physical plain bucket plus a measured fluid provider.
#[repr(C)]
pub struct PlayerNetworkBucketProviderEdit {
    pub provider: FluidProviderEdit,
    pub native: *const LinkedItemSlot,
    pub guards: *const ContentEntityEdit,
    pub guard_count: usize,
    pub cells: *const ContentEntityEdit,
    pub cell_count: usize,
    pub owned_amount: u32,
}

/// Version 22 settles a native or owned payer using the same front-interaction journal.
#[repr(C)]
pub struct NativeInventoryTransferV22 {
    pub base: NativeInventoryTransferV21,
    pub fill_player_network_bucket_provider:
        unsafe extern "C" fn(WorldRef, EntityRef, *const PlayerNetworkBucketProviderEdit) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV22, base) == 0);
    assert!(
        std::mem::offset_of!(
            NativeInventoryTransferV22,
            fill_player_network_bucket_provider
        ) == size_of::<NativeInventoryTransferV21>()
    );
    assert!(
        size_of::<NativeInventoryTransferV22>()
            == size_of::<NativeInventoryTransferV21>() + size_of::<usize>()
    );
};

/// Two direct ordinary owned item banks with their exact local and source route images.
#[repr(C)]
pub struct LinkedCatalogueItemPairEdit {
    /// Grid, Receiver, local Storage Block.
    pub local: [ContentEntityEdit; 3],
    /// Transmitter, Controller, source Storage Block.
    pub remote: [ContentEntityEdit; 3],
    pub moved: Str,
    pub end: i32,
    pub expected_slot: Str,
}

/// Version 23 commits one uncharged ordinary item gesture across both worlds.
#[repr(C)]
pub struct NativeInventoryTransferV23 {
    pub base: NativeInventoryTransferV22,
    pub transfer_linked_catalogue_item_pair: unsafe extern "C" fn(
        WorldRef,
        PlayerRef,
        u64,
        u64,
        Str,
        *const LinkedCatalogueItemPairEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeInventoryTransferV23, base) == 0);
    assert!(
        std::mem::offset_of!(
            NativeInventoryTransferV23,
            transfer_linked_catalogue_item_pair
        ) == size_of::<NativeInventoryTransferV22>()
    );
    assert!(
        size_of::<NativeInventoryTransferV23>()
            == size_of::<NativeInventoryTransferV22>() + size_of::<usize>()
    );
};

pub const NATIVE_CONTAINER_DEPOSIT: &str = "moddedmc:native_container_deposit";

/// One exact sided destination for a cursor or inventory deposit.
#[repr(C)]
pub struct NativeContainerCredit {
    pub position: Pos,
    pub state: u32,
    pub slot: u32,
    pub face: u8,
    pub count: u8,
    pub expected: Str,
}

/// Deposit a cursor or main inventory stack into a native container in one journal decision.
#[repr(C)]
pub struct NativeContainerDepositV1 {
    pub size: usize,
    /// Player slot -1 debits the cursor. Slots 0 through 35 debit the main inventory.
    pub deposit: unsafe extern "C" fn(
        world: WorldRef,
        player: PlayerRef,
        menu_kind: u64,
        inventory: u64,
        credit: *const NativeContainerCredit,
        expected_cursor: Str,
        player_slot: i32,
        expected_slot: Str,
    ) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(NativeContainerDepositV1, size) == 0);
    assert!(std::mem::offset_of!(NativeContainerDepositV1, deposit) == word);
    assert!(std::mem::size_of::<NativeContainerDepositV1>() == 2 * word);
    assert!(std::mem::offset_of!(NativeContainerCredit, position) == 0);
    assert!(std::mem::offset_of!(NativeContainerCredit, state) == 12);
    assert!(std::mem::offset_of!(NativeContainerCredit, slot) == 16);
    assert!(std::mem::offset_of!(NativeContainerCredit, face) == 20);
    assert!(std::mem::offset_of!(NativeContainerCredit, count) == 21);
    assert!(std::mem::offset_of!(NativeContainerCredit, expected) == 24);
    assert!(std::mem::size_of::<NativeContainerCredit>() == 24 + 2 * word);
};

pub const NATIVE_CONTAINER_WITHDRAW: &str = "moddedmc:native_container_withdraw";

/// An exact debit from a loaded native container's logical slot.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeContainerDebit {
    pub position: Pos,
    pub state: u32,
    pub slot: u32,
    pub face: u8,
    pub count: u8,
    pub expected: Str,
}

/// Optional stationary machine placement from one exact native sided source.
pub const MACHINE_NATIVE_ITEM_PLACEMENT: &str = "moddedmc:machine_native_item_placement";

/// Exact optional machine-owned native slot and selected placement transaction.
#[repr(C)]
pub struct MachineNativeItemPlacementV1 {
    pub size: usize,
    /// A genuine owning machine tick pays one native block item from its loaded
    /// attached provider. Pin exactly three unchanged owned route cells while
    /// committing the native-selected placement and exact source debit together.
    pub place: unsafe extern "C" fn(
        world: WorldRef,
        debit: *const NativeContainerDebit,
        guards: *const ContentEntityEdit,
        guard_count: usize,
        position: Pos,
        face: u8,
        hit: Vec3,
        yaw: f32,
        pitch: f32,
    ) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(MachineNativeItemPlacementV1, size) == 0);
    assert!(std::mem::offset_of!(MachineNativeItemPlacementV1, place) == word);
    assert!(std::mem::size_of::<MachineNativeItemPlacementV1>() == 2 * word);
};

/// Withdraw a native container stack into an open player's menu or inventory.
#[repr(C)]
pub struct NativeContainerWithdrawV1 {
    pub size: usize,
    /// Debit one complete exact native slot preimage and deliver its items
    /// to the exact open menu's cursor or the player's inventory with overflow.
    pub withdraw: unsafe extern "C" fn(
        world: WorldRef,
        player: PlayerRef,
        menu_kind: u64,
        inventory: u64,
        debit: *const NativeContainerDebit,
        expected_cursor: Str,
        into_inventory: bool,
    ) -> bool,
}

/// Adds a player inventory delivery path independent of any native menu.
#[repr(C)]
pub struct NativeContainerWithdrawV2 {
    pub base: NativeContainerWithdrawV1,
    pub withdraw_to_inventory:
        unsafe extern "C" fn(WorldRef, PlayerRef, *const NativeContainerDebit) -> bool,
}

/// Adds a native-slot debit with an exact plain block placement.
#[repr(C)]
pub struct NativeContainerWithdrawV3 {
    pub base: NativeContainerWithdrawV2,
    pub withdraw_to_cell: unsafe extern "C" fn(
        WorldRef,
        PlayerRef,
        *const NativeContainerDebit,
        Pos,
        u32,
        u32,
    ) -> bool,
}

/// Adds cross-dimension delivery and exact native placement with replayable block entities.
#[repr(C)]
pub struct NativeContainerWithdrawV4 {
    pub base: NativeContainerWithdrawV3,
    pub withdraw_to_remote_inventory:
        unsafe extern "C" fn(WorldRef, PlayerRef, *const NativeContainerDebit) -> bool,
    pub place_from_container: unsafe extern "C" fn(
        WorldRef,
        PlayerRef,
        *const NativeContainerDebit,
        Pos,
        u32,
        u32,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NativeContainerWithdrawV2, base) == 0);
    assert!(
        std::mem::offset_of!(NativeContainerWithdrawV2, withdraw_to_inventory)
            == size_of::<NativeContainerWithdrawV1>()
    );
    assert!(std::mem::offset_of!(NativeContainerWithdrawV3, base) == 0);
    assert!(
        std::mem::offset_of!(NativeContainerWithdrawV3, withdraw_to_cell)
            == size_of::<NativeContainerWithdrawV2>()
    );
    assert!(std::mem::offset_of!(NativeContainerWithdrawV4, base) == 0);
    assert!(
        std::mem::offset_of!(NativeContainerWithdrawV4, withdraw_to_remote_inventory)
            == size_of::<NativeContainerWithdrawV3>()
    );
    assert!(
        std::mem::offset_of!(NativeContainerWithdrawV4, place_from_container)
            == size_of::<NativeContainerWithdrawV3>() + size_of::<usize>()
    );
};

pub const ENERGY_WORLD: &str = "moddedmc:energy_world";

/// World energy plans for a loaded port and exact preimage.
#[repr(C)]
pub struct EnergyWorldV1 {
    pub size: usize,
    pub plan: unsafe extern "C" fn(WorldRef, Pos, u8, u32, u64, Str, i64, bool, Sink) -> bool,
}

/// Adds journaled transit through furnace-family and hopper inventories.
#[repr(C)]
pub struct MixedItemTransferV2 {
    pub size: usize,
    /// Version 1 semantics, with journaled furnace-family and hopper inventory.
    pub compare: MixedItemCompare,
}

/// Adds journaled transfers through loaded Crafter inventories.
#[repr(C)]
pub struct MixedItemTransferV3 {
    pub size: usize,
    /// Version 2 semantics with the Crafter's slot and machine state checks.
    pub compare: MixedItemCompare,
}

const _: () = {
    assert!(std::mem::offset_of!(MixedItemTransferV3, size) == 0);
    assert!(std::mem::offset_of!(MixedItemTransferV3, compare) == size_of::<usize>());
    assert!(size_of::<MixedItemTransferV3>() == size_of::<MixedItemTransferV2>());
};

/// The exact selected native automation vehicle, in one loaded neighbouring cell.
/// The identity is rechecked against that cell before either simulation or commit.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct AdjacentItemInventory {
    pub entity: [u8; 16],
    pub state: u32,
    pub slots: u32,
}

/// Adds the vanilla automation-vehicle alternative to a missing sided block handler.
#[repr(C)]
pub struct MixedItemTransferV4 {
    pub base: MixedItemTransferV3,
    /// Select one eligible vehicle intersecting this exact cell, and emit occupied slots.
    /// Returns false for unloaded cells and whenever a sided block handler exists.
    pub adjacent: unsafe extern "C" fn(WorldRef, Pos, u8, *mut AdjacentItemInventory, Sink) -> bool,
    /// Simulate crediting one slot of the selected vehicle, returning the accepted count.
    pub adjacent_accepts:
        unsafe extern "C" fn(WorldRef, Pos, *const AdjacentItemInventory, u32, Str) -> u32,
    /// Settle the exact vehicle stack and the registered content preimages in one decision.
    pub compare_adjacent: unsafe extern "C" fn(
        WorldRef,
        Pos,
        u8,
        *const AdjacentItemInventory,
        u32,
        Str,
        Str,
        bool,
        *const ContentEntityEdit,
        usize,
    ) -> bool,
}

/// Pair a selected native vehicle transfer with an owned, placed archive.
#[repr(C)]
pub struct MixedItemTransferV5 {
    pub base: MixedItemTransferV4,
    /// Compare one exact vehicle slot and existing archive under unchanged owned cell guards.
    pub compare_adjacent_archive: unsafe extern "C" fn(
        WorldRef,
        Pos,
        u8,
        *const AdjacentItemInventory,
        u32,
        Str,
        Str,
        bool,
        *const ContentEntityEdit,
        usize,
        *const OutputArchiveEdit,
    ) -> bool,
}

/// Debit a selected native vehicle while only reading the owning placed archive.
#[repr(C)]
pub struct MixedItemTransferV6 {
    pub base: MixedItemTransferV5,
    /// Debit exactly one sided vehicle slot under unchanged owned cells and an archive witness.
    pub compare_adjacent_archive_debit: unsafe extern "C" fn(
        WorldRef,
        Pos,
        u8,
        *const AdjacentItemInventory,
        u32,
        Str,
        Str,
        *const ContentEntityEdit,
        usize,
        *const GuardedArchiveWitness,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(MixedItemTransferV4, base) == 0);
    assert!(
        std::mem::offset_of!(MixedItemTransferV4, adjacent) == size_of::<MixedItemTransferV3>()
    );
    assert!(std::mem::offset_of!(MixedItemTransferV5, base) == 0);
    assert!(
        std::mem::offset_of!(MixedItemTransferV5, compare_adjacent_archive)
            == size_of::<MixedItemTransferV4>()
    );
    assert!(
        size_of::<MixedItemTransferV5>() == size_of::<MixedItemTransferV4>() + size_of::<usize>()
    );
    assert!(std::mem::offset_of!(MixedItemTransferV6, base) == 0);
    assert!(
        std::mem::offset_of!(MixedItemTransferV6, compare_adjacent_archive_debit)
            == size_of::<MixedItemTransferV5>()
    );
    assert!(
        size_of::<MixedItemTransferV6>() == size_of::<MixedItemTransferV5>() + size_of::<usize>()
    );
};
/// Credit several real slots of a single passive inventory from its contacting face.
pub const MIXED_ITEM_BATCH: &str = "moddedmc:mixed_item_batch";

/// A positive, exact item stack to credit to one previously observed logical slot.
#[repr(C)]
pub struct MixedItemCredit {
    pub slot: u32,
    pub expected: Str,
    pub offered: Str,
}

/// Credits-only full input batch paired with a real neighboring content transaction.
#[repr(C)]
pub struct MixedItemBatchV1 {
    pub size: usize,
    /// In the serial world tick, add every slot credit and compare the connected content
    /// participants in one decision. No extraction, replacement, compound or deferred receiver.
    pub compare: unsafe extern "C" fn(
        WorldRef,
        Pos,
        u8,
        u32,
        bool,
        *const MixedItemCredit,
        usize,
        *const ContentEntityEdit,
        usize,
    ) -> bool,
}

/// Version 2 accepts the same credits in right-before-left logical order for an
/// ordinary reciprocal double chest. V1 still accepts only a 27-slot receiver.
pub type MixedItemBatchV2 = MixedItemBatchV1;

/// Optional passive-inventory batch. Contact and container view are separate
/// directions measured from the receiver. No unsided view is accepted.
pub const ADJACENT_MIXED_ITEM_BATCH: &str = "moddedmc:adjacent_mixed_item_batch";

/// Atomic credits to one 27-slot vanilla receiver from a physically touching owned payer.
#[repr(C)]
pub struct AdjacentMixedItemBatchV1 {
    /// Byte length of this table.
    pub size: usize,
    /// One actual touching payer and one selected receiver face. Match exact
    /// slot preimages and owned content cells in a single durable decision.
    pub compare: unsafe extern "C" fn(
        WorldRef,
        Pos,
        u8,
        u8,
        u32,
        bool,
        *const MixedItemCredit,
        usize,
        *const ContentEntityEdit,
        usize,
    ) -> bool,
}

pub const GUARDED_ARCHIVE_TRANSFER: &str = "moddedmc:guarded_archive_transfer";

/// Settle one native inventory slot and a saved archive under a loaded carrier guard.
#[repr(C)]
pub struct GuardedArchiveTransferV1 {
    pub size: usize,
    /// Insert into the native slot when true, otherwise extract from it.
    pub compare: unsafe extern "C" fn(
        WorldRef,
        *const LinkedItemSlot,
        Str,
        bool,
        *const OutputCellGuard,
        *const OutputArchiveEdit,
    ) -> bool,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(GuardedArchiveTransferV1, size) == 0);
    assert!(std::mem::offset_of!(GuardedArchiveTransferV1, compare) == word);
    assert!(size_of::<GuardedArchiveTransferV1>() == 2 * word);
};

/// V2 extends V1 with one unmodified, reciprocal pair of registered chest
/// halves guarding the same native inventory delta and existing archive edit.
#[repr(C)]
pub struct GuardedArchiveTransferV2 {
    pub base: GuardedArchiveTransferV1,
    pub compare_pair: unsafe extern "C" fn(
        WorldRef,
        *const LinkedItemSlot,
        Str,
        bool,
        *const OutputCellGuard,
        *const OutputCellGuard,
        *const OutputArchiveEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(GuardedArchiveTransferV2, base) == 0);
    assert!(
        std::mem::offset_of!(GuardedArchiveTransferV2, compare_pair)
            == size_of::<GuardedArchiveTransferV1>()
    );
    assert!(size_of::<GuardedArchiveTransferV2>() == 3 * size_of::<usize>());
};

pub const GUARDED_ITEM_DEBIT: &str = "moddedmc:guarded_item_debit";

/// Present canonical archive image used only to authorize a native debit.
#[repr(C)]
pub struct GuardedArchiveWitness {
    pub key: u64,
    pub expected: Str,
}

/// Append an exact witnessed archive debit while retaining the original comparison.
#[repr(C)]
pub struct GuardedItemDebitV2 {
    pub base: GuardedItemDebitV1,
    pub compare_archive: unsafe extern "C" fn(
        WorldRef,
        *const LinkedItemSlot,
        Str,
        *const ContentEntityEdit,
        usize,
        *const GuardedArchiveWitness,
    ) -> bool,
}

/// Consume an exact native slot stack under content block entity guards.
#[repr(C)]
pub struct GuardedItemDebitV1 {
    pub size: usize,
    /// Extract only. Exact content preimages can guard a debit without changing.
    pub compare: MixedItemCompare,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(GuardedItemDebitV1, size) == 0);
    assert!(std::mem::offset_of!(GuardedItemDebitV1, compare) == word);
    assert!(std::mem::size_of::<GuardedItemDebitV1>() == 2 * word);
};

/// An opted-in exact read, never a transfer or a loan of foreign tick authority.
pub const FLUID_STOCK_VIEW: &str = "moddedmc:fluid_stock_view";
pub const FLUID_STOCK_UNSUPPORTED: u8 = 0;
pub const FLUID_STOCK_REFUSED: u8 = 1;
pub const FLUID_STOCK_LOADED: u8 = 2;

/// The exact typed resource and observed physical cell for a read-only measure.
#[repr(C)]
pub struct FluidStockRequest {
    pub position: Pos,
    pub face: u8,
    pub state: u32,
    /// Zero only when reading a native fluid cell with no block entity.
    pub incarnation: u64,
    pub expected: Str,
    pub fluid: Str,
    pub components: Str,
}

/// Loaded quantity and canonical physical bank, or a distinct refusal status.
#[repr(C)]
pub struct FluidStockAmount {
    pub status: u8,
    /// The physical owner of the reservoir, not necessarily the exposed side.
    pub bank: Pos,
    pub amount: u32,
}

/// Pure exact stock reads from loaded native cells or explicitly opted-in providers.
#[repr(C)]
pub struct FluidStockViewV1 {
    pub size: usize,
    pub read:
        unsafe extern "C" fn(WorldRef, WorldRef, *const FluidStockRequest) -> FluidStockAmount,
}

/// Optional enumeration for one base fluid, preserving each actual variant.
#[repr(C)]
pub struct FluidStockViewV2 {
    pub base: FluidStockViewV1,
    /// The request's component span is empty. The returned bank is canonical
    /// for all rows visited; `amount` in the result is unused in this mode.
    pub variants: unsafe extern "C" fn(
        WorldRef,
        WorldRef,
        *const FluidStockRequest,
        *mut c_void,
        crate::services::item_fluid::Visit,
    ) -> FluidStockAmount,
}

const _: () = {
    assert!(std::mem::offset_of!(FluidStockViewV2, base) == 0);
    assert!(std::mem::offset_of!(FluidStockViewV2, variants) == size_of::<FluidStockViewV1>());
};

pub const MIXED_FLUID_TRANSFER: &str = "moddedmc:mixed_fluid_transfer";

/// A loaded vanilla bucket transition and an exact, already-funded mod archive.
pub const ARCHIVE_BUCKET: &str = "moddedmc:archive_bucket";

/// The Host selects and journals one native bucket state with a funded archive.
#[repr(C)]
pub struct ArchiveBucketV1 {
    pub size: usize,
    /// Actions 0/1 empty water/lava; 2/3 fill water/lava. The caller cannot
    /// supply a block postimage. Invalid, unchanged or unsupported cells refuse.
    pub compare: unsafe extern "C" fn(WorldRef, Pos, u32, u8, *const OutputArchiveEdit) -> bool,
}

/// Motion of the one filled bucket that could not fit in the moving carrier.
#[repr(C)]
pub struct ArchiveBucketOverflow {
    pub position: Vec3,
    pub velocity: Vec3,
}

/// V2 accepts registered sources and a single native-derived pickup overflow.
#[repr(C)]
pub struct ArchiveBucketV2 {
    pub v1: ArchiveBucketV1,
    pub compare_source: unsafe extern "C" fn(
        WorldRef,
        Pos,
        u32,
        Str,
        bool,
        *const ArchiveBucketOverflow,
        *const OutputArchiveEdit,
    ) -> bool,
}

#[repr(C)]
pub struct MixedFluidTransferV1 {
    pub size: usize,
    /// Commit exactly amount mB with the caller's content entity edits.
    /// World fluid cells use incarnation zero and empty expected_entity and
    /// components. A registered tank uses its full exact entity snapshot.
    pub compare: unsafe extern "C" fn(
        world: WorldRef,
        position: Pos,
        face: u8,
        expected_state: u32,
        incarnation: u64,
        expected_entity: Str,
        fluid: Str,
        components: Str,
        amount: u32,
        insert: bool,
        entities: *const ContentEntityEdit,
        count: usize,
    ) -> bool,
}

/// An exact loaded fluid provider preimage and a proposed insertion or extraction.
#[repr(C)]
pub struct FluidProviderEdit {
    pub position: Pos,
    pub face: u8,
    pub state: u32,
    pub incarnation: u64,
    pub expected: Str,
    pub fluid: Str,
    pub components: Str,
    pub amount: u32,
    pub insert: bool,
}

/// The mixed fluid transfer prefix plus planning for a loaded provider.
#[repr(C)]
pub struct MixedFluidTransferV2 {
    pub base: MixedFluidTransferV1,
    /// Emit a proposed replacement for the exact loaded provider snapshot.
    pub plan: unsafe extern "C" fn(WorldRef, *const FluidProviderEdit, Sink) -> bool,
}

/// A complete preimage for a loaded plain world-fluid cell.
#[repr(C)]
pub struct PlayerFluidCell {
    pub position: Pos,
    pub state: u32,
    pub fluid: Str,
    pub insert: bool,
}

/// Adds one bucket-size world-fluid exchange with exact player slot edits.
#[repr(C)]
pub struct MixedFluidTransferV3 {
    pub base: MixedFluidTransferV2,
    pub compare_player: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const PlayerFluidCell,
        *const PlayerSlotEdit,
        usize,
    ) -> bool,
}

/// Pay native-selected machine fluid placement from exact digital source images.
pub type PlaceFluidSource =
    unsafe extern "C" fn(WorldRef, Pos, u32, Str, *const ContentEntityEdit, usize) -> bool;

/// Adds opt-in ordinary fluid-source placement with exact digital source edits.
#[repr(C)]
pub struct MixedFluidTransferV4 {
    pub base: MixedFluidTransferV3,
    /// Place one whole supported bucket into this exact loaded world cell.
    pub place_source:
        unsafe extern "C" fn(WorldRef, Pos, u32, Str, *const ContentEntityEdit, usize) -> bool,
}

/// Appends released machine placement into native water containers; older
/// operations keep their original source-only and evaporation rules.
#[repr(C)]
pub struct MixedFluidTransferV5 {
    pub base: MixedFluidTransferV4,
    pub place_machine_source: PlaceFluidSource,
}

/// A live owned fluid provider can distinguish absence from a refused quote.
pub const LIVE_FLUID_UNSUPPORTED: u8 = 0;
pub const LIVE_FLUID_REFUSED: u8 = 1;
pub const LIVE_FLUID_ADMITTED: u8 = 2;

/// The actual exact typed amount and provider cell budget, in one quote.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LiveFluidQuote {
    pub status: u8,
    pub provider_cells: u8,
    pub amount: u32,
}

/// Append optional live owned-group settlement. The previous single-cell
/// plan, native fluid and machine placement offsets remain unchanged.
#[repr(C)]
pub struct MixedFluidTransferV6 {
    pub base: MixedFluidTransferV5,
    pub quote_live: unsafe extern "C" fn(WorldRef, *const FluidProviderEdit) -> LiveFluidQuote,
    pub compare_live: unsafe extern "C" fn(
        WorldRef,
        *const FluidProviderEdit,
        *const ContentEntityEdit,
        usize,
    ) -> u8,
}

/// Optional same-world live provider insertion that counts only retained stock.
#[repr(C)]
pub struct MixedFluidTransferV7 {
    pub base: MixedFluidTransferV6,
    pub quote_retained: unsafe extern "C" fn(WorldRef, *const FluidProviderEdit) -> LiveFluidQuote,
    pub compare_retained: unsafe extern "C" fn(
        WorldRef,
        *const FluidProviderEdit,
        *const ContentEntityEdit,
        usize,
    ) -> u8,
}

const _: () = {
    assert!(std::mem::offset_of!(MixedFluidTransferV7, base) == 0);
    assert!(
        std::mem::offset_of!(MixedFluidTransferV7, quote_retained)
            == size_of::<MixedFluidTransferV6>()
    );
    assert!(std::mem::offset_of!(MixedFluidTransferV6, base) == 0);
    assert!(
        std::mem::offset_of!(MixedFluidTransferV6, quote_live) == size_of::<MixedFluidTransferV5>()
    );
    assert!(std::mem::offset_of!(MixedFluidTransferV5, base) == 0);
    assert!(
        std::mem::offset_of!(MixedFluidTransferV5, place_machine_source)
            == size_of::<MixedFluidTransferV4>()
    );
    assert!(std::mem::offset_of!(MixedFluidTransferV4, base) == 0);
    assert!(
        std::mem::offset_of!(MixedFluidTransferV4, place_source)
            == size_of::<MixedFluidTransferV3>()
    );
    assert!(std::mem::offset_of!(MixedFluidTransferV3, base) == 0);
    assert!(
        std::mem::offset_of!(MixedFluidTransferV3, compare_player)
            == size_of::<MixedFluidTransferV2>()
    );
};

pub const LINKED_FLUID_TRANSFER: &str = "moddedmc:linked_fluid_transfer";

/// One exact loaded native cauldron and the plain amount to take or insert.
#[repr(C)]
pub struct LinkedNativeFluidEdit {
    pub position: Pos,
    pub face: u8,
    pub expected_state: u32,
    pub fluid: Str,
    pub amount: u32,
    pub insert: bool,
}

pub type LinkedNativeFluidFn = unsafe extern "C" fn(
    local: WorldRef,
    cell: *const LinkedNativeFluidEdit,
    local_guards: *const ContentEntityEdit,
    local_count: usize,
    remote: WorldRef,
    remote_cells: *const ContentEntityEdit,
    remote_count: usize,
) -> bool;

/// One same-save native cauldron exchange through an owned linked machine.
#[repr(C)]
pub struct LinkedFluidTransferV1 {
    pub size: usize,
    /// Unchanged local witnesses contain the adjacent machine; remote cells
    /// include its exact linked stock and any read-only route witnesses.
    pub compare_native_cell: unsafe extern "C" fn(
        local: WorldRef,
        tank: *const LinkedNativeFluidEdit,
        local_guards: *const ContentEntityEdit,
        local_count: usize,
        remote: WorldRef,
        remote_cells: *const ContentEntityEdit,
        remote_count: usize,
    ) -> bool,
}

/// Version 2 keeps the cauldron path and admits a real linked Constructor.
#[repr(C)]
pub struct LinkedFluidTransferV2 {
    pub base: LinkedFluidTransferV1,
    pub compare_machine_source: LinkedNativeFluidFn,
}

/// Version 3 adds exact native source removal by an owned linked Destructor.
#[repr(C)]
pub struct LinkedFluidTransferV3 {
    pub base: LinkedFluidTransferV2,
    pub compare_machine_drain: LinkedNativeFluidFn,
}

/// Version 4 couples one native cauldron to an opted-in linked sided provider.
#[repr(C)]
pub struct LinkedFluidTransferV4 {
    pub base: LinkedFluidTransferV3,
    pub compare_cauldron_provider: unsafe extern "C" fn(
        local: WorldRef,
        cauldron: *const LinkedNativeFluidEdit,
        local_guards: *const ContentEntityEdit,
        local_count: usize,
        remote: WorldRef,
        remote_guards: *const ContentEntityEdit,
        remote_count: usize,
        provider: *const FluidProviderEdit,
    ) -> bool,
}

/// Version 5 couples an opted-in local provider to owned linked digital cells.
#[repr(C)]
pub struct LinkedFluidTransferV5 {
    pub base: LinkedFluidTransferV4,
    pub compare_local_provider: unsafe extern "C" fn(
        local: WorldRef,
        provider: *const FluidProviderEdit,
        local_guards: *const ContentEntityEdit,
        local_count: usize,
        remote: WorldRef,
        remote_cells: *const ContentEntityEdit,
        remote_count: usize,
    ) -> bool,
}

/// Version 6 couples one native source placement or drain to owned banks on both sides.
#[repr(C)]
pub struct LinkedFluidTransferV6 {
    pub base: LinkedFluidTransferV5,
    pub compare_machine_source_cohort: LinkedNativeFluidFn,
}

const _: () = {
    assert!(std::mem::offset_of!(LinkedFluidTransferV6, base) == 0);
    assert!(
        std::mem::offset_of!(LinkedFluidTransferV6, compare_machine_source_cohort)
            == size_of::<LinkedFluidTransferV5>()
    );
    assert!(
        size_of::<LinkedFluidTransferV6>()
            == size_of::<LinkedFluidTransferV5>() + size_of::<usize>()
    );
    assert!(std::mem::offset_of!(LinkedFluidTransferV5, base) == 0);
    assert!(
        std::mem::offset_of!(LinkedFluidTransferV5, compare_local_provider)
            == size_of::<LinkedFluidTransferV4>()
    );
    assert!(
        size_of::<LinkedFluidTransferV5>()
            == size_of::<LinkedFluidTransferV4>() + size_of::<usize>()
    );
    assert!(
        std::mem::offset_of!(LinkedFluidTransferV2, compare_machine_source)
            == size_of::<LinkedFluidTransferV1>()
    );
    assert!(std::mem::offset_of!(LinkedFluidTransferV4, base) == 0);
    assert!(
        std::mem::offset_of!(LinkedFluidTransferV4, compare_cauldron_provider)
            == size_of::<LinkedFluidTransferV3>()
    );
    assert!(
        size_of::<LinkedFluidTransferV4>()
            == size_of::<LinkedFluidTransferV3>() + size_of::<usize>()
    );
};

#[repr(C)]
pub struct MultiEntityCasV1Archive {
    pub base: MultiEntityCasV1,
    /// Compare the cells and one registered archive in the same durable decision.
    pub compare_archive: unsafe extern "C" fn(
        WorldRef,
        *const ContentEntityEdit,
        usize,
        *const OutputArchiveEdit,
    ) -> bool,
}

/// The v1 prefix plus a direct player participant outside managed menus.
#[repr(C)]
pub struct MultiEntityCasV2 {
    pub size: usize,
    pub compare: unsafe extern "C" fn(WorldRef, *const ContentEntityEdit, usize) -> bool,
    pub compare_archive: unsafe extern "C" fn(
        WorldRef,
        *const ContentEntityEdit,
        usize,
        *const OutputArchiveEdit,
    ) -> bool,
    pub compare_player: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const PlayerSlotEdit,
        usize,
        *const ContentEntityEdit,
        usize,
        *const OutputArchiveEdit,
    ) -> bool,
}

/// A direct player transaction involving exact loaded block-state images.
pub type PlayerCellStateCompare = unsafe extern "C" fn(
    WorldRef,
    EntityRef,
    *const PlayerSlotEdit,
    usize,
    *const OutputCellEdit,
    usize,
    *const OutputArchiveEdit,
) -> bool;

/// Adds journaled placement into exact previously replaceable cells.
#[repr(C)]
pub struct MultiEntityCasV2Placement {
    pub base: MultiEntityCasV2,
    pub place_player: PlayerCellStateCompare,
}

/// Adds journaled replacement of existing custom block entities and their states.
#[repr(C)]
pub struct MultiEntityCasV2Replacement {
    pub base: MultiEntityCasV2Placement,
    pub replace_player: PlayerCellStateCompare,
}

/// Adds exact removal of registered blocks, preserving source water.
#[repr(C)]
pub struct MultiEntityCasV2Removal {
    pub base: MultiEntityCasV2Replacement,
    pub remove_player: PlayerCellStateCompare,
}

/// Exact cell and player edits with newly published item drops.
#[repr(C)]
pub struct PlayerCellOutput {
    pub slots: *const PlayerSlotEdit,
    pub slot_count: usize,
    pub cells: *const OutputCellEdit,
    pub cell_count: usize,
    pub drops: *const Str,
    pub drop_count: usize,
}

/// Adds exact player and cell edits with durable item output to the v2 table.
#[repr(C)]
pub struct MultiEntityCasV3 {
    pub base: MultiEntityCasV2Removal,
    pub compare_player_output:
        unsafe extern "C" fn(WorldRef, EntityRef, *const PlayerCellOutput) -> bool,
}

/// Adds cell settlement with optional output and ordinary staged item-use support.
#[repr(C)]
pub struct MultiEntityCasV4 {
    pub base: MultiEntityCasV3,
    pub compare_player_cells:
        unsafe extern "C" fn(WorldRef, EntityRef, *const PlayerCellOutput) -> bool,
}

pub const MAX_MENU_CELL_DROPS: usize = 64;

/// One registered result view, exact physical inputs and optional overflow.
#[repr(C)]
pub struct MenuCellEdit {
    pub kind: u64,
    pub inventory: u64,
    pub cursor: StackCompare,
    pub slots: *const PlayerSlotEdit,
    pub slot_count: usize,
    pub cells: *const ContentEntityEdit,
    pub cell_count: usize,
    pub archive: *const OutputArchiveEdit,
    pub drops: *const Str,
    pub drop_count: usize,
    pub selected: u8,
}

/// Adds atomic result delivery from loaded content block entities.
#[repr(C)]
pub struct MultiEntityCasV5 {
    pub base: MultiEntityCasV4,
    pub compare_menu: unsafe extern "C" fn(WorldRef, EntityRef, *const MenuCellEdit) -> bool,
}

/// Adds positioned ground output from multiple loaded block entities.
#[repr(C)]
pub struct MultiEntityCasV6 {
    pub base: MultiEntityCasV5,
    pub compare_output: unsafe extern "C" fn(
        WorldRef,
        *const ContentEntityEdit,
        usize,
        *const Str,
        usize,
        Vec3,
        Vec3,
    ) -> bool,
}

/// Exact carried stacks and cursor in one registered managed player view.
#[repr(C)]
pub struct MenuPlayerEdit {
    pub kind: u64,
    pub inventory: u64,
    pub cursor: StackCompare,
    pub slots: *const PlayerSlotEdit,
    pub slot_count: usize,
    pub selected: u8,
}

/// Adds single-player result delivery without any world participants.
#[repr(C)]
pub struct MultiEntityCasV7 {
    pub base: MultiEntityCasV6,
    pub compare_menu_player:
        unsafe extern "C" fn(WorldRef, EntityRef, *const MenuPlayerEdit) -> bool,
}

/// Adds one paid catalogue result backed by block entities owned by the registered menu module.
#[repr(C)]
pub struct MultiEntityCasV8 {
    pub base: MultiEntityCasV7,
    pub compare_catalogue_menu:
        unsafe extern "C" fn(WorldRef, EntityRef, *const MenuCellEdit) -> bool,
}

/// Adds one atomic ground overflow for an actual paid catalogue gesture.
#[repr(C)]
pub struct MultiEntityCasV9 {
    pub base: MultiEntityCasV8,
    pub compare_catalogue_overflow:
        unsafe extern "C" fn(WorldRef, EntityRef, *const MenuCellEdit) -> bool,
}

/// One owner-proposed existing archive and the exact loaded physical port guards.
#[repr(C)]
pub struct GuardedArchivePort {
    pub port: Pos,
    pub guards: *const ContentEntityEdit,
    pub guard_count: usize,
    pub archive: *const OutputArchiveEdit,
}

/// Add a two-owner archived exchange under both sets of unchanged port cells.
#[repr(C)]
pub struct MultiEntityCasV10 {
    pub base: MultiEntityCasV9,
    pub compare_guarded_archive_pair: unsafe extern "C" fn(
        WorldRef,
        *const GuardedArchivePort,
        *const GuardedArchivePort,
    ) -> bool,
}

/// One exact hotbar offer at a registered managed control, witnessed by an unchanged archive.
#[repr(C)]
pub struct MenuHotbarArchiveDebit {
    pub kind: u64,
    pub inventory: u64,
    pub ticket: u64,
    pub payer: PlayerSlotEdit,
    pub selected: u8,
    pub selected_stack: Str,
    pub guards: *const OutputCellGuard,
    pub guard_count: usize,
    pub archive: GuardedArchiveWitness,
}

/// Append a captured hotbar debit without granting an archive edit or a payout.
#[repr(C)]
pub struct MultiEntityCasV11 {
    pub base: MultiEntityCasV10,
    pub action_hotbar_debit_ticket: unsafe extern "C" fn(*const InventoryMenuAction) -> u64,
    pub compare_menu_hotbar_debit:
        unsafe extern "C" fn(WorldRef, EntityRef, *const MenuHotbarArchiveDebit) -> bool,
}

/// One ordinary primary-button cursor debit at an opted-in managed control.
#[repr(C)]
pub struct MenuCursorArchiveDebit {
    pub kind: u64,
    pub inventory: u64,
    pub ticket: u64,
    pub cursor: StackCompare,
    pub selected: u8,
    pub selected_stack: Str,
    pub guards: *const OutputCellGuard,
    pub guard_count: usize,
    pub archive: GuardedArchiveWitness,
}

/// Append the native cursor route while preserving the SWAP and legacy prefixes.
#[repr(C)]
pub struct MultiEntityCasV12 {
    pub base: MultiEntityCasV11,
    pub allow_menu_cursor_debit: unsafe extern "C" fn(PlayerRef, u64, u64, u64) -> bool,
    pub action_cursor_debit_ticket: unsafe extern "C" fn(*const InventoryMenuAction) -> u64,
    pub compare_menu_cursor_debit:
        unsafe extern "C" fn(WorldRef, EntityRef, *const MenuCursorArchiveDebit) -> bool,
}

/// Append the opted-in physical offhand gesture and its unchanged-bank debit.
#[repr(C)]
pub struct MultiEntityCasV13 {
    pub base: MultiEntityCasV12,
    pub allow_menu_offhand: unsafe extern "C" fn(PlayerRef, u64, u64, u64) -> bool,
    pub action_menu_offhand:
        unsafe extern "C" fn(*const InventoryMenuAction) -> InventoryMenuHotbarPress,
    pub compare_menu_offhand_debit:
        unsafe extern "C" fn(WorldRef, EntityRef, *const MenuHotbarArchiveDebit) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(MultiEntityCasV13, base) == 0);
    assert!(
        std::mem::offset_of!(MultiEntityCasV13, allow_menu_offhand)
            == size_of::<MultiEntityCasV12>()
    );
    assert!(
        size_of::<MultiEntityCasV13>() == size_of::<MultiEntityCasV12>() + 3 * size_of::<usize>()
    );
    assert!(std::mem::offset_of!(MultiEntityCasV12, base) == 0);
    assert!(
        std::mem::offset_of!(MultiEntityCasV12, allow_menu_cursor_debit)
            == size_of::<MultiEntityCasV11>()
    );
    assert!(
        size_of::<MultiEntityCasV12>() == size_of::<MultiEntityCasV11>() + 3 * size_of::<usize>()
    );
    assert!(std::mem::offset_of!(MultiEntityCasV11, base) == 0);
    assert!(
        std::mem::offset_of!(MultiEntityCasV11, action_hotbar_debit_ticket)
            == size_of::<MultiEntityCasV10>()
    );
    assert!(
        size_of::<MultiEntityCasV11>() == size_of::<MultiEntityCasV10>() + 2 * size_of::<usize>()
    );
    assert!(std::mem::offset_of!(MultiEntityCasV10, base) == 0);
    assert!(
        std::mem::offset_of!(MultiEntityCasV10, compare_guarded_archive_pair)
            == size_of::<MultiEntityCasV9>()
    );
    assert!(std::mem::offset_of!(MultiEntityCasV9, base) == 0);
    assert!(
        std::mem::offset_of!(MultiEntityCasV9, compare_catalogue_overflow)
            == size_of::<MultiEntityCasV8>()
    );
    assert!(size_of::<MultiEntityCasV9>() == size_of::<MultiEntityCasV8>() + size_of::<usize>());
    assert!(std::mem::offset_of!(MultiEntityCasV8, base) == 0);
    assert!(
        std::mem::offset_of!(MultiEntityCasV8, compare_catalogue_menu)
            == size_of::<MultiEntityCasV7>()
    );
    assert!(size_of::<MultiEntityCasV8>() == size_of::<MultiEntityCasV7>() + size_of::<usize>());
    assert!(std::mem::offset_of!(MultiEntityCasV3, base) == 0);
    assert!(
        std::mem::offset_of!(MultiEntityCasV3, compare_player_output)
            == size_of::<MultiEntityCasV2Removal>()
    );
    assert!(size_of::<PlayerCellOutput>() == 6 * size_of::<usize>());
    assert!(std::mem::offset_of!(MultiEntityCasV4, base) == 0);
    assert!(
        std::mem::offset_of!(MultiEntityCasV4, compare_player_cells)
            == size_of::<MultiEntityCasV3>()
    );
    assert!(std::mem::offset_of!(MultiEntityCasV5, base) == 0);
    assert!(std::mem::offset_of!(MultiEntityCasV5, compare_menu) == size_of::<MultiEntityCasV4>());
    assert!(size_of::<MultiEntityCasV5>() == size_of::<MultiEntityCasV4>() + size_of::<usize>());
    assert!(std::mem::offset_of!(MultiEntityCasV6, base) == 0);
    assert!(
        std::mem::offset_of!(MultiEntityCasV6, compare_output) == size_of::<MultiEntityCasV5>()
    );
    assert!(size_of::<MultiEntityCasV6>() == size_of::<MultiEntityCasV5>() + size_of::<usize>());
    assert!(std::mem::offset_of!(MultiEntityCasV7, base) == 0);
    assert!(
        std::mem::offset_of!(MultiEntityCasV7, compare_menu_player)
            == size_of::<MultiEntityCasV6>()
    );
    assert!(size_of::<MultiEntityCasV7>() == size_of::<MultiEntityCasV6>() + size_of::<usize>());
    assert!(std::mem::offset_of!(MenuPlayerEdit, cursor) == 2 * size_of::<u64>());
    assert!(
        std::mem::offset_of!(MenuPlayerEdit, selected)
            == 2 * size_of::<u64>() + size_of::<StackCompare>() + 2 * size_of::<usize>()
    );
    assert!(std::mem::offset_of!(MenuCellEdit, cursor) == 2 * size_of::<u64>());
    assert!(
        std::mem::offset_of!(MenuCellEdit, selected)
            == 2 * size_of::<u64>() + size_of::<StackCompare>() + 7 * size_of::<usize>()
    );
};

pub const ADMITTED_CELL_PLACEMENT: &str = "moddedmc:admitted_cell_placement";

/// Explicit placement of distinct replaceable cells. Collision mask bit i
/// checks the native placement collision shape of cells[i]; every cell is
/// still subject to build bounds, world border and player admission.
#[repr(C)]
pub struct AdmittedCellPlacement {
    pub slots: *const PlayerSlotEdit,
    pub slot_count: usize,
    pub cells: *const OutputCellEdit,
    pub cell_count: usize,
    pub archive: *const OutputArchiveEdit,
    pub collision_mask: u8,
}

/// Place selected cells under collision, border and permission checks.
#[repr(C)]
pub struct AdmittedCellPlacementV1 {
    pub size: usize,
    /// Commit exact player, cell and optional archive edits under native
    /// entity-position and world-border guards. False means no commit.
    pub place_player:
        unsafe extern "C" fn(WorldRef, EntityRef, *const AdmittedCellPlacement) -> bool,
}

/// V2 can also pick up custom cells together with the owning archive.
#[repr(C)]
pub struct AdmittedCellPlacementV2 {
    pub base: AdmittedCellPlacementV1,
    /// Remove up to eight owned cells. The exact, existing archive must change.
    pub remove_archived: PlayerCellStateCompare,
}

/// One native vanilla placement chosen before paying a player's inventory.
#[repr(C)]
pub struct PlainPlayerPlacement {
    pub position: Pos,
    pub before: u32,
    pub after: u32,
    /// Face used when resolving the native block-item placement context.
    pub face: u8,
    /// One exact ordinary-inventory debit, or null for Creative with a guard.
    pub payment: *const PlayerSlotEdit,
    /// Optional unchanged hotbar item, such as the tool that requested placement.
    pub guard: *const PlayerSlotEdit,
}

/// V3 adds an exact, stateless vanilla placement with ordinary admission.
#[repr(C)]
pub struct AdmittedCellPlacementV3 {
    pub base: AdmittedCellPlacementV2,
    /// Require one matching native plan and complete its exact payment or place nothing.
    pub place_plain: unsafe extern "C" fn(WorldRef, EntityRef, *const PlainPlayerPlacement) -> bool,
}

const _: () = {
    assert!(
        std::mem::offset_of!(AdmittedCellPlacementV2, remove_archived)
            == size_of::<AdmittedCellPlacementV1>()
    );
    assert!(size_of::<AdmittedCellPlacementV2>() == 3 * size_of::<usize>());
    assert!(std::mem::offset_of!(AdmittedCellPlacementV3, base) == 0);
    assert!(
        std::mem::offset_of!(AdmittedCellPlacementV3, place_plain)
            == size_of::<AdmittedCellPlacementV2>()
    );
    assert!(size_of::<AdmittedCellPlacementV3>() == 4 * size_of::<usize>());
    assert!(size_of::<AdmittedCellPlacement>() == 6 * size_of::<usize>());
    assert!(std::mem::offset_of!(AdmittedCellPlacement, collision_mask) == 5 * size_of::<usize>());
    assert!(size_of::<AdmittedCellPlacementV1>() == 2 * size_of::<usize>());
    assert!(std::mem::offset_of!(AdmittedCellPlacementV1, place_player) == size_of::<usize>());
};

#[repr(C)]
pub struct PlayerItemTransactionV1 {
    pub size: usize,
    /// Commit every player slot edit and, if non-null, the entity edit in
    /// one transaction. False means nothing committed. Hosts with durable
    /// block comparison journal both participants; slot-only calls remain live.
    /// The mod owns the interpretation of its entity NBT.
    pub compare: unsafe extern "C" fn(
        world: WorldRef,
        player: EntityRef,
        slots: *const PlayerSlotEdit,
        count: usize,
        entity: *const ContentEntityEdit,
    ) -> bool,
    /// As compare, with physical armor slots 36..=39 also supported.
    pub compare_equipped: unsafe extern "C" fn(
        world: WorldRef,
        player: EntityRef,
        slots: *const PlayerSlotEdit,
        count: usize,
        entity: *const ContentEntityEdit,
    ) -> bool,
    /// Durable plain-slot compare with an explicit registered archive owner.
    pub compare_archive: unsafe extern "C" fn(
        world: WorldRef,
        player: EntityRef,
        slots: *const PlayerSlotEdit,
        count: usize,
        archive: *const OutputArchiveEdit,
    ) -> bool,
    /// Live CAS of the original borrowed item-use hands and other inventory slots.
    pub compare_item_use:
        unsafe extern "C" fn(WorldRef, EntityRef, *const PlayerSlotEdit, usize) -> bool,
    /// Commit one slot, one custom block entity and one queued drop.
    pub compare_block_drop: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const PlayerSlotEdit,
        *const ContentEntityEdit,
        Str,
    ) -> bool,
}

pub const ATOMIC_GIVE: &str = "moddedmc:atomic_give";

/// Optional serial-machine recipe for one owned cell and the vertical End Rod below it.
pub const VERTICAL_CATALYST_HATCH: &str = "moddedmc:vertical_catalyst_hatch";

/// Version-one table for one exact owned block and adjacent catalyst payment.
#[repr(C)]
pub struct VerticalCatalystHatchV1 {
    /// Complete table size in bytes.
    pub size: usize,
    /// Compare before-images and atomically publish the submitting package's registered mob.
    pub settle: unsafe extern "C" fn(WorldRef, *const OutputCellGuard, u32, Str, Str) -> bool,
}

pub const ARCHIVE_DROPS: &str = "moddedmc:archive_drops";

#[repr(C)]
pub struct OutputCellGuard {
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
    pub expected: Str,
}

#[repr(C)]
pub struct ArchiveDropsV1 {
    pub size: usize,
    /// Compare a registered archive and queue zero or more exact saved stacks.
    pub spawn: unsafe extern "C" fn(
        WorldRef,
        Vec3,
        *const Str,
        usize,
        *const OutputArchiveEdit,
        *const OutputCellGuard,
    ) -> bool,
}

#[repr(C)]
pub struct ArchiveDropsV2 {
    pub base: ArchiveDropsV1,
    /// Planner emits archive replacement at key zero and exact stacks at keys 1..N.
    pub discard: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        u64,
        bool,
        Str,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, Str, Sink) -> bool,
    ) -> bool,
}

/// Archive drop operations with durable native actor removal.
#[repr(C)]
pub struct ArchiveDropsV2Actor {
    pub base: ArchiveDropsV2,
    /// Remove a saved native root actor and queue one exact item stack.
    pub discard_actor: unsafe extern "C" fn(WorldRef, EntityRef, Str, Str) -> bool,
}

/// A borrowed block-use hand and its exact before and after saved stacks.
#[repr(C)]
pub struct OutputHeldEdit {
    pub player: EntityRef,
    pub stack: StackRef,
    pub expected: Str,
    pub replacement: Str,
}

/// Archive drops with one journaled block-use hand participant.
#[repr(C)]
pub struct ArchiveDropsV3 {
    pub base: ArchiveDropsV2,
    /// Checkpoint the source cell and settle held stack, archive and output together.
    pub spawn_with_held: unsafe extern "C" fn(
        WorldRef,
        Vec3,
        *const Str,
        usize,
        *const OutputArchiveEdit,
        *const OutputCellGuard,
        *const OutputHeldEdit,
    ) -> bool,
}

pub const BLOCK_OUTPUT: &str = "moddedmc:block_output";

/// Complete loaded cell preimage and replacement. Empty NBT means no entity.
#[repr(C)]
pub struct OutputCellEdit {
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
    pub expected: Str,
    pub replacement_state: u32,
    pub replacement: Str,
}

/// Registered archive participant. Absence is distinct from an empty value.
#[repr(C)]
pub struct OutputArchiveEdit {
    pub key: u64,
    pub expected_present: bool,
    pub expected: Str,
    pub replacement: Str,
}

#[repr(C)]
pub struct BlockOutputV1 {
    pub size: usize,
    /// Durable cell/optional archive transition with exactly one native item output.
    pub item: unsafe extern "C" fn(
        WorldRef,
        *const OutputCellEdit,
        *const OutputArchiveEdit,
        Str,
    ) -> bool,
}

pub type ProtectedBreakFn = unsafe extern "C" fn(WorldRef, Pos, u32) -> bool;

#[repr(C)]
pub struct BlockOutputV1Protected {
    pub base: BlockOutputV1,
    /// Reserve all custom cells registered by this mod for journal transitions.
    pub protect: unsafe extern "C" fn(Reg, ProtectedBreakFn) -> i32,
}

/// Maximum number of saved item stacks in one durable block break.
pub const MAX_BLOCK_BREAK_DROPS: usize = 64;

#[repr(C)]
pub struct BlockOutputV1BreakDrops {
    pub base: BlockOutputV1Protected,
    /// Remove a custom cell and queue all its saved item outputs atomically.
    pub break_drops:
        unsafe extern "C" fn(WorldRef, *const OutputCellEdit, *const Str, usize) -> bool,
}

/// Block output operations with an exact item position and velocity.
#[repr(C)]
pub struct BlockOutputV1ItemAt {
    pub base: BlockOutputV1BreakDrops,
    /// Durable cell transition with an item at a loaded position and initial velocity.
    pub item_at: unsafe extern "C" fn(WorldRef, *const OutputCellEdit, Str, Vec3, Vec3) -> bool,
}

pub const PLAYER_BREAK_PASS: i32 = 0;
pub const PLAYER_BREAK_COMMITTED: i32 = 1;
pub const PLAYER_BREAK_DENIED: i32 = -1;

pub type PlayerBreakOutputFn =
    unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32, bool, bool, bool) -> i32;

/// Journal extensions for completed player mining attempts.
#[repr(C)]
pub struct BlockOutputV1PlayerBreak {
    pub base: BlockOutputV1ItemAt,
    /// Handle a completed player mining decision outside the ordinary mutation fence.
    pub on_player_break: unsafe extern "C" fn(Reg, PlayerBreakOutputFn) -> i32,
    /// Commit exact removal, an optional claim archive, and the complete output list.
    pub break_drops_archive: unsafe extern "C" fn(
        WorldRef,
        *const OutputCellEdit,
        *const Str,
        usize,
        *const OutputArchiveEdit,
    ) -> bool,
}

pub type ProtectedBreakContextFn =
    unsafe extern "C" fn(WorldRef, Pos, u32, PlayerRef, bool) -> bool;

/// Protected block output with the caller and native drop policy.
#[repr(C)]
pub struct BlockOutputV1BreakContext {
    pub base: BlockOutputV1PlayerBreak,
    /// Reserve custom cells with the optional acting player and native drops policy.
    pub protect_with_context: unsafe extern "C" fn(Reg, ProtectedBreakContextFn) -> i32,
}

/// Borrowed only during the non-player destruction callback. `loot_at`
/// preserves the native tool/explosion context for another exact owned cell.
#[repr(C)]
pub struct NonPlayerBreakContext {
    pub world: WorldRef,
    pub position: Pos,
    pub state: u32,
    pub drop_items: bool,
    pub explosion: bool,
    /// Zero when explosion decay does not apply.
    pub explosion_radius: f32,
    pub loot_context: *const c_void,
    pub loot_at: unsafe extern "C" fn(*const c_void, Pos, u32, Sink) -> bool,
}

pub type NonPlayerBreakOutputFn = unsafe extern "C" fn(*const NonPlayerBreakContext) -> i32;

pub const BLOCK_BREAK_OUTPUT: &str = "moddedmc:block_break_output";

/// Complete only the current permitted player dig in its owning callback.
pub const PLAYER_BREAK_SPLIT: &str = "moddedmc:player_break_split";

/// One exact Survival dig may remove its clicked cell and retain connected siblings.
#[repr(C)]
pub struct PlayerBreakSplitV1 {
    pub size: usize,
    pub split: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        Pos,
        u32,
        *const OutputCellEdit,
        usize,
        *const OutputArchiveEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(PlayerBreakSplitV1, split) == size_of::<usize>());
    assert!(size_of::<PlayerBreakSplitV1>() == 2 * size_of::<usize>());
};

pub const NON_PLAYER_BREAK_SPLIT: &str = "moddedmc:non_player_break_split";

/// A single actual non-player destruction callback may remove its clicked cell
/// while keeping face-connected, same-block siblings. Loot is rolled by the host.
#[repr(C)]
pub struct NonPlayerBreakSplitV1 {
    pub size: usize,
    pub split: unsafe extern "C" fn(
        *const NonPlayerBreakContext,
        *const OutputCellEdit,
        usize,
        *const OutputArchiveEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(NonPlayerBreakSplitV1, split) == size_of::<usize>());
    assert!(size_of::<NonPlayerBreakSplitV1>() == 2 * size_of::<usize>());
};

/// Durable removal of a group of exact custom cells with a single output batch.
#[repr(C)]
pub struct BlockBreakOutputV1 {
    pub size: usize,
    /// Cell count, followed by the index of the cell where drops are published.
    /// All cells and the optional archive must agree before any removal.
    pub break_cells: unsafe extern "C" fn(
        WorldRef,
        *const OutputCellEdit,
        usize,
        usize,
        *const Str,
        usize,
        *const OutputArchiveEdit,
    ) -> bool,
    /// Intercept non-player destruction of registered cells without reserving writes.
    pub on_non_player_break: unsafe extern "C" fn(Reg, NonPlayerBreakOutputFn) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(BlockBreakOutputV1, size) == 0);
    assert!(std::mem::offset_of!(BlockBreakOutputV1, break_cells) == size_of::<usize>());
    assert!(
        std::mem::offset_of!(BlockBreakOutputV1, on_non_player_break) == 2 * size_of::<usize>()
    );
    assert!(size_of::<BlockBreakOutputV1>() == 3 * size_of::<usize>());
};

pub const ACTOR_TRANSACTION: &str = "moddedmc:actor_transaction";
pub const ACTOR_ITEM_RETURN: &str = "moddedmc:actor_item_return";

/// Paid native actor returns with an optional player or an atomic ground-only retirement.
#[repr(C)]
pub struct ActorItemReturnV1 {
    pub size: usize,
    /// Debit the exact borrowed actor payload, credit a live player if supplied,
    /// and queue the remainder as a native loose stack at the actor's origin.
    pub settle: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const [u8; 16],
        EntityRef,
        Str,
        *const ActorPayloadEdit,
    ) -> bool,
    /// Retire one exact loaded actor and publish a bounded native drop batch.
    pub retire_to_ground:
        unsafe extern "C" fn(WorldRef, EntityRef, *const [u8; 16], Str, *const Str, usize) -> bool,
}

/// One exact saved compound edit. Empty expected/replacement denotes absence.
#[repr(C)]
pub struct ActorDataEdit {
    pub key: Str,
    pub expected: Str,
    pub replacement: Str,
}

/// Optional opaque native actor payload edit; empty is a valid payload.
#[repr(C)]
pub struct ActorPayloadEdit {
    pub expected: Str,
    pub replacement: Str,
}

#[repr(C)]
pub struct ActorTransactionV1 {
    pub size: usize,
    /// Live CAS over one actor, its named compounds, and optional player slots.
    pub compare: unsafe extern "C" fn(
        world: WorldRef,
        actor: EntityRef,
        uuid: *const [u8; 16],
        player: EntityRef,
        slots: *const PlayerSlotEdit,
        slot_count: usize,
        payload: *const ActorPayloadEdit,
        data: *const ActorDataEdit,
        data_count: usize,
    ) -> bool,
}

#[repr(C)]
pub struct ActorTransactionV2 {
    pub size: usize,
    /// Live CAS over the actor, optional player slots and optional custom block entity.
    pub compare: unsafe extern "C" fn(
        world: WorldRef,
        actor: EntityRef,
        uuid: *const [u8; 16],
        player: EntityRef,
        slots: *const PlayerSlotEdit,
        slot_count: usize,
        payload: *const ActorPayloadEdit,
        data: *const ActorDataEdit,
        data_count: usize,
        block: *const ContentEntityEdit,
    ) -> bool,
}

#[repr(C)]
pub struct ActorTransactionV3 {
    pub base: ActorTransactionV2,
    /// Replace an actor payload and archive and queue a batch of native actors.
    pub compare_publish: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const [u8; 16],
        *const ActorPayloadEdit,
        *const OutputArchiveEdit,
        *const NativeEntitySpawn,
        usize,
    ) -> bool,
}

/// Actor transactions with an exact player inventory participant.
#[repr(C)]
pub struct ActorTransactionV3Player {
    pub base: ActorTransactionV3,
    /// Journal exact player slot edits and the replacement actor payload.
    pub compare_player: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const [u8; 16],
        EntityRef,
        *const PlayerSlotEdit,
        usize,
        *const ActorPayloadEdit,
    ) -> bool,
}

#[repr(C)]
pub struct AtomicGiveV1 {
    pub size: usize,
    /// Insert the entire saved stack into a live player's inventory or fail
    /// without changing slots or spawning an overflow drop.
    pub give: unsafe extern "C" fn(WorldRef, EntityRef, Str) -> bool,
}

/// Owner-aware insertion. The original live-only give remains at offset zero.
#[repr(C)]
pub struct AtomicGiveV2 {
    pub base: AtomicGiveV1,
    /// Debit a registered saved-data owner and credit the entire stack in
    /// one durable decision. The caller accounts for the opaque owner bytes.
    pub give_archive:
        unsafe extern "C" fn(WorldRef, EntityRef, Str, *const OutputArchiveEdit) -> bool,
    /// Debit the exact native actor payload and credit the entire stack in
    /// one durable decision. The caller accounts for the opaque payload.
    pub give_actor: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        Str,
        EntityRef,
        *const [u8; 16],
        *const ActorPayloadEdit,
    ) -> bool,
}

/// Owner-aware give with durable publication of any inventory overflow.
#[repr(C)]
pub struct AtomicGiveV3 {
    pub base: AtomicGiveV2,
    pub give_archive_or_drop:
        unsafe extern "C" fn(WorldRef, EntityRef, Str, *const OutputArchiveEdit) -> bool,
    pub give_actor_or_drop: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        Str,
        EntityRef,
        *const [u8; 16],
        *const ActorPayloadEdit,
    ) -> bool,
}

/// Owner-aware give with an exact loaded content block entity debit.
#[repr(C)]
pub struct AtomicGiveV4 {
    pub base: AtomicGiveV3,
    pub give_block_or_drop:
        unsafe extern "C" fn(WorldRef, EntityRef, Str, *const ContentEntityEdit) -> bool,
}

/// Durable output from an exact registered mob state, optionally with an archive update.
#[repr(C)]
pub struct AtomicGiveV5 {
    pub base: AtomicGiveV4,
    pub give_mob_or_drop: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        Str,
        EntityRef,
        *const [u8; 16],
        *const ActorPayloadEdit,
        *const OutputArchiveEdit,
    ) -> bool,
}

/// Active structure-set membership, independent of a dimension's enabled placements.
pub const WORLDGEN_STRUCTURE_GROUPS: &str = "moddedmc:worldgen_structure_groups";

#[repr(C)]
pub struct WorldgenStructureGroupsV1 {
    pub size: usize,
    /// One record per group, in registry order. Key is its zero-based index;
    /// payload is group id followed by member ids, separated by NUL bytes.
    pub groups: unsafe extern "C" fn(WorldRef, Sink) -> bool,
}

pub const ITEM_INPUT: &str = "moddedmc:item_input";

/// Exact hopper slot and block snapshots for an item transfer.
#[repr(C)]
pub struct HopperTransfer {
    pub hopper: Pos,
    pub hopper_state: u32,
    pub hopper_slot: u32,
    pub expected: Str,
    pub item: Str,
    pub position: Pos,
    pub state: u32,
    pub face: u8,
    /// -1 pushes from the hopper. Nonnegative values name content output slots.
    pub output_slot: i32,
}

pub type HopperTransferFn = unsafe extern "C" fn(WorldRef, *const HopperTransfer) -> bool;

/// Exact content block entity output offered to a hopper minecart.
#[repr(C)]
pub struct HopperEntityOutput {
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
    pub face: u8,
    pub slot: u32,
    pub item: Str,
    pub saved: Str,
    /// The host sends a completion notification after releasing the checkpoints.
    pub committed: bool,
}

pub type HopperEntityOutputFn =
    unsafe extern "C" fn(WorldRef, *const HopperEntityOutput, Sink) -> bool;

pub const BLOCK_PHYSICS: &str = "moddedmc:block_physics";

pub const BLOCK_STATE_PROPERTIES: &str = "moddedmc:block_state_properties";

/// Immutable registry data for a single valid runtime block state.
#[repr(C)]
pub struct BlockStateProperties {
    /// Static UTF-8 vanilla instrument key.
    pub instrument: Str,
    /// Effective base map color, including a registered state override.
    pub map_color: u8,
    /// One bit per sturdy face in vanilla direction order, starting with down.
    pub sturdy_faces: u8,
    /// Air or a replaceable block.
    pub replaceable: bool,
    /// Whether the state contains fluid, including waterlogged states.
    pub liquid: bool,
}

/// Read-only block properties available without a live world.
#[repr(C)]
pub struct BlockStatePropertiesV1 {
    /// Size of this interface table in bytes.
    pub size: usize,
    /// Fill the output only for a valid runtime state and non-null output.
    pub read: unsafe extern "C" fn(u32, *mut BlockStateProperties) -> bool,
}

/// Adds an immutable redstone conduction query without changing the V1 result.
#[repr(C)]
pub struct BlockStatePropertiesV2 {
    pub base: BlockStatePropertiesV1,
    /// Native redstone conduction of a prospective registry state: 0/1, or -1 if unknown.
    pub redstone_conductor: unsafe extern "C" fn(u32) -> i32,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(BlockStatePropertiesV1, read) == word);
    assert!(std::mem::size_of::<BlockStatePropertiesV1>() == 2 * word);
    assert!(std::mem::offset_of!(BlockStatePropertiesV2, redstone_conductor) == 2 * word);
    assert!(std::mem::size_of::<BlockStatePropertiesV2>() == 3 * word);
    assert!(std::mem::offset_of!(BlockStateProperties, instrument) == 0);
    assert!(std::mem::offset_of!(BlockStateProperties, map_color) == 2 * word);
    assert!(std::mem::offset_of!(BlockStateProperties, sturdy_faces) == 2 * word + 1);
    assert!(std::mem::offset_of!(BlockStateProperties, replaceable) == 2 * word + 2);
    assert!(std::mem::offset_of!(BlockStateProperties, liquid) == 2 * word + 3);
    assert!(std::mem::size_of::<BlockStateProperties>() == 3 * word);
};

pub const BLOCK_BREAK_PROGRESS: &str = "moddedmc:block_break_progress";

/// Transient block damage overlays for independent non-player miners.
#[repr(C)]
pub struct BlockBreakProgressV1 {
    pub size: usize,
    /// Allocate a transient breaker id independent of player entity ids.
    pub allocate: extern "C" fn() -> i32,
    /// Send stage 0..=9 or clear with -1.
    pub set_stage: unsafe extern "C" fn(WorldRef, i32, Pos, i8) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(BlockBreakProgressV1, size) == 0);
    assert!(std::mem::offset_of!(BlockBreakProgressV1, allocate) == word);
    assert!(std::mem::offset_of!(BlockBreakProgressV1, set_stage) == 2 * word);
    assert!(std::mem::size_of::<BlockBreakProgressV1>() == 3 * word);
};

pub const BLOCK_LIGHT: &str = "moddedmc:block_light";

#[repr(C)]
pub struct BlockLightV1 {
    pub size: usize,
    /// Set native light emission (0..=15) for an exact staged state selector.
    pub set_emission: unsafe extern "C" fn(Reg, Str, u8) -> i32,
}

pub const BLOCK_PATH: &str = "moddedmc:block_path";

pub mod block_path {
    pub const LAND: u8 = 0;
    pub const WATER: u8 = 1;
    pub const AIR: u8 = 2;
    pub const PATHFINDABLE: i32 = 1;
    pub const WATER_FLUID: i32 = 2;
}

/// Read a loaded block's pathfinding and fluid flags in one query.
#[repr(C)]
pub struct BlockPathV1 {
    pub size: usize,
    /// Return the path and fluid flags for a loaded block, or -1 if unavailable.
    pub inspect: unsafe extern "C" fn(WorldRef, Pos, u8) -> i32,
}

#[test]
fn block_path_v1_layout() {
    use std::mem::offset_of;
    let word = size_of::<usize>();
    assert_eq!(offset_of!(BlockPathV1, size), 0);
    assert_eq!(offset_of!(BlockPathV1, inspect), word);
    assert_eq!(size_of::<BlockPathV1>(), 2 * word);
}

pub const BLOCK_FIRE: &str = "moddedmc:block_fire";

/// Bounded snapshots and horizontal transformations for editable structures.
pub const STRUCTURE_CELLS: &str = "moddedmc:structure_cells";

/// Capture loaded structure block states and transform their orientation.
#[repr(C)]
pub struct StructureCellsV1 {
    pub size: usize,
    /// Capture in the 26.3 structure-template NBT format, using inclusive corners.
    /// The sink is called once on success. Includes only loaded block states.
    pub capture: unsafe extern "C" fn(world: WorldRef, first: Pos, second: Pos, out: Sink) -> bool,
    /// Transform an exact runtime state, applying the mirror before the rotation.
    /// Mirror uses 0 none, 1 left/right, 2 front/back. Rotation uses clockwise quarter turns.
    /// Invalid arguments return UNLOADED_STATE.
    pub transform_state: unsafe extern "C" fn(state: u32, mirror: u8, rotation: u8) -> u32,
}

pub const BREWING: &str = "moddedmc:brewing";

/// Read-only native brewing result lookup, independently negotiated from registration.
#[repr(C)]
pub struct BrewingV2 {
    pub size: usize,
    pub vanilla_result: unsafe extern "C" fn(WorldRef, Str, Str, Sink) -> bool,
}

/// Read-only lookup of explicitly registered native brewing recipes.
pub const REGISTERED_BREWING: &str = "moddedmc:registered_brewing";

/// Registry-backed brewing result lookup without vanilla or dynamic fallback.
#[repr(C)]
pub struct RegisteredBrewingV1 {
    pub size: usize,
    /// Find a registered result for exact saved input and reagent stacks. It
    /// does not consult the stock resolver or dynamic recipes.
    pub result: unsafe extern "C" fn(WorldRef, Str, Str, Sink) -> bool,
}

/// Registration for native brewing recipes and named effects.
#[repr(C)]
pub struct BrewingV1 {
    pub size: usize,
    pub add_recipe: unsafe extern "C" fn(Reg, Str, Str, Str) -> i32,
    pub add_named_effect: unsafe extern "C" fn(Reg, Str, Str, i32, u8) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(BrewingV1, add_recipe) == size_of::<usize>());
    assert!(std::mem::offset_of!(BrewingV1, add_named_effect) == 2 * size_of::<usize>());
    assert!(size_of::<BrewingV1>() == 3 * size_of::<usize>());
};

pub const DISPENSE_MOBS: &str = "moddedmc:dispense_mobs";
pub type EmitDispensedMob = unsafe extern "C" fn(*mut c_void, Str, Str, Vec3) -> bool;
pub type DispenseMobFn =
    unsafe extern "C" fn(WorldRef, Pos, u8, Str, *mut c_void, EmitDispensedMob) -> bool;

/// Registration for checkpointed mob publication from a dispenser slot.
#[repr(C)]
pub struct DispenseMobsV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, Str, DispenseMobFn) -> i32,
}

pub const DISPENSE_TARGET: &str = "moddedmc:dispense_target";

/// Borrowed for a registered target block's synchronous dispenser action.
#[repr(C)]
pub struct DispenseTargetEvent {
    pub world: WorldRef,
    pub position: Pos,
    pub state: u32,
    pub stack: Str,
    pub transaction: *mut c_void,
    /// Settle the exact selected native slot and target entity in one journal decision.
    pub compare: unsafe extern "C" fn(*mut c_void, *const ContentEntityEdit, Str) -> bool,
}

pub type DispenseTargetFn = unsafe extern "C" fn(*const DispenseTargetEvent);

/// Register a custom target block to intercept dispenser actions before item dispatch.
#[repr(C)]
pub struct DispenseTargetV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, Str, DispenseTargetFn) -> i32,
}

pub const PROJECTILE_WORLD: &str = "moddedmc:projectile_world";
pub const ACTOR_PROJECTILE_CONTACT: &str = "moddedmc:actor_projectile_contact";

/// The admitted block and entity contacts for this swept projectile step.
#[repr(C)]
pub struct ActorProjectileSweep {
    pub block: Pos,
    pub fraction: f64,
    pub loaded: bool,
}

/// Native projectile contact adapters for custom actors.
#[repr(C)]
pub struct ActorProjectileContactV1 {
    pub size: usize,
    pub block: unsafe extern "C" fn(EntityRef, i32, bool, Pos, Vec3) -> bool,
    /// -1 invalid, 0 damage rejected, 1 damage accepted, 2 rejected without arrow deflection.
    pub entity: unsafe extern "C" fn(EntityRef, EntityRef, EntityRef, Vec3, f32, bool, bool) -> i32,
    pub sweep: unsafe extern "C" fn(WorldRef, Vec3, Vec3, *mut ActorProjectileSweep) -> bool,
}

pub const NAMED_PROJECTILES: &str = "moddedmc:named_projectiles";

/// Default payload for a fresh, ownerless projectile of the registered type.
pub type ProjectileFactoryFn = unsafe extern "C" fn(Str, Vec3, Sink) -> bool;

/// Spawn one registered projectile with a chosen identity and optional payload.
#[repr(C)]
pub struct NamedProjectileSpawn {
    pub world: WorldRef,
    pub kind: Str,
    pub uuid: [u8; 16],
    pub position: Vec3,
    /// Empty selects the registered default factory.
    pub data: Str,
}

/// Register named projectile factories and spawn their native actors.
#[repr(C)]
pub struct NamedProjectilesV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, Str, f32, f32, ProjectileFactoryFn) -> i32,
    pub spawn: unsafe extern "C" fn(*const NamedProjectileSpawn) -> bool,
}

/// Borrowed command NBT and the position resolved by the summon command.
#[repr(C)]
pub struct ProjectileSummon {
    pub position: Vec3,
    pub motion: Vec3,
    pub nbt: Str,
    pub nbt_context: *const c_void,
    pub number: unsafe extern "C" fn(*const c_void, Str, *mut f64) -> bool,
    pub uuid: unsafe extern "C" fn(*const c_void, Str, *mut [u8; 16]) -> bool,
}

pub type ProjectileSummonFn = unsafe extern "C" fn(Str, *const ProjectileSummon, Sink) -> bool;

/// Named projectile registration, summon NBT and companion presentation.
#[repr(C)]
pub struct NamedProjectilesV2 {
    pub base: NamedProjectilesV1,
    pub on_summon: unsafe extern "C" fn(Reg, Str, ProjectileSummonFn) -> i32,
    pub set_presentation: unsafe extern "C" fn(EntityRef, Str, i32) -> bool,
}

/// Named logical types for physical actors and actors published through transactions.
#[repr(C)]
pub struct NamedProjectilesV3 {
    pub base: NamedProjectilesV2,
    pub register_physical: unsafe extern "C" fn(Reg, Str, f32, f32, ProjectileFactoryFn) -> i32,
    pub assign: unsafe extern "C" fn(EntityRef, Str) -> bool,
}

/// Optional visual-only presentation of a named, registered nonliving actor.
pub const NAMED_ACTOR_PRESENTATION: &str = "moddedmc:named_actor_presentation";

/// Borrowed visual fields for the complete replacement profile. No actor physics is changed.
#[repr(C)]
pub struct NamedActorVisual {
    pub pose: Str,
    pub variant: Str,
    /// -1 links no fallback; otherwise the live stock block-display entity ID.
    pub fallback: i32,
    /// 0 preserves motion-oriented rendering; 1 fixes the rig upright in world axes.
    pub orientation: u8,
    /// 0 cutout (opaque tint only); 1 translucent (any alpha).
    pub material: u8,
    pub argb: u32,
}

/// Independently named optional visual-only presentation table.
#[repr(C)]
pub struct NamedActorPresentationV1 {
    pub size: usize,
    pub set: unsafe extern "C" fn(EntityRef, *const NamedActorVisual) -> bool,
}

/// The saved stack is borrowed for the callback; return the exact count consumed.
pub type DispenseItemFn = unsafe extern "C" fn(WorldRef, Pos, u8, Str) -> u8;

#[repr(C)]
pub struct ProjectileWorldV1 {
    pub size: usize,
    pub register_dispense: unsafe extern "C" fn(Reg, Str, DispenseItemFn) -> i32,
    pub prime_tnt: unsafe extern "C" fn(WorldRef, Pos, u32, i32) -> bool,
    pub spawn_ownerless_controlled: unsafe extern "C" fn(WorldRef, Str, Vec3, Vec3) -> i32,
}

/// Controlled arrows with complete native saved stack context.
#[repr(C)]
pub struct ProjectileWorldV2 {
    pub base: ProjectileWorldV1,
    /// Empty ammunition means a plain arrow; empty weapon means no weapon.
    pub spawn_controlled_arrow: unsafe extern "C" fn(WorldRef, i32, Vec3, Vec3, Str, Str) -> i32,
    /// Complete saved ammunition (key 0) and optional weapon (key 1).
    pub arrow_stacks: unsafe extern "C" fn(EntityRef, Sink) -> bool,
    /// Call only after the caller has applied and confirmed an accepted hit.
    pub arrow_post_hurt: unsafe extern "C" fn(EntityRef, EntityRef) -> bool,
    /// Dispatch the confirmed controlled block contact after caller arbitration.
    pub block_impact: unsafe extern "C" fn(EntityRef, Pos, Vec3) -> bool,
    /// Apply the saved stack's firework burst damage from a loaded source entity.
    pub firework_payload: unsafe extern "C" fn(WorldRef, i32, i32, i32, Str) -> bool,
    /// Reset the native pierce level of an arrow, spectral arrow or trident.
    pub clear_piercing: unsafe extern "C" fn(EntityRef) -> bool,
}

/// Native arrow flight without an external controller or projectile lease.
#[repr(C)]
pub struct NativeArrowShot {
    pub position: Vec3,
    pub velocity: Vec3,
    pub ammunition: Str,
    pub weapon: Str,
    pub damage_multiplier: f64,
    /// 0 refuses pickup, 1 allows Survival pickup, 2 allows only Creative.
    pub pickup: u8,
}

/// Additive ProjectileWorld suffix for exact native arrow ammunition and flight.
#[repr(C)]
pub struct ProjectileWorldV3 {
    /// Unchanged controlled-arrow table at offset zero.
    pub base: ProjectileWorldV2,
    /// -1 for invalid ammo, 0 for a plain uncolored arrow, 1 for a distinct arrow.
    pub arrow_ammo_kind: unsafe extern "C" fn(Str) -> i32,
    /// Stage a native arrow that the engine owns until collision or pickup.
    pub spawn_native_arrow:
        unsafe extern "C" fn(WorldRef, EntityRef, *const NativeArrowShot) -> i32,
}

/// The native physics parameters and single saved stack for a splash throw.
#[repr(C)]
pub struct NativeSplashShot {
    pub position: Vec3,
    pub direction: Vec3,
    pub stack: Str,
    pub speed: f64,
    pub uncertainty: f64,
}

/// Additive native splash-potion flight (not a fixed impact or a paid stack edit).
#[repr(C)]
pub struct ProjectileWorldV4 {
    pub base: ProjectileWorldV3,
    pub throw_splash: unsafe extern "C" fn(WorldRef, EntityRef, *const NativeSplashShot) -> i32,
}

/// The live projectile's fire state and native permission for one loaded cell.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProjectileCellContact {
    pub burning: bool,
    pub may_interact: bool,
}

/// Additive read-only native projectile contact admission, including ownerless flight.
#[repr(C)]
pub struct ProjectileWorldV5 {
    pub base: ProjectileWorldV4,
    pub cell_contact:
        unsafe extern "C" fn(WorldRef, EntityRef, Pos, *mut ProjectileCellContact) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(ProjectileWorldV5, base) == 0);
    assert!(
        std::mem::offset_of!(ProjectileWorldV5, cell_contact) == size_of::<ProjectileWorldV4>()
    );
    assert!(std::mem::offset_of!(ProjectileWorldV2, base) == 0);
    assert!(
        std::mem::offset_of!(ProjectileWorldV2, spawn_controlled_arrow)
            == size_of::<ProjectileWorldV1>()
    );
    assert!(std::mem::offset_of!(ProjectileWorldV3, base) == 0);
    assert!(
        std::mem::offset_of!(ProjectileWorldV3, arrow_ammo_kind) == size_of::<ProjectileWorldV2>()
    );
    assert!(std::mem::offset_of!(ProjectileWorldV4, base) == 0);
    assert!(
        std::mem::offset_of!(ProjectileWorldV4, throw_splash) == size_of::<ProjectileWorldV3>()
    );
};

const _: () = {
    assert!(std::mem::offset_of!(ProjectileWorldV1, register_dispense) == size_of::<usize>());
    assert!(std::mem::offset_of!(ProjectileWorldV1, prime_tnt) == 2 * size_of::<usize>());
    assert!(
        std::mem::offset_of!(ProjectileWorldV1, spawn_ownerless_controlled)
            == 3 * size_of::<usize>()
    );
    assert!(
        std::mem::offset_of!(ProjectileWorldV2, firework_payload)
            == std::mem::offset_of!(ProjectileWorldV2, block_impact) + size_of::<usize>()
    );
    assert!(size_of::<ProjectileWorldV1>() == 4 * size_of::<usize>());
    assert!(
        std::mem::offset_of!(ProjectileWorldV2, clear_piercing)
            == std::mem::offset_of!(ProjectileWorldV2, firework_payload) + size_of::<usize>()
    );
};

#[repr(C)]
pub struct BlockFireV1 {
    pub size: usize,
    /// Set block-wide spread and burn odds, lava ignition, and infinite burning.
    pub set: unsafe extern "C" fn(Reg, Str, u16, u16, bool, bool) -> i32,
}

/// Exact native entities from the paid outlet of a mounted dispenser.
pub const MOUNTED_NATIVE_DISPENSING: &str = "moddedmc:mounted_native_dispensing";

/// The visited rail activation cell, transformed outlet normal and measured carrier motion.
#[repr(C)]
pub struct MountedDispenseSite {
    pub activation: Pos,
    pub normal: Vec3,
    pub carrier_motion: Vec3,
}

/// Paid publication of one exact native potion, fire charge or primed TNT.
#[repr(C)]
pub struct MountedNativeDispensingV1 {
    pub size: usize,
    pub dispense: unsafe extern "C" fn(
        WorldRef,
        *const MountedDispenseSite,
        *const OutputArchiveEdit,
        Str,
    ) -> bool,
}

/// Adds exact registered spawn-egg classification and native publication to the paid outlet.
#[repr(C)]
pub struct MountedNativeDispensingV2 {
    pub v1: MountedNativeDispensingV1,
    /// True only for vanilla or mod eggs actually registered in this runtime.
    pub is_spawn_egg: unsafe extern "C" fn(Str) -> bool,
    /// Publish a creature from one exact paid egg at its moving dispenser outlet.
    pub spawn_egg: unsafe extern "C" fn(
        WorldRef,
        *const MountedDispenseSite,
        *const OutputArchiveEdit,
        Str,
    ) -> bool,
}

pub const MACHINE_FIREWORKS: &str = "moddedmc:machine_fireworks";

/// The stationary machine's unchanged site and its actual block-facing outlet.
#[repr(C)]
pub struct StationaryRocketSite {
    pub position: Pos,
    pub state: u32,
    pub face: u8,
}

/// Two distinct, owner-bound ways to pay for one real vanilla rocket.
#[repr(C)]
pub struct MachineFireworksV1 {
    pub size: usize,
    /// Queue a normal upward rocket adjacent to an exact tick-owned station.
    pub place: unsafe extern "C" fn(
        WorldRef,
        *const StationaryRocketSite,
        *const ContentEntityEdit,
        usize,
        Str,
    ) -> bool,
    /// Queue an angled rocket from a real mounted output's paid owner archive.
    pub mounted: unsafe extern "C" fn(WorldRef, Pos, Vec3, *const OutputArchiveEdit, Str) -> bool,
}

pub const JOURNALED_PROJECTILE_LAUNCH: &str = "moddedmc:journaled_projectile_launch";

/// One native projectile requested in a journaled launch batch.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ControlledProjectileSpawn {
    pub uuid: [u8; 16],
    pub kind: Str,
    pub position: Vec3,
    pub velocity: Vec3,
}

/// Journaled player hand settlement and native projectile publication.
#[repr(C)]
pub struct JournaledProjectileLaunchV1 {
    pub size: usize,
    /// Settle the exact staged item-use hand and queue one batch of native
    /// controlled projectiles owned by the player. False means no decision.
    pub compare_hand: unsafe extern "C" fn(
        world: WorldRef,
        player: EntityRef,
        stack: StackRef,
        expected: Str,
        replacement: Str,
        shots: *const ControlledProjectileSpawn,
        count: usize,
    ) -> bool,
}

/// A vanilla projectile with its ordinary native physics and optional custom NBT.
#[repr(C)]
pub struct VanillaProjectileSpawn {
    pub kind: Str,
    pub position: Vec3,
    pub velocity: Vec3,
    pub data_key: Str,
    pub data: Str,
}

/// Extends journaled launches to ordinary vanilla projectiles.
#[repr(C)]
pub struct JournaledProjectileLaunchV2 {
    pub v1: JournaledProjectileLaunchV1,
    /// Compare the staged hand and debit the requested count outside creative mode.
    pub consume_hand: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        StackRef,
        Str,
        u8,
        *const VanillaProjectileSpawn,
    ) -> bool,
}

/// Adds a plain Snowball carrier that renders one exact selected-hand item.
#[repr(C)]
pub struct JournaledProjectileLaunchV3 {
    pub v2: JournaledProjectileLaunchV2,
    /// Pay like v2, preserving the hand preimage as one non-collectable flight item.
    pub consume_hand_with_display: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        StackRef,
        Str,
        u8,
        *const VanillaProjectileSpawn,
    ) -> bool,
}

pub const PROJECTILE_STATE: &str = "moddedmc:projectile_state";
pub const MAX_PROJECTILE_STATE: usize = 4096;
pub const MAX_PROJECTILE_BATCH: usize = 255;
pub type ProjectileResumeFn = unsafe extern "C" fn(WorldRef, EntityRef, Str);

/// Native projectile flight and mod-owned resume data.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct StatefulProjectileSpawn {
    pub kind: Str,
    pub position: Vec3,
    pub velocity: Vec3,
    pub state: Str,
}

/// Registration, spawn and saved-state operations for leased projectiles.
#[repr(C)]
pub struct ProjectileStateV1 {
    pub size: usize,
    /// Stage one resume callback per mod, keyed by its stable mod ID.
    pub register_resume: unsafe extern "C" fn(Reg, ProjectileResumeFn) -> i32,
    /// Admit a controlled carrier with an owned save payload, optionally without a shooter.
    pub spawn: unsafe extern "C" fn(WorldRef, Str, i32, *const StatefulProjectileSpawn) -> i32,
    /// Replace an admitted carrier's state; the next native save includes the new bytes.
    pub set_state: unsafe extern "C" fn(EntityRef, Str) -> bool,
    /// Journal the player hand edit and publish a complete same-chunk projectile batch.
    pub compare_hand: unsafe extern "C" fn(
        WorldRef,
        Str,
        EntityRef,
        StackRef,
        Str,
        Str,
        *const StatefulProjectileSpawn,
        usize,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(ProjectileStateV1, register_resume) == size_of::<usize>());
    assert!(std::mem::offset_of!(ProjectileStateV1, compare_hand) == 4 * size_of::<usize>());
    assert!(size_of::<ProjectileStateV1>() == 5 * size_of::<usize>());
};

pub const BLOCK_PLACEMENT: &str = "moddedmc:block_placement";

/// Player placement context. The hit coordinates are local to the original clicked block.
/// Replacement queries are only issued for the same native block item.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PlacementContext {
    pub world: WorldRef,
    pub default_state: u32,
    pub existing_state: u32,
    pub position: Pos,
    pub clicked_position: Pos,
    pub hit: [f32; 3],
    /// Original clicked face, down/up/north/south/west/east (0..=5).
    pub clicked_face: u8,
    pub sneak: bool,
    pub yaw: f32,
    pub pitch: f32,
    pub replacing_same: bool,
    pub water_source: bool,
}

/// Return a state of the placed block, or UNLOADED_STATE to reject without spending the item.
pub type SelectPlacementFn = unsafe extern "C" fn(*const PlacementContext) -> u32;
pub type CanReplaceFn = unsafe extern "C" fn(*const PlacementContext) -> bool;

#[repr(C)]
pub struct BlockPlacementV1 {
    pub size: usize,
    /// Install callbacks on a staged block; optionally schedule water ticks on wet neighbor updates.
    pub set: unsafe extern "C" fn(Reg, Str, SelectPlacementFn, CanReplaceFn, bool) -> i32,
    /// Six full-face support bits in direction order, then down/up center support bits.
    pub set_face_support: unsafe extern "C" fn(Reg, Str, u8) -> i32,
    /// Override whether a dry exact state can accept a water bucket.
    pub set_water_fill: unsafe extern "C" fn(Reg, Str, bool) -> i32,
}

/// Select the upper state for a finalized lower state, or UNLOADED_STATE to reject.
pub type SelectUpperPlacementFn = unsafe extern "C" fn(WorldRef, Pos, u32, u32) -> u32;

#[repr(C)]
pub struct BlockPlacementV2 {
    pub v1: BlockPlacementV1,
    pub set_double_height: unsafe extern "C" fn(Reg, Str, SelectUpperPlacementFn) -> i32,
}

pub const BLOCK_TICKS: &str = "moddedmc:block_ticks";
pub type ScheduledBlockTick = unsafe extern "C" fn(WorldRef, Pos, u32);

/// Registration and scheduling for persistent native block ticks.
#[repr(C)]
pub struct BlockTicksV1 {
    pub size: usize,
    pub register:
        unsafe extern "C" fn(Reg, Str, ScheduledBlockTick, Option<ScheduledBlockTick>) -> i32,
    pub schedule: unsafe extern "C" fn(WorldRef, Pos, u32) -> bool,
    /// Install a synchronous neighbor-change callback for an already registered tick block.
    pub register_neighbor: unsafe extern "C" fn(Reg, Str, ScheduledBlockTick) -> i32,
    /// Queue once at the specified native priority, from -3 (highest) to 3.
    pub schedule_with_priority: unsafe extern "C" fn(WorldRef, Pos, u32, i32) -> bool,
}

/// An entity resting on a native block. The world and entity are borrowed for the call.
pub type BlockStepFn = unsafe extern "C" fn(WorldRef, Pos, u32, EntityRef, bool);
pub type BlockLandFn = unsafe extern "C" fn(WorldRef, Pos, u32, EntityRef, f64);

pub const STATE_LANDING: &str = "moddedmc:state_landing";

/// Exact-state fall scales on either side of the entity's safe-fall threshold.
#[repr(C)]
pub struct StateLandingV1 {
    pub size: usize,
    /// The selector must belong to the caller. Both scales must be finite and nonnegative.
    pub set: unsafe extern "C" fn(Reg, Str, f32, f32) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(StateLandingV1, size) == 0);
    assert!(std::mem::offset_of!(StateLandingV1, set) == size_of::<usize>());
    assert!(size_of::<StateLandingV1>() == 2 * size_of::<usize>());
};

#[repr(C)]
pub struct BlockPhysicsV1 {
    pub size: usize,
    /// Set the physics of a block already staged by the calling mod. Sound is
    /// inherited from the specified vanilla state; other template properties remain unchanged.
    pub set: unsafe extern "C" fn(Reg, Str, f32, f32, bool, Str) -> i32,
    /// Set a staged block's native landing damage multiplier, after the safe-fall distance.
    pub set_landing_damage_multiplier: unsafe extern "C" fn(Reg, Str, f32) -> i32,
    /// Exact-state predicate overrides; 255 inherits piston/opacity, masks select boolean flags.
    pub set_state_predicates: unsafe extern "C" fn(Reg, Str, u8, u8, u8, u8) -> i32,
    /// Exact-state pane and wall overrides; select/value masks in north, south, west, east order.
    pub set_connection_overrides: unsafe extern "C" fn(Reg, Str, u8, u8, u8, u8) -> i32,
    /// Override the five vanilla sound event IDs, volume and pitch of a staged block.
    pub set_sound_profile: unsafe extern "C" fn(Reg, Str, Str, Str, Str, Str, Str, f32, f32) -> i32,
    /// Enable the vanilla scheduled falling-block behavior for a staged block.
    pub set_falling: unsafe extern "C" fn(Reg, Str) -> i32,
    /// Observe native step events on a staged block. Passes the entity's careful-step state.
    pub on_step: unsafe extern "C" fn(Reg, Str, BlockStepFn) -> i32,
    /// Set the inclusive native mining experience range for a staged block.
    pub set_mining_experience: unsafe extern "C" fn(Reg, Str, u16, u16) -> i32,
    /// Set landing restitution for living and nonliving entities.
    pub set_landing_bounce: unsafe extern "C" fn(Reg, Str, f64, f64) -> i32,
    /// Register an opt-in policy for piston movement of otherwise movable block entities.
    pub on_piston_block_entity_policy: unsafe extern "C" fn(Reg, PistonBlockEntityPolicyFn) -> i32,
    /// Override adhesion between adjacent states during piston movement.
    pub on_piston_connection_policy: unsafe extern "C" fn(Reg, PistonConnectionPolicyFn) -> i32,
    /// Enable journaled falling for a staged block with a content block entity.
    pub set_falling_with_entity: unsafe extern "C" fn(Reg, Str, bool, FallingLandingFn) -> i32,
    /// Observe a native landing before the supporting block applies fall damage.
    pub on_land: unsafe extern "C" fn(Reg, Str, BlockLandFn) -> i32,
    /// Read the block in flight at a loaded destination, excluding piston heads and bases.
    pub piston_motion: unsafe extern "C" fn(WorldRef, Pos, *mut PistonMotion) -> bool,
    /// Attach native flight contact and placement rules to an owned stateless block.
    pub set_stateless_falling:
        unsafe extern "C" fn(Reg, Str, StatelessFallPlacementFn, StatelessFlightFn) -> i32,
    /// In the owning serial tick, launch only when the loaded source and support match.
    pub start_stateless_fall: unsafe extern "C" fn(WorldRef, Pos, u32, u32) -> bool,
    /// Whether native falling blocks pass through this logical state.
    pub can_fall_through: unsafe extern "C" fn(u32) -> bool,
}

/// Optional exact landing state, without native waterlogging. Stacking above requires a
/// same-block resident.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct StatelessFallPlacement {
    pub state: u32,
    pub stack_above: bool,
}

/// Choose a landing state without changing the world. False means native placement.
pub type StatelessFallPlacementFn =
    unsafe extern "C" fn(WorldRef, Pos, u32, u32, *mut StatelessFallPlacement) -> bool;

/// A loaded cell touched during fall or replaced by a successful native placement.
/// Returning true consumes the moving block only before it has landed.
pub type StatelessFlightFn = unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32, u32, bool) -> bool;

/// One piston payload travelling from its original cell to the queried destination.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PistonMotion {
    pub from: Pos,
    pub state: u32,
    pub previous_progress: f32,
    pub progress: f32,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(BlockPhysicsV1, on_land) == 13 * word);
    assert!(std::mem::offset_of!(BlockPhysicsV1, piston_motion) == 14 * word);
    assert!(std::mem::offset_of!(PistonMotion, state) == 12);
    assert!(std::mem::offset_of!(PistonMotion, previous_progress) == 16);
    assert!(std::mem::offset_of!(PistonMotion, progress) == 20);
    assert!(std::mem::size_of::<PistonMotion>() == 24);
};

/// Called before a journaled falling block is placed. A successful commit
/// consumes the exact actor and places its block entity at the destination.
/// Without a successful commit, the actor can retry on a later tick.
pub type FallingLandingFn = unsafe extern "C" fn(*const FallingLanding);

/// Borrowed observation of a journaled falling block landing.
#[repr(C)]
pub struct FallingLanding {
    pub world: WorldRef,
    pub from: Pos,
    pub to: Pos,
    pub state: u32,
    /// Complete block entity NBT with the destination coordinates.
    pub nbt: Str,
    pub context: *mut c_void,
    /// Null archive means there is no archive participant. Otherwise the key
    /// must belong to the registering mod and the preimage must be persisted.
    pub commit: unsafe extern "C" fn(*mut c_void, *const OutputArchiveEdit) -> bool,
}

/// Return true to let pistons move this exact runtime state with its block entity.
pub type PistonBlockEntityPolicyFn = unsafe extern "C" fn(u32) -> bool;

/// Logical from/to states and a vanilla face, returning 0 (native), 1 (connect), or 2 (deny).
pub type PistonConnectionPolicyFn = unsafe extern "C" fn(u32, u32, u8) -> u8;

/// A hopper or dropper offers saved stack NBT. Return the accepted item count.
pub type ItemInputFn = unsafe extern "C" fn(
    world: WorldRef,
    position: Pos,
    state: u32,
    face: u8,
    stack: Str,
    simulate: bool,
) -> u32;

/// Peek at one item in a slot (empty expected), or atomically take that exact item.
/// The sink receives one saved stack on success; a peek must not change the inventory.
pub type ItemOutputFn = unsafe extern "C" fn(
    world: WorldRef,
    position: Pos,
    state: u32,
    face: u8,
    slot: u32,
    expected: Str,
    out: Sink,
) -> bool;

/// Emit each occupied output slot ID as the sink key with an empty payload.
pub type ItemOutputCandidatesFn =
    unsafe extern "C" fn(world: WorldRef, position: Pos, state: u32, face: u8, out: Sink);

/// Read-only physical output view. Emit complete saved stacks for occupied slots
/// within [start, start + max); return the current physical slot count (zero is valid).
/// A zero max requests only the count. Return -1 when the view is unavailable.
pub type ItemOutputPageFn = unsafe extern "C" fn(WorldRef, Pos, u32, u8, u32, u32, Sink) -> i32;
/// Read-only physical slot limit, or zero for an invalid slot.
pub type ItemOutputLimitFn = unsafe extern "C" fn(WorldRef, Pos, u32, u8, u32) -> u32;

/// Insert into a physical slot, or use u32::MAX to distribute across slots.
pub type ContentStackInsertFn = unsafe extern "C" fn(WorldRef, Pos, u32, u8, u32, Str, bool) -> u32;
/// Extract up to the requested count from one physical slot; emit one saved stack.
pub type ContentStackExtractFn =
    unsafe extern "C" fn(WorldRef, Pos, u32, u8, u32, u32, bool, Sink) -> bool;

/// Sparse slot IDs are bounded to keep one enumeration below 1 MiB.
pub const MAX_SPARSE_ITEM_OUTPUT_SLOTS: u32 = 1 << 18;

#[repr(C)]
pub struct ItemInputV1 {
    pub size: usize,
    /// Attach to a previously staged content block of the registering mod.
    pub add: unsafe extern "C" fn(reg: Reg, block: Str, receive: ItemInputFn) -> i32,
    pub add_output:
        unsafe extern "C" fn(reg: Reg, block: Str, slots: u32, take: ItemOutputFn) -> i32,
    pub add_output_candidates:
        unsafe extern "C" fn(reg: Reg, block: Str, candidates: ItemOutputCandidatesFn) -> i32,
    /// Extend an existing sparse output with its live physical view.
    pub add_output_view: unsafe extern "C" fn(Reg, Str, ItemOutputPageFn, ItemOutputLimitFn) -> i32,
    /// Settle item transfers initiated by a hopper block through the mod's journal plan.
    pub add_hopper_transfer: unsafe extern "C" fn(Reg, Str, HopperTransferFn) -> i32,
    /// Plan an output debit for a live hopper minecart transaction.
    pub add_hopper_entity_output: unsafe extern "C" fn(Reg, Str, HopperEntityOutputFn) -> i32,
    /// Supply live stack operations for the physical slots exposed by add_output_view.
    pub add_stack_access:
        unsafe extern "C" fn(Reg, Str, ContentStackInsertFn, ContentStackExtractFn) -> i32,
}

pub const TAGS: &str = "moddedmc:tags";

pub const ENCHANTMENTS: &str = "moddedmc:enchantments";
pub const ENCHANTMENT_CURSE: u32 = 1;
pub const ENCHANTMENT_TREASURE: u32 = 2;
pub const ENCHANTMENT_DISCOVERABLE: u32 = 4;
pub const ENCHANTMENT_SUPPORTED: u32 = 8;
pub const ENCHANTMENT_PRIMARY: u32 = 16;

/// Effective enchantment definition. Costs are base + per_level * (level - 1).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnchantmentMetadata {
    pub min_level: i32,
    pub max_level: i32,
    pub weight: i32,
    pub min_cost_base: i32,
    pub min_cost_per_level: i32,
    pub max_cost_base: i32,
    pub max_cost_per_level: i32,
    pub anvil_cost: i32,
    pub flags: u32,
}

/// The id, metadata and exclusive IDs are borrowed for this synchronous call.
pub type EnchantmentVisit =
    unsafe extern "C" fn(*mut c_void, Str, EnchantmentMetadata, *const Str, usize);

#[repr(C)]
pub struct EnchantmentsV1 {
    pub size: usize,
    /// Visit all effective definitions in registry order. Empty item omits item predicates.
    /// False means metadata is unavailable or the item is unknown; no visits on failure.
    pub snapshot: unsafe extern "C" fn(Str, *mut c_void, EnchantmentVisit) -> bool,
    /// Default item enchantability: zero for a known non-enchantable item, -1 for unknown.
    pub item_enchantability: unsafe extern "C" fn(Str) -> i32,
    /// During registration, add supported (and optionally primary) admission for an owned item.
    pub add_enchantment_support: unsafe extern "C" fn(Reg, Str, Str, bool) -> i32,
    /// Add an item-scoped live tag rule: item, enchantment namespace, tag prefix, promote support.
    pub add_enchantment_tag_rule: unsafe extern "C" fn(Reg, Str, Str, Str, bool) -> i32,
    /// Generate a saved stack using the native cost-based enchantment selector and a tag.
    pub apply_tagged: unsafe extern "C" fn(Str, Str, i32, Sink) -> bool,
}

/// Vanilla tags merged with every loaded datapack's, by id string so content mods' blocks and
/// items count too. `registry` is a registry name such as `block`, `item`, `fluid` or
/// `entity_type`; `tag` is `namespace:path`, with or without `#`, `minecraft:` when bare. Nested
/// tags are flattened. Results change with `moddedmc:resources` `generation`; cache them.
#[repr(C)]
pub struct TagsV1 {
    pub size: usize,
    /// Every entry id of the tag, sorted, one `out` call each. False for an unknown registry or
    /// a tag no pack defines.
    pub values: unsafe extern "C" fn(registry: Str, tag: Str, out: Sink) -> bool,
    /// Whether `id` is in the tag.
    pub contains: unsafe extern "C" fn(registry: Str, tag: Str, id: Str) -> bool,
}

#[repr(C)]
pub struct TagsV1Memberships {
    pub base: TagsV1,
    /// Every tag containing an entry, sorted by resource location.
    pub memberships: unsafe extern "C" fn(registry: Str, id: Str, out: Sink) -> bool,
}

pub const BLOCK_DISPLAYS: &str = "moddedmc:block_displays";

/// Where and how a block display is drawn. The client draws the block's model from its corner at
/// `translation`, turned by `rotation` and sized by `scale` about the display's position, which is
/// how a moving contraption keeps every block on one pivot.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockDisplay {
    pub position: [f64; 3],
    pub translation: [f32; 3],
    /// XYZW unit quaternion, vanilla `Display.left_rotation`.
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
    /// Ticks clients take to blend into a new translation, rotation and scale, vanilla
    /// `interpolation_duration`; each update restarts the blend.
    pub transform_interpolation: i32,
    /// Ticks clients take to move to a new position, vanilla `teleport_duration`, 0 to 59.
    pub position_interpolation: i32,
    /// Vanilla `brightness_override` packed as `block << 4 | sky << 20`, or -1 for world light.
    pub brightness: i32,
}

/// Block displays a mod draws for blocks that aren't in the world, such as a moving contraption.
/// They are never saved; the id stops working when the display's chunk unloads. Content states
/// show as their vanilla carrier on stock clients.
#[repr(C)]
pub struct BlockDisplaysV1 {
    pub size: usize,
    /// Returns the display's id, 0 when nothing spawned.
    pub spawn:
        unsafe extern "C" fn(world: WorldRef, state: u32, display: *const BlockDisplay) -> i32,
    /// False when the id no longer names a live display; spawn a new one then.
    pub update:
        unsafe extern "C" fn(world: WorldRef, id: i32, display: *const BlockDisplay) -> bool,
    /// Replace the displayed state.
    pub set_state: unsafe extern "C" fn(world: WorldRef, id: i32, state: u32) -> bool,
    pub remove: unsafe extern "C" fn(world: WorldRef, id: i32),
}

/// A player's server-side use ray, clipped to normal reach and the first world hit.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlockDisplayClick {
    pub from: [f64; 3],
    pub to: [f64; 3],
    pub player_position: [f64; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlockDisplayClickWithPlayer {
    pub click: BlockDisplayClick,
    /// Player entity ID from the server that received the click.
    pub player: i32,
}

#[repr(C)]
pub struct BlockDisplaysV1Use {
    pub base: BlockDisplaysV1,
    /// Start accepting use packets for this transient display.
    pub enable_use: unsafe extern "C" fn(world: WorldRef, id: i32) -> bool,
    /// Read the oldest pending click. The mod checks the ray against its current local shapes.
    pub next_click:
        unsafe extern "C" fn(world: WorldRef, id: i32, click: *mut BlockDisplayClick) -> bool,
    /// Read the same queue with the authenticated player ID.
    pub next_click_with_player: unsafe extern "C" fn(
        world: WorldRef,
        id: i32,
        click: *mut BlockDisplayClickWithPlayer,
    ) -> bool,
}

/// Block-display interface with an optional static content overlay offset operation.
#[repr(C)]
pub struct BlockDisplaysV1Offset {
    pub base: BlockDisplaysV1Use,
    /// Set the vertical offset in blocks of the host's existing static content
    /// overlay, guarded by its loaded state. Zero restores its normal pose.
    /// Returns false for states without a compatible static item overlay.
    pub set_static_offset:
        unsafe extern "C" fn(world: WorldRef, pos: Pos, state: u32, offset: f32) -> bool,
}

pub const MOBS: &str = "moddedmc:mobs";

/// Optional: create a registered conversion target while preserving the source's authored name.
pub const NAMED_MOB_CONVERSIONS: &str = "moddedmc:named_mob_conversions";

/// Optional v1 table for spawning a registered mob with the source mob’s current
/// name component and name visibility, without changing or removing the source.
#[repr(C)]
pub struct NamedMobConversionsV1 {
    pub size: usize,
    /// The source must be a live non-player mob in the supplied world. The fresh
    /// registered mob is created at its actual position. Nothing removes the source.
    pub spawn_with_source_name: unsafe extern "C" fn(WorldRef, Str, EntityRef) -> i32,
}

/// A base attribute value for a mod mob, such as `minecraft:max_health` 40.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MobAttribute {
    pub id: Str,
    pub value: f64,
}

/// A mob type a mod adds. In the world it is a vanilla mob (the carrier) that remembers its mod
/// type and the mod's state; stock clients see the carrier.
#[repr(C)]
pub struct MobDefinition {
    /// `namespace:path`, unique among every mod's content.
    pub id: Str,
    /// The vanilla mob it is carried by, such as `minecraft:ravager`. Its physics, goals and
    /// look apply until the mod changes them.
    pub carrier: Str,
    /// Base values set when the mob spawns, then saved with it like any attribute.
    pub attributes: *const MobAttribute,
    pub attribute_count: usize,
}

/// Mob types for mods: register, spawn, and keep state on each mob.
#[repr(C)]
pub struct MobsV1 {
    pub size: usize,
    /// Stage a mob type during registration.
    pub add_mob: unsafe extern "C" fn(reg: Reg, def: *const MobDefinition) -> i32,
    /// Spawn a mob of a registered type, or of a vanilla mob id, at `position`. Returns its
    /// entity id, or -1.
    pub spawn: unsafe extern "C" fn(world: WorldRef, kind: Str, position: Vec3) -> i32,
    /// The registered mob type of `entity`, or empty when it isn't a mod mob. Static.
    pub kind: unsafe extern "C" fn(entity: EntityRef) -> Str,
    /// The mod's bytes saved on a mod mob, empty until set. False when it isn't a mod mob.
    pub state: unsafe extern "C" fn(entity: EntityRef, out: Sink) -> bool,
    /// Replace them, at most 64 KiB. They are saved with the mob.
    pub set_state: unsafe extern "C" fn(entity: EntityRef, state: Str) -> bool,
    // Appended after the first release: require `MobsExtension::Taming`.
    /// During registration: hear each mob of `kind` die (vanilla `die`), before its loot drops.
    /// One callback per type.
    pub on_death: unsafe extern "C" fn(reg: Reg, kind: Str, callback: MobDeathFn) -> i32,
    /// The entity's UUID (vanilla `getUUID`) into `out`.
    pub uuid: unsafe extern "C" fn(entity: EntityRef, out: *mut [u8; 16]) -> bool,
    /// The loaded entity with this UUID, or -1.
    pub by_uuid: unsafe extern "C" fn(world: WorldRef, uuid: *const [u8; 16]) -> i32,
    /// Health, and `getMaxHealth` into `max` when not null. -1 for an entity that isn't living.
    pub health: unsafe extern "C" fn(entity: EntityRef, max: *mut f32) -> f32,
    /// Vanilla `LivingEntity.heal`.
    pub heal: unsafe extern "C" fn(entity: EntityRef, amount: f32) -> bool,
    /// Entity ids of the direct passengers, the controlling one first, into `out`; returns how
    /// many there are, which can exceed `capacity`.
    pub passengers:
        unsafe extern "C" fn(entity: EntityRef, out: *mut i32, capacity: usize) -> usize,
    /// Vanilla `broadcastEntityEvent` 7 (hearts) or 6 (smoke) after a taming try.
    pub tame_effect: unsafe extern "C" fn(world: WorldRef, entity: EntityRef, tamed: bool) -> bool,
    /// Vanilla `setNoGravity`.
    pub set_no_gravity: unsafe extern "C" fn(entity: EntityRef, no_gravity: bool) -> bool,
    /// Vanilla `igniteForTicks`; 0 puts the fire out (`clearFire`).
    pub set_on_fire: unsafe extern "C" fn(entity: EntityRef, ticks: u32) -> bool,
    /// Vanilla `invulnerableTime = 0`: the next hit lands even during the hurt cooldown.
    pub reset_hurt_cooldown: unsafe extern "C" fn(entity: EntityRef) -> bool,
    /// A player's movement keys from their last input packet (`PLAYER_INPUT_*` bits), or -1
    /// for anything else.
    pub player_input: unsafe extern "C" fn(player: EntityRef) -> i32,
    /// A player's game mode (0 survival, 1 creative, 2 adventure, 3 spectator), or -1.
    pub game_mode: unsafe extern "C" fn(player: EntityRef) -> i32,
    /// Vanilla `displayClientMessage`: plain text in chat, or above the hotbar.
    pub message: unsafe extern "C" fn(player: EntityRef, text: Str, action_bar: bool) -> bool,
    /// Vanilla `Mob.setPersistenceRequired`: keep this mob from naturally despawning.
    pub make_persistent: unsafe extern "C" fn(entity: EntityRef) -> bool,
    // Appended after taming: require `MobsExtension::NaturalSpawns`.
    /// During registration: add a mob type this mod registered to the biome spawn pools the
    /// natural spawner and chunk generation draw from (vanilla `MobSpawnSettings`). `check` is
    /// its spawn rule (vanilla `SpawnPlacements`), asked for each position tried.
    pub add_spawn:
        unsafe extern "C" fn(reg: Reg, def: *const SpawnDefinition, check: SpawnCheckFn) -> i32,
    /// Vanilla `Merchant.openTradingScreen` for a villager carrier and a player. A non-empty
    /// `offers` first replaces the carrier's offers: vanilla's saved `Offers` compound as NBT.
    /// The carrier then counts uses and saves them. False when `mob` isn't a villager or `player`
    /// isn't a player.
    pub open_trades: unsafe extern "C" fn(mob: EntityRef, player: EntityRef, offers: Str) -> bool,
    /// Vanilla `PlayerAdvancements.award`: grants `criterion` of the advancement with the full id
    /// `advancement` to a player, completing it when its requirements are met. True when this
    /// granted the criterion; false when it was already granted, the advancement or criterion is
    /// unknown, or `player` isn't a player.
    pub award_advancement:
        unsafe extern "C" fn(player: EntityRef, advancement: Str, criterion: Str) -> bool,
    /// Vanilla LivingEntity.getKillCredit, or -1.
    pub kill_credit: unsafe extern "C" fn(entity: EntityRef) -> i32,
    /// Player.isSleeping: -1 for a non-player, 0 awake, 1 asleep.
    pub player_sleeping: unsafe extern "C" fn(player: EntityRef) -> i32,
    /// Spawn vanilla experience orbs worth amount in total.
    pub award_experience:
        unsafe extern "C" fn(world: WorldRef, position: Vec3, amount: u32) -> bool,
    /// Increment a vanilla statistic by its category and resource key.
    pub award_stat:
        unsafe extern "C" fn(player: EntityRef, category: Str, stat: Str, amount: i32) -> bool,
    /// Read a boolean gamerule by its 26.3 resource key; -1 if missing or not boolean.
    pub boolean_gamerule: unsafe extern "C" fn(world: WorldRef, rule: Str) -> i32,
    /// Last living target damaged by this entity, or -1. Writes the game time if found.
    pub last_hurt_mob: unsafe extern "C" fn(entity: EntityRef, timestamp: *mut i64) -> i32,
    /// Remembered living attacker, or -1. Writes the game time of the hit if found.
    pub last_hurt_by_mob: unsafe extern "C" fn(entity: EntityRef, timestamp: *mut i64) -> i32,
    /// Register a callback for closing a trade screen opened for this mob kind.
    pub on_merchant_close:
        unsafe extern "C" fn(reg: Reg, kind: Str, callback: MerchantCloseFn) -> i32,
    /// Vanilla tameable/ownable mob owner UUID, if any.
    pub pet_owner: unsafe extern "C" fn(entity: EntityRef, out: *mut [u8; 16]) -> bool,
    /// Scoreboard team name, copied into the sink.
    pub team: unsafe extern "C" fn(entity: EntityRef, out: Sink) -> bool,
    /// Vanilla alliance, including tameable relationships and scoreboard teams.
    pub allied: unsafe extern "C" fn(entity: EntityRef, other: EntityRef) -> bool,
    /// Set a mod mob's entity-local passenger seat by passenger index.
    pub set_seat_offset: unsafe extern "C" fn(mob: EntityRef, index: usize, offset: Vec3) -> bool,
    /// Ordered local dismount candidates, checked for safety at dismount time.
    pub set_dismount_offsets:
        unsafe extern "C" fn(mob: EntityRef, offsets: *const Vec3, count: usize) -> bool,
    /// Fresh client-reported rig bone world position; optionally require a reporter UUID.
    pub rig_bone_position: unsafe extern "C" fn(
        mob: EntityRef,
        bone: Str,
        reporter: *const [u8; 16],
        out: *mut Vec3,
    ) -> bool,
    /// Whether an active raid is present at the mob's position.
    pub active_raid: unsafe extern "C" fn(world: WorldRef, mob: EntityRef) -> bool,
    /// Whether this entity belongs to a live active raid.
    pub raid_member: unsafe extern "C" fn(world: WorldRef, entity: EntityRef) -> bool,
    /// Spawn a projectile whose motion and impacts are controlled by the mod.
    pub spawn_controlled_projectile: unsafe extern "C" fn(
        world: WorldRef,
        kind: Str,
        owner: i32,
        position: Vec3,
        velocity: Vec3,
    ) -> i32,
    /// Move along the exact swept collision ray, without vanilla impact effects.
    /// Returns -1 on failure, 0 on miss, 1 on block, 2 on entity hit.
    pub step_controlled_projectile: unsafe extern "C" fn(
        projectile: EntityRef,
        velocity: Vec3,
        context: *const c_void,
        filter: ProjectileFilter,
        out: *mut Vec3,
    ) -> i32,
    /// Damage with independent direct and causing entities.
    pub hurt_from: unsafe extern "C" fn(
        target: EntityRef,
        direct: EntityRef,
        causing: EntityRef,
        damage_type: Str,
        amount: f32,
    ) -> bool,
    /// Register a callback that can cancel native projectile impacts.
    pub on_projectile_impact: unsafe extern "C" fn(Reg, ProjectileImpactFn) -> i32,
    /// Sweep a persistent nonliving effect carrier.
    pub step_effect_projectile: unsafe extern "C" fn(
        EntityRef,
        Vec3,
        f64,
        bool,
        *const c_void,
        ProjectileFilter,
        *mut Vec3,
    ) -> i32,
    /// Replace the transient wire power contribution of a living source.
    pub power_beam_wires: unsafe extern "C" fn(WorldRef, EntityRef, *const Pos, usize) -> bool,
    /// Replace the transient, origin-relative multipart bounds for a managed mob or damageable actor.
    pub set_multipart_regions:
        unsafe extern "C" fn(EntityRef, *const MultipartRegion, usize) -> bool,
    /// Register a successful natural/chunk-generation spawn callback for this kind.
    pub on_spawned: unsafe extern "C" fn(Reg, Str, MobSpawnedFn) -> i32,
    /// Replace a villager's saved Offers compound without opening a trade screen.
    pub replace_trade_offers: unsafe extern "C" fn(EntityRef, Str) -> bool,
    /// True if movement collided horizontally or vertically on the native tick.
    pub movement_collided: unsafe extern "C" fn(EntityRef) -> bool,
    /// Controlled projectile sweep including the actual entity and region multiplier.
    pub step_controlled_projectile_hit: unsafe extern "C" fn(
        EntityRef,
        Vec3,
        *const c_void,
        ProjectileFilter,
        *mut Vec3,
        *mut i32,
        *mut f32,
    ) -> i32,
    /// Read signed native growth age in ticks; false for non-ageable entities.
    pub age: unsafe extern "C" fn(EntityRef, *mut i32) -> bool,
    /// Set native growth age, synchronizing baby metadata and dimensions.
    pub set_age: unsafe extern "C" fn(EntityRef, i32) -> bool,
    /// Read remaining native animal love ticks; false for non-animals.
    pub love_ticks: unsafe extern "C" fn(EntityRef, *mut i32) -> bool,
    /// Set native love timer without player credit; zero clears it.
    pub set_love_ticks: unsafe extern "C" fn(EntityRef, i32) -> bool,
    /// Test the carrier animal's native food predicate for an item ID.
    pub is_breeding_food: unsafe extern "C" fn(EntityRef, Str) -> bool,
    /// Assign an inexperienced villager's profession from a workstation block ID.
    pub villager_workstation: unsafe extern "C" fn(EntityRef, Str) -> bool,
    /// Generate initial offers using the native profession and trade registry.
    pub villager_ensure_offers: unsafe extern "C" fn(EntityRef) -> bool,
    /// Append the next career level's offers when the villager has sufficient XP.
    pub villager_advance_career: unsafe extern "C" fn(EntityRef) -> bool,
    /// Reroll offers for the player's current merchant if no trade has begun.
    pub villager_cycle_offers: unsafe extern "C" fn(EntityRef, EntityRef) -> bool,
    /// Prepare a stored villager's profession and offers without spawning it.
    pub villager_saved_update: unsafe extern "C" fn(WorldRef, Vec3, Str, Str, bool, Sink) -> bool,
    /// Replace the carrier's breed goal with a logical species breed goal.
    pub add_breeding_goal: unsafe extern "C" fn(Reg, Str, u8, f64) -> i32,
    /// Feed a caller-validated breeding food using native animal interaction.
    pub feed_breeding: unsafe extern "C" fn(EntityRef, EntityRef, StackRef) -> bool,
    /// Override the native chicken carrier's egg laying loot table.
    pub set_egg_lay_table: unsafe extern "C" fn(Reg, Str, Str) -> i32,
    /// Initialize a successfully bred logical offspring before it enters the world.
    pub on_bred: unsafe extern "C" fn(Reg, Str, MobBredFn) -> i32,
    /// Sweep a controlled projectile against living targets and opted-in actors.
    /// Returns -1 invalid, 0 miss, 1 block/border, 2 entity; optionally dispatch
    /// native block impact and ProjectileLand without carrier on_hit.
    pub step_controlled_projectile_contact: unsafe extern "C" fn(
        EntityRef,
        Vec3,
        *const c_void,
        ProjectileFilter,
        bool,
        *mut ControlledProjectileContact,
    ) -> i32,
    /// Register a callback observing the native death animation counter before removal.
    pub on_death_tick: unsafe extern "C" fn(Reg, Str, MobDeathTickFn) -> i32,
    /// Consume a fresh released jump charge (0..=100) from the mob's first player rider.
    /// Returns -1 when unavailable.
    pub take_riding_jump: unsafe extern "C" fn(EntityRef, EntityRef) -> i32,
    /// Select native ground-side dismount search using the live passenger and vehicle bounds.
    pub set_ground_side_dismount: unsafe extern "C" fn(EntityRef) -> bool,
    /// Journal an exact mod mob state replacement with a registered archive replacement.
    pub compare_state_archive: unsafe extern "C" fn(EntityRef, Str, Str, u64, Str, Str) -> bool,
    /// Register a pure plan for durable mod-owned inventory drops from a dying mob.
    pub on_death_drops_journaled: unsafe extern "C" fn(Reg, Str, MobDeathDropsFn) -> i32,
    /// Start sleeping at a nearby, unoccupied bed head at night.
    pub start_bed_sleep: unsafe extern "C" fn(EntityRef, Pos) -> bool,
    pub stop_bed_sleep: unsafe extern "C" fn(EntityRef) -> bool,
    /// 1 asleep, 0 awake, -1 not a mob.
    pub mob_sleeping: unsafe extern "C" fn(EntityRef) -> i32,
    /// Observe native villager work; true means offers were restocked.
    pub on_villager_work: unsafe extern "C" fn(Reg, VillagerWorkFn) -> i32,
    /// Register a custom criterion trigger during mod registration.
    pub register_criterion_trigger: unsafe extern "C" fn(Reg, Str) -> i32,
    /// Fire a registered custom trigger with a JSON object payload.
    pub fire_criterion_trigger: unsafe extern "C" fn(EntityRef, Str, Str) -> bool,
    /// Read the lethal source during this mob's death callback. IDs of absent
    /// entities are -1; the damage type is written into the sink.
    pub death_source: unsafe extern "C" fn(EntityRef, *mut i32, *mut i32, Sink) -> bool,
    /// Register a namespaced custom statistic during mod registration.
    pub register_custom_stat: unsafe extern "C" fn(Reg, Str) -> i32,
    /// Read a registered player statistic; -1 for unavailable.
    pub custom_stat: unsafe extern "C" fn(EntityRef, Str) -> i32,
    /// Increment a registered player statistic by a positive amount and return
    /// its new total, saturating at i32::MAX; return -1 for invalid inputs.
    pub increment_custom_stat: unsafe extern "C" fn(EntityRef, Str, i32) -> i32,
    /// Observe a completed advancement before its native rewards are granted.
    pub on_advancement_completed: unsafe extern "C" fn(Reg, AdvancementCompletedFn) -> i32,
    /// Spawn a registered logical mob as a conversion, with native base initialization.
    pub spawn_conversion: unsafe extern "C" fn(WorldRef, Str, Vec3) -> i32,
    /// Register logical breeding even when the carrier has no native baby form.
    pub add_carrier_breeding_goal: unsafe extern "C" fn(Reg, Str, u8, f64) -> i32,
    /// Configure a finite layout of stable passenger slots on a registered mob.
    pub configure_stable_seats: unsafe extern "C" fn(EntityRef, *const Vec3, usize) -> bool,
    /// Force admission into the requested vacant slot; the mod supplies admission rules.
    pub mount_stable_seat: unsafe extern "C" fn(EntityRef, EntityRef, usize) -> bool,
    /// Stable seat index for a direct passenger, or -1 when unassigned.
    pub stable_passenger_seat: unsafe extern "C" fn(EntityRef, i32) -> i32,
    /// Relative clicked hit during a registered mob interaction.
    pub mob_clicked_hit: unsafe extern "C" fn(EntityRef, *mut Vec3) -> bool,
    /// Sweep a persistent effect actor with exact entity and block contact results.
    pub step_effect_projectile_contact: unsafe extern "C" fn(
        EntityRef,
        Vec3,
        f64,
        *const c_void,
        ProjectileFilter,
        *mut EffectProjectileContact,
    ) -> i32,
    /// Apply the living entity's native knockback and hurt cooldown.
    pub projectile_knockback: unsafe extern "C" fn(EntityRef, f64, f64, f64, i32) -> bool,
    /// Try the living entity's normal safe random teleport at the requested position.
    pub try_random_teleport: unsafe extern "C" fn(EntityRef, Vec3, bool) -> bool,
    /// Start a vanilla cure if the target is a zombie villager with Weakness.
    pub try_cure_zombie_villager: unsafe extern "C" fn(EntityRef, *const [u8; 16], i32) -> bool,
    /// Apply the instant form of a vanilla mob effect, if it has one.
    pub apply_instant_effect: unsafe extern "C" fn(EntityRef, Str, u8) -> bool,
    /// Spawn a falling block from a supplied state at the exact position.
    pub spawn_falling_block: unsafe extern "C" fn(WorldRef, Vec3, u32) -> i32,
    /// Whether the live mob implements shearing and is currently ready for it.
    pub ready_for_shearing: unsafe extern "C" fn(EntityRef) -> bool,
    /// Native tame flag for the requested class: -1 if inapplicable, 0 wild, 1 tame.
    pub tame_status: unsafe extern "C" fn(EntityRef, u8) -> i32,
    /// Register a fresh spawn callback for a logical mob owned by this mod.
    pub on_spawn_context: unsafe extern "C" fn(Reg, Str, VanillaSpawnFn) -> i32,
    /// Spawn and initialize a mob for an explicit fresh-spawn reason.
    pub spawn_with_reason: unsafe extern "C" fn(WorldRef, Str, Vec3, u32) -> i32,
    /// Configure an out-of-raid native raider's patrol target and leadership.
    pub configure_raider_patrol: unsafe extern "C" fn(EntityRef, Pos, bool, bool) -> bool,
    /// Whether this raider is the recorded leader of its current active raid wave.
    pub raid_wave_leader: unsafe extern "C" fn(EntityRef) -> bool,
    /// 1 in range of an occupied village POI, 0 outside, -1 unavailable.
    pub close_to_village: unsafe extern "C" fn(WorldRef, Pos, u32) -> i32,
    /// Read a live villager's same-dimension POI memory.
    pub villager_poi: unsafe extern "C" fn(EntityRef, u8, *mut Pos) -> bool,
    /// Start a villager hiding or return it to the native meeting activity.
    pub set_villager_alarm: unsafe extern "C" fn(EntityRef, bool) -> bool,
    /// Whether the native environment at a loaded position allows a raid to start.
    pub raid_environment_allows_start: unsafe extern "C" fn(WorldRef, Pos) -> i32,
    /// Configure native patrol state while preserving the raider's equipment.
    pub configure_raider_patrol_state: unsafe extern "C" fn(EntityRef, Pos, bool, bool) -> bool,
    /// Sweep a leased projectile with explicit target-box inflation (0 through 1).
    /// Includes native pickable entities and damageable mod actors. No impact effects.
    pub step_controlled_projectile_with_margin: unsafe extern "C" fn(
        EntityRef,
        Vec3,
        f64,
        *const c_void,
        ProjectileFilter,
        *mut ControlledProjectileContact,
    ) -> i32,
    /// Dispatch native block behavior for a confirmed impact at the carrier's current position.
    pub controlled_projectile_block_callback: unsafe extern "C" fn(EntityRef, Pos) -> bool,
    /// Query native owner and world permission for a leased projectile to change a loaded block.
    pub controlled_projectile_may_interact: unsafe extern "C" fn(EntityRef, Pos) -> bool,
    /// Read-only previous-frame hit before the current contact, bounded by the supplied segment.
    /// Outputs the world-space hitbox and damage multiplier. Returns the target ID, or -1.
    pub previous_projectile_hit: unsafe extern "C" fn(
        EntityRef,
        Vec3,
        Vec3,
        Vec3,
        *const c_void,
        ProjectileFilter,
        *mut Vec3,
        *mut MultipartRegion,
    ) -> i32,
    /// Emit the profession (or minecraft:none) attached to a registered POI state.
    pub workstation_profession: unsafe extern "C" fn(u32, Sink) -> bool,
    /// Reroll the live villager bound to the player's current merchant screen.
    pub cycle_current_villager_offers: unsafe extern "C" fn(EntityRef) -> bool,
    /// Sum positive biome spawn weights, optionally excluding a namespace.
    pub spawn_pool_weight: unsafe extern "C" fn(WorldRef, Pos, Str, Str) -> i64,
    /// Native persistent anger for a neutral mob. Returns -1 for other entities.
    pub native_angry: unsafe extern "C" fn(EntityRef) -> i32,
    /// Synchronize a registered mob with the mod's saved owner and sit command.
    pub update_native_pet: unsafe extern "C" fn(EntityRef, *const [u8; 16], bool) -> bool,
    /// Remember a living attacker at the current game time.
    pub remember_attacker: unsafe extern "C" fn(EntityRef, EntityRef) -> bool,
    /// Override a registered rider's feet offset from its current direct vehicle.
    pub set_rider_offset: unsafe extern "C" fn(EntityRef, i32, Vec3) -> bool,
    /// Live holder entity ID, or zero if the entity has no live holder.
    pub leash_holder: unsafe extern "C" fn(EntityRef) -> i32,
    /// Whether a tamable mob was ordered to sit, independent of its current pose.
    pub ordered_to_sit: unsafe extern "C" fn(EntityRef) -> bool,
    /// The living entity currently controlling this vehicle, or zero.
    pub controlling_passenger: unsafe extern "C" fn(EntityRef) -> i32,
    /// Check a stateless falling block type and optionally an exact loaded, empty source cell.
    pub can_spawn_falling_block: unsafe extern "C" fn(WorldRef, u32, *const Pos) -> bool,
    /// Emit ordered positive entries from one actually loaded biome category.
    /// A successful empty list is different from an unloaded position/category.
    pub biome_spawn_entries:
        unsafe extern "C" fn(WorldRef, Pos, Str, *mut c_void, BiomeSpawnEntrySink) -> bool,
    /// Validate the same owned candidate's native placement and spawner check
    /// at a loaded destination without doing a natural spawn or publishing it.
    pub biome_spawner_position: unsafe extern "C" fn(WorldRef, Pos, Pos, Str, Str) -> bool,
    /// Set or clear the native saved PersistenceRequired flag. Does not override other
    /// reasons a mob cannot naturally despawn. False for a non-mob.
    pub set_persistent: unsafe extern "C" fn(EntityRef, bool) -> bool,
}

pub mod villager_poi_kind {
    pub const HOME: u8 = 0;
    pub const JOB_SITE: u8 = 1;
    pub const MEETING_POINT: u8 = 2;
}

pub mod tame_family {
    pub const ABSTRACT_HORSE: u8 = 0;
    pub const TAMABLE_ANIMAL: u8 = 1;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectProjectileContact {
    pub position: Vec3,
    pub target: i32,
    pub block: Pos,
    /// Direction in update order (down, up, north, south, west, east), or -1.
    pub face: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlledProjectileContact {
    pub position: Vec3,
    pub target: i32,
    /// Zero-based index in the published multipart regions, or -1.
    pub region: i32,
    pub damage_multiplier: f32,
    pub block: Pos,
    pub world_border: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MultipartRegion {
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub damage_multiplier: f32,
}

/// The callback may claim the current group; subsequent successful members see that flag.
pub type MobSpawnedFn = unsafe extern "C" fn(WorldRef, EntityRef, u8, u64, bool) -> bool;
pub type MobBredFn = unsafe extern "C" fn(WorldRef, EntityRef, EntityRef, EntityRef);
pub type VillagerWorkFn = unsafe extern "C" fn(WorldRef, EntityRef, bool);
pub type AdvancementCompletedFn = unsafe extern "C" fn(WorldRef, EntityRef, Str);

pub mod natural_spawn_reason {
    pub const NATURAL: u8 = 0;
    pub const CHUNK_GENERATION: u8 = 1;
}

pub type ProjectileFilter = unsafe extern "C" fn(*const c_void, EntityRef) -> bool;
pub type ProjectileImpactFn =
    unsafe extern "C" fn(WorldRef, EntityRef, EntityRef, *const Pos, Vec3, bool) -> bool;

pub type MerchantCloseFn =
    unsafe extern "C" fn(world: WorldRef, player: EntityRef, merchant: EntityRef);

/// A mod mob dying; the entity is still in the world.
pub type MobDeathFn = unsafe extern "C" fn(world: WorldRef, mob: EntityRef);
pub type MobDeathTickFn = unsafe extern "C" fn(world: WorldRef, mob: EntityRef, tick: u8);
/// The saved root entity image and logical kind are borrowed. Emit each saved
/// stack at consecutive sink keys starting at zero; false rejects the plan.
pub type MobDeathDropsFn = unsafe extern "C" fn(kind: Str, record: Str, drops: Sink) -> bool;

/// `SpawnDefinition.location`: vanilla `SpawnPlacementTypes`.
pub mod spawn_location {
    pub const UNRESTRICTED: u8 = 0;
    pub const ON_GROUND: u8 = 1;
    pub const IN_WATER: u8 = 2;
    pub const IN_LAVA: u8 = 3;
    /// ON_GROUND with the default terrain rules of a newly registered, non-immune type.
    pub const ON_GROUND_DEFAULT_MOB: u8 = 4;
}

/// A row from the active biome's native registered spawn list.
#[repr(C)]
pub struct BiomeSpawnEntry {
    pub kind: Str,
    pub weight: i32,
    pub minimum: i32,
    pub maximum: i32,
    pub dimensions: [f32; 2],
}

pub type BiomeSpawnEntrySink = unsafe extern "C" fn(*mut c_void, *const BiomeSpawnEntry);

/// One entry of the biome spawn pools.
#[repr(C)]
pub struct SpawnDefinition {
    /// A mob type the mod registered.
    pub kind: Str,
    /// A biome id or `#tag`; expressions use `|` for alternatives, `&` for
    /// intersections and `!` for excluded terms.
    pub biomes: Str,
    /// Vanilla `MobCategory` name, such as `creature` or `water_ambient`. The carrier's own
    /// category decides the mob cap it counts against.
    pub category: Str,
    pub weight: i32,
    pub min_count: i32,
    pub max_count: i32,
    /// A `spawn_location` value.
    pub location: u8,
    /// Also apply the carrier's vanilla spawn rules before `check`.
    pub carrier_rules: bool,
}

pub const NAMED_NATURAL_SPAWNS: &str = "moddedmc:named_natural_spawns";

/// Startup policy for the namespaced category in SpawnDefinition.category.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct NamedSpawnCategoryPolicy {
    pub cap: i32,
    pub despawn_distance: i32,
    pub friendly: bool,
    pub persistent: bool,
}

/// Stopping rules from the logical mob class, not the biome's random group-size range.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct NamedSpawnPackLimits {
    pub max_cluster_size: i32,
    pub use_carrier_group_stop: bool,
}

/// Startup registration of a separate, mod-owned natural population.
#[repr(C)]
pub struct NamedNaturalSpawnsV1 {
    pub size: usize,
    /// Add a biome pool entry and its own native local/global spawn category.
    pub add: unsafe extern "C" fn(
        Reg,
        *const SpawnDefinition,
        NamedSpawnCategoryPolicy,
        NamedSpawnPackLimits,
        SpawnCheckFn,
    ) -> i32,
}

/// A position the spawner is trying for a mod mob.
#[repr(C)]
pub struct SpawnCheck {
    pub kind: Str,
    pub position: Pos,
    /// The biome there.
    pub biome: Str,
    /// Summed weight of the vanilla entries in this category's pool there.
    pub vanilla_weight: i32,
    /// True during chunk generation, false for the natural spawner.
    pub chunk_generation: bool,
}

pub type SpawnCheckFn = unsafe extern "C" fn(world: WorldRef, check: *const SpawnCheck) -> bool;

/// Size of the mobs table before `on_death` was appended.
pub const MOBS_V1_BASE_SIZE: usize = std::mem::offset_of!(MobsV1, on_death);

pub const VANILLA_MOB_ADVANCEMENTS: &str = "moddedmc:vanilla_mob_advancements";

/// Startup membership of an owned logical mob in built-in advancement groups.
#[repr(C)]
pub struct VanillaMobAdvancementsV1 {
    pub size: usize,
    pub set_membership: unsafe extern "C" fn(Reg, Str, bool, bool) -> i32,
}

pub const JUVENILE_RETENTION: &str = "moddedmc:juvenile_retention";

/// Mark eligible young mobs for persistent growth resets.
#[repr(C)]
pub struct JuvenileRetentionV1 {
    pub size: usize,
    pub enable: unsafe extern "C" fn(Reg),
    pub retain: unsafe extern "C" fn(EntityRef, bool) -> bool,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(JuvenileRetentionV1, size) == 0);
    assert!(std::mem::offset_of!(JuvenileRetentionV1, enable) == word);
    assert!(std::mem::offset_of!(JuvenileRetentionV1, retain) == 2 * word);
    assert!(size_of::<JuvenileRetentionV1>() == 3 * word);
};

pub const CUSTOM_BREEDING: &str = "moddedmc:custom_breeding";

/// Logical growth and parent transitions for species with a mod-owned birth path.
#[repr(C)]
pub struct CustomBreedingV1 {
    pub size: usize,
    pub enable: unsafe extern "C" fn(Reg, Str) -> i32,
    pub finish_pair: unsafe extern "C" fn(EntityRef, EntityRef, u8) -> bool,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(CustomBreedingV1, size) == 0);
    assert!(std::mem::offset_of!(CustomBreedingV1, enable) == word);
    assert!(std::mem::offset_of!(CustomBreedingV1, finish_pair) == 2 * word);
    assert!(size_of::<CustomBreedingV1>() == 3 * word);
};

pub const PIG_LITTERS: &str = "moddedmc:pig_litters";

/// Register inclusive litter and golden carrot bonus ranges for native pigs.
#[repr(C)]
pub struct PigLittersV1 {
    pub size: usize,
    pub set_litter: unsafe extern "C" fn(Reg, u32, u32, bool, u32, u32) -> i32,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(PigLittersV1, size) == 0);
    assert!(std::mem::offset_of!(PigLittersV1, set_litter) == word);
    assert!(size_of::<PigLittersV1>() == 2 * word);
};

pub const ARMOR_STANDS: &str = "moddedmc:armor_stands";

/// Set the initial arm flag on newly created armor stands.
#[repr(C)]
pub struct ArmorStandsV1 {
    pub size: usize,
    pub enable_arms: unsafe extern "C" fn(Reg),
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(ArmorStandsV1, size) == 0);
    assert!(std::mem::offset_of!(ArmorStandsV1, enable_arms) == word);
    assert!(size_of::<ArmorStandsV1>() == 2 * word);
};

pub const EQUINE_SWIMMING: &str = "moddedmc:equine_swimming";

/// Register vertical movement for occupied equines in deep water.
#[repr(C)]
pub struct EquineSwimmingV1 {
    pub size: usize,
    pub set_lift: unsafe extern "C" fn(Reg, f64) -> i32,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(EquineSwimmingV1, size) == 0);
    assert!(std::mem::offset_of!(EquineSwimmingV1, set_lift) == word);
    assert!(size_of::<EquineSwimmingV1>() == 2 * word);
};

pub const MOB_DEATH_RULES: &str = "moddedmc:mob_death_rules";

/// Opt in to native summoner death and villager infection policies.
#[repr(C)]
pub struct MobDeathRulesV1 {
    pub size: usize,
    pub vexes_die_with_owner: unsafe extern "C" fn(Reg),
    pub guaranteed_villager_infection: unsafe extern "C" fn(Reg),
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(MobDeathRulesV1, size) == 0);
    assert!(std::mem::offset_of!(MobDeathRulesV1, vexes_die_with_owner) == word);
    assert!(std::mem::offset_of!(MobDeathRulesV1, guaranteed_villager_infection) == 2 * word);
    assert!(size_of::<MobDeathRulesV1>() == 3 * word);
};

pub const SLIME_SPLITS: &str = "moddedmc:slime_splits";

/// Select magma cube children for slimes killed by registered damage types.
#[repr(C)]
pub struct SlimeSplitsV1 {
    pub size: usize,
    pub magma_on: unsafe extern "C" fn(Reg, Str) -> i32,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(SlimeSplitsV1, size) == 0);
    assert!(std::mem::offset_of!(SlimeSplitsV1, magma_on) == word);
    assert!(size_of::<SlimeSplitsV1>() == 2 * word);
};

/// Initialize one prepared child synchronously, before it is visible in the world.
pub type SlimeChildInit = unsafe extern "C" fn(*mut c_void, EntityRef) -> bool;

/// Slime transformations with prepared native offspring for registered species.
#[repr(C)]
pub struct SlimeSplitsV2 {
    pub size: usize,
    pub magma_on: unsafe extern "C" fn(Reg, Str) -> i32,
    /// Spawn a registered dying parent's own species with original native split metadata.
    pub registered_child: unsafe extern "C" fn(EntityRef, Vec3, *mut c_void, SlimeChildInit) -> i32,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(SlimeSplitsV2, size) == 0);
    assert!(std::mem::offset_of!(SlimeSplitsV2, magma_on) == word);
    assert!(std::mem::offset_of!(SlimeSplitsV2, registered_child) == 2 * word);
    assert!(size_of::<SlimeSplitsV2>() == 3 * word);
};

pub const LIVING_FALLS: &str = "moddedmc:living_falls";

/// Living fall distance and vertical speed before damage.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LivingFall {
    pub distance: f64,
    pub velocity_y: f64,
}

pub type LivingFallFn = unsafe extern "C" fn(Str, LivingFall) -> LivingFall;

/// Adjust living falls before damage and passenger propagation.
#[repr(C)]
pub struct LivingFallsV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, LivingFallFn) -> i32,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(LivingFallsV1, size) == 0);
    assert!(std::mem::offset_of!(LivingFallsV1, register) == word);
    assert!(size_of::<LivingFallsV1>() == 2 * word);
    assert!(std::mem::offset_of!(LivingFall, distance) == 0);
    assert!(std::mem::offset_of!(LivingFall, velocity_y) == 8);
    assert!(size_of::<LivingFall>() == 16);
};

pub const DRAGON_FIGHT_DROPS: &str = "moddedmc:dragon_fight_drops";

/// Register item drops at a specific death tick of a managed End dragon.
#[repr(C)]
pub struct DragonFightDropsV1 {
    pub size: usize,
    pub add: unsafe extern "C" fn(Reg, u8, bool, Str) -> i32,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(DragonFightDropsV1, size) == 0);
    assert!(std::mem::offset_of!(DragonFightDropsV1, add) == word);
    assert!(size_of::<DragonFightDropsV1>() == 2 * word);
};

pub const MOB_LOOT: &str = "moddedmc:mob_loot";

#[repr(C)]
pub struct MobLootV1 {
    pub size: usize,
    /// Save an empty death loot table override on a registered mob.
    pub suppress: unsafe extern "C" fn(entity: EntityRef) -> bool,
    /// Select an alternate native table only when the registered default is still active.
    pub select_default: unsafe extern "C" fn(entity: EntityRef, table: Str) -> bool,
    /// Register an additive Looting bonus for this logical mob's kills.
    pub killer_looting_bonus: unsafe extern "C" fn(reg: Reg, kind: Str, bonus: u32) -> i32,
    /// Queue an independent native table roll after the base death loot.
    pub append_death: unsafe extern "C" fn(entity: EntityRef, table: Str) -> bool,
    /// Capture native table loot, equipment drops and XP and hold until the final death tick.
    pub defer_death_drops: unsafe extern "C" fn(EntityRef, u8, u8, u16) -> bool,
    /// On the final death tick, reserve a replaceable drop cell in the mob's column.
    pub prepare_delayed_items: unsafe extern "C" fn(EntityRef, *mut Pos) -> bool,
    /// Run a registered mob's kill callback before the victim's native table roll.
    pub on_kill: unsafe extern "C" fn(Reg, Str, MobKillFn) -> i32,
    /// Apply glowing and/or finite extended lifetime to this mob's immediate native death drops.
    /// Only callable from the initial death callback; does not defer items or experience.
    pub set_immediate_death_drop_flags: unsafe extern "C" fn(EntityRef, u8) -> bool,
    /// Consume a mob's main-hand stack and drop a barter table with that mob as THIS_ENTITY.
    pub finish_barter: unsafe extern "C" fn(EntityRef, Str) -> bool,
    /// Advance an exact live paid mob payload and publish one native stack above that mob.
    pub drop_paid_stack: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const [u8; 16],
        *const ActorPayloadEdit,
        Str,
        f32,
    ) -> bool,
    /// Emit one randomly selected native deferred drop during this exact mob's death tick.
    pub release_deferred_item: unsafe extern "C" fn(EntityRef, Vec3, Vec3) -> bool,
}

/// Arguments are world, killer and victim. True selects the empty native loot table.
pub type MobKillFn = unsafe extern "C" fn(WorldRef, EntityRef, EntityRef) -> bool;

/// Presentation flags shared by physical item-entity spawn operations.
pub mod item_entity_flags {
    pub const GLOWING: u8 = 2;
    /// Vanilla finite extended lifetime: item age starts at -6000 and expires at +6000.
    pub const EXTENDED_LIFETIME: u8 = 8;
    pub const ALL: u8 = GLOWING | EXTENDED_LIFETIME;
}

pub mod death_drop_flags {
    pub const NO_GRAVITY: u8 = 1;
    pub const GLOWING: u8 = super::item_entity_flags::GLOWING;
    pub const UNLIMITED_LIFETIME: u8 = 4;
    pub const EXTENDED_LIFETIME: u8 = super::item_entity_flags::EXTENDED_LIFETIME;
    /// Keep the attributed native XP reward at death while holding item stacks.
    /// Require the pulsed loot suffix before setting this bit on an older ABI.
    pub const IMMEDIATE_EXPERIENCE: u8 = 16;
    pub const ALL: u8 =
        NO_GRAVITY | GLOWING | UNLIMITED_LIFETIME | EXTENDED_LIFETIME | IMMEDIATE_EXPERIENCE;
}

pub const STRUCTURE_MOBS: &str = "moddedmc:structure_mobs";

/// Initialize a registered mob from a structure's saved entity tag, before adding it to the world.
pub type StructureMobInitFn = unsafe extern "C" fn(mob: EntityRef, nbt: Str);

#[repr(C)]
pub struct StructureMobsV1 {
    pub size: usize,
    pub on_load: unsafe extern "C" fn(reg: Reg, kind: Str, callback: StructureMobInitFn) -> i32,
    /// Stage a piece-bounded natural spawn override. SpawnDefinition.biomes holds a
    /// structure ID or tag expression for this call.
    pub add_spawn:
        unsafe extern "C" fn(reg: Reg, def: *const SpawnDefinition, check: SpawnCheckFn) -> i32,
}

pub const MERCHANT_SCREEN: &str = "moddedmc:merchant_screen";

/// Update the quotes after settling an offer or rerolling. -1 requests a reroll.
pub type MerchantActionFn =
    unsafe extern "C" fn(WorldRef, EntityRef, Pos, u64, i32, Str, Sink) -> bool;

/// Borrowed offer quotes and callbacks for a transactional merchant screen.
#[repr(C)]
pub struct MerchantScreenOpen {
    pub world: WorldRef,
    pub player: EntityRef,
    pub position: Pos,
    pub incarnation: u64,
    pub title: Str,
    pub quotes: Str,
    pub action: MerchantActionFn,
}

/// Open a native merchant screen backed by a mod-owned settlement.
#[repr(C)]
pub struct MerchantScreenV1 {
    pub size: usize,
    pub open: unsafe extern "C" fn(*const MerchantScreenOpen) -> bool,
}

pub const MOB_STORAGE: &str = "moddedmc:mob_storage";

#[repr(C)]
pub struct MobStorageV1 {
    pub size: usize,
    /// Save a living registered mob, vanilla villager or iron golem as named-root NBT, excluding passengers.
    pub save: unsafe extern "C" fn(entity: EntityRef, out: Sink) -> bool,
    /// Restore a saved registered mob or vanilla villager at a loaded, unoccupied position with its original UUID.
    /// Returns its new runtime entity ID, or -1 if it could not be spawned.
    pub restore: unsafe extern "C" fn(world: WorldRef, kind: Str, nbt: Str, at: Vec3) -> i32,
}

#[repr(C)]
pub struct MobStorageV1Transfer {
    pub base: MobStorageV1,
    /// Transfer a live registered mob to a loaded destination, preserving its UUID and NBT.
    /// Returns the new entity ID; failure leaves the original in place.
    pub transfer: unsafe extern "C" fn(EntityRef, WorldRef, Vec3) -> i32,
}

#[repr(C)]
pub struct MobStorageV1Lookup {
    pub base: MobStorageV1Transfer,
    /// -1 unknown/ambiguous, 0 absent, 1 live, 2 dormant. For 1 and 2,
    /// writes chunk coordinates and a save-relative dimension path to the sink.
    pub lookup: unsafe extern "C" fn(WorldRef, *const [u8; 16], *mut [i32; 2], Sink) -> i32,
}

/// Mob storage v1 extended with saved mob snapshot cloning.
#[repr(C)]
pub struct MobStorageV1Clone {
    pub base: MobStorageV1Lookup,
    /// Clone saved mob data with a fresh UUID, without spawning the entity.
    pub clone_snapshot:
        unsafe extern "C" fn(Str, Str, *const [u8; 16], *mut [u8; 16], Sink) -> bool,
}

/// Mob snapshots with journaled archive restoration.
#[repr(C)]
pub struct MobStorageV2 {
    pub base: MobStorageV1Clone,
    /// 0 for an unsupported root, 1 for passive, 2 for hostile.
    pub storable_mob: unsafe extern "C" fn(EntityRef) -> u8,
    /// Queue one collision-checked living entity with the archive edit in one durable decision.
    pub restore_archive:
        unsafe extern "C" fn(WorldRef, Str, Str, Vec3, f32, *const OutputArchiveEdit) -> bool,
}

/// Read-only snapshots of ordinary live, unmounted, storable living roots.
#[repr(C)]
pub struct MobStorageV3 {
    pub base: MobStorageV2,
    /// Canonical named-root NBT (at most MAX_STACK_BYTES), never player data,
    /// passengers or a removed entity. No mutation, transfer or restoration.
    pub snapshot_living_root: unsafe extern "C" fn(EntityRef, Sink) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(MobStorageV3, snapshot_living_root) == size_of::<MobStorageV2>());
};

/// Optional per-species opt-out from a fish carrier's dry-ground impulse.
pub const FISH_GROUND_FLOP: &str = "moddedmc:fish_ground_flop";

/// Registration-only overrides of an owned species' inherited dry-land fish behavior.
#[repr(C)]
pub struct FishGroundFlopV1 {
    /// Number of bytes in this interface table.
    pub size: usize,
    /// During registration only. The named fish-carried mob must belong to the caller.
    pub disable_carrier_flop: unsafe extern "C" fn(Reg, Str) -> i32,
}

pub const FISH_BUCKETS: &str = "moddedmc:fish_buckets";

#[repr(C)]
pub struct FishBucketsV1 {
    pub size: usize,
    /// Associate a staged COD_BUCKET-carried item and a staged fish-carried mob.
    pub bind: unsafe extern "C" fn(reg: Reg, item: Str, mob: Str) -> i32,
    /// Associate a staged LAVA_BUCKET-carried item and a staged fish-carried mob.
    pub bind_lava: unsafe extern "C" fn(reg: Reg, item: Str, mob: Str) -> i32,
    /// Preserve one mod-owned entity data compound on capture and release.
    pub preserve_data:
        unsafe extern "C" fn(Reg, Str, Str, unsafe extern "C" fn(EntityRef, Str)) -> i32,
    /// Retain the registered fish's physical main-hand stack if it matches this item tag.
    pub retain_main_hand: unsafe extern "C" fn(reg: Reg, item: Str, item_tag: Str) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(FishBucketsV1, preserve_data) == 3 * size_of::<usize>());
    assert!(std::mem::offset_of!(FishBucketsV1, retain_main_hand) == 4 * size_of::<usize>());
    assert!(size_of::<FishBucketsV1>() == 5 * size_of::<usize>());
};

/// Registration of bucketable fish living in a mod's own fluid.
#[repr(C)]
pub struct FishBucketsV2 {
    pub size: usize,
    pub bind_native: unsafe extern "C" fn(
        reg: Reg,
        items: *const Str,
        count: usize,
        mob: Str,
        fluid_bucket: Str,
        variant_key: Str,
    ) -> i32,
    pub air_supply: unsafe extern "C" fn(reg: Reg, mob: Str, submerged: i16, released: i16) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(FishBucketsV2, bind_native) == size_of::<usize>());
    assert!(std::mem::offset_of!(FishBucketsV2, air_supply) == 2 * size_of::<usize>());
    assert!(size_of::<FishBucketsV2>() == 3 * size_of::<usize>());
};

pub const SPAWN_EGGS: &str = "moddedmc:spawn_eggs";

#[repr(C)]
pub struct SpawnEggsV1 {
    pub size: usize,
    /// Bind a staged custom spawn-egg item to a staged mob.
    pub bind: unsafe extern "C" fn(reg: Reg, item: Str, mob: Str) -> i32,
    /// Spawn one creature from a serialized stack at a loaded block; never debit the stack.
    pub spawn: unsafe extern "C" fn(world: WorldRef, pos: Pos, stack: Str) -> bool,
}

pub const ARROW_RECOVERY: &str = "moddedmc:arrow_recovery";

/// Durable held-stack and registered mob state exchange with optional item return.
pub const MOB_HAND_TRANSACTION: &str = "moddedmc:mob_hand_transaction";

/// Exact owner-scoped chest exchange in an authenticated empty main-hand
/// native ArmorStand interaction. No caller-proposed replacement item.
pub const ARMOR_STAND_CHEST_SWAP: &str = "moddedmc:armor_stand_chest_swap";

/// Authenticated owner-scoped physical chest exchange with a native armor stand.
#[repr(C)]
pub struct ArmorStandChestSwapV1 {
    pub size: usize,
    pub swap: unsafe extern "C" fn(
        player: EntityRef,
        hand: StackRef,
        stand: EntityRef,
        expected_player: Str,
        expected_stand: Str,
    ) -> bool,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(ArmorStandChestSwapV1, swap) == word);
    assert!(size_of::<ArmorStandChestSwapV1>() == 2 * word);
};

pub const MOB_CONTAINERS: &str = "moddedmc:mob_containers";

/// Active held-slot mob release. Returns 1 for main hand, 0 for offhand and -1 on failure.
pub type MobContainerReleaseFn = unsafe extern "C" fn(
    player: EntityRef,
    hand: StackRef,
    kind: Str,
    saved: Str,
    at: Vec3,
    empty_container: Str,
) -> i32;

/// Capture a mob into one held container or release it and return the empty container.
#[repr(C)]
pub struct MobContainersV1 {
    pub size: usize,
    pub capture: unsafe extern "C" fn(
        player: EntityRef,
        hand: StackRef,
        target: EntityRef,
        context: *mut c_void,
        encode: CaptureMobFn,
    ) -> bool,
    /// Returns 1 for main hand, 0 for offhand and -1 on failure.
    pub release: unsafe extern "C" fn(
        player: EntityRef,
        hand: StackRef,
        kind: Str,
        saved: Str,
        at: Vec3,
        empty_container: Str,
    ) -> i32,
}

/// Optional v1 tail: transform a unique filled item and restore its original saved actor,
/// even in Creative. The original v1 release retains its renewable Creative semantics.
#[repr(C)]
pub struct MobContainersV1SingleUse {
    pub base: MobContainersV1,
    pub release_single_use: MobContainerReleaseFn,
}

#[test]
fn mob_containers_v1_layout() {
    use std::mem::offset_of;
    assert_eq!(offset_of!(MobContainersV1, size), 0);
    assert_eq!(offset_of!(MobContainersV1, capture), 8);
    assert_eq!(offset_of!(MobContainersV1, release), 16);
    assert_eq!(size_of::<MobContainersV1>(), 24);
    assert_eq!(offset_of!(MobContainersV1SingleUse, base), 0);
    assert_eq!(
        offset_of!(MobContainersV1SingleUse, release_single_use),
        size_of::<MobContainersV1>()
    );
    assert_eq!(
        size_of::<MobContainersV1SingleUse>(),
        size_of::<MobContainersV1>() + size_of::<MobContainerReleaseFn>()
    );
}

pub const MOB_REPLACEMENT: &str = "moddedmc:mob_replacement";

pub const ACTOR_RIDER_TRANSACTION: &str = "moddedmc:actor_rider_transaction";

/// Compare and replace a native actor and its directly mounted mob's payloads.
#[repr(C)]
pub struct ActorRiderTransactionV1 {
    pub size: usize,
    /// Journal a native actor's payload and the opaque mob state of its only rider.
    pub compare: unsafe extern "C" fn(WorldRef, EntityRef, EntityRef, Str, Str, Str, Str) -> bool,
}

/// Journal named data edits along with actor and rider payload changes.
#[repr(C)]
pub struct ActorRiderTransactionV1Data {
    pub base: ActorRiderTransactionV1,
    /// Commit actor payload and named compound edits with a directly mounted mob's state.
    pub compare_with_data: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        EntityRef,
        *const ActorPayloadEdit,
        *const ActorPayloadEdit,
        *const ActorDataEdit,
        usize,
    ) -> bool,
}

/// Borrowed descriptor for a registered mob to publish with a journaled edit.
#[repr(C)]
pub struct JournaledMobSpawn {
    pub uuid: [u8; 16],
    pub kind: Str,
    pub position: Vec3,
    pub state: Str,
    pub name: Str,
}

/// Journaled replacement or purchase of a native mob root.
#[repr(C)]
pub struct MobReplacementV1 {
    pub size: usize,
    pub replace: unsafe extern "C" fn(
        world: WorldRef,
        source: EntityRef,
        source_snapshot: Str,
        spawn: *const JournaledMobSpawn,
        release_job_site: bool,
        player: EntityRef,
        hand: StackRef,
        expected_hand: Str,
        replacement_hand: Str,
        additional_debit: u32,
        archive: *const OutputArchiveEdit,
    ) -> bool,
    pub restore: unsafe extern "C" fn(
        world: WorldRef,
        source: EntityRef,
        expected: Str,
        saved_villager: Str,
        drops: *const Str,
        count: usize,
        archive: *const OutputArchiveEdit,
    ) -> bool,
    pub purchase: unsafe extern "C" fn(
        player: EntityRef,
        hand: StackRef,
        merchant: EntityRef,
        stock: *const ActorPayloadEdit,
        payment: *const ActorPayloadEdit,
        additional_debit: u32,
        source: EntityRef,
        source_snapshot: Str,
        spawn: *const JournaledMobSpawn,
        release_job_site: bool,
        archive: *const OutputArchiveEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(JournaledMobSpawn, kind) == 16);
    assert!(size_of::<JournaledMobSpawn>() == 88);
    assert!(std::mem::offset_of!(MobReplacementV1, replace) == 8);
    assert!(std::mem::offset_of!(MobReplacementV1, restore) == 16);
    assert!(std::mem::offset_of!(MobReplacementV1, purchase) == 24);
    assert!(size_of::<MobReplacementV1>() == 32);
};

/// Durable exchange involving a borrowed held stack and a registered mob.
#[repr(C)]
pub struct MobHandTransactionV1 {
    pub size: usize,
    pub compare: unsafe extern "C" fn(
        player: EntityRef,
        hand: StackRef,
        mob: EntityRef,
        expected: Str,
        replacement: Str,
        credit: Str,
        payload: *const ActorPayloadEdit,
        additional_debit: u32,
        archive: *const OutputArchiveEdit,
    ) -> bool,
    /// Compare a clicked actor's payload or include one native hand of a registered mob.
    pub compare_entity: unsafe extern "C" fn(
        player: EntityRef,
        hand: StackRef,
        entity: EntityRef,
        expected: Str,
        replacement: Str,
        payload: *const ActorPayloadEdit,
        credit: Str,
        equipment: *const MobHandEquipmentEdit,
    ) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(MobHandTransactionV1, compare) == 8);
    assert!(std::mem::offset_of!(MobHandTransactionV1, compare_entity) == 16);
    assert!(size_of::<MobHandTransactionV1>() == 24);
};

/// An exact edit to a registered mob's native equipment. Empty bytes are air.
#[repr(C)]
pub struct MobHandEquipmentEdit {
    /// 0 is main hand, 1 is offhand.
    pub hand: u8,
    /// Give a presentation copy a native drop chance of zero.
    pub suppress_drop: bool,
    pub expected: Str,
    pub replacement: Str,
}

/// Controlled native arrows that can become recoverable on landing.
#[repr(C)]
pub struct ArrowRecoveryV1 {
    pub size: usize,
    /// Sweep a leased vanilla arrow. On real terrain contact, release it with
    /// one pickup stack (empty bytes select a plain arrow). Returns -1 on
    /// error, 0 for a miss, 1 for a non-embedded block hit, 2 for an entity
    /// hit and 3 after handing off the embedded arrow to native simulation.
    pub step_recoverable_arrow: unsafe extern "C" fn(
        EntityRef,
        Vec3,
        Str,
        *const c_void,
        ProjectileFilter,
        *mut ControlledProjectileContact,
    ) -> i32,
}

/// Arrow recovery with native typed ammunition spawn and post-hit effects.
#[repr(C)]
pub struct ArrowRecoveryV1Typed {
    pub base: ArrowRecoveryV1,
    /// Spawn a native controlled arrow with sampled ammunition and weapon data.
    pub spawn_typed_arrow: unsafe extern "C" fn(WorldRef, EntityRef, Vec3, Vec3, Str, Str) -> i32,
    /// Apply native effects after the caller's filtered damage was accepted.
    pub apply_arrow_effects: unsafe extern "C" fn(EntityRef, EntityRef) -> bool,
}

/// Recoverable arrows with damage projected from the saved weapon.
#[repr(C)]
pub struct ArrowRecoveryV1Damage {
    pub base: ArrowRecoveryV1Typed,
    /// Compute weapon-modified base damage using the exact retained firing stack.
    pub modify_arrow_damage: unsafe extern "C" fn(EntityRef, EntityRef, f64) -> f64,
}

/// Native arrow damage with pre-impact ignition and rejection rollback.
#[repr(C)]
pub struct ArrowRecoveryV1Impact {
    pub base: ArrowRecoveryV1Damage,
    pub hurt_arrow: unsafe extern "C" fn(EntityRef, EntityRef, EntityRef, f32, u32) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(ArrowRecoveryV1, step_recoverable_arrow) == size_of::<usize>());
    assert!(size_of::<ArrowRecoveryV1>() == 2 * size_of::<usize>());
};

pub const ARROW_AMMO: &str = "moddedmc:arrow_ammo";

/// A living target was successfully damaged by this arrow. The target is borrowed for the call.
pub type ArrowHurtFn = unsafe extern "C" fn(item: Str, target: EntityRef);

/// Additional effects after a successful native arrow hit.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ArrowPostHit {
    pub bonus_damage: f32,
    pub blocking_item_damage: u32,
}

pub type ArrowPostHitFn = unsafe extern "C" fn(
    item: Str,
    target: EntityRef,
    base_damage: f64,
    breathes_underwater: bool,
) -> ArrowPostHit;

#[repr(C)]
pub struct ArrowAmmoV1 {
    pub size: usize,
    /// Configure an arrow-carried item already staged by this mod.
    pub bind: unsafe extern "C" fn(
        reg: Reg,
        item: Str,
        velocity_multiplier: f32,
        water_inertia: f64,
        after_hurt: ArrowHurtFn,
    ) -> i32,
    /// Optional contextual effects, applied with the native projectile and owner.
    pub bind_post_hit: unsafe extern "C" fn(Reg, Str, ArrowPostHitFn) -> i32,
}

pub const MOB_HEALTH: &str = "moddedmc:mob_health";

pub const ATTRIBUTE_MODIFIERS: &str = "moddedmc:attribute_modifiers";

/// Native attribute modifier operations.
pub const ATTRIBUTE_ADD_VALUE: u8 = 0;
pub const ATTRIBUTE_ADD_MULTIPLIED_BASE: u8 = 1;
pub const ATTRIBUTE_ADD_MULTIPLIED_TOTAL: u8 = 2;

#[repr(C)]
pub struct AttributeModifiersV1 {
    pub size: usize,
    /// Add or replace a namespaced modifier on a living entity, including players.
    pub set: unsafe extern "C" fn(EntityRef, Str, Str, f64, u8, bool) -> bool,
    /// Remove only the named modifier. Removing an absent modifier is successful.
    pub remove: unsafe extern "C" fn(EntityRef, Str, Str) -> bool,
}

pub const MOB_PRESENTATION: &str = "moddedmc:mob_presentation";

#[repr(C)]
pub struct MobPresentationV1 {
    pub size: usize,
    /// Publish a transient visual pose and variant for a registered mod mob.
    /// The host sends these to tracking companion clients; gameplay data stays private.
    pub set: unsafe extern "C" fn(WorldRef, EntityRef, Str, Str) -> bool,
    /// Replace the complete transient model-part sample. An empty slice clears it.
    pub set_parts:
        unsafe extern "C" fn(WorldRef, EntityRef, *const MobPartTransform, usize) -> bool,
    /// Publish one compact seeded scatter of repeated model parts. Null clears it.
    pub set_scatter: unsafe extern "C" fn(WorldRef, EntityRef, *const MobPartScatter) -> bool,
}

/// A one-based inclusive instance range, sampled without per-instance network data.
/// The row-major basis maps local scatter offsets to model pixels.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MobPartScatter {
    pub part: Str,
    pub first: u32,
    pub last: u32,
    pub previous_last: u32,
    pub seed: u32,
    pub ticks: u32,
    pub progress: f32,
    pub spread: f32,
    pub bob: f32,
    pub basis: [f32; 9],
    pub origin: [f32; 3],
    pub scale: [f32; 3],
}

/// A borrowed, named model-part transform in Citadel pixels and radians.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MobPartTransform {
    pub name: Str,
    pub translation: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    pub uv_scale: [f32; 2],
    pub visible: bool,
}

pub const MAX_MOB_PART_TRANSFORMS: usize = 64;

#[repr(C)]
pub struct MobHealthV1 {
    pub size: usize,
    /// Set the health of a live registered mob without issuing a damage or heal event.
    /// Only finite values above zero and at or below the mob's maximum are accepted.
    pub set_health: unsafe extern "C" fn(entity: EntityRef, health: f32) -> bool,
    pub set_attribute_base:
        unsafe extern "C" fn(entity: EntityRef, attribute: Str, value: f64) -> bool,
    /// Set the removal delay for a dying registered mob (vanilla default: 20 ticks).
    pub set_death_animation_ticks: unsafe extern "C" fn(entity: EntityRef, ticks: u8) -> bool,
}

pub const MOB_STEERING: &str = "moddedmc:mob_steering";

/// Parameters of the vanilla smooth swimming movement controller.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SmoothSwimming {
    pub max_turn_x: i32,
    pub max_turn_y: i32,
    pub water_speed: f32,
    pub land_speed: f32,
    pub apply_gravity: bool,
}

/// Movement control for registered mobs.
#[repr(C)]
pub struct MobSteeringV1 {
    pub size: usize,
    pub set_speed: unsafe extern "C" fn(EntityRef, f32) -> bool,
    pub smooth_swimming: unsafe extern "C" fn(Reg, Str, SmoothSwimming) -> i32,
}

/// Independent table for installing an aquatic move control before the first AI step.
#[repr(C)]
pub struct MobSteeringV2 {
    pub size: usize,
    pub aquatic: unsafe extern "C" fn(Reg, Str, f32, f32, bool) -> i32,
}

/// Use ordinary ground movement instead of the carrier's special travel.
#[repr(C)]
pub struct MobSteeringV3 {
    pub size: usize,
    pub ground: unsafe extern "C" fn(Reg, Str) -> i32,
}

#[test]
fn mob_steering_v3_layout() {
    use std::mem::offset_of;
    assert_eq!(offset_of!(MobSteeringV3, size), 0);
    assert_eq!(offset_of!(MobSteeringV3, ground), 8);
    assert_eq!(size_of::<MobSteeringV3>(), 16);
}

#[test]
fn mob_steering_v2_layout() {
    use std::mem::offset_of;
    assert_eq!(offset_of!(MobSteeringV2, size), 0);
    assert_eq!(offset_of!(MobSteeringV2, aquatic), 8);
    assert_eq!(size_of::<MobSteeringV2>(), 16);
}

#[test]
fn mob_steering_v1_layout() {
    use std::mem::offset_of;
    assert_eq!(offset_of!(MobSteeringV1, size), 0);
    assert_eq!(offset_of!(MobSteeringV1, set_speed), 8);
    assert_eq!(offset_of!(MobSteeringV1, smooth_swimming), 16);
    assert_eq!(size_of::<MobSteeringV1>(), 24);
    assert_eq!(offset_of!(SmoothSwimming, max_turn_x), 0);
    assert_eq!(offset_of!(SmoothSwimming, max_turn_y), 4);
    assert_eq!(offset_of!(SmoothSwimming, water_speed), 8);
    assert_eq!(offset_of!(SmoothSwimming, land_speed), 12);
    assert_eq!(offset_of!(SmoothSwimming, apply_gravity), 16);
    assert_eq!(size_of::<SmoothSwimming>(), 20);
    assert_eq!(MobNavigator::RegisteredFluidSwimmer as u8, 7);
    assert_eq!(MobNavigator::AmphibiousSwimmer as u8, 8);
    assert_eq!(carrier_behavior::WATER_TRAVEL, 64);
    assert_eq!(carrier_behavior::ALL & carrier_behavior::WATER_TRAVEL, 0);
    assert_eq!(
        carrier_behavior::ALL & carrier_behavior::NON_CONTROLLING_MOB_RIDERS,
        0
    );
}

pub const MOB_LIFECYCLE: &str = "moddedmc:mob_lifecycle";

/// Carrier features that a registered mob can suppress independently of its goals.
pub mod carrier_behavior {
    pub const EGG_LAYING: u8 = 1;
    pub const FLUTTER: u8 = 2;
    pub const CURL: u8 = 4;
    pub const HOPPING: u8 = 8;
    pub const ROOSTING: u8 = 16;
    pub const ALL: u8 = EGG_LAYING | FLUTTER | CURL | HOPPING | ROOSTING;
    /// Suppress size-derived attributes on reload, touch damage, and vanilla splitting.
    pub const SLIME: u8 = 32;
    /// Fall back to `LivingEntity` water movement instead of the carrier's water-specific travel.
    pub const WATER_TRAVEL: u8 = 64;
    /// A mounted mob remains an ordinary passenger and does not steer this kind.
    pub const NON_CONTROLLING_MOB_RIDERS: u8 = 128;
    pub const SUPPORTED: u8 = ALL | SLIME | WATER_TRAVEL | NON_CONTROLLING_MOB_RIDERS;
}

/// When used as the mob step sound, play the current block's native sound.
pub const BLOCK_STEP_SOUND: &str = "@block_step";

pub type MobTickFn = unsafe extern "C" fn(WorldRef, EntityRef);
/// Return true to use the supplied movement input in standard native travel.
pub type MobTravelFn = unsafe extern "C" fn(WorldRef, EntityRef, *mut Vec3) -> bool;

#[repr(C)]
pub struct MobLifecycleV1 {
    pub size: usize,
    pub configure: unsafe extern "C" fn(
        reg: Reg,
        kind: Str,
        suppress: u8,
        tick: Option<MobTickFn>,
        travel: Option<MobTravelFn>,
    ) -> i32,
    pub age: unsafe extern "C" fn(entity: EntityRef, out: *mut i32) -> bool,
    pub name: unsafe extern "C" fn(entity: EntityRef, out: Sink) -> bool,
    pub attribute_base:
        unsafe extern "C" fn(entity: EntityRef, attribute: Str, out: *mut f64) -> bool,
}

/// A complete travel step. True means the callback performed movement itself.
pub type MobTravelOverrideFn = unsafe extern "C" fn(WorldRef, EntityRef, Vec3) -> bool;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MobPose {
    Standing,
    Crouching,
    Swimming,
    FallFlying,
    Sitting,
}

#[repr(C)]
pub struct MobLifecycleV1Physics {
    pub base: MobLifecycleV1,
    pub configure_physics: unsafe extern "C" fn(Reg, Str, MobTravelOverrideFn) -> i32,
    pub set_pose: unsafe extern "C" fn(EntityRef, u8) -> bool,
    pub set_no_physics: unsafe extern "C" fn(EntityRef, bool) -> bool,
    pub move_relative: unsafe extern "C" fn(EntityRef, Vec3, f64) -> bool,
    pub block_slipperiness: unsafe extern "C" fn(WorldRef, Pos) -> f32,
    pub travel_state: unsafe extern "C" fn(EntityRef, *mut MobTravelState) -> bool,
}

#[repr(C)]
pub struct MobLifecycleV1Classification {
    pub base: MobLifecycleV1Physics,
    pub no_ai: unsafe extern "C" fn(EntityRef, *mut bool) -> bool,
    pub monster_class: unsafe extern "C" fn(EntityRef, *mut bool) -> bool,
}

#[repr(C)]
pub struct MobLifecycleV1MonsterCategory {
    pub base: MobLifecycleV1Classification,
    /// Test the entity type's native spawn category, even after it has died.
    pub monster_category: unsafe extern "C" fn(EntityRef) -> bool,
}

/// Active native navigation waypoint and requested movement speed for this tick.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MobMoveTarget {
    pub position: [f64; 3],
    pub speed: f64,
}

/// The waypoint is null when navigation supplies no movement target this tick.
pub type MobMoveControlFn = unsafe extern "C" fn(WorldRef, EntityRef, *const MobMoveTarget) -> bool;

/// Append-only lifecycle extension for custom movement steering and experience rewards.
#[repr(C)]
pub struct MobLifecycleV1Control {
    pub base: MobLifecycleV1MonsterCategory,
    pub configure_move_control: unsafe extern "C" fn(Reg, Str, MobMoveControlFn) -> i32,
    pub set_experience_reward: unsafe extern "C" fn(Reg, Str, u32) -> i32,
}

/// Append-only lifecycle extension for daylight and base experience policies.
#[repr(C)]
pub struct MobLifecycleV1Policies {
    pub base: MobLifecycleV1Control,
    pub set_daylight_burning: unsafe extern "C" fn(Reg, Str, bool) -> i32,
    pub set_base_experience_reward: unsafe extern "C" fn(Reg, Str, u32) -> i32,
}

/// Append-only lifecycle extension for per-kind fluid standing, current push and fire immunity.
#[repr(C)]
pub struct MobLifecycleV1Environment {
    pub base: MobLifecycleV1Policies,
    pub add_standing_fluid: unsafe extern "C" fn(Reg, Str, Str) -> i32,
    pub set_pushed_by_fluids: unsafe extern "C" fn(Reg, Str, bool) -> i32,
    pub set_fire_immune: unsafe extern "C" fn(Reg, Str) -> i32,
}

/// Append-only lifecycle extension for multipart mobs' push exclusions.
#[repr(C)]
pub struct MobLifecycleV1Push {
    pub base: MobLifecycleV1Environment,
    pub exclude_push_pair: unsafe extern "C" fn(Reg, Str, Str) -> i32,
}

/// Append-only opt-in for a logical Witch carrier's native self-drinking.
#[repr(C)]
pub struct MobLifecycleV1WitchCarrier {
    pub base: MobLifecycleV1Push,
    pub suppress_witch_self_drink: unsafe extern "C" fn(Reg, Str) -> i32,
}

/// Apply a registered kind's released integer reduction to physical fall damage.
#[repr(C)]
pub struct MobLifecycleV1FallDamageReduction {
    pub base: MobLifecycleV1WitchCarrier,
    /// Register a positive reduction of 1..=64 on this mod's own staged kind.
    pub set_fall_damage_reduction: unsafe extern "C" fn(Reg, Str, u8) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(MobLifecycleV1FallDamageReduction, base) == 0);
    assert!(
        std::mem::offset_of!(MobLifecycleV1FallDamageReduction, set_fall_damage_reduction)
            == size_of::<MobLifecycleV1WitchCarrier>()
    );
    assert!(
        size_of::<MobLifecycleV1FallDamageReduction>()
            == size_of::<MobLifecycleV1WitchCarrier>() + size_of::<usize>()
    );
};

const _: () = {
    assert!(std::mem::offset_of!(MobLifecycleV1WitchCarrier, base) == 0);
    assert!(
        std::mem::offset_of!(MobLifecycleV1WitchCarrier, suppress_witch_self_drink)
            == size_of::<MobLifecycleV1Push>()
    );
    assert!(
        size_of::<MobLifecycleV1WitchCarrier>()
            == size_of::<MobLifecycleV1Push>() + size_of::<usize>()
    );
};

const _: () = assert!(
    std::mem::offset_of!(MobLifecycleV1Push, exclude_push_pair)
        == size_of::<MobLifecycleV1Environment>()
);

const _: () = assert!(
    std::mem::offset_of!(MobLifecycleV1MonsterCategory, monster_category)
        == size_of::<MobLifecycleV1Classification>()
);
const _: () = assert!(
    std::mem::offset_of!(MobLifecycleV1Control, configure_move_control)
        == size_of::<MobLifecycleV1MonsterCategory>()
);

/// Live movement-controller state at the native travel stage.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MobTravelState {
    pub speed: f32,
    pub jumping: bool,
}

/// Vanilla `Input` bits, as the client sends them.
pub const PLAYER_INPUT_FORWARD: i32 = 1;
pub const PLAYER_INPUT_BACKWARD: i32 = 2;
pub const PLAYER_INPUT_LEFT: i32 = 4;
pub const PLAYER_INPUT_RIGHT: i32 = 8;
pub const PLAYER_INPUT_JUMP: i32 = 16;
pub const PLAYER_INPUT_SNEAK: i32 = 32;
pub const PLAYER_INPUT_SPRINT: i32 = 64;

pub const MOB_AI: &str = "moddedmc:mob_ai";

/// What a goal callback is asked: vanilla `Goal.canUse`, `canContinueToUse`, `start`, `stop`
/// and `tick`. Only the answer to `CAN_START` and `CONTINUE` is read.
pub mod goal_phase {
    pub const CAN_START: u32 = 0;
    pub const CONTINUE: u32 = 1;
    pub const START: u32 = 2;
    pub const STOP: u32 = 3;
    pub const TICK: u32 = 4;
    /// Optional pure dormancy query for `goal_control::CHECK_DORMANT` goals when not running.
    /// Returning `true` guarantees `CAN_START` will return `false` without touching world state.
    pub const IS_DORMANT: u32 = 5;
}

/// What a running goal takes over and how often it ticks.
pub mod goal_control {
    pub const MOVE: u32 = 1;
    pub const LOOK: u32 = 2;
    pub const JUMP: u32 = 4;
    /// The goal picks targets and runs in the target selector.
    pub const TARGET: u32 = 8;
    /// Tick only on full selector updates, like a vanilla goal whose
    /// requiresUpdateEveryTick returns false. This bit takes no controls.
    pub const REDUCED_TICK: u32 = 16;
    /// Opt in to `goal_phase::IS_DORMANT` queries during entity-island reach auditing when the
    /// goal is not running. Only valid for shared (stateless) callbacks.
    pub const CHECK_DORMANT: u32 = 32;
}

/// A goal phase for one mob; `key` is the mod's from its `GoalDefinition`. Runs every tick the
/// goal is asked, like a vanilla goal that `requiresUpdateEveryTick`.
pub type GoalCallback =
    unsafe extern "C" fn(phase: u32, key: u64, world: WorldRef, mob: EntityRef) -> bool;

/// A goal every mob of a mod mob type gets, whether spawned or loaded.
#[repr(C)]
pub struct GoalDefinition {
    /// A mod mob type, registered earlier by any mod.
    pub kind: Str,
    pub key: u64,
    /// Lower runs first, as in vanilla.
    pub priority: u32,
    /// `goal_control` bits.
    pub controls: u32,
    pub callback: GoalCallback,
}

/// AI for mod mobs: their goals, walking, looking and targets.
#[repr(C)]
pub struct MobAiV1 {
    pub size: usize,
    /// Stage a goal during registration.
    pub add_goal: unsafe extern "C" fn(reg: Reg, def: *const GoalDefinition) -> i32,
    /// During registration: mobs of `kind` drop their carrier's own goals and targets.
    pub replace_goals: unsafe extern "C" fn(reg: Reg, kind: Str) -> i32,
    /// Path to `target` at `speed` times the movement speed. False when the mob can't navigate.
    pub walk_to: unsafe extern "C" fn(mob: EntityRef, target: Vec3, speed: f64) -> bool,
    /// Drop the current path.
    pub stop: unsafe extern "C" fn(mob: EntityRef),
    /// True while the mob follows a path.
    pub navigating: unsafe extern "C" fn(mob: EntityRef) -> bool,
    /// Turn the head toward `position` this tick.
    pub look_at: unsafe extern "C" fn(mob: EntityRef, position: Vec3) -> bool,
    /// Set the attack target to the loaded entity `target`, or clear it with -1.
    pub set_target: unsafe extern "C" fn(world: WorldRef, mob: EntityRef, target: i32) -> bool,
    /// The attack target's entity id, or -1.
    pub target: unsafe extern "C" fn(mob: EntityRef) -> i32,
    // Appended after the first release: require `MobAiExtension::Combat`.
    /// During registration: `callback` hears every hit a mob of `kind` is about to take, as
    /// vanilla `hurt` starts. One callback per type.
    pub on_hurt: unsafe extern "C" fn(reg: Reg, kind: Str, callback: HurtCallback) -> i32,
    /// Vanilla `getLastHurtByMob`: the entity id of whoever last hurt the mob, or -1. Writes
    /// `getLastHurtByMobTimestamp` (the mob's tick count then) to `timestamp` when not null.
    pub last_hurt_by: unsafe extern "C" fn(mob: EntityRef, timestamp: *mut i32) -> i32,
    /// `target.hurt(damageSources().mobAttack(mob), amount)` on the loaded entity `target`. True
    /// when it took the hit.
    pub attack:
        unsafe extern "C" fn(world: WorldRef, mob: EntityRef, target: i32, amount: f32) -> bool,
    /// During a mob hurt or worn hurt callback: write the causing and direct entity ids
    /// (-1 for either absent id). False outside these callbacks.
    pub damage_source: unsafe extern "C" fn(causing: *mut i32, direct: *mut i32) -> bool,
    /// Hear damage after armor and magic mitigation, before absorption and health loss.
    pub on_hurt_final:
        unsafe extern "C" fn(reg: Reg, kind: Str, callback: HurtFinalCallback) -> i32,
    /// Observe healing before health changes; false consumes/cancels ordinary healing.
    pub on_heal: unsafe extern "C" fn(Reg, Str, HealCallback) -> i32,
    /// Hear accepted damage immediately before armor wear and mitigation.
    pub on_armor_wear: unsafe extern "C" fn(Reg, Str, ArmorWearCallback) -> i32,
    /// Add an item-specific temptation goal to a vanilla mob type during registration.
    pub add_vanilla_tempt: unsafe extern "C" fn(Reg, Str, Str, u8, f64, bool) -> i32,
    /// Stage a native navigation goal for a registered mod mob type.
    pub add_navigation_goal: unsafe extern "C" fn(Reg, Str, u32, u8, f64) -> i32,
    /// Stage a native random swimming goal with its vanilla tick interval.
    pub add_random_swimming: unsafe extern "C" fn(Reg, Str, u8, f64, i32) -> i32,
    /// Stage a goal on a native vanilla mob. It can supersede native goals of the same priority.
    pub add_vanilla_goal: unsafe extern "C" fn(Reg, *const GoalDefinition) -> i32,
    /// Strafe with the native movement controller.
    pub strafe: unsafe extern "C" fn(EntityRef, f32, f32) -> bool,
    /// Set the native mob's aggressive flag.
    pub set_aggressive: unsafe extern "C" fn(EntityRef, bool) -> bool,
    /// Ask the native mob's sensing cache whether the loaded target is visible.
    pub can_see: unsafe extern "C" fn(EntityRef, EntityRef) -> bool,
    /// Add a callback goal to the individual mob during its vanilla spawn hook.
    pub add_spawn_goal: unsafe extern "C" fn(EntityRef, *const GoalDefinition) -> bool,
    /// Tame and saddle a living adult horse for the given owner UUID (nil for unowned).
    pub prepare_horse: unsafe extern "C" fn(EntityRef, *const [u8; 16]) -> bool,
    /// Native walk-target preference and traversability at a loaded block.
    pub navigation_score: unsafe extern "C" fn(EntityRef, Pos, *mut NavigationScore) -> bool,
    /// Read-only path search: 1 reached, 0 unreachable, -1 unavailable.
    pub navigation_reaches: unsafe extern "C" fn(EntityRef, Vec3, f32) -> i32,
    /// Add a native avoidance goal to a vanilla mob, targeting a logical species.
    pub add_vanilla_avoid: unsafe extern "C" fn(Reg, *const VanillaAvoidDefinition) -> i32,
    /// Request an immediate start of a registered managed TARGET goal by key.
    pub start_target_goal: unsafe extern "C" fn(EntityRef, u64) -> bool,
    /// Select a native navigator for a registered mob type.
    pub configure_navigator: unsafe extern "C" fn(Reg, Str, u8) -> i32,
    /// Preview a bounded path and return its actual endpoint.
    pub navigation_route:
        unsafe extern "C" fn(EntityRef, NavigationQuery, *mut NavigationRoute) -> bool,
    /// Follow a fresh bounded path to the approved endpoint.
    pub follow_navigation_route:
        unsafe extern "C" fn(EntityRef, NavigationQuery, Vec3, f64) -> bool,
    /// Sample native ground navigation candidates, optionally using vanilla Animal scoring.
    pub random_ground_position: unsafe extern "C" fn(EntityRef, i32, i32, bool, *mut Vec3) -> bool,
    /// Attack using the current native main-hand weapon's enchantments.
    pub attack_equipped: unsafe extern "C" fn(WorldRef, EntityRef, i32, f32) -> bool,
    /// Forget the mob's last attacker without changing its current target.
    pub clear_retaliation: unsafe extern "C" fn(EntityRef) -> bool,
    /// Write a live native attacker memory by entity id, or clear it with -1.
    pub remember_attacker: unsafe extern "C" fn(EntityRef, i32) -> bool,
    /// Synchronize the native sprint flag and sprint movement modifier.
    pub set_sprinting: unsafe extern "C" fn(EntityRef, bool) -> bool,
    /// Sample the native land destination scorer, optionally away from a position.
    pub sample_land_pos: unsafe extern "C" fn(EntityRef, i32, i32, Vec3, bool, *mut Vec3) -> bool,
    /// Check a native walkable landing node and the translated live bounding box.
    pub land_teleport_clear: unsafe extern "C" fn(EntityRef, Pos) -> bool,
    /// Ask the carrier to score a walk target, or return NaN for a non-mob.
    pub walk_target_value: unsafe extern "C" fn(EntityRef, Pos) -> f32,
    /// Give the carrier movement controller a destination without requesting a new path.
    pub move_control_target: unsafe extern "C" fn(EntityRef, Vec3, f64) -> bool,
    /// Stage a native nearest-target goal on a vanilla mob type.
    pub add_vanilla_target: unsafe extern "C" fn(Reg, *const VanillaTargetDefinition) -> i32,
    /// Native mob idle ticks used by random-stroll goals, or -1 for a non-mob.
    pub idle_ticks: unsafe extern "C" fn(EntityRef) -> i32,
    /// Replace a registered mob's own navigator; the previous route is discarded.
    pub set_navigator: unsafe extern "C" fn(EntityRef, u8) -> bool,
    /// Current native path waypoint and speed modifier, for custom movement controllers.
    pub navigation_waypoint: unsafe extern "C" fn(EntityRef, *mut Vec3, *mut f64) -> bool,
    /// Select native aquatic movement control, or restore ground control at multiplier zero.
    pub set_aquatic_control: unsafe extern "C" fn(EntityRef, f32, f32, bool) -> bool,
    /// Request a jump using the native mob jump controller.
    pub request_jump: unsafe extern "C" fn(EntityRef) -> bool,
    /// Initialize a fresh equine as a leashed, optionally cargo-bearing pack animal.
    pub prepare_pack_animal: unsafe extern "C" fn(EntityRef, i32, *const Str, usize) -> bool,
    /// Select vanilla flight (mode 0) or direct acceleration flight (mode 1).
    pub set_flight_control: unsafe extern "C" fn(EntityRef, u8, f64, i32, bool) -> bool,
    /// Whether the native move controller currently has a wanted position.
    pub move_control_has_wanted: unsafe extern "C" fn(EntityRef) -> i32,
    /// Add a transient native climbable state on a registered mob.
    pub set_climbing: unsafe extern "C" fn(EntityRef, bool) -> bool,
    /// Native DefaultRandomPos.getPosAway using the real mob and supplied threat center.
    pub random_ground_away: unsafe extern "C" fn(EntityRef, i32, i32, Vec3, *mut Vec3) -> bool,
    /// Already-loaded closed wooden door selected by this actor's existing ground route.
    pub active_wooden_door: unsafe extern "C" fn(EntityRef, *mut Pos) -> bool,
    /// Native directional sampler for a loaded destination, using the given
    /// horizontal half-angle in radians and this mob's own path preferences.
    pub random_ground_toward:
        unsafe extern "C" fn(EntityRef, i32, i32, Vec3, f64, *mut Vec3) -> bool,
    /// Native visual occlusion between the exact borrowed eyes, including players.
    pub eye_visibility: unsafe extern "C" fn(EntityRef, EntityRef) -> bool,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug)]
pub enum MobNavigator {
    Ground,
    Flying,
    Swimming,
    Amphibious,
    BreachingSwimmer,
    LiquidBreachingSwimmer,
    LiquidGround,
    /// Water and registered liquids with swimming enabled. Allows surfacing.
    RegisteredFluidSwimmer,
    /// Swimming waypoints and amphibious paths. A destination needs non-air below it.
    AmphibiousSwimmer,
    /// Ground pathfinding that may plan through closed wooden doors; opening remains a separate action.
    GroundWoodenDoors,
}

/// Constraints for a native path preview or follow request.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NavigationQuery {
    pub target: Vec3,
    /// Maximum path length in nodes, counting the starting node.
    pub max_nodes: u16,
    /// Exclude water nodes when using a ground navigator.
    pub avoid_water: bool,
}

/// The node count and endpoint of a bounded native path.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NavigationRoute {
    /// Actual position at the last node, including the mob's width offset.
    pub endpoint: Vec3,
    pub nodes: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NavigationScore {
    pub preference: f32,
    pub malus: f32,
}

#[repr(C)]
pub struct VanillaAvoidDefinition {
    pub kind: Str,
    pub avoid_kind: Str,
    pub priority: u8,
    pub target_selector: bool,
    pub distance: f64,
    pub slow_speed: f64,
    pub fast_speed: f64,
}

/// A native nearest-target goal for a vanilla mob carrier.
#[repr(C)]
pub struct VanillaTargetDefinition {
    pub kind: Str,
    pub target_kind: Str,
    pub check_interval: u16,
    pub priority: u8,
    pub check_visibility: bool,
    pub check_can_navigate: bool,
    pub untamed_only: bool,
}

pub type ArmorWearCallback = unsafe extern "C" fn(WorldRef, EntityRef, Str, f32);
pub type HealCallback = unsafe extern "C" fn(WorldRef, EntityRef, f32) -> bool;

/// Returns the adjusted damage. Lethal accounts for current health and absorption.
pub type HurtFinalCallback = unsafe extern "C" fn(
    world: WorldRef,
    mob: EntityRef,
    damage_type: Str,
    amount: f32,
    lethal: bool,
    absorption: f32,
) -> f32;

/// A hit a mod mob is about to take: the vanilla damage type id (`minecraft:fall`) and the
/// amount before armour. False cancels it, like vanilla `hurt` returning false.
pub type HurtCallback =
    unsafe extern "C" fn(world: WorldRef, mob: EntityRef, damage_type: Str, amount: f32) -> bool;

/// Size of the mob AI table before `on_hurt` was appended.
pub const MOB_AI_V1_BASE_SIZE: usize = std::mem::offset_of!(MobAiV1, on_hurt);

/// A mod-registered, save-global byte payload. Keys belong to the registering mod
/// and are saved by Pumpkin with the world, not with a chunk or entity.
pub const SAVED_DATA: &str = "moddedmc:saved_data";
/// Maximum payload size for a save-global key (8 MiB).
pub const MAX_SAVED_DATA_BYTES: usize = 8 << 20;

#[repr(C)]
pub struct SavedDataV1 {
    pub size: usize,
    /// Reserve a mod-local key in a staged registration; returns a process-local handle.
    /// The handle becomes usable only if the full registration succeeds. Returns a code.
    pub register_key: unsafe extern "C" fn(reg: Reg, name: Str, out: *mut u64) -> i32,
    /// Read bytes from the current world's save. False if the key is absent or the
    /// handle/world is invalid. Sink key 0 contains the complete borrowed value.
    pub read: unsafe extern "C" fn(world: WorldRef, key: u64, out: Sink) -> bool,
    /// Atomically replace a key in the world's in-memory save data (including empty
    /// bytes); persisted by the standard world-save lifecycle. False on invalid input.
    pub write: unsafe extern "C" fn(world: WorldRef, key: u64, value: Str) -> bool,
}

/// Append-only extension of saved_data v1. The base prefix is unchanged.
#[repr(C)]
pub struct SavedDataV1Commit {
    pub base: SavedDataV1,
    /// Replace a value and synchronously persist the save snapshot. False leaves the
    /// previous in-memory value intact. Does not commit chunk or player data.
    pub commit: unsafe extern "C" fn(world: WorldRef, key: u64, value: Str) -> bool,
}
/// Append-only extension for durable exchanges between two registered archive records.
#[repr(C)]
pub struct SavedDataV1Transfer {
    pub base: SavedDataV1Commit,
    /// Compare both present preimages and atomically persist both replacements.
    pub compare_transfer: unsafe extern "C" fn(WorldRef, u64, Str, Str, u64, Str, Str) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(SavedDataV1Transfer, base) == 0);
    assert!(
        std::mem::offset_of!(SavedDataV1Transfer, compare_transfer)
            == size_of::<SavedDataV1Commit>()
    );
};

/// Compare a saved record before replacing it, optionally as part of a menu click.
pub const CHECKED_SAVED_DATA: &str = "moddedmc:checked_saved_data";

/// Compare the entire saved image under the host's write or menu checkpoint lock.
#[repr(C)]
pub struct CheckedSavedDataV1 {
    pub size: usize,
    pub write: unsafe extern "C" fn(WorldRef, *const OutputArchiveEdit) -> bool,
    pub commit_menu: unsafe extern "C" fn(*mut c_void, *const OutputArchiveEdit) -> bool,
}

/// Optional tail: sync an unchanged owned image, never replace it.
#[repr(C)]
pub struct CheckedSavedDataV1Flush {
    pub base: CheckedSavedDataV1,
    pub flush_funded: unsafe extern "C" fn(WorldRef, u64, Str) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(CheckedSavedDataV1Flush, base) == 0);
    assert!(
        std::mem::offset_of!(CheckedSavedDataV1Flush, flush_funded)
            == size_of::<CheckedSavedDataV1>()
    );
};

#[test]
fn checked_saved_data_v1_layout() {
    assert_eq!(std::mem::offset_of!(CheckedSavedDataV1, size), 0);
    assert_eq!(std::mem::offset_of!(CheckedSavedDataV1, write), 8);
    assert_eq!(std::mem::offset_of!(CheckedSavedDataV1, commit_menu), 16);
    assert_eq!(size_of::<CheckedSavedDataV1>(), 24);
}

/// A claim on the pending inventory drops from one player death.
pub const PLAYER_DEATH: &str = "moddedmc:player_death";

#[repr(C)]
pub struct PlayerDeathStack {
    pub slot: u32,
    pub stack: Str,
}

#[repr(C)]
pub struct PlayerDeathContext {
    pub world: WorldRef,
    pub player: PlayerRef,
    pub player_uuid: [u8; 16],
    pub position: [f64; 3],
    pub drops: *const PlayerDeathStack,
    pub count: usize,
    /// Opaque handle for the current callback only.
    pub transaction: *mut c_void,
    /// Commit one value under a registered key owned by this mod and claim the pending drops.
    pub claim: unsafe extern "C" fn(transaction: *mut c_void, key: u64, value: Str) -> bool,
}

pub type PlayerDeathCallback = unsafe extern "C" fn(context: *const PlayerDeathContext);

#[repr(C)]
pub struct PlayerDeathV1 {
    pub size: usize,
    /// One callback per mod. A committed claim stops dispatch.
    pub on_drops: unsafe extern "C" fn(reg: Reg, callback: PlayerDeathCallback) -> i32,
}

/// Extended callback context. The base retains its published v1 layout.
#[repr(C)]
pub struct PlayerDeathContextWithCause {
    pub base: PlayerDeathContext,
    /// Null if the immediate causing entity is not a player.
    pub causing_player_uuid: *const [u8; 16],
    /// Namespaced key of the fatal damage type, borrowed for this call.
    pub damage_type: Str,
}

pub type PlayerDeathCauseCallback =
    unsafe extern "C" fn(context: *const PlayerDeathContextWithCause);

/// Size-checked extension of player death callbacks with fatal attribution.
#[repr(C)]
pub struct PlayerDeathV1Context {
    pub base: PlayerDeathV1,
    /// Like on_drops, but also observes eligible empty batches. Empty claims fail.
    pub on_drops_with_context: unsafe extern "C" fn(Reg, PlayerDeathCauseCallback) -> i32,
}

/// Combine saved inventories and vanilla death drops in one claim.
pub const DEATH_INVENTORIES: &str = "moddedmc:death_inventories";
pub const FIRST_ADDITIONAL_DEATH_SLOT: u32 = 41;
pub const MAX_ADDITIONAL_DEATH_DROPS: usize = 256;

pub type DeathInventoryEmit = unsafe extern "C" fn(*mut c_void, Str, *const Str, usize);
pub type DeathInventoryPlan =
    unsafe extern "C" fn(*const [u8; 16], Str, *mut c_void, DeathInventoryEmit);
pub type DeathInventoryFallback = unsafe extern "C" fn(WorldRef, *const [u8; 16], Vec3);

/// Register a saved inventory provider or a recipient for the combined batch.
#[repr(C)]
pub struct DeathInventoriesV1 {
    pub size: usize,
    pub provide: unsafe extern "C" fn(Reg, u64, DeathInventoryPlan, DeathInventoryFallback) -> i32,
    pub on_drops: unsafe extern "C" fn(Reg, PlayerDeathCauseCallback) -> i32,
}

#[test]
fn death_inventories_v1_layout() {
    assert_eq!(std::mem::offset_of!(DeathInventoriesV1, size), 0);
    assert_eq!(std::mem::offset_of!(DeathInventoriesV1, provide), 8);
    assert_eq!(std::mem::offset_of!(DeathInventoriesV1, on_drops), 16);
    assert_eq!(std::mem::size_of::<DeathInventoriesV1>(), 24);
}

pub const PLAYER_DEATH_WITH_KEPT_INVENTORY: &str = "moddedmc:player_death_with_kept_inventory";

/// Read-only death context for an accepted death with inventory retention enabled.
#[repr(C)]
pub struct PlayerDeathWithKeptInventoryContext {
    pub world: WorldRef,
    pub player: PlayerRef,
    pub player_uuid: [u8; 16],
    pub position: [f64; 3],
    /// Null when the death was not caused by a player.
    pub causing_player_uuid: *const [u8; 16],
    pub damage_type: Str,
}

pub type PlayerDeathWithKeptInventoryCallback =
    unsafe extern "C" fn(*const PlayerDeathWithKeptInventoryContext);

/// Registration table for observing deaths whose inventory is retained.
#[repr(C)]
pub struct PlayerDeathWithKeptInventoryV1 {
    pub size: usize,
    /// Register one observation callback per mod for accepted keep-inventory deaths.
    pub observe: unsafe extern "C" fn(Reg, PlayerDeathWithKeptInventoryCallback) -> i32,
}

pub const PLAYER_DAMAGE: &str = "moddedmc:player_damage";

pub const PLAYER_BLOCK_PLACEMENTS: &str = "moddedmc:player_block_placements";

pub type PlayerBlockPlacedObserver = unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32, bool);

/// Observe committed player block placements after the held stack is settled.
#[repr(C)]
pub struct PlayerBlockPlacementsV1 {
    pub size: usize,
    pub observe: unsafe extern "C" fn(Reg, PlayerBlockPlacedObserver) -> i32,
}

#[test]
fn player_block_placements_v1_layout() {
    assert_eq!(std::mem::offset_of!(PlayerBlockPlacementsV1, size), 0);
    assert_eq!(std::mem::offset_of!(PlayerBlockPlacementsV1, observe), 8);
    assert_eq!(size_of::<PlayerBlockPlacementsV1>(), 16);
}

pub const PLAYER_BLOCK_MINING: &str = "moddedmc:player_block_mining";

pub type PlayerBlockMinedObserver = unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32, Str);

/// Observe committed player block removal with the pre-break held item.
#[repr(C)]
pub struct PlayerBlockMiningV1 {
    pub size: usize,
    pub observe: unsafe extern "C" fn(Reg, PlayerBlockMinedObserver) -> i32,
}

pub const ACTOR_TOOL_MINING: &str = "moddedmc:actor_tool_mining";

/// Native loaded block and the selected remote tool's speed under the owner's effects.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct ActorToolMiningView {
    pub state: u32,
    pub hardness: f32,
    pub speed: f32,
    pub sound_volume: f32,
    pub sound_pitch: f32,
}

/// Inspect and settle the exact stack of an active player's world-bound ability.
#[repr(C)]
pub struct ActorToolMiningV1 {
    pub size: usize,
    /// Inspect an animation step without consuming the tool or initializing a chunk.
    pub inspect: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        EntityRef,
        Pos,
        Str,
        *mut ActorToolMiningView,
    ) -> bool,
    /// Complete a mod-admitted dig against the same block state, with native player
    /// permission and loot. Returns the actual worn tool, or empty if it broke.
    pub mine: unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32, Str, Sink) -> bool,
}

#[test]
fn player_block_mining_v1_layout() {
    assert_eq!(std::mem::offset_of!(PlayerBlockMiningV1, size), 0);
    assert_eq!(std::mem::offset_of!(PlayerBlockMiningV1, observe), 8);
    assert_eq!(size_of::<PlayerBlockMiningV1>(), 16);
}

/// Borrowed player, world and incoming damage registry key. True vetoes the hit.
pub type PlayerPreDamageFn = unsafe extern "C" fn(WorldRef, PlayerRef, Str) -> bool;

/// Borrowed source of the incoming hit. Either entity can be absent.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PlayerDamageSource {
    pub damage_type: Str,
    pub direct: EntityRef,
    pub causing: EntityRef,
    /// Incoming damage before native player scaling and mitigation.
    pub amount: f32,
}

pub type PlayerPreDamageWithSourceFn =
    unsafe extern "C" fn(WorldRef, PlayerRef, PlayerDamageSource) -> bool;

#[repr(C)]
pub struct PlayerDamageV1 {
    pub size: usize,
    pub on_pre_damage: unsafe extern "C" fn(Reg, PlayerPreDamageFn) -> i32,
    /// Writes the previous damage registry key, or returns false when absent or expired.
    pub last_damage_type: unsafe extern "C" fn(PlayerRef, Sink) -> bool,
    /// Source-aware alternative to on_pre_damage. Only one veto per mod may register.
    pub on_pre_damage_with_source: unsafe extern "C" fn(Reg, PlayerPreDamageWithSourceFn) -> i32,
}

pub const WORN_FLUID_MOTION: &str = "moddedmc:worn_fluid_motion";

pub const WORN_FLUID_WATER_BEFORE_TRAVEL: u32 = 0;
pub const WORN_FLUID_LAVA_AFTER_MOVE: u32 = 1;
pub const WORN_FLUID_GROUND: u32 = 1 << 0;
pub const WORN_FLUID_VERTICAL_COLLISION: u32 = 1 << 1;
pub const WORN_FLUID_JUMP: u32 = 1 << 2;
pub const WORN_FLUID_CROUCH: u32 = 1 << 3;
pub const WORN_FLUID_SPRINT: u32 = 1 << 4;
pub const WORN_FLUID_SWIMMING: u32 = 1 << 5;
pub const WORN_FLUID_FLYING: u32 = 1 << 6;
pub const WORN_FLUID_EYES_IN_LAVA: u32 = 1 << 7;
pub const WORN_FLUID_PREVIOUS_LAVA_FLOOR: u32 = 1 << 8;

/// Real feet equipment travel snapshot; only velocity and the pre-water ground bit are writable.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WornFluidFrame {
    pub phase: u32,
    pub flags: u32,
    pub velocity: [f64; 3],
    pub strafe: f64,
    pub forward: f64,
}

pub type WornFluidMotionFn = unsafe extern "C" fn(Str, *mut WornFluidFrame) -> bool;

/// Optional phase-specific movement correction for currently worn footwear.
#[repr(C)]
pub struct WornFluidMotionV1 {
    pub size: usize,
    /// Borrow the worn footwear identifier and native frame; false leaves it untouched.
    pub adjust: unsafe extern "C" fn(Reg, WornFluidMotionFn) -> i32,
}

pub const ARMOR_SET_FIRE_IMMUNITY: &str = "moddedmc:armor_set_fire_immunity";

/// Canonical, read-only stack NBT for the four actually worn armor slots.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WornArmorSet {
    pub head: Str,
    pub chest: Str,
    pub legs: Str,
    pub feet: Str,
}

pub type ArmorSetFireImmunityFn = unsafe extern "C" fn(WornArmorSet) -> bool;

/// A complete armor set can opt in to native fire immunity while its parts qualify.
#[repr(C)]
pub struct ArmorSetFireImmunityV1 {
    pub size: usize,
    /// Scope this read-only offer to the given worn head item's registry ID.
    pub qualify: unsafe extern "C" fn(Reg, Str, ArmorSetFireImmunityFn) -> i32,
}

pub const LIVING_KNOCKBACK: &str = "moddedmc:living_knockback";

/// Borrowed world, living victim, optional credited attacker, original and current strength.
/// Return the adjusted strength before native knockback resistance is applied.
pub type LivingKnockbackFn = unsafe extern "C" fn(WorldRef, EntityRef, EntityRef, f64, f64) -> f64;

/// Native damage-linked living knockback: victim, exact direct source, causing entity,
/// original and current pre-resistance strength. Missing entities are null.
pub type LivingKnockbackWithSourceFn =
    unsafe extern "C" fn(WorldRef, EntityRef, EntityRef, EntityRef, f64, f64) -> f64;

/// Independent living knockback strength policy interface.
#[repr(C)]
pub struct LivingKnockbackV1 {
    pub size: usize,
    pub on_strength: unsafe extern "C" fn(Reg, LivingKnockbackFn) -> i32,
    /// Optional source-aware policy for the native damage-linked living knockback.
    /// Runs after the legacy policy; explicit extra attacks do not invoke it.
    pub on_strength_with_source: unsafe extern "C" fn(Reg, LivingKnockbackWithSourceFn) -> i32,
}

pub const MANAGED_RECIPE_BOOK: &str = "moddedmc:managed_recipe_book";

/// Read-only catalog provider for a borrowed managed opening context.
/// Writes a single JSON catalog to sink key zero.
pub type ManagedRecipeCatalogFn = unsafe extern "C" fn(Str, Sink) -> bool;

/// Managed slot indices for recipe ingredients, result and optional serving container.
#[repr(C)]
pub struct ManagedRecipeBookLayout {
    pub inputs: *const u8,
    pub input_count: usize,
    pub result: u8,
    /// -1 for no serving container; otherwise a managed slot index.
    pub container: i16,
}

/// Attaches a read-only recipe catalog to a specific managed menu opening.
#[repr(C)]
pub struct ManagedRecipeBookV1 {
    pub size: usize,
    pub attach: unsafe extern "C" fn(
        PlayerRef,
        u64,
        u64,
        *const ManagedRecipeBookLayout,
        ManagedRecipeCatalogFn,
    ) -> bool,
}

pub const NATIVE_ENTITIES: &str = "moddedmc:native_entities";
pub const NATIVE_ACTOR_IDENTITY: &str = "moddedmc:native_actor_identity";

/// Bind a registered entity ID to a persistent native actor.
#[repr(C)]
pub struct NativeActorIdentityV1 {
    pub size: usize,
    pub bind: unsafe extern "C" fn(EntityRef, Str, bool) -> bool,
}

pub mod native_entity_phase {
    pub const LOADED: u8 = 0;
    pub const TICK: u8 = 1;
    pub const USED: u8 = 2;
    pub const UNLOADED: u8 = 3;
    pub const REMOVED: u8 = 4;
}

#[repr(C)]
pub struct NativeEntitySpawn {
    pub world: WorldRef,
    pub kind: u64,
    pub uuid: [u8; 16],
    pub position: Vec3,
    pub width: f32,
    pub height: f32,
    /// Enable collision for moves made by the mod. The host applies no gravity.
    pub physics: bool,
    pub data: Str,
}

pub const STAGED_ACTOR_SPAWN: &str = "moddedmc:staged_actor_spawn";

#[repr(C)]
pub struct StagedActorSpawnV1 {
    pub size: usize,
    /// Journal one exact staged item-use stack replacement and one actor publication.
    pub compare_spawn:
        unsafe extern "C" fn(*const NativeEntitySpawn, EntityRef, StackRef, Str, Str) -> bool,
}

/// Staged actor spawn with an atomic one-item hand debit.
#[repr(C)]
pub struct StagedActorSpawnV1Debit {
    pub base: StagedActorSpawnV1,
    /// Journal spending one item from the exact borrowed stack and publishing an actor.
    /// Creative players keep the stack.
    pub debit_spawn:
        unsafe extern "C" fn(*const NativeEntitySpawn, EntityRef, StackRef, Str) -> bool,
}

/// Journal two actor publications with one exact staged item-use stack replacement.
#[repr(C)]
pub struct StagedActorSpawnV2 {
    pub size: usize,
    /// Journal one staged stack replacement and a pair of actor publications.
    pub compare_spawn_pair:
        unsafe extern "C" fn(*const [NativeEntitySpawn; 2], EntityRef, StackRef, Str, Str) -> bool,
}

#[repr(C)]
pub struct NativeEntityContext {
    pub world: WorldRef,
    pub entity: EntityRef,
    pub player: PlayerRef,
    pub uuid: [u8; 16],
    pub phase: u8,
}

pub type NativeEntityCallback = unsafe extern "C" fn(*const NativeEntityContext) -> bool;

pub const ACTOR_VISUAL_PLAYER: u8 = 0;
pub const ACTOR_VISUAL_SKELETON: u8 = 1;

#[repr(C)]
pub struct NativeEntityVisual {
    pub model: u8,
    pub yaw: f32,
    pub offset: Vec3,
    /// Profile NBT saved by player_profile, or empty for the default skin.
    pub profile: Str,
    /// Main hand, offhand, feet, legs, chest and head.
    pub equipment: [Str; 6],
}

#[repr(C)]
pub struct NativeEntitiesV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, NativeEntityCallback, out: *mut u64) -> i32,
    pub spawn: unsafe extern "C" fn(*const NativeEntitySpawn) -> bool,
    pub data: unsafe extern "C" fn(EntityRef, Sink) -> bool,
    pub set_data: unsafe extern "C" fn(EntityRef, Str) -> bool,
}

#[repr(C)]
pub struct NativeEntitiesV1Visual {
    pub base: NativeEntitiesV1,
    pub player_profile: unsafe extern "C" fn(PlayerRef, Sink) -> bool,
    pub show_sleeping: unsafe extern "C" fn(EntityRef, *const NativeEntityVisual) -> bool,
}

#[repr(C)]
pub struct NativeEntitiesV1Seats {
    pub visual: NativeEntitiesV1Visual,
    /// Configure local passenger offsets and ordered safe dismount candidates.
    pub configure_seats:
        unsafe extern "C" fn(EntityRef, *const Vec3, usize, *const Vec3, usize) -> bool,
    /// Mount the rider in a specific vacant seat.
    pub mount_seat: unsafe extern "C" fn(EntityRef, EntityRef, usize, bool) -> bool,
    /// Assigned seat index, or -1 if the entity is not a seated passenger.
    pub passenger_seat: unsafe extern "C" fn(EntityRef, i32) -> i32,
    /// Move a mounted passenger to a vacant seat.
    pub switch_seat: unsafe extern "C" fn(EntityRef, i32, usize) -> bool,
    /// Set exact local dismount points by seat index, or clear them with an empty slice.
    pub seat_dismounts: unsafe extern "C" fn(EntityRef, *const Vec3, usize) -> bool,
    /// Exact entity-relative hit in world axes, available only during the use callback.
    pub clicked_hit: unsafe extern "C" fn(EntityRef, *mut Vec3) -> bool,
}

/// Borrowed damage event for an opt-in nonliving actor. Source, cause and
/// position are independently optional. The message id is the native damage
/// type's death-message identifier (not necessarily a registry key).
#[repr(C)]
pub struct NativeEntityDamage {
    pub world: WorldRef,
    pub entity: EntityRef,
    pub source: EntityRef,
    pub cause: EntityRef,
    pub position: *const Vec3,
    pub amount: f32,
    pub message_id: Str,
}

pub type NativeEntityDamageFn = unsafe extern "C" fn(*const NativeEntityDamage) -> bool;

#[repr(C)]
pub struct NativeEntitiesV1Combat {
    pub base: NativeEntitiesV1Seats,
    pub on_damage: unsafe extern "C" fn(Reg, NativeEntityDamageFn) -> i32,
}

/// Source-aware event. The original event remains an unchanged prefix.
#[repr(C)]
pub struct NativeEntityDamageDetails {
    pub base: NativeEntityDamage,
    pub registry_key: Str,
    pub actor_tick: i32,
}

pub type NativeEntityDamageDetailsFn =
    unsafe extern "C" fn(*const NativeEntityDamageDetails) -> bool;

#[repr(C)]
pub struct NativeEntitiesV1DamageDetails {
    pub base: NativeEntitiesV1Combat,
    pub on_damage_details: unsafe extern "C" fn(Reg, NativeEntityDamageDetailsFn) -> i32,
}

#[repr(C)]
pub struct NativeEntitiesV1JournaledData {
    pub base: NativeEntitiesV1DamageDetails,
    /// Exact opaque actor payload and registered archive replacement in one durable decision.
    pub set_data_journaled: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const [u8; 16],
        *const ActorPayloadEdit,
        *const OutputArchiveEdit,
    ) -> bool,
}

#[repr(C)]
pub struct NativeEntitiesV1JournaledSpawn {
    pub base: NativeEntitiesV1JournaledData,
    /// Exactly one source: player slots, registered archive, or mod block entity.
    pub spawn_journaled: unsafe extern "C" fn(
        *const NativeEntitySpawn,
        EntityRef,
        *const PlayerSlotEdit,
        usize,
        *const OutputArchiveEdit,
        *const ContentEntityEdit,
    ) -> bool,
}

/// Pure conversion plan: receives the complete saved stack and emits one
/// nonempty actor payload at sink key zero. False leaves the item unchanged.
pub type NativeActorItemSpawnFn = unsafe extern "C" fn(Str, Sink) -> bool;

#[repr(C)]
pub struct NativeEntitiesV1ItemSpawn {
    pub base: NativeEntitiesV1JournaledSpawn,
    pub on_item_spawn: unsafe extern "C" fn(Reg, f32, f32, bool, NativeActorItemSpawnFn) -> i32,
}

pub mod seat_rider {
    pub const PLAYER: u8 = 1;
    pub const LIVING: u8 = 2;
    pub const EQUINE: u8 = 4;
    pub const OTHER: u8 = 8;
    pub const ALL: u8 = PLAYER | LIVING | EQUINE | OTHER;
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SeatPolicy {
    /// The accepted rider classes. Equines also belong to LIVING.
    pub allowed: u8,
    /// Rider classes whose yaw moves by the same delta as the vehicle.
    pub rotate: u8,
    /// Look up and down the seat column for a floor before the exact fallback point.
    pub floor_search: bool,
    /// Maximum yaw away from the vehicle in either direction, 180 for no clamp.
    pub yaw_limit: f32,
}

#[repr(C)]
pub struct NativeEntitiesV1Riding {
    pub base: NativeEntitiesV1ItemSpawn,
    pub seat_policies: unsafe extern "C" fn(EntityRef, *const SeatPolicy, usize) -> bool,
}

/// Native damage with the exact published multipart region, or -1 when absent.
#[repr(C)]
pub struct NativeEntityDamageRegion {
    pub base: NativeEntityDamageDetails,
    pub region: i32,
}

pub type NativeEntityDamageRegionFn = unsafe extern "C" fn(*const NativeEntityDamageRegion) -> bool;

#[repr(C)]
pub struct NativeEntitiesV1DamageRegion {
    pub base: NativeEntitiesV1Riding,
    pub on_damage_region: unsafe extern "C" fn(Reg, NativeEntityDamageRegionFn) -> i32,
}

#[repr(C)]
pub struct NativeEntitiesV1HorizontalVisual {
    pub base: NativeEntitiesV1PlayerSpawn,
    /// Show a horizontal actor model with its face down or up.
    pub show_horizontal: unsafe extern "C" fn(EntityRef, *const NativeEntityVisual, bool) -> bool,
}

pub type NativePassengerSeatsFn = unsafe extern "C" fn(WorldRef, EntityRef, EntityRef) -> u64;

/// Native actors with a per-passenger stable seat filter.
#[repr(C)]
pub struct NativeEntitiesV1PassengerSeats {
    pub base: NativeEntitiesV1PersistentDismount,
    /// Register a read-only filter that returns the permitted stable seat bits.
    pub on_passenger_seats: unsafe extern "C" fn(Reg, NativePassengerSeatsFn) -> i32,
}

const _: () = assert!(
    std::mem::offset_of!(NativeEntitiesV1PassengerSeats, on_passenger_seats)
        == size_of::<NativeEntitiesV1PersistentDismount>()
);

/// Opt-in client interaction prediction for native actors with a use callback.
#[repr(C)]
pub struct NativeEntitiesV1EmptyHandPrediction {
    pub base: NativeEntitiesV1PassengerSeats,
    pub enable_empty_hand_only: unsafe extern "C" fn(EntityRef) -> bool,
}

const _: () = assert!(
    std::mem::offset_of!(NativeEntitiesV1EmptyHandPrediction, enable_empty_hand_only)
        == size_of::<NativeEntitiesV1PassengerSeats>()
);

/// Native actor vehicle policy for forwarding the carrier's own fall.
#[repr(C)]
pub struct NativeEntitiesV1PassengerFall {
    pub base: NativeEntitiesV1EmptyHandPrediction,
    /// Set whether this mod-owned seated actor forwards its fall to passengers.
    pub set_passenger_fall_damage: unsafe extern "C" fn(EntityRef, bool) -> bool,
}

const _: () = assert!(
    std::mem::offset_of!(NativeEntitiesV1PassengerFall, set_passenger_fall_damage)
        == size_of::<NativeEntitiesV1EmptyHandPrediction>()
);

/// The caller's exact loaded state preimage; native capture only removes plain cells.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeTerrainCell {
    pub position: Pos,
    pub state: u32,
}

/// Capture an exact block cohort into one independently persisted moving actor.
#[repr(C)]
pub struct NativeEntitiesV1TerrainCapture {
    pub base: NativeEntitiesV1PassengerFall,
    pub capture_terrain: unsafe extern "C" fn(
        EntityRef,
        *const NativeEntitySpawn,
        *const NativeTerrainCell,
        usize,
        bool,
    ) -> bool,
    /// Retire the exact captured terrain actor and publish native block loot
    /// from its captured states at their resolved landing coordinates.
    pub settle_terrain_loot: unsafe extern "C" fn(
        WorldRef,
        EntityRef,
        *const [u8; 16],
        Str,
        *const NativeTerrainCell,
        usize,
    ) -> bool,
}

const _: () = assert!(
    std::mem::offset_of!(NativeEntitiesV1TerrainCapture, capture_terrain)
        == size_of::<NativeEntitiesV1PassengerFall>()
);

#[repr(C)]
pub struct NativeEntitiesV1PlayerSpawn {
    pub base: NativeEntitiesV1DamageRegion,
    /// Compare exact player slot images and publish one saved actor in the same journal.
    pub spawn_player_journaled: unsafe extern "C" fn(
        *const NativeEntitySpawn,
        EntityRef,
        *const PlayerSlotEdit,
        usize,
    ) -> bool,
}

const _: () = {
    assert!(
        std::mem::offset_of!(NativeEntitiesV1PlayerSpawn, spawn_player_journaled)
            == size_of::<NativeEntitiesV1DamageRegion>()
    );
};

/// Native actor operations with journaled passenger dismount.
#[repr(C)]
pub struct NativeEntitiesV1PersistentDismount {
    pub base: NativeEntitiesV1HorizontalVisual,
    /// Checkpoint a persistent passenger dismount using the exact actor payload.
    pub dismount_persistent: unsafe extern "C" fn(WorldRef, EntityRef, i32, Str) -> bool,
}

const _: () = {
    use std::mem::{offset_of, size_of};

    assert!(offset_of!(NativeEntitiesV1PersistentDismount, base) == 0);
    assert!(
        offset_of!(NativeEntitiesV1PersistentDismount, dismount_persistent)
            == size_of::<NativeEntitiesV1HorizontalVisual>()
    );

    #[cfg(target_pointer_width = "64")]
    {
        assert!(offset_of!(NativeEntitiesV1PlayerSpawn, spawn_player_journaled) == 160);
        assert!(offset_of!(NativeEntitiesV1HorizontalVisual, show_horizontal) == 168);
        assert!(offset_of!(NativeEntitiesV1PersistentDismount, dismount_persistent) == 176);
        assert!(size_of::<NativeEntitiesV1PersistentDismount>() == 184);
    }
};

pub const INVENTORY_MENU_EXPERIENCE: &str = "moddedmc:inventory_menu_experience";

/// Commit a managed menu update and publish native experience in one transaction.
#[repr(C)]
pub struct InventoryMenuExperienceV1 {
    pub size: usize,
    /// The proposed managed menu change, its archive replacement and native XP output.
    pub commit: unsafe extern "C" fn(*mut c_void, u64, Str, u32) -> bool,
}

/// Bounded physical backing edits for a managed cooking result.
#[repr(C)]
pub struct ManagedContentExperience {
    pub cells: *const ContentEntityEdit,
    pub cell_count: usize,
    pub archive: *const OutputArchiveEdit,
    pub amount: u32,
}

/// Append a managed cell-backed result to the archive-only XP operation.
#[repr(C)]
pub struct InventoryMenuExperienceV2 {
    pub base: InventoryMenuExperienceV1,
    pub commit_content: unsafe extern "C" fn(*mut c_void, *const ManagedContentExperience) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(InventoryMenuExperienceV2, base) == 0);
    assert!(
        std::mem::offset_of!(InventoryMenuExperienceV2, commit_content)
            == size_of::<InventoryMenuExperienceV1>()
    );
};

pub const INVENTORY_MENU: &str = "moddedmc:inventory_menu";
pub const MENU_TAKE: u8 = 1;
pub const MENU_INSERT: u8 = 2;
/// Managed-only slots that retain their occupied seed when extracted.
pub const MENU_INFINITE: u8 = 4;
/// Like MENU_INFINITE, but only a gamemaster may seed an empty slot.
pub const MENU_INFINITE_ADMIN: u8 = 8;
pub const MENU_ANY_SLOT: u8 = u8::MAX;
/// Native player inventory and SWAP selector for the actual offhand.
pub const MENU_SWAP_OFFHAND: u8 = 40;

#[repr(C)]
pub struct InventoryMenuOpen {
    pub player: PlayerRef,
    pub kind: u64,
    pub inventory: u64,
    pub title: Str,
    pub access: *const u8,
    pub count: usize,
    pub initialize_context: *mut c_void,
    /// Load the current saved stacks on the first open. Fill all `count` entries.
    pub initialize: unsafe extern "C" fn(*mut c_void, *mut Str, usize) -> bool,
}

#[repr(C)]
pub struct InventoryMenuChange {
    pub world: WorldRef,
    pub player_uuid: [u8; 16],
    pub inventory: u64,
    /// Proposed complete menu, using saved item stacks. Empty bytes indicate an empty slot.
    pub stacks: *const Str,
    pub count: usize,
    /// Stacks displaced during matching-slot restore that did not fit in the player inventory.
    pub overflow: *const Str,
    pub overflow_count: usize,
    pub transaction: *mut c_void,
    pub commit: unsafe extern "C" fn(transaction: *mut c_void, key: u64, value: Str) -> bool,
}

pub type InventoryMenuCallback = unsafe extern "C" fn(*const InventoryMenuChange);

#[repr(C)]
pub struct InventoryMenuV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, InventoryMenuCallback, out: *mut u64) -> i32,
    pub open: unsafe extern "C" fn(*const InventoryMenuOpen) -> bool,
    pub restore_matching:
        unsafe extern "C" fn(PlayerRef, u64, u64, *const InventoryMenuTarget, usize) -> bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct InventoryMenuControl {
    pub slot: u8,
    pub tag: u64,
}

#[repr(C)]
pub struct InventoryMenuAction {
    pub player: PlayerRef,
    pub world: WorldRef,
    pub inventory: u64,
    pub tag: u64,
}

pub type InventoryMenuActionCallback = unsafe extern "C" fn(*const InventoryMenuAction);

pub const INVENTORY_MENU_HOTBAR_ACTIONS: &str = "moddedmc:inventory_menu_hotbar_actions";

/// Optional real number-key actions for a managed view's read-only controls.
#[repr(C)]
pub struct InventoryMenuHotbarActionsV1 {
    pub size: usize,
    pub allow: unsafe extern "C" fn(PlayerRef, u64, u64, u64) -> bool,
    pub action_hotbar: unsafe extern "C" fn(*const InventoryMenuAction) -> InventoryMenuHotbarPress,
}

/// Exact hotbar source lent only for a live native number-key action.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct InventoryMenuHotbarPress {
    /// Native hotbar index 0 through 8, or 255 for other actions.
    pub slot: u8,
    /// Exact native stack borrowed for the callback. Empty bytes mean an empty slot.
    pub stack: Str,
}

/// A borrowed menu action with the native click kind.
#[repr(C)]
pub struct InventoryMenuActionClick {
    pub base: InventoryMenuAction,
    pub quick_move: bool,
}

#[repr(C)]
pub struct InventoryMenuV1Actions {
    pub base: InventoryMenuV1,
    pub on_action: unsafe extern "C" fn(Reg, InventoryMenuActionCallback) -> i32,
    pub open_with_actions: unsafe extern "C" fn(
        *const InventoryMenuOpen,
        WorldRef,
        *const InventoryMenuControl,
        usize,
    ) -> bool,
}

#[repr(C)]
pub struct InventoryMenuValidity {
    pub player: PlayerRef,
    pub world: WorldRef,
    pub inventory: u64,
    pub context: Str,
}

pub const MAX_MENU_VALIDITY_CONTEXT: usize = 4096;
pub type InventoryMenuValidityCallback = unsafe extern "C" fn(*const InventoryMenuValidity) -> bool;

#[repr(C)]
pub struct InventoryMenuV1Validity {
    pub base: InventoryMenuV1Actions,
    pub open_validated: unsafe extern "C" fn(
        *const InventoryMenuOpen,
        WorldRef,
        Str,
        InventoryMenuValidityCallback,
    ) -> bool,
}

/// A synchronous backing-record write. Return true only after the record was committed.
pub type InventoryMenuPersist = unsafe extern "C" fn(*mut c_void) -> bool;
pub type InventoryMenuAccept = unsafe extern "C" fn(Str, u8, Str) -> bool;
pub type InventoryMenuRoute = unsafe extern "C" fn(Str, Str) -> u64;
/// Allow a player-to-menu quick move to fall back to the opposite player inventory section.
pub const MENU_ROUTE_PLAYER_FALLBACK: u64 = 1 << 63;

#[repr(C)]
pub struct InventoryMenuManagedChange {
    pub base: InventoryMenuChange,
    pub context: Str,
    pub commit_external:
        unsafe extern "C" fn(*mut c_void, *mut c_void, InventoryMenuPersist) -> bool,
}

/// Real negotiated native player inventory with one additional physical worn
/// item's 27 cargo slots. The owner must bind an actual registered action.
pub const WORN_CARGO_MENU: &str = "moddedmc:worn_cargo_menu";

/// Owner-scoped negotiation of the real extended native player inventory.
#[repr(C)]
pub struct WornCargoMenuV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, Str, Str, Str) -> i32,
    pub request: unsafe extern "C" fn(WorldRef, EntityRef, Str, Str) -> bool,
}
const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(WornCargoMenuV1, size) == 0);
    assert!(std::mem::offset_of!(WornCargoMenuV1, register) == word);
    assert!(std::mem::offset_of!(WornCargoMenuV1, request) == 2 * word);
    assert!(size_of::<WornCargoMenuV1>() == 3 * word);
};

pub const MANAGED_MOB_TRANSACTIONS: &str = "moddedmc:managed_mob_transactions";

#[repr(C)]
pub struct ManagedMobStateEdit {
    pub uuid: [u8; 16],
    pub position: Vec3,
    pub expected: Str,
    pub replacement: Str,
}

#[repr(C)]
pub struct ManagedMobTransactionsV1 {
    pub size: usize,
    pub commit: unsafe extern "C" fn(*mut c_void, EntityRef, *const ManagedMobStateEdit) -> bool,
}

/// A registered living owner's physical off hand and its nearby native participants.
#[repr(C)]
pub struct ManagedMobTransactionsV2 {
    pub base: ManagedMobTransactionsV1,
    /// Claim one exact loose item into an empty native off hand.
    pub pick_up_one: unsafe extern "C" fn(WorldRef, EntityRef, EntityRef, Str) -> bool,
    /// Replace the exact physical off hand and a nearby registered block entity together.
    pub settle_cell:
        unsafe extern "C" fn(WorldRef, EntityRef, Str, Str, *const ContentEntityEdit) -> bool,
}

pub type InventoryMenuManagedCallback = unsafe extern "C" fn(*const InventoryMenuManagedChange);

#[repr(C)]
pub struct InventoryMenuManagedOpen {
    pub base: InventoryMenuOpen,
    pub world: WorldRef,
    pub controls: *const InventoryMenuControl,
    pub control_count: usize,
    pub context: Str,
    pub validity: InventoryMenuValidityCallback,
    pub accepts: InventoryMenuAccept,
    pub quick_move: InventoryMenuRoute,
}

#[repr(C)]
pub struct InventoryMenuMutation {
    pub world: WorldRef,
    pub kind: u64,
    pub inventory: u64,
    pub stacks: *const Str,
    pub access: *const u8,
    pub count: usize,
    pub persist_context: *mut c_void,
    pub persist: InventoryMenuPersist,
}

#[repr(C)]
pub struct InventoryMenuV1Managed {
    pub base: InventoryMenuV1Validity,
    pub register_managed: unsafe extern "C" fn(Reg, InventoryMenuManagedCallback, *mut u64) -> i32,
    pub open_managed: unsafe extern "C" fn(*const InventoryMenuManagedOpen) -> bool,
    pub mutate: unsafe extern "C" fn(*const InventoryMenuMutation) -> bool,
    /// As open_managed, with one maximum stack count per container slot (0 = vanilla).
    pub open_limited: unsafe extern "C" fn(*const InventoryMenuManagedOpen, *const u8) -> bool,
    /// Lets the listed control slots (one bit per slot) fire on a left click while the
    /// cursor holds a stack, for the player's open view of this inventory.
    pub accept_cursor: unsafe extern "C" fn(PlayerRef, u64, u64, u64) -> bool,
    /// Writes the cursor stack of the player's open view to key 0; nothing when empty.
    pub cursor: unsafe extern "C" fn(PlayerRef, u64, u64, Sink) -> bool,
    /// Replaces the cursor only while it still equals `expected`. Empty bytes are an empty stack.
    pub replace_cursor: unsafe extern "C" fn(PlayerRef, u64, u64, Str, Str) -> bool,
}

#[repr(C)]
pub struct InventoryMenuV1BeforeSlots {
    pub base: InventoryMenuV1Managed,
    /// Copy the exact pre-click slot descriptors to a caller-owned array of
    /// `count` entries. The bytes remain borrowed until the change callback
    /// returns. Empty descriptors denote empty slots.
    pub before_slots: unsafe extern "C" fn(*mut c_void, *mut Str, usize) -> bool,
}

/// Capability revision for the joint saved-data/player/cursor checkpoint.
pub const MENU_CHECKPOINT_VERSION: usize = 1;

#[repr(C)]
pub struct InventoryMenuV1Checkpoint {
    pub base: InventoryMenuV1BeforeSlots,
    /// Nonzero only on a host implementing the durable saved-data menu commit.
    pub checkpoint_version: usize,
}

/// Wide storage is opt-in; the native cursor and player stacks stay unchanged.
#[repr(C)]
pub struct InventoryMenuV1Wide {
    pub base: InventoryMenuV1Checkpoint,
    /// One u32 limit per container slot; zero uses the native maximum.
    /// Initializer and change callbacks use exact count-bearing storage NBT.
    pub open_wide: unsafe extern "C" fn(*const InventoryMenuManagedOpen, *const u32) -> bool,
    /// Atomically replace logical slots, limits and access; refuses over-limit counts.
    pub mutate_wide: unsafe extern "C" fn(*const InventoryMenuMutation, *const u32) -> bool,
}

#[repr(C)]
pub struct InventoryMenuV1Infinity {
    pub base: InventoryMenuV1Wide,
    /// Live gamemaster permission, for admin-only inventory configuration.
    pub gamemaster: unsafe extern "C" fn(PlayerRef) -> bool,
}

/// Pure candidate-specific logical capacity. Zero means native maximum.
pub type InventoryMenuCapacity = unsafe extern "C" fn(Str, u8, Str, u32) -> u32;
#[repr(C)]
pub struct InventoryMenuV1Capacity {
    pub base: InventoryMenuV1Infinity,
    pub open_capacity: unsafe extern "C" fn(
        *const InventoryMenuManagedOpen,
        *const u32,
        InventoryMenuCapacity,
    ) -> bool,
}

/// Authorized right-click transformation of a single installed item using
/// one cursor item. Output is exactly one native saved stack, via the sink.
pub type InventoryMenuConversion = unsafe extern "C" fn(Str, u8, Str, Str, Sink) -> bool;
#[repr(C)]
pub struct InventoryMenuV1Conversion {
    pub base: InventoryMenuV1Capacity,
    pub open_conversion: unsafe extern "C" fn(
        *const InventoryMenuManagedOpen,
        *const u32,
        InventoryMenuCapacity,
        InventoryMenuConversion,
    ) -> bool,
}

/// Explicit persistent participants for a managed inventory replacement.
/// A null limits pointer selects regular stacks; a non-null pointer selects
/// wide stacks with one logical capacity per slot.
#[repr(C)]
pub struct InventoryMenuReplacement {
    pub world: WorldRef,
    pub kind: u64,
    pub inventory: u64,
    pub stacks: *const Str,
    pub access: *const u8,
    pub count: usize,
    pub limits: *const u32,
    pub archive: *const OutputArchiveEdit,
    pub cell: *const OutputCellEdit,
}

#[repr(C)]
pub struct InventoryMenuV1JournalReplacement {
    pub base: InventoryMenuV1Conversion,
    pub replace_journaled: unsafe extern "C" fn(*const InventoryMenuReplacement) -> bool,
}

pub const MENU_GHOST_PICKUP: u8 = 0;
pub const MENU_GHOST_QUICK_MOVE: u8 = 1;
/// Catalogue-only single-item request, delivered as a pickup with this button.
pub const MENU_CATALOGUE_SINGLE: i32 = 2;
/// Emitted only to a registered catalogue which explicitly enables modified wheel input.
pub const MENU_CATALOGUE_WHEEL_FROM_INVENTORY: i32 = 3;
pub const MENU_CATALOGUE_WHEEL_TO_INVENTORY: i32 = 4;
pub const MENU_CATALOGUE_WHEEL_TO_CURSOR: i32 = 5;
/// A current catalogue row was clicked with Control/Command and an occupied cursor.
/// Left deposits the whole offered resource; right requests the single-resource mode.
pub const MENU_CATALOGUE_INSERT_ENTIRE: i32 = 6;
pub const MENU_CATALOGUE_INSERT_SINGLE: i32 = 7;
/// Empty-cursor request to preview the selected displayed craftable resource, never to start a task.
pub const MENU_CATALOGUE_PREVIEW: i32 = 8;
pub const MENU_GHOST_DRAG: u8 = 2;

#[repr(C)]
pub struct InventoryMenuGhostClick {
    pub player: PlayerRef,
    pub world: WorldRef,
    pub inventory: u64,
    pub context: Str,
    pub kind: u8,
    /// Screen slot, or -1 for a completed drag.
    pub slot: i32,
    /// Native player inventory slot, or -1 for a container slot or drag.
    pub player_slot: i32,
    pub button: i32,
    pub drag_slots: u64,
    pub stack: Str,
    pub cursor: Str,
}

pub type InventoryMenuGhostCallback = unsafe extern "C" fn(*const InventoryMenuGhostClick);

#[repr(C)]
pub struct InventoryMenuV1Ghost {
    pub base: InventoryMenuV1JournalReplacement,
    /// Open a private read-only editor with the selected player stack locked.
    pub open_ghost: unsafe extern "C" fn(
        *const InventoryMenuOpen,
        WorldRef,
        Str,
        InventoryMenuValidityCallback,
        u64,
        InventoryMenuGhostCallback,
    ) -> bool,
}

/// Counts validated stock menu viewers at a live custom block entity.
#[repr(C)]
pub struct InventoryMenuV1Openers {
    /// Previously published menu operations.
    pub base: InventoryMenuV1Ghost,
    /// Open a validated view anchored to the given block-entity incarnation.
    pub open_tracked: unsafe extern "C" fn(
        *const InventoryMenuOpen,
        WorldRef,
        Str,
        InventoryMenuValidityCallback,
        Pos,
        u64,
    ) -> bool,
    /// Count distinct viewers of the current loaded block entity at this position.
    pub opener_count: unsafe extern "C" fn(WorldRef, Pos) -> u32,
}

/// Read-only sample actions on top of the published opener-aware menu table.
#[repr(C)]
pub struct InventoryMenuV1Catalogue {
    pub base: InventoryMenuV1Openers,
    /// Open read-only actionable samples without locking a held item.
    pub open_catalogue: unsafe extern "C" fn(
        *const InventoryMenuOpen,
        WorldRef,
        Str,
        InventoryMenuValidityCallback,
        u64,
        InventoryMenuGhostCallback,
    ) -> bool,
}

/// Inventory menus with a query for an open managed view.
#[repr(C)]
pub struct InventoryMenuV1ManagedView {
    pub base: InventoryMenuV1Catalogue,
    /// Whether a managed view still holds this world, kind and inventory open.
    pub managed_view_open: unsafe extern "C" fn(WorldRef, u64, u64) -> bool,
}

/// Validated stock menus with an optional native component title.
#[repr(C)]
pub struct InventoryMenuV1ComponentTitle {
    pub base: InventoryMenuV1ManagedView,
    /// The title is a named-root NBT compound with a `title` text component.
    /// A zero incarnation omits opener tracking.
    pub open_component_title: unsafe extern "C" fn(
        *const InventoryMenuOpen,
        WorldRef,
        Str,
        InventoryMenuValidityCallback,
        Pos,
        u64,
        Str,
    ) -> bool,
}

/// Managed result controls with left-click and quick-move admission.
#[repr(C)]
pub struct InventoryMenuV1ResultActions {
    pub base: InventoryMenuV1ComponentTitle,
    /// Enable left and quick-move clicks on the listed result controls.
    pub allow_result_actions: unsafe extern "C" fn(PlayerRef, u64, u64, u64) -> bool,
    pub action_quick_move: unsafe extern "C" fn(*const InventoryMenuAction) -> bool,
}

/// Restrict one player quick move using the menu contents before the gesture.
/// The context, source stack and slot descriptors are borrowed for the callback.
pub type InventoryMenuRouteFilter = unsafe extern "C" fn(Str, Str, *const Str, usize) -> u64;

/// Optional managed-menu extension for filtering quick-move destinations per gesture.
#[repr(C)]
pub struct InventoryMenuV1RouteFilter {
    pub base: InventoryMenuV1ResultActions,
    pub restrict_routes:
        unsafe extern "C" fn(PlayerRef, u64, u64, InventoryMenuRouteFilter) -> bool,
}

const _: () = {
    assert!(
        std::mem::offset_of!(InventoryMenuV1RouteFilter, restrict_routes)
            == std::mem::size_of::<InventoryMenuV1ResultActions>()
    );
};

/// Rich display titles for ordinary action and managed menus. This suffix adds
/// no slot access or action; the same open request and controls are required.
#[repr(C)]
pub struct InventoryMenuV1DisplayNames {
    pub base: InventoryMenuV1RouteFilter,
    pub open_named_actions: unsafe extern "C" fn(
        *const InventoryMenuOpen,
        WorldRef,
        *const InventoryMenuControl,
        usize,
        Str,
    ) -> bool,
    pub open_named_managed: unsafe extern "C" fn(*const InventoryMenuManagedOpen, Str) -> bool,
}

const _: () = {
    assert!(
        std::mem::offset_of!(InventoryMenuV1DisplayNames, open_named_actions)
            == std::mem::size_of::<InventoryMenuV1RouteFilter>()
    );
};

pub const INVENTORY_MENU_MANAGED_CATALOGUE: &str = "moddedmc:inventory_menu_managed_catalogue";

/// Read-only catalogue controls alongside real slots on an existing managed view.
#[repr(C)]
pub struct InventoryMenuManagedCatalogueV1 {
    pub size: usize,
    /// Select read-only controls, returning inputs and optional player quick-moves.
    pub allow: unsafe extern "C" fn(
        PlayerRef,
        u64,
        u64,
        u64,
        u64,
        bool,
        InventoryMenuGhostCallback,
    ) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(InventoryMenuManagedCatalogueV1, size) == 0);
    assert!(std::mem::offset_of!(InventoryMenuManagedCatalogueV1, allow) == word);
    assert!(std::mem::size_of::<InventoryMenuManagedCatalogueV1>() == 2 * word);
};

pub const CATALOGUE_PANEL: &str = "moddedmc:catalogue_panel";
/// Virtual cell indices in an opted-in ghost callback never alias real container slots.
pub const CATALOGUE_CELL: usize = 1 << 16;
pub const MAX_CATALOGUE_CELLS: usize = 1024;

/// A representative stack and its full stored quantity, independent of the stack limit.
#[repr(C)]
pub struct CatalogueSample {
    pub stack: Str,
    pub total: u64,
}

/// A rectangular page of read-only samples on an open searchable managed catalogue.
#[repr(C)]
pub struct CataloguePage {
    pub layout: NativeScreenLayout,
    pub texture: *const NativeScreenTexture,
    /// Left, top, column count and row count in 18-pixel cells.
    pub grid: [u16; 4],
    /// Left, top and width of the editable search field.
    pub search: [u16; 3],
    /// Existing control slots to activate for scroll up and down.
    pub scroll: [u8; 2],
    pub samples: *const CatalogueSample,
    pub count: usize,
}

/// Presents virtual catalogue cells to a compatible viewer of a managed menu.
#[repr(C)]
pub struct CataloguePanelV1 {
    pub size: usize,
    pub available: unsafe extern "C" fn(PlayerRef) -> bool,
    pub show: unsafe extern "C" fn(PlayerRef, u64, u64, *const CataloguePage) -> bool,
}

pub const INVENTORY_MENU_RETURN: &str = "moddedmc:inventory_menu_return";

/// Exclusive managed workstations that return real slots when the viewer leaves.
#[repr(C)]
pub struct InventoryMenuReturnV1 {
    pub size: usize,
    /// Borrow one limit byte per slot. Each set bit selects a takeable slot
    /// to settle through the managed persistence callback on close.
    pub open: unsafe extern "C" fn(*const InventoryMenuManagedOpen, *const u8, u64) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(InventoryMenuReturnV1, size) == 0);
    assert!(std::mem::offset_of!(InventoryMenuReturnV1, open) == word);
    assert!(std::mem::size_of::<InventoryMenuReturnV1>() == 2 * word);
};

/// Exclusive managed inputs may instead become durable ground items on close.
#[repr(C)]
pub struct InventoryMenuReturnV2 {
    pub base: InventoryMenuReturnV1,
    pub open_dropping:
        unsafe extern "C" fn(*const InventoryMenuManagedOpen, *const u8, u64) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(InventoryMenuReturnV2, base) == 0);
    assert!(std::mem::offset_of!(InventoryMenuReturnV2, open_dropping) == 2 * word);
    assert!(std::mem::size_of::<InventoryMenuReturnV2>() == 3 * word);
};

pub const INVENTORY_MENU_RETURN_SLOT: &str = "moddedmc:inventory_menu_return_slot";

pub const MANAGED_COOKING_AWARDS: &str = "moddedmc:managed_cooking_awards";
/// Optional post-commit advancement recording for an actual managed cooking take.
#[repr(C)]
pub struct ManagedCookingAwardsV1 {
    pub record: unsafe extern "C" fn(
        *const InventoryMenuManagedChange,
        *const u8,
        usize,
        *const Str,
        usize,
    ) -> bool,
}

/// Identify a close-time return inside a live managed change callback.
#[repr(C)]
pub struct InventoryMenuReturnSlotV1 {
    pub size: usize,
    /// The zero-based slot being returned, or -1 for any other change.
    pub slot: unsafe extern "C" fn(*mut c_void) -> i32,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(InventoryMenuReturnSlotV1, size) == 0);
    assert!(std::mem::offset_of!(InventoryMenuReturnSlotV1, slot) == word);
    assert!(size_of::<InventoryMenuReturnSlotV1>() == 2 * word);
};

pub const INVENTORY_MENU_RECOVERY: &str = "moddedmc:inventory_menu_recovery";

/// Opt-in recovery of saved counts after a logical slot capacity reduction.
#[repr(C)]
pub struct InventoryMenuRecoveryV1 {
    pub size: usize,
    /// Open saved wide stacks, allowing over-limit counts only in takeable slots.
    pub open: unsafe extern "C" fn(
        *const InventoryMenuManagedOpen,
        *const u32,
        Option<InventoryMenuCapacity>,
        Option<InventoryMenuConversion>,
    ) -> bool,
    /// `before` is one exact saved descriptor per slot. The caller's guarded
    /// persist callback must compare that backing preimage before committing.
    /// A replacement above capacity must retain the same item/components and
    /// may not increase its count. Any live view must match `before` exactly.
    /// Null `before` selects a read-only refresh: the callback must only
    /// verify the backing snapshot. A live view supplies the over-limit
    /// preimage; with no view the guarded snapshot is merely validated.
    pub mutate: unsafe extern "C" fn(*const InventoryMenuMutation, *const u32, *const Str) -> bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct InventoryMenuTarget {
    pub menu_slot: u8,
    pub player_slot: u8,
}

/// Register process-lifetime, independently versioned C interface tables supplied by mods.
pub const SERVICES: &str = "moddedmc:services";

/// Queries the active generator without loading or generating chunks.
pub const WORLD_POINTS: &str = "moddedmc:world_points";

/// A consecutive run of beam blocks starting at the base of this section.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BeaconBeamSection {
    pub rgb: u32,
    pub height: u32,
}

#[repr(C)]
pub struct WorldPointsV1 {
    pub size: usize,
    pub points: unsafe extern "C" fn(
        WorldRef,
        Str,
        Pos,
        u32,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, Pos),
    ) -> bool,
    pub beacon_beam: unsafe extern "C" fn(
        WorldRef,
        Pos,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, BeaconBeamSection),
    ) -> bool,
}

const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(offset_of!(WorldPointsV1, size) == 0);
    assert!(offset_of!(WorldPointsV1, points) == size_of::<usize>());
    assert!(offset_of!(WorldPointsV1, beacon_beam) == 2 * size_of::<usize>());
    assert!(size_of::<WorldPointsV1>() == 3 * size_of::<usize>());
    assert!(size_of::<BeaconBeamSection>() == 8);
};

/// A currently loaded position and its exact registered logical block state.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadedBlockMatch {
    pub pos: Pos,
    pub state: u32,
}

/// Append-only WorldPoints 1 extension; old Consumers can still read its base.
#[repr(C)]
pub struct WorldPointsV1LoadedBlocks {
    pub base: WorldPointsV1,
    /// Exact registered state ids within a loaded spherical radius <=32.
    /// Up to 64 distinct selectors and 4096 results. False for invalid inputs,
    /// an unavailable world or excess results; in that case no sink is called.
    pub match_loaded_blocks: unsafe extern "C" fn(
        WorldRef,
        Pos,
        u32,
        *const u32,
        usize,
        usize,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void, LoadedBlockMatch),
    ) -> bool,
}

const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(offset_of!(WorldPointsV1LoadedBlocks, base) == 0);
    assert!(
        offset_of!(WorldPointsV1LoadedBlocks, match_loaded_blocks) == size_of::<WorldPointsV1>()
    );
    assert!(size_of::<LoadedBlockMatch>() == 16);
};

pub const WORLDGEN_LOOKUP: &str = "moddedmc:worldgen_lookup";

#[repr(C)]
pub struct WorldgenLookupV1 {
    pub size: usize,
    /// Enumerate dimension-specific biome identifiers; one UTF-8 identifier per sink call.
    pub biomes: unsafe extern "C" fn(WorldRef, Sink) -> bool,
    /// Sample up to 256 quart-coordinate positions. Sink keys are input indices.
    pub noise_biomes: unsafe extern "C" fn(WorldRef, *const Pos, usize, Sink) -> bool,
    /// Inclusive bottom and exclusive top in block coordinates.
    pub height_bounds: unsafe extern "C" fn(WorldRef, *mut i32, *mut i32) -> bool,
}

/// Append-only extension of the worldgen lookup v1 interface.
#[repr(C)]
pub struct WorldgenLookupRegistry {
    pub base: WorldgenLookupV1,
    /// Coherent snapshot of both registries. Each sink receives consecutive keys:
    /// key 0..N identifies an entry, with its ID first and its dimensions thereafter.
    /// False means unavailable; discard all output.
    pub registry_snapshot: unsafe extern "C" fn(Sink, Sink) -> bool,
}

/// Dimension-specific structure placement and deterministic start lookup.
pub const WORLDGEN_STRUCTURES: &str = "moddedmc:worldgen_structures";

/// Native biome selection and surface rules, registered before worlds load.
pub const WORLDGEN_BIOMES: &str = "moddedmc:worldgen_biomes";
pub const NO_BIOME_CANDIDATE: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldgenClimate {
    pub temperature: i64,
    pub humidity: i64,
    pub continentalness: i64,
    pub erosion: i64,
    pub depth: i64,
    pub weirdness: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WorldgenBiomeQuery {
    pub seed: u64,
    pub dimension: Str,
    pub quart: Pos,
    pub climate: WorldgenClimate,
    pub original_biome: Str,
    pub tag: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WorldgenSurfaceQuery {
    pub seed: u64,
    pub dimension: Str,
    pub biome: Str,
    pub position: Pos,
    pub original_state: u32,
    pub minimum_y: i32,
    pub maximum_y_exclusive: i32,
    pub sea_level: i32,
    pub stone_depth_above: i32,
    pub stone_depth_below: i32,
    pub surface_depth: i32,
    /// First position above the fluid surface, or i32::MIN with no fluid.
    pub fluid_height: i32,
    pub preliminary_surface: i32,
    pub tag: u64,
}

#[repr(C)]
pub struct WorldgenBiomeSelector {
    pub id: Str,
    pub dimensions: *const Str,
    pub dimension_count: usize,
    pub candidates: *const Str,
    pub candidate_count: usize,
    pub tag: u64,
    pub select: unsafe extern "C" fn(*mut std::ffi::c_void, WorldgenBiomeQuery) -> u32,
}

#[repr(C)]
pub struct WorldgenSurfaceRule {
    pub id: Str,
    pub dimensions: *const Str,
    pub dimension_count: usize,
    pub biomes: *const Str,
    pub biome_count: usize,
    pub tag: u64,
    pub replace: unsafe extern "C" fn(WorldgenSurfaceQuery) -> u32,
}

#[repr(C)]
pub struct WorldgenBiomesV1 {
    pub size: usize,
    pub register_selector: unsafe extern "C" fn(Reg, *const WorldgenBiomeSelector) -> i32,
    pub register_surface: unsafe extern "C" fn(Reg, *const WorldgenSurfaceRule) -> i32,
    pub sample_climate:
        unsafe extern "C" fn(*mut std::ffi::c_void, Pos, *mut WorldgenClimate) -> bool,
}

/// Registry-backed environment samples available on generation threads.
pub const WORLDGEN_ENVIRONMENT: &str = "moddedmc:worldgen_environment";

/// Raw biome settings before temperature modifiers and altitude adjustments.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BiomeWeather {
    pub temperature: f32,
    pub downfall: f32,
    pub has_precipitation: bool,
}

/// Read biome settings and sample plants on exclusive host-owned random streams.
#[repr(C)]
pub struct WorldgenEnvironmentV1 {
    pub size: usize,
    /// Does not write on failure.
    pub weather: unsafe extern "C" fn(Str, *mut BiomeWeather) -> bool,
    /// Java BlockState.isSolid, false for invalid states.
    pub is_solid: unsafe extern "C" fn(u32) -> bool,
    /// Each successful construction transfers one exclusive host handle.
    pub legacy_random: unsafe extern "C" fn(u64) -> *mut c_void,
    pub region_random: unsafe extern "C" fn(u64, i32, i32) -> *mut c_void,
    pub next_int: unsafe extern "C" fn(*mut c_void, i32) -> i32,
    pub next_float: unsafe extern "C" fn(*mut c_void) -> f32,
    /// Draw from a biome's bone meal provider, or return UNLOADED_STATE.
    pub bonemeal_plant: unsafe extern "C" fn(*mut c_void, Str, Pos) -> u32,
    pub release_random: unsafe extern "C" fn(*mut c_void),
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(WorldgenEnvironmentV1, weather) == word);
    assert!(std::mem::offset_of!(WorldgenEnvironmentV1, is_solid) == 2 * word);
    assert!(std::mem::offset_of!(WorldgenEnvironmentV1, legacy_random) == 3 * word);
    assert!(std::mem::offset_of!(WorldgenEnvironmentV1, region_random) == 4 * word);
    assert!(std::mem::offset_of!(WorldgenEnvironmentV1, next_int) == 5 * word);
    assert!(std::mem::offset_of!(WorldgenEnvironmentV1, next_float) == 6 * word);
    assert!(std::mem::offset_of!(WorldgenEnvironmentV1, bonemeal_plant) == 7 * word);
    assert!(std::mem::offset_of!(WorldgenEnvironmentV1, release_random) == 8 * word);
    assert!(std::mem::size_of::<WorldgenEnvironmentV1>() == 9 * word);
    assert!(std::mem::offset_of!(BiomeWeather, temperature) == 0);
    assert!(std::mem::offset_of!(BiomeWeather, downfall) == 4);
    assert!(std::mem::offset_of!(BiomeWeather, has_precipitation) == 8);
    assert!(std::mem::size_of::<BiomeWeather>() == 12);
};

/// Immutable noise and terrain queries for drop-in world generators.
pub const WORLDGEN_SAMPLING: &str = "moddedmc:worldgen_sampling";

/// Registry properties used by terrain generators without borrowing a live world.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerrainState {
    /// Runtime ID of this block's default state, including native blocks.
    pub default_state: u32,
    pub air: bool,
    pub replaceable: bool,
    pub solid_render: bool,
    pub can_occlude: bool,
    pub unbreakable: bool,
    pub water_source: bool,
}

/// Host-owned noise samplers and thread-safe terrain state queries.
#[repr(C)]
pub struct WorldgenSamplingV1 {
    pub size: usize,
    /// Create an immutable sampler over an inclusive octave range, or null on invalid bounds.
    pub create_simplex: unsafe extern "C" fn(seed: i64, first: i32, last: i32) -> *mut c_void,
    /// The host permits concurrent reads of a live sampler.
    pub sample_simplex: unsafe extern "C" fn(*const c_void, f64, f64, bool) -> f64,
    /// Release the host allocation once, after all readers finish.
    pub release_simplex: unsafe extern "C" fn(*mut c_void),
    /// Does not write on failure.
    pub terrain_state: unsafe extern "C" fn(u32, *mut TerrainState) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(WorldgenSamplingV1, create_simplex) == word);
    assert!(std::mem::offset_of!(WorldgenSamplingV1, sample_simplex) == 2 * word);
    assert!(std::mem::offset_of!(WorldgenSamplingV1, release_simplex) == 3 * word);
    assert!(std::mem::offset_of!(WorldgenSamplingV1, terrain_state) == 4 * word);
    assert!(std::mem::size_of::<WorldgenSamplingV1>() == 5 * word);
    assert!(std::mem::offset_of!(TerrainState, default_state) == 0);
    assert!(std::mem::offset_of!(TerrainState, air) == 4);
    assert!(std::mem::offset_of!(TerrainState, replaceable) == 5);
    assert!(std::mem::offset_of!(TerrainState, solid_render) == 6);
    assert!(std::mem::offset_of!(TerrainState, can_occlude) == 7);
    assert!(std::mem::offset_of!(TerrainState, unbreakable) == 8);
    assert!(std::mem::offset_of!(TerrainState, water_source) == 9);
    assert!(std::mem::size_of::<TerrainState>() == 12);
};

/// Native noise-world decoration, registered before worlds load.
pub const WORLDGEN_FEATURES: &str = "moddedmc:worldgen_features";

/// Native feature types placed by the normal datapack feature pipeline.
pub const WORLDGEN_CONFIGURED_FEATURES: &str = "moddedmc:worldgen_configured_features";

pub const WORLDGEN_SPRING_FILTERS: &str = "moddedmc:worldgen_spring_filters";

/// Exclude spring configurations by fluid tag and support requirement.
#[repr(C)]
pub struct WorldgenSpringFiltersV1 {
    pub size: usize,
    pub exclude: unsafe extern "C" fn(Reg, Str, bool) -> i32,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(WorldgenSpringFiltersV1, size) == 0);
    assert!(std::mem::offset_of!(WorldgenSpringFiltersV1, exclude) == word);
    assert!(size_of::<WorldgenSpringFiltersV1>() == 2 * word);
};

/// Context borrowed by one configured-feature placement callback.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ConfiguredFeaturePlacement {
    pub origin: Pos,
    pub bottom_y: i32,
    pub tag: u64,
    pub config: Str,
}

pub type PlaceConfiguredFeatureFn =
    unsafe extern "C" fn(*mut std::ffi::c_void, ConfiguredFeaturePlacement) -> bool;

/// Registration and bounded placement operations for native configured features.
#[repr(C)]
pub struct WorldgenConfiguredFeaturesV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, Str, u16, u64, PlaceConfiguredFeatureFn) -> i32,
    pub read: unsafe extern "C" fn(*mut std::ffi::c_void, Pos) -> u32,
    pub replace: unsafe extern "C" fn(*mut std::ffi::c_void, Pos, u32, u32) -> bool,
    pub replaceable: unsafe extern "C" fn(*mut std::ffi::c_void, Pos) -> bool,
    pub has_water: unsafe extern "C" fn(*mut std::ffi::c_void, Pos) -> bool,
    pub face_sturdy: unsafe extern "C" fn(*mut std::ffi::c_void, Pos, u8) -> bool,
    pub ocean_floor_height: unsafe extern "C" fn(*mut std::ffi::c_void, i32, i32) -> i32,
    pub next_int: unsafe extern "C" fn(*mut std::ffi::c_void, i32) -> i32,
    pub next_float: unsafe extern "C" fn(*mut std::ffi::c_void) -> f32,
}

/// Append-only registration of fixed placement filters used by datapack placed features.
#[repr(C)]
pub struct WorldgenConfiguredFeaturesV1PlacementFilters {
    pub base: WorldgenConfiguredFeaturesV1,
    pub register_placement_filter: unsafe extern "C" fn(Reg, Str, bool) -> i32,
}

/// The fluid at the queried position, including falling and source state.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldgenFluidState {
    pub level: i16,
    pub is_source: bool,
    pub falling: bool,
}

/// Exact fluid and solid-block queries in a configured feature's placement region.
#[repr(C)]
pub struct WorldgenConfiguredFeaturesV1Queries {
    pub base: WorldgenConfiguredFeaturesV1PlacementFilters,
    pub fluid_at:
        unsafe extern "C" fn(*mut std::ffi::c_void, Pos, Sink, *mut WorldgenFluidState) -> bool,
    pub block_solid: unsafe extern "C" fn(*mut std::ffi::c_void, Pos) -> i32,
}

/// Collision geometry independent of legacy solidity in a configured feature.
#[repr(C)]
pub struct WorldgenConfiguredFeaturesV1Collision {
    pub base: WorldgenConfiguredFeaturesV1Queries,
    /// Full collision cube at a bounded available cell; -1 when unavailable.
    pub collision_full: unsafe extern "C" fn(*mut std::ffi::c_void, Pos) -> i32,
}

/// Fresh template block-entity initialization inside one configured placement.
#[repr(C)]
pub struct WorldgenConfiguredFeaturesV1Entities {
    pub base: WorldgenConfiguredFeaturesV1Collision,
    pub replace_with_block_entity:
        unsafe extern "C" fn(*mut std::ffi::c_void, Pos, u32, u32, Str) -> bool,
    pub next_i64: unsafe extern "C" fn(*mut std::ffi::c_void, *mut i64) -> bool,
}

const _: () = {
    assert!(
        std::mem::offset_of!(WorldgenConfiguredFeaturesV1Queries, fluid_at)
            == std::mem::size_of::<WorldgenConfiguredFeaturesV1PlacementFilters>()
    );
    assert!(std::mem::size_of::<WorldgenFluidState>() == 4);
    assert!(
        std::mem::offset_of!(WorldgenConfiguredFeaturesV1Queries, block_solid)
            == std::mem::offset_of!(WorldgenConfiguredFeaturesV1Queries, fluid_at)
                + std::mem::size_of::<usize>()
    );
    assert!(
        std::mem::offset_of!(WorldgenConfiguredFeaturesV1Collision, collision_full)
            == std::mem::size_of::<WorldgenConfiguredFeaturesV1Queries>()
    );
    assert!(
        std::mem::offset_of!(
            WorldgenConfiguredFeaturesV1Entities,
            replace_with_block_entity
        ) == std::mem::size_of::<WorldgenConfiguredFeaturesV1Collision>()
    );
};

/// Block-entity initialization during generation and checked edits to live spawners.
pub const WORLDGEN_BLOCK_ENTITIES: &str = "moddedmc:worldgen_block_entities";

/// Initialize fresh block entities in a feature region and compare live spawner targets.
#[repr(C)]
pub struct WorldgenBlockEntitiesV1 {
    pub size: usize,
    pub replace_generated: unsafe extern "C" fn(*mut std::ffi::c_void, Pos, u32, u32, Str) -> bool,
    pub spawner_target: unsafe extern "C" fn(WorldRef, Pos, Sink) -> bool,
    pub replace_spawner_target: unsafe extern "C" fn(WorldRef, Pos, Str, Str) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(WorldgenBlockEntitiesV1, replace_generated) == word);
    assert!(std::mem::offset_of!(WorldgenBlockEntitiesV1, spawner_target) == 2 * word);
    assert!(std::mem::offset_of!(WorldgenBlockEntitiesV1, replace_spawner_target) == 3 * word);
    assert!(std::mem::size_of::<WorldgenBlockEntitiesV1>() == 4 * word);
};

/// Intercept ordinary vanilla item use after block interaction has declined it.
pub const NATIVE_ITEM_USE: &str = "moddedmc:native_item_use";

/// World, player and held stack borrowed for one native item use callback.
#[repr(C)]
pub struct NativeItemUseContext {
    pub world: WorldRef,
    pub player: EntityRef,
    pub stack: Str,
    pub yaw: f32,
    pub pitch: f32,
    pub main_hand: bool,
}

pub type NativeItemUseFn = unsafe extern "C" fn(*const NativeItemUseContext) -> bool;

/// Register ordinary item use handlers and exchange their held input atomically.
#[repr(C)]
pub struct NativeItemUseV1 {
    pub size: usize,
    /// Register a callback for a vanilla item ID. True consumes the ordinary use.
    pub on_use: unsafe extern "C" fn(Reg, Str, NativeItemUseFn) -> i32,
    /// Compare the physical hand, debit one unit and give or drop the output.
    /// `consume_creative` explicitly requests the same debit in creative mode.
    pub exchange: unsafe extern "C" fn(WorldRef, EntityRef, bool, Str, Str, bool) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(NativeItemUseV1, on_use) == word);
    assert!(std::mem::offset_of!(NativeItemUseV1, exchange) == 2 * word);
    assert!(std::mem::size_of::<NativeItemUseV1>() == 3 * word);
};

/// Observe the native lethal damage event before ordinary death loot.
pub const LIVING_DEATH: &str = "moddedmc:living_death";

/// The victim, direct attacker, causing attacker, damage ID and extra-drop sink.
/// Missing attackers are null, and an unavailable damage ID is empty.
/// Each drop is a complete saved stack, keyed by its zero-based output index.
pub type LivingDeathObserver =
    unsafe extern "C" fn(WorldRef, EntityRef, EntityRef, EntityRef, Str, Sink);

/// Optional v1 table for native living-death observers.
#[repr(C)]
pub struct LivingDeathV1 {
    pub size: usize,
    /// Subscribe once during staged registration, before native death loot.
    pub subscribe: unsafe extern "C" fn(Reg, LivingDeathObserver) -> i32,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(LivingDeathV1, subscribe) == word);
    assert!(std::mem::size_of::<LivingDeathV1>() == 2 * word);
};

/// Adds the bounded inherent head cash-out to the ordinary living-death observer.
#[repr(C)]
pub struct LivingDeathV2 {
    pub base: LivingDeathV1,
    /// Only the current death observer's victim can be queried. False for a
    /// non-mob; true outputs zero or one complete inherent head stack.
    pub charged_creeper_head: unsafe extern "C" fn(EntityRef, Sink) -> bool,
}

const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(offset_of!(LivingDeathV2, charged_creeper_head) == size_of::<LivingDeathV1>());
    assert!(size_of::<LivingDeathV2>() == size_of::<LivingDeathV1>() + size_of::<usize>());
};

/// Observe ordinary block spawners immediately before their native server tick.
pub const SPAWNER_TICKS: &str = "moddedmc:spawner_ticks";
/// A synchronous pre-tick observer of a loaded ordinary block spawner.
pub type SpawnerTickObserver = unsafe extern "C" fn(WorldRef, Pos);

/// Optional v1 table for ordinary block spawner tick observation.
#[repr(C)]
pub struct SpawnerTicksV1 {
    /// Size of this interface table in bytes.
    pub size: usize,
    /// Subscribe once during staged registration; callbacks may run concurrently.
    pub subscribe: unsafe extern "C" fn(Reg, SpawnerTickObserver) -> i32,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(SpawnerTicksV1, subscribe) == word);
    assert!(std::mem::size_of::<SpawnerTicksV1>() == 2 * word);
};

pub const WORLDGEN_STRUCTURE_TERRAIN: &str = "moddedmc:worldgen_structure_terrain";

/// One generated cell inside a piece's horizontal footprint.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct StructureTerrainCell {
    pub state: u32,
    pub air: bool,
    pub replaceable: bool,
    pub water: bool,
    pub lava: bool,
}

/// Read generated terrain and resolve a piece's floor across chunk callbacks.
#[repr(C)]
pub struct WorldgenStructureTerrainV1 {
    pub size: usize,
    pub sample: unsafe extern "C" fn(*mut c_void, Pos, *mut StructureTerrainCell) -> bool,
    pub ocean_floor: unsafe extern "C" fn(*mut c_void, i32, i32) -> i32,
    pub floor: unsafe extern "C" fn(*mut c_void) -> i32,
    pub align_floor: unsafe extern "C" fn(*mut c_void, i32) -> bool,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(size_of::<StructureTerrainCell>() == 8);
    assert!(std::mem::offset_of!(StructureTerrainCell, air) == 4);
    assert!(std::mem::offset_of!(WorldgenStructureTerrainV1, size) == 0);
    assert!(std::mem::offset_of!(WorldgenStructureTerrainV1, sample) == word);
    assert!(std::mem::offset_of!(WorldgenStructureTerrainV1, ocean_floor) == 2 * word);
    assert!(std::mem::offset_of!(WorldgenStructureTerrainV1, floor) == 3 * word);
    assert!(std::mem::offset_of!(WorldgenStructureTerrainV1, align_floor) == 4 * word);
    assert!(size_of::<WorldgenStructureTerrainV1>() == 5 * word);
};

/// Optional direct material query on the same bounded procedural terrain.
#[repr(C)]
pub struct WorldgenStructureTerrainV1Solid {
    pub base: WorldgenStructureTerrainV1,
    /// -1 when unavailable; otherwise the native BlockState material's is_solid.
    pub solid: unsafe extern "C" fn(*mut c_void, Pos) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(WorldgenStructureTerrainV1Solid, base) == 0);
    assert!(
        std::mem::offset_of!(WorldgenStructureTerrainV1Solid, solid)
            == size_of::<WorldgenStructureTerrainV1>()
    );
};

/// Native procedural starts and bounded pieces in datapack structure sets.
pub const WORLDGEN_PROCEDURAL_STRUCTURES: &str = "moddedmc:worldgen_procedural_structures";

/// Borrowed context for a procedural structure's start search.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProceduralStructureStart {
    pub seed: u64,
    pub chunk_x: i32,
    pub chunk_z: i32,
    pub bottom_y: i32,
    pub top_y: i32,
    pub sea_level: i32,
    pub tag: u64,
}

/// Bounds and copied payload of one procedural piece placement.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProceduralStructurePiece {
    pub seed: u64,
    pub bounds: [Pos; 2],
    pub chunk_bounds: [Pos; 2],
    pub tag: u64,
    pub payload: Str,
}

pub type FindProceduralStructureFn =
    unsafe extern "C" fn(*mut c_void, ProceduralStructureStart, *mut Pos) -> bool;
pub type PlaceProceduralStructureFn = unsafe extern "C" fn(*mut c_void, ProceduralStructurePiece);

/// Registration, discovery and placement of native structures.
#[repr(C)]
pub struct WorldgenProceduralStructuresV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(
        Reg,
        Str,
        u64,
        FindProceduralStructureFn,
        PlaceProceduralStructureFn,
    ) -> i32,
    pub start_biome: unsafe extern "C" fn(*mut c_void, Pos) -> Str,
    pub start_ocean_floor: unsafe extern "C" fn(*mut c_void, i32, i32) -> i32,
    pub start_next_int: unsafe extern "C" fn(*mut c_void, i32) -> i32,
    pub add_piece: unsafe extern "C" fn(*mut c_void, Pos, Pos, Str) -> bool,
    pub read: unsafe extern "C" fn(*mut c_void, Pos) -> u32,
    pub replace: unsafe extern "C" fn(*mut c_void, Pos, u32, u32) -> bool,
    pub has_fluid: unsafe extern "C" fn(*mut c_void, Pos) -> bool,
    pub next_int: unsafe extern "C" fn(*mut c_void, i32) -> i32,
}

/// Procedural structure callbacks with chunk biome-section writes.
#[repr(C)]
pub struct WorldgenProceduralStructuresV1BiomeSections {
    pub base: WorldgenProceduralStructuresV1,
    /// Fill chunk biome sections intersecting this inclusive absolute block Y range.
    pub fill_biome_sections: unsafe extern "C" fn(*mut c_void, i32, i32, Str) -> bool,
}

/// Place initialized block entities and draw loot seeds from the piece stream.
#[repr(C)]
pub struct WorldgenProceduralStructuresV2 {
    pub base: WorldgenProceduralStructuresV1BiomeSections,
    pub replace_with_block_entity: unsafe extern "C" fn(*mut c_void, Pos, u32, u32, Str) -> bool,
    pub next_i64: unsafe extern "C" fn(*mut c_void) -> i64,
}

const _: () = {
    let base = size_of::<WorldgenProceduralStructuresV1BiomeSections>();
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(WorldgenProceduralStructuresV2, base) == 0);
    assert!(
        std::mem::offset_of!(WorldgenProceduralStructuresV2, replace_with_block_entity) == base
    );
    assert!(std::mem::offset_of!(WorldgenProceduralStructuresV2, next_i64) == base + word);
    assert!(size_of::<WorldgenProceduralStructuresV2>() == base + 2 * word);
};

const _: () = {
    assert!(std::mem::offset_of!(WorldgenProceduralStructuresV1BiomeSections, base) == 0);
    assert!(
        std::mem::offset_of!(
            WorldgenProceduralStructuresV1BiomeSections,
            fill_biome_sections
        ) == std::mem::size_of::<WorldgenProceduralStructuresV1>()
    );
};

/// Opt-in native structure floors prepared from immutable, bounded pre-Features terrain.
pub const WORLDGEN_PREPARED_FLOORS: &str = "moddedmc:worldgen_prepared_floors";

/// Borrowed inputs to a read-only procedural structure floor plan.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProceduralFloorContext {
    pub seed: u64,
    pub bounds: [Pos; 2],
    pub tag: u64,
    pub payload: Str,
}

/// Resolve absolute floor Y, or return i32::MIN to skip the whole piece.
pub type PrepareProceduralFloorFn =
    unsafe extern "C" fn(*mut c_void, ProceduralFloorContext) -> i32;

/// Preparatory structure callbacks without the authority to write any chunk.
#[repr(C)]
pub struct WorldgenPreparedFloorsV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(
        Reg,
        Str,
        u64,
        FindProceduralStructureFn,
        PlaceProceduralStructureFn,
        PrepareProceduralFloorFn,
    ) -> i32,
    pub add_piece: unsafe extern "C" fn(*mut c_void, Pos, Pos, i32, i32, u16, Str) -> bool,
    pub sample: unsafe extern "C" fn(*mut c_void, Pos, *mut StructureTerrainCell) -> bool,
    pub ocean_floor: unsafe extern "C" fn(*mut c_void, i32, i32) -> i32,
    pub next_int: unsafe extern "C" fn(*mut c_void, i32) -> i32,
    pub register_raw_terrain: unsafe extern "C" fn(
        Reg,
        Str,
        u64,
        FindProceduralStructureFn,
        PlaceProceduralStructureFn,
    ) -> i32,
    pub add_piece_after_raw:
        unsafe extern "C" fn(*mut c_void, Pos, Pos, i32, i32, u16, Str, Str) -> bool,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(WorldgenPreparedFloorsV1, size) == 0);
    assert!(std::mem::offset_of!(WorldgenPreparedFloorsV1, register) == word);
    assert!(std::mem::offset_of!(WorldgenPreparedFloorsV1, add_piece) == 2 * word);
    assert!(std::mem::offset_of!(WorldgenPreparedFloorsV1, sample) == 3 * word);
    assert!(std::mem::offset_of!(WorldgenPreparedFloorsV1, ocean_floor) == 4 * word);
    assert!(std::mem::offset_of!(WorldgenPreparedFloorsV1, next_int) == 5 * word);
    assert!(std::mem::offset_of!(WorldgenPreparedFloorsV1, register_raw_terrain) == 6 * word);
    assert!(std::mem::offset_of!(WorldgenPreparedFloorsV1, add_piece_after_raw) == 7 * word);
    assert!(size_of::<WorldgenPreparedFloorsV1>() == 8 * word);
};

/// Seeded chests in local coordinates of newly generated structure pieces.
pub const WORLDGEN_PIECE_CHESTS: &str = "moddedmc:worldgen_piece_chests";

/// Place declared chests after terrain alignment and before piece construction.
#[repr(C)]
pub struct WorldgenPieceChestsV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(reg: Reg, piece: Str, local: Pos, loot_table: Str) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(WorldgenPieceChestsV1, size) == 0);
    assert!(std::mem::offset_of!(WorldgenPieceChestsV1, register) == size_of::<usize>());
    assert!(size_of::<WorldgenPieceChestsV1>() == 2 * size_of::<usize>());
};

/// State-only substitutions during natural generation of a named structure.
pub const WORLDGEN_STRUCTURE_REPLACEMENTS: &str = "moddedmc:worldgen_structure_replacements";

#[repr(C)]
pub struct WorldgenStructureReplacementsV1 {
    pub size: usize,
    /// All identifiers are namespaced. Empty properties match all source
    /// states; otherwise comma-separated key=value pairs constrain the match.
    /// Compatible source properties are transferred to the target default.
    pub register: unsafe extern "C" fn(
        reg: Reg,
        structure: Str,
        source: Str,
        properties: Str,
        target: Str,
    ) -> i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct WorldgenSource {
    pub world_seed: u64,
    pub seed: u64,
    pub chunk_x: i32,
    pub chunk_z: i32,
    pub bottom_y: i32,
    pub top_y: i32,
    pub tag: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct WorldgenPlacement {
    pub source: WorldgenSource,
    pub anchor: Pos,
    pub target_seed: u64,
    pub chunk_x: i32,
    pub chunk_z: i32,
}

/// Produce at most capacity anchor positions in the source chunk; the return
/// count must not exceed capacity. Source selection must be pure and deterministic.
pub type WorldgenSourcesFn = unsafe extern "C" fn(WorldgenSource, *mut Pos, usize) -> usize;
/// Region is an exclusive borrow for this callback, not a WorldRef.
pub type WorldgenGenerateFn = unsafe extern "C" fn(*mut c_void, WorldgenPlacement);

#[repr(C)]
pub struct WorldgenFeatureDefinition {
    pub id: Str,
    pub dimensions: *const Str,
    pub dimension_count: usize,
    pub biomes: *const Str,
    pub biome_count: usize,
    pub tag: u64,
    pub order: i32,
    pub radius: u16,
    pub step: u8,
    /// Bit 0: sample noise biome at the top of the dimension. Bit 1: reject
    /// anchors above the base noise surface. Other bits must be zero.
    pub flags: u8,
    pub sources: WorldgenSourcesFn,
    pub generate: WorldgenGenerateFn,
}

#[repr(C)]
pub struct WorldgenFeaturesV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, *const WorldgenFeatureDefinition) -> i32,
    /// Unavailable (including outside the bounded generation region): UNLOADED_STATE.
    pub read: unsafe extern "C" fn(*mut c_void, Pos) -> u32,
    /// Exact-state replacement in the fresh target chunk within the anchor radius.
    pub replace: unsafe extern "C" fn(*mut c_void, Pos, u32, u32) -> bool,
    /// Post-carver WORLD_SURFACE_WG height (exclusive), or i32::MIN if unavailable.
    pub surface_height: unsafe extern "C" fn(*mut c_void, i32, i32) -> i32,
}

#[repr(C)]
pub struct WorldgenFeaturesV1Pools {
    pub base: WorldgenFeaturesV1,
    /// Frozen post-carver ocean-floor height, exclusive.
    pub ocean_floor_height: unsafe extern "C" fn(*mut c_void, i32, i32) -> i32,
    /// Append a rigid legacy template to an existing jigsaw pool.
    pub add_pool_template: unsafe extern "C" fn(Reg, Str, Str, u32, bool) -> i32,
}

pub type WorldgenPoolPlacement = unsafe extern "C" fn(Pos, u64) -> bool;

#[repr(C)]
pub struct WorldgenFeaturesV1FilteredPools {
    pub base: WorldgenFeaturesV1Pools,
    pub add_filtered_pool_template:
        unsafe extern "C" fn(Reg, Str, Str, u32, bool, u64, WorldgenPoolPlacement) -> i32,
}

/// Live terrain queries for native feature placement.
#[repr(C)]
pub struct WorldgenFeaturesV1Terrain {
    pub base: WorldgenFeaturesV1FilteredPools,
    /// Exclusive motion-blocking height of an available generation column.
    pub motion_blocking_height: unsafe extern "C" fn(*mut c_void, i32, i32) -> i32,
    /// The terrain-generation biome identifier at an available block.
    pub biome_at: unsafe extern "C" fn(*mut c_void, Pos, Sink) -> bool,
}

/// Noise-biome lookup independent of generation chunk availability.
#[repr(C)]
pub struct WorldgenFeaturesV1Generator {
    pub base: WorldgenFeaturesV1Terrain,
    pub noise_biome_at: unsafe extern "C" fn(*mut std::ffi::c_void, Pos, Sink) -> bool,
}

const _: () = {
    assert!(
        std::mem::offset_of!(WorldgenFeaturesV1Terrain, motion_blocking_height)
            == std::mem::size_of::<WorldgenFeaturesV1FilteredPools>()
    );
    assert!(
        std::mem::offset_of!(WorldgenFeaturesV1Terrain, biome_at)
            == std::mem::size_of::<WorldgenFeaturesV1FilteredPools>()
                + std::mem::size_of::<usize>()
    );
    assert!(
        std::mem::offset_of!(WorldgenFeaturesV1Generator, noise_biome_at)
            == std::mem::size_of::<WorldgenFeaturesV1Terrain>()
    );
};

/// Named loot rolls at the exact position of a borrowed entity.
pub const ENTITY_LOOT: &str = "moddedmc:entity_loot";

/// Roll live-world loot without spawning items or consuming a tool.
#[repr(C)]
pub struct EntityLootV1 {
    pub size: usize,
    /// Only use the entity for its world and position.
    pub roll_at: unsafe extern "C" fn(EntityRef, Str, Sink) -> bool,
    /// Supply the entity, optional named-root tool NBT, and finite luck.
    pub roll_gift: unsafe extern "C" fn(EntityRef, Str, Str, f32, Sink) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(EntityLootV1, size) == 0);
    assert!(std::mem::offset_of!(EntityLootV1, roll_at) == word);
    assert!(std::mem::offset_of!(EntityLootV1, roll_gift) == 2 * word);
    assert!(std::mem::size_of::<EntityLootV1>() == 3 * word);
};

/// Generate a container's loot using the active world's datapacks and player context.
pub const CONTAINER_LOOT: &str = "moddedmc:container_loot";

#[repr(C)]
pub struct ContainerLootV1 {
    pub size: usize,
    /// Emit only occupied slots, using their zero-based index and serialized ItemStack NBT.
    /// Unknown loot tables, invalid sizes, or a player in another world fail the entire call.
    pub generate: unsafe extern "C" fn(WorldRef, PlayerRef, Str, i64, Pos, usize, Sink) -> bool,
    /// Register a callback supplying independent pools for each named loot table.
    pub register_pools: unsafe extern "C" fn(Reg, LootPoolsFn) -> i32,
    /// Register a pool supplier receiving the actual loot roll's tool and luck.
    pub register_context_pools: unsafe extern "C" fn(Reg, LootContextPoolsFn) -> i32,
    /// Resolve the default block state associated with an item, or UNLOADED_STATE.
    pub item_block_state: unsafe extern "C" fn(Str) -> u32,
    /// Select an integer property on an explicit state, returning the maximum valid value.
    pub integer_state: unsafe extern "C" fn(u32, Str, i32, *mut i32) -> u32,
    /// Roll an explicit block state without placing or breaking a block; tool is saved stack NBT.
    pub roll_block: unsafe extern "C" fn(WorldRef, Pos, u32, Str, i64, Sink) -> bool,
    /// Roll a named table for an unspawned entity of the given type and damage type.
    pub roll_entity: unsafe extern "C" fn(WorldRef, Pos, Str, Str, Str, i64, Sink) -> bool,
    /// Register additive references to native loot tables; the sink key is
    /// 1 to inherit parent modifiers, 0 for raw post-generation additions.
    pub register_tables: unsafe extern "C" fn(Reg, LootAppendTablesFn) -> i32,
    /// Add a weighted entry to an existing pool, using its zero-based index.
    pub register_weighted_entry: unsafe extern "C" fn(Reg, LootWeightedEntry) -> i32,
    /// Query the active loot catalog without rolling. -1 is invalid/unavailable, 0 absent, 1 present.
    pub table_exists: unsafe extern "C" fn(WorldRef, Str) -> i32,
    /// Copy the active loot table IDs in lexicographic order.
    pub table_ids: unsafe extern "C" fn(WorldRef, Sink) -> bool,
    /// Test saved container lock data against the live player's main-hand stack.
    pub unlocks: unsafe extern "C" fn(EntityRef, Str) -> bool,
    /// Return the first generated stack before inventory-slot distribution.
    pub first_stack: unsafe extern "C" fn(WorldRef, PlayerRef, Str, i64, Pos, Sink) -> bool,
    /// Register a post-roll transform for an exact namespaced loot table.
    pub register_result_transform: unsafe extern "C" fn(Reg, Str, LootResultTransformFn) -> i32,
    /// Roll a named table with world and luck, without an actor, position or tool.
    pub roll_with_luck: unsafe extern "C" fn(WorldRef, Str, f32, i64, Sink) -> bool,
    /// Supply additive pools for entity loot rolls, including the direct damage weapon.
    pub register_entity_pools: unsafe extern "C" fn(Reg, LootEntityPoolsFn) -> i32,
    /// Propose the original distributed inventory with a position, but no player or luck.
    pub generate_ambient: unsafe extern "C" fn(WorldRef, Str, i64, Pos, usize, Sink) -> bool,
}

pub const MAX_LOOT_RESULT_STACKS: usize = 256;
pub const MAX_LOOT_RESULT_BYTES: usize = 1024 * 1024;

/// Borrowed for a single synchronous transform. Stacks contain complete saved stack NBT.
#[repr(C)]
pub struct LootResultContext {
    pub table: Str,
    pub stacks: *const Str,
    pub len: usize,
    pub rng: *mut c_void,
    pub next_f32: unsafe extern "C" fn(*mut c_void) -> f32,
    /// A nonpositive bound returns 0 without drawing.
    pub next_bounded_i32: unsafe extern "C" fn(*mut c_void, i32) -> i32,
}

/// Return false to keep the current result. True replaces it with the stacks written to
/// the sink at consecutive zero-based indices. True with no writes clears the result.
pub type LootResultTransformFn = unsafe extern "C" fn(*const LootResultContext, Sink) -> bool;

pub type LootAppendTablesFn = unsafe extern "C" fn(Str, Sink);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LootWeightedEntry {
    pub table: Str,
    pub id: Str,
    pub pool: u32,
    pub weight: i32,
    pub quality: i32,
    pub min_count: u32,
    pub max_count: u32,
    /// True for a nested loot table reference (count must be 1..=1).
    pub table_reference: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LootPoolSink {
    pub ctx: *mut std::ffi::c_void,
    pub put: unsafe extern "C" fn(*mut std::ffi::c_void, Str, u32, f64),
}
pub type LootPoolsFn = unsafe extern "C" fn(Str, LootPoolSink);

/// Borrowed for the synchronous pool callback only. Empty tool fields mean no tool;
/// an empty NBT field can also mean its serialization exceeded MAX_STACK_BYTES.
#[repr(C)]
pub struct LootPoolContext {
    pub tool_id: Str,
    pub tool_nbt: Str,
    pub silk_touch: i32,
    pub fortune: i32,
    pub luck: f32,
}
pub type LootContextPoolsFn = unsafe extern "C" fn(Str, *const LootPoolContext, LootPoolSink);

/// Borrowed for a synchronous entity loot callback. The weapon is the direct
/// damage source's weapon, not the currently held item of its owner.
#[repr(C)]
pub struct LootEntityContext {
    pub entity_type: Str,
    pub weapon_nbt: Str,
    pub fortune: i32,
}
pub type LootEntityPoolsFn = unsafe extern "C" fn(Str, *const LootEntityContext, LootPoolSink);

pub const CONTAINER_CONVERSION: &str = "moddedmc:container_conversion";
/// Native entity containers whose immutable source is reserved by a mod.
pub const PRIVATE_CONTAINERS: &str = "moddedmc:private_containers";
pub const PRIVATE_ITEM_FRAMES: &str = "moddedmc:private_item_frames";
pub const PRIVATE_CART: u32 = 1;
pub const PRIVATE_FRAME: u32 = 2;
pub const PRIVATE_PROPOSE: u32 = 0;
pub const PRIVATE_USE: u32 = 1;
pub const PRIVATE_DAMAGE: u32 = 2;
pub const PRIVATE_VIEW: u32 = 3;
pub const PRIVATE_TICK: u32 = 4;
pub const PRIVATE_BREAK: u32 = 5;
pub const PRIVATE_END_SHIP: u32 = 6;
pub const PRIVATE_SELF_SUPPORT: u32 = 7;

#[repr(C)]
pub struct PrivateContainerEvent {
    pub world: WorldRef,
    pub entity: EntityRef,
    pub player: EntityRef,
    pub uuid: [u8; 16],
    pub entity_id: i32,
    pub family: u32,
    pub phase: u32,
    pub structure: bool,
    pub held_item: bool,
    pub sneaking: bool,
    /// Canonical named-root source NBT (LootTable/LootTableSeed or Item).
    pub nbt: Str,
    pub damage_type: Str,
}

/// Propose: accept ownership. Use: permit frame rotation (cart consumes
/// interaction). Damage: permit native destruction. View: show reference item.
pub type PrivateContainerCallback = unsafe extern "C" fn(*const PrivateContainerEvent) -> bool;

#[repr(C)]
pub struct PrivateContainersV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, PrivateContainerCallback) -> i32,
    /// Read the unchanged private source of a borrowed live entity owned by
    /// this namespace. Sink key is its family.
    pub inspect: unsafe extern "C" fn(EntityRef, Str, Sink) -> bool,
    /// Publish a private frame claim and its exact outputs in one durable
    /// decision, guarded by the live reserved source and its saved identity.
    pub claim_drops: unsafe extern "C" fn(
        EntityRef,
        Str,
        Str,
        *const Str,
        usize,
        *const OutputArchiveEdit,
    ) -> bool,
}

/// Optional append-only private cart creation operation.
#[repr(C)]
pub struct PrivateContainersV1Spawn {
    pub base: PrivateContainersV1,
    /// Create and reserve a native chest minecart before it becomes visible.
    pub spawn_cart: unsafe extern "C" fn(WorldRef, Pos, f32, Str, Str, i64) -> bool,
}

/// Optional settlement for native cart inventory and the exact saved entity.
#[repr(C)]
pub struct PrivateContainersV1Lifecycle {
    pub base: PrivateContainersV1Spawn,
    /// Mode 0 keeps the private cart; 1 removes it; 2 leaves an empty vanilla cart.
    /// Mode 3 removes it and emits the ordinary vehicle item if entity drops are enabled.
    pub settle_cart: unsafe extern "C" fn(
        EntityRef,
        Str,
        Str,
        u32,
        *const Str,
        usize,
        *const OutputArchiveEdit,
    ) -> bool,
}

/// Optional structure-marker handling for native private container providers.
#[repr(C)]
pub struct PrivateContainersV1Markers {
    pub base: PrivateContainersV1Lifecycle,
    /// A present provider can give the generated End-ship marker a vanilla
    /// deferred chest table. An empty table marks the frame for admission.
    pub end_ship_elytra: unsafe extern "C" fn(Reg, Str) -> i32,
}

/// Publish a native frame with its one-item private reference already reserved.
#[repr(C)]
pub struct PrivateItemFramesV1 {
    pub size: usize,
    pub spawn: unsafe extern "C" fn(WorldRef, Pos, u8, Str, Str) -> bool,
}

#[test]
fn private_item_frames_v1_layout() {
    assert_eq!(std::mem::offset_of!(PrivateItemFramesV1, size), 0);
    assert_eq!(std::mem::offset_of!(PrivateItemFramesV1, spawn), 8);
    assert_eq!(std::mem::size_of::<PrivateItemFramesV1>(), 16);
}

pub const CONVERSION_PASS: i32 = 0;
pub const CONVERSION_DEFER: i32 = 1;
pub const CONVERSION_REPLACE: i32 = 2;

#[repr(C)]
pub struct ConversionCandidate {
    pub world: WorldRef,
    pub position: Pos,
    pub state: u32,
    pub nbt: Str,
}
/// The first non-pass proposal wins. For replacement, emit one NBT value
/// through the sink using the destination runtime state ID as its key.
pub type ContainerConversionFn = unsafe extern "C" fn(*const ConversionCandidate, Sink) -> i32;

#[repr(C)]
pub struct ContainerConversionV1 {
    pub size: usize,
    pub register: unsafe extern "C" fn(Reg, ContainerConversionFn) -> i32,
    /// Whether untouched single trapped/copper chests, barrels and shulkers
    /// are eligible for the same guarded conversion.
    pub extended_families: unsafe extern "C" fn() -> bool,
    /// Register with configuration that permits conversion outside the world border.
    /// All 25 surrounding chunks, including the source chunk, must be loaded.
    pub register_ignoring_world_border: unsafe extern "C" fn(Reg, ContainerConversionFn) -> i32,
    /// Queue loaded ticking chunks in a square radius, or the whole world for radius -1.
    /// Returns the number queued, or -1 for an invalid request.
    pub queue_loaded: unsafe extern "C" fn(WorldRef, Pos, i32) -> i32,
    /// Explicit conversion of populated containers with no outstanding inventory handles.
    /// Null bounds select loaded chunks in the dimension; otherwise pass two ordered corners.
    /// Returns the number replaced, or -1 for an invalid request.
    pub convert_populated:
        unsafe extern "C" fn(WorldRef, Str, *const [Pos; 2], ContainerConversionFn) -> i32,
    /// Queue one generated-world conversion job. The callback is static and
    /// may be consulted asynchronously until the server stops.
    pub queue_populated:
        unsafe extern "C" fn(WorldRef, Str, *const [Pos; 2], ContainerConversionFn) -> bool,
}

/// Update an identified player-owned stack after a delayed action.
pub const PLAYER_STACK_DATA: &str = "moddedmc:player_stack_data";

#[repr(C)]
pub struct PlayerStackDataV1 {
    pub size: usize,
    /// Exactly one single-count stack of this item must have the nonempty expected data.
    /// If replace is false, only test ownership. Otherwise atomically replace its mod data.
    pub compare: unsafe extern "C" fn(PlayerRef, Str, Str, Str, bool) -> bool,
    /// Atomically update mod data and an untracked lodestone target. Empty dimension clears it.
    pub compare_lodestone: unsafe extern "C" fn(PlayerRef, Str, Str, Str, Str, Pos) -> bool,
}

/// Appended to `PlayerStackDataV1`; check `size` before use.
#[repr(C)]
pub struct PlayerStackDataV2 {
    pub base: PlayerStackDataV1,
    /// `compare_lodestone` that also takes this many levels in the same step. A failed
    /// comparison, too few levels or lock contention changes neither the stack nor the levels.
    /// Creative players pay nothing.
    pub compare_lodestone_debit:
        unsafe extern "C" fn(PlayerRef, Str, Str, Str, Str, Pos, u8) -> bool,
}

pub const PLAYER_EXPERIENCE: &str = "moddedmc:player_experience";

/// Direct spendable XP balance; distinct from XP orb pickup and level charges.
#[repr(C)]
pub struct PlayerExperienceV1 {
    pub size: usize,
    /// Current total spendable points, or -1 when unavailable.
    pub balance: unsafe extern "C" fn(PlayerRef) -> i32,
    /// Apply exactly delta points if the current balance equals expected. False
    /// leaves the balance unchanged. No creative exemption or Mending.
    pub compare: unsafe extern "C" fn(PlayerRef, i32, i32) -> bool,
}

/// Append-only live point exchange with a fallible second participant.
#[repr(C)]
pub struct PlayerExperienceV2 {
    pub base: PlayerExperienceV1,
    pub compare_with: unsafe extern "C" fn(
        PlayerRef,
        i32,
        i32,
        *mut c_void,
        unsafe extern "C" fn(*mut c_void) -> bool,
    ) -> bool,
}

/// Append-only durable exchange with a registered saved-data archive.
#[repr(C)]
pub struct PlayerExperienceV3 {
    pub base: PlayerExperienceV2,
    /// Compare the total spendable points and replace them with an exact
    /// nonnegative total, jointly committing the archive preimage/replacement.
    pub compare_archive:
        unsafe extern "C" fn(PlayerRef, i32, i32, *const OutputArchiveEdit) -> bool,
}

/// Append-only synchronous Mending-aware award. No physical XP orbs.
#[repr(C)]
pub struct PlayerExperienceV4 {
    pub base: PlayerExperienceV3,
    /// Repair eligible equipped items at two durability per point, charging
    /// max(1, repaired / 2) for each repair; give the player the remaining points.
    /// Negative amounts and unavailable transactions fail without mutation.
    pub award: unsafe extern "C" fn(PlayerRef, i32) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(PlayerExperienceV3, base) == 0);
    assert!(
        std::mem::offset_of!(PlayerExperienceV3, compare_archive)
            == size_of::<PlayerExperienceV2>()
    );
    assert!(
        size_of::<PlayerExperienceV3>() == size_of::<PlayerExperienceV2>() + size_of::<usize>()
    );
    assert!(std::mem::offset_of!(PlayerExperienceV4, base) == 0);
    assert!(std::mem::offset_of!(PlayerExperienceV4, award) == size_of::<PlayerExperienceV3>());
    assert!(
        size_of::<PlayerExperienceV4>() == size_of::<PlayerExperienceV3>() + size_of::<usize>()
    );
};

#[repr(C)]
pub struct WorldgenStructuresV1 {
    pub size: usize,
    pub structures: unsafe extern "C" fn(WorldRef, Sink) -> bool,
    /// Each entry's key is a placement index and value is a little-endian i32 spacing.
    /// Zero spacing identifies a concentric ring placement.
    pub placements: unsafe extern "C" fn(WorldRef, Str, Sink) -> bool,
    /// Convert a sample chunk to its placement's potential start chunk.
    pub spread_candidate: unsafe extern "C" fn(WorldRef, u32, i32, i32, *mut Pos) -> bool,
    /// 1 = ready, 2 = pending, -1 = unavailable. Sink values are two little-endian i32s.
    pub ring_chunks: unsafe extern "C" fn(WorldRef, u32, Sink) -> i32,
    /// 1 = found, 0 = absent, 2 = pending, -1 = unavailable.
    /// Coordinates are start chunk coordinates; out receives the locate block position.
    pub structure_start: unsafe extern "C" fn(WorldRef, u32, Str, i32, i32, *mut Pos) -> i32,
}

#[repr(C)]
pub struct ServicesV1 {
    pub size: usize,
    /// Stage a service owned by this mod; published only if its registration succeeds.
    /// The table pointer and bytes must remain immutable until the server exits.
    pub publish:
        unsafe extern "C" fn(reg: Reg, name: Str, version: u32, table: *const c_void) -> i32,
}

pub const PLAYER_SWING: &str = "moddedmc:player_swing";

/// Native main-hand or off-hand animation for a borrowed player.
#[repr(C)]
pub struct PlayerSwingV1 {
    pub size: usize,
    pub swing: unsafe extern "C" fn(PlayerRef, bool) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(PlayerSwingV1, size) == 0);
    assert!(std::mem::offset_of!(PlayerSwingV1, swing) == word);
    assert!(std::mem::size_of::<PlayerSwingV1>() == 2 * word);
};

/// Semantic client key actions, independent of any particular mod.
pub const PLAYER_ACTIONS: &str = "moddedmc:player_actions";
pub const ACTION_PRESSED: u8 = 1;
pub const ACTION_HELD: u8 = 2;
pub const ACTION_RELEASED: u8 = 4;
pub type PlayerActionCallback = unsafe extern "C" fn(WorldRef, EntityRef, Str, u8);
pub type TargetActionCallback = unsafe extern "C" fn(WorldRef, EntityRef, EntityRef, Str, u8);
pub type MountedPointerCallback = unsafe extern "C" fn(WorldRef, EntityRef, Str, f32, f32, i8);
/// kind/inventory are zero for a player inventory slot; otherwise they identify
/// the current registered managed view. u32::MAX means no hovered slot.
pub type InventoryHoverCallback =
    unsafe extern "C" fn(WorldRef, EntityRef, Str, u64, u64, u32, Str);

#[repr(C)]
pub struct PlayerActionsV1 {
    pub size: usize,
    pub add: unsafe extern "C" fn(Reg, Str, Str, Str, u8, PlayerActionCallback) -> i32,
    /// Subscribe to a host-defined mounted input; the id includes the direction for double taps.
    pub subscribe: unsafe extern "C" fn(Reg, Str, u8, PlayerActionCallback) -> i32,
    /// Register a key action requiring a server-validated entity target.
    pub add_target: unsafe extern "C" fn(Reg, Str, Str, Str, u8, TargetActionCallback) -> i32,
    /// Register a regular binding with an optional pointer-capable mounted-view lease.
    pub add_mounted_pointer: unsafe extern "C" fn(
        Reg,
        Str,
        Str,
        Str,
        u8,
        PlayerActionCallback,
        MountedPointerCallback,
    ) -> i32,
}

/// Player action bindings with authenticated inventory hover input.
#[repr(C)]
pub struct PlayerActionsV2 {
    pub base: PlayerActionsV1,
    /// A normal binding that also receives authenticated inventory hover input.
    pub add_hover: unsafe extern "C" fn(
        Reg,
        Str,
        Str,
        Str,
        u8,
        PlayerActionCallback,
        InventoryHoverCallback,
    ) -> i32,
}

pub const SECONDARY_BLOCK_USE: &str = "moddedmc:secondary_block_use";

/// Dispatch a native block interaction from the active validated use ray.
#[repr(C)]
pub struct SecondaryBlockUseV1 {
    pub size: usize,
    pub use_at: unsafe extern "C" fn(WorldRef, EntityRef, Pos, u32, bool) -> bool,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(SecondaryBlockUseV1, size) == 0);
    assert!(std::mem::offset_of!(SecondaryBlockUseV1, use_at) == word);
    assert!(size_of::<SecondaryBlockUseV1>() == 2 * word);
};

pub const PLAYER_HAND_WEAR: &str = "moddedmc:player_hand_wear";

/// Apply native durability wear to a player's matching live hand stack.
#[repr(C)]
pub struct PlayerHandWearV1 {
    pub size: usize,
    pub damage: unsafe extern "C" fn(EntityRef, bool, Str, u32) -> bool,
}

const _: () = {
    let word = size_of::<usize>();
    assert!(std::mem::offset_of!(PlayerHandWearV1, size) == 0);
    assert!(std::mem::offset_of!(PlayerHandWearV1, damage) == word);
    assert!(size_of::<PlayerHandWearV1>() == 2 * word);
};

/// Hooks for items a player wears or holds.
pub const EQUIPMENT: &str = "moddedmc:equipment";

/// A player wearing `item` in a head, chest, legs or feet slot is about to take damage.
/// `armor` holds the item ids in those four slots, in that order (`minecraft:air` when empty).
/// Returns the damage to take; a negative value cancels the hit.
pub type WornHurtFn = unsafe extern "C" fn(
    world: WorldRef,
    item: Str,
    wearer: EntityRef,
    armor: *const [Str; 4],
    damage_type: Str,
    amount: f32,
    fall_distance: f32,
) -> f32;

/// A player holding `item` in the main hand is about to deal direct melee damage to `target`,
/// before the target's defenses. Returns the damage to deal.
pub type WeaponHitFn = unsafe extern "C" fn(
    world: WorldRef,
    item: Str,
    attacker: EntityRef,
    target: EntityRef,
    damage_type: Str,
    amount: f32,
) -> f32;

/// A successful direct melee hit on a living target, including lethal hits.
pub type SuccessfulWeaponHitFn = unsafe extern "C" fn(
    world: WorldRef,
    item: Str,
    attacker: EntityRef,
    target: EntityRef,
    damage_dealt: f32,
);

pub const MELEE_WEAR_SURVIVING: u8 = 0;
pub const MELEE_WEAR_BROKEN: u8 = 1;
pub const MELEE_WEAR_UNAVAILABLE: u8 = 2;
pub const MELEE_WEAR_LEGACY_REGION: u8 = 3;

/// An accepted living hit: direct post-wear, or legacy multipart pre-wear.
/// A surviving stack is the committed or verified untouched canonical stack.
/// All other outcomes lend empty bytes. The snapshot is read-only.
pub type SuccessfulWeaponWearFn = unsafe extern "C" fn(
    world: WorldRef,
    item: Str,
    attacker: EntityRef,
    target: EntityRef,
    damage_dealt: f32,
    outcome: u8,
    surviving_stack: Str,
);

/// A living entity is blocking with the registered item when damage arrives.
/// Attacker is nullable; direct reports whether cause and direct source coincide.
/// Return additional durability damage for the active item, before native blocking.
pub type BlockingHurtFn = unsafe extern "C" fn(
    world: WorldRef,
    item: Str,
    blocker: EntityRef,
    attacker: EntityRef,
    direct: bool,
    damage_type: Str,
    amount: f32,
) -> i32;

#[repr(C)]
pub struct EquipmentV1 {
    pub size: usize,
    /// Call `callback` when a player wearing this mod's `item` is hurt.
    pub on_worn_hurt: unsafe extern "C" fn(reg: Reg, item: Str, callback: WornHurtFn) -> i32,
    /// Call `callback` when a player holding this mod's `item` hits an entity.
    pub on_weapon_hit: unsafe extern "C" fn(reg: Reg, item: Str, callback: WeaponHitFn) -> i32,
    /// Read a player's head, chest, legs and feet item IDs, newline-separated in sink key 0.
    /// Empty slots are minecraft:air; false for a non-player or invalid handle.
    pub worn_armor: unsafe extern "C" fn(player: EntityRef, out: Sink) -> bool,
    /// Observe a successful direct melee hit with this mod's item.
    pub on_successful_weapon_hit:
        unsafe extern "C" fn(reg: Reg, item: Str, callback: SuccessfulWeaponHitFn) -> i32,
    /// Read any living entity's head, chest, legs and feet, using the worn_armor sink format.
    pub living_armor: unsafe extern "C" fn(entity: EntityRef, out: Sink) -> bool,
    /// Native preferred equipment slot index (0 main hand, 1 feet, 2 legs,
    /// 3 chest, 4 head, 5 offhand, 6 body, 7 saddle); -1 for invalid stacks.
    pub stack_slot: unsafe extern "C" fn(stack: Str) -> i32,
    /// Effective enchantment prevents armor removal: 1 yes, 0 no, -1 invalid.
    pub stack_prevents_armor_change: unsafe extern "C" fn(stack: Str) -> i32,
    /// Namespaced item ID in a living entity's main hand (true) or offhand (false).
    /// False for an empty hand, invalid handle or nonliving entity.
    pub living_held_item:
        unsafe extern "C" fn(entity: EntityRef, main_hand: bool, out: Sink) -> bool,
    /// The same hand as canonical Java named-root stack NBT.
    pub living_held_stack:
        unsafe extern "C" fn(entity: EntityRef, main_hand: bool, out: Sink) -> bool,
    /// Write a non-player equipment slot from saved stack NBT, or clear it with empty bytes.
    /// `suppress_drop` sets the slot's native drop chance to zero for mod-owned inventory.
    pub set_living_equipment:
        unsafe extern "C" fn(entity: EntityRef, slot: i32, stack: Str, suppress_drop: bool) -> bool,
    /// Start using a non-player's held item. Zero selects the native use duration.
    pub start_living_use:
        unsafe extern "C" fn(entity: EntityRef, main_hand: bool, ticks: i32) -> bool,
    /// Stop a non-player's active use without releasing or consuming the item.
    pub stop_living_use: unsafe extern "C" fn(entity: EntityRef) -> bool,
    /// Animate a non-player's main hand (true) or offhand (false).
    pub swing_living_arm: unsafe extern "C" fn(entity: EntityRef, main_hand: bool) -> bool,
    /// -1 for invalid/nonliving, 0 for idle, 1 for main hand, 2 for offhand, plus 4 if blocking.
    pub living_use_state: unsafe extern "C" fn(entity: EntityRef) -> i32,
    /// Observe default equipment population for new mobs of a vanilla type.
    pub on_spawn_equipment: unsafe extern "C" fn(Reg, Str, SpawnEquipmentFn) -> i32,
    /// Roll the selected loot table with the mob and its position as selector context.
    /// Return the first nonempty saved stack at sink key 0.
    pub roll_spawn_equipment: unsafe extern "C" fn(WorldRef, EntityRef, Str, Sink) -> bool,
    /// Register a callback for fresh spawns of one vanilla mob type.
    pub on_vanilla_spawn: unsafe extern "C" fn(Reg, Str, VanillaSpawnFn) -> i32,
    /// Read active-hand flags, timers and dominant arm from a live living entity.
    pub living_use_details: unsafe extern "C" fn(EntityRef, *mut LivingUseDetails) -> bool,
    /// Register for an owned blocking item or an owned defending mob.
    pub on_blocking_hit: unsafe extern "C" fn(Reg, Str, bool, BlockingHitFn) -> i32,
    /// Native zero-partial-tick attack strength, or -1 for an invalid player.
    pub attack_strength: unsafe extern "C" fn(EntityRef) -> f64,
    /// Apply native armor and magic mitigation without armor wear or health loss,
    /// consuming absorption. Return NaN for an invalid request; otherwise write
    /// the remaining absorption to `absorption_after` and return remaining damage.
    pub damage_after_absorb: unsafe extern "C" fn(EntityRef, EntityRef, Str, f32, *mut f32) -> f32,
    /// Observe incoming damage while the registered item is used to block.
    pub on_blocking_hurt: unsafe extern "C" fn(Reg, Str, BlockingHurtFn) -> i32,
    /// Incoming damage caused by a living entity holding the registered main-hand item.
    pub on_causing_weapon_hurt: unsafe extern "C" fn(Reg, Str, WeaponHitFn) -> i32,
    /// Set the registered item's maximum native blocking duration in ticks.
    pub blocking_use_duration: unsafe extern "C" fn(Reg, Str, i32) -> i32,
    /// Attack the first living target under the player view, before a block.
    pub player_attack_aimed: unsafe extern "C" fn(EntityRef, f32) -> bool,
    /// Query a stack's cooldown with -1; otherwise replace its cooldown in ticks.
    pub player_stack_cooldown: unsafe extern "C" fn(EntityRef, u32, i32) -> bool,
    /// Damage a player's live shield-capable active hand using native item wear.
    pub damage_active_shield: unsafe extern "C" fn(EntityRef, u32) -> bool,
    /// Select whether an owned item drops when a mob dies.
    pub on_death_drop: unsafe extern "C" fn(Reg, Str, EquipmentDropFn) -> i32,
    /// Native regional difficulty at a mob's position, or -1 for an invalid mob.
    pub regional_difficulty: unsafe extern "C" fn(EntityRef) -> f32,
    /// Register a block callback that can request a separate, source-less hit.
    pub on_blocking_hit_with_damage: unsafe extern "C" fn(Reg, Str, BlockingHitWithDamageFn) -> i32,
    /// Register a pure chance rule for an owned item dropped on mob death.
    pub on_equipment_drop: unsafe extern "C" fn(Reg, Str, EquipmentDropChanceFn) -> i32,
    /// Observe an owned item retained by a converting mob.
    pub on_equipment_conversion: unsafe extern "C" fn(Reg, Str, EquipmentConversionFn) -> i32,
    /// Carry over a named maximum-health modifier and the source health fraction.
    pub inherit_max_health: unsafe extern "C" fn(EntityRef, EntityRef, Str) -> bool,
    /// End a player's active shield use and start its native cooldown.
    pub disable_active_shield: unsafe extern "C" fn(EntityRef, u32) -> bool,
    /// Trigger the held item's consume criterion and optionally award its native use stat.
    pub record_held_item_use: unsafe extern "C" fn(EntityRef, Str, bool) -> bool,
    /// Treat feet equipment with this true custom-data byte as powder-snow boots.
    pub powder_snow_boot_marker: unsafe extern "C" fn(Reg, Str) -> i32,
    /// Add a pure player-profile admission rule for an owned item's armor slots.
    /// Ordinary native equipment checks still apply. No profile means no player.
    pub on_player_equipment_admission:
        unsafe extern "C" fn(Reg, Str, PlayerEquipmentAdmissionFn) -> i32,
    /// Read a live player's or mob's real nonempty equipped stack as canonical NBT.
    pub living_slot_stack: unsafe extern "C" fn(EntityRef, i32, Sink) -> bool,
    /// Apply native durability only to the same four-slot armor stack the caller observed.
    pub wear_armor_slot: unsafe extern "C" fn(EntityRef, i32, Str, u32) -> bool,
    /// Observe direct post-wear or the original accepted multipart pre-wear phase.
    pub on_successful_weapon_wear: unsafe extern "C" fn(Reg, Str, SuccessfulWeaponWearFn) -> i32,
}

/// Borrowed profile name, UUID, exact stack NBT and stable equipment slot index.
/// A missing player is represented by an empty name and null UUID pointer.
pub type PlayerEquipmentAdmissionFn = unsafe extern "C" fn(Str, *const [u8; 16], Str, i32) -> bool;

/// Return -1 to use native drop rules, 0 to suppress and 1 to drop intact.
pub type EquipmentDropFn = unsafe extern "C" fn(Str, i32, bool, u32, SpawnRandom) -> i32;
pub type EquipmentDropChanceFn = unsafe extern "C" fn(Str, bool, u32) -> f32;
pub type EquipmentConversionFn = unsafe extern "C" fn(WorldRef, EntityRef, EntityRef, Str);

pub type BlockingHitFn = unsafe extern "C" fn(*const BlockingHit, *mut BlockingResolution);

pub type BlockingHitWithDamageFn =
    unsafe extern "C" fn(*const BlockingHit, *mut BlockingResolutionWithDamage);

/// An admitted blocking decision and an optional separate hit on the defender.
#[repr(C)]
pub struct BlockingResolutionWithDamage {
    pub block: BlockingResolution,
    /// Static registry key. Ignored when secondary_amount is zero.
    pub secondary_type: Str,
    pub secondary_amount: f32,
}

#[repr(C)]
pub struct BlockingHit {
    pub defender: EntityRef,
    pub attacker: EntityRef,
    pub direct: EntityRef,
    pub item: Str,
    pub damage_type: Str,
    pub incoming: f32,
    pub blocked: f32,
    pub wear: i32,
    pub disable_ticks: i32,
    pub main_hand: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BlockingResolution {
    pub blocked: f32,
    pub wear: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LivingUseDetails {
    /// Same flags as EquipmentV1::living_use_state.
    pub state: i32,
    pub elapsed: i32,
    pub remaining: i32,
    pub left_dominant: bool,
}

pub type SpawnEquipmentFn = unsafe extern "C" fn(WorldRef, EntityRef, f32);

/// Borrowed native RNG. The context is valid only during the spawn callback.
#[repr(C)]
pub struct SpawnRandom {
    pub ctx: *mut c_void,
    pub next_u64: unsafe extern "C" fn(*mut c_void) -> u64,
}

pub type VanillaSpawnFn = unsafe extern "C" fn(WorldRef, EntityRef, u32, SpawnRandom);

/// Stable spawn reasons for the scoped vanilla mob hook.
pub mod vanilla_spawn_reason {
    pub const NATURAL: u32 = 0;
    pub const CHUNK_GENERATION: u32 = 1;
    pub const SPAWNER: u32 = 2;
    pub const STRUCTURE: u32 = 3;
    pub const BREEDING: u32 = 4;
    pub const MOB_SUMMONED: u32 = 5;
    pub const JOCKEY: u32 = 6;
    pub const EVENT: u32 = 7;
    pub const CONVERSION: u32 = 8;
    pub const REINFORCEMENT: u32 = 9;
    pub const TRIGGERED: u32 = 10;
    pub const BUCKET: u32 = 11;
    pub const SPAWN_ITEM_USE: u32 = 12;
    pub const COMMAND: u32 = 13;
    pub const DISPENSER: u32 = 14;
    pub const PATROL: u32 = 15;
    pub const TRIAL_SPAWNER: u32 = 16;
    pub const LOAD: u32 = 17;
    pub const DIMENSION_TRAVEL: u32 = 18;
}

pub const BLOCK_ENTITY_PRESENTATION: &str = "moddedmc:block_entity_presentation";

#[repr(C)]
pub struct BlockEntityPresentationV1 {
    pub size: usize,
    /// Publish a public visual JSON object (up to 4096 bytes) for a live mod block entity.
    /// The mod chooses its maximum viewing distance in blocks (1â€“128). Empty bytes clear it.
    pub publish: unsafe extern "C" fn(WorldRef, Pos, u16, Str) -> bool,
}

/// Resolve a borrowed viewer to the identity used by a mod's presentation.
pub type PresentationViewer = unsafe extern "C" fn(EntityRef, u8, *mut [u8; 16]) -> bool;

/// Publish block entity presentations with variants chosen by viewer eligibility.
#[repr(C)]
pub struct BlockEntityPresentationV1Variants {
    pub base: BlockEntityPresentationV1,
    /// Select alternate JSON for the resolved audience. The identity list stays on the host.
    pub publish_variants: unsafe extern "C" fn(
        WorldRef,
        Pos,
        u16,
        Str,
        Str,
        *const [u8; 16],
        usize,
        u8,
        PresentationViewer,
    ) -> bool,
    /// Send transient visual JSON for this live block entity to one viewer in the same world.
    pub send_viewer: unsafe extern "C" fn(WorldRef, Pos, EntityRef, Str) -> bool,
}

pub const TEXT_LOCALIZATION: &str = "moddedmc:text_localization";
pub const MAX_COMPONENT_JSON: usize = 16 * 1024;
pub const MAX_LOCALIZED_TEXT: usize = 64 * 1024;

#[repr(C)]
pub struct TextLocalizationV1 {
    pub size: usize,
    /// Resolve bounded component JSON to plain en_us UTF-8. On success emit
    /// exactly one value at key zero, including empty text. On failure emit none.
    pub resolve: unsafe extern "C" fn(Str, Sink) -> bool,
}

pub const STACK_TEXT: &str = "moddedmc:stack_text";

/// Server-localized stack names, optionally including visible enchantments and lore.
#[repr(C)]
pub struct StackTextV1 {
    pub size: usize,
    pub resolve: unsafe extern "C" fn(Str, bool, Sink) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(StackTextV1, size) == 0);
    assert!(std::mem::offset_of!(StackTextV1, resolve) == word);
    assert!(std::mem::size_of::<StackTextV1>() == 2 * word);
};

pub const MANAGED_RECIPE_TRANSFER: &str = "moddedmc:managed_recipe_transfer";

/// One cell of the server's fixed crafting layout, borrowed for the callback.
#[repr(C)]
pub struct ManagedRecipeCell {
    pub alternatives: *const Str,
    pub count: usize,
}

pub type ManagedRecipeTransferFn =
    unsafe extern "C" fn(WorldRef, PlayerRef, u64, Str, *const [ManagedRecipeCell; 9]);

/// Attach a server-resolved crafting recipe callback to the current managed menu.
#[repr(C)]
pub struct ManagedRecipeTransferV1 {
    pub size: usize,
    pub attach: unsafe extern "C" fn(PlayerRef, u64, u64, ManagedRecipeTransferFn) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(ManagedRecipeCell, alternatives) == 0);
    assert!(std::mem::offset_of!(ManagedRecipeCell, count) == word);
    assert!(std::mem::size_of::<ManagedRecipeCell>() == 2 * word);
    assert!(std::mem::offset_of!(ManagedRecipeTransferV1, size) == 0);
    assert!(std::mem::offset_of!(ManagedRecipeTransferV1, attach) == word);
    assert!(std::mem::size_of::<ManagedRecipeTransferV1>() == 2 * word);
};

pub const NATIVE_SCREEN_SEARCH: &str = "moddedmc:native_screen_search";
pub type NativeScreenSearchFn = unsafe extern "C" fn(WorldRef, PlayerRef, u64, Str);

/// Live search on an open managed inventory, preserving its native slot handlers.
#[repr(C)]
pub struct NativeScreenSearchV1 {
    pub size: usize,
    pub attach: unsafe extern "C" fn(PlayerRef, u64, u64, u16, Str, NativeScreenSearchFn) -> bool,
}

const _: () = {
    let word = std::mem::size_of::<usize>();
    assert!(std::mem::offset_of!(NativeScreenSearchV1, size) == 0);
    assert!(std::mem::offset_of!(NativeScreenSearchV1, attach) == word);
    assert!(std::mem::size_of::<NativeScreenSearchV1>() == 2 * word);
};

/// The V1 search field is unchanged; V2 may additionally enable physical wheel input on this catalogue.
#[repr(C)]
pub struct NativeScreenSearchV2 {
    pub v1: NativeScreenSearchV1,
    pub register_catalogue_wheel: unsafe extern "C" fn(Reg, u64) -> i32,
    pub enable_catalogue_wheel: unsafe extern "C" fn(PlayerRef, u64, u64) -> bool,
}

/// V3 can enroll the current view's actual result rows for carried-item insertion.
#[repr(C)]
pub struct NativeScreenSearchV3 {
    pub v2: NativeScreenSearchV2,
    pub register_catalogue_insert: unsafe extern "C" fn(Reg, u64) -> i32,
    pub enable_catalogue_insert: unsafe extern "C" fn(PlayerRef, u64, u64, u64) -> bool,
}

/// V4 enrolls a subset of the existing physical result rows for a read-only crafting preview.
#[repr(C)]
pub struct NativeScreenSearchV4 {
    pub v3: NativeScreenSearchV3,
    pub register_catalogue_preview: unsafe extern "C" fn(Reg, u64) -> i32,
    pub enable_catalogue_preview: unsafe extern "C" fn(PlayerRef, u64, u64, u64) -> bool,
}

/// Authentic live managed context, not a client-supplied position or owner.
pub type NativeScreenPhysicalSearchFn = unsafe extern "C" fn(WorldRef, PlayerRef, Str, Str);

/// V5 searches existing physical cargo slots without replacing the current screen.
#[repr(C)]
pub struct NativeScreenSearchV5 {
    pub v4: NativeScreenSearchV4,
    /// Nonzero mask of searchable physical slots, followed by the UTF-16 input limit.
    pub attach_physical: unsafe extern "C" fn(
        PlayerRef,
        u64,
        u64,
        u64,
        u16,
        Str,
        NativeScreenPhysicalSearchFn,
    ) -> bool,
}

pub const NATIVE_SCREEN_SLOT_STYLE: &str = "moddedmc:native_screen_slot_style";

/// Style only read-only samples in the current managed view. Native gestures
/// must be a subset of the view's already enabled ghost-click slots.
#[repr(C)]
pub struct NativeScreenSlotStyleV1 {
    pub size: usize,
    pub attach: unsafe extern "C" fn(PlayerRef, u64, u64, u64, u64) -> bool,
}

pub const NATIVE_SCREEN_TEXT: &str = "moddedmc:native_screen_text";
pub type NativeScreenTextFn = unsafe extern "C" fn(WorldRef, Str, Str);

/// Attach a text input to an existing managed native screen.
#[repr(C)]
pub struct NativeScreenTextV1 {
    pub size: usize,
    /// Attach one text input to an existing managed presentation token.
    pub attach: unsafe extern "C" fn(PlayerRef, u64, u64, u64, Str, NativeScreenTextFn) -> bool,
}

/// Recalculate only the displayed draft; returning true acknowledges the edit.
pub type NativeScreenPreviewFn = unsafe extern "C" fn(WorldRef, Str, Str) -> bool;

/// The v1 explicit submit and optional acknowledged, read-only live draft on the same screen.
#[repr(C)]
pub struct NativeScreenTextV2 {
    pub v1: NativeScreenTextV1,
    pub preview_available: unsafe extern "C" fn(PlayerRef) -> bool,
    pub attach_preview:
        unsafe extern "C" fn(PlayerRef, u64, u64, u64, Str, u8, NativeScreenPreviewFn) -> bool,
}

pub const NATIVE_SCREEN: &str = "moddedmc:native_screen";

/// Placement and role of a slot in an existing managed menu.
#[repr(C)]
pub struct NativeScreenSlot {
    pub index: u8,
    pub role: u8,
    pub x: u16,
    pub y: u16,
}

/// Companion layout for the slots of an open managed menu.
#[repr(C)]
pub struct NativeScreenLayout {
    pub width: u16,
    pub height: u16,
    /// Player inventory X, Y and hotbar Y.
    pub inventory: [u16; 3],
    pub slots: *const NativeScreenSlot,
    pub count: usize,
}

/// Status text, progress and disabled controls for the current view.
#[repr(C)]
pub struct NativeScreenState {
    pub text: Str,
    /// -1 hides the progress bar, 0..=100 shows a percentage.
    pub progress: i16,
    pub disabled_controls: u64,
}

/// Attach and update companion presentation for an open managed menu.
#[repr(C)]
pub struct NativeScreenV1 {
    pub size: usize,
    /// Returns the installed presentation token, or zero on failure.
    pub show: unsafe extern "C" fn(
        PlayerRef,
        u64,
        u64,
        *const NativeScreenLayout,
        *const NativeScreenState,
    ) -> u64,
    /// Requires the token returned by `show` for the current presentation.
    pub update: unsafe extern "C" fn(PlayerRef, u64, u64, u64, *const NativeScreenState) -> bool,
    /// Whether this connection advertised the managed screen channel.
    pub available: unsafe extern "C" fn(PlayerRef) -> bool,
    /// Copy the active managed view's opening context and return its token.
    pub context: unsafe extern "C" fn(PlayerRef, u64, u64, Sink) -> u64,
}

/// Unscaled destination and atlas rectangles for a managed screen background.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ScreenTextureRegion {
    pub x: u16,
    pub y: u16,
    pub u: u16,
    pub v: u16,
    pub width: u16,
    pub height: u16,
}

/// Borrowed resource-pack texture and bounded screen regions for a managed inventory.
#[repr(C)]
pub struct NativeScreenTexture {
    pub resource: Str,
    pub width: u16,
    pub height: u16,
    pub status_y: u16,
    pub regions: *const ScreenTextureRegion,
    pub count: usize,
}

/// Managed inventory screen interface with optional texture presentation.
#[repr(C)]
pub struct NativeScreenV2 {
    pub v1: NativeScreenV1,
    pub show_textured: unsafe extern "C" fn(
        PlayerRef,
        u64,
        u64,
        *const NativeScreenLayout,
        *const NativeScreenState,
        *const NativeScreenTexture,
    ) -> u64,
}

/// Screen-local diagram. Each root uses zero as parent; child indices are
/// one-based references to a preceding node. Counts are display only.
#[repr(C)]
pub struct ScreenTreeNode {
    pub parent: u16,
    pub stack: Str,
    pub needed: u64,
    pub available: u64,
    pub to_craft: u64,
    pub missing: u64,
}

/// Optional read-only tree attachment to an existing managed presentation.
/// Empty clears the graph. It has no input, inventory or action callback.
#[repr(C)]
pub struct NativeScreenV3 {
    pub v2: NativeScreenV2,
    pub tree_available: unsafe extern "C" fn(PlayerRef) -> bool,
    pub tree: unsafe extern "C" fn(PlayerRef, u64, u64, u64, *const ScreenTreeNode, usize) -> bool,
}

pub const MAX_SCREEN_TREE_NODES: usize = 2048;

pub const CLIENT_PRESENTATION: &str = "moddedmc:client_presentation";

/// Local camera, mob overlay and moving-audio controls.
#[repr(C)]
pub struct ClientPresentationV1 {
    pub size: usize,
    pub set_fov: unsafe extern "C" fn(PlayerRef, f32, u16) -> bool,
    pub set_mob_overlay: unsafe extern "C" fn(WorldRef, EntityRef, Str) -> bool,
    pub update_moving_audio: unsafe extern "C" fn(WorldRef, i32, Str, f32, f32, u32) -> bool,
    /// Publish a short private HUD hint while the player rides this mount.
    pub set_mount_hint: unsafe extern "C" fn(PlayerRef, i32, u16, Str) -> bool,
    /// Lease a private crosshair-side item selection display for the current mount.
    pub set_mount_choices:
        unsafe extern "C" fn(PlayerRef, i32, u16, *const MountChoice, usize) -> bool,
}

/// One mounted item-picker choice, including its display count and selected state.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MountChoice {
    /// Resource pack item-model identifier.
    pub model: Str,
    pub count: u32,
    pub selected: bool,
}

pub const DIMENSION_DESTINATIONS: &str = "moddedmc:dimension_destinations";

/// Read destination metadata and a player's stored personal respawn point.
#[repr(C)]
pub struct DimensionDestinationsV1 {
    pub size: usize,
    pub destination: unsafe extern "C" fn(Str, *mut DimensionDestinationInfo) -> bool,
    pub personal_respawn: unsafe extern "C" fn(PlayerRef, *mut Pos, Sink) -> bool,
}

/// Snapshot of a loaded dimension. Build height and border maxima are exclusive.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DimensionDestinationInfo {
    pub shared_spawn: Pos,
    pub min_y: i32,
    pub max_y: i32,
    /// West, north, east and south in block coordinates.
    pub border: [f64; 4],
}

pub const RECIPE_SELECTION: &str = "moddedmc:recipe_selection";

/// Read the effective recipe identity of the player's active supported menu.
#[repr(C)]
pub struct RecipeSelectionV1 {
    pub size: usize,
    /// Emits the selected recipe ID at key zero; false for no live identified match.
    pub selected_recipe: unsafe extern "C" fn(PlayerRef, Sink) -> bool,
}

pub const CONNECTIONLESS_PLAYER: &str = "moddedmc:connectionless_player";
pub const ACTOR_USE_BLOCK: u8 = 0;
pub const ACTOR_USE_ITEM: u8 = 1;
pub const ACTOR_INTERACT: u8 = 2;
pub const ACTOR_ATTACK: u8 = 3;
pub const ACTOR_PUNCH_BLOCK: u8 = 4;
pub const ACTOR_CANCEL: u8 = 5;
pub const ACTOR_REJECTED: u8 = 1;
pub const ACTOR_PASS: u8 = 2;
pub const ACTOR_APPLIED: u8 = 3;

/// The machine's pose and current main-hand stack. Empty bytes mean empty hand.
#[repr(C)]
pub struct ConnectionlessPlayerAction {
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub hand: Str,
    pub action: u8,
    pub face: u8,
    pub target_block: Pos,
    pub cursor: [f32; 3],
    pub target_entity: i32,
    pub mining_ticks: u32,
}

/// Detached survival action context. No world entity, chunk tickets or player save.
#[repr(C)]
pub struct ConnectionlessPlayerV1 {
    pub size: usize,
    /// Returns an opaque owned handle, or zero on failure.
    pub create: unsafe extern "C" fn(WorldRef, *const [u8; 16], Str) -> u64,
    pub release: unsafe extern "C" fn(u64),
    /// Returns zero before dispatch if invalid/busy. On dispatch, emits hand
    /// (key zero, including empty), followed by overflow stacks at positive
    /// keys, and writes captured native XP. The caller persists all outputs.
    pub perform: unsafe extern "C" fn(
        WorldRef,
        u64,
        *const ConnectionlessPlayerAction,
        Sink,
        *mut u64,
    ) -> u8,
}
