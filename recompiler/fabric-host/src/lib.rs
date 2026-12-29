//! A moddedMC mod (stable ABI) around one Fabric mod that `TeaVM` compiled to C
//! (recompiler/README.md). The Java side (recompiler/fabric-shim) calls the `mmc_*` functions
//! below through `@Import`; we call its `@Export`s. Strings cross as UTF-8 (pointer, length).
//! Player handle 0 is the console; positive handles identify a player for one call only.
//!
//! `TeaVM`'s runtime is single-threaded, so every entry into Java holds [`JAVA`]. The `mmc_*`
//! callbacks run on the same thread inside that call and read its context from [`CALL`].

use std::{
    cell::RefCell,
    sync::{
        Mutex, OnceLock, PoisonError,
        atomic::{AtomicI32, Ordering},
    },
};

use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Player, RegistrationError, Registry,
    commands::{self, Argument, Branch, Node},
    mobs::Mobs,
};

#[cfg(teavm)]
unsafe extern "C" {
    /// TeaVM's `main`, renamed at compile time: heap, class init, then `ModRuntime.main`.
    fn teavm_main(argc: i32, argv: *const *const u8) -> i32;
    fn mmc_run_command(player: i32, input: *const u8, len: i32) -> i32;
}

// Built without a TeaVM object (plain workspace builds): nothing to run.
#[cfg(not(teavm))]
const unsafe fn teavm_main(_: i32, _: *const *const u8) -> i32 {
    -1
}
#[cfg(not(teavm))]
const unsafe fn mmc_run_command(_: i32, _: *const u8, _: i32) -> i32 {
    0
}

/// Serializes every call into the Java runtime.
static JAVA: Mutex<()> = Mutex::new(());
/// Fabric's `config/`: the parent of this mod's own data folder.
static CONFIG_DIR: OnceLock<String> = OnceLock::new();
/// Never reuse a handle, even after the command that created it has ended.
static NEXT_PLAYER_HANDLE: AtomicI32 = AtomicI32::new(1);
/// Reads player UUIDs; `None` when the host lacks the mobs interface.
static MOBS: OnceLock<Option<Mobs>> = OnceLock::new();

/// What the `mmc_*` callbacks may touch during one call into Java. Everything in it is valid
/// only while that call runs; [`enter`] clears it afterwards.
#[derive(Default)]
struct Call {
    registry: Option<*mut Registry<'static>>,
    /// Set when the host rejected a command during `registry`'s registration.
    registration_failed: bool,
    command: Option<*const Command<'static>>,
    player: Option<(i32, Player<'static>)>,
}

thread_local! {
    static CALL: RefCell<Call> = RefCell::new(Call::default());
}

/// Runs `java` with `call` installed, holding the runtime lock.
fn enter<R>(call: Call, java: impl FnOnce() -> R) -> R {
    let _java = JAVA.lock().unwrap_or_else(PoisonError::into_inner);
    CALL.set(call);
    let result = java();
    CALL.set(Call::default());
    result
}

/// # Safety
/// `ptr` must point to `len` readable bytes; `TeaVM` passes a live byte array.
unsafe fn read(ptr: *const u8, len: i32) -> String {
    // SAFETY: the caller's contract.
    let bytes = unsafe { std::slice::from_raw_parts(ptr, usize::try_from(len).unwrap_or(0)) };
    String::from_utf8_lossy(bytes).into_owned()
}

fn next_player_handle(next: &AtomicI32) -> Option<i32> {
    next.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .ok()
}

fn resolve_player<T>(entry: Option<(i32, T)>, handle: i32) -> Option<T> {
    entry
        .filter(|(current, _)| *current == handle)
        .map(|(_, player)| player)
}

fn player(handle: i32) -> Option<Player<'static>> {
    CALL.with_borrow(|call| resolve_player(call.player, handle))
}

#[unsafe(no_mangle)]
const extern "C" fn mmc_never() -> i32 {
    0
}

// A converted command keeps the same callback tag on its root and optional
// greedy branch. The native Forward executor passes the original full input,
// so the mod's own Brigadier dispatcher remains responsible for the grammar.
const FABRIC_COMMAND_TAG: u64 = 0;

fn fabric_argument_branch(has_arguments: i32) -> Option<Branch<'static>> {
    (has_arguments != 0).then_some(Branch {
        node: Node {
            parent: None,
            name: "arguments",
            argument: Argument::Greedy,
            tag: Some(FABRIC_COMMAND_TAG),
        },
        op_level: 0,
    })
}

fn add_fabric_command(
    registry: &mut Registry<'_>,
    name: &str,
    has_arguments: i32,
) -> Result<(), RegistrationError> {
    let Some(branch) = fabric_argument_branch(has_arguments) else {
        // Preserve the original root-only registration without requiring the
        // typed tree interface for a command which has no tail.
        return registry.add_command(name, "", FABRIC_COMMAND_TAG);
    };
    let commands = commands::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    commands.add_tree(registry, name, "", 0, Some(FABRIC_COMMAND_TAG), &[branch])
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mmc_register_command(name: *const u8, len: i32, has_arguments: i32) {
    // SAFETY: Java passes a live UTF-8 byte array and its length.
    let name = unsafe { read(name, len) };
    let Some(registry) = CALL.with_borrow(|call| call.registry) else {
        moddedmc_api::warn(&format!(
            "fabric-host: command {name} registered after load; ignored"
        ));
        return;
    };
    // SAFETY: set by `register` for exactly the duration of this call.
    if let Err(e) = add_fabric_command(unsafe { &mut *registry }, &name, has_arguments) {
        moddedmc_api::error(&format!("fabric-host: command {name}: {e:?}"));
        CALL.with_borrow_mut(|call| call.registration_failed = true);
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mmc_text(op: i32, handle: i32, buffer: *mut u8, capacity: i32) -> i32 {
    let text = match op {
        1 => player(handle).map(|p| p.name().to_owned()),
        2 => player(handle).map(|p| p.dimension().to_owned()),
        3 => CONFIG_DIR.get().cloned(),
        4 => usize::try_from(handle)
            .ok()
            .and_then(|i| moddedmc_api::dimensions().nth(i))
            .map(str::to_owned),
        5 => player(handle).and_then(player_uuid),
        _ => None,
    };
    let Some(text) = text else {
        return -1;
    };
    let n = text.len().min(usize::try_from(capacity).unwrap_or(0));
    // SAFETY: Java passes a buffer of `capacity` bytes; `n` never exceeds it.
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), buffer, n) };
    i32::try_from(text.len()).unwrap_or(i32::MAX)
}

#[unsafe(no_mangle)]
extern "C" fn mmc_player_num(handle: i32, field: i32) -> f64 {
    player(handle).map_or(0.0, |p| {
        let pos = p.position();
        match field {
            0 => pos.x,
            1 => pos.y,
            2 => pos.z,
            3 => f64::from(pos.yaw),
            4 => f64::from(pos.pitch),
            _ => 0.0,
        }
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mmc_send_message(handle: i32, text: *const u8, len: i32) {
    // SAFETY: Java passes a live UTF-8 byte array and its length.
    let text = unsafe { read(text, len) };
    if handle == 0 {
        if let Some(command) = CALL.with_borrow(|call| call.command) {
            // SAFETY: set by `command` for exactly the duration of this call.
            unsafe { &*command }.reply(&text);
        }
    } else if let Some(p) = player(handle) {
        p.send_message(&text);
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn mmc_teleport(
    handle: i32,
    dimension: *const u8,
    len: i32,
    x: f64,
    y: f64,
    z: f64,
    yaw: f32,
    pitch: f32,
) -> i32 {
    // SAFETY: Java passes a live UTF-8 byte array and its length.
    let dimension = unsafe { read(dimension, len) };
    let Some(p) = player(handle) else {
        return 0;
    };
    if p.teleport(&dimension, x, y, z, Some((yaw, pitch))) {
        1
    } else {
        moddedmc_api::warn(&format!(
            "fabric-host: cannot teleport to unknown world {dimension}"
        ));
        0
    }
}

/// The player's UUID in Java's `UUID.toString` form.
fn player_uuid(player: Player<'_>) -> Option<String> {
    let mobs = (*MOBS.get()?)?;
    let bytes = player
        .with_entity_context(|_, entity| mobs.uuid(entity))
        .flatten()?;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

#[unsafe(no_mangle)]
extern "C" fn mmc_tick_count() -> i32 {
    // Wraps like Java's int tick counter.
    #[expect(clippy::cast_possible_truncation, reason = "wraps like Java's int")]
    let ticks = moddedmc_api::tick_count() as i32;
    ticks
}

#[unsafe(no_mangle)]
extern "C" fn mmc_world_count() -> i32 {
    i32::try_from(moddedmc_api::dimensions().count()).unwrap_or(0)
}

struct FabricMod;

impl Mod for FabricMod {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        // Optional: without them, Java's GameProfile is unsupported rather than wrong.
        // Player::with_entity_context needs the entities and content tables loaded.
        let context =
            moddedmc_api::entities::require().is_ok() && moddedmc_api::content::require().is_ok();
        let _ = MOBS.set(moddedmc_api::mobs::require().ok().filter(|_| context));
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        // A Fabric server always has config/, so mods may write into it without creating it.
        let data = moddedmc_api::data_dir();
        let config = data.parent().unwrap_or(data);
        // Absolute: TeaVM's Files.createDirectories throws on an existing one-level relative path.
        let config = std::path::absolute(config).unwrap_or_else(|_| config.to_path_buf());
        let _ = CONFIG_DIR.set(config.to_string_lossy().replace('\\', "/"));
        // Runs the mod's onInitialize and its command registration callbacks.
        let call = Call {
            registry: Some(std::ptr::from_mut(registry).cast()),
            ..Call::default()
        };
        let (status, failed) = enter(call, || {
            // SAFETY: called once, under the runtime lock; TeaVM's main ignores argv when argc is 0.
            let status = unsafe { teavm_main(0, std::ptr::null()) };
            (status, CALL.with_borrow(|call| call.registration_failed))
        });
        if status != 0 {
            moddedmc_api::error(&format!("fabric-host: Java runtime exited with {status}"));
            Err(RegistrationError::InvalidDefinition)
        } else if failed {
            Err(RegistrationError::InvalidDefinition)
        } else {
            Ok(())
        }
    }

    fn command(&self, _tag: u64, command: Command<'_>) -> i32 {
        let handle = if command.player.is_some() {
            let Some(handle) = next_player_handle(&NEXT_PLAYER_HANDLE) else {
                command.reply("Fabric player handles exhausted; restart the server.");
                return 0;
            };
            handle
        } else {
            0
        };
        let call = Call {
            command: Some(std::ptr::from_ref(&command).cast()),
            // SAFETY: lifetime erasure only; `enter` clears `CALL` before `command` is dropped.
            player: command.player.map(|p| {
                (handle, unsafe {
                    std::mem::transmute::<Player<'_>, Player<'static>>(p)
                })
            }),
            ..Call::default()
        };
        let input = command.input;
        let len = i32::try_from(input.len()).unwrap_or(0);
        // SAFETY: `input` outlives the call; the runtime lock is held by `enter`.
        enter(call, || unsafe {
            mmc_run_command(handle, input.as_ptr(), len)
        })
    }
}

moddedmc_api::export_mod!(FabricMod, id = env!("MODDEDMC_MOD_ID"));

#[cfg(test)]
mod command_tests {
    use super::*;

    #[test]
    fn root_only_command_keeps_legacy_callback_without_a_tail() {
        assert!(fabric_argument_branch(0).is_none());
        assert_eq!(FABRIC_COMMAND_TAG, 0);
    }

    #[test]
    fn command_with_children_gets_one_greedy_branch_and_the_same_callback() {
        for has_arguments in [1, -1] {
            let branch = fabric_argument_branch(has_arguments).expect("greedy command branch");
            assert!(branch.node.parent.is_none());
            assert_eq!(branch.node.name, "arguments");
            assert!(matches!(branch.node.argument, Argument::Greedy));
            assert_eq!(branch.node.tag, Some(FABRIC_COMMAND_TAG));
            assert_eq!(branch.op_level, 0);
        }
    }
}
