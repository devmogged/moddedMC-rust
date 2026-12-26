//! Create 6.0.10's held Wand controls and paid hotbar reflection of ordinary placements.
mod geometry;
mod visual;

use std::{
    cell::Cell,
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use fastnbt::{Value, nbt};
use moddedmc_api::{
    Menu, MenuButton, Player, Pos, RegistrationError, Registry,
    content::{Content, World},
    entities::Entity,
    interaction::PreUseRay,
    multi_entity_cas::{self, PlainPlacement},
    player_transactions::{self, SlotEdit},
};

use crate::belt_inventory::{count, with_count};
use crate::processing_recipes::item_id;
use geometry::Mode;

const ID: &str = "create:wand_of_symmetry";
const KEY: &str = ID;
const MENU: &str = "create:symmetry_wand/";
const OFFHAND: u32 = 40;
const HOTBAR: u32 = 9;
const COOLDOWN: u32 = 5;
const EDIT_TICKS: u64 = 1_200;

static NEXT: AtomicU64 = AtomicU64::new(1);
static EDITS: LazyLock<Mutex<HashMap<[u8; 16], Edit>>> = LazyLock::new(Mutex::default);
thread_local! {
    // The original simulation flag prevents nested placements from reflecting a second time.
    static REFLECTING: Cell<bool> = const { Cell::new(false) };
}

struct Edit {
    id: u64,
    actor: i32,
    world: usize,
    slot: u32,
    expires: u64,
    expected: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
struct Wand {
    origin: Pos,
    mode: Mode,
    enabled: bool,
}

impl Default for Wand {
    fn default() -> Self {
        Self {
            origin: Pos { x: 0, y: 0, z: 0 },
            mode: Mode::Empty,
            enabled: false,
        }
    }
}

fn compound(value: &Value) -> Option<&HashMap<String, Value>> {
    if let Value::Compound(values) = value {
        Some(values)
    } else {
        None
    }
}

fn new_compound<'a>(
    value: &'a mut HashMap<String, Value>,
    key: &str,
) -> Option<&'a mut HashMap<String, Value>> {
    if let Value::Compound(values) = value
        .entry(key.into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    {
        Some(values)
    } else {
        None
    }
}

impl Wand {
    fn read(stack: &Value) -> Option<Self> {
        if item_id(stack) != Some(ID) || count(stack) != 1 {
            return None;
        }
        let state = compound(stack)?
            .get("components")
            .and_then(compound)
            .and_then(|parts| parts.get("minecraft:custom_data"))
            .and_then(compound)
            .and_then(|parts| parts.get(KEY));
        let Some(state) = state else {
            return Some(Self::default());
        };
        let state = compound(state)?;
        let Value::List(origin) = state.get("Origin")? else {
            return None;
        };
        let [Value::Int(x), Value::Int(y), Value::Int(z)] = origin.as_slice() else {
            return None;
        };
        let Value::Byte(kind) = state.get("Kind")? else {
            return None;
        };
        let Value::Byte(alignment) = state.get("Alignment")? else {
            return None;
        };
        let enabled = match state.get("Enabled")? {
            Value::Byte(0) => false,
            Value::Byte(1) => true,
            _ => return None,
        };
        Some(Self {
            origin: Pos {
                x: *x,
                y: *y,
                z: *z,
            },
            mode: Mode::from_selection(u8::try_from(*kind).ok()?, u8::try_from(*alignment).ok()?)?,
            enabled,
        })
    }

    fn saved(self, mut stack: Value) -> Option<Vec<u8>> {
        let Value::Compound(root) = &mut stack else {
            return None;
        };
        let parts = new_compound(root, "components")?;
        let custom = new_compound(parts, "minecraft:custom_data")?;
        let (kind, alignment) = self.mode.selection();
        custom.insert(
            KEY.into(),
            nbt!({
                "Kind": kind as i8,
                "Alignment": alignment as i8,
                "Origin":[self.origin.x, self.origin.y, self.origin.z],
                "Enabled": i8::from(self.enabled),
            }),
        );
        fastnbt::to_bytes(&stack).ok()
    }

    fn at(mut self, origin: Pos, yaw: f32) -> Self {
        self.origin = origin;
        self.enabled = true;
        self.mode = match self.mode {
            Mode::Empty | Mode::PlaneXy | Mode::PlaneYz => {
                if ((yaw / 90.0 + 0.5).floor() as i32) & 1 == 0 {
                    Mode::PlaneXy
                } else {
                    Mode::PlaneYz
                }
            }
            Mode::CrossAxis | Mode::CrossDiagonal => {
                let angle = (yaw % 90.0).abs();
                if angle > 22.0 && angle < 67.0 {
                    Mode::CrossDiagonal
                } else {
                    Mode::CrossAxis
                }
            }
            Mode::Triple => Mode::Triple,
        };
        self
    }
}

fn write(
    world: World<'_>,
    actor: Entity<'_>,
    slot: u32,
    old: &[u8],
    stack: Value,
    wand: Wand,
) -> bool {
    let Some(replacement) = wand.saved(stack) else {
        return false;
    };
    player_transactions::require().is_ok_and(|api| {
        api.compare(
            world,
            actor,
            &[SlotEdit {
                slot,
                expected: old,
                replacement: &replacement,
            }],
            None,
        )
    })
}

fn owner(actor: Entity<'_>) -> Option<[u8; 16]> {
    moddedmc_api::mobs::require().ok()?.uuid(actor)
}

pub(crate) fn use_ray(ctx: &PreUseRay<'_>) -> bool {
    handle_use(ctx).unwrap_or(false)
}

fn handle_use(ctx: &PreUseRay<'_>) -> Option<bool> {
    if !ctx.may_build {
        return None;
    }
    let actor = ctx.player;
    let slot = if ctx.main_hand {
        actor.player_selected_slot()?
    } else {
        OFFHAND
    };
    if actor.player_inventory_item(slot).as_deref() != Some(ID) {
        return None;
    }
    let old = actor.player_inventory_stack(slot)?;
    let stack = fastnbt::from_bytes::<Value>(&old).ok()?;
    let mut wand = Wand::read(&stack)?;
    let ability = moddedmc_api::equipment::require()
        .ok()
        .filter(|equipment| equipment.require_player_stack_cooldown().is_ok());
    if ability.is_some_and(|equipment| !equipment.player_stack_cooldown(actor, slot, None)) {
        return Some(true);
    }
    if (ctx.sneaking || ctx.block.is_some())
        && let Some(equipment) = ability
    {
        let _ = equipment.player_stack_cooldown(actor, slot, Some(COOLDOWN));
    }
    if ctx.sneaking {
        prompt(ctx, slot, old, wand)?;
        return Some(true);
    }
    let Some((pos, face)) = ctx.block else {
        wand.enabled = false;
        return Some(write(ctx.world, actor, slot, &old, stack, wand));
    };
    if !ctx.main_hand {
        return Some(true);
    }
    let [x, y, z] = *crate::kinetics::FACES.get(face as usize)?;
    let target = Pos {
        x: pos.x.checked_add(x)?,
        y: pos.y.checked_add(y)?,
        z: pos.z.checked_add(z)?,
    };
    let yaw = actor.view()?.yaw;
    Some(write(
        ctx.world,
        actor,
        slot,
        &old,
        stack,
        wand.at(target, yaw),
    ))
}

fn prompt(ctx: &PreUseRay<'_>, slot: u32, expected: Vec<u8>, wand: Wand) -> Option<()> {
    let owner = owner(ctx.player)?;
    let player = ctx.player.as_player()?;
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let now = moddedmc_api::tick_count();
    {
        let mut edits = EDITS.lock().unwrap_or_else(PoisonError::into_inner);
        edits.retain(|_, edit| edit.expires > now);
        edits.insert(
            owner,
            Edit {
                id,
                actor: ctx.player.id(),
                world: ctx.world.id(),
                slot,
                expires: now.saturating_add(EDIT_TICKS),
                expected,
            },
        );
    }
    let buttons: Vec<_> = [
        (Mode::PlaneXy, "Plane Mirror (XY)"),
        (Mode::PlaneYz, "Plane Mirror (YZ)"),
        (Mode::CrossAxis, "Cross Plane Mirror (Axis)"),
        (Mode::CrossDiagonal, "Cross Plane Mirror (Diagonal)"),
        (Mode::Triple, "Triple Plane Mirror"),
    ]
    .into_iter()
    .map(|(mode, label)| {
        let (kind, alignment) = mode.selection();
        MenuButton {
            label: label.into(),
            action: format!("{MENU}{id}/{kind}/{alignment}"),
            tooltip: if mode == wand.mode {
                "Current mirror".into()
            } else {
                String::new()
            },
        }
    })
    .collect();
    let mode = if wand.enabled { "Active" } else { "Inactive" };
    let at = wand.origin;
    // The released screen doesn't enable or move the mirror when changing its mode.
    player.show_menu(&Menu {
        title: "Wand of Symmetry".into(),
        body: format!(
            "{mode} at {}, {}, {}. Choose a mirror and orientation.",
            at.x, at.y, at.z
        ),
        buttons,
    });
    Some(())
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((id, rest)) = action.strip_prefix(MENU).and_then(|s| s.split_once('/')) else {
        return;
    };
    let Some((kind, alignment)) = rest.split_once('/') else {
        return;
    };
    let (Ok(id), Ok(kind), Ok(alignment)) = (
        id.parse::<u64>(),
        kind.parse::<u8>(),
        alignment.parse::<u8>(),
    ) else {
        return;
    };
    let Some(mode) = Mode::from_selection(kind, alignment).filter(|m| *m != Mode::Empty) else {
        return;
    };
    let _ = player.with_entity_context(|world, actor| {
        if !actor.may_build() {
            return;
        }
        let Some(owner) = owner(actor) else { return };
        let edit = {
            let mut all = EDITS.lock().unwrap_or_else(PoisonError::into_inner);
            if !all.get(&owner).is_some_and(|edit| {
                edit.id == id
                    && edit.actor == actor.id()
                    && edit.world == world.id()
                    && edit.expires > moddedmc_api::tick_count()
                    && (edit.slot == OFFHAND || Some(edit.slot) == actor.player_selected_slot())
            }) {
                return;
            }
            all.remove(&owner)
        };
        let Some(edit) = edit else { return };
        let Ok(stack) = fastnbt::from_bytes::<Value>(&edit.expected) else {
            return;
        };
        let Some(mut wand) = Wand::read(&stack) else {
            return;
        };
        wand.mode = mode;
        let _ = write(world, actor, edit.slot, &edit.expected, stack, wand);
    });
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if let Ok(observer) = moddedmc_api::player_block_placements::require() {
        // One observer per native package; only the original player action
        // funds the Grip, never this callback's detached mirror placements.
        observer.observe(registry, |world, player, pos, state, main_hand| {
            crate::extendo_grip::charge_block_action(world, player);
            placed(world, player, pos, state, main_hand);
        })?;
    }
    Ok(())
}

/// A one-count native placement must not turn half a slab, one candle or a
/// single attachment into several paid parts. Those original hooks need a
/// separate real multi-payment capability.
fn dry_face(content: Content, state: u32) -> Option<u8> {
    let selector = content.describe_state(state)?;
    let name = selector.split('[').next()?;
    if !name.starts_with("minecraft:")
        || matches!(
            name,
            "minecraft:vine"
                | "minecraft:glow_lichen"
                | "minecraft:sculk_vein"
                | "minecraft:resin_clump"
        )
    {
        return None;
    }
    let mut face = 1;
    if let Some((_, props)) = selector.split_once('[') {
        for property in props.trim_end_matches(']').split(',') {
            let (key, value) = property.split_once('=')?;
            match (key, value) {
                ("waterlogged", "true") | ("type", "double") => return None,
                ("eggs" | "candles" | "pickles" | "layers", value) if value != "1" => return None,
                ("axis", "x") => face = 5,
                ("axis", "z") => face = 3,
                _ => {}
            }
        }
    }
    Some(face)
}

fn payment(actor: Entity<'_>, item: &str) -> Option<(u32, Vec<u8>, Vec<u8>)> {
    let selected = actor.player_selected_slot()?;
    std::iter::once(selected)
        .chain((0..36).filter(|&slot| slot != selected))
        .chain(std::iter::once(OFFHAND))
        .find_map(|slot| {
            if actor.player_inventory_item(slot).as_deref() != Some(item) {
                return None;
            }
            let expected = actor.player_inventory_stack(slot)?;
            let stack = fastnbt::from_bytes::<Value>(&expected).ok()?;
            let old = count(&stack);
            if item_id(&stack) != Some(item) || old <= 0 {
                return None;
            }
            let replacement = if old == 1 {
                Vec::new()
            } else {
                fastnbt::to_bytes(&with_count(&stack, old - 1)).ok()?
            };
            Some((slot, expected, replacement))
        })
}

fn placed(world: World<'_>, actor: Entity<'_>, source: Pos, state: u32, _main_hand: bool) {
    if !actor.may_build() || REFLECTING.with(|flag| flag.replace(true)) {
        return;
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            REFLECTING.with(|flag| flag.set(false));
        }
    }
    let _reset = Reset;
    let _ = reflect(world, actor, source, state);
}

fn reflect(world: World<'_>, actor: Entity<'_>, source: Pos, state: u32) -> Option<()> {
    let plain = multi_entity_cas::require_plain_placement().ok()?;
    let range = crate::server_settings::symmetry_wand_range();
    let mut wands = (0..HOTBAR)
        .filter_map(|slot| {
            if actor.player_inventory_item(slot).as_deref() != Some(ID) {
                return None;
            }
            let expected = actor.player_inventory_stack(slot)?;
            let wand = Wand::read(&fastnbt::from_bytes::<Value>(&expected).ok()?)?;
            (wand.enabled && geometry::in_range(wand.origin, source, range))
                .then_some((slot, expected, wand))
        })
        .peekable();
    wands.peek()?;
    let content = *crate::CONTENT.get()?;
    let structures = moddedmc_api::structure_cells::require().ok()?;
    let creative = match moddedmc_api::mobs::require().ok()?.game_mode(actor)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let overwrite = if creative {
        multi_entity_cas::require_creative_plain_overwrite().ok()
    } else {
        None
    };
    dry_face(content, state)?;
    if world.block_state(source) != Some(state) || world.block_entity(source).is_some() {
        return None;
    }
    let item = content
        .block_item(state)
        .filter(|id| id != "minecraft:air")?;
    for (wand_slot, expected, wand) in wands {
        let mut targets = vec![source];
        for (position, reflection) in wand.mode.sites(source, wand.origin) {
            let Some((before, after)) = world
                .block_state(position)
                .zip(reflection.state(structures, state))
            else {
                continue;
            };
            let Some(face) = dry_face(content, after) else {
                continue;
            };
            if before == after {
                continue;
            }
            let pay = if creative {
                None
            } else {
                let Some(pay) = payment(actor, &item) else {
                    break;
                };
                Some(pay)
            };
            let placement = || PlainPlacement {
                position,
                before,
                after,
                face,
                payment: pay.as_ref().map(|(slot, old, next)| SlotEdit {
                    slot: *slot,
                    expected: old,
                    replacement: next,
                }),
                guard: Some(SlotEdit {
                    slot: wand_slot,
                    expected: &expected,
                    replacement: &expected,
                }),
            };
            if plain.place(world, actor, placement())
                || overwrite.is_some_and(|api| api.overwrite(world, actor, placement()))
            {
                targets.push(position);
            }
        }
        if wand.mode != Mode::Empty {
            visual::placement(world, actor, wand.origin, &targets);
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reanchoring_tracks_cardinal_and_diagonal_look_and_preserves_triple() {
        let origin = Pos { x: -4, y: 61, z: 9 };
        assert_eq!(Wand::default().at(origin, -90.0).mode, Mode::PlaneYz);
        assert_eq!(Wand::default().at(origin, 180.0).mode, Mode::PlaneXy);
        let cross = Wand {
            mode: Mode::CrossAxis,
            ..Wand::default()
        };
        assert_eq!(cross.at(origin, -22.0).mode, Mode::CrossAxis);
        assert_eq!(cross.at(origin, -23.0).mode, Mode::CrossDiagonal);
        assert_eq!(cross.at(origin, 67.0).mode, Mode::CrossAxis);
        let triple = Wand {
            mode: Mode::Triple,
            ..Wand::default()
        };
        assert_eq!(triple.at(origin, 0.0).mode, Mode::Triple);
    }
}
