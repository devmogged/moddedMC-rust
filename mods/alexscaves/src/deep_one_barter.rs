//! Close-range Deep One claim and controlled altar settlement from the 2.0.2 release.
//! Loaded altar navigation is native; donor reputation and animations remain separate.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, block_output, block_ticks,
    container_loot,
    content::{Content, EntitySnapshot, World, WorldExtension},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAiExtension, StatefulGoal, goal_control},
    mobs, multi_entity_cas,
    player_transactions::BlockEntityEdit,
    stacks,
};

use crate::{
    abyssal_altar::{self, Nbt},
    deep_one_reputation::{self, DonorCredit},
};

pub(crate) const TAG: &str = "alexscaves:deep_one_barters";
pub(crate) const CLAIM: &str = "AbyssalTradeClaim";
pub(crate) const REWARD: &str = "AbyssalBarterOutput";
const COOLDOWN: &str = "AbyssalLastDeepOneTrade";
const COMBAT_LOCK: &str = "alexscaves:deep_one_barter_until";
const LAST_ALTAR: &str = "alexscaves:deep_one_last_altar";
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

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::Data)?;
    mob_ai::require()?.require_extension(MobAiExtension::Combat)?;
    content.require_extension(WorldExtension::Dimension)?;
    content.require_extension(WorldExtension::Random)?;
    mob_ai::require_stateful_goals()?;
    deep_one_reputation::require()?;
    container_loot::require_entity_loot()?;
    stacks::require()?;
    Ok(())
}

// No generic custom-POI query exists in this SDK. This index is only a
// discovery hint from loaded altar ticks, never an authority over item custody.
const MAX_AGE: i64 = 40;
type OfferIndex = HashMap<(&'static str, Pos), i64>;
#[derive(Default)]
struct LoadedOffers {
    entries: OfferIndex,
    last_prune: i64,
}
static LOADED_OFFERS: LazyLock<Mutex<LoadedOffers>> = LazyLock::new(Mutex::default);

fn distance_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

fn altar_feet(pos: Pos) -> [f64; 3] {
    let [x, _, z] = pos.center();
    [x, f64::from(pos.y), z]
}

fn recent(now: i64, last: i64) -> bool {
    now >= last && now.saturating_sub(last) <= MAX_AGE
}

fn candidates(index: &OfferIndex, dimension: &str, start: Pos, now: i64) -> Vec<Pos> {
    let mut found = index
        .iter()
        .filter_map(|(&(world, pos), &last)| {
            let distance = distance_sq(start.center(), pos.center());
            (world == dimension && recent(now, last) && distance <= 4096.0)
                .then_some((distance, pos))
        })
        .collect::<Vec<_>>();
    found.sort_unstable_by(|(a, p), (b, q)| {
        a.total_cmp(b)
            .then_with(|| (p.x, p.y, p.z).cmp(&(q.x, q.y, q.z)))
    });
    found.into_iter().map(|(_, pos)| pos).collect()
}

fn tagged_payment(stack: &Nbt) -> bool {
    fastnbt::to_bytes(stack).ok().is_some_and(|raw| {
        stacks::require().ok().and_then(|api| api.in_tag(&raw, TAG)) == Some(true)
    })
}

fn ready(state: u32, nbt: &Nbt, now: i64) -> bool {
    let last = match nbt.get(COOLDOWN) {
        Some(Value::Long(last)) => *last,
        None => 0,
        _ => return false,
    };
    now.saturating_sub(last) >= 100
        && abyssal_altar::altar_states(state).is_some_and(|(active, _)| !active)
        && !nbt.contains_key(CLAIM)
        && !nbt.contains_key(REWARD)
        && !nbt.contains_key(abyssal_altar::PENDING)
        && matches!(nbt.get(OFFER), Some(Value::Compound(stack)) if tagged_payment(stack))
}

fn still_available(world: World<'_>, pos: Pos, now: i64) -> bool {
    world.entity_snapshot(pos).is_some_and(|snapshot| {
        fastnbt::from_bytes::<Nbt>(&snapshot.nbt).is_ok_and(|nbt| ready(snapshot.state, &nbt, now))
    })
}

/// The release saves AltarX/Y/Z on the living Deep One. Keep the native
/// selection hint on the actual actor, not the disposable selector entry.
/// The explicit dimension bounds our existing loaded-only lookup.
#[derive(Debug, Eq, PartialEq)]
struct RememberedAltar {
    dimension: String,
    position: Pos,
}

impl RememberedAltar {
    fn read(mob: Entity<'_>) -> Option<Self> {
        Self::decode(&mob.data(LAST_ALTAR)?)
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let nbt: Nbt = fastnbt::from_bytes(bytes).ok()?;
        let (
            Value::String(dimension),
            Value::Int(x),
            Value::Int(y),
            Value::Int(z),
        ) = (
            nbt.get("Dimension")?,
            nbt.get("AltarX")?,
            nbt.get("AltarY")?,
            nbt.get("AltarZ")?,
        ) else {
            return None;
        };
        Some(Self {
            dimension: dimension.clone(),
            position: Pos {
                x: *x,
                y: *y,
                z: *z,
            },
        })
    }

    fn encode(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(&fastnbt::nbt!({
            "Dimension": self.dimension.as_str(),
            "AltarX": self.position.x,
            "AltarY": self.position.y,
            "AltarZ": self.position.z,
        }))
        .ok()
    }

    fn save(world: World<'_>, mob: Entity<'_>, position: Pos) {
        let Some(dimension) = world.dimension_id() else {
            return;
        };
        let remembered = Self {
            dimension: dimension.to_owned(),
            position,
        };
        if Self::read(mob).as_ref() != Some(&remembered)
            && let Some(bytes) = remembered.encode()
        {
            mob.set_data(LAST_ALTAR, &bytes);
        }
    }
}

fn known_replaced(world: World<'_>, pos: Pos) -> bool {
    // Lost knowledge, a temporarily unloaded chunk, or an unavailable
    // block entity is not proof that a remembered altar was removed.
    world.block_state(pos).is_some_and(|state| {
        crate::CONTENT.get().is_some_and(|content| {
            content
                .describe_state(state)
                .is_some_and(|desc| desc.split('[').next() != Some(abyssal_altar::ID))
        })
    })
}

fn ordinary_memory(mob: Entity<'_>) -> bool {
    // The existing Knight and Mage selector behavior is not changed by this
    // ordinary paid/cold slice.
    mobs::require().is_ok_and(|api| api.kind(mob) == Some(Role::DeepOne.id()))
}

#[derive(Default)]
struct Approach {
    remembered: Option<Pos>,
    target: Option<Pos>,
    search_after: Option<i64>,
    route_after: i64,
}

impl StatefulGoal for Approach {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(now), Some(dimension), Some(view), Ok(ai)) = (
            world.game_time(),
            world.dimension_id(),
            mob.view(),
            mob_ai::require(),
        ) else {
            return false;
        };
        if mob.flags() & ENTITY_ALIVE == 0 || ai.target(mob).is_some() {
            return false;
        }
        let due = self.search_after.get_or_insert(now.saturating_add(10));
        if now < *due {
            return false;
        }
        *due = now.saturating_add(150 + i64::from(world.random_int(100).unwrap_or(0)));
        let origin = Pos::from_coords(view.position);
        let ordinary = ordinary_memory(mob);
        if ordinary {
            if let Some(remembered) = RememberedAltar::read(mob)
                && remembered.dimension == dimension
            {
                let pos = remembered.position;
                if known_replaced(world, pos) {
                    mob.set_data(LAST_ALTAR, &[]);
                } else if distance_sq(origin.center(), pos.center()) <= 4096.0
                    && still_available(world, pos, now)
                {
                    *due = now.saturating_add(10);
                    self.target = Some(pos);
                    return true;
                }
            }
        } else if let Some(pos) = self.remembered
            && distance_sq(origin.center(), pos.center()) <= 4096.0
            && still_available(world, pos, now)
        {
            *due = now.saturating_add(10);
            self.target = Some(pos);
            return true;
        }
        let nearby = candidates(
            &LOADED_OFFERS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entries,
            dimension,
            origin,
            now,
        );
        self.target = nearby
            .into_iter()
            .find(|&pos| still_available(world, pos, now));
        if !ordinary {
            self.remembered = self.target;
        }
        self.target.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(pos), Some(now), Ok(ai)) = (self.target, world.game_time(), mob_ai::require())
        else {
            return false;
        };
        mob.flags() & ENTITY_ALIVE != 0
            && ai.target(mob).is_none()
            && still_available(world, pos, now)
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.route_after = i64::MIN;
        // The current selector has admitted this actor's actual loaded
        // destination. This record grants no ownership of the offering;
        // the existing block escrow/claim path remains authoritative.
        if ordinary_memory(mob)
            && let (Some(pos), Some(now)) = (self.target, world.game_time())
            && still_available(world, pos, now)
        {
            RememberedAltar::save(world, mob, pos);
        }
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(pos), Some(now), Some(view), Ok(ai)) = (
            self.target,
            world.game_time(),
            mob.view(),
            mob_ai::require(),
        ) else {
            return;
        };
        let target = altar_feet(pos);
        let distance = distance_sq(view.position, target);
        if distance < 64.0 {
            ai.look_at(mob, pos.center());
        }
        if distance <= 9.0 {
            ai.stop(mob);
        } else if now >= self.route_after && !ai.navigating(mob) {
            self.route_after = now.saturating_add(10);
            ai.walk_to(mob, target, 1.0);
        }
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.target = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    deep_one_reputation::register(registry)?;
    let goals =
        mob_ai::require_stateful_goals().map_err(|_| RegistrationError::InvalidDefinition)?;
    for role in [Role::DeepOne, Role::Knight, Role::Mage] {
        goals.add::<Approach>(
            registry,
            &Goal {
                kind: role.id(),
                key: 0xf5ad_7e31_da62_0ac4,
                priority: 1,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )?;
    }
    Ok(())
}

fn near(pos: [f64; 3], altar: [f64; 3]) -> Option<f64> {
    let sq: f64 = pos
        .into_iter()
        .zip(altar)
        .map(|(a, b)| (a - b).powi(2))
        .sum();
    (sq <= 9.0).then_some(sq)
}

fn eligible(world: World<'_>, altar: Pos, actor: Entity<'_>) -> Option<(f64, Role)> {
    let api = mobs::require().ok()?;
    let role = Role::from_id(api.kind(actor)?)?;
    let ai = mob_ai::require().ok()?;
    if actor.flags() & ENTITY_ALIVE == 0 || ai.target(actor).is_some() {
        return None;
    }
    let d2 = near(actor.view()?.position, altar_feet(altar))?;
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

    if !tagged_payment(&payment) {
        return None;
    }
    let api = entities::require().ok()?;
    let center = altar_feet(pos);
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
    api.with_entity_uuid(world, claimant, |local, actor| {
        if local.dimension_id() == world.dimension_id()
            && crate::mob_catalog::logical_entity_id(actor) == role.id()
            && let Ok(bytes) = fastnbt::to_bytes(&fastnbt::nbt!({
                "Until": now.saturating_add(role.ready_after())
            }))
        {
            actor.set_data(COMBAT_LOCK, &bytes);
        }
    });
    if let Some(active) = abyssal_altar::activation(old.state, true) {
        world.compare_state(pos, old.state, active);
    }
    Some(role.ready_after() as u32)
}

pub(crate) fn combat_locked(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(now), Some(data)) = (world.game_time(), mob.data(COMBAT_LOCK)) else {
        return false;
    };
    let Ok(lock) = fastnbt::from_bytes::<Nbt>(&data) else {
        return false;
    };
    matches!(lock.get("Until"), Some(Value::Long(deadline)) if now < *deadline)
}

fn commit_reward(
    world: World<'_>,
    pos: Pos,
    old: &EntitySnapshot,
    claim: &Nbt,
    image: &[u8],
) -> bool {
    if !claim.contains_key("Donor") {
        return world.compare_entity(pos, old, image);
    }
    let Some(donor) = abyssal_altar::uuid(claim, "Donor") else {
        return false; // do not credit or consume a corrupt donor record
    };
    let (Some(credit), Ok(compare)) = (
        DonorCredit::prepare(world, donor),
        multi_entity_cas::require_archive(),
    ) else {
        return false;
    };
    let committed = compare.compare_archive(
        world,
        &[multi_entity_cas::Participant {
            position: pos,
            expected: old,
            replacement: image,
        }],
        credit.archive(),
    );
    if committed {
        credit.notify(world);
    }
    committed
}

fn drain_reward(world: World<'_>, pos: Pos, old: &EntitySnapshot, mut nbt: Nbt) -> Option<u32> {
    let Value::Compound(reward) = nbt.remove(REWARD)? else {
        return None;
    };
    let bytes = fastnbt::to_bytes(&reward).ok()?;
    let replacement = fastnbt::to_bytes(&nbt).ok()?;
    let out = block_output::require_positioned().ok()?;
    let [x, y, z] = pos.center();
    // The archive has already been settled. This transfer consumes only the
    // stored stack, through the existing durable positioned item output.
    let edit = BlockEntityEdit {
        position: pos,
        expected: old,
        replacement: &replacement,
    };
    if out.item(world, edit, &bytes, [x, y + 0.5, z], [0.0; 3]) {
        Some(RETRY)
    } else {
        Some(1)
    }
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
    let reward: Nbt = fastnbt::from_bytes(&rewards.pop()?).ok()?;
    nbt.insert(COOLDOWN.into(), Value::Long(now));
    // An occupied shelf cannot displace the later item. The reward stays
    // inside the journaled altar postimage until the positioned output drains.
    let reward_slot = if nbt.contains_key(OFFER) {
        REWARD
    } else {
        OFFER
    };
    nbt.insert(reward_slot.into(), Value::Compound(reward));
    let updated = fastnbt::to_bytes(&nbt).ok()?;
    if commit_reward(world, pos, old, &claim, &updated) {
        api.with_entity_uuid(world, actor_uuid, |_, actor| {
            crate::deep_one_reputation::reward_witnesses(world, actor);
        });
        if let Some(active) = abyssal_altar::activation(old.state, true) {
            world.compare_state(pos, old.state, active);
        }
        if reward_slot == REWARD {
            return Some(1);
        }
    }
    Some(RETRY)
}

pub(crate) fn call(world: World<'_>, pos: Pos, old: &EntitySnapshot, nbt: Nbt, now: i64) {
    if let Some(dimension) = world.dimension_id() {
        let eligible = ready(old.state, &nbt, now);
        let mut index = LOADED_OFFERS.lock().unwrap_or_else(PoisonError::into_inner);
        if !recent(now, index.last_prune) {
            index.entries.retain(|_, last| recent(now, *last));
            index.last_prune = now;
        }
        if eligible {
            index.entries.insert((dimension, pos), now);
        } else {
            index.entries.remove(&(dimension, pos));
        }
    }
    let (is_claim, has_offer) = (nbt.contains_key(CLAIM), nbt.contains_key(OFFER));
    let next = if nbt.contains_key(REWARD) {
        drain_reward(world, pos, old, nbt)
    } else if is_claim {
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
    fn remembered_altar_keeps_exact_dimension_and_signed_coordinates() -> Result<(), &'static str> {
        let remembered = RememberedAltar {
            dimension: "minecraft:overworld".into(),
            position: Pos {
                x: -17,
                y: 205,
                z: 1056,
            },
        };
        let bytes = remembered.encode().ok_or("remembered altar encoding")?;
        let tag: Nbt = fastnbt::from_bytes(&bytes).map_err(|_| "remembered altar compound")?;
        assert_eq!(tag.get("AltarX"), Some(&Value::Int(-17)));
        assert_eq!(tag.get("AltarY"), Some(&Value::Int(205)));
        assert_eq!(tag.get("AltarZ"), Some(&Value::Int(1056)));
        assert_eq!(
            tag.get("Dimension"),
            Some(&Value::String("minecraft:overworld".into()))
        );
        assert_eq!(RememberedAltar::decode(&bytes), Some(remembered));
        let invalid = fastnbt::to_bytes(&fastnbt::nbt!({
            "Dimension": "minecraft:overworld",
            "AltarX": -17_i32,
            "AltarY": 205_i32,
        }))
        .map_err(|_| "invalid fixture compound encoding")?;
        assert!(RememberedAltar::decode(&invalid).is_none());
        Ok(())
    }

    #[test]
    fn loaded_altars_are_nearest_first_and_never_cross_dimension_or_range() {
        let pos = |x| Pos { x, y: 0, z: 0 };
        let origin = pos(0);
        let entries = OfferIndex::from([
            (("minecraft:overworld", pos(64)), 90),
            (("minecraft:overworld", pos(65)), 100),
            (("minecraft:overworld", pos(11)), 59),
            (("minecraft:overworld", pos(20)), 101),
            (("minecraft:overworld", pos(-12)), 60),
            (("minecraft:overworld", pos(12)), 98),
            (("minecraft:the_nether", pos(2)), 99),
        ]);
        assert_eq!(
            candidates(&entries, "minecraft:overworld", origin, 100),
            vec![pos(-12), pos(12), pos(64)]
        );
        assert_eq!(altar_feet(Pos { x: -1, y: 5, z: 2 }), [-0.5, 5.0, 2.5]);
    }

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
        assert_eq!(near([3.0, 0.0, 0.0], [0.0; 3]), Some(9.0));
        assert_eq!(near([2.5, 0.0, 0.0], [0.0; 3]), Some(6.25));
    }
}
