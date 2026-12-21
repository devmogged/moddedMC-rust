//! Released instant-use Quill path: mark two corners, then name and convert the actual hand.
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use fastnbt::{ByteArray, Value, nbt};
use moddedmc_api::{
    Menu, MenuButton, Player, Pos,
    content::{World, WorldExtension},
    entities::{ENTITY_IS_PLAYER, EntitiesExtension, Entity},
    interaction::PreUseRay,
    player_transactions::{self, SlotEdit},
};

use super::{KEY, QUILL, SCHEMATIC, template::Template};
const SCREEN: &str = "create:schematic_quill";
const ACTION: &str = "create:schematic_quill/";
const DEFAULT_NAME: &str = "My Schematic";
const MAX_NAME: usize = 64;
const SELECTION_TICKS: u64 = 20 * 60 * 10;

type PlayerId = [u8; 16];
static NEXT_PROMPT: AtomicU64 = AtomicU64::new(1);
static SELECTIONS: LazyLock<Mutex<HashMap<PlayerId, Selection>>> = LazyLock::new(Mutex::default);

struct Prompt {
    nonce: u64,
    slot: u32,
    expected: Vec<u8>,
}

struct Selection {
    actor: i32,
    world: usize,
    expires: u64,
    first: Pos,
    second: Option<Pos>,
    prompt: Option<Prompt>,
}

fn uuid(entity: Entity<'_>) -> Option<PlayerId> {
    moddedmc_api::mobs::require().ok()?.uuid(entity)
}

fn message(entity: Entity<'_>, text: &str) {
    if let Ok(mobs) = moddedmc_api::mobs::require() {
        mobs.message(entity, text, true);
    }
}

fn quill(entity: Entity<'_>, slot: u32) -> Option<Vec<u8>> {
    let saved = entity.player_inventory_stack(slot)?;
    let stack = fastnbt::from_bytes::<Value>(&saved).ok()?;
    (crate::processing_recipes::item_id(&stack) == Some(QUILL)
        && crate::belt_inventory::count(&stack) == 1)
        .then_some(saved)
}

fn bounds(a: Pos, b: Pos) -> (Pos, Pos) {
    (
        Pos {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
            z: a.z.min(b.z),
        },
        Pos {
            x: a.x.max(b.x),
            y: a.y.max(b.y),
            z: a.z.max(b.z),
        },
    )
}

pub(super) fn select(ctx: &PreUseRay<'_>, slot: u32) -> bool {
    let entity = ctx.player;
    let Some(owner) = uuid(entity) else {
        return true;
    };
    let now = moddedmc_api::tick_count();
    let world = ctx.world.id();
    let prompt = {
        let mut all = SELECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, selection| selection.expires > now);
        if ctx.sneaking {
            all.remove(&owner);
            drop(all);
            message(entity, "Removed selection.");
            return true;
        }
        if all
            .get(&owner)
            .is_some_and(|s| s.world != world || s.actor != entity.id())
        {
            all.remove(&owner);
        }
        if let Some(selection) = all.get_mut(&owner) {
            selection.expires = now.saturating_add(SELECTION_TICKS);
            if let Some(second) = selection.second {
                let Some(expected) = quill(entity, slot) else {
                    return true;
                };
                let nonce = NEXT_PROMPT.fetch_add(1, Ordering::Relaxed);
                selection.prompt = Some(Prompt {
                    nonce,
                    slot,
                    expected,
                });
                Some((nonce, bounds(selection.first, second)))
            } else if let Some(pos) = corner(ctx) {
                selection.second = Some(pos);
                drop(all);
                message(entity, "Second position set.");
                return true;
            } else {
                None
            }
        } else if let Some(pos) = corner(ctx) {
            all.insert(
                owner,
                Selection {
                    actor: entity.id(),
                    world,
                    expires: now.saturating_add(SELECTION_TICKS),
                    first: pos,
                    second: None,
                    prompt: None,
                },
            );
            drop(all);
            message(entity, "First position set.");
            return true;
        } else {
            None
        }
    };
    if let Some((nonce, (a, b))) = prompt
        && let Some(player) = entity.as_player()
    {
        show(&player, nonce, a, b);
    } else {
        message(entity, "Select a loaded block.");
    }
    true
}

fn corner(ctx: &PreUseRay<'_>) -> Option<Pos> {
    let (mut pos, face) = ctx.block?;
    let state = ctx.world.block_state(pos)?;
    if face <= 1
        && !moddedmc_api::content::state_properties::require()
            .ok()?
            .get(state)?
            .replaceable
    {
        pos.y = pos.y.checked_add(if face == 0 { -1 } else { 1 })?;
        ctx.world.block_state(pos)?;
    }
    Some(pos)
}

fn show(player: &Player<'_>, nonce: u64, a: Pos, b: Pos) {
    let save = format!("{ACTION}{nonce}/save");
    let edit = format!("{ACTION}{nonce}/name");
    let title = "Schematic Name:";
    let size = format!(
        "Schematic Size: {}x{}x{}",
        i64::from(b.x) - i64::from(a.x) + 1,
        i64::from(b.y) - i64::from(a.y) + 1,
        i64::from(b.z) - i64::from(a.z) + 1
    );
    player.show_menu(&Menu {
        title: title.into(),
        body: size.clone(),
        buttons: vec![
            MenuButton {
                label: "Save and Upload Immediately".into(),
                action: save.clone(),
                tooltip: size.clone(),
            },
            MenuButton {
                label: String::new(),
                action: "moddedmc:pack_screen".into(),
                tooltip: serde_json::json!({
                    "id": SCREEN,
                    "state": {
                        "title": title,
                        "current": size,
                        "initial": DEFAULT_NAME,
                        "hint": "Enter: Save and Upload Immediately",
                        "keyboard_rows": true,
                        "rows": [{
                            "label": "Save and Upload Immediately", "action": save,
                            "typed": edit, "free_text": true, "close": true
                        }]
                    },
                    "actions": {(save): false, (edit.clone()): true},
                    "free_text_actions": [edit]
                })
                .to_string(),
            },
        ],
    });
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, op)) = action
        .strip_prefix(ACTION)
        .and_then(|text| text.split_once('/'))
    else {
        return;
    };
    let Ok(nonce) = nonce.parse::<u64>() else {
        return;
    };
    let name = if op == "save" {
        DEFAULT_NAME
    } else if let Some(name) = op.strip_prefix("name/") {
        let name = name.trim();
        if name.is_empty() { DEFAULT_NAME } else { name }
    } else {
        return;
    };
    if name.encode_utf16().count() > MAX_NAME || name.chars().any(char::is_control) {
        return;
    }
    let _ = player.with_entity_context(|world, entity| {
        let Some(owner) = uuid(entity) else { return };
        let (first, second, prompt) = {
            let mut all = SELECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(s) = all.get_mut(&owner).filter(|s| {
                s.world == world.id()
                    && s.actor == entity.id()
                    && s.expires > moddedmc_api::tick_count()
                    && s.prompt.as_ref().is_some_and(|p| p.nonce == nonce)
            }) else {
                return;
            };
            let (Some(second), Some(prompt)) = (s.second, s.prompt.take()) else {
                return;
            };
            (s.first, second, prompt)
        };
        if !entity.may_build()
            || entity.player_selected_slot() != Some(prompt.slot)
            || quill(entity, prompt.slot).as_deref() != Some(prompt.expected.as_slice())
        {
            return;
        }
        if print(world, entity, &prompt, first, second, name).is_some() {
            SELECTIONS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&owner);
            message(entity, &format!("Saved as {name}"));
        } else {
            message(
                entity,
                "This selection cannot be saved as an ordinary-block Schematic.",
            );
        }
    });
}

fn print(
    world: World<'_>,
    entity: Entity<'_>,
    prompt: &Prompt,
    first: Pos,
    second: Pos,
    name: &str,
) -> Option<()> {
    let content = crate::CONTENT.get()?;
    content
        .require_extension(WorldExtension::BlockEntities)
        .ok()?;
    let host = moddedmc_api::structure_cells::require().ok()?;
    let data = host.capture(world, first, second)?;
    let template = Template::read(&data)?;
    let (min, max) = bounds(first, second);
    if template
        .cells
        .iter()
        .any(|cell| world.block_entity(crate::offset(min, cell.at)).is_some())
    {
        return None;
    }
    let entities = crate::ENTITIES.get()?;
    entities
        .require_extension(EntitiesExtension::Carriers)
        .ok()?;
    if !entities
        .entities_matching(
            world,
            [min.x, min.y, min.z].map(f64::from),
            [max.x, max.y, max.z].map(|n| f64::from(n) + 1.0),
            entity.id(),
            ENTITY_IS_PLAYER,
        )
        .is_empty()
    {
        return None;
    }
    let payload = ByteArray::new(data.into_iter().map(u8::cast_signed).collect());
    let replacement = fastnbt::to_bytes(&nbt!({
        "id": SCHEMATIC, "count": 1_i32,
        "components": {"minecraft:custom_data": {KEY: {
            "Name": name, "Bounds": template.size, "Deployed": 0_i8, "Template": payload
        }}}
    }))
    .ok()?;
    player_transactions::require()
        .ok()?
        .compare(
            world,
            entity,
            &[SlotEdit {
                slot: prompt.slot,
                expected: &prompt.expected,
                replacement: &replacement,
            }],
            None,
        )
        .then_some(())
}
