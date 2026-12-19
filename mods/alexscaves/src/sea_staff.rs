//! Survival-owned Sea Staff casting from Alex's Caves 2.0.2.
use std::{collections::HashMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    carried_item_ticks::{self, CarriedItem, InventoryTick},
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_PLAYERS},
    entities::{
        self, ENTITY_ALIVE, ENTITY_LIVING, ENTITY_NON_LIVING, EntitiesExtension, Entity, EntityView,
    },
    equipment,
    interaction::{ItemUse, ItemUseResult, ItemUseStagePhase},
    mobs, player_swing,
    player_transactions::{self, SlotEdit},
    stacks,
};

use crate::abyssal_water_bolt::{self, StaffBolt};

pub(crate) const ID: &str = "alexscaves:sea_staff";
const SIGHT: f64 = 128.;
const REPAIR_CHANCE: f32 = 0.02;
static BUBBLE_COLUMNS: OnceLock<[u32; 2]> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::ClipColliders)?;
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::RainExposure)?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::PlayerInventory)?;
    entities.require_extension(EntitiesExtension::PlayerFlight)?;
    equipment::require()?.require_living_actions()?;
    carried_item_ticks::require()?;
    player_transactions::require()?;
    if let (Some(up), Some(down)) = (
        content.state("minecraft:bubble_column[drag=false]"),
        content.state("minecraft:bubble_column[drag=true]"),
    ) {
        let _ = BUBBLE_COLUMNS.set([up, down]);
    }
    stacks::require()?.require_damage()?;
    player_swing::require()?;
    Ok(())
}

#[derive(Default)]
struct Enchantments {
    seek_level: u8,
    triple: bool,
    bubble: bool,
    ricochet: bool,
    seapairing: bool,
}

fn enchantments(archive: &[u8]) -> Enchantments {
    let Ok(root) = fastnbt::from_bytes::<HashMap<String, Value>>(archive) else {
        return Enchantments::default();
    };
    let Some(Value::Compound(components)) = root.get("components") else {
        return Enchantments::default();
    };
    let Some(Value::Compound(levels)) = components.get("minecraft:enchantments") else {
        return Enchantments::default();
    };
    fn get(levels: &HashMap<String, Value>, id: &str) -> u8 {
        match levels.get(id) {
            Some(Value::Int(n)) => (*n).clamp(0, u8::MAX.into()) as u8,
            _ => 0,
        }
    }
    Enchantments {
        seek_level: get(levels, "alexscaves:soak_seeking"),
        triple: get(levels, "alexscaves:triple_splash") > 0,
        bubble: get(levels, "alexscaves:enveloping_bubble") > 0,
        ricochet: get(levels, "alexscaves:bouncing_bolt") > 0,
        seapairing: get(levels, "alexscaves:seapairing") > 0,
    }
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    carried_item_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<WetRepair>(reg, ID)
}

struct WetRepair;

fn wet(world: World<'_>, player: Entity<'_>) -> bool {
    if player.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0 {
        return true;
    }
    let (Some(view), Some(body)) = (player.view(), player.body()) else {
        return false;
    };
    let [x, y, z] = view.position.map(|value| value.floor() as i32);
    let feet = Pos { x, y, z };
    let top = Pos {
        x,
        y: body.max[1].floor() as i32,
        z,
    };
    BUBBLE_COLUMNS.get().is_some_and(|column| {
        world
            .block_state(feet)
            .is_some_and(|state| column.contains(&state))
    }) || world.raining_at(feet) == Some(true)
        || world.raining_at(top) == Some(true)
}

fn restore_wear(archive: &[u8]) -> Option<Vec<u8>> {
    let mut root = fastnbt::from_bytes::<HashMap<String, Value>>(archive).ok()?;
    if root.get("id") != Some(&Value::String(ID.into())) {
        return None;
    }
    let Some(Value::Compound(components)) = root.get_mut("components") else {
        return None;
    };
    let damage = components.get_mut("minecraft:damage")?;
    if !matches!(damage, Value::Int(current) if *current > 0) {
        return None;
    }
    // SeaStaffItem.inventoryTick in 2.0.2 uses min(0, Damage-1), not
    // max(0, Damage-1). Vanilla bounds negative damage at zero.
    *damage = Value::Int(0);
    fastnbt::to_bytes(&root).ok()
}

impl CarriedItem for WetRepair {
    fn inventory_tick(event: InventoryTick<'_>) {
        let player = event.player;
        if event.count != 1 || !wet(event.world, player) {
            return;
        }
        let (Ok(equipment), Ok(transactions), Some(before)) = (
            equipment::require(),
            player_transactions::require(),
            player.player_inventory_stack(event.slot),
        ) else {
            return;
        };
        let Some(using) = equipment.living_use_state(player) else {
            return;
        };
        let active = using.main_hand.and_then(|main| {
            if main {
                player.player_selected_slot()
            } else {
                Some(40)
            }
        });
        if active == Some(event.slot)
            || !enchantments(&before).seapairing
            || event
                .world
                .random_float()
                .is_none_or(|v| v >= REPAIR_CHANCE)
        {
            return;
        }
        if let Some(repaired) = restore_wear(&before) {
            transactions.compare(
                event.world,
                player,
                &[SlotEdit {
                    slot: event.slot,
                    expected: &before,
                    replacement: &repaired,
                }],
                None,
            );
        }
    }
}

fn look(yaw: f32, pitch: f32) -> [f64; 3] {
    let (sin_yaw, cos_yaw) = yaw.to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = pitch.to_radians().sin_cos();
    [
        f64::from(-sin_yaw * cos_pitch),
        f64::from(-sin_pitch),
        f64::from(cos_yaw * cos_pitch),
    ]
}

fn origin(view: EntityView, eyes: f64, width: f64, main: bool) -> [f64; 3] {
    let side = if main { 45. } else { -45. };
    let (sin, cos) = (view.body_yaw + side).to_radians().sin_cos();
    let arm = width * f64::from(1.1_f32);
    [
        view.position[0] - f64::from(sin) * arm,
        view.position[1] + eyes - f64::from(0.4_f32),
        view.position[2] + f64::from(cos) * arm,
    ]
}

fn squared_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

pub(crate) fn acquire_target(
    world: World<'_>,
    player: Entity<'_>,
    view: EntityView,
    eyes: f64,
    sight: f64,
) -> Option<[u8; 16]> {
    let entities = entities::require().ok()?;
    let mobs = mobs::require().ok()?;
    let eye = [view.position[0], view.position[1] + eyes, view.position[2]];
    let direction = look(view.yaw, view.pitch);
    let far = std::array::from_fn(|i| eye[i] + direction[i] * sight);
    // The release centers its candidate scan on the traced endpoint, not on
    // the shooter. The SDK currently offers collision-based rather than
    // distinct visual-shape clipping; these differ on some mod geometry.
    let sight_end = world.clip_colliders(eye, far)?.location.0;
    let margin = sight + 15.5;
    entities
        .entities_matching(
            world,
            sight_end.map(|v| v - margin),
            sight_end.map(|v| v + margin),
            player.id(),
            ENTITY_NON_LIVING,
        )
        .into_iter()
        .filter_map(|id| {
            entities.with_entity(world, id, |target| {
                let view = target.view()?;
                if target.flags() & ENTITY_ALIVE == 0
                    || view.kind & ENTITY_LIVING == 0
                    || target.as_player().is_some()
                    || matches!(
                        target.type_id(),
                        "minecraft:armor_stand" | "minecraft:mannequin"
                    )
                    || mobs.allied(player, target)
                    || mobs.allied(target, player)
                {
                    return None;
                }
                let at = view.position;
                let head = [at[0], at[1] + target.eye_height()?, at[2]];
                if world.clip_colliders(eye, head)?.hit {
                    return None;
                }
                Some((squared_distance(at, sight_end), mobs.uuid(target)?))
            })?
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, uuid)| uuid)
}

pub(crate) fn use_staff(click: &mut ItemUse<'_, ItemUseStagePhase>) -> ItemUseResult {
    let (Some(entity), Some(before), Ok(stacks)) =
        (click.player, click.stack.read(), stacks::require())
    else {
        return ItemUseResult::Handled;
    };
    let (Some(player), Some(view), Some(eyes), Some(width)) = (
        entity.as_player(),
        entity.view(),
        entity.eye_height(),
        crate::deep_one_combat::width(entity),
    ) else {
        return ItemUseResult::Handled;
    };
    let wear = if click.creative {
        None
    } else if let Some(worn) = stacks.damage(&before, 1) {
        Some(worn)
    } else {
        return ItemUseResult::Handled;
    };
    let enchantments = enchantments(&before);
    let position = origin(view, eyes, width, click.main_hand);
    let target = acquire_target(click.world, entity, view, eyes, SIGHT);
    let headings: &[f32] = if enchantments.triple {
        &[0., -50., 50.]
    } else {
        &[0.]
    };
    if let Some(worn) = wear
        && !click.stack.write(&worn)
    {
        return ItemUseResult::Handled;
    }
    for (i, offset) in headings.iter().enumerate() {
        let (sy, cy) = (view.yaw + offset).to_radians().sin_cos();
        let cp = view.pitch.to_radians().cos();
        let yp = (view.pitch - 20.).to_radians().sin();
        let direction = [f64::from(-sy * cp), f64::from(-yp), f64::from(cy * cp)];
        let Some(mut velocity) = abyssal_water_bolt::shot_velocity(
            click.world,
            direction,
            if i == 0 { 2. } else { 1. },
            12.,
        ) else {
            continue;
        };
        velocity[0] += view.motion[0];
        if !view.on_ground {
            velocity[1] += view.motion[1];
        }
        velocity[2] += view.motion[2];
        abyssal_water_bolt::spawn_staff_bolt(
            click.world,
            entity,
            StaffBolt {
                origin: position,
                velocity,
                target,
                seek_strength: 0.3 + f32::from(enchantments.seek_level) * 0.2,
                bubbling: enchantments.bubble && click.world.random_int(2) == Some(0),
                ricochet: enchantments.ricochet,
            },
        );
    }
    if let (Ok(effects), Some(roll)) = (effects::require(), click.world.random_double()) {
        effects.play_sound(
            click.world,
            view.position,
            "alexscaves:sea_staff_cast",
            SOUND_PLAYERS,
            0.5,
            0.75 + roll as f32 * 0.45,
        );
    }
    if let Ok(swing) = player_swing::require() {
        swing.swing(player, click.main_hand);
    }
    ItemUseResult::Handled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_staff_muzzle_changes_sides_without_changing_eye_offset() {
        let view = EntityView {
            position: [4., 20., 6.],
            ..Default::default()
        };
        let main = origin(view, 1.62, 0.6, true);
        let off = origin(view, 1.62, 0.6, false);
        assert!(main[0] < 4. && off[0] > 4.);
        assert_eq!(main[1..], off[1..]);
        assert_eq!(look(0., 0.), [0., 0., 1.]);
    }
    #[test]
    fn original_wet_repair_clears_all_wear_and_preserves_the_archive() {
        let original = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": ID, "count": 1i32,
            "components": {
                "minecraft:damage": 57i32,
                "minecraft:custom_data":{"Marked":73i32},
                "minecraft:enchantments":{"alexscaves:seapairing":1i32,"alexscaves:soak_seeking":3i32},
            }
        })).unwrap();
        let repaired = restore_wear(&original).unwrap();
        let mut expected: HashMap<String, Value> = fastnbt::from_bytes(&original).unwrap();
        let Some(Value::Compound(components)) = expected.get_mut("components") else {
            panic!("fixture needs components");
        };
        components.insert("minecraft:damage".into(), Value::Int(0));
        assert_eq!(
            fastnbt::from_bytes::<HashMap<String, Value>>(&repaired).unwrap(),
            expected
        );
        assert!(restore_wear(&repaired).is_none());
        assert!(enchantments(&repaired).seapairing);
        assert_eq!(enchantments(&repaired).seek_level, 3);
    }

    #[test]
    fn read_the_three_projectile_enchantment_flags_from_a_real_stack_image() {
        let original = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": ID, "count": 1i32,
            "components":{"minecraft:enchantments":{
                "alexscaves:triple_splash":1i32, "alexscaves:bouncing_bolt":1i32,
                "alexscaves:enveloping_bubble":1i32
            }}
        }))
        .unwrap();
        // Command/legacy-edited stacks can carry incompatible flags. Actual
        // native enchantment admission, not the read path, enforces the pair.
        let flags = enchantments(&original);
        assert!(flags.triple && flags.ricochet && flags.bubble && !flags.seapairing);
    }
}
