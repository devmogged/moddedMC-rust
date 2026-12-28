//! Loads mods from the server's `mods/` folder and implements the host side of the stable mod
//! ABI (`api/src/abi.rs`, docs/MOD-ABI.md).
//!
//! - `<name>.mmc`: a zip with `mod.json` and one library per platform (`windows-x86_64.dll`, ...).
//!   The library for this platform is extracted to `mods/.cache/` and loaded. A `data/` folder
//!   in the zip (recipes, loot tables, tags, ...) is extracted beside it and loads as a built-in
//!   datapack named `mod/<id>`. An `assets/` folder (models, textures) goes into the resource
//!   pack the server sends to players.
//! - `<name>.jar`: a Fabric mod. It is converted once by `recompiler/build-mod.ps1` into
//!   `mods/.cache/<name>-<hash>.<ext>` and loaded from there.
//! - A bare `.dll`/`.so`/`.dylib`: loaded as is (handy while developing a mod).

use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::abi::{
    ABI_SYMBOL, ABI_VERSION, BlockCall, ENTRY_SYMBOL, HostApi, ID_SYMBOL, MenuButton, ModApi,
    PlayerRef, Pos, Reg, Sink, Str, TickEntry, code, level,
};
use pumpkin_core::{
    command::{
        argument_builder::{ArgumentBuilder, command},
        context::CommandContext,
        node::{CommandExecutor, CommandExecutorResult, detached::CommandDetachedNode},
    },
    entity::{EntityBase, player::Player},
    server::Server,
    world::World,
};
use pumpkin_protocol::java::client::dialog::{ActionButton, Dialog, DialogAction, DialogBody};
use pumpkin_util::{
    math::{position::BlockPos, vector3::Vector3},
    text::TextComponent,
};

use crate::Staging;

mod package_cache;
use package_cache::{
    convert, inspect_packages, jar_stems, live_cache_names, load_package_keys, prepare_packages,
    prune_cache,
};

pub static SERVER: OnceLock<Arc<Server>> = OnceLock::new();

const EXT: &str = std::env::consts::DLL_EXTENSION;
const PACKAGE_LOG_TARGET: &str = module_path!();

/// A loaded mod. Its library is never unloaded: it lives until the process exits.
#[derive(Clone, Copy)]
pub struct Native {
    pub api: &'static ModApi,
    pub id: &'static str,
    pub pre_world: bool,
}

thread_local! {
    static PRE_WORLD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn request_pre_world() {
    PRE_WORLD.set(true);
}

pub static PACKAGED_MODS: OnceLock<HashSet<String>> = OnceLock::new();

fn register_resources(id: &str, resources: crate::mmc_archive::PackageResources) {
    match resources {
        crate::mmc_archive::PackageResources::Dir(dir) => {
            let has_data = dir.join("data").is_dir();
            if has_data || dir.join("pack.mcmeta").is_file() {
                match crate::resources::filtered_pack(id, &dir) {
                    Ok(pack) => {
                        pumpkin_core::data::datapack::register_builtin_datapack(
                            format!("mod/{id}"),
                            pack,
                        );
                    }
                    Err(error) => {
                        tracing::error!("moddedmc: {id}: cannot filter packaged datapack: {error}");
                    }
                }
            }
            if has_data || dir.join("assets").is_dir() {
                crate::content_pack::add_asset_root(dir);
            }
        }
        crate::mmc_archive::PackageResources::Archive(archive) => {
            if archive.has_data() {
                match crate::resources::filtered_archive(id, Arc::clone(&archive)) {
                    Ok(pack) => {
                        pumpkin_core::data::datapack::register_builtin_datapack_archive(
                            format!("mod/{id}"),
                            pack,
                        );
                    }
                    Err(error) => {
                        tracing::error!("moddedmc: {id}: cannot filter packaged datapack: {error}");
                    }
                }
            }
            if archive.has_data() || archive.has_assets() {
                crate::content_pack::add_asset_archive(id, archive);
            }
        }
    }
}

/// Loads mods in dependency order. Providers register before their dependents
/// run `Mod::start`, while standalone mods retain their old startup timing.
/// Returns the ids of the mods that loaded.
pub fn load_all(
    dir: &Path,
    mut on_loaded: impl FnMut(Native, bool, Option<&crate::mmc_archive::PackageResources>) -> bool,
) -> HashSet<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return HashSet::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| matches!(ext, "mmc" | "jar") || ext == EXT)
        })
        .collect();
    files.sort();
    let jar_stems = jar_stems(&files);
    let cache = dir.join(".cache");
    let cached_keys = if files
        .iter()
        .any(|p| p.extension().is_some_and(|ext| ext == "mmc"))
    {
        load_package_keys(&cache)
    } else {
        HashMap::new()
    };
    let mut pending = inspect_packages(files, &cached_keys);
    let _ = PACKAGED_MODS.set(
        pending
            .iter()
            .filter_map(|candidate| candidate.id.clone())
            .collect(),
    );
    let providers: HashSet<String> = pending
        .iter()
        .flat_map(|candidate| candidate.dependencies.iter().cloned())
        .collect();
    let mut completed = HashSet::new();
    let mut seen = HashSet::new();
    let mut prepared_packages = prepare_packages(&pending, &cache, &cached_keys);
    prune_cache(&cache, &live_cache_names(&prepared_packages), &jar_stems);
    while !pending.is_empty() {
        let Some(index) = crate::load_order::next_ready(&pending, &completed) else {
            report_unloadable(&pending, &completed);
            break;
        };
        let candidate = pending.remove(index);
        let path = &candidate.path;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let extracted = match ext {
            "mmc" => prepared_packages
                .remove(path)
                .unwrap_or_else(|| Err("package was not prepared".to_owned())),
            "jar" => convert(path, &cache).map(|lib| (lib, None)),
            e if e == EXT => Ok((path.clone(), None)),
            _ => continue,
        };
        // Identity is checked before the mod's entry point runs, so a rejected mod never starts.
        let accept = |id: &str| {
            if seen.contains(id) {
                Err(format!("duplicate mod id {id}"))
            } else if candidate
                .id
                .as_deref()
                .is_some_and(|manifest| manifest != id)
            {
                Err(format!("manifest id disagrees with exported mod id {id}"))
            } else {
                Ok(())
            }
        };
        match extracted.and_then(|(lib, resources)| Ok((load(&lib, accept)?, resources))) {
            Ok((module, resources)) => {
                seen.insert(module.id.to_owned());
                let eager = providers.contains(module.id);
                if !on_loaded(module, eager, resources.as_ref()) {
                    tracing::error!(
                        "moddedmc: {}: registration failed, dependents skipped",
                        module.id
                    );
                    continue;
                }
                // SAFETY: the version string is static in the process-lifetime library.
                let version = unsafe { module.api.version.str() };
                tracing::info!(
                    "moddedmc: loaded {} {version} from {}",
                    module.id,
                    path.display()
                );
                if let Some(resources) = resources {
                    register_resources(module.id, resources);
                }
                completed.insert(module.id.to_owned());
            }
            Err(error) => tracing::error!("moddedmc: {}: {error}", path.display()),
        }
    }
    completed
}

/// Names only the dependencies that did not load, so the admin sees which mod to add or fix.
fn report_unloadable(pending: &[crate::load_order::Candidate], completed: &HashSet<String>) {
    for candidate in pending {
        let blocking: Vec<&str> = candidate
            .dependencies
            .iter()
            .filter(|dependency| !completed.contains(*dependency))
            .map(String::as_str)
            .collect();
        tracing::error!(
            "moddedmc: skipped {}: dependencies missing, failed or cyclic: {}",
            candidate.path.display(),
            blocking.join(", ")
        );
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct CachedPackageKey {
    len: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
    key: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    dependencies: Vec<String>,
}

fn load(path: &Path, accept: impl FnOnce(&str) -> Result<(), String>) -> Result<Native, String> {
    // SAFETY: loading a mod runs its code; mods are trusted like server plugins.
    let library = unsafe { libloading::Library::new(path) }.map_err(|e| e.to_string())?;
    // SAFETY: the symbols have the types the ABI documents.
    let api = unsafe {
        let abi = library
            .get::<*const u32>(ABI_SYMBOL)
            .map_err(|_| "not a moddedMC mod (no MODDEDMC_ABI)".to_owned())?;
        let abi = **abi;
        if abi != ABI_VERSION {
            return Err(format!(
                "built for mod ABI {abi}, this server has {ABI_VERSION}"
            ));
        }
        let id = library
            .get::<*const Str>(ID_SYMBOL)
            .map_err(|_| "not a moddedMC mod (no MODDEDMC_ID)".to_owned())?;
        let id = (**id).str();
        if !crate::valid_mod_id(id) {
            return Err(format!("invalid mod id {id:?}"));
        }
        accept(id)?;
        let entry = library
            .get::<unsafe extern "C" fn(*const HostApi) -> *const ModApi>(ENTRY_SYMBOL)
            .map_err(|_| "not a moddedMC mod (no moddedmc_mod)".to_owned())?;
        PRE_WORLD.set(false);
        let api = entry(Box::leak(Box::new(host_api(id))));
        let pre_world = PRE_WORLD.replace(false);
        validate_mod_api(api)?;
        Native {
            api: &*api,
            id,
            pre_world,
        }
    };
    // Never unloaded: the mod's code and statics must outlive every call into it.
    std::mem::forget(library);
    Ok(api)
}

/// Checks the callback table's header before forming a reference to the complete table.
/// The entry point must return null or a pointer to a readable ABI header.
unsafe fn validate_mod_api(api: *const ModApi) -> Result<(), String> {
    if api.is_null() {
        return Err("the mod refused to start".into());
    }
    if !api.is_aligned() {
        return Err("misaligned mod callback table".into());
    }
    // SAFETY: the caller guarantees a readable header; raw field accesses do not form a
    // reference to the potentially truncated ModApi.
    let (version, size) = unsafe {
        (
            (&raw const (*api).abi_version).read(),
            (&raw const (*api).size).read(),
        )
    };
    if version != ABI_VERSION {
        return Err(format!(
            "mod callback table has ABI {version}, expected {ABI_VERSION}"
        ));
    }
    if size < size_of::<ModApi>() {
        return Err(format!(
            "mod callback table is {size} bytes, expected at least {}",
            size_of::<ModApi>()
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------- host functions

/// The host table handed to one mod.
pub fn host_api(id: &str) -> HostApi {
    let dir = Path::new("config").join(id);
    // Mods used to be Pumpkin plugins with their data in plugins/<id>; keep it.
    let old = Path::new("plugins").join(id);
    if !dir.exists() && old.is_dir() {
        let _ = fs::create_dir_all("config");
        match fs::rename(&old, &dir) {
            Ok(()) => tracing::info!("moddedmc: moved {} to {}", old.display(), dir.display()),
            Err(e) => tracing::warn!("moddedmc: could not move {}: {e}", old.display()),
        }
    }
    let _ = fs::create_dir_all(&dir);
    let dir: &'static str = Box::leak(dir.to_string_lossy().into_owned().into_boxed_str());
    HostApi {
        abi_version: ABI_VERSION,
        size: size_of::<HostApi>(),
        log,
        data_dir: Str::from(dir),
        add_block_entity,
        add_block,
        add_command,
        player_name,
        player_dimension,
        player_position,
        send_message,
        reply,
        give_block,
        teleport,
        show_menu,
        tick_count,
        dimension,
        get_interface: crate::interfaces::get_interface,
        mob_goal_control: &raw const crate::mob_ai::GOAL_CONTROL,
        actor_path_malus: crate::mob_ai::actor_path_malus,
    }
}

/// # Safety
/// `s` is a live borrowed string.
pub unsafe fn text(s: Str) -> String {
    // SAFETY: the caller's contract.
    String::from_utf8_lossy(unsafe { s.bytes() }).into_owned()
}

/// # Safety
/// `p` is null or a player reference the host handed out for the current call.
pub const unsafe fn player<'a>(p: PlayerRef) -> Option<&'a Player> {
    // SAFETY: the caller's contract; the host keeps the `Arc<Player>` alive for the call.
    unsafe { p.0.cast::<Player>().as_ref() }
}

pub fn player_ref(p: &Arc<Player>) -> PlayerRef {
    PlayerRef(Arc::as_ptr(p).cast())
}

unsafe extern "C" fn log(level: u32, message: Str) {
    // SAFETY: borrowed for the call.
    let message = unsafe { text(message) };
    match level {
        level::ERROR => tracing::error!("{message}"),
        level::WARN => tracing::warn!("{message}"),
        _ => tracing::info!("{message}"),
    }
}

/// # Safety
/// `reg` is the `Staging` passed to the current `register` call.
pub const unsafe fn staging<'a>(reg: Reg) -> &'a mut Staging<'a> {
    // SAFETY: the caller's contract.
    unsafe { &mut *reg.cast::<Staging<'a>>() }
}

unsafe extern "C" fn add_block_entity(
    reg: Reg,
    id: Str,
    state_version: u32,
    initial_state: Str,
    tick_interval: u32,
    out_index: *mut u32,
) -> i32 {
    // SAFETY: live registration and borrowed arguments.
    unsafe {
        match staging(reg).add_block_entity(
            text(id),
            state_version,
            initial_state.bytes().to_vec(),
            (tick_interval > 0).then_some(tick_interval),
        ) {
            Ok(index) => {
                if !out_index.is_null() {
                    *out_index = index;
                }
                code::OK
            }
            Err(e) => e,
        }
    }
}

unsafe extern "C" fn add_block(
    reg: Reg,
    id: Str,
    display_name: Str,
    stand_in: Str,
    block_entity: Str,
) -> i32 {
    // SAFETY: live registration and borrowed arguments.
    unsafe {
        staging(reg)
            .add_block(
                text(id),
                text(display_name),
                &text(stand_in),
                &text(block_entity),
            )
            .err()
            .unwrap_or(code::OK)
    }
}

unsafe extern "C" fn add_command(reg: Reg, name: Str, description: Str, tag: u64) -> i32 {
    // SAFETY: borrowed arguments.
    let (name, description) = unsafe { (text(name), text(description)) };
    if name.is_empty() || name.contains(char::is_whitespace) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: live registration.
    unsafe { staging(reg) }
        .commands
        .push((name, description, tag));
    code::OK
}

unsafe extern "C" fn player_name(p: PlayerRef) -> Str {
    // SAFETY: a live player; the name lives as long as it.
    unsafe { player(p) }.map_or(Str::EMPTY, |p| Str::from(p.gameprofile.name.as_str()))
}

unsafe extern "C" fn player_dimension(p: PlayerRef) -> Str {
    // SAFETY: a live player; dimension names are static.
    unsafe { player(p) }.map_or(Str::EMPTY, |p| {
        Str::from(p.world().dimension.minecraft_name)
    })
}

unsafe extern "C" fn player_position(p: PlayerRef, out: *mut [f64; 5]) {
    // SAFETY: a live player.
    let Some(p) = (unsafe { player(p) }) else {
        return;
    };
    let entity = &p.living_entity.entity;
    let pos = entity.pos.load();
    let values = [
        pos.x,
        pos.y,
        pos.z,
        f64::from(entity.yaw.load()),
        f64::from(entity.pitch.load()),
    ];
    if !out.is_null() {
        // SAFETY: the mod passes room for 5 doubles.
        unsafe { *out = values };
    }
}

unsafe extern "C" fn send_message(p: PlayerRef, message: Str, action_bar: bool) {
    // SAFETY: a live player and a borrowed string.
    unsafe {
        if let Some(p) = player(p) {
            p.send_system_message_raw(&TextComponent::text(text(message)), action_bar);
        }
    }
}

unsafe extern "C" fn reply(source: *const c_void, message: Str) {
    // SAFETY: `source` is the live context of the command being run.
    unsafe {
        if let Some(context) = source.cast::<CommandContext<'_>>().as_ref() {
            context
                .source
                .send_message(TextComponent::text(text(message)));
        }
    }
}

unsafe extern "C" fn give_block(p: PlayerRef, block_id: Str) -> bool {
    // SAFETY: a live player and a borrowed string.
    unsafe { player(p) }.is_some_and(|p| crate::give_block(p, &unsafe { text(block_id) }))
}

unsafe extern "C" fn teleport(
    p: PlayerRef,
    dimension: Str,
    x: f64,
    y: f64,
    z: f64,
    yaw: f32,
    pitch: f32,
) -> bool {
    // SAFETY: a live player and a borrowed string.
    let (Some(p), dimension) = (unsafe { player(p) }, unsafe { text(dimension) }) else {
        return false;
    };
    let Some(world) = SERVER.get().and_then(|s| {
        s.worlds
            .load()
            .iter()
            .find(|w| w.dimension.minecraft_name == dimension)
            .cloned()
    }) else {
        return false;
    };
    let keep = |v: f32| (!v.is_nan()).then_some(v);
    p.teleport(Vector3::new(x, y, z), keep(yaw), keep(pitch), world);
    true
}

// This is intentionally a request scope, not a player lookup. References from world scans,
// another concurrent player, or retained from a previous interaction disclose nothing.
pub struct LocaleRequest(*const std::ffi::c_void);

thread_local! {
    static LOCALE_REQUEST: std::cell::Cell<*const std::ffi::c_void> =
        const { std::cell::Cell::new(std::ptr::null()) };
}

impl LocaleRequest {
    fn push(raw: *const std::ffi::c_void) -> Self {
        Self(LOCALE_REQUEST.replace(raw))
    }

    pub fn for_player(player: &Player) -> Self {
        Self::push(std::ptr::from_ref(player).cast())
    }

    pub fn inactive() -> Self {
        Self::push(std::ptr::null())
    }

    fn matches(raw: *const std::ffi::c_void) -> bool {
        !raw.is_null() && LOCALE_REQUEST.get() == raw
    }
}

impl Drop for LocaleRequest {
    fn drop(&mut self) {
        LOCALE_REQUEST.set(self.0);
    }
}

#[cfg(test)]
#[test]
fn player_locale_is_only_readable_for_the_active_scoped_player() {
    let a = 1u8;
    let b = 2u8;
    let a = std::ptr::from_ref(&a).cast();
    let b = std::ptr::from_ref(&b).cast();
    assert!(!LocaleRequest::matches(a));

    let first = LocaleRequest::push(a);
    assert!(LocaleRequest::matches(a));
    assert!(!LocaleRequest::matches(b));
    assert!(!LocaleRequest::matches(std::ptr::null()));

    let inactive = LocaleRequest::inactive();
    assert!(!LocaleRequest::matches(a));
    drop(inactive);
    assert!(LocaleRequest::matches(a));

    let second = LocaleRequest::push(b);
    assert!(LocaleRequest::matches(b));
    assert!(!LocaleRequest::matches(a));
    std::thread::scope(|scope| {
        scope.spawn(|| assert!(LOCALE_REQUEST.get().is_null()));
    });
    drop(second);
    assert!(LocaleRequest::matches(a));
    drop(first);
    assert!(!LocaleRequest::matches(a));
}

pub static PLAYER_LOCALE: moddedmc_api::abi::PlayerLocaleV1 = moddedmc_api::abi::PlayerLocaleV1 {
    size: size_of::<moddedmc_api::abi::PlayerLocaleV1>(),
    read: player_locale,
};

unsafe extern "C" fn player_locale(raw: PlayerRef, out: *mut [u8; 16]) -> u8 {
    if !LocaleRequest::matches(raw.0) {
        return 0;
    }
    // SAFETY: the matching player and fixed-size output are borrowed for this request.
    let (Some(player), Some(out)) = (unsafe { player(raw) }, unsafe { out.as_mut() }) else {
        return 0;
    };
    let Some(key) = moddedmc_api::guide::locale_key(&player.config.load().locale) else {
        return 0;
    };
    let Ok(n) = u8::try_from(key.len()) else {
        return 0;
    };
    out[..usize::from(n)].copy_from_slice(key.as_bytes());
    n
}

pub static MENU_LAYOUT: moddedmc_api::abi::MenuLayoutV1 = moddedmc_api::abi::MenuLayoutV1 {
    size: size_of::<moddedmc_api::abi::MenuLayoutV1>(),
    show: show_menu_layout,
};

unsafe extern "C" fn show_menu_layout(
    p: PlayerRef,
    title: Str,
    body: Str,
    buttons: *const MenuButton,
    count: usize,
    columns: u8,
    width: u16,
) {
    if columns == 0 || !(1..=1024).contains(&width) {
        return;
    }
    // SAFETY: the player and button array are borrowed through the menu call.
    unsafe { show_menu_inner(p, title, body, buttons, count, Some((columns, width))) };
}

unsafe extern "C" fn show_menu(
    p: PlayerRef,
    title: Str,
    body: Str,
    buttons: *const MenuButton,
    count: usize,
) {
    // SAFETY: the player and button array are borrowed through the menu call.
    unsafe { show_menu_inner(p, title, body, buttons, count, None) };
}

unsafe fn show_menu_inner(
    p: PlayerRef,
    title: Str,
    body: Str,
    buttons: *const MenuButton,
    count: usize,
    layout: Option<(u8, u16)>,
) {
    // SAFETY: a live player and `count` borrowed buttons.
    unsafe {
        let Some(p) = player(p) else { return };
        let buttons = if count == 0 || buttons.is_null() {
            &[]
        } else {
            std::slice::from_raw_parts(buttons, count)
        };
        if let Some(marker) = buttons
            .iter()
            .find(|b| text(b.action) == crate::pack_screen::MARKER)
        {
            if crate::pack_screen::show(p, &text(marker.tooltip)) {
                return;
            }
        } else {
            crate::pack_screen::invalidate(p);
        }
        let dialog = Dialog {
            r#type: "minecraft:multi_action".into(),
            title: TextComponent::text(text(title)),
            body: vec![DialogBody::PlainMessage {
                contents: TextComponent::text(text(body)),
            }],
            inputs: vec![],
            buttons: buttons
                .iter()
                .filter(|b| text(b.action) != crate::pack_screen::MARKER)
                .map(|b| ActionButton {
                    text: TextComponent::text(text(b.label)),
                    tooltip: (b.tooltip.len > 0).then(|| TextComponent::text(text(b.tooltip))),
                    width: layout.map(|(_, width)| u32::from(width)),
                    action: DialogAction::Custom {
                        id: text(b.action),
                        payload: None,
                    },
                })
                .collect(),
            links: vec![],
            exit_action: None,
            after_action: Some("pop".into()),
            can_close_with_escape: true,
            external_title: None,
        };
        crate::show_dialog(p, &dialog, layout.map(|(columns, _)| columns));
    }
}

unsafe extern "C" fn tick_count() -> u64 {
    SERVER.get().map_or(0, |s| {
        u64::try_from(s.tick_count.load(std::sync::atomic::Ordering::Relaxed)).unwrap_or(0)
    })
}

pub unsafe extern "C" fn dimension(index: usize) -> Str {
    SERVER
        .get()
        .and_then(|s| {
            s.worlds
                .load()
                .get(index)
                .map(|w| w.dimension.minecraft_name)
        })
        .map_or(Str::EMPTY, Str::from)
}

// ---------------------------------------------------------------- commands

/// Builds a mod's root command node; running it calls the mod's `command`.
pub fn build_command(
    module: Native,
    name: String,
    description: String,
    tag: u64,
) -> CommandDetachedNode {
    command(name, description)
        .executes(Forward { module, tag })
        .into()
}

pub fn install_command(server: &Server, node: &CommandDetachedNode) {
    install_commands(server, std::slice::from_ref(node));
}

pub fn install_commands(server: &Server, nodes: &[CommandDetachedNode]) {
    if nodes.is_empty() {
        return;
    }
    server.command_dispatcher.rcu(|dispatcher| {
        let mut new = (**dispatcher).clone();
        for node in nodes {
            new.register(node.clone());
        }
        Arc::new(new)
    });
}

pub struct Forward {
    pub module: Native,
    pub tag: u64,
}

impl CommandExecutor for Forward {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let player = context.source.as_player();
        let call = moddedmc_api::abi::CommandCall {
            source: std::ptr::from_ref(context).cast(),
            player: player
                .as_ref()
                .map_or(PlayerRef(std::ptr::null()), player_ref),
            input: Str::from(context.input.as_str()),
        };
        // SAFETY: the call borrows `context` and `player`, both alive until it returns.
        Ok(unsafe {
            (self.module.api.command)(self.module.api.instance, self.tag, &raw const call)
        })
    }
}

// ---------------------------------------------------------------- calls into a mod

/// Bytes a mod handed back through a [`Sink`], by key.
pub type Returned = Vec<(u64, Vec<u8>)>;

unsafe extern "C" fn collect(ctx: *mut c_void, key: u64, value: Str) {
    // SAFETY: `ctx` is the `Returned` of the call in progress; `value` is borrowed for this call.
    unsafe { (*ctx.cast::<Returned>()).push((key, value.bytes().to_vec())) };
}

pub fn sink(out: &mut Returned) -> Sink {
    Sink {
        ctx: std::ptr::from_mut(out).cast(),
        put: collect,
    }
}

/// One of a mod's blocks, for use, place and break calls.
pub struct BlockArgs<'a> {
    pub entity_type: usize,
    pub pos: BlockPos,
    pub world: &'a World,
    pub state: &'a [u8],
    pub player: Option<&'a Arc<Player>>,
}

impl BlockArgs<'_> {
    fn call(&self) -> BlockCall {
        BlockCall {
            entity_type: u32::try_from(self.entity_type).unwrap_or(u32::MAX),
            pos: pos(self.pos),
            dimension: Str::from(self.world.dimension.minecraft_name),
            state: Str::new(self.state),
            player: self.player.map_or(PlayerRef(std::ptr::null()), player_ref),
        }
    }
}

pub const fn pos(p: BlockPos) -> Pos {
    Pos {
        x: p.0.x,
        y: p.0.y,
        z: p.0.z,
    }
}

// The mod's functions get its own instance and arguments borrowed for the call; the SDK catches
/// Read-mostly hook list populated during mod registration and snapshotted lock-free
/// when empty or via a zero-allocation `Arc` clone on hot event paths.
pub struct HookList<T> {
    active: AtomicBool,
    entries: RwLock<Option<Arc<[T]>>>,
}

impl<T> Default for HookList<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> HookList<T> {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            entries: RwLock::new(None),
        }
    }

    #[must_use]
    pub fn has_any(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn snapshot(&self) -> Option<Arc<[T]>> {
        if !self.has_any() {
            return None;
        }
        crate::read(&self.entries).clone()
    }
}

impl<T: Clone> HookList<T> {
    pub fn push(&self, item: T) -> bool {
        let mut guard = crate::write(&self.entries);
        let first = guard.is_none();
        let mut next = guard.as_deref().unwrap_or_default().to_vec();
        next.push(item);
        *guard = Some(Arc::from(next));
        self.active.store(true, Ordering::Release);
        first
    }

    pub fn push_if_installed(&self, item: T, install: impl FnOnce() -> bool) -> bool {
        let mut guard = crate::write(&self.entries);
        if guard.is_none() && !install() {
            return false;
        }
        let mut next = guard.as_deref().unwrap_or_default().to_vec();
        next.push(item);
        *guard = Some(Arc::from(next));
        self.active.store(true, Ordering::Release);
        true
    }
}

// panics on the mod's side.
impl Native {
    pub fn register(self, staging: &mut Staging<'_>) -> i32 {
        let reg = std::ptr::from_mut(staging).cast();
        // SAFETY: see above; `reg` is live for the call.
        unsafe { (self.api.register)(self.api.instance, reg) }
    }

    pub fn tick(self, tick: u64, world: &World, entries: &[TickEntry]) -> Returned {
        let mut out = Returned::new();
        let dimension = Str::from(world.dimension.minecraft_name);
        let (ptr, len) = (entries.as_ptr(), entries.len());
        // SAFETY: see above; `entries` and `out` outlive the call.
        unsafe { (self.api.tick)(self.api.instance, tick, dimension, ptr, len, sink(&mut out)) };
        out
    }

    pub fn use_block(self, args: &BlockArgs<'_>) -> Returned {
        let mut out = Returned::new();
        let call = args.call();
        // SAFETY: see above; `call` and `out` outlive the call.
        unsafe { (self.api.use_block)(self.api.instance, &raw const call, sink(&mut out)) };
        out
    }

    pub fn place_block(self, args: &BlockArgs<'_>) -> Returned {
        let mut out = Returned::new();
        let call = args.call();
        // SAFETY: see above.
        unsafe { (self.api.place_block)(self.api.instance, &raw const call, sink(&mut out)) };
        out
    }

    pub fn break_block(self, args: &BlockArgs<'_>) {
        let call = args.call();
        // SAFETY: see above.
        unsafe { (self.api.break_block)(self.api.instance, &raw const call) };
    }

    pub fn menu_click(self, player: &Arc<Player>, action: &str) {
        let _locale_request = LocaleRequest::for_player(player);
        // SAFETY: see above; the player is kept alive by the caller.
        unsafe { (self.api.menu_click)(self.api.instance, player_ref(player), Str::from(action)) };
    }
}
