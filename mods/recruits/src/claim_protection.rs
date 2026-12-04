//! Territory checks at the host's available player action boundaries.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{Content, World, WorldExtension},
    entities::Entity,
    interaction::{
        BlockAttackStart, Interaction, InteractionExtension, PlayerBlockAction,
        PlayerBlockPermission, PreUseRay,
    },
    tags::{self, Tags},
};

use crate::{
    CONTENT, MOBS, claim_commands,
    claims::{Chunk, Claims},
};

static TAGS: OnceLock<Tags> = OnceLock::new();

pub(crate) fn initialize(
    interaction: Interaction,
    content: Content,
) -> Result<(), InterfaceUnavailable> {
    interaction.require_extension(InteractionExtension::BlockAttackStart)?;
    interaction.require_extension(InteractionExtension::PreUseRay)?;
    interaction.require_extension(InteractionExtension::PlayerBlockPermission)?;
    content.require_extension(WorldExtension::DescribeState)?;
    let _ = TAGS.set(tags::require()?);
    Ok(())
}

pub(crate) fn register(
    interaction: Interaction,
    reg: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    interaction.on_block_attack_start(reg, attack)?;
    interaction.on_pre_use_ray(reg, use_ray)?;
    interaction.on_player_block_permission(reg, native_permission)
}

#[derive(Clone, Copy)]
enum Action {
    Break,
    Place,
    Interact,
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
        return matches!(action, Action::Interact) || !require_claim;
    };
    owner == claim.owner
        || team == claim.team
        || match action {
            Action::Break => claim.breaking,
            Action::Place => claim.placement,
            Action::Interact => claim.interaction,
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
    let team = claim_commands::team_key(mobs.team(entity).as_deref(), owner);
    allowed(
        &claims,
        Chunk::from_block(pos.x, pos.z),
        owner,
        &team,
        action,
        cfg.require_claim,
    )
}

fn attack(ctx: &BlockAttackStart<'_>) -> bool {
    !permits(ctx.world, ctx.player, ctx.position, Action::Break)
}

fn native_permission(ctx: &PlayerBlockPermission<'_>) -> bool {
    permits(
        ctx.world,
        ctx.player,
        ctx.position,
        match ctx.action {
            PlayerBlockAction::Place => Action::Place,
            PlayerBlockAction::Destroy => Action::Break,
        },
    )
}

fn use_ray(ctx: &PreUseRay<'_>) -> bool {
    if !crate::config::claims().enabled || ctx.world.dimension_id() != Some("minecraft:overworld") {
        return false;
    }
    let Some((pos, _)) = ctx.block else {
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
        || protected_block(id);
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
mod tests {
    use super::*;

    #[test]
    fn claim_action_permissions_distinguish_owner_team_flags_and_wilderness() {
        let mut claims = Claims::default();
        let pos = Chunk(0, 0);
        claims
            .create(Default::default(), [1; 16], "team:a", "Home", pos)
            .unwrap();
        assert!(allowed(
            &claims,
            pos,
            [1; 16],
            "other",
            Action::Break,
            false
        ));
        assert!(allowed(
            &claims,
            pos,
            [2; 16],
            "team:a",
            Action::Place,
            false
        ));
        assert!(!allowed(
            &claims,
            pos,
            [2; 16],
            "other",
            Action::Interact,
            false
        ));
        claims.territories[0].interaction = true;
        assert!(allowed(
            &claims,
            pos,
            [2; 16],
            "other",
            Action::Interact,
            false
        ));
        assert!(!allowed(
            &claims,
            pos,
            [2; 16],
            "other",
            Action::Break,
            false
        ));
        assert!(!allowed(
            &claims,
            Chunk(9, 9),
            [2; 16],
            "other",
            Action::Place,
            true
        ));
        assert!(allowed(
            &claims,
            Chunk(9, 9),
            [2; 16],
            "other",
            Action::Interact,
            true
        ));
        assert!(protected_block("minecraft:chest"));
        assert!(!protected_block("minecraft:stone"));
    }
}
