use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::UPDATE_KNOWN_SHAPE,
    content::WorldExtension,
    effects::{self, Effects, SOUND_BLOCKS, SOUND_PLAYERS},
    interaction::{self, Interaction, InteractionExtension, UseOnBlock, UseResult},
    mobs::{self, Mobs},
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};

use crate::{CONTENT, HORIZONTAL_FACINGS, crops, horizontal_index, pot::Stack};

const PUMPKIN: &str = "minecraft:pumpkin";
const KNIVES: &str = "farmersdelight:tools/knives";
const CAKE_SLICE: &str = "farmersdelight:cake_slice";
const CANDLE_CAKES: &str = "farmersdelight:drops_cake_slice";
const LAST_BITE: u8 = 6;
const STEPS: [[f64; 2]; 4] = [[0.0, -1.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]];

struct Host {
    interaction: Interaction,
    effects: Effects,
    mobs: Mobs,
    stacks: ItemStacks,
    tags: Tags,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let content = moddedmc_api::content::require()?;
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::BlockDrops)?;
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::PreBlockUse)?;
    let stacks = stacks::require()?;
    stacks.require_damage()?;
    let _ = HOST.set(Host {
        interaction,
        effects: effects::require()?,
        mobs: mobs::require()?,
        stacks,
        tags: tags::require()?,
    });
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    HOST.get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .interaction
        .on_pre_use_on_block(registry, |args| use_knife(args).unwrap_or(UseResult::Pass))
}

fn use_knife(args: &mut UseOnBlock<'_>) -> Option<UseResult> {
    let (_, name) = args.item.split_once(':')?;
    if !super::KNIVES.iter().any(|knife| knife.path == name) {
        return None;
    }
    let host = HOST.get()?;
    let content = CONTENT.get()?;
    let state = crops::at(args.world, args.position)?;
    let selector = content.describe_state(state)?;
    if selector == PUMPKIN && host.tags.contains("item", KNIVES, args.item) {
        carve(host, args, state)
    } else {
        slice_cake(host, args, state, &selector)
    }
}

fn carve(host: &Host, args: &mut UseOnBlock<'_>, state: u32) -> Option<UseResult> {
    let player = args.player?;
    if !player.may_build() {
        return Some(UseResult::Pass);
    }
    let facing = match args.face {
        0 | 1 => horizontal_index(player.view()?.yaw),
        2 => 0,
        3 => 2,
        4 => 3,
        5 => 1,
        _ => return None,
    };
    let replacement = CONTENT.get()?.state(&format!(
        "minecraft:carved_pumpkin[facing={}]",
        HORIZONTAL_FACINGS[facing]
    ))?;
    let tool = args.stack.read()?;
    let worn = if args.creative {
        tool.clone()
    } else {
        host.stacks.damage(&tool, 1)?
    };
    let seeds = Stack::plain("minecraft:pumpkin_seeds")
        .with_count(4)
        .bytes()?;
    let [x, y, z] = [args.position.x, args.position.y, args.position.z].map(f64::from);
    let [dx, dz] = STEPS[facing];
    let world = args.world;
    let motion = [
        dx * 0.05 + world.random_double()? * 0.02,
        0.05,
        dz * 0.05 + world.random_double()? * 0.02,
    ];
    let mut update = crops::update(args.position, replacement);
    update.flags |= UPDATE_KNOWN_SHAPE;
    if !world.compare_transition(update, state, None) {
        return Some(UseResult::Fail);
    }
    if worn != tool && !args.stack.write(&worn) {
        world.compare_transition(crops::update(args.position, state), replacement, None);
        return Some(UseResult::Fail);
    }
    host.stacks.spawn(
        world,
        [x + 0.5 + dx * 0.65, y + 0.1, z + 0.5 + dz * 0.65],
        motion,
        &seeds,
    );
    host.effects.play_sound(
        world,
        [x + 0.5, y + 0.5, z + 0.5],
        "minecraft:block.pumpkin.carve",
        SOUND_BLOCKS,
        1.0,
        1.0,
    );
    Some(UseResult::Success)
}

fn slice_cake(
    host: &Host,
    args: &mut UseOnBlock<'_>,
    state: u32,
    selector: &str,
) -> Option<UseResult> {
    let content = CONTENT.get()?;
    let world = args.world;
    let block = selector.split('[').next()?;
    let (bites, next, candle_drops) = if host.tags.contains("block", CANDLE_CAKES, block) {
        (
            0,
            content.state("minecraft:cake[bites=1]")?,
            world.block_drops(args.position, None)?,
        )
    } else {
        let bites: u8 = selector
            .strip_prefix("minecraft:cake[bites=")?
            .strip_suffix(']')?
            .parse()
            .ok()?;
        let next = if bites == LAST_BITE {
            content.state("minecraft:air")?
        } else {
            content.state(&format!("minecraft:cake[bites={}]", bites + 1))?
        };
        (bites, next, Vec::new())
    };
    let player = args.player?;
    if !player.may_build() {
        return Some(UseResult::Pass);
    }
    let slice = Stack::plain(CAKE_SLICE).bytes()?;
    if !world.compare_transition(crops::update(args.position, next), state, None) {
        return Some(UseResult::Fail);
    }
    let [x, y, z] = [args.position.x, args.position.y, args.position.z].map(f64::from);
    let center = [x + 0.5, y + 0.5, z + 0.5];
    for candle in candle_drops {
        host.stacks.spawn(world, center, [0.0; 3], &candle);
    }
    host.stacks.spawn(
        world,
        [x + f64::from(bites) * 0.1, y + 0.2, z + 0.5],
        [-0.05, 0.0, 0.0],
        &slice,
    );
    host.effects.play_sound(
        world,
        center,
        "farmersdelight:block.food.slice",
        SOUND_PLAYERS,
        0.8,
        0.8,
    );
    host.mobs.award_stat(player, "minecraft:used", args.item, 1);
    Some(UseResult::Success)
}
