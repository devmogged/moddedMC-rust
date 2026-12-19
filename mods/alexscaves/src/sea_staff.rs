//! Survival-owned Sea Staff casting from Alex's Caves 2.0.2.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_PLAYERS},
    entities::{self, ENTITY_ALIVE, ENTITY_LIVING, ENTITY_NON_LIVING, Entity, EntityView},
    interaction::{self, InteractionExtension, ItemUse, ItemUsePhase, ItemUseResult},
    mobs, player_swing, stacks,
};

use crate::abyssal_water_bolt::{self, StaffBolt};

const ID: &str = "alexscaves:sea_staff";
const SIGHT: f64 = 128.;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::ClipColliders)?;
    content.require_extension(WorldExtension::Random)?;
    interaction::require()?.require_extension(InteractionExtension::ItemUse)?;
    stacks::require()?.require_damage()?;
    player_swing::require()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_item_use(reg, use_staff)
}

#[derive(Default)]
struct Enchantments {
    seek_level: u8,
    triple: bool,
    bubble: bool,
    ricochet: bool,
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

fn acquire_target(
    world: World<'_>,
    player: Entity<'_>,
    view: EntityView,
    eyes: f64,
) -> Option<[u8; 16]> {
    let entities = entities::require().ok()?;
    let mobs = mobs::require().ok()?;
    let eye = [view.position[0], view.position[1] + eyes, view.position[2]];
    let direction = look(view.yaw, view.pitch);
    let far = std::array::from_fn(|i| eye[i] + direction[i] * SIGHT);
    // The release centers its candidate scan on the traced endpoint, not on
    // the shooter. The SDK currently offers collision-based rather than
    // distinct visual-shape clipping; these differ on some mod geometry.
    let sight_end = world.clip_colliders(eye, far)?.location.0;
    let margin = SIGHT + 15.5;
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

fn use_staff(click: &mut ItemUse<'_>) -> ItemUseResult {
    if click.item != ID || !matches!(click.phase, ItemUsePhase::Start) {
        return ItemUseResult::Pass;
    }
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
    let target = acquire_target(click.world, entity, view, eyes);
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
}
