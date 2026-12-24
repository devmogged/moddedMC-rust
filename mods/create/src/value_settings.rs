//! Synchronous, owner-dispatched scroll settings and the companion menu fallback.
use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    Menu, MenuButton, Player, Pos, RegistrationError, Registry, abi,
    content::{EntitySnapshot, World},
    entities::Entity,
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
    services::{self, create_value_settings as api},
};

use crate::{
    CONTENT, MAX_SPEED, MOTOR, WRENCH, WorldLevel,
    filtering::Compound,
    kinetics::Kind,
    release_layouts::{CREATIVE_MOTOR_SCROLL as SCROLL, CREATIVE_MOTOR_TARGET},
};

#[derive(Clone, Copy)]
struct Provider {
    key: &'static str,
    label: &'static str,
    requires_wrench: bool,
    chassis: bool,
    options: &'static [&'static str],
    read: api::Read,
    write: api::Write,
}

static PROVIDERS: LazyLock<Mutex<HashMap<String, Provider>>> = LazyLock::new(Mutex::default);
static TABLE: api::Table = api::Table {
    size: std::mem::size_of::<api::Table>(),
    register,
};
static TABLE_V2: api::TableV2 = api::TableV2 {
    size: std::mem::size_of::<api::TableV2>(),
    register: register_v2,
    open_empty: open_empty_v2,
};

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: TABLE is immutable and lives for the process lifetime.
    unsafe {
        services.publish(registry, api::NAME, api::VERSION, (&raw const TABLE).cast())?;
        services.publish(
            registry,
            api::NAME,
            api::VERSION_2,
            (&raw const TABLE_V2).cast(),
        )?;
    }
    add_provider(
        MOTOR,
        SCROLL.clipboard_key,
        "Rotation speed",
        SCROLL.requires_wrench,
        motor_read,
        motor_write,
    )
}

pub(crate) fn add_provider(
    block: &str,
    key: &str,
    label: &str,
    requires_wrench: bool,
    read: api::Read,
    write: api::Write,
) -> Result<(), RegistrationError> {
    match insert_provider(block, key, label, requires_wrench, read, write) {
        abi::code::OK => Ok(()),
        abi::code::DUPLICATE_ID => Err(RegistrationError::DuplicateId),
        _ => Err(RegistrationError::InvalidDefinition),
    }
}

unsafe extern "C" fn register(
    reg: abi::Reg,
    block: abi::Str,
    key: abi::Str,
    label: abi::Str,
    read: api::Read,
    write: api::Write,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if reg.is_null() {
            return abi::code::INVALID_DEFINITION;
        }
        // SAFETY: registration strings are borrowed for this call.
        let (block, key, label) = unsafe { (block.str(), key.str(), label.str()) };
        insert_provider(block, key, label, true, read, write)
    }))
    .unwrap_or(abi::code::PANICKED)
}

unsafe extern "C" fn register_v2(
    reg: abi::Reg,
    block: abi::Str,
    key: abi::Str,
    label: abi::Str,
    flags: u32,
    read: api::Read,
    write: api::Write,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if reg.is_null() || flags & !api::REQUIRE_WRENCH != 0 {
            return abi::code::INVALID_DEFINITION;
        }
        // SAFETY: registration strings are borrowed for this call.
        let (block, key, label) = unsafe { (block.str(), key.str(), label.str()) };
        insert_provider(
            block,
            key,
            label,
            flags & api::REQUIRE_WRENCH != 0,
            read,
            write,
        )
    }))
    .unwrap_or(abi::code::PANICKED)
}

fn insert_provider(
    block: &str,
    key: &str,
    label: &str,
    requires_wrench: bool,
    read: api::Read,
    write: api::Write,
) -> i32 {
    if !crate::display_link::valid_resource_id(block)
        || key.is_empty()
        || key.len() > 64
        || key.chars().any(char::is_control)
        || label.is_empty()
        || label.len() > 128
        || label.chars().any(char::is_control)
    {
        return abi::code::INVALID_DEFINITION;
    }
    let mut providers = PROVIDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if providers.contains_key(block) {
        return abi::code::DUPLICATE_ID;
    }
    if providers.len() >= 64 {
        return abi::code::INVALID_DEFINITION;
    }
    providers.insert(
        block.into(),
        Provider {
            key: Box::leak(key.to_owned().into_boxed_str()),
            label: Box::leak(label.to_owned().into_boxed_str()),
            requires_wrench,
            chassis: crate::chassis::is_chassis(block),
            options: &[],
            read,
            write,
        },
    );
    abi::code::OK
}

fn provider(state: u32) -> Option<Provider> {
    let description = CONTENT.get()?.describe_state(state)?;
    let block = description.split('[').next()?;
    PROVIDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(block)
        .copied()
}

pub(crate) fn option_labels(
    block: &str,
    labels: &'static [&'static str],
) -> Result<(), RegistrationError> {
    let mut providers = PROVIDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let provider = providers
        .get_mut(block)
        .ok_or(RegistrationError::InvalidDefinition)?;
    provider.options = labels;
    Ok(())
}

fn valid(r: api::Reading) -> bool {
    (1..=2).contains(&r.rows)
        && (0..r.rows).contains(&r.row)
        && r.min <= r.value
        && r.value <= r.max
        && r.step > 0
        // The protocol and page indexes are signed integers; their difference is not.
        && i64::from(r.max) - i64::from(r.min) <= i64::from(i32::MAX)
}

fn context(
    world: World<'_>,
    pos: Pos,
    face: u8,
    hit: [f32; 3],
    purpose: u32,
    snapshot: &EntitySnapshot,
) -> api::Context {
    api::Context {
        size: std::mem::size_of::<api::Context>(),
        world: world.as_raw(),
        position: pos,
        state: snapshot.state,
        incarnation: snapshot.incarnation,
        purpose,
        face,
        hit,
    }
}

fn reading(provider: Provider, context: &api::Context) -> Option<api::Reading> {
    let mut result = api::Reading::default();
    // SAFETY: context and result are live for this synchronous provider callback.
    let ok = unsafe { (provider.read)(context, &mut result) };
    (ok && valid(result)).then_some(result)
}

pub(crate) fn copy(world: World<'_>, pos: Pos, face: u8, hit: [f32; 3]) -> Option<Compound> {
    let snapshot = world.entity_snapshot(pos)?;
    let provider = provider(snapshot.state)?;
    let setting = reading(
        provider,
        &context(world, pos, face, hit, api::COPY, &snapshot),
    )?;
    Some(HashMap::from([(
        provider.key.into(),
        fastnbt::nbt!({ "Row": setting.row, "Value": setting.value }),
    )]))
}

fn copied_setting(copied: &Compound, key: &str) -> Option<(i32, i32)> {
    let Value::Compound(setting) = copied.get(key)? else {
        return None;
    };
    match (setting.get("Row")?, setting.get("Value")?) {
        (Value::Int(row), Value::Int(value)) => Some((*row, *value)),
        _ => None,
    }
}

/// None means the target has no registered clipboard-capable setting. Some
/// denotes a handled attack; the boolean records whether its write succeeded.
pub(crate) fn paste(
    world: World<'_>,
    pos: Pos,
    state: u32,
    face: u8,
    copied: &Compound,
) -> Option<bool> {
    let provider = provider(state)?;
    let Some((row, value)) = copied_setting(copied, provider.key) else {
        return Some(false);
    };
    let Some(snapshot) = world.entity_snapshot(pos).filter(|s| s.state == state) else {
        return Some(false);
    };
    // Attack-start supplies a face, not a fractional hit. COPY is explicitly
    // independent of the editor's value-box hit and uses the live preimage.
    let ctx = context(world, pos, face, [0.5; 3], api::COPY, &snapshot);
    let Some(expected) = reading(provider, &ctx) else {
        return Some(false);
    };
    // SAFETY: ctx and expected are borrowed for this synchronous callback.
    // The copied raw value is intentionally not quantized by the editor.
    Some(unsafe { (provider.write)(&ctx, &expected, row, value) })
}

const PREFIX: &str = "create:value_settings/";
const PAGE: i32 = 16;
static NONCE: AtomicU64 = AtomicU64::new(1);
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);

struct Session {
    nonce: u64,
    expires: u64,
    dimension: String,
    pos: Pos,
    state: u32,
    incarnation: u64,
    face: u8,
    hit: [f32; 3],
    original: api::Reading,
    row: i32,
    page: i32,
    wrench: bool,
}

fn last_index(r: api::Reading) -> i32 {
    ((i64::from(r.max) - i64::from(r.min) + i64::from(r.step) - 1) / i64::from(r.step)) as i32
}

fn value_at(r: api::Reading, index: i32) -> i32 {
    (i64::from(r.min) + i64::from(index) * i64::from(r.step)).min(i64::from(r.max)) as i32
}

fn page_indexes(r: api::Reading, page: i32) -> std::ops::RangeInclusive<i32> {
    let first = page * PAGE;
    first..=first.saturating_add(PAGE - 1).min(last_index(r))
}

fn show(world: World<'_>, player: &Player<'_>, mut session: Session, provider: Provider) {
    session.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let nonce = session.nonce;
    let r = session.original;
    let mut buttons = Vec::new();
    let mut button = |label: String, op: &str, value: i32| {
        buttons.push(MenuButton {
            label,
            tooltip: String::new(),
            action: format!("{PREFIX}{nonce}/{op}/{value}"),
        });
    };
    if r.rows == 2 {
        button(
            if session.row == 0 {
                "Reverse (selected)".into()
            } else {
                "Reverse".into()
            },
            "row",
            0,
        );
        button(
            if session.row == 1 {
                "Forward (selected)".into()
            } else {
                "Forward".into()
            },
            "row",
            1,
        );
    }
    for index in page_indexes(r, session.page) {
        let value = value_at(r, index);
        let label = provider
            .options
            .get(index as usize)
            .map_or_else(|| value.to_string(), |text| (*text).to_owned());
        button(label, "value", value);
    }
    if session.page > 0 {
        button("Previous values".into(), "page", session.page - 1);
    }
    if session.page < last_index(r) / PAGE {
        button("More values".into(), "page", session.page + 1);
    }
    let board_action = format!("{PREFIX}{nonce}/board");
    let close_action = format!("{PREFIX}{nonce}/cancel/0");
    let fallback_rows = buttons
        .iter()
        .map(|b| {
            serde_json::json!({
                "label": b.label, "action": b.action, "close": b.action.contains("/value/")
            })
        })
        .collect::<Vec<_>>();
    let mut actions = buttons
        .iter()
        .map(|b| (b.action.clone(), false))
        .collect::<HashMap<_, _>>();
    actions.insert(board_action.clone(), true);
    let extension = provider.key == "Stress Multiplier";
    let movement_options = matches!(provider.key, "RotationMode" | "MovementMode");
    let signed = r.rows == 2;
    let preview = provider
        .chassis
        .then(|| crate::chassis::range_preview(world, session.pos, r.max));
    buttons.push(MenuButton {
        label: String::new(),
        action: "moddedmc:pack_screen".into(),
        tooltip: serde_json::json!({
            "id": "create:value_board",
            "state": {
                "title": provider.label,
                "action": board_action,
                "target": [session.pos.x, session.pos.y, session.pos.z],
                "option_labels": provider.options,
                "face": session.face,
                "row_labels": if signed { vec!["\u{27f3}", "\u{27f2}"] } else if extension { vec!["%"] } else if movement_options { vec!["Select"] } else { vec!["Value"] },
                "min": r.min, "max": r.max, "step": r.step, "row": session.row, "value": r.value,
                "bulk": provider.chassis,
                "range_preview": preview,
                "milestone": if signed { (last_index(r) / 8).max(1) } else if extension { 100 } else if movement_options { 1 } else { 10 },
                "suffix": if extension { "%" } else { "" },
                "signed": signed, "nonzero": signed || extension,
                "keyboard_rows": true, "rows": fallback_rows,
            },
            "actions": actions,
            "close_action": close_action
        }).to_string(),
    });
    let body = format!(
        "Current: {}{}. Choose a value.",
        if r.rows == 2 && r.row == 0 { "-" } else { "" },
        r.value
    );
    let mut sessions = SESSIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    sessions.retain(|_, s| s.expires > moddedmc_api::tick_count());
    sessions.insert(player.name().into(), session);
    drop(sessions);
    player.show_menu(&Menu {
        title: provider.label.into(),
        body,
        buttons,
    });
}

fn open(
    world: World<'_>,
    entity: Entity<'_>,
    pos: Pos,
    face: u8,
    hit: [f32; 3],
    wrench: bool,
) -> Option<()> {
    if !entity.may_build() || face >= 6 {
        return None;
    }
    let player = entity.as_player()?;
    let snapshot = world.entity_snapshot(pos)?;
    let provider = provider(snapshot.state)?;
    if !wrench && provider.requires_wrench {
        return None;
    }
    let original = reading(
        provider,
        &context(world, pos, face, hit, api::EDIT, &snapshot),
    )?;
    let index =
        ((i64::from(original.value) - i64::from(original.min)) / i64::from(original.step)) as i32;
    show(
        world,
        &player,
        Session {
            nonce: 0,
            expires: moddedmc_api::tick_count().saturating_add(1200),
            dimension: world.dimension_id()?.into(),
            pos,
            state: snapshot.state,
            incarnation: snapshot.incarnation,
            face,
            hit,
            original,
            row: original.row,
            page: index / PAGE,
            wrench,
        },
        provider,
    );
    Some(())
}

unsafe extern "C" fn open_empty_v2(
    world: abi::WorldRef,
    player: abi::EntityRef,
    pos: Pos,
    face: u8,
    hit: *const [f32; 3],
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the SDK forwards handles borrowed for this synchronous call.
        unsafe {
            let Some(hit) = hit.as_ref().copied() else {
                return false;
            };
            api::with_open_context(world, player, |world, player| {
                player
                    .player_selected_slot()
                    .is_some_and(|slot| player.player_inventory_item(slot).is_none())
                    && open(world, player, pos, face, hit, false).is_some()
            })
        }
        .unwrap_or(false)
    }))
    .unwrap_or(false)
}

pub(crate) fn pre_use(ctx: &UseOnBlock<'_>) -> Option<UseResult> {
    if ctx.item != WRENCH || ctx.sneaking {
        return None;
    }
    open(
        ctx.world,
        ctx.player?,
        ctx.position,
        ctx.face,
        ctx.hit,
        true,
    )?;
    Some(UseResult::Success)
}

pub(crate) fn use_block(ctx: &UseBlock<'_>) -> Option<BlockUseResult> {
    if !ctx.main_hand || ctx.sneaking {
        return None;
    }
    let kind = crate::states()?.kind(ctx.state);
    let movement = kind.is_some_and(crate::movement_mode::supports);
    // Java invokes useItemOn even for a genuinely empty main hand. Bearing
    // and pulley ordinary controls may consume that phase before normal_use.
    // Admit only a real empty hand at an opted-in movement value box here;
    // a held item, non-movement provider or other face retains the old path.
    if ctx.with_item
        && (!movement
            || ctx.stack.read().is_some()
            || !ctx.player.is_some_and(|player| {
                player
                    .player_selected_slot()
                    .is_some_and(|slot| player.player_inventory_item(slot).is_none())
            }))
    {
        return None;
    }
    // These released Create value boxes are also openable with an empty hand.
    if !matches!(kind, Some(Kind::Motor(_) | Kind::WeightedEjector(_)))
        && !movement
        && crate::cart_assembler_rail::passage_rail(ctx.state).is_none()
    {
        return None;
    }
    open(
        ctx.world,
        ctx.player?,
        ctx.position,
        ctx.face,
        ctx.hit,
        false,
    )?;
    Some(BlockUseResult::Success)
}

fn selection_valid(r: api::Reading, value: i32) -> bool {
    valid(r)
        && (r.min..=r.max).contains(&value)
        && (value == r.max || (i64::from(value) - i64::from(r.min)) % i64::from(r.step) == 0)
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, op, raw)) = action.strip_prefix(PREFIX).and_then(|rest| {
        let (nonce, rest) = rest.split_once('/')?;
        let (op, raw) = rest.split_once('/')?;
        Some((nonce.parse::<u64>().ok()?, op, raw))
    }) else {
        return;
    };
    let mut session = {
        let mut sessions = SESSIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !sessions
            .get(player.name())
            .is_some_and(|s| s.nonce == nonce && s.expires > moddedmc_api::tick_count())
        {
            return;
        }
        sessions.remove(player.name()).unwrap()
    };
    if op == "cancel" {
        return;
    }
    let board = op == "board";
    let (op, value, bulk) = if board {
        let (raw, bulk) = raw
            .strip_suffix(" bulk")
            .map_or((raw, false), |n| (n, true));
        let Some((row, value)) = raw
            .split_once(' ')
            .and_then(|(row, value)| Some((row.parse::<i32>().ok()?, value.parse::<i32>().ok()?)))
        else {
            return;
        };
        if !(0..session.original.rows).contains(&row) {
            return;
        }
        session.row = row;
        ("value", value, bulk)
    } else {
        let Ok(value) = raw.parse::<i32>() else {
            return;
        };
        (op, value, false)
    };
    player.with_entity_context(|world, entity| {
        if !entity.may_build() || world.dimension_id() != Some(session.dimension.as_str()) {
            return;
        }
        if session.wrench
            && entity
                .player_selected_slot()
                .and_then(|slot| entity.player_inventory_item(slot))
                .as_deref()
                != Some(WRENCH)
        {
            return;
        }
        let p = player.position();
        if (p.x - f64::from(session.pos.x) - 0.5).powi(2)
            + (p.y - f64::from(session.pos.y) - 0.5).powi(2)
            + (p.z - f64::from(session.pos.z) - 0.5).powi(2)
            > 64.0
        {
            return;
        }
        let Some(snapshot) = world
            .entity_snapshot(session.pos)
            .filter(|s| s.state == session.state && s.incarnation == session.incarnation)
        else {
            return;
        };
        let Some(provider) = provider(snapshot.state) else {
            return;
        };
        let ctx = context(
            world,
            session.pos,
            session.face,
            session.hit,
            api::EDIT,
            &snapshot,
        );
        if reading(provider, &ctx) != Some(session.original) {
            return;
        }
        match op {
            "row" if (0..session.original.rows).contains(&value) => {
                session.row = value;
                show(world, player, session, provider);
            }
            "page" if (0..=last_index(session.original) / PAGE).contains(&value) => {
                session.page = value;
                show(world, player, session, provider);
            }
            "value" if (!bulk || provider.chassis) && selection_valid(session.original, value) => {
                let written = if bulk {
                    crate::chassis::write_group(world, &ctx, session.original, session.row, value)
                } else {
                    // SAFETY: ctx and original remain live for the synchronous owner update.
                    unsafe { (provider.write)(&ctx, &session.original, session.row, value) }
                };
                if written {
                    if board {
                        if (session.row != session.original.row || value != session.original.value)
                            && let Some(effects) = crate::EFFECTS.get()
                        {
                            let origin = [session.pos.x, session.pos.y, session.pos.z]
                                .map(|coordinate| f64::from(coordinate) + 0.5);
                            for (sound, volume, pitch) in [
                                ("minecraft:entity.item_frame.add_item", 0.25, 2.0),
                                ("minecraft:block.note_block.iron_xylophone", 0.03, 1.125),
                            ] {
                                effects.play_sound(
                                    world,
                                    origin,
                                    sound,
                                    moddedmc_api::effects::SOUND_BLOCKS,
                                    volume,
                                    pitch,
                                );
                            }
                        }
                    } else {
                        player.action_bar("Value saved");
                    }
                }
            }
            _ => {}
        }
    });
}

fn motor_reading(world: World<'_>, ctx: &api::Context) -> Option<api::Reading> {
    let snapshot = world.entity_snapshot(ctx.position)?;
    if snapshot.incarnation != ctx.incarnation || snapshot.state != ctx.state {
        return None;
    }
    let Some(Kind::Motor(facing)) = crate::states()?.kind(snapshot.state) else {
        return None;
    };
    if ctx.purpose == api::EDIT && !CREATIVE_MOTOR_TARGET.matches(facing, ctx.face, ctx.hit) {
        return None;
    }
    let rpm = crate::with_world(world, |k| k.get(ctx.position).map(|be| be.generated))?;
    SCROLL.reading(rpm, MAX_SPEED, ctx.purpose)
}

unsafe extern "C" fn motor_read(ctx: *const api::Context, out: *mut api::Reading) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the service caller supplies live context and output pointers.
        let Some((ctx, out)) = (unsafe { ctx.as_ref() }).zip(unsafe { out.as_mut() }) else {
            return false;
        };
        // SAFETY: the world is borrowed only for this synchronous callback.
        let Some(value) = (unsafe {
            services::with_borrowed_world(ctx.world, |world| motor_reading(world, ctx))
        })
        .flatten() else {
            return false;
        };
        *out = value;
        true
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn motor_write(
    ctx: *const api::Context,
    expected: *const api::Reading,
    row: i32,
    value: i32,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the service caller supplies live context and expected pointers.
        let Some((ctx, expected)) = (unsafe { ctx.as_ref() }).zip(unsafe { expected.as_ref() })
        else {
            return false;
        };
        if !(0..=1).contains(&row)
            || !matches!(ctx.purpose, api::EDIT | api::COPY)
            || (ctx.purpose == api::EDIT && !selection_valid(*expected, value))
        {
            return false;
        }
        // SAFETY: the world is borrowed only for this synchronous callback.
        unsafe {
            services::with_borrowed_world(ctx.world, |world| {
                if motor_reading(world, ctx) != Some(*expected) {
                    return false;
                }
                let Some(states) = crate::states() else {
                    return false;
                };
                let Some(snapshot) = world
                    .entity_snapshot(ctx.position)
                    .filter(|s| s.state == ctx.state && s.incarnation == ctx.incarnation)
                else {
                    return false;
                };
                let Some(rpm) = SCROLL.selection(MAX_SPEED, ctx.purpose, row, value) else {
                    return false;
                };
                let Ok(mut saved) = fastnbt::from_bytes::<Compound>(&snapshot.nbt) else {
                    return false;
                };
                saved.insert("ScrollValue".into(), Value::Int(rpm));
                if !fastnbt::to_bytes(&saved)
                    .is_ok_and(|bytes| world.compare_entity(ctx.position, &snapshot, &bytes))
                {
                    return false;
                }
                crate::with_world(world, |kinetics| {
                    kinetics.set_generated(&mut WorldLevel { world, states }, ctx.position, rpm);
                    crate::flush(world, kinetics);
                });
                true
            })
        }
        .unwrap_or(false)
    }))
    .unwrap_or(false)
}

#[cfg(test)]
mod wide_range_tests {
    use super::*;

    #[test]
    fn admits_the_released_i32_pump_range_without_narrowing_selection() {
        let reading = api::Reading {
            row: 0,
            value: i32::MAX - 1,
            min: 0,
            max: i32::MAX,
            step: 1,
            rows: 1,
        };
        assert!(valid(reading));
        assert_eq!(last_index(reading), i32::MAX);
        assert!(selection_valid(reading, i32::MAX - 1));
        assert!(selection_valid(reading, i32::MAX));
        assert_eq!(value_at(reading, i32::MAX), i32::MAX);
        let final_page = page_indexes(reading, i32::MAX / PAGE);
        assert_eq!(*final_page.start(), i32::MAX - (PAGE - 1));
        assert_eq!(*final_page.end(), i32::MAX);
        assert!(!valid(api::Reading { min: -1, ..reading }));
    }
}
