//! Release 10.18 melee effects, using the player's native equipment callbacks.
use crate::{
    ENTITIES, PENALTY_KEY, TRANSACTIONS,
    catalog::{Tier, Weapon},
    weapon_profile, weapon_stats,
};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::BlockingResolution,
    content::{self, World, WorldExtension},
    effects::{self, EffectCategory, EffectModifier, EffectModifierOperation},
    entities::{EntitiesExtension, Entity},
    equipment::{self, BlockingHit},
    interaction::{self, InteractionExtension, UseItem, UseResult},
    mobs::{self, MobsExtension},
    player_actions::{self, ACTION_PRESSED},
    player_transactions::SlotEdit,
    stacks, tags,
};
use std::{
    cell::Cell,
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

const CLICK_ACTION: &str = "magistuarmory:lance_click/";
const CLICK_WINDOW: i64 = 5;
static LANCE_CLICKS: LazyLock<Mutex<HashMap<i32, LanceClick>>> = LazyLock::new(Mutex::default);

#[derive(Clone, Copy)]
struct LanceClick {
    tick: i64,
    dimension: &'static str,
    vehicle: i32,
    tier: &'static str,
}

impl LanceClick {
    fn scale(self, now: i64) -> f64 {
        match now.checked_sub(self.tick) {
            Some(age @ 0..CLICK_WINDOW) => (CLICK_WINDOW - age) as f64 / CLICK_WINDOW as f64,
            _ => 0.0,
        }
    }
}

fn attack_click(world: World<'_>, player: Entity<'_>, _target: Entity<'_>, id: &str, _phase: u8) {
    if crate::config::general().disable_lance
        || player.flags() & moddedmc_api::abi::ENTITY_BLOCKING != 0
    {
        return;
    }
    let (Some(vehicle), Some(slot), Some(tick), Some(dimension)) = (
        player.vehicle(),
        player.player_selected_slot(),
        world.game_time(),
        world.dimension_id(),
    ) else {
        return;
    };
    let Some(item) = player.player_inventory_item(slot) else {
        return;
    };
    let Some((weapon, tier)) = weapon_profile(&item) else {
        return;
    };
    if weapon.id != "chivalrylance"
        || id.strip_prefix(CLICK_ACTION) != Some(tier.id)
        || !equipment::require().is_ok_and(|api| api.player_stack_cooldown(player, slot, None))
        || player
            .player_inventory_stack(slot)
            .and_then(|bytes| fastnbt::from_bytes::<StackNbt>(&bytes).ok())
            .as_ref()
            .and_then(lance_raised)
            != Some(false)
    {
        return;
    }
    LANCE_CLICKS.lock().unwrap().insert(
        player.id(),
        LanceClick {
            tick,
            dimension,
            vehicle,
            tier: tier.id,
        },
    );
}

pub fn expire_lance_clicks(world: World<'_>) {
    let mut clicks = LANCE_CLICKS.lock().unwrap();
    if !clicks.is_empty()
        && let (Some(now), Some(dimension)) = (world.game_time(), world.dimension_id())
    {
        clicks.retain(|_, click| click.dimension != dimension || click.scale(now) > 0.0);
    }
}

fn lance_click_scale(world: World<'_>, player: Entity<'_>, tier: Tier) -> f64 {
    if !AUTOMATIC_CHARGE.get() {
        return 1.0;
    }
    let (Some(now), Some(dimension), Some(vehicle)) =
        (world.game_time(), world.dimension_id(), player.vehicle())
    else {
        return 0.0;
    };
    LANCE_CLICKS
        .lock()
        .unwrap()
        .remove(&player.id())
        .filter(|click| {
            click.dimension == dimension && click.vehicle == vehicle && click.tier == tier.id
        })
        .map_or(0.0, |click| click.scale(now))
}

const LACERATION: &str = "magistuarmory:laceration";
const RAISED: &str = "magistuarmory:lance_raised";
const LANCE_CHARGE_DAMAGE: &str = "magistuarmory:entity_additional";
// LacerationEffect.java:20-21,54-55 (release 10.18).
const LACERATION_COLOR: u32 = 0x660000;
const LACERATION_HEALTH_PER_LEVEL: f64 = -2.0;
const LACERATION_MAX_AMPLIFIER: u8 = 2;
const LACERATION_TICKS_PER_DAMAGE: f32 = 50.0;

pub fn start() -> Result<(), InterfaceUnavailable> {
    if !crate::config::general().disable_lance {
        player_actions::require()?.require_target()?;
    }
    equipment::require()?.require_causing_weapon_hurt()?;
    equipment::require()?.require_player_attack_strength()?;
    equipment::require()?.require_damage_after_absorb()?;
    equipment::require()?.require_blocking_hit_with_damage()?;
    equipment::require()?.require_blocking_use_duration()?;
    equipment::require()?.require_player_attack_aimed()?;
    equipment::require()?.require_player_stack_cooldown()?;
    content::require()?.require_extension(WorldExtension::Random)?;
    let entities = moddedmc_api::entities::require()?;
    entities.require_extension(EntitiesExtension::Carriers)?;
    entities.require_extension(EntitiesExtension::CombatEffects)?;
    entities.require_extension(EntitiesExtension::Damage)?;
    entities.require_extension(EntitiesExtension::WorldRandom)?;
    effects::require()?.require_custom_effects()?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    tags::require()?;
    stacks::require()?;
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::ImmediateItemUse)?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    effects::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_custom_effect(
            reg,
            LACERATION,
            EffectCategory::Harmful,
            LACERATION_COLOR,
            &[EffectModifier {
                attribute: "minecraft:max_health",
                id: LACERATION,
                amount: LACERATION_HEALTH_PER_LEVEL,
                operation: EffectModifierOperation::AddValue,
            }],
            // In 26.3 MobEffect.shouldApplyEffectTickThisTick returns false by
            // default. LacerationEffect does not override it, so its
            // applyEffectTick method is never called by the vanilla tick loop.
            |_, _, _| true,
        )?;
    let interaction = interaction::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    interaction.on_use_item(reg, use_item)
}

type StackNbt = HashMap<String, fastnbt::Value>;

fn stack_marker(stack: &StackNbt, key: &str) -> Option<i32> {
    use fastnbt::Value;
    match stack.get("components") {
        None => Some(0),
        Some(Value::Compound(components)) => match components.get("minecraft:custom_data") {
            None => Some(0),
            Some(Value::Compound(data)) => match data.get(key) {
                None => Some(0),
                Some(Value::Int(n)) => Some(*n),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

// LanceItem.java:312-319 (10.18): only the integer 1 means raised.
fn lance_raised(stack: &StackNbt) -> Option<bool> {
    stack_marker(stack, RAISED).map(|marker| marker == 1)
}

// MedievalWeaponItem.java:84-87,156-165 selects the built-in modifiers
// according to the penalty marker, independently of saved attribute overrides.
fn effect_attack_damage(weapon: Weapon, tier: Tier, stack: Option<&StackNbt>) -> f32 {
    let penalized = stack
        .and_then(|stack| stack_marker(stack, PENALTY_KEY))
        .is_some_and(|marker| marker > 0);
    let level = if penalized { weapon.two_handed } else { 0 };
    weapon_stats(weapon, tier, level).0
}

// LanceItem.java:158-161 (10.18) scales impact wear by the held stack's
// maximum damage, which can differ from the registered item default.
fn lance_max_damage(stack: Option<&StackNbt>, default: i32) -> i32 {
    use fastnbt::Value;
    if let Some(Value::Compound(components)) = stack.and_then(|s| s.get("components"))
        && let Some(Value::Int(max)) = components.get("minecraft:max_damage")
        && *max > 0
    {
        return *max;
    }
    default
}

fn set_raised(mut stack: StackNbt, raised: bool) -> Option<Vec<u8>> {
    use fastnbt::Value;
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    components.remove("!minecraft:custom_data");
    let Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    data.insert(RAISED.into(), Value::Int(i32::from(raised)));
    components.remove("!minecraft:custom_model_data");
    let Value::Compound(model) = components
        .entry("minecraft:custom_model_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    let Value::List(flags) = model
        .entry("flags".into())
        .or_insert_with(|| Value::List(vec![Value::Byte(0)]))
    else {
        return None;
    };
    if flags.is_empty() {
        flags.push(Value::Byte(0));
    }
    flags[0] = Value::Byte(i8::from(raised));
    fastnbt::to_bytes(&stack).ok()
}

// MedievalWeaponItem.java:219-229 (10.18): a shield in either hand
// prevents a weapon from entering its blocking stance.
fn shield_prevents_weapon_block(item: &str, main: Option<&str>, off: Option<&str>) -> bool {
    weapon_profile(item).is_some_and(|(weapon, _)| weapon.can_block)
        && [main, off]
            .into_iter()
            .flatten()
            .any(|held| held == "minecraft:shield" || crate::shield_profile(held).is_some())
}

// CommonEvents.java:77-92 gives the victim's medieval blocking item priority
// over the attacker's weapon effects. A vanilla shield does not take this branch.
fn medieval_blocking_item(item: &str) -> bool {
    crate::shield_profile(item).is_some()
        || weapon_profile(item).is_some_and(|(weapon, _)| weapon.can_block)
}

fn victim_blocks_with_medieval_item(target: Entity<'_>) -> bool {
    let Ok(equipment) = equipment::require() else {
        return false;
    };
    equipment
        .living_use_state(target)
        .filter(|state| state.blocking)
        .and_then(|state| state.main_hand)
        .and_then(|hand| equipment.living_held_item(target, hand))
        .is_some_and(|item| medieval_blocking_item(&item))
}

fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    if ctx.item == crate::heraldry::BAG {
        return crate::heraldry::open_bag(ctx);
    }
    if weapon_profile(ctx.item).is_some_and(|(w, _)| w.can_block && w.blocking_use_ticks() == 0)
        || crate::shield_profile(ctx.item).is_some_and(|(s, t)| s.blocking_use_ticks(t) == 0)
    {
        return UseResult::Fail;
    }
    if let Some(player) = ctx.player
        && weapon_profile(ctx.item).is_some_and(|(weapon, _)| weapon.can_block)
    {
        let main = player
            .player_selected_slot()
            .and_then(|slot| player.player_inventory_item(slot));
        let off = player.player_inventory_item(40);
        if shield_prevents_weapon_block(ctx.item, main.as_deref(), off.as_deref()) {
            // Pass would allow the host's native blocks_attacks fallback to start.
            return UseResult::Fail;
        }
        // MedievalWeaponItem.java:205 requires getAttackStrengthScale(0) == 1.
        if equipment::require()
            .ok()
            .and_then(|api| api.player_attack_strength(player))
            != Some(1.0)
        {
            return UseResult::Fail;
        }
    }
    if !weapon_profile(ctx.item).is_some_and(|(w, _)| w.id == "chivalrylance") {
        return UseResult::Pass;
    }
    let Some(stack) = ctx
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<StackNbt>(&bytes).ok())
    else {
        return UseResult::Pass;
    };
    let Some(raised) = lance_raised(&stack) else {
        return UseResult::Pass;
    };
    if set_raised(stack, !raised).is_some_and(|bytes| ctx.stack.write(&bytes)) {
        UseResult::Success
    } else {
        UseResult::Pass
    }
}

// LanceItem.java:164-168,218-223 (10.18): raise on impact and while cooling down.
pub fn sync_lance(world: World<'_>, player: Entity<'_>) {
    if crate::config::general().disable_lance {
        return;
    }
    let Some(slot) = player.player_selected_slot() else {
        return;
    };
    let Some(item) = player.player_inventory_item(slot) else {
        return;
    };
    let Some((weapon, tier)) = weapon_profile(&item).filter(|(w, _)| w.id == "chivalrylance")
    else {
        return;
    };
    if !equipment::require().is_ok_and(|api| api.player_stack_cooldown(player, slot, None)) {
        raise_lance(world, player, slot, &item);
        return;
    }
    let Some(stack) = player
        .player_inventory_stack(slot)
        .and_then(|bytes| fastnbt::from_bytes::<StackNbt>(&bytes).ok())
    else {
        return;
    };
    if lance_raised(&stack) != Some(false) || player.vehicle().is_none() {
        return;
    }
    let Some(view) = player.view() else { return };
    let (mass, mount) = mass_and_mount(world, player);
    let Some(mount) = mount else { return };
    let dir = direction(view.yaw, view.pitch);
    let speed = dir.iter().zip(mount.motion).map(|(d, v)| d * v).sum();
    if charge_bonus(speed, mount.minimum, mass, weapon.damage(tier)) <= 0.0 {
        return;
    }
    if let Ok(api) = equipment::require() {
        AUTOMATIC_CHARGE.set(true);
        api.player_attack_aimed(player, weapon.reach);
        AUTOMATIC_CHARGE.set(false);
        PENDING.set(None);
    }
}

fn raised_lance_replacement(before: &[u8], item: &str) -> Option<Vec<u8>> {
    let stack = fastnbt::from_bytes::<StackNbt>(before).ok()?;
    if !matches!(stack.get("id"), Some(fastnbt::Value::String(id)) if id == item)
        || lance_raised(&stack) != Some(false)
    {
        return None;
    }
    set_raised(stack, true)
}

fn raise_lance(world: World<'_>, player: Entity<'_>, slot: u32, item: &str) {
    let Some(before) = player.player_inventory_stack(slot) else {
        return;
    };
    if let (Some(after), Some(transactions)) =
        (raised_lance_replacement(&before, item), TRANSACTIONS.get())
    {
        transactions.compare(
            world,
            player,
            &[SlotEdit {
                slot,
                expected: &before,
                replacement: &after,
            }],
            None,
        );
    }
}

fn special(weapon: Weapon, tier: Tier) -> bool {
    weapon.armor_piercing > 0
        || tier.id == "silver"
        || weapon.flamebladed
        || weapon.halberd
        || weapon.id == "chivalrylance"
}

pub fn register_weapon(
    reg: &mut Registry<'_>,
    id: &str,
    weapon: Weapon,
    tier: Tier,
) -> Result<(), RegistrationError> {
    if special(weapon, tier) {
        let equipment = equipment::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        equipment.on_causing_weapon_hurt(reg, id, causing_hit)?;
        if weapon.id == "chivalrylance" && !crate::config::general().disable_lance {
            equipment.on_weapon_hit(reg, id, before_hit)?;
            player_actions::require()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .add_target(
                    reg,
                    &format!("{CLICK_ACTION}{}", tier.id),
                    "Lance attack",
                    &format!("moddedmc:attack_click/{id}"),
                    ACTION_PRESSED,
                    attack_click,
                )?;
        }
    }
    if weapon.can_block {
        let equipment = equipment::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        equipment.on_blocking_hit_with_damage(reg, id, blocking_hit)?;
        equipment.blocking_use_duration(reg, id, weapon.blocking_use_ticks())?;
    }
    Ok(())
}

pub fn register_shield(
    reg: &mut Registry<'_>,
    id: &str,
    shield: crate::catalog::Shield,
    tier: Tier,
) -> Result<(), RegistrationError> {
    let equipment = equipment::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    equipment.on_blocking_hit_with_damage(reg, id, blocking_hit)?;
    equipment.blocking_use_duration(reg, id, shield.blocking_use_ticks(tier))
}

// ModDamageSources.java:55-61 (10.18): avoid recursion for secondary hits.
fn additional_source(source: &str) -> bool {
    matches!(
        source,
        "minecraft:generic"
            | "minecraft:magic"
            | "magistuarmory:additional"
            | LANCE_CHARGE_DAMAGE
            | "magistuarmory:silver"
            | "magistuarmory:armor_piercing"
    )
}

// CombatHelper.java:67-82: even a medieval weapon with no piercing
// contributes zero additional durability damage.
fn piercing_wear_factor(attacker: Option<Entity<'_>>) -> f32 {
    armor_piercing_wear_factor(
        attacker
            .and_then(|entity| equipment::require().ok()?.living_held_item(entity, true))
            .and_then(|id| weapon_profile(&id))
            .map(|(weapon, _)| weapon.armor_piercing),
    )
}

fn armor_piercing_wear_factor(percentage: Option<u8>) -> f32 {
    percentage.map_or(1.0, |percentage| {
        let p = f32::from(percentage) / 100.0;
        p / (1.0 - p)
    })
}

// MedievalWeaponItem.java:213-216,252-267 (10.18).
fn parry_succeeds(
    weight: f32,
    direct: bool,
    damage_type: &str,
    always_parry: bool,
    draw: impl FnOnce(i32) -> Option<i32>,
) -> bool {
    direct
        && !matches!(
            damage_type,
            "minecraft:explosion" | "minecraft:player_explosion"
        )
        && (always_parry || draw(18).is_some_and(|roll| roll as f32 > weight))
}

fn blocking_reaction(damage: f32, limit: f32, parried: bool, factor: f32) -> (f32, i32) {
    let (extra, wear_factor) = if !parried {
        (damage, factor)
    } else if damage > limit {
        (damage - limit, factor * 1.5)
    } else {
        (0.0, factor)
    };
    (extra, (wear_factor * damage) as i32)
}

fn blocking_hit(hit: &BlockingHit<'_>) -> equipment::BlockingDamage {
    let resolution = equipment::BlockingDamage {
        block: BlockingResolution {
            blocked: hit.blocked,
            wear: hit.wear,
        },
        secondary: None,
    };
    if additional_source(hit.damage_type) {
        return resolution;
    }
    let config = crate::config::general();
    let (limit, parried) = if let Some((shield, tier)) = crate::shield_profile(hit.item) {
        let limit = if config.disable_shield_overflow {
            f32::INFINITY
        } else {
            shield.max_block_damage(tier)
        };
        (limit, true)
    } else if let Some((weapon, _)) = weapon_profile(hit.item) {
        let direct = hit.attacker.map(Entity::id) == hit.direct.map(Entity::id);
        (
            weapon.block_limit,
            parry_succeeds(
                weapon.weight,
                direct,
                hit.damage_type,
                config.disable_randomized_parrying,
                |bound| hit.defender.world_random_int(bound),
            ),
        )
    } else {
        return resolution;
    };
    let (extra, wear) = blocking_reaction(
        hit.incoming,
        limit,
        parried,
        piercing_wear_factor(hit.attacker),
    );
    attributed_block(resolution.block, extra, wear)
}

fn attributed_block(
    mut block: BlockingResolution,
    extra: f32,
    wear: i32,
) -> equipment::BlockingDamage {
    block.wear = block.wear.saturating_add(wear);
    equipment::BlockingDamage {
        block,
        secondary: (extra > 0.0).then_some(("magistuarmory:additional", extra)),
    }
}

fn attribute(entity: Entity<'_>, id: &str) -> f64 {
    entity.attribute_value(id).unwrap_or(0.0).max(0.0)
}

// MedievalWeaponItem.java:282-285 (10.18) subtracts the remaining
// absorption once more after CombatHelper has consumed it.
fn pierced_damage(damage: f32, percentage: u8, mitigated: f32, absorption: f32) -> f32 {
    let after = (mitigated - absorption).max(0.0);
    (f32::from(percentage) / 100.0 * (damage - after)).max(0.0)
}

fn extra_damage(
    weapon: Weapon,
    tier: Tier,
    undead: bool,
    armor: f32,
    damage: f32,
    scale: f32,
    mitigate: impl FnOnce(f32) -> (f32, f32),
) -> f32 {
    if tier.id == "silver" && undead {
        mitigate(weapon.silver_damage(tier)).0 * scale
    } else if armor > 0.0 && weapon.armor_piercing > 0 {
        let (remaining, absorption) = mitigate(damage);
        pierced_damage(damage, weapon.armor_piercing, remaining, absorption)
    } else {
        0.0
    }
}

fn mass(entity: Entity<'_>) -> f32 {
    let volume = entity.body().map_or(0.0, |b| {
        (b.max[0] - b.min[0]) * (b.max[1] - b.min[1]) * (b.max[2] - b.min[2])
    });
    (f64::from(volume as f32)
        + (attribute(entity, "minecraft:armor") + attribute(entity, "minecraft:armor_toughness"))
            / 20.0) as f32
}

#[derive(Clone, Copy)]
struct Mount {
    id: i32,
    motion: [f64; 3],
    minimum: f64,
}

fn mass_and_mount(world: World<'_>, entity: Entity<'_>) -> (f32, Option<Mount>) {
    let Some(entities) = ENTITIES.get() else {
        return (mass(entity), None);
    };
    let mut total = mass(entity);
    let mut vehicle = entity.vehicle();
    let mut root = None;
    let mut visited = vec![entity.id()];
    while let Some(id) = vehicle {
        if visited.contains(&id) || visited.len() >= 16 {
            break;
        }
        visited.push(id);
        let Some((weight, next, mount)) = entities.with_entity(world, id, |v| {
            let mount = v.view().map(|view| Mount {
                id,
                motion: view.motion,
                minimum: if v.type_id().trim_start_matches("minecraft:") == "horse" {
                    attribute(v, "minecraft:movement_speed")
                } else {
                    0.233
                },
            });
            (mass(v), v.vehicle(), mount)
        }) else {
            break;
        };
        total += weight;
        root = mount;
        vehicle = next;
    }
    if let Ok(mobs) = mobs::require() {
        for id in mobs.passengers(entity) {
            total += entities.with_entity(world, id, mass).unwrap_or(0.0);
        }
    }
    // An incomplete vehicle chain cannot identify the root reliably.
    (total, if vehicle.is_none() { root } else { None })
}

fn direction(yaw: f32, pitch: f32) -> [f64; 3] {
    let (y, p) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    [-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()]
}

// LanceItem.java:108-118, 233-237, 250-298 (10.18).
fn charge_bonus(speed: f64, minimum: f64, mass: f32, base: f32) -> f32 {
    let speed = speed as f32;
    if f64::from(speed) < minimum || speed <= 0.0 {
        return 0.0;
    }
    (3.0 * mass * speed).clamp(0.0, 0.7 * base)
}

fn charge_target_allowed(attacker_root: i32, target_root: i32) -> bool {
    // ClientEvents.java:35-39 excludes living targets sharing the root vehicle.
    attacker_root != target_root
}

// MedievalWeaponItem.java:110-113 (10.18): a uniform integer in [0, 20),
// multiplied by the incoming damage relative to the current weapon modifier.
fn roll_dismount(scale: f32, roll: u8) -> bool {
    f32::from(roll) * scale >= 14.0
}

// The release attempts the dismount before applying the hit's damage.
fn halberd_dismount(
    weapon: Weapon,
    passenger: bool,
    scale: f32,
    roll: impl FnOnce() -> u8,
) -> bool {
    weapon.halberd && passenger && roll_dismount(scale, roll())
}

#[derive(Clone, Copy)]
struct Pending {
    attacker: i32,
    target: i32,
    weapon: &'static str,
    tier: &'static str,
    charge_bonus: f32,
    impulse: Option<[f64; 3]>,
    lance_wear: u32,
    dismount: bool,
}

// LanceItem.java:153-161 (10.18): armored or blocking victims can consume
// a substantial fraction of the lance's maximum durability on impact.
fn lance_wear(
    armor: f32,
    blocking: bool,
    tier: Tier,
    max_damage: i32,
    bonus: f32,
    roll: f64,
) -> u32 {
    if blocking || armor >= 9.0 * (tier.bonus + 1.0) {
        (f64::from(0.6 + bonus / 20.0) * roll * f64::from(max_damage)) as u32
    } else {
        1
    }
}

// LanceItem.java:64-80,301-308 (10.18): recover the shaft and
// the material-specific fragments when the lance breaks.
fn lance_break_drops(tier: Tier) -> impl Iterator<Item = (&'static str, i32)> {
    let material: &[(&str, i32)] = match tier.id {
        "iron" => &[("minecraft:iron_ingot", 1)],
        "gold" => &[("minecraft:gold_ingot", 1)],
        "diamond" => &[("minecraft:diamond", 1)],
        "netherite" => &[("minecraft:netherite_ingot", 1), ("minecraft:diamond", 1)],
        "steel" => &[("magistuarmory:steel_ingot", 1)],
        _ => &[],
    };
    std::iter::once(("minecraft:stick", 2)).chain(material.iter().copied())
}

fn drop_broken_lance(world: World<'_>, attacker: Entity<'_>, tier: Tier) {
    let (Some(view), Ok(stacks)) = (attacker.view(), stacks::require()) else {
        return;
    };
    let [x, y, z] = view.position;
    for (id, count) in lance_break_drops(tier) {
        if let Ok(stack) = fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": count})) {
            stacks.spawn(world, [x, y + 1.0, z], [0.0, 0.18, 0.0], &stack);
        }
    }
    if let Ok(effects) = effects::require() {
        effects.play_entity_sound(
            world,
            attacker.id(),
            "minecraft:entity.item.break",
            effects::SOUND_PLAYERS,
            1.0,
            1.0,
        );
    }
}

fn lance_wear_replacement(
    before: &[u8],
    item: &str,
    wear: u32,
    default_max: i32,
) -> Option<Vec<u8>> {
    use fastnbt::Value;
    let mut stack = fastnbt::from_bytes::<StackNbt>(before).ok()?;
    if !matches!(stack.get("id"), Some(Value::String(id)) if id == item) {
        return None;
    }
    let max_damage = lance_max_damage(Some(&stack), default_max);
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    let damage = match components.get("minecraft:damage") {
        Some(Value::Int(damage)) => *damage,
        None => 0,
        _ => return None,
    };
    let after = i64::from(damage) + i64::from(wear);
    if after >= i64::from(max_damage) {
        return Some(Vec::new());
    }
    components.remove("!minecraft:damage");
    components.insert("minecraft:damage".into(), Value::Int(after as i32));
    set_raised(stack, true)
}

fn wear_lance_on_impact(
    world: World<'_>,
    attacker: Entity<'_>,
    slot: u32,
    item: &str,
    weapon: Weapon,
    tier: Tier,
    wear: u32,
) {
    // LanceItem.java writes damage directly, so Unbreaking does not reduce it.
    let mode = mobs::require().ok().and_then(|api| api.game_mode(attacker));
    if wear == 0 || !matches!(mode, Some(0 | 2)) {
        raise_lance(world, attacker, slot, item);
        return;
    }
    let Some(before) = attacker.player_inventory_stack(slot) else {
        return;
    };
    let (Some(after), Some(transactions)) = (
        lance_wear_replacement(&before, item, wear, weapon.durability(tier)),
        TRANSACTIONS.get(),
    ) else {
        return;
    };
    if transactions.compare(
        world,
        attacker,
        &[SlotEdit {
            slot,
            expected: &before,
            replacement: &after,
        }],
        None,
    ) && after.is_empty()
    {
        drop_broken_lance(world, attacker, tier);
    }
}

// The native pre/post hooks are synchronous on the same thread. Replace the
// pending record on every relevant pre-hit, including rejected hits.
thread_local! {
    static PENDING: Cell<Option<Pending>> = const { Cell::new(None) };
    static AUTOMATIC_CHARGE: Cell<bool> = const { Cell::new(false) };
}

fn before_hit(
    world: World<'_>,
    item: &str,
    attacker: Entity<'_>,
    target: Entity<'_>,
    _damage_type: &str,
    damage: f32,
) -> f32 {
    PENDING.set(None);
    let Some((weapon, tier)) = weapon_profile(item) else {
        return damage;
    };
    if damage <= 0.0
        || !target
            .view()
            .is_some_and(|v| v.kind & moddedmc_api::abi::ENTITY_LIVING != 0)
    {
        return damage;
    }
    let held = attacker
        .player_selected_slot()
        .and_then(|slot| attacker.player_inventory_stack(slot))
        .and_then(|bytes| fastnbt::from_bytes::<StackNbt>(&bytes).ok());
    let armor = attribute(target, "minecraft:armor").floor() as f32;
    let mut bonus = 0.0;
    let mut impulse = None;
    // Native view-ray charges and manual mounted strikes share the same impact.
    // A recent click can request dismount on the independently traced charge.
    if weapon.id == "chivalrylance" && !crate::config::general().disable_lance {
        if held.as_ref().and_then(lance_raised) != Some(false)
            || !attacker.player_selected_slot().is_some_and(|slot| {
                equipment::require()
                    .is_ok_and(|api| api.player_stack_cooldown(attacker, slot, None))
            })
        {
            return 0.0;
        }
        let Some(view) = attacker.view() else {
            return 0.0;
        };
        let (weight, mount) = mass_and_mount(world, attacker);
        if let Some(mount) = mount {
            let dir = direction(view.yaw, view.pitch);
            let speed = dir.iter().zip(mount.motion).map(|(d, v)| d * v).sum();
            let (target_mass, target_mount) = mass_and_mount(world, target);
            if (target.vehicle().is_some() && target_mount.is_none())
                || !charge_target_allowed(mount.id, target_mount.map_or(target.id(), |m| m.id))
            {
                return 0.0;
            }
            if !AUTOMATIC_CHARGE.get()
                && let (Some(tick), Some(dimension), Some(vehicle)) =
                    (world.game_time(), world.dimension_id(), attacker.vehicle())
            {
                LANCE_CLICKS.lock().unwrap().insert(
                    attacker.id(),
                    LanceClick {
                        tick,
                        dimension,
                        vehicle,
                        tier: tier.id,
                    },
                );
            }
            bonus = charge_bonus(speed, mount.minimum, weight, weapon.damage(tier));
            if bonus > 0.0 {
                let strength = (speed as f32 * weight / target_mass.max(f32::EPSILON)).min(1.0);
                impulse = Some(dir.map(|d| d * f64::from(strength)));
            }
        }
        if impulse.is_none() {
            return 0.0;
        }
    }
    let dismount = impulse.is_some() && {
        let scale = lance_click_scale(world, attacker, tier);
        world.random_double().is_some_and(|roll| roll > 1.0 - scale)
    };
    if victim_blocks_with_medieval_item(target) {
        return damage;
    }
    let lance_wear = if impulse.is_some() {
        lance_wear(
            armor,
            target.flags() & moddedmc_api::abi::ENTITY_BLOCKING != 0,
            tier,
            lance_max_damage(held.as_ref(), weapon.durability(tier)),
            bonus,
            if target.flags() & moddedmc_api::abi::ENTITY_BLOCKING != 0
                || armor >= 9.0 * (tier.bonus + 1.0)
            {
                world.random_double().unwrap_or(0.0)
            } else {
                0.0
            },
        )
    } else {
        0
    };
    PENDING.set(Some(Pending {
        attacker: attacker.id(),
        target: target.id(),
        weapon: weapon.id,
        tier: tier.id,
        charge_bonus: bonus,
        impulse,
        lance_wear,
        dismount,
    }));
    damage
}

fn weapon_effect_source(
    weapon: Weapon,
    tier: Tier,
    undead: bool,
    armor: f32,
    charge_bonus: f32,
) -> Option<&'static str> {
    if tier.id == "silver" && undead {
        Some("magistuarmory:silver")
    } else if weapon.armor_piercing > 0 && armor > 0.0 {
        Some("magistuarmory:armor_piercing")
    } else {
        (charge_bonus > 0.0).then_some(LANCE_CHARGE_DAMAGE)
    }
}

// CommonEvents.java dispatches through the causing entity, including mobs and
// indirect hits. Secondary damage uses its own release damage type and can
// trigger the native hurt cooldown independently of the original hit.
fn causing_hit(
    world: World<'_>,
    item: &str,
    attacker: Entity<'_>,
    target: Entity<'_>,
    source: &str,
    damage: f32,
) -> f32 {
    if additional_source(source) || damage <= 0.0 || victim_blocks_with_medieval_item(target) {
        return damage;
    }
    let Some((weapon, tier)) = weapon_profile(item) else {
        return damage;
    };
    let held = equipment::require()
        .ok()
        .and_then(|api| api.living_held_stack(attacker, true))
        .and_then(|bytes| fastnbt::from_bytes::<StackNbt>(&bytes).ok());
    let charge_bonus = if weapon.id == "chivalrylance" {
        apply_lance_impact(world, item, attacker, target)
    } else {
        0.0
    };
    let effect_damage = damage + charge_bonus;
    let scale = effect_damage / effect_attack_damage(weapon, tier, held.as_ref()).max(f32::EPSILON);
    if halberd_dismount(weapon, target.vehicle().is_some(), scale, || {
        world.random_int(20).unwrap_or(0) as u8
    }) {
        target.stop_riding();
    }
    let armor = attribute(target, "minecraft:armor").floor() as f32;
    let undead = !crate::config::general().disable_silver_damage
        && tags::require()
            .is_ok_and(|t| t.contains("entity_type", "minecraft:undead", target.type_id()));
    let mitigate = |amount| {
        equipment::require()
            .ok()
            .and_then(|api| api.damage_after_absorb(target, Some(attacker), source, amount))
            .unwrap_or((amount, 0.0))
    };
    let secondary = weapon_effect_source(weapon, tier, undead, armor, charge_bonus);
    if let Some(kind) = secondary.filter(|kind| *kind != LANCE_CHARGE_DAMAGE) {
        let bonus = extra_damage(weapon, tier, undead, armor, effect_damage, scale, mitigate);
        target.hurt_by(attacker.id(), kind, effect_damage + bonus);
    }
    if weapon.flamebladed {
        let absorbed = mitigate(effect_damage * scale).0;
        if target.type_id().trim_start_matches("minecraft:") != "creeper" {
            let existing = effects::require()
                .ok()
                .and_then(|e| e.effect_instance(target, LACERATION))
                .map(|e| (e.duration, e.amplifier));
            let (duration, amplifier) = laceration(absorbed, existing);
            if duration > 0 {
                if existing.is_some() {
                    target.remove_effect(LACERATION);
                }
                target.add_effect(LACERATION, duration, amplifier, true, true);
            }
        }
    }
    // LanceItem.onHurtEntity uses the charge damage type only when the base
    // weapon behavior did not already deliver silver or piercing damage.
    if secondary == Some(LANCE_CHARGE_DAMAGE) {
        target.hurt_by(attacker.id(), LANCE_CHARGE_DAMAGE, effect_damage);
    }
    damage
}

fn laceration(damage: f32, existing: Option<(i32, u8)>) -> (i32, u8) {
    let (duration, amplifier) = (
        (damage * LACERATION_TICKS_PER_DAMAGE) as i32,
        (damage as u8).min(LACERATION_MAX_AMPLIFIER),
    );
    existing.map_or((duration, amplifier), |(d, a)| {
        (d.max(duration), a.max(amplifier))
    })
}

fn apply_lance_impact(
    world: World<'_>,
    item: &str,
    attacker: Entity<'_>,
    target: Entity<'_>,
) -> f32 {
    let Some(pending) = PENDING.take() else {
        return 0.0;
    };
    let Some((weapon, tier)) = weapon_profile(item) else {
        return 0.0;
    };
    if pending.attacker != attacker.id()
        || pending.target != target.id()
        || pending.weapon != weapon.id
        || pending.tier != tier.id
    {
        return 0.0;
    }
    if let Some(impulse) = pending.impulse {
        let speed = attribute(attacker, "minecraft:attack_speed");
        if speed > 0.0
            && let Ok(api) = equipment::require()
        {
            let ticks = (20.0 / speed) as u32;
            for slot in 0..36 {
                api.player_stack_cooldown(attacker, slot, Some(ticks));
            }
        }
        let push = |entity: Entity<'_>| {
            if let Some(view) = entity.view() {
                entity.change(&moddedmc_api::abi::EntityChange {
                    mask: moddedmc_api::abi::SET_MOTION,
                    motion: std::array::from_fn(|i| view.motion[i] + impulse[i]),
                    ..Default::default()
                });
            }
        };
        if let Some(mount) = mass_and_mount(world, target).1 {
            if let Some(entities) = ENTITIES.get() {
                entities.with_entity(world, mount.id, push);
            }
            if pending.dismount {
                target.stop_riding();
            }
        } else {
            push(target);
        }
        if let Some(slot) = attacker.player_selected_slot() {
            wear_lance_on_impact(
                world,
                attacker,
                slot,
                item,
                weapon,
                tier,
                pending.lance_wear,
            );
        }
    }
    pending.charge_bonus
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "fixture assertions")]
mod tests {
    use super::*;

    #[test]
    fn charge_wear_raises_survivors_and_stops_at_max_damage() {
        let item = "magistuarmory:iron_chivalrylance";
        let before = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": item, "count": 1i32,
            "components": {"minecraft:damage": 12i32, "minecraft:max_damage": 16i32}
        }))
        .unwrap();
        let result = lance_wear_replacement(&before, item, 3, 100).unwrap();
        let stack: StackNbt = fastnbt::from_bytes(&result).unwrap();
        assert_eq!(lance_raised(&stack), Some(true));
        let fastnbt::Value::Compound(components) = &stack["components"] else {
            panic!("components missing")
        };
        assert_eq!(components["minecraft:damage"], fastnbt::Value::Int(15));
        assert!(
            lance_wear_replacement(&before, item, 4, 100)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn release_parry_roll_uses_strict_weight_threshold() {
        // Java nextInt(18) draws 0 through 17, with a strict > comparison.
        for (weight, successes) in [(0.0, 17), (4.0, 13), (4.5, 13), (17.0, 0)] {
            assert_eq!(
                (0..18)
                    .filter(|&roll| {
                        parry_succeeds(weight, true, "minecraft:mob_attack", false, |bound| {
                            assert_eq!(bound, 18);
                            Some(roll)
                        })
                    })
                    .count(),
                successes
            );
        }
        assert_eq!(blocking_reaction(12.0, 8.0, false, 1.0), (12.0, 12));
        assert_eq!(blocking_reaction(12.0, 8.0, true, 1.0), (4.0, 18));
        assert_eq!(blocking_reaction(8.0, 8.0, true, 1.0), (0.0, 8));
    }

    #[test]
    fn only_randomized_direct_non_explosions_consume_a_parry_roll() {
        let no_draw = |_| panic!("the hit should not sample world randomness");
        assert!(!parry_succeeds(
            4.0,
            false,
            "minecraft:arrow",
            false,
            no_draw
        ));
        for source in ["minecraft:explosion", "minecraft:player_explosion"] {
            assert!(!parry_succeeds(4.0, true, source, false, no_draw));
        }
        assert!(parry_succeeds(
            4.0,
            true,
            "minecraft:mob_attack",
            true,
            no_draw
        ));
        assert!(!parry_succeeds(
            4.0,
            true,
            "minecraft:mob_attack",
            false,
            |_| None
        ));
    }

    #[test]
    fn shield_overflow_and_durability_follow_material_limit_and_piercing() {
        let (shield, tier) = crate::shield_profile("magistuarmory:steel_rondache").unwrap();
        let cap = shield.max_block_damage(tier);
        assert_eq!(blocking_reaction(cap, cap, true, 1.0), (0.0, cap as i32));
        assert_eq!(
            blocking_reaction(cap + 4.0, cap, true, 1.0),
            (4.0, ((cap + 4.0) * 1.5) as i32)
        );
        assert_eq!(armor_piercing_wear_factor(None), 1.0);
        assert_eq!(armor_piercing_wear_factor(Some(0)), 0.0);
        assert_eq!(armor_piercing_wear_factor(Some(50)), 1.0);
        assert!((armor_piercing_wear_factor(Some(25)) - 1.0 / 3.0).abs() < 0.0001);
        assert_eq!(
            blocking_reaction(12.0, 8.0, true, armor_piercing_wear_factor(Some(25))),
            (4.0, 6)
        );
        assert_eq!(
            blocking_reaction(12.0, 8.0, true, armor_piercing_wear_factor(Some(100))),
            (4.0, i32::MAX)
        );
        assert_eq!(blocking_reaction(12.0, f32::INFINITY, true, 1.0), (0.0, 12));
    }

    #[test]
    fn overflow_keeps_the_original_block_and_uses_the_unattributed_damage_type() {
        let native = BlockingResolution {
            blocked: 12.0,
            wear: 13,
        };
        let (extra, wear) = blocking_reaction(12.0, 8.0, true, 1.0);
        let limited = attributed_block(native, extra, wear);
        assert_eq!(limited.block.blocked, 12.0);
        assert_eq!(limited.block.wear, 31);
        assert_eq!(limited.secondary, Some(("magistuarmory:additional", 4.0)));

        let (extra, wear) = blocking_reaction(12.0, 8.0, false, 1.0);
        let failed_parry = attributed_block(native, extra, wear);
        assert_eq!(failed_parry.block.blocked, 12.0);
        assert_eq!(
            failed_parry.secondary,
            Some(("magistuarmory:additional", 12.0))
        );
        assert_eq!(attributed_block(native, 0.0, 12).secondary, None);
    }

    #[test]
    fn additional_damage_does_not_reenter_release_weapon_or_shield_effects() {
        for source in [
            "minecraft:generic",
            "minecraft:magic",
            "magistuarmory:additional",
            "magistuarmory:entity_additional",
            "magistuarmory:silver",
            "magistuarmory:armor_piercing",
        ] {
            assert!(additional_source(source), "{source}");
        }
        for source in [
            "minecraft:player_attack",
            "minecraft:mob_attack",
            "minecraft:arrow",
            "minecraft:explosion",
            "other:custom",
        ] {
            assert!(!additional_source(source), "{source}");
        }
    }
    #[test]
    fn special_effects_use_builtin_damage_selected_by_penalty_marker() {
        use fastnbt::Value;
        let id = "magistuarmory:iron_concavehalberd";
        let (weapon, tier) = weapon_profile(id).unwrap();
        assert!(weapon.two_handed > 1);
        let mut attributes = crate::weapon_attributes(id, weapon, tier, 0);
        let Value::Compound(damage) = &mut attributes[0] else {
            panic!("expected attack damage modifier");
        };
        damage.insert("amount".into(), Value::Double(20.0));
        let full = weapon_stats(weapon, tier, 0).0;
        let reduced = weapon_stats(weapon, tier, weapon.two_handed).0;
        assert!(reduced < full);
        for (marker, expected) in [(0, full), (-1, full), (1, reduced), (3, reduced)] {
            let stack = HashMap::from([(
                "components".into(),
                crate::map([
                    (
                        "minecraft:attribute_modifiers",
                        Value::List(attributes.clone()),
                    ),
                    (
                        "minecraft:custom_data",
                        crate::map([(PENALTY_KEY, Value::Int(marker))]),
                    ),
                ]),
            )]);
            assert!((effect_attack_damage(weapon, tier, Some(&stack)) - expected).abs() < 0.0001);
        }
        assert!((effect_attack_damage(weapon, tier, None) - full).abs() < 0.0001);
    }

    #[test]
    fn lance_break_drops_match_release_materials() {
        // LanceItem.java:64-80 (10.18).
        for tier in crate::catalog::TIERS {
            let mut expected = vec![("minecraft:stick", 2)];
            match tier.id {
                "iron" => expected.push(("minecraft:iron_ingot", 1)),
                "gold" => expected.push(("minecraft:gold_ingot", 1)),
                "diamond" => expected.push(("minecraft:diamond", 1)),
                "netherite" => {
                    expected.extend([("minecraft:netherite_ingot", 1), ("minecraft:diamond", 1)])
                }
                "steel" => expected.push(("magistuarmory:steel_ingot", 1)),
                _ => {}
            }
            assert_eq!(
                lance_break_drops(*tier).collect::<Vec<_>>(),
                expected,
                "{}",
                tier.id
            );
        }
    }
    #[test]
    fn medieval_blocking_takes_priority_over_attacker_effects() {
        assert!(medieval_blocking_item("magistuarmory:iron_pavese"));
        assert!(medieval_blocking_item("magistuarmory:iron_ranseur"));
        assert!(!medieval_blocking_item("minecraft:shield"));
        assert!(!medieval_blocking_item("minecraft:iron_sword"));
        for weapon in crate::catalog::WEAPONS {
            let id = format!("magistuarmory:iron_{}", weapon.id);
            if let Some((profile, _)) = weapon_profile(&id) {
                assert_eq!(medieval_blocking_item(&id), profile.can_block);
            }
        }
    }

    #[test]
    fn shield_in_either_hand_prevents_weapon_blocking() {
        // MedievalWeaponItem.java:219-229 checks both hands for ShieldItem.
        let weapon = "magistuarmory:steel_ranseur";
        for shield in [
            "minecraft:shield",
            "magistuarmory:steel_rondache",
            "magistuarmory:corruptedroundshield",
        ] {
            assert!(shield_prevents_weapon_block(
                weapon,
                Some(weapon),
                Some(shield)
            ));
            assert!(shield_prevents_weapon_block(
                weapon,
                Some(shield),
                Some(weapon)
            ));
            assert!(!shield_prevents_weapon_block(
                shield,
                Some(weapon),
                Some(shield)
            ));
        }
        assert!(!shield_prevents_weapon_block(weapon, Some(weapon), None));
        assert!(!shield_prevents_weapon_block(
            weapon,
            Some(weapon),
            Some("minecraft:torch")
        ));
        assert!(!shield_prevents_weapon_block(
            weapon,
            Some(weapon),
            Some("other:steel_rondache")
        ));
        assert!(!shield_prevents_weapon_block(
            "magistuarmory:steel_stylet",
            None,
            Some("minecraft:shield")
        ));
    }

    #[test]
    fn lance_impact_wear_uses_material_armor_threshold_and_charge_bonus() {
        let (weapon, tier) = weapon_profile("magistuarmory:iron_chivalrylance").unwrap();
        let max = weapon.durability(tier);
        let threshold = 9.0 * (tier.bonus + 1.0);
        // LanceItem.java:158-161: threshold is inclusive; blocking is independent.
        assert_eq!(lance_wear(threshold - 1.0, false, tier, max, 8.0, 0.5), 1);
        assert_eq!(
            lance_wear(threshold, false, tier, max, 8.0, 0.5),
            (max / 2) as u32
        );
        assert_eq!(lance_wear(0.0, true, tier, max, 8.0, 0.5), (max / 2) as u32);
        assert_eq!(lance_wear(threshold, false, tier, max, 0.0, 0.0), 0);
    }
    #[test]
    fn lance_impact_wear_uses_the_held_stacks_max_damage() {
        let (weapon, tier) = weapon_profile("magistuarmory:iron_chivalrylance").unwrap();
        let default = weapon.durability(tier);
        let stack = HashMap::from([(
            "components".into(),
            crate::map([("minecraft:max_damage", fastnbt::Value::Int(2000))]),
        )]);
        let max = lance_max_damage(Some(&stack), default);
        assert_eq!(lance_wear(0.0, true, tier, max, 8.0, 0.5), 1000);
        assert_eq!(lance_wear(0.0, false, tier, max, 8.0, 0.5), 1);
        assert_eq!(lance_max_damage(Some(&HashMap::new()), default), default);
        assert_eq!(lance_max_damage(None, default), default);
    }

    #[test]
    fn armor_piercing_uses_the_mitigated_part_of_the_hit() {
        let (weapon, tier) = weapon_profile("magistuarmory:silver_stylet").unwrap();
        let mitigate = |amount| {
            assert_eq!(amount, 10.0);
            (4.0, 0.0)
        };
        assert!((extra_damage(weapon, tier, false, 20.0, 10.0, 1.0, mitigate) - 0.9).abs() < 0.001);
        assert_eq!(
            extra_damage(weapon, tier, false, 0.0, 10.0, 1.0, |_| panic!("unarmored")),
            0.0
        );
        assert!(
            (extra_damage(weapon, tier, false, 20.0, 10.0, 1.0, |_| (3.2, 0.0)) - 1.02).abs()
                < 0.001
        );
        assert!((extra_damage(weapon, tier, false, 20.0, 10.0, 0.5, mitigate) - 0.9).abs() < 0.001);
    }
    #[test]
    fn silver_bonus_scales_and_takes_precedence_over_piercing() {
        let (weapon, silver) = weapon_profile("magistuarmory:silver_stylet").unwrap();
        let (_, iron) = weapon_profile("magistuarmory:iron_stylet").unwrap();
        // CombatHelper.java:61-64: round 6 / weapon speed to two decimal places.
        assert!((weapon.silver_damage(silver) - 3.75).abs() < 0.001);
        // MedievalWeaponItem.java:110,116-119,270-277: undead only, scaled
        // by attack strength, even without armor; never stack with piercing.
        assert!(
            (extra_damage(weapon, silver, true, 0.0, 10.0, 0.5, |amount| (amount, 0.0)) - 1.875)
                .abs()
                < 0.001
        );
        assert!(
            (extra_damage(weapon, silver, true, 20.0, 10.0, 0.5, |amount| {
                assert_eq!(amount, 3.75);
                (1.03125, 0.0)
            }) - 0.515625)
                .abs()
                < 0.001
        );
        assert_eq!(
            extra_damage(weapon, silver, false, 0.0, 10.0, 1.0, |_| panic!(
                "unarmored"
            )),
            0.0
        );
        assert_eq!(
            extra_damage(weapon, iron, true, 0.0, 10.0, 1.0, |_| panic!("unarmored")),
            0.0
        );
        assert!(
            (extra_damage(weapon, iron, true, 20.0, 10.0, 1.0, |_| (4.0, 0.0)) - 0.9).abs() < 0.001
        );
    }
    #[test]
    fn piercing_subtracts_remaining_absorption_again_and_clamps() {
        assert!((pierced_damage(10.0, 15, 2.176, 0.0) - 1.1736).abs() < 0.001);
        assert!((pierced_damage(10.0, 15, 4.0, 2.0) - 1.2).abs() < 0.001);
        assert!((pierced_damage(10.0, 15, 0.0, 8.0) - 1.5).abs() < 0.001);
        assert_eq!(pierced_damage(10.0, 15, 11.0, 0.0), 0.0);
    }

    #[test]
    fn lance_charge_uses_its_own_source_when_no_other_weapon_effect_deals_damage() {
        let (weapon, iron) = weapon_profile("magistuarmory:iron_chivalrylance").unwrap();
        let (_, silver) = weapon_profile("magistuarmory:silver_chivalrylance").unwrap();
        assert_eq!(weapon_effect_source(weapon, iron, false, 0.0, 0.0), None);
        assert_eq!(
            weapon_effect_source(weapon, iron, false, 0.0, 2.0),
            Some(LANCE_CHARGE_DAMAGE)
        );
        assert_eq!(
            weapon_effect_source(weapon, iron, false, 3.0, 2.0),
            Some("magistuarmory:armor_piercing")
        );
        assert_eq!(
            weapon_effect_source(weapon, silver, true, 3.0, 2.0),
            Some("magistuarmory:silver")
        );
    }

    #[test]
    fn charge_threshold_cap_and_direction() {
        // LanceItem.java:108-118, 233-237: float projection, double minimum, 70% cap.
        assert_eq!(charge_bonus(0.232, 0.233, 3.0, 10.0), 0.0);
        assert_eq!(charge_bonus(0.233, 0.233, 3.0, 10.0), 0.0);
        assert!((charge_bonus(0.233_001, 0.233, 3.0, 10.0) - 2.097).abs() < 0.001);
        assert_eq!(charge_bonus(1.0, 0.233, 10.0, 10.0), 7.0);
        assert_eq!(charge_bonus(-1.0, 0.233, 10.0, 10.0), 0.0);
        assert_eq!(charge_bonus(0.25, 0.25, 2.0, 10.0), 1.5);
        assert_eq!(direction(0.0, 0.0), [0.0, 0.0, 1.0]);
    }
    #[test]
    fn lance_excludes_own_mount_and_other_passengers() {
        // ClientEvents.java:35-39.
        assert!(!charge_target_allowed(42, 42));
        assert!(charge_target_allowed(42, 43));
    }

    #[test]
    fn lance_uses_mount_specific_minimum_and_forward_speed() {
        // LanceItem.java:110-114, 250-264.
        let forward = direction(90.0, 0.0);
        let projected: f64 = forward
            .iter()
            .zip([-0.3, 0.0, 0.0])
            .map(|(d, v)| d * v)
            .sum();
        assert!(charge_bonus(projected, 0.25, 2.0, 10.0) > 1.79);
        assert_eq!(charge_bonus(projected, 0.35, 2.0, 10.0), 0.0);
        assert_eq!(charge_bonus(-projected, 0.233, 2.0, 10.0), 0.0);
    }
    #[test]
    fn lance_click_window_decays_over_five_ticks() {
        let click = LanceClick {
            tick: 100,
            dimension: "minecraft:overworld",
            vehicle: 10,
            tier: "iron",
        };
        assert_eq!(click.scale(99), 0.0);
        assert_eq!(click.scale(100), 1.0);
        assert_eq!(click.scale(101), 0.8);
        assert_eq!(click.scale(104), 0.2);
        assert_eq!(click.scale(105), 0.0);
    }

    #[test]
    fn halberd_dismount_probability_matches_release() {
        // MedievalWeaponItem.java:110-113, 162-165.
        let successes = |scale| (0..20).filter(|&roll| roll_dismount(scale, roll)).count();
        assert_eq!(successes(0.5), 0);
        assert_eq!(successes(1.0), 6);
        assert_eq!(successes(2.0), 13);
        assert!(!roll_dismount(1.0, 13));
        assert!(roll_dismount(1.0, 14));
        let (weapon, tier) = weapon_profile("magistuarmory:iron_concavehalberd").unwrap();
        assert!(weapon.halberd);
        let full = weapon_stats(weapon, tier, 0).0;
        let penalized = weapon_stats(weapon, tier, weapon.two_handed).0;
        assert_eq!(successes(penalized / penalized), 6);
        assert!(successes(penalized / full) <= 6);
    }

    #[test]
    fn laceration_refresh() {
        assert_eq!(laceration(1.5, None), (75, 1));
        assert_eq!(laceration(4.0, Some((300, 1))), (300, 2));
        assert_eq!(laceration(0.5, Some((10, 2))), (25, 2));
    }

    #[test]
    fn halberd_roll() {
        assert!(!roll_dismount(1.0, 13));
        assert!(roll_dismount(1.0, 14));
        assert!(!roll_dismount(0.5, 19));
    }

    #[test]
    fn incoming_halberd_hit_can_dismount_before_health_damage() {
        let (halberd, _) = weapon_profile("magistuarmory:iron_concavehalberd").unwrap();
        let (sword, _) = weapon_profile("magistuarmory:iron_stylet").unwrap();
        assert!(halberd_dismount(halberd, true, 1.0, || 14));
        assert!(!halberd_dismount(halberd, false, 1.0, || panic!(
            "not mounted"
        )));
        assert!(!halberd_dismount(sword, true, 1.0, || panic!(
            "not a halberd"
        )));
        assert!(!halberd_dismount(halberd, true, 1.0, || 13));
    }

    #[test]
    fn laceration_truncates_caps_and_refreshes_independently() {
        // LacerationEffect.java:20-21: RGB color and max-health modifier.
        assert_eq!(LACERATION_COLOR, 0x660000);
        assert_eq!(LACERATION_HEALTH_PER_LEVEL, -2.0);
        // LacerationEffect.java:54-55: truncate both values, cap amplifier at 2.
        assert_eq!(laceration(0.0, None), (0, 0));
        assert_eq!(laceration(0.125, None), (6, 0));
        assert_eq!(laceration(1.5, None), (75, 1));
        assert_eq!(laceration(10.0, None), (500, 2));
        // LacerationEffect.java:57-65: preserve the larger duration and
        // amplifier separately, even when they come from different hits.
        assert_eq!(laceration(4.0, Some((300, 1))), (300, 2));
        assert_eq!(laceration(0.5, Some((10, 2))), (25, 2));
        assert_eq!(laceration(0.0, Some((80, 1))), (80, 1));
    }

    #[test]
    fn impact_raises_only_the_surviving_lance_and_preserves_wear() {
        use fastnbt::Value;
        let item = "magistuarmory:iron_chivalrylance";
        let before = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": item,
            "count": 1i32,
            "components": {
                "minecraft:damage": 17i32,
                "minecraft:custom_data": { "other": 42i32 }
            }
        }))
        .unwrap();
        let after = raised_lance_replacement(&before, item).unwrap();
        let stack: StackNbt = fastnbt::from_bytes(&after).unwrap();
        assert_eq!(stack_marker(&stack, RAISED), Some(1));
        assert_eq!(stack_marker(&stack, "other"), Some(42));
        let Some(Value::Compound(components)) = stack.get("components") else {
            panic!("missing components");
        };
        assert_eq!(components.get("minecraft:damage"), Some(&Value::Int(17)));
        assert!(raised_lance_replacement(&after, item).is_none());
        assert!(raised_lance_replacement(&before, "minecraft:stick").is_none());
        assert!(raised_lance_replacement(&[], item).is_none());
    }

    #[test]
    fn only_one_is_a_raised_lance_marker() {
        let item = "magistuarmory:iron_chivalrylance";
        for marker in [-1i32, 0, 1, 2] {
            let before = fastnbt::to_bytes(&fastnbt::nbt!({
                "id": item,
                "count": 1i32,
                "components": {
                    "minecraft:custom_data": { "magistuarmory:lance_raised": marker }
                }
            }))
            .unwrap();
            let stack: StackNbt = fastnbt::from_bytes(&before).unwrap();
            assert_eq!(lance_raised(&stack), Some(marker == 1));
            let replacement = raised_lance_replacement(&before, item);
            if marker == 1 {
                assert!(replacement.is_none());
            } else {
                let after: StackNbt = fastnbt::from_bytes(&replacement.unwrap()).unwrap();
                assert_eq!(lance_raised(&after), Some(true));
            }
        }
    }

    #[test]
    fn lance_raised_marker_preserves_penalty_and_other_data() {
        use fastnbt::Value;
        let stack = HashMap::from([(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:custom_data".into(),
                Value::Compound(HashMap::from([
                    (PENALTY_KEY.into(), Value::Int(2)),
                    ("other".into(), Value::String("keep".into())),
                ])),
            )])),
        )]);
        assert_eq!(stack_marker(&stack, RAISED), Some(0));
        let raised: StackNbt =
            fastnbt::from_bytes(&set_raised(stack.clone(), true).unwrap()).unwrap();
        assert_eq!(stack_marker(&raised, RAISED), Some(1));
        assert_eq!(stack_marker(&raised, PENALTY_KEY), Some(2));
        let lowered: StackNbt = fastnbt::from_bytes(&set_raised(raised, false).unwrap()).unwrap();
        assert_eq!(
            lowered,
            fastnbt::from_bytes::<StackNbt>(&set_raised(stack, false).unwrap()).unwrap()
        );
    }
}
