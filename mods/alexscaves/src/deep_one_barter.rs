//! Close-range Deep One claim and controlled altar settlement from the 2.0.2 release.
//! Long-range POI navigation, donor reputation, and animations are separate.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, block_output, block_ticks, container_loot,
    content::{Content, EntitySnapshot, World},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    mob_ai::{self, MobAiExtension},
    mobs,
    player_transactions::BlockEntityEdit,
    stacks,
};

use crate::abyssal_altar::{self, Nbt};

pub(crate) const TAG: &str = "alexscaves:deep_one_barters";
pub(crate) const CLAIM: &str = "AbyssalTradeClaim";
const COOLDOWN: &str = "AbyssalLastDeepOneTrade";
const OFFER: &str = abyssal_altar::OFFER;
const DONOR: &str = abyssal_altar::POSSESSION;
const RETRY: u32 = 10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Role {
    DeepOne,
    Knight,
    Mage,
}

impl Role {
    fn from_id(id: &str) -> Option<Self> {
        match id {
            "alexscaves:deep_one" => Some(Self::DeepOne),
            "alexscaves:deep_one_knight" => Some(Self::Knight),
            "alexscaves:deep_one_mage" => Some(Self::Mage),
            _ => None,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::DeepOne => "alexscaves:deep_one",
            Self::Knight => "alexscaves:deep_one_knight",
            Self::Mage => "alexscaves:deep_one_mage",
        }
    }

    fn table(self) -> &'static str {
        match self {
            Self::DeepOne => "alexscaves:gameplay/deep_one_barter",
            Self::Knight => "alexscaves:gameplay/deep_one_knight_barter",
            Self::Mage => "alexscaves:gameplay/deep_one_mage_barter",
        }
    }

    fn ready_after(self) -> i64 {
        let animation_duration = match self {
            Self::DeepOne | Self::Knight => 55,
            Self::Mage => 75,
        };
        6 + (animation_duration - 10) + 1
    }
}

pub(crate) fn require(_content: Content) -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::Movement)?;
    mob_ai::require()?.require_extension(MobAiExtension::Combat)?;
    container_loot::require_entity_loot()?;
    stacks::require()?;
    Ok(())
}

fn near(pos: [f64; 3], altar: [f64; 3]) -> Option<f64> {
    let sq: f64 = pos
        .into_iter()
        .zip(altar)
        .map(|(a, b)| (a - b).powi(2))
        .sum();
    (sq < 9.0).then_some(sq)
}

fn eligible(world: World<'_>, altar: Pos, actor: Entity<'_>) -> Option<(f64, Role)> {
    let api = mobs::require().ok()?;
    let role = Role::from_id(api.kind(actor)?)?;
    let ai = mob_ai::require().ok()?;
    if actor.flags() & ENTITY_ALIVE == 0 || ai.target(actor).is_some() {
        return None;
    }
    let d2 = near(actor.view()?.position, altar.center())?;
    (world.game_time().is_some()).then_some((d2, role))
}

fn start(world: World<'_>, pos: Pos, old: &EntitySnapshot, mut nbt: Nbt, now: i64) -> Option<u32> {
    let active = abyssal_altar::altar_states(old.state)?.0;
    let inactive_long_enough = match nbt.get(COOLDOWN) {
        Some(Value::Long(time)) => now.saturating_sub(*time) >= 100,
        None => now >= 100,
        _ => false,
    };
    if active || !inactive_long_enough {
        return Some(RETRY);
    }
    let Value::Compound(payment) = nbt.get(OFFER)?.clone() else {
        return None;
    };
    let payment_bytes = fastnbt::to_bytes(&payment).ok()?;
    if stacks::require().ok()?.in_tag(&payment_bytes, TAG) != Some(true) {
        return None;
    }
    let api = entities::require().ok()?;
    let center = pos.center();
    let candidate = api
        .entities_in(world, center.map(|x| x - 3.0), center.map(|x| x + 3.0), -1)
        .into_iter()
        .filter_map(|id| {
            api.with_entity(world, id, |actor| {
                let (distance, role) = eligible(world, pos, actor)?;
                Some((distance, role, mobs::require().ok()?.uuid(actor)?))
            })
            .flatten()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    let Some((_, role, claimant)) = candidate else {
        return Some(RETRY);
    };
    let donor = nbt.remove(DONOR);
    nbt.remove(OFFER);
    let mut claim = Nbt::from([
        ("Mob".into(), abyssal_altar::uuid_tag(claimant)),
        ("Kind".into(), Value::String(role.id().into())),
        ("Offer".into(), Value::Compound(payment)),
        (
            "Ready".into(),
            Value::Long(now.saturating_add(role.ready_after())),
        ),
    ]);
    if let Some(donor) = donor {
        claim.insert("Donor".into(), donor);
    }
    nbt.insert(CLAIM.into(), Value::Compound(claim));
    nbt.insert(COOLDOWN.into(), Value::Long(now));
    let image = fastnbt::to_bytes(&nbt).ok()?;
    if !world.compare_entity(pos, old, &image) {
        return Some(RETRY);
    }
    if let Some(active) = abyssal_altar::activation(old.state, true) {
        world.compare_state(pos, old.state, active);
    }
    Some(role.ready_after() as u32)
}

fn settle(world: World<'_>, pos: Pos, old: &EntitySnapshot, mut nbt: Nbt, now: i64) -> Option<u32> {
    let Value::Compound(claim) = nbt.remove(CLAIM)? else {
        return None;
    };
    let Value::Long(due) = claim.get("Ready")? else {
        return None;
    };
    if now < *due {
        return Some(due.saturating_sub(now).clamp(1, 100) as u32);
    }
    let Value::String(kind) = claim.get("Kind")? else {
        return None;
    };
    let role = Role::from_id(kind)?;
    let actor_uuid = abyssal_altar::uuid(&claim, "Mob")?;
    let api = entities::require().ok()?;
    let loot = api
        .with_entity_uuid(world, actor_uuid, |_, actor| {
            let (_, still_role) = eligible(world, pos, actor)?;
            if still_role != role {
                return None;
            }
            container_loot::require_entity_loot()
                .ok()?
                .roll_at(actor, role.table())
        })
        .flatten();
    let Some(mut rewards) = loot.filter(|loot| loot.len() == 1) else {
        // No valid claimant or table result: do not spend the original offering.
        let offer = claim.get("Offer")?.clone();
        if nbt.contains_key(OFFER) {
            return Some(RETRY); // avoid replacing a second player's unrelated offering
        }
        nbt.insert(OFFER.into(), offer);
        if let Some(donor) = claim.get("Donor") {
            nbt.insert(DONOR.into(), donor.clone());
        }
        let restored = fastnbt::to_bytes(&nbt).ok()?;
        if world.compare_entity(pos, old, &restored)
            && let Some(inactive) = abyssal_altar::activation(old.state, false)
        {
            world.compare_state(pos, old.state, inactive);
        }
        return Some(RETRY);
    };
    let reward = rewards.pop()?;
    nbt.insert(COOLDOWN.into(), Value::Long(now));
    if nbt.contains_key(OFFER) {
        // The release drops beside the altar when a second offering occupies the slot.
        let out = block_output::require_positioned().ok()?;
        let updated = fastnbt::to_bytes(&nbt).ok()?;
        let [x, y, z] = pos.center();
        let edit = BlockEntityEdit {
            position: pos,
            expected: old,
            replacement: &updated,
        };
        out.item(world, edit, &reward, [x, y + 0.5, z], [0.0, 0.0, 0.0]);
        return Some(RETRY);
    }
    let reward: Nbt = fastnbt::from_bytes(&reward).ok()?;
    nbt.insert(OFFER.into(), Value::Compound(reward));
    let updated = fastnbt::to_bytes(&nbt).ok()?;
    if world.compare_entity(pos, old, &updated)
        && let Some(active) = abyssal_altar::activation(old.state, true)
    {
        world.compare_state(pos, old.state, active);
    }
    Some(RETRY)
}

pub(crate) fn call(world: World<'_>, pos: Pos, old: &EntitySnapshot, nbt: Nbt, now: i64) {
    let (is_claim, has_offer) = (nbt.contains_key(CLAIM), nbt.contains_key(OFFER));
    let next = if is_claim {
        settle(world, pos, old, nbt, now)
    } else if has_offer {
        start(world, pos, old, nbt, now)
    } else {
        None
    };
    if let (Ok(ticks), Some(delay)) = (block_ticks::require(), next) {
        ticks.schedule(world, pos, delay);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_roles_select_different_native_pools_and_strict_late_animation_tick() {
        let ids = [
            "alexscaves:deep_one",
            "alexscaves:deep_one_knight",
            "alexscaves:deep_one_mage",
        ];
        let roles = ids.map(|id| Role::from_id(id).unwrap());
        assert_eq!(roles.map(Role::ready_after), [52, 52, 72]);
        assert_eq!(
            roles.map(Role::table),
            [
                "alexscaves:gameplay/deep_one_barter",
                "alexscaves:gameplay/deep_one_knight_barter",
                "alexscaves:gameplay/deep_one_mage_barter",
            ]
        );
        assert_eq!(Role::from_id("minecraft:drowned"), None);
        assert_eq!(near([3.0, 0.0, 0.0], [0.0; 3]), None);
        assert_eq!(near([2.5, 0.0, 0.0], [0.0; 3]), Some(6.25));
    }
}
