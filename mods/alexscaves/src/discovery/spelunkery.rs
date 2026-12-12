//! SpelunkeryTableMenu keeps the three stacks private to the player, not the block.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, OnceLock},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    block_output::{self, ArchiveEdit},
    content::World,
    effects::{self, ParticleOption, SOUND_BLOCKS},
    interaction::{BlockUseResult, UseBlock},
    inventory_menu::{self, Access, Action, Control, ManagedChange, ManagedSlots, Validity},
    mobs,
    native_screen::{self, Layout, Role, Slot, State, Texture, TextureRegion},
    player_transactions,
    saved_data::{self, Key},
};
use serde::{Deserialize, Serialize};

use crate::{CONTENT, workstations::MENU};

const TABLE: &str = "alexscaves:spelunkery_table";
const TABLET: &str = "alexscaves:cave_tablet";
const PAPER: &str = "minecraft:paper";
const INPUT: Access = Access {
    take: true,
    insert: true,
};
const RESULT: Access = Access {
    take: true,
    insert: false,
};
const HIDDEN: Access = Access {
    take: false,
    insert: false,
};
const ACCESS: [Access; 9] = [
    INPUT, INPUT, RESULT, HIDDEN, HIDDEN, HIDDEN, HIDDEN, HIDDEN, HIDDEN,
];
const LIMITS: [u8; 9] = [1, 1, 0, 0, 0, 0, 0, 0, 0];
static KEY: OnceLock<Key> = OnceLock::new();
static COMMIT: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize)]
struct View {
    pos: [i32; 3],
    owner: [u8; 16],
}

impl View {
    fn at(&self) -> Pos {
        let [x, y, z] = self.pos;
        Pos { x, y, z }
    }

    fn inventory(&self) -> u64 {
        let id = u128::from_be_bytes(self.owner);
        ((id >> 64) as u64 ^ id as u64) | (1 << 63)
    }

    fn key(&self) -> String {
        format!("{:032x}", u128::from_be_bytes(self.owner))
    }
}

// Keep the host's complete canonical stack bytes across saves and interrupted returns.
type Slots = [Option<Vec<u8>>; 3];
#[derive(Default, Serialize, Deserialize)]
struct Archive {
    menus: BTreeMap<String, Slots>,
    tutorials: BTreeSet<String>,
}

fn read(world: World<'_>) -> Option<Archive> {
    let bytes = player_transactions::require_archive_transfers()
        .ok()?
        .read(world, *KEY.get()?)?;
    match bytes {
        Some(bytes) => serde_json::from_slice(&bytes).ok(),
        None => Some(Archive::default()),
    }
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    inventory_menu::require_managed()?.require_return()?;
    inventory_menu::require_return_slot()?;
    native_screen::require()?;
    effects::require()?.require_particle_options()?;
    block_output::require_archive_drops()?;
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let key = saved_data::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(registry, "spelunkery_table")?;
    KEY.set(key).map_err(|_| RegistrationError::DuplicateId)
}

pub(crate) fn is_view(context: &[u8]) -> bool {
    // The furnace uses an NBT compound. Table contexts are JSON objects.
    context.first() == Some(&b'{')
}

fn table_state() -> Option<u32> {
    static STATE: OnceLock<u32> = OnceLock::new();
    if let Some(state) = STATE.get() {
        return Some(*state);
    }
    let state = CONTENT.get()?.state(TABLE)?;
    let _ = STATE.set(state);
    Some(state)
}

pub(crate) fn use_block(event: &UseBlock<'_>) -> Option<BlockUseResult> {
    if event.state != table_state()? {
        return None;
    }
    let entity = event.player?;
    let player = entity.as_player()?;
    let pos = event.position;
    let view = View {
        pos: [pos.x, pos.y, pos.z],
        owner: mobs::require().ok()?.uuid(entity)?,
    };
    let inventory = view.inventory();
    let context = serde_json::to_vec(&view).ok()?;
    let kind = *MENU.get()?;
    let mut completed = false;
    let opened = inventory_menu::require_managed().ok()?.open_returning(
        &player,
        kind,
        inventory,
        "Spelunkery Table",
        ManagedSlots {
            world: event.world,
            access: &ACCESS,
            controls: &[Control { slot: 3, tag: 1 }, Control { slot: 4, tag: 0 }],
            context: &context,
        },
        &LIMITS,
        0b111,
        || {
            let _guard = COMMIT.lock().ok()?;
            let mut archive = read(event.world)?;
            completed = archive.tutorials.contains(&view.key());
            let mut slots = archive
                .menus
                .remove(&view.key())
                .unwrap_or_default()
                .to_vec();
            slots.resize(ACCESS.len(), None);
            Some(slots)
        },
    );
    if !opened {
        return Some(BlockUseResult::Fail);
    }
    // SpelunkeryTableBlock awards the vanilla loom interaction statistic.
    mobs::require().ok()?.award_stat(
        entity,
        "minecraft:custom",
        "minecraft:interact_with_loom",
        1,
    );
    let screens = native_screen::require().ok()?;
    screens.show_textured(
        &player,
        kind,
        inventory,
        Layout {
            width: 208,
            height: 256,
            inventory: [24, 174, 232],
            slots: &[
                Slot {
                    index: 0,
                    role: Role::Input,
                    x: 50,
                    y: 143,
                },
                Slot {
                    index: 1,
                    role: Role::Input,
                    x: 70,
                    y: 143,
                },
                Slot {
                    index: 2,
                    role: Role::Result,
                    x: 142,
                    y: 143,
                },
                Slot {
                    index: 3,
                    role: Role::Control,
                    x: 92,
                    y: 143,
                },
                Slot {
                    index: 4,
                    role: Role::Control,
                    x: 107,
                    y: 143,
                },
            ],
        },
        State {
            text: if completed {
                ""
            } else {
                "alexscaves.container.spelunkery_table"
            },
            ..State::default()
        },
        Texture {
            resource: "alexscaves:textures/gui/spelunkery_table.png",
            width: 256,
            height: 256,
            status_y: 160,
            regions: &[TextureRegion {
                x: 0,
                y: 0,
                u: 0,
                v: 0,
                width: 208,
                height: 256,
            }],
        },
    );
    Some(BlockUseResult::Consume)
}

pub(crate) fn valid(event: Validity<'_>) -> bool {
    let Ok(view) = serde_json::from_slice::<View>(event.context) else {
        return false;
    };
    let at = event.player.position();
    let [x, y, z] = view.pos.map(|n| f64::from(n) + 0.5);
    event.inventory == view.inventory()
        && (at.x - x).powi(2) + (at.y - y).powi(2) + (at.z - z).powi(2) <= 64.0
        && event
            .world
            .block_state(view.at())
            .is_some_and(|state| Some(state) == table_state())
}

pub(crate) fn route(stack: &[u8]) -> u64 {
    #[derive(Deserialize)]
    struct Item<'a> {
        id: &'a str,
    }
    match fastnbt::from_bytes::<Item<'_>>(stack) {
        Ok(Item { id: TABLET }) => 1,
        Ok(Item { id: PAPER }) => 2,
        _ => 0,
    }
}

fn image<'a>(slots: impl ExactSizeIterator<Item = Option<&'a [u8]>>) -> Option<Slots> {
    if slots.len() != ACCESS.len() {
        return None;
    }
    let mut result = Slots::default();
    for (index, bytes) in slots.enumerate() {
        if let Some(bytes) = bytes {
            *result.get_mut(index)? = Some(bytes.to_vec());
        }
    }
    Some(result)
}

fn commit(event: &mut ManagedChange<'_>, view: &View) -> Option<[Option<&'static str>; 3]> {
    if event.change.player_uuid != view.owner || event.change.inventory != view.inventory() {
        return None;
    }
    if event.change.overflow().len() != 0 {
        return None;
    }
    let before = image(event.change.before_slots()?)?;
    let after = image(event.change.slots())?;
    let returning = inventory_menu::require_return_slot().ok()?.slot(event);
    // Each input slot's mayPickup checks the opposite slot, even for a shift-click.
    for i in 0..2 {
        if before[i] != after[i]
            && before[1 - i].is_some()
            && before[i].is_some()
            && returning != Some(i as u8)
        {
            return None;
        }
    }
    let mut sounds = [None; 3];
    if returning.is_none() {
        for (i, sound) in sounds.iter_mut().enumerate() {
            if before[i] != after[i] {
                *sound = match (i, after[i].is_some()) {
                    (0, true) => Some("tablet_insert"),
                    (0, false) => Some("tablet_remove"),
                    (1, true) => Some("paper_insert"),
                    (1, false) => Some("paper_remove"),
                    (2, false) => Some("codex_remove"),
                    _ => None,
                };
            }
        }
    }
    let _guard = COMMIT.lock().ok()?;
    let mut archive = read(event.change.world)?;
    let key = view.key();
    let saved = archive.menus.remove(&key).unwrap_or_default();
    if !saved
        .iter()
        .zip(&before)
        .all(|(a, b)| a == b || matches!((a,b),(Some(a),Some(b)) if same_stack(a,b)))
    {
        return None;
    }
    if after.iter().any(Option::is_some) {
        archive.menus.insert(key, after);
    }
    let bytes = serde_json::to_vec(&archive).ok()?;
    event.change.commit(*KEY.get()?, &bytes).then_some(sounds)
}

pub(crate) fn change(mut event: ManagedChange<'_>) {
    let Ok(view) = serde_json::from_slice::<View>(event.context) else {
        return;
    };
    let Some(sounds) = commit(&mut event, &view) else {
        return;
    };
    if let Ok(effects) = effects::require() {
        for sound in sounds.into_iter().flatten() {
            effects.play_sound(
                event.change.world,
                view.pos.map(|n| f64::from(n) + 0.5),
                &format!("alexscaves:spelunkery_table_{sound}"),
                SOUND_BLOCKS,
                1.0,
                1.0,
            );
        }
    }
}

// A newly crafted stack can acquire a different compound key order in the host codec.
fn same_stack(a: &[u8], b: &[u8]) -> bool {
    let Ok(first) = fastnbt::from_bytes::<fastnbt::Value>(a) else {
        return false;
    };
    fastnbt::from_bytes::<fastnbt::Value>(b).is_ok_and(|other| first == other)
}

pub(crate) fn action(event: Action<'_>) {
    let _ = finish(event);
}

// Like SpelunkeryTableChangeMessage the client reports pass or fail. Resolve
// the actual inputs and the biome from this player's current server view.
fn finish(event: Action<'_>) -> Option<()> {
    let kind = *MENU.get()?;
    let (_, context) =
        native_screen::require()
            .ok()?
            .context(&event.player, kind, event.inventory)?;
    let view = serde_json::from_slice::<View>(&context).ok()?;
    if view.inventory() != event.inventory || event.quick_move || event.tag > 1 {
        return None;
    }
    let key = *KEY.get()?;
    let expected = player_transactions::require_archive_transfers()
        .ok()?
        .read(event.world, key)??;
    let mut archive: Archive = serde_json::from_slice(&expected).ok()?;
    let owner = view.key();
    let mut slots = archive.menus.remove(&owner)?;
    let tablet = slots[0].take()?;
    if route(&tablet) != 1 || route(slots[1].as_deref()?) != 2 {
        return None;
    }
    let mut dropped = None;
    if event.tag == 1 {
        slots[1] = None;
        archive.tutorials.insert(owner.clone());
        let item = fastnbt::from_bytes(&tablet).ok()?;
        if let Some(biome) = super::cave_biome(&item) {
            let codex = fastnbt::to_bytes(&fastnbt::nbt!({
                "id":super::CODEX,"count":1i32,
                "components":{"minecraft:custom_data":{"CaveBiome":biome}}
            }))
            .ok()?;
            if let Some(existing) = &slots[2] {
                let mut result: std::collections::HashMap<String, fastnbt::Value> =
                    fastnbt::from_bytes(existing).ok()?;
                let stacks = moddedmc_api::stacks::require().ok()?;
                let info = stacks.info(existing)?;
                // The original uses a strict comparison, dropping the last copy.
                if result.get("id") == Some(&fastnbt::Value::String(super::CODEX.into()))
                    && stacks.matches_components(existing, &codex, true, true)?
                    && info.count + 1 < info.max_count
                {
                    result.insert("count".into(), fastnbt::Value::Int((info.count + 1) as i32));
                    slots[2] = Some(fastnbt::to_bytes(&result).ok()?);
                } else {
                    dropped = Some(codex);
                }
            } else {
                slots[2] = Some(codex);
            }
        }
    }
    let mut stacks = slots.to_vec();
    stacks.resize(ACCESS.len(), None);
    if slots.iter().any(Option::is_some) {
        archive.menus.insert(owner, slots);
    }
    let replacement = serde_json::to_vec(&archive).ok()?;
    let drops = block_output::require_archive_drops().ok()?;
    let position = event.player.position();
    let edit = ArchiveEdit {
        key,
        expected: Some(&expected),
        replacement: &replacement,
    };
    // Host locks the live view first, just as it does for a slot edit.
    let result = inventory_menu::require_managed().ok()?.mutate(
        event.world,
        kind,
        event.inventory,
        &ACCESS,
        &stacks,
        || {
            let Ok(_guard) = COMMIT.lock() else {
                return false;
            };
            let outputs: Vec<_> = dropped.as_deref().into_iter().collect();
            drops.spawn(
                event.world,
                [position.x, position.y, position.z],
                &outputs,
                edit,
                None,
            )
        },
    );
    result.then_some(())?;
    if event.tag == 0 {
        failed_translation(event.world, view.pos)?;
    }
    Some(())
}

// ClientProxy.playWorldEvent(5) uses the top face for the eight stone fragments.
fn failed_translation(world: World<'_>, pos: [i32; 3]) -> Option<()> {
    let effects = effects::require().ok()?;
    let [x, y, z] = pos.map(f64::from);
    effects.play_sound(
        world,
        [x + 0.5, y + 0.5, z + 0.5],
        "alexscaves:spelunkery_table_fail",
        SOUND_BLOCKS,
        1.5,
        world.random_float()? * 0.4 + 0.8,
    );
    let stone = CONTENT.get()?.state("minecraft:stone")?;
    for _ in 0..8 {
        effects.particles_with_options(
            world,
            "minecraft:block",
            [
                x + f64::from(world.random_float()?),
                y + 1.0,
                z + f64::from(world.random_float()?),
            ],
            [0.0; 3],
            0.0,
            1,
            ParticleOption::Block(stone),
            None,
        );
    }
    Some(())
}
