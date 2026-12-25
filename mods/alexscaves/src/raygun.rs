//! Toxic Caves' released continuously held Raygun (Alex's Caves 2.0.2).
use std::{collections::HashMap, num::NonZeroU32};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    carried_item_ticks::{self, CarriedItem, InventoryTick},
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_PLAYERS},
    entities::{self, ENTITY_ALIVE, ENTITY_LIVING, EntitiesExtension, Entity},
    equipment,
    interaction::{ItemUse, ItemUseControl, ItemUseStagePhase},
    mobs,
    player_transactions::{self, SlotEdit},
    tags,
};

pub(crate) const ID: &str = "alexscaves:raygun";
const DAMAGE: &str = crate::release_damage_keys::RAYGUN;
const AMMO: &str = "alexscaves:uranium_rod";
const START: &str = "alexscaves:raygun_start";
const EMPTY: &str = "alexscaves:raygun_empty";
const RELOAD: &str = "alexscaves:raygun_reload";
const TREMORZILLA: &str = "alexscaves:tremorzilla";
const SPENT: i32 = 1000;
const WARMUP: u32 = 15;
const USE_LENGTH: NonZeroU32 = NonZeroU32::new(72_000).unwrap();
const BEAM_RANGE: f64 = 25.;

type Compound = HashMap<String, Value>;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for ext in [
        WorldExtension::ClipColliders,
        WorldExtension::Survival,
        WorldExtension::SkyLight,
        WorldExtension::Surface,
        WorldExtension::Random,
    ] {
        content.require_extension(ext)?;
    }
    let es = entities::require()?;
    for ext in [
        EntitiesExtension::CollisionBox,
        EntitiesExtension::Movement,
        EntitiesExtension::Pickable,
        EntitiesExtension::PlayerInventory,
    ] {
        es.require_extension(ext)?;
    }
    player_transactions::require()?.require_item_use()?;
    carried_item_ticks::require()?;
    equipment::require()?.require_living_actions()?;
    tags::require()?;
    effects::require()?.require_entity_sound()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    carried_item_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<Solar>(reg, ID)
}

struct Charge {
    item: Compound,
    used: i32,
    energy_efficiency: u32,
    x_ray: bool,
    gamma: bool,
    solar: bool,
}

fn compound<'a>(root: &'a Compound, key: &str) -> Option<&'a Compound> {
    match root.get(key) {
        Some(Value::Compound(value)) => Some(value),
        _ => None,
    }
}

fn compound_mut<'a>(root: &'a mut Compound, key: &str) -> Option<&'a mut Compound> {
    match root
        .entry(key.to_owned())
        .or_insert_with(|| Value::Compound(Compound::new()))
    {
        Value::Compound(value) => Some(value),
        _ => None,
    }
}

impl Charge {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let item: Compound = fastnbt::from_bytes(bytes).ok()?;
        if !matches!(item.get("id"), Some(Value::String(id)) if id == ID) {
            return None;
        }
        let components = compound(&item, "components");
        let used = match components
            .and_then(|values| compound(values, "minecraft:custom_data"))
            .and_then(|values| values.get("ChargeUsed"))
        {
            Some(Value::Int(used)) => (*used).clamp(0, SPENT),
            _ => 0,
        };
        let levels = components.and_then(|values| compound(values, "minecraft:enchantments"));
        let level = |name: &str| match levels.and_then(|values| values.get(name)) {
            Some(Value::Int(level)) => (*level).clamp(0, 255) as u32,
            _ => 0,
        };
        Some(Self {
            energy_efficiency: level("alexscaves:energy_efficiency"),
            x_ray: level("alexscaves:x_ray") > 0,
            gamma: level("alexscaves:gamma_ray") > 0,
            solar: level("alexscaves:solar") > 0,
            item,
            used,
        })
    }

    fn with_usage(&mut self, used: i32) -> Option<Vec<u8>> {
        let data = compound_mut(
            compound_mut(&mut self.item, "components")?,
            "minecraft:custom_data",
        )?;
        data.insert("ChargeUsed".into(), Value::Int(used.clamp(0, SPENT)));
        fastnbt::to_bytes(&self.item).ok()
    }

    fn debit_now(&self, elapsed: u32) -> bool {
        elapsed >= WARMUP && elapsed.is_multiple_of(2 + self.energy_efficiency * 3 / 2)
    }
}

pub(crate) fn solar_angle(ticks: i64) -> f64 {
    let fraction = (ticks.rem_euclid(24_000) as f64 / 24_000. - 0.25).rem_euclid(1.);
    let eased = 0.5 - (fraction * std::f64::consts::PI).cos() * 0.5;
    (fraction * 2. + eased) / 3.
}

struct Solar;

impl CarriedItem for Solar {
    fn inventory_tick(event: InventoryTick<'_>) {
        let (Ok(equipment), Ok(tx), Some(view), Some(before), Some(clock)) = (
            equipment::require(),
            player_transactions::require(),
            event.player.view(),
            event.player.player_inventory_stack(event.slot),
            event.world.day_time(),
        ) else {
            return;
        };
        let (Some(mut charge), Some(use_state)) = (
            Charge::parse(&before),
            equipment.living_use_state(event.player),
        ) else {
            return;
        };
        let used_slot = use_state.main_hand.and_then(|main| {
            if main {
                event.player.player_selected_slot()
            } else {
                Some(40)
            }
        });
        if !charge.solar
            || charge.used == 0
            || used_slot == Some(event.slot)
            || clock.fixed_time
            || event.world.random_float().is_none_or(|roll| roll >= 0.02)
            || event.world.sky_darken().is_none_or(|dark| dark >= 4)
            || (0.259..=0.74).contains(&solar_angle(clock.ticks))
        {
            return;
        }
        let [x, y, z] = view.position.map(|axis| axis.floor() as i32);
        if event.world.can_see_sky(Pos {
            x,
            y: y.saturating_add(1),
            z,
        }) {
            let remaining = charge.used - 1;
            if let Some(after) = charge.with_usage(remaining) {
                tx.compare(
                    event.world,
                    event.player,
                    &[SlotEdit {
                        slot: event.slot,
                        expected: &before,
                        replacement: &after,
                    }],
                    None,
                );
            }
        }
    }
}

fn ammo_after(before: &[u8]) -> Option<Vec<u8>> {
    let mut root: Compound = fastnbt::from_bytes(before).ok()?;
    if !matches!(root.get("id"), Some(Value::String(id)) if id == AMMO) {
        return None;
    }
    let Some(Value::Int(count)) = root.get_mut("count") else {
        return None;
    };
    match *count {
        i32::MIN..=0 => None,
        1 => Some(Vec::new()),
        _ => {
            *count -= 1;
            fastnbt::to_bytes(&root).ok()
        }
    }
}

fn reload(
    ctx: &ItemUse<'_, ItemUseStagePhase>,
    player: Entity<'_>,
    before: &[u8],
    full: &[u8],
) -> bool {
    let (Ok(tx), Some(slot)) = (
        player_transactions::require(),
        if ctx.main_hand {
            player.player_selected_slot()
        } else {
            Some(40)
        },
    ) else {
        return false;
    };
    let raygun = SlotEdit {
        slot,
        expected: before,
        replacement: full,
    };
    if ctx.creative {
        return tx.compare_item_use(ctx.world, player, &[raygun]);
    }
    // Original Inventory#getItem order, including the real offhand, not a
    // hand-preference rewrite. The selected charge and rod publish together.
    let Some((ammo_slot, expected, replacement)) = (0..36).chain([40]).find_map(|slot| {
        let expected = player.player_inventory_stack(slot)?;
        let replacement = ammo_after(&expected)?;
        Some((slot, expected, replacement))
    }) else {
        return false;
    };
    tx.compare_item_use(
        ctx.world,
        player,
        &[
            raygun,
            SlotEdit {
                slot: ammo_slot,
                expected: &expected,
                replacement: &replacement,
            },
        ],
    )
}

fn sound(world: World<'_>, player: Entity<'_>, id: &str) {
    if let Ok(api) = effects::require() {
        api.play_entity_sound(world, player.id(), id, SOUND_PLAYERS, 1., 1.);
    }
}

pub(crate) fn use_item(ctx: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u32) -> ItemUseControl {
    let (Some(player), Some(before)) = (ctx.player, ctx.stack.read()) else {
        return ItemUseControl::Stop;
    };
    let Some(mut charge) = Charge::parse(&before) else {
        return ItemUseControl::Stop;
    };
    match ctx.phase {
        ItemUseStagePhase::Start => {
            if charge.used < SPENT {
                sound(ctx.world, player, START);
                ItemUseControl::Start(USE_LENGTH)
            } else {
                let reloaded = charge
                    .with_usage(0)
                    .is_some_and(|full| reload(ctx, player, &before, &full));
                sound(ctx.world, player, if reloaded { RELOAD } else { EMPTY });
                ItemUseControl::Handled
            }
        }
        ItemUseStagePhase::Tick => {
            if charge.used >= SPENT {
                sound(ctx.world, player, EMPTY);
                return ItemUseControl::Stop;
            }
            if !ctx.creative && charge.debit_now(elapsed) {
                let next = charge.used + 1;
                if !charge
                    .with_usage(next)
                    .is_some_and(|after| ctx.stack.write(&after))
                {
                    return ItemUseControl::Stop;
                }
            }
            // The released remainder test also pulses during the short-range lead-in.
            if elapsed.is_multiple_of(3) {
                pulse(ctx.world, player, elapsed, &charge);
            }
            ItemUseControl::Handled
        }
        _ => ItemUseControl::Handled,
    }
}

fn beam_end(world: World<'_>, shooter: Entity<'_>, elapsed: u32, x_ray: bool) -> Option<[f64; 3]> {
    let (Some(view), Some(eye), Ok(entities)) =
        (shooter.view(), shooter.eye_height(), entities::require())
    else {
        return None;
    };
    let (siny, cosy) = view.yaw.to_radians().sin_cos();
    let (sinp, cosp) = view.pitch.to_radians().sin_cos();
    let forward = [-siny * cosp, -sinp, cosy * cosp].map(f64::from);
    let from = [view.position[0], view.position[1] + eye, view.position[2]];
    let length = BEAM_RANGE * f64::from(elapsed.min(WARMUP)) / f64::from(WARMUP);
    let end = std::array::from_fn(|i| from[i] + forward[i] * length);
    let limit = if x_ray {
        end
    } else {
        world.clip_colliders(from, end)?.location.0
    };
    let min = std::array::from_fn(|i| from[i].min(limit[i]) - 1.);
    let max = std::array::from_fn(|i| from[i].max(limit[i]) + 1.);
    let target = entities
        .entities_in(world, min, max, shooter.id())
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |entity| {
                    if entity.is_pickable() != Some(true) || entity.flags() & ENTITY_ALIVE == 0 {
                        return None;
                    }
                    let body = entity.body()?;
                    let fraction = crate::abyssal_water_bolt::segment_box(
                        from,
                        limit,
                        body.min.map(|x| x - 0.1),
                        body.max.map(|x| x + 0.1),
                    )?;
                    Some((fraction, entity.view()?.position))
                })
                .flatten()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    Some(target.map_or(limit, |(_, position)| position))
}

fn pulse(world: World<'_>, shooter: Entity<'_>, elapsed: u32, charge: &Charge) {
    let (Some(end), Ok(entities), Ok(mobs), Ok(tags)) = (
        beam_end(world, shooter, elapsed, charge.x_ray),
        entities::require(),
        mobs::require(),
        tags::require(),
    ) else {
        return;
    };
    let min = end.map(|x| x - 1.);
    let max = end.map(|x| x + 1.);
    let vehicle = root_vehicle(world, entities, shooter);
    for id in entities.entities_in(world, min, max, shooter.id()) {
        entities.with_entity(world, id, |target| {
            if target.is_pickable() != Some(true)
                || mobs.allied(target, shooter)
                || mobs.allied(shooter, target)
                || root_vehicle(world, entities, target) == vehicle
            {
                return;
            }
            let kind = crate::mob_catalog::logical_entity_id(target);
            let accepted = kind == TREMORZILLA
                || target.hurt_by(shooter.id(), DAMAGE, if charge.gamma { 2. } else { 1.5 })
                    == Some(true);
            if accepted
                && target
                    .view()
                    .is_some_and(|view| view.kind & ENTITY_LIVING != 0)
                && !tags.contains("entity_type", "alexscaves:resists_radiation", kind)
            {
                target.add_effect(
                    crate::radiation::IRRADIATED,
                    800,
                    if charge.gamma { 4 } else { 0 },
                    false,
                    true,
                );
            }
        });
    }
}

fn root_vehicle(world: World<'_>, entities: entities::Entities, entity: Entity<'_>) -> i32 {
    let mut root = entity.id();
    let mut parent = entity.vehicle();
    for _ in 0..32 {
        let Some(id) = parent else { break };
        root = id;
        parent = entities
            .with_entity(world, id, |vehicle| vehicle.vehicle())
            .flatten();
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::nbt;

    #[test]
    fn charged_archive_preserves_components_and_exact_released_intervals() {
        let archive = fastnbt::to_bytes(&nbt!({
            "id": ID, "count": 1, "components": {
                "minecraft:custom_data": {"ChargeUsed": 999, "Marker": "stay"},
                "minecraft:enchantments": {"alexscaves:energy_efficiency": 3}
            }
        }))
        .unwrap();
        let mut charge = Charge::parse(&archive).unwrap();
        assert!(!charge.debit_now(12));
        assert!(!charge.debit_now(16));
        assert!(charge.debit_now(18));
        assert!(charge.debit_now(24));
        let reloaded = Charge::parse(&charge.with_usage(0).unwrap()).unwrap();
        assert_eq!(reloaded.used, 0);
        let data = compound(
            compound(&reloaded.item, "components").unwrap(),
            "minecraft:custom_data",
        )
        .unwrap();
        assert_eq!(data.get("Marker"), Some(&Value::String("stay".into())));
        assert!(solar_angle(6000) < 0.259);
        assert!((0.259..=0.74).contains(&solar_angle(18000)));
    }

    #[test]
    fn last_uranium_rod_removes_only_that_slot() {
        let make = |id: &str, count: i32| {
            fastnbt::to_bytes(&nbt!({"id": id, "count": count, "components": {"minecraft:custom_data": {"Marker": 22}}})).unwrap()
        };
        assert!(ammo_after(&make("alexscaves:uranium", 4)).is_none());
        assert_eq!(ammo_after(&make(AMMO, 1)), Some(Vec::new()));
        let less = fastnbt::from_bytes::<Compound>(&ammo_after(&make(AMMO, 2)).unwrap()).unwrap();
        assert_eq!(less.get("count"), Some(&Value::Int(1)));
        assert!(
            compound(
                compound(&less, "components").unwrap(),
                "minecraft:custom_data"
            )
            .unwrap()
            .contains_key("Marker")
        );
    }
}
