use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, client_presentation,
    content::{self, BlockUpdate, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    equipment::{self, Slot},
    interaction::{self, Interaction, InteractionExtension, UseMob, UseOnBlock, UseResult},
    mob_ai,
    mobs::{self, Mob, MobsExtension, carrier_behavior},
    services::create_wireless_inputs,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub(super) const KIND: &str = "railways:conductor";
const CASING: &str = "create:andesite_casing";
const BLUE: i8 = 11;
const GOGGLES: &str = "create:goggles";
const REDSTONE_LINK: &str = "create:redstone_link";
const LINKED_CONTROLLER: &str = "create:linked_controller";
pub(super) const LENS: &str = "railways:remote_lens";

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Job {
    #[default]
    RedstoneOperator,
    Spy,
    RemoteControl,
}

impl Job {
    fn attachment(self) -> &'static str {
        match self {
            Self::RedstoneOperator => "",
            Self::Spy => "spy",
            Self::RemoteControl => "remote_control",
        }
    }

    fn equipment(self) -> Option<&'static str> {
        match self {
            Self::RedstoneOperator => None,
            Self::Spy => Some(GOGGLES),
            Self::RemoteControl => Some(REDSTONE_LINK),
        }
    }
}

#[derive(Deserialize)]
struct ItemId {
    id: String,
}

#[derive(Deserialize, Serialize)]
struct State {
    color: i8,
    #[serde(default)]
    job: Job,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wireless_bindings: Option<fastnbt::ByteArray>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            color: BLUE,
            job: Job::default(),
            wireless_bindings: None,
        }
    }
}

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::CompareTransition)?;
    content::require()?.require_extension(WorldExtension::CollisionShape)?;
    entities::require()?.require_extension(EntitiesExtension::MobGeometry)?;
    entities::require()?.require_extension(EntitiesExtension::RidingQueries)?;
    entities::require()?.require_extension(EntitiesExtension::Movement)?;
    entities::require()?.require_extension(EntitiesExtension::Player)?;
    entities::require()?.require_extension(EntitiesExtension::IncomingDamage)?;
    equipment::require()?.require_living_actions()?;
    interaction::require()?.require_extension(InteractionExtension::MobUse)?;
    interaction::require()?.require_extension(InteractionExtension::HandEntityTransaction)?;
    moddedmc_api::stacks::require()?;
    mobs::require()?.require_extension(MobsExtension::ConversionSpawn)?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    mobs::require_health()?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    client_presentation::require()?;
    mob_ai::require()?.require_extension(mob_ai::MobAiExtension::RuntimeNavigator)?;
    mob_ai::require()?.require_extension(mob_ai::MobAiExtension::Combat)?;
    mob_ai::require()?.require_extension(mob_ai::MobAiExtension::DamageSource)?;
    create_wireless_inputs::require()?;
    effects::require()?.require_mob_sounds()?;
    Ok(())
}

pub(super) fn register(
    registry: &mut Registry<'_>,
    interaction: Interaction,
) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    mobs::require().map_err(missing)?.add_mob(
        registry,
        &Mob {
            id: KIND,
            carrier: "minecraft:iron_golem",
            attributes: &[
                ("minecraft:max_health", 20.0),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:knockback_resistance", 1.0),
                ("minecraft:armor", 8.0),
                ("minecraft:armor_toughness", 8.0),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        registry,
        KIND,
        [0.6, 1.5, 1.5 * 0.76],
        false,
        "",
    )?;
    mob_ai::require()
        .map_err(missing)?
        .replace_goals(registry, KIND)?;
    mob_ai::require()
        .map_err(missing)?
        .on_hurt(registry, KIND, hurt)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        registry,
        KIND,
        carrier_behavior::ALL,
        Some(tick),
        None,
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        registry,
        KIND,
        "",
        "minecraft:block.netherite_block.break",
        "minecraft:block.netherite_block.break",
        "",
    )?;
    mobs::require()
        .map_err(missing)?
        .on_death(registry, KIND, drop_schedules)?;
    interaction.on_use_mob(registry, KIND, use_mob)
}

pub(super) fn use_cap(context: &mut UseOnBlock<'_>) -> Option<UseResult> {
    let color = context
        .item
        .strip_prefix("railways:")?
        .strip_suffix("_conductor_cap")?;
    let index = color_index(color)?;
    let content = content::require().ok()?;
    let mut state = [content::UNLOADED_STATE];
    let world = context.world;
    let pos = context.position;
    if !world.read(&[pos], &mut state)
        || content.describe_state(state[0])?.split('[').next()? != CASING
    {
        return None;
    }
    if !context.player.is_some_and(Entity::may_build) {
        return Some(UseResult::Fail);
    }
    let (Ok(mobs), Ok(entities), Ok(equipment), Some(cap)) = (
        mobs::require(),
        entities::require(),
        equipment::require(),
        context.stack.read(),
    ) else {
        return Some(UseResult::Fail);
    };
    let air = content.state("minecraft:air")?;
    let update = BlockUpdate {
        position: pos,
        state: air,
        flags: content::UPDATE_ALL,
    };
    if !world.compare_transition(update, state[0], None) {
        return Some(UseResult::Fail);
    }
    let id = mobs.spawn_conversion(
        world,
        KIND,
        [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y),
            f64::from(pos.z) + 0.5,
        ],
    );
    let initialized = id
        .and_then(|id| {
            entities.with_entity(world, id, |mob| {
                let valid = save_color(mob, index)
                    && equipment.set_living_equipment(mob, Slot::Head, Some(&cap), true);
                if !valid {
                    mob.discard();
                }
                valid
            })
        })
        .unwrap_or(false);
    if !initialized {
        world.compare_transition(
            BlockUpdate {
                state: state[0],
                ..update
            },
            air,
            None,
        );
        return Some(UseResult::Fail);
    }
    if context.creative {
        Some(UseResult::Success)
    } else {
        context.stack.shrink(1);
        Some(UseResult::Consume)
    }
}

fn color_index(key: &str) -> Option<i8> {
    super::caps::COLORS
        .iter()
        .position(|&(id, _)| id == key)
        .and_then(|index| i8::try_from(index).ok())
}

fn save_color(mob: Entity<'_>, color: i8) -> bool {
    let mut state = load(mob);
    state.color = color;
    let (Ok(mobs), Ok(state)) = (mobs::require(), fastnbt::to_bytes(&state)) else {
        return false;
    };
    mobs.set_state(mob, &state)
}

pub(super) fn color(mob: Entity<'_>) -> i8 {
    load(mob).color
}

fn load(mob: Entity<'_>) -> State {
    mobs::require()
        .ok()
        .and_then(|mobs| mobs.state(mob))
        .and_then(|bytes| fastnbt::from_bytes::<State>(&bytes).ok())
        .unwrap_or_default()
}

fn direct_player_attack(damage_type: &str, source: Option<(i32, i32)>) -> Option<i32> {
    let (causing, direct) = source?;
    (damage_type == "minecraft:player_attack" && causing >= 0 && causing == direct)
        .then_some(causing)
}

/// The released Conductor substitutes ten incoming damage for a Wrench hit,
/// before ordinary armour and hurt cooldown. Only the ordinary unmounted
/// direct Survival player path is admitted here; leave other roles, mounted
/// carriers and indirect sources to their existing behaviour.
fn hurt(world: World<'_>, mob: Entity<'_>, damage_type: &str, _amount: f32) -> bool {
    if mob.vehicle().is_some() || load(mob).job != Job::RedstoneOperator {
        return true;
    }
    let (Ok(ai), Ok(entities), Ok(equipment), Ok(mobs)) = (
        mob_ai::require(),
        entities::require(),
        equipment::require(),
        mobs::require(),
    ) else {
        return true;
    };
    let Some(id) = direct_player_attack(damage_type, ai.damage_source()) else {
        return true;
    };
    if entities
        .with_entity(world, id, |attacker| {
            attacker.as_player().is_some()
                && attacker.vehicle().is_none()
                && mobs.game_mode(attacker) == Some(0)
                && equipment.living_held_item(attacker, true).as_deref() == Some("create:wrench")
        })
        .unwrap_or(false)
    {
        let _ = mob.set_incoming_damage(10.0);
    }
    true
}

fn tick(world: World<'_>, mob: Entity<'_>) {
    let state = load(mob);
    if state.job == Job::RemoteControl {
        remote_walk(world, mob, &state);
    }
    let Ok(presentation) = mobs::require_presentation() else {
        return;
    };
    let variant = usize::try_from(state.color)
        .ok()
        .and_then(|index| super::caps::COLORS.get(index))
        .map_or("blue", |&(id, _)| id);
    presentation.set(world, mob, "", variant);
    if let Ok(client) = client_presentation::require() {
        client.set_mob_overlay(world, mob, state.job.attachment());
    }
}

/// Released RemoteControlGoal.calculateTarget: opposing strengths cancel on
/// each axis, negative vertical motion is ignored, and speed is the mean of
/// nonzero signed-axis magnitudes (including a downward-only signal).
fn remote_direction([forward, backward, left, right, jump, sneak]: [u8; 6]) -> ([f64; 3], f64) {
    let axes = [
        f64::from(right) - f64::from(left),
        f64::from(jump) - f64::from(sneak),
        f64::from(backward) - f64::from(forward),
    ];
    let count = axes.iter().filter(|&&n| n != 0.0).count();
    let mean = if count == 0 {
        0.0
    } else {
        axes.iter().map(|n| n.abs()).sum::<f64>() / count as f64
    };
    (
        [axes[0] / 15.0, axes[1].max(0.0) / 15.0, axes[2] / 15.0],
        mean,
    )
}

// Railways 1.7.4 creates no conductor listener for a pair of empty samples.
fn configured_strengths(bindings: &[u8], mut strengths: [u8; 6]) -> Option<[u8; 6]> {
    let samples = create_wireless_inputs::decode(bindings)?;
    for (strength, pair) in strengths.iter_mut().zip(samples.as_chunks::<2>().0) {
        if pair.iter().all(|sample| sample.item.is_none()) {
            *strength = 0;
        }
    }
    Some(strengths)
}

fn remote_walk(world: World<'_>, mob: Entity<'_>, state: &State) {
    let (Some(bindings), Some(view), Ok(wireless)) = (
        state.wireless_bindings.as_ref(),
        mob.view(),
        create_wireless_inputs::require(),
    ) else {
        return;
    };
    let bytes: Vec<u8> = bindings.iter().map(|&b| b as u8).collect();
    let [x, y, z] = view.position.map(|n| n.floor() as i32);
    let Some(strengths) = wireless
        .strengths(world, Pos { x, y, z }, &bytes)
        .and_then(|strengths| configured_strengths(&bytes, strengths))
    else {
        return;
    };
    if mob.vehicle().is_some() {
        if let (Some(tracks), Some(uuid)) = (
            super::TRACKS.get(),
            mobs::require().ok().and_then(|mobs| mobs.uuid(mob)),
        ) {
            tracks.submit_seated_controls(world, uuid, strengths);
        }
        return;
    }
    let Ok(ai) = mob_ai::require() else {
        return;
    };
    let (direction, mean) = remote_direction(strengths);
    if direction.iter().map(|n| n * n).sum::<f64>() <= 0.01 {
        return;
    }
    let mut target = std::array::from_fn(|i| view.position[i] + 2.0 * direction[i]);
    let [x, y, z] = target.map(|n| n.floor() as i32);
    let below = Pos {
        x,
        y: y.saturating_sub(1),
        z,
    };
    // Match WalkNodeEvaluator.getFloorLevel for the non-air block below the target.
    let Some(shape) = world.collision_shape(below) else {
        return;
    };
    if !shape.is_empty() {
        target[1] = f64::from(below.y) + shape.iter().map(|b| b.max[1]).fold(0.0, f64::max);
    } else {
        let mut block = [content::UNLOADED_STATE];
        if !world.read(&[below], &mut block) {
            return;
        }
        let Some(desc) = content::require()
            .ok()
            .and_then(|c| c.describe_state(block[0]))
        else {
            return;
        };
        if !matches!(
            desc.split('[').next().unwrap_or_default(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        ) {
            target[1] = f64::from(below.y);
        }
    }
    ai.move_control_target(mob, target, 1.25 * mean / 15.0);
}

fn use_mob(context: &mut UseMob<'_>) -> UseResult {
    let Some(mob) = context.mob else {
        return UseResult::Pass;
    };
    let Some(raw_item) = context.stack.read() else {
        let job = load(mob).job;
        if context.sneaking && job.equipment().is_some() {
            return change_job(context, mob, job, None);
        }
        return collect_schedules(context, mob);
    };
    let Ok(item) = fastnbt::from_bytes::<ItemId>(&raw_item) else {
        return UseResult::Pass;
    };
    if item.id == super::whistle::ID {
        return super::whistle::bind(context, mob);
    }
    if item.id == LENS {
        return bind_lens(context, mob);
    }
    if item.id == LINKED_CONTROLLER && load(mob).job == Job::RemoteControl {
        return copy_controller(mob, &raw_item);
    }
    if load(mob).job == Job::RedstoneOperator {
        let job = match item.id.as_str() {
            GOGGLES => Some(Job::Spy),
            REDSTONE_LINK => Some(Job::RemoteControl),
            _ => None,
        };
        if let Some(job) = job {
            return change_job(context, mob, job, Some(&raw_item));
        }
    }
    let changed = if item.id == CASING {
        mobs::require()
            .ok()
            .and_then(|mobs| mobs.health(mob))
            .filter(|&(health, maximum)| health < maximum)
            .is_some_and(|(_, maximum)| {
                mobs::require_health().is_ok_and(|health| health.set(mob, maximum))
            })
    } else {
        item.id
            .strip_prefix("minecraft:")
            .and_then(|id| id.strip_suffix("_dye"))
            .and_then(color_index)
            .is_some_and(|color| save_color(mob, color))
    };
    if !changed {
        return UseResult::Pass;
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    UseResult::Success
}

fn copy_controller(mob: Entity<'_>, raw_item: &[u8]) -> UseResult {
    let (Ok(wireless), Ok(mobs)) = (create_wireless_inputs::require(), mobs::require()) else {
        return UseResult::Fail;
    };
    let Some(bindings) = wireless.controller(raw_item) else {
        return UseResult::Fail;
    };
    let mut state = load(mob);
    if state.job != Job::RemoteControl {
        return UseResult::Fail;
    }
    state.wireless_bindings = Some(fastnbt::ByteArray::new(
        bindings.into_iter().map(|b| b as i8).collect(),
    ));
    let Ok(bytes) = fastnbt::to_bytes(&state) else {
        return UseResult::Fail;
    };
    // No inventory transaction: the original item remains untouched.
    if mobs.set_state(mob, &bytes) {
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

fn job_stack(job: Job) -> Option<Vec<u8>> {
    let item = job.equipment()?;
    fastnbt::to_bytes(&fastnbt::nbt!({"id": item, "count": 1i32})).ok()
}

fn change_job(context: &UseMob<'_>, mob: Entity<'_>, job: Job, held: Option<&[u8]>) -> UseResult {
    let Ok(mobs) = mobs::require() else {
        return UseResult::Fail;
    };
    let Some(before) = mobs.state(mob) else {
        return UseResult::Fail;
    };
    let mut state = if before.is_empty() {
        State::default()
    } else {
        let Ok(state) = fastnbt::from_bytes::<State>(&before) else {
            return UseResult::Fail;
        };
        state
    };
    let replacement = if let Some(held) = held {
        if state.job != Job::RedstoneOperator || context.stack.count() == 0 {
            return UseResult::Fail;
        }
        if job.equipment().is_none() {
            return UseResult::Fail;
        }
        state.job = job;
        // The released role assignment consumes one job item even in creative.
        if context.stack.count() == 1 {
            Vec::new()
        } else {
            let Ok(mut stack) = fastnbt::from_bytes::<HashMap<String, fastnbt::Value>>(held) else {
                return UseResult::Fail;
            };
            stack.insert(
                "count".into(),
                fastnbt::Value::Int(context.stack.count() as i32 - 1),
            );
            let Ok(bytes) = fastnbt::to_bytes(&stack) else {
                return UseResult::Fail;
            };
            bytes
        }
    } else {
        if state.job != job || !context.sneaking || context.stack.count() != 0 {
            return UseResult::Fail;
        }
        state.job = Job::RedstoneOperator;
        let Some(stack) = job_stack(job) else {
            return UseResult::Fail;
        };
        stack
    };
    let Ok(after) = fastnbt::to_bytes(&state) else {
        return UseResult::Fail;
    };
    if context.compare_hand_entity(held.unwrap_or_default(), &replacement, &before, &after) {
        UseResult::Success
    } else {
        UseResult::Fail
    }
}

#[derive(Deserialize, Serialize)]
struct LensBinding {
    #[serde(rename = "SelectedConductor")]
    conductor: fastnbt::IntArray,
}

fn bind_lens(context: &mut UseMob<'_>, mob: Entity<'_>) -> UseResult {
    if load(mob).job != Job::Spy {
        return UseResult::Pass;
    }
    let Some(uuid) = mobs::require().ok().and_then(|mobs| mobs.uuid(mob)) else {
        return UseResult::Fail;
    };
    let binding = LensBinding {
        conductor: fastnbt::IntArray::new(
            uuid.as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(i32::from_be_bytes)
                .collect(),
        ),
    };
    let Ok(bytes) = fastnbt::to_bytes(&binding) else {
        return UseResult::Fail;
    };
    if !context.stack.set_data(&bytes) {
        return UseResult::Fail;
    }
    if let Some(player) = context.player.and_then(Entity::as_player) {
        player.action_bar("Remote Lens bound");
    }
    if let (Ok(effects), Some(view)) = (effects::require(), mob.view()) {
        effects.play_sound(
            context.world,
            view.position,
            "create:peculiar_bell_use",
            moddedmc_api::abi::SOUND_BLOCKS,
            0.5,
            1.1,
        );
    }
    UseResult::Success
}

pub(super) fn clear_lens(
    world: World<'_>,
    player: Entity<'_>,
    stack: &mut moddedmc_api::interaction::Stack<'_>,
) -> bool {
    if !stack.data().is_some_and(|bytes| {
        fastnbt::from_bytes::<LensBinding>(&bytes).is_ok_and(|binding| binding.conductor.len() == 4)
    }) || !stack.set_data(&[])
    {
        return false;
    }
    if let Some(player) = player.as_player() {
        player.action_bar("Remote Lens cleared");
    }
    if let (Ok(effects), Some(view)) = (effects::require(), player.view()) {
        effects.play_sound(
            world,
            view.position,
            "create:controller_click",
            moddedmc_api::abi::SOUND_BLOCKS,
            0.5,
            1.1,
        );
    }
    true
}

fn collect_schedules(context: &UseMob<'_>, conductor: Entity<'_>) -> UseResult {
    let recipient = context
        .player
        .and_then(|player| mobs::require().ok()?.uuid(player));
    if let (Some(tracks), Some(recipient)) = (super::TRACKS.get(), recipient)
        && tracks.collect_operator_schedules(context.world, conductor, recipient)
    {
        UseResult::Success
    } else {
        UseResult::Pass
    }
}

fn drop_schedules(world: World<'_>, conductor: Entity<'_>) {
    if let Some(tracks) = super::TRACKS.get() {
        tracks.drop_operator_schedules(world, conductor);
    }
    if let (Ok(stacks), Some(view), Some(stack)) = (
        moddedmc_api::stacks::require(),
        conductor.view(),
        job_stack(load(conductor).job),
    ) {
        stacks.spawn(world, view.position, [0.0, 0.1, 0.0], &stack);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moddedmc_api::services::create_wireless_inputs::{FrequencySample, SAMPLES, encode};

    fn empty_samples() -> [FrequencySample; SAMPLES] {
        std::array::from_fn(|_| FrequencySample {
            item: None,
            dye: -1,
        })
    }

    fn item(id: &str, dye: i32) -> FrequencySample {
        FrequencySample {
            item: Some(id.to_owned()),
            dye,
        }
    }

    #[test]
    fn conductor_strengths_ignore_only_pairs_with_both_slots_empty() {
        let mut samples = empty_samples();
        samples[0] = item("minecraft:stick", -1);
        samples[3] = item("minecraft:paper", 0x112233);
        samples[4] = item("minecraft:stone", -1);
        samples[5] = item("minecraft:feather", 0x334455);
        // A dye value cannot make an absent item into a configured frequency.
        samples[8].dye = 0x556677;
        let bindings = encode(&samples).unwrap();
        assert_eq!(
            configured_strengths(&bindings, [1, 2, 3, 4, 5, 6]),
            Some([1, 2, 3, 0, 0, 0])
        );

        let empty = encode(&empty_samples()).unwrap();
        assert_eq!(configured_strengths(&empty, [15; 6]), Some([0; 6]));
    }

    #[test]
    fn unassigned_controller_channels_do_not_drive_a_partial_binding() {
        let mut samples = empty_samples();
        samples[0] = item("minecraft:stick", -1);
        let bindings = encode(&samples).unwrap();
        let observed = [0, 15, 15, 15, 15, 15];
        assert_eq!(remote_direction(observed), ([0.0, 0.0, 1.0], 15.0));
        let masked = configured_strengths(&bindings, observed).unwrap();
        assert_eq!(remote_direction(masked), ([0.0; 3], 0.0));

        let observed = [8, 15, 15, 15, 15, 15];
        let masked = configured_strengths(&bindings, observed).unwrap();
        assert_eq!(masked, [8, 0, 0, 0, 0, 0]);
        assert_eq!(
            remote_direction(masked),
            remote_direction([8, 0, 0, 0, 0, 0])
        );
    }

    #[test]
    fn conductor_strengths_refuse_malformed_bindings() {
        let valid = encode(&empty_samples()).unwrap();
        let mut trailing = valid.clone();
        trailing.push(0);
        let mut wrong_version = valid.clone();
        wrong_version[0] = 2;
        for malformed in [
            &[][..],
            &valid[..valid.len() - 1],
            trailing.as_slice(),
            wrong_version.as_slice(),
        ] {
            assert_eq!(configured_strengths(malformed, [15; 6]), None);
        }
    }
}

#[cfg(test)]
mod damage_tests {
    use super::direct_player_attack;

    #[test]
    fn wrench_override_requires_a_real_direct_player_attack_source() {
        assert_eq!(
            direct_player_attack("minecraft:player_attack", Some((7, 7))),
            Some(7)
        );
        assert_eq!(
            direct_player_attack("minecraft:player_attack", Some((7, 8))),
            None
        );
        assert_eq!(
            direct_player_attack("minecraft:player_attack", Some((-1, -1))),
            None
        );
        assert_eq!(direct_player_attack("minecraft:arrow", Some((7, 7))), None);
        assert_eq!(direct_player_attack("minecraft:player_attack", None), None);
    }
}
