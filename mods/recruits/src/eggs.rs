//! The seven pinned upstream spawn eggs, with stock-client item models.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    commands::{Argument, Commands, Node},
    entities::ENTITY_ALIVE,
    interaction::{Interaction, UseOnBlock, UseResult},
    items::{self, Item},
    player_transactions::{self, SlotEdit},
};

use crate::model::{Aggression, Class, MAX_EQUIPMENT_ITEM_BYTES, Order, Recruit};
use fastnbt::Value;
use std::collections::HashMap;

type Nbt = HashMap<String, Value>;

fn compound(value: &Value) -> Option<&Nbt> {
    match value {
        Value::Compound(fields) => Some(fields),
        _ => None,
    }
}

fn number(value: &Value) -> Option<f64> {
    Some(match value {
        Value::Byte(n) => f64::from(*n),
        Value::Short(n) => f64::from(*n),
        Value::Int(n) => f64::from(*n),
        Value::Long(n) => *n as f64,
        Value::Float(n) => f64::from(*n),
        Value::Double(n) => *n,
        _ => return None,
    })
}

fn uuid(value: &Value) -> Option<[u8; 16]> {
    let Value::IntArray(words) = value else {
        return None;
    };
    if words.len() != 4 {
        return None;
    }
    let mut bytes = [0; 16];
    for (dst, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words.iter()) {
        dst.copy_from_slice(&word.to_be_bytes());
    }
    Some(bytes)
}

fn item(fields: &Nbt) -> Option<Vec<u8>> {
    let mut fields = fields.clone();
    fields.remove("Slot");
    let raw = fastnbt::to_bytes(&fields).ok()?;
    (raw.len() <= MAX_EQUIPMENT_ITEM_BYTES
        && crate::model::item_id(&raw).is_some_and(|id| id != "minecraft:air")
        && crate::model::stack_count(&raw).is_some())
    .then_some(raw)
}

fn restored(
    egg_class: Class,
    raw: &[u8],
    dimension: Option<&str>,
    create: impl FnOnce(Class) -> Recruit,
) -> (Recruit, Option<String>) {
    let stack = fastnbt::from_bytes::<Nbt>(raw).ok();
    let tag = stack
        .as_ref()
        .and_then(|stack| {
            stack
                .get("components")
                .and_then(compound)
                .and_then(|fields| fields.get("minecraft:entity_data"))
                .or_else(|| {
                    stack
                        .get("tag")
                        .and_then(compound)
                        .and_then(|fields| fields.get("EntityTag"))
                })
                .or_else(|| stack.get("EntityTag"))
        })
        .and_then(compound);
    let class = tag
        .and_then(|tag| tag.get("RecruitsType").or_else(|| tag.get("id")))
        .and_then(|field| match field {
            Value::String(id) => Class::from_id(id),
            _ => None,
        })
        .filter(|kind| EGGS.iter().any(|(egg, _)| egg == kind))
        .unwrap_or(egg_class);
    let mut state = create(class);
    let Some(tag) = tag.filter(|tag| !tag.is_empty()) else {
        return (state, None);
    };
    let get = |key: &str| tag.get(key).and_then(number).filter(|n| n.is_finite());
    let int = |key: &str, max: u32| get(key).map(|n| n.clamp(0., f64::from(max)) as u32);
    let id = |key: &str| tag.get(key).and_then(uuid);
    let flag = |key: &str| get(key).is_some_and(|n| n != 0.);
    let pos = |prefix: &str| {
        let coord = |axis| {
            get(&format!("{prefix}{axis}"))
                .filter(|n| n.abs() < 30_000_000.)
                .map(|n| n as i32)
        };
        Some([coord("X")?, coord("Y")?, coord("Z")?])
    };
    if let Some(owner) = id("OwnerUUID").filter(|_| get("isOwned").is_none() || flag("isOwned")) {
        state.owner = Some(owner);
    }
    state.group = id("Group");
    if state.owner.is_none()
        && let Some(Value::String(team)) = tag.get("Team")
        && !team.is_empty()
        && team.len() <= 32
        && team
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        state.retained_faction = Some(team.clone());
    }
    if let Some(order) = int("FollowState", 255).and_then(|n| Order::decode(n as u8)) {
        state.order = order;
    }
    if let Some(aggro) = int("AggroState", 255).and_then(|n| Aggression::decode(n as u8)) {
        state.aggression = aggro;
    }
    state.level = int("Level", u32::from(crate::config::MAX_XP_LEVEL))
        .map_or(state.level, |n| n.max(1) as u16);
    state.xp = int("Xp", crate::config::MAX_XP_THRESHOLD).unwrap_or(state.xp);
    state.kills = int("Kills", u32::MAX).unwrap_or(state.kills);
    state.restore_needs(get("Hunger"), get("Moral"));
    state.cost = int("Cost", u32::from(u16::MAX)).map_or(state.cost, |n| n as u16);
    state.color = int("Color", 15).map_or(state.color, |n| n as u8);
    state.force_shield = flag("ShouldBlock");
    state.remembered_mount = id("MountUUID");
    if flag("ShouldMovePos")
        && let Some(target) = pos("MovePos")
    {
        state.order = Order::Wander;
        state.move_target = Some(target);
    }
    if state.owner.is_some()
        && flag("ShouldProtect")
        && let Some(target) = id("ProtectUUID")
    {
        state.order = Order::Protect;
        state.move_target = None;
        state.target_order = Some(crate::orders::TargetOrder::Protect(target));
    }
    if state.owner.is_some()
        && flag("ShouldMount")
        && let Some(target) = id("MountUUID")
    {
        state.order = Order::Hold;
        state.move_target = None;
        state.target_order = Some(crate::orders::TargetOrder::Mount(target, 10));
    }
    if let (Some([x, y, z]), Some(dimension)) = (pos("UpkeepPos"), dimension) {
        state.upkeep = Some(crate::upkeep::Upkeep {
            position: Pos { x, y, z },
            dimension: dimension.to_owned(),
            cooldown: int("UpkeepTimer", 3000)
                .or_else(|| int("upkeepTimer", 3000))
                .unwrap_or_default() as u16,
            forced: false,
            entity: id("UpkeepUUID"),
        });
    }
    // RecruitsSpawnEgg.fillRecruit creates an empty inventory before applying
    // Items, then overlays nonempty ArmorItems and both explicit HandItems.
    state.equipment = Default::default();
    state.arrows = 0;
    if let Some(Value::List(items)) = tag.get("Items") {
        for fields in items.iter().filter_map(compound) {
            let Some(slot) = fields.get("Slot").and_then(number).map(|n| n as usize) else {
                continue;
            };
            let Some(raw) = item(fields) else { continue };
            if slot < 6 {
                state.equipment[5 - slot] = Some(raw);
            } else if slot < 15 {
                if crate::model::item_id(&raw).as_deref() == Some("minecraft:arrow") {
                    let count = crate::model::stack_count(&raw).unwrap_or_default();
                    state.add_arrows(count);
                } else if moddedmc_api::stacks::require_inspection()
                    .ok()
                    .and_then(|inspection| inspection.food(&raw))
                    .is_some()
                    && state.food_reserve.len() < 8
                    && state.food_reserve.len() + state.spare_equipment.len() < 9
                    && state.encode().len() + raw.len() + 5 <= moddedmc_api::mobs::MAX_STATE - 512
                {
                    state.food_reserve.push(raw);
                } else {
                    state.stock_equipment(raw);
                }
            }
        }
    }
    // RecruitsSpawnEgg.java:199–205 resolves each nonempty armor stack's
    // actual equipment slot rather than trusting its index in ArmorItems.
    if let Some(Value::List(items)) = tag.get("ArmorItems") {
        for raw in items.iter().filter_map(compound).filter_map(item) {
            if let Some(id) = crate::model::item_id(&raw) {
                let slot = crate::units::equipment_slot(&id, &raw).unwrap_or(0);
                state.equipment[slot] = Some(raw);
            }
        }
    }
    if let Some(Value::List(items)) = tag.get("HandItems") {
        for (slot, value) in items.iter().take(2).enumerate() {
            state.equipment[slot] = compound(value).and_then(item);
        }
    }
    let name = match tag.get("Name") {
        Some(Value::String(name)) if !name.is_empty() => Some(name.clone()),
        _ => None,
    };
    (state, name)
}

pub(crate) const ADMIN_SPAWN: u64 = 1313;
pub(crate) const ADMIN_WRITE: u64 = 1314;
const EGGS: [(Class, &str); 7] = [
    (Class::Recruit, "Recruit Spawn Egg"),
    (Class::Shieldman, "Recruit Shieldman Spawn Egg"),
    (Class::Bowman, "Bowman Spawn Egg"),
    (Class::Crossbowman, "Crossbowman Spawn Egg"),
    (Class::Horseman, "Horseman Spawn Egg"),
    (Class::Nomad, "Nomad Spawn Egg"),
    (Class::Noble, "Villager Noble Spawn Egg"),
];

fn class(id: &str) -> Option<Class> {
    let kind = Class::from_id(id.strip_suffix("_spawn_egg")?)?;
    EGGS.iter().any(|(class, _)| *class == kind).then_some(kind)
}

// MessageWriteSpawnEgg copies the six ordinary soldier classes into an
// operator's empty hand. It does not despawn or transfer the original.
fn written_egg(state: &Recruit, name: String, team: Option<String>) -> Option<Vec<u8>> {
    let id = format!("{}_spawn_egg", state.class.profile().id);
    if state.class == Class::Noble || class(&id).is_none() {
        return None;
    }
    let mut tag = Nbt::from([
        // The native typed entity-data codec resolves vanilla entity IDs;
        // the custom recruit ID is carried in a separate preserved NBT field.
        (
            "id".into(),
            Value::String(state.class.profile().carrier.into()),
        ),
        (
            "RecruitsType".into(),
            Value::String(state.class.profile().id.into()),
        ),
        ("Name".into(), Value::String(name)),
        (
            "FollowState".into(),
            Value::Int(i32::from(state.order.encode())),
        ),
        (
            "AggroState".into(),
            Value::Int(i32::from(state.aggression.encode())),
        ),
        ("Level".into(), Value::Int(i32::from(state.level))),
        ("Xp".into(), Value::Int(i32::try_from(state.xp).ok()?)),
        ("Kills".into(), Value::Long(i64::from(state.kills))),
        ("Hunger".into(), Value::Float(state.hunger_value())),
        ("Moral".into(), Value::Float(state.morale_value())),
        ("Cost".into(), Value::Int(i32::from(state.cost))),
        ("Color".into(), Value::Int(i32::from(state.color))),
        (
            "isOwned".into(),
            Value::Byte(i8::from(state.owner.is_some())),
        ),
        (
            "ShouldFollow".into(),
            Value::Byte(i8::from(state.order == Order::Follow)),
        ),
        (
            "ShouldBlock".into(),
            Value::Byte(i8::from(state.force_shield)),
        ),
    ]);
    let mut put_uuid = |key: &str, value: Option<[u8; 16]>| {
        if let Some(value) = value {
            tag.insert(
                key.into(),
                Value::IntArray(fastnbt::IntArray::new(
                    value
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|word| i32::from_be_bytes(*word))
                        .collect(),
                )),
            );
        }
    };
    put_uuid("OwnerUUID", state.owner);
    put_uuid("Group", state.group);
    put_uuid("MountUUID", state.remembered_mount);
    use crate::orders::TargetOrder;
    match state.target_order {
        Some(TargetOrder::Protect(target)) => {
            put_uuid("ProtectUUID", Some(target));
        }
        Some(TargetOrder::Mount(target, _)) => {
            put_uuid("MountUUID", Some(target));
        }
        _ => {}
    }
    put_uuid(
        "UpkeepUUID",
        state.upkeep.as_ref().and_then(|upkeep| upkeep.entity),
    );
    if let Some(team) = team.or_else(|| state.retained_faction.clone()) {
        tag.insert("Team".into(), Value::String(team));
    }
    tag.insert(
        "ShouldProtect".into(),
        Value::Byte(i8::from(matches!(
            state.target_order,
            Some(TargetOrder::Protect(_))
        ))),
    );
    tag.insert(
        "ShouldMount".into(),
        Value::Byte(i8::from(matches!(
            state.target_order,
            Some(TargetOrder::Mount(..))
        ))),
    );
    tag.insert(
        "ShouldMovePos".into(),
        Value::Byte(i8::from(state.move_target.is_some())),
    );
    for (prefix, pos) in [
        ("MovePos", state.move_target),
        (
            "UpkeepPos",
            state
                .upkeep
                .as_ref()
                .map(|u| [u.position.x, u.position.y, u.position.z]),
        ),
    ] {
        if let Some(pos) = pos {
            for (axis, coordinate) in ["X", "Y", "Z"].into_iter().zip(pos) {
                tag.insert(format!("{prefix}{axis}"), Value::Int(coordinate));
            }
        }
    }
    if let Some(upkeep) = &state.upkeep {
        tag.insert("upkeepTimer".into(), Value::Int(i32::from(upkeep.cooldown)));
    }
    let mut items = Vec::new();
    let mut append = |slot: usize, raw: &[u8]| -> Option<()> {
        let mut fields: Nbt = fastnbt::from_bytes(raw).ok()?;
        fields.insert("Slot".into(), Value::Byte(i8::try_from(slot).ok()?));
        items.push(Value::Compound(fields));
        Some(())
    };
    for (slot, raw) in state.equipment.iter().rev().enumerate() {
        if let Some(raw) = raw {
            append(slot, raw)?;
        }
    }
    let arrows = state.arrow_stack();
    let reserve = state
        .food_reserve
        .iter()
        .chain(&state.spare_equipment)
        .chain(arrows.iter());
    for (slot, raw) in reserve.enumerate() {
        // Never silently omit a native reserve that exceeds the Java layout.
        if slot >= 9 {
            return None;
        }
        append(slot + 6, raw)?;
    }
    tag.insert("Items".into(), Value::List(items));
    fastnbt::to_bytes(&Nbt::from([
        ("id".into(), Value::String(id)),
        ("count".into(), Value::Int(1)),
        (
            "components".into(),
            Value::Compound(Nbt::from([(
                "minecraft:entity_data".into(),
                Value::Compound(tag),
            )])),
        ),
    ]))
    .ok()
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    interaction: Interaction,
) -> Result<(), RegistrationError> {
    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (class, label) in EGGS {
        items.add_item(
            reg,
            &Item {
                id: &format!("{}_spawn_egg", class.profile().id),
                display_name: label,
                carrier: "minecraft:villager_spawn_egg",
                model: "minecraft:item/villager_spawn_egg",
            },
        )?;
    }
    interaction.on_use_on_block(reg, use_egg)
}

fn destination(pos: Pos, face: u8) -> Option<Pos> {
    let [x, y, z] = *[
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(face))?;
    Some(Pos {
        x: pos.x.checked_add(x)?,
        y: pos.y.checked_add(y)?,
        z: pos.z.checked_add(z)?,
    })
}

fn use_egg(ctx: &mut UseOnBlock<'_>) -> UseResult {
    let Some(class) = class(ctx.item) else {
        return UseResult::Pass;
    };
    if ctx.stack.count() == 0 {
        return UseResult::Fail;
    }
    let Some(pos) = destination(ctx.position, ctx.face) else {
        return UseResult::Fail;
    };
    if ![0, 1].into_iter().all(|dy| {
        pos.y.checked_add(dy).is_some_and(|y| {
            ctx.world
                .collision_shape(Pos { y, ..pos })
                .is_some_and(|shape| shape.is_empty())
        })
    }) {
        return UseResult::Fail;
    }
    let position = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ];
    let (state, name) = restored(
        class,
        &ctx.stack.read().unwrap_or_default(),
        ctx.world.dimension_id(),
        |kind| Recruit::new_in_world(kind, position, ctx.world),
    );
    let name = name.map(|name| serde_json::json!({"text": name}).to_string());
    if crate::units::spawn_hired(ctx.world, &state, name.as_deref()).is_none() {
        return UseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    UseResult::Success
}

pub(crate) fn register_admin(nodes: &mut Vec<Node<'static>>, root: u32) {
    let parent = nodes.len() as u32;
    nodes.extend([
        Node {
            parent: Some(root),
            name: "debugManager",
            argument: Argument::Literal,
            tag: None,
        },
        Node {
            parent: Some(parent),
            name: "spawnFromEgg",
            argument: Argument::Literal,
            tag: None,
        },
        Node {
            parent: Some(parent + 1),
            name: "Amount",
            argument: Argument::Integer { min: 0, max: 1024 },
            tag: Some(ADMIN_SPAWN),
        },
        Node {
            parent: Some(parent),
            name: "writeSpawnEgg",
            argument: Argument::Literal,
            tag: None,
        },
        Node {
            parent: Some(parent + 3),
            name: "recruit",
            argument: Argument::Entity,
            tag: Some(ADMIN_WRITE),
        },
    ]);
}

pub(crate) fn write_command(command: moddedmc_api::Command<'_>, commands: Commands) -> i32 {
    let (Some(player), Some(mobs), Some(entities)) =
        (command.player, crate::MOBS.get(), crate::ENTITIES.get())
    else {
        return 0;
    };
    let mut target = None;
    if !commands.select(&command, "recruit", Argument::Entity, |_, mob, _| {
        target = mobs.uuid(mob);
    }) {
        return 0;
    }
    let Some(target) = target else { return 0 };
    let written = player
        .with_entity_context(|world, sender| {
            let slot = sender.player_selected_slot()?;
            if sender.player_inventory_stack(slot).is_some() {
                return None;
            }
            let id = mobs.by_uuid(world, &target)?;
            let body = sender.body()?;
            if !entities
                .entities_matching(
                    world,
                    body.min.map(|v| v - 64.0),
                    body.max.map(|v| v + 64.0),
                    -1,
                    moddedmc_api::entities::ENTITY_HANGING
                        | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
                )
                .contains(&id)
            {
                return None;
            }
            let egg = entities.with_entity(world, id, |mob| {
                if mob.flags() & ENTITY_ALIVE == 0 {
                    return None;
                }
                let state = crate::units::read_state(mob)?;
                written_egg(&state, mob.display_name()?, mobs.team(mob))
            })??;
            Some(player_transactions::require().ok()?.compare(
                world,
                sender,
                &[SlotEdit {
                    slot,
                    expected: &[],
                    replacement: &egg,
                }],
                None,
            ))
        })
        .flatten()
        .unwrap_or(false);
    command.reply(if written {
        "Wrote recruit to spawn egg"
    } else {
        "Select a nearby living recruit and empty your main hand"
    });
    i32::from(written)
}

pub(crate) fn command(command: moddedmc_api::Command<'_>, commands: Commands) -> i32 {
    let Some(player) = command.player else {
        return 0;
    };
    let Some(amount) = commands.integer(&command, "Amount") else {
        return 0;
    };
    let result = player
        .with_entity_context(|world, entity| {
            let stack = entity
                .player_selected_slot()
                .and_then(|slot| entity.player_inventory_stack(slot))?;
            let class = class(&crate::model::item_id(&stack)?)?;
            let position = entity.view()?.position;
            let mut count = 0;
            for _ in 0..amount {
                let (state, name) = restored(class, &stack, world.dimension_id(), |kind| {
                    Recruit::new_in_world(kind, position, world)
                });
                let name = name.map(|name| serde_json::json!({"text": name}).to_string());
                if crate::units::spawn_hired(world, &state, name.as_deref()).is_none() {
                    break;
                }
                count += 1;
            }
            Some(count)
        })
        .flatten();
    match result {
        Some(count) => {
            command.reply(&format!("Spawned {count} recruits from egg"));
            i32::from(count == amount)
        }
        None => {
            command.reply("Hold a Recruits spawn egg");
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn egg_entity_data_restores_recruit_without_reusing_position() {
        let tag = Nbt::from([
            ("Name".into(), Value::String("Veteran".into())),
            ("Level".into(), Value::Int(7)),
            ("Xp".into(), Value::Int(42)),
            ("Hunger".into(), Value::Float(72.5)),
            (
                "OwnerUUID".into(),
                Value::IntArray(fastnbt::IntArray::new(vec![1, 2, 3, 4])),
            ),
            ("FollowState".into(), Value::Int(1)),
            (
                "HandItems".into(),
                Value::List(vec![Value::Compound(Nbt::from([
                    ("id".into(), Value::String("minecraft:iron_sword".into())),
                    ("count".into(), Value::Int(1)),
                ]))]),
            ),
        ]);
        let raw = fastnbt::to_bytes(&Nbt::from([(
            "components".into(),
            Value::Compound(Nbt::from([(
                "minecraft:entity_data".into(),
                Value::Compound(tag),
            )])),
        )]))
        .unwrap();
        let (state, name) = restored(Class::Recruit, &raw, None, |kind| {
            Recruit::new(kind, [3., 4., 5.])
        });
        assert_eq!(name.as_deref(), Some("Veteran"));
        assert_eq!((state.level, state.xp, state.hunger), (7, 42, 72));
        assert_eq!(state.owner.unwrap()[3], 1);
        assert_eq!(state.order, Order::Follow);
        assert_eq!(state.anchor, [3., 4., 5.]);
        assert_eq!(
            crate::model::item_id(state.equipment[0].as_ref().unwrap()).as_deref(),
            Some("minecraft:iron_sword")
        );
        assert_eq!(Recruit::decode(&state.encode()), Some(state));
    }

    #[test]
    fn released_egg_keeps_fractional_needs_and_explicit_inventory() {
        let boots = Nbt::from([
            ("Slot".into(), Value::Byte(3)),
            ("id".into(), Value::String("minecraft:iron_boots".into())),
            ("count".into(), Value::Int(1)),
        ]);
        let tag = Nbt::from([
            ("Hunger".into(), Value::Float(50.5)),
            ("Moral".into(), Value::Float(39.75)),
            ("Items".into(), Value::List(vec![Value::Compound(boots)])),
            (
                "ArmorItems".into(),
                Value::List(vec![Value::Compound(Nbt::new())]),
            ),
        ]);
        let raw =
            fastnbt::to_bytes(&Nbt::from([("EntityTag".into(), Value::Compound(tag))])).unwrap();
        let (state, _) = restored(Class::Recruit, &raw, None, |kind| {
            Recruit::new(kind, [0.; 3])
        });
        let state = Recruit::decode(&state.encode()).unwrap();
        assert_eq!(state.morale_value(), 39.75);
        assert!(!state.needs_to_eat(20., 20., false));
        assert!(state.equipment[0].is_none());
        assert_eq!(
            crate::model::item_id(state.equipment[2].as_ref().unwrap()).as_deref(),
            Some("minecraft:iron_boots")
        );

        let (plain, _) = restored(Class::Recruit, &[], None, |kind| {
            Recruit::new(kind, [0.; 3])
        });
        assert!(plain.equipment[0].is_some());
    }

    #[test]
    fn pinned_egg_ids_resolve_only_registered_classes() {
        for (kind, _) in EGGS {
            assert_eq!(
                class(&format!("{}_spawn_egg", kind.profile().id)),
                Some(kind)
            );
        }
        assert_eq!(class("recruits:captain_spawn_egg"), None);
        assert_eq!(class("minecraft:villager_spawn_egg"), None);
    }

    #[test]
    fn armor_overlay_uses_equipment_type_and_hand_overlay_is_explicit() {
        let stack = |id: &str, slot: Option<i8>| {
            let mut fields = Nbt::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(1)),
            ]);
            if let Some(slot) = slot {
                fields.insert("Slot".into(), Value::Byte(slot));
            }
            Value::Compound(fields)
        };
        let tag = Nbt::from([
            (
                "Items".into(),
                Value::List(vec![
                    stack("minecraft:iron_sword", Some(5)),
                    stack("minecraft:iron_boots", Some(3)),
                ]),
            ),
            (
                "ArmorItems".into(),
                Value::List(vec![
                    stack("minecraft:diamond_helmet", None),
                    stack("minecraft:air", None),
                    stack("minecraft:golden_chestplate", None),
                ]),
            ),
            (
                "HandItems".into(),
                Value::List(vec![
                    Value::Compound(Nbt::new()),
                    stack("minecraft:shield", None),
                ]),
            ),
        ]);
        let raw =
            fastnbt::to_bytes(&Nbt::from([("EntityTag".into(), Value::Compound(tag))])).unwrap();
        let (state, _) = restored(Class::Recruit, &raw, None, |kind| {
            Recruit::new(kind, [0.; 3])
        });
        let id = |slot: usize| {
            state.equipment[slot]
                .as_deref()
                .and_then(crate::model::item_id)
        };
        assert_eq!(id(0), None);
        assert_eq!(id(1).as_deref(), Some("minecraft:shield"));
        assert_eq!(id(2).as_deref(), Some("minecraft:iron_boots"));
        assert_eq!(id(3), None);
        assert_eq!(id(4).as_deref(), Some("minecraft:golden_chestplate"));
        assert_eq!(id(5).as_deref(), Some("minecraft:diamond_helmet"));
    }

    #[test]
    fn written_egg_restores_owner_equipment_and_fractional_needs() {
        let mut source = Recruit::new(Class::Shieldman, [0.; 3]);
        source.owner = Some([0x81; 16]);
        source.group = Some([0x42; 16]);
        source.remembered_mount = Some([0x43; 16]);
        source.order = Order::Follow;
        source.aggression = Aggression::Raid;
        source.level = 5;
        source.xp = 50;
        source.kills = 37;
        source.restore_needs(Some(61.5), Some(87.75));
        source.add_arrows(16);
        let raw = written_egg(&source, "Veteran".into(), None).unwrap();
        let stack: Nbt = fastnbt::from_bytes(&raw).unwrap();
        let data = stack
            .get("components")
            .and_then(compound)
            .unwrap()
            .get("minecraft:entity_data")
            .and_then(compound)
            .unwrap();
        assert_eq!(
            data.get("id"),
            Some(&Value::String("minecraft:villager".into()))
        );
        assert_eq!(
            data.get("RecruitsType"),
            Some(&Value::String("recruits:recruit_shieldman".into()))
        );
        let (restored, name) = restored(Class::Recruit, &raw, None, |kind| {
            Recruit::new(kind, [10.; 3])
        });
        assert_eq!(name.as_deref(), Some("Veteran"));
        assert_eq!(restored.class, source.class);
        assert_eq!(restored.owner, source.owner);
        assert_eq!(restored.group, source.group);
        assert_eq!(restored.remembered_mount, source.remembered_mount);
        assert_eq!(restored.order, source.order);
        assert_eq!(restored.aggression, source.aggression);
        assert_eq!(restored.level, source.level);
        assert_eq!(restored.xp, source.xp);
        assert_eq!(restored.kills, source.kills);
        assert_eq!(restored.hunger_value(), source.hunger_value());
        assert_eq!(restored.morale_value(), source.morale_value());
        for (actual, expected) in restored.equipment.iter().zip(&source.equipment) {
            assert_eq!(
                actual.as_deref().and_then(crate::model::item_id),
                expected.as_deref().and_then(crate::model::item_id)
            );
        }
        assert_eq!(restored.arrows, source.arrows);
        assert_eq!(restored.anchor, [10.; 3]);
        assert!(written_egg(&Recruit::new(Class::Noble, [0.; 3]), String::new(), None).is_none());
    }
}
