//! The release's sneak-use Schematic Edit Screen: save one paired pose to the held blueprint.
use fastnbt::Value;
use moddedmc_api::{
    Menu, MenuButton, Player, Pos,
    entities::Entity,
    interaction::PreUseRay,
    player_transactions::{self, SlotEdit},
};
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use super::{
    KEY, SCHEMATIC,
    template::Template,
    transform::{Placement, Transform},
};

const PREFIX: &str = "create:schematic_edit/";
const TITLE: &str = "Schematic Placement";
const SESSION_TICKS: u64 = 1_200;
const HORIZONTAL_LIMIT: i32 = 30_000_000;
static NEXT: AtomicU64 = AtomicU64::new(1);
static EDITS: LazyLock<Mutex<HashMap<[u8; 16], Prompt>>> = LazyLock::new(Mutex::default);

struct Prompt {
    nonce: u64,
    entity: i32,
    world: usize,
    slot: u32,
    expires: u64,
    expected: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    x: String,
    y: String,
    z: String,
    rotation: u8,
    mirror: u8,
}

impl Edit {
    fn placement(&self) -> Option<(Pos, Transform)> {
        let pos = Pos {
            x: self.x.parse().ok()?,
            y: self.y.parse().ok()?,
            z: self.z.parse().ok()?,
        };
        if !(-HORIZONTAL_LIMIT..=HORIZONTAL_LIMIT).contains(&pos.x)
            || !(-HORIZONTAL_LIMIT..=HORIZONTAL_LIMIT).contains(&pos.z)
        {
            return None;
        }
        Some((pos, Transform::new(self.mirror, self.rotation)?))
    }
}

fn uuid(entity: Entity<'_>) -> Option<[u8; 16]> {
    moddedmc_api::mobs::require().ok()?.uuid(entity)
}

fn schematic(stack: &mut Value) -> Option<&mut HashMap<String, Value>> {
    if crate::processing_recipes::item_id(stack) != Some(SCHEMATIC)
        || crate::belt_inventory::count(stack) != 1
    {
        return None;
    }
    fn compound(v: &mut Value) -> Option<&mut HashMap<String, Value>> {
        match v {
            Value::Compound(map) => Some(map),
            _ => None,
        }
    }
    let components = compound(compound(stack)?.get_mut("components")?)?;
    let data = compound(components.get_mut("minecraft:custom_data")?)?;
    compound(data.get_mut(KEY)?)
}

fn template(settings: &HashMap<String, Value>) -> Option<Template> {
    let Value::ByteArray(payload) = settings.get("Template")? else {
        return None;
    };
    let bytes: Vec<u8> = payload.iter().copied().map(i8::cast_unsigned).collect();
    Template::read(&bytes)
}

pub(super) fn open(ctx: &PreUseRay<'_>, slot: u32) -> bool {
    prepare(ctx, slot).unwrap_or(false)
}

fn prepare(ctx: &PreUseRay<'_>, slot: u32) -> Option<bool> {
    let owner = uuid(ctx.player)?;
    let player = ctx.player.as_player()?;
    let expected = ctx.player.player_inventory_stack(slot)?;
    let mut stack: Value = fastnbt::from_bytes(&expected).ok()?;
    let settings = schematic(&mut stack)?;
    template(settings)?;
    let transform = Transform::read(settings)?;
    let xyz = match settings.get("Deployed")? {
        Value::Byte(1) => {
            let Value::List(anchor) = settings.get("Anchor")? else {
                return None;
            };
            let [Value::Int(x), Value::Int(y), Value::Int(z)] = anchor.as_slice() else {
                return None;
            };
            [*x, *y, *z]
        }
        Value::Byte(0) => {
            let at = player.position();
            [
                at.x.floor() as i32,
                at.y.floor() as i32,
                at.z.floor() as i32,
            ]
        }
        _ => return None,
    };
    let nonce = NEXT.fetch_add(1, Ordering::Relaxed);
    let now = moddedmc_api::tick_count();
    {
        let mut edits = EDITS.lock().unwrap_or_else(PoisonError::into_inner);
        edits.retain(|_, edit| edit.expires > now);
        edits.insert(
            owner,
            Prompt {
                nonce,
                entity: ctx.player.id(),
                world: ctx.world.id(),
                slot,
                expires: now.saturating_add(SESSION_TICKS),
                expected,
            },
        );
    }
    let action = format!("{PREFIX}{nonce}/apply");
    player.show_menu(&Menu {
        title: TITLE.into(),
        body: "Set the blueprint's position, rotation and mirror in the placement screen.".into(),
        buttons: vec![MenuButton {
            label: String::new(),
            action: "moddedmc:pack_screen".into(),
            tooltip: serde_json::json!({
                "id": "create:schematic_edit",
                "state": {
                    "title": TITLE,
                    "label_x": "X",
                    "label_y": "Y",
                    "label_z": "Z",
                    "label_rotation": "Rotation (scroll)",
                    "label_mirror": "Mirror (scroll)",
                    "x": xyz[0].to_string(),
                    "y": xyz[1].to_string(),
                    "z": xyz[2].to_string(),
                    "rotation": transform.rotation as u8,
                    "mirror": transform.mirror as u8,
                    "apply": action
                },
                "actions": {(action.clone()): true},
                "free_text_actions": [action]
            })
            .to_string(),
        }],
    });
    Some(true)
}

fn apply(stack: &mut Value, anchor: Pos, transform: Transform) -> Option<Vec<u8>> {
    let settings = schematic(stack)?;
    if !transform.supported() {
        return None;
    }
    Placement::new(anchor, transform, template(settings)?.size)?;
    settings.insert("Deployed".into(), Value::Byte(1));
    settings.insert("Rotation".into(), Value::Byte(transform.rotation as i8));
    settings.insert("Mirror".into(), Value::Byte(transform.mirror as i8));
    settings.insert(
        "Anchor".into(),
        Value::List(
            [anchor.x, anchor.y, anchor.z]
                .into_iter()
                .map(Value::Int)
                .collect(),
        ),
    );
    fastnbt::to_bytes(stack).ok()
}

pub(super) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, payload)) = action
        .strip_prefix(PREFIX)
        .and_then(|action| action.split_once("/apply/"))
        .and_then(|(nonce, payload)| Some((nonce.parse::<u64>().ok()?, payload)))
    else {
        return;
    };
    let Some((anchor, transform)) = serde_json::from_str::<Edit>(payload)
        .ok()
        .and_then(|edit| edit.placement())
    else {
        player.action_bar("Enter valid schematic coordinates.");
        return;
    };
    let _ = player.with_entity_context(|world, entity| {
        if !entity.may_build() {
            return;
        }
        let Some(owner) = uuid(entity) else { return };
        let prompt = {
            let mut edits = EDITS.lock().unwrap_or_else(PoisonError::into_inner);
            if !edits.get(&owner).is_some_and(|edit| {
                edit.nonce == nonce
                    && edit.entity == entity.id()
                    && edit.world == world.id()
                    && edit.expires > moddedmc_api::tick_count()
                    && Some(edit.slot) == entity.player_selected_slot()
            }) {
                return;
            }
            edits.remove(&owner)
        };
        let Some(prompt) = prompt else { return };
        let Some(replacement) = fastnbt::from_bytes::<Value>(&prompt.expected)
            .ok()
            .and_then(|mut stack| apply(&mut stack, anchor, transform))
        else {
            return;
        };
        if let Ok(api) = player_transactions::require() {
            let _ = api.compare(
                world,
                entity,
                &[SlotEdit {
                    slot: prompt.slot,
                    expected: &prompt.expected,
                    replacement: &replacement,
                }],
                None,
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_fields_keep_release_enum_order_and_reject_invalid_positions() {
        let mut edit: Edit =
            serde_json::from_str(r#"{"x":"-9","y":"112","z":"78","mirror":2,"rotation":1}"#)
                .unwrap();
        let (pos, transform) = edit.placement().unwrap();
        assert_eq!(
            pos,
            Pos {
                x: -9,
                y: 112,
                z: 78
            }
        );
        assert_eq!(transform.forward([3, 0, 1]), [-1, 0, -3]);
        edit.y = "2147483648".into();
        assert!(edit.placement().is_none());
        edit.y = "112".into();
        edit.mirror = 7;
        assert!(edit.placement().is_none());
    }
}
