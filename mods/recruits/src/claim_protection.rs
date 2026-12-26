//! Territory checks at the host's available player action boundaries.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    containers::{self, Containers, NO_FACE},
    content::{Content, World, WorldExtension},
    entities::Entity,
    interaction::{
        ExplosionBlocks, Interaction, InteractionExtension, PlayerBlockAction,
        PlayerBlockPermission, PreUseRay,
    },
    tags::{self, Tags},
};

use crate::{
    CONTENT, MOBS, claim_commands,
    claims::{Chunk, Claims},
};

static TAGS: OnceLock<Tags> = OnceLock::new();
static CONTAINERS: OnceLock<Containers> = OnceLock::new();

pub(crate) fn initialize(
    interaction: Interaction,
    content: Content,
) -> Result<(), InterfaceUnavailable> {
    interaction.require_extension(InteractionExtension::PreUseRay)?;
    interaction.require_extension(InteractionExtension::GlobalBlockPermission)?;
    interaction.require_extension(InteractionExtension::EntityBlockPlacement)?;
    interaction.require_extension(InteractionExtension::ExplosionBlocks)?;
    content.require_extension(WorldExtension::DescribeState)?;
    let _ = TAGS.set(tags::require()?);
    let _ = CONTAINERS.set(containers::require()?);
    Ok(())
}

pub(crate) fn register(
    interaction: Interaction,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    interaction.on_pre_use_ray(reg, use_ray)?;
    interaction.on_global_block_permission(reg, global_permission)?;
    interaction.on_entity_block_placement(reg, entity_placement)?;
    interaction.on_explosion_blocks(reg, explosion_blocks)?;
    if let Ok(start) = moddedmc_api::interaction::require_explosion_start() {
        start.register::<TerritoryExplosion>(reg)?;
    }
    Ok(())
}

struct TerritoryExplosion;

impl moddedmc_api::interaction::ExplosionStartPolicy for TerritoryExplosion {
    fn permits(world: World<'_>, center: [f64; 3], creative_operator: bool) -> bool {
        let cfg = crate::config::claims();
        if !cfg.enabled || !cfg.protect_explosions || creative_operator {
            return true;
        }
        admit_center(world.dimension_id(), center, |chunk| {
            claim_commands::load_claims(world).map(|claims| claims.at(chunk).is_some())
        })
    }
}

fn admit_center(
    dimension: Option<&str>,
    center: [f64; 3],
    occupied: impl FnOnce(Chunk) -> Option<bool>,
) -> bool {
    match dimension {
        Some("minecraft:overworld") => {}
        Some(_) => return true,
        None => return false,
    }
    if !center.into_iter().all(f64::is_finite) {
        return false;
    }
    // Recruits 1.15.2 uses Java's integer cast before converting to a chunk.
    let chunk = Chunk::from_block(center[0] as i32, center[2] as i32);
    occupied(chunk) == Some(false)
}

#[derive(Clone, Copy)]
enum Action {
    Break,
    Place,
    Interact,
    Bucket,
}

fn allowed(
    claims: &Claims,
    chunk: Chunk,
    owner: [u8; 16],
    team: &str,
    action: Action,
    require_claim: bool,
) -> bool {
    let Some(claim) = claims.at(chunk) else {
        return matches!(action, Action::Interact | Action::Bucket) || !require_claim;
    };
    (claim.faction_id().is_none() && owner == claim.owner)
        || team == claim.team
        || match action {
            Action::Break => claim.breaking,
            Action::Place => claim.placement,
            Action::Interact => claim.interaction,
            Action::Bucket => false,
        }
}

fn permits(world: World<'_>, entity: Entity<'_>, pos: Pos, action: Action) -> bool {
    let cfg = crate::config::claims();
    if !cfg.enabled || world.dimension_id() != Some("minecraft:overworld") {
        return true;
    }
    let Some(claims) = claim_commands::load_claims(world) else {
        return false;
    };
    let Some(mobs) = MOBS.get() else {
        return false;
    };
    let Some(owner) = mobs.uuid(entity) else {
        return false;
    };
    let Some(factions) = crate::factions::load(world) else {
        return false;
    };
    let chunk = Chunk::from_block(pos.x, pos.z);
    let native_team = mobs.team(entity);
    let team = if claims
        .at(chunk)
        .is_some_and(|claim| claim.faction_id().is_some())
    {
        claim_commands::player_team_key(&factions, native_team.as_deref(), owner)
    } else {
        claim_commands::team_key(native_team.as_deref(), owner)
    };
    allowed(&claims, chunk, owner, &team, action, cfg.require_claim)
}

/// Recheck the commander's permission immediately before an autonomous debit.
pub(crate) fn upkeep_allowed(world: World<'_>, owner: [u8; 16], pos: Pos) -> bool {
    recruit_allowed(world, Some(owner), pos, Action::Interact)
}

pub(crate) fn recruit_break_allowed(world: World<'_>, owner: Option<[u8; 16]>, pos: Pos) -> bool {
    recruit_allowed(world, owner, pos, Action::Break)
}

fn recruit_allowed(world: World<'_>, owner: Option<[u8; 16]>, pos: Pos, action: Action) -> bool {
    if !crate::config::claims().enabled || world.dimension_id() != Some("minecraft:overworld") {
        return true;
    }
    let Some(claims) = claim_commands::load_claims(world) else {
        return false;
    };
    if claims.at(Chunk::from_block(pos.x, pos.z)).is_none() {
        return true;
    }
    let (Some(mobs), Some(entities)) = (MOBS.get(), crate::ENTITIES.get()) else {
        return false;
    };
    let Some(id) = owner.and_then(|owner| mobs.by_uuid(world, &owner)) else {
        return false;
    };
    entities
        .with_entity(world, id, |player| permits(world, player, pos, action))
        .unwrap_or(false)
}

fn global_permission(ctx: &PlayerBlockPermission<'_>, creative_operator: bool) -> bool {
    creative_operator
        || permits(
            ctx.world,
            ctx.player,
            ctx.position,
            match ctx.action {
                PlayerBlockAction::Place => Action::Place,
                PlayerBlockAction::Destroy => Action::Break,
            },
        )
}

fn entity_placement(world: World<'_>, source: Option<Entity<'_>>, pos: Pos, _: u32) -> bool {
    let cfg = crate::config::claims();
    if !cfg.enabled || world.dimension_id() != Some("minecraft:overworld") {
        return true;
    }
    let Some(claims) = claim_commands::load_claims(world) else {
        return false;
    };
    let team = source.and_then(|entity| {
        let mobs = MOBS.get()?;
        mobs.health(entity)?;
        mobs.team(entity)
    });
    permits_entity_placement(
        &claims,
        Chunk::from_block(pos.x, pos.z),
        team.as_deref(),
        cfg.require_claim,
    )
}

fn permits_entity_placement(
    claims: &Claims,
    chunk: Chunk,
    team: Option<&str>,
    require_claim: bool,
) -> bool {
    claims.at(chunk).map_or(!require_claim, |claim| {
        claim.placement
            || team.is_some_and(|name| {
                claim
                    .team
                    .strip_prefix("faction:")
                    .or_else(|| claim.team.strip_prefix("team:"))
                    == Some(name)
            })
    })
}

fn explosion_blocks(ctx: &mut ExplosionBlocks<'_>) {
    let cfg = crate::config::claims();
    if !cfg.enabled
        || !cfg.protect_explosions
        || ctx.creative_operator
        || ctx.world.dimension_id() != Some("minecraft:overworld")
    {
        return;
    }
    let claims = claim_commands::load_claims(ctx.world);
    ctx.retain(|pos| {
        claims
            .as_ref()
            .is_some_and(|claims| claims.at(Chunk::from_block(pos.x, pos.z)).is_none())
    });
}

fn use_ray(ctx: &PreUseRay<'_>) -> bool {
    if !crate::config::claims().enabled || ctx.world.dimension_id() != Some("minecraft:overworld") {
        return false;
    }
    if MOBS.get().and_then(|mobs| mobs.game_mode(ctx.player)) == Some(1)
        && ctx
            .player
            .as_player()
            .and_then(|player| player.permission_level())
            .is_some_and(|level| level >= 2)
    {
        return false;
    }
    let hit = ctx.block.map(|(pos, _)| pos);
    if let Some(id) = crate::model::item_id(ctx.stack_nbt)
        && id.starts_with("minecraft:")
        && (id == "minecraft:bucket" || id.ends_with("_bucket"))
    {
        let pick = if id == "minecraft:bucket" {
            crate::units::pick_fluid_source(ctx.world, ctx.eye, ctx.end, hit)
        } else {
            hit
        };
        return pick.is_some_and(|pos| !permits(ctx.world, ctx.player, pos, Action::Bucket));
    }
    let Some(pos) = hit else {
        return false;
    };
    let (Some(content), Some(tags)) = (CONTENT.get(), TAGS.get()) else {
        return false;
    };
    let mut state = [0];
    if !ctx.world.read(&[pos], &mut state) {
        return false;
    }
    let Some(description) = content.describe_state(state[0]) else {
        return false;
    };
    let id = description.split('[').next().unwrap_or(&description);
    let protected = [
        "minecraft:buttons",
        "minecraft:doors",
        "minecraft:wooden_trapdoors",
        "minecraft:wooden_buttons",
        "minecraft:wooden_doors",
        "minecraft:shulker_boxes",
        "minecraft:fence_gates",
        "minecraft:anvil",
    ]
    .iter()
    .any(|tag| tags.contains("block", tag, id))
        || protected_block(id)
        || CONTAINERS
            .get()
            .is_some_and(|containers| containers.at(ctx.world, pos, NO_FACE).is_some());
    protected && !permits(ctx.world, ctx.player, pos, Action::Interact)
}

fn protected_block(id: &str) -> bool {
    matches!(
        id,
        "minecraft:lever"
            | "minecraft:repeater"
            | "minecraft:comparator"
            | "minecraft:daylight_detector"
            | "minecraft:chest"
            | "minecraft:trapped_chest"
            | "minecraft:barrel"
            | "minecraft:hopper"
            | "minecraft:dispenser"
            | "minecraft:dropper"
            | "minecraft:furnace"
            | "minecraft:smoker"
            | "minecraft:blast_furnace"
            | "minecraft:brewing_stand"
            | "minecraft:crafter"
            | "minecraft:chiseled_bookshelf"
            | "minecraft:decorated_pot"
    )
}

#[cfg(test)]
mod start_tests {
    use super::{Chunk, admit_center};

    #[test]
    fn territory_uses_precise_center_and_refuses_unreadable_claims() {
        let overworld = Some("minecraft:overworld");
        let center = [-16.9, 65.0, 31.99];
        for (state, admitted) in [(Some(true), false), (Some(false), true), (None, false)] {
            assert_eq!(
                admit_center(overworld, center, |chunk| {
                    assert_eq!(chunk, Chunk(-1, 1));
                    state
                }),
                admitted
            );
        }
        assert!(admit_center(
            Some("minecraft:the_nether"),
            center,
            |_| unreachable!()
        ));
        assert!(!admit_center(None, center, |_| unreachable!()));
        assert!(!admit_center(
            overworld,
            [0.0, f64::NAN, 0.0],
            |_| unreachable!()
        ));
    }
}
