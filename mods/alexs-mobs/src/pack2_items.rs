//! Persistent held-item and ownership state for the pack 2 food goals.
use super::MobNbt;
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    Pos,
    content::World,
    entities::{self, Entity},
    equipment::{self, Slot},
    mob_ai, mobs, stacks, tags,
};

pub fn sync_hand(mob: Entity<'_>, stack: &[u8]) {
    if let Ok(equipment) = equipment::require() {
        equipment.set_living_equipment(
            mob,
            Slot::MainHand,
            (!stack.is_empty()).then_some(stack),
            true,
        );
    }
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct Held {
    pub stack: Vec<u8>,
    pub thrower: Option<[u8; 16]>,
    pub owner: Option<[u8; 16]>,
    pub ticks: i32,
    pub timer: i32,
    pub rest: i32,
    pub animation: i32,
    pub anim_tick: i32,
    pub perch: Option<Pos>,
}
fn bytes(b: &[u8]) -> Value {
    Value::ByteArray(ByteArray::new(b.iter().map(|&x| x as i8).collect()))
}
fn get_bytes(nbt: &MobNbt, key: &str) -> Vec<u8> {
    match nbt.get(key) {
        Some(Value::ByteArray(b)) => b.iter().map(|&x| x as u8).collect(),
        _ => Vec::new(),
    }
}
fn int(nbt: &MobNbt, key: &str) -> i32 {
    match nbt.get(key) {
        Some(Value::Int(v)) => *v,
        _ => 0,
    }
}
impl Held {
    pub fn load_uncached(mob: Entity<'_>) -> Self {
        if let Ok(mobs) = mobs::require()
            && matches!(
                mobs.kind(mob),
                Some(super::pack2::CROW | super::pack2::RACCOON)
            )
            && let Some(saved) = mobs.state(mob).filter(|saved| !saved.is_empty())
        {
            return Self::decode(&saved);
        }
        mob.data("alexsmobs:pack2_held")
            .as_deref()
            .map_or_else(Self::default, Self::decode)
    }
    pub fn load(mob: Entity<'_>) -> Self {
        crate::load_mob_state_cached_custom(mob, Self::load_uncached)
    }
    pub fn decode(bytes: &[u8]) -> Self {
        let nbt = fastnbt::from_bytes::<MobNbt>(bytes).unwrap_or_default();
        Self {
            stack: get_bytes(&nbt, "held"),
            thrower: get_bytes(&nbt, "thrower").try_into().ok(),
            owner: get_bytes(&nbt, "owner").try_into().ok(),
            ticks: int(&nbt, "ticks"),
            timer: int(&nbt, "timer"),
            rest: int(&nbt, "rest"),
            animation: int(&nbt, "animation"),
            anim_tick: int(&nbt, "anim_tick"),
            perch: match nbt.get("perch") {
                Some(Value::IntArray(v)) if v.len() == 3 => Some(Pos {
                    x: v[0],
                    y: v[1],
                    z: v[2],
                }),
                _ => None,
            },
        }
    }
    pub fn save(&self, mob: Entity<'_>) -> bool {
        crate::save_mob_state_cached_custom(mob, self, |mob, state| {
            state.encode().is_some_and(|bytes| {
                if let Ok(mobs) = mobs::require()
                    && matches!(
                        mobs.kind(mob),
                        Some(super::pack2::CROW | super::pack2::RACCOON)
                    )
                {
                    mobs.set_state(mob, &bytes)
                } else {
                    mob.set_data("alexsmobs:pack2_held", &bytes)
                }
            })
        })
    }
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut nbt = MobNbt::from([
            ("held".into(), bytes(&self.stack)),
            ("ticks".into(), Value::Int(self.ticks)),
            ("timer".into(), Value::Int(self.timer)),
            ("rest".into(), Value::Int(self.rest)),
            ("animation".into(), Value::Int(self.animation)),
            ("anim_tick".into(), Value::Int(self.anim_tick)),
        ]);
        if let Some(u) = self.owner {
            nbt.insert("owner".into(), bytes(&u));
        }
        if let Some(u) = self.thrower {
            nbt.insert("thrower".into(), bytes(&u));
        }
        if let Some(p) = self.perch {
            nbt.insert(
                "perch".into(),
                Value::IntArray(fastnbt::IntArray::new(vec![p.x, p.y, p.z])),
            );
        }
        fastnbt::to_bytes(&nbt).ok()
    }
    pub fn clear(&mut self) {
        self.stack.clear();
        self.thrower = None;
        self.ticks = 0;
    }
    pub fn item(&self) -> Option<String> {
        item(&self.stack)
    }
}
pub fn item(b: &[u8]) -> Option<String> {
    match fastnbt::from_bytes::<MobNbt>(b).ok()?.remove("id")? {
        Value::String(id) => Some(id),
        _ => None,
    }
}

/// Preserve the complete stack, including custom components, when spending one.
/// Empty bytes mean an exhausted slot; None means the image was invalid.
pub(super) fn debit_one(mut stack: MobNbt) -> Option<Vec<u8>> {
    let Value::Int(count) = stack.get_mut("count")? else {
        return None;
    };
    match *count {
        1 => Some(Vec::new()),
        2.. => {
            *count -= 1;
            fastnbt::to_bytes(&stack).ok()
        }
        _ => None,
    }
}

pub fn tagged(tag: &str, item: &str) -> bool {
    tags::require().is_ok_and(|tags| tags.contains("item", tag, item))
}

/// FoodProperties.isMeat moved to a tag. A tag alone cannot make a stack edible.
pub fn meat_tag(id: &str) -> bool {
    tagged("minecraft:meat", id) || tagged("c:foods/meat", id)
}

pub fn edible_meat(id: &str, stack: &[u8]) -> bool {
    meat_tag(id) && stacks::require_inspection().is_ok_and(|s| s.food(stack).is_some())
}

pub fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

pub fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    distance_squared(a, b).sqrt()
}
pub fn nearest(
    world: World<'_>,
    mob: Entity<'_>,
    range: f64,
    accept: impl Fn(Entity<'_>) -> bool,
) -> Option<(i32, [f64; 3])> {
    let api = entities::require().ok()?;
    let at = mob.view()?.position;
    let max_d2 = range * range;
    api.entities_in(
        world,
        at.map(|v| v - range),
        at.map(|v| v + range),
        mob.id(),
    )
    .into_iter()
    .filter_map(|id| {
        api.with_entity(world, id, |e| {
            let p = e.view()?.position;
            let d2 = distance_squared(at, p);
            (d2 <= max_d2 && accept(e)).then_some((id, p, d2))
        })
        .flatten()
    })
    .min_by(|a, b| a.2.total_cmp(&b.2))
    .map(|(id, p, _)| (id, p))
}
pub fn nearest_mob(
    world: World<'_>,
    mob: Entity<'_>,
    range: f64,
    accept: impl Fn(Entity<'_>) -> bool,
) -> Option<(i32, [f64; 3])> {
    let api = entities::require().ok()?;
    let at = mob.view()?.position;
    let max_d2 = range * range;
    api.entities_matching(
        world,
        at.map(|v| v - range),
        at.map(|v| v + range),
        mob.id(),
        entities::ENTITY_HANGING
            | entities::ENTITY_PUSH_IGNORED
            | entities::ENTITY_NON_LIVING
            | entities::ENTITY_IS_PLAYER,
    )
    .into_iter()
    .filter_map(|id| {
        api.with_entity(world, id, |e| {
            let p = e.view()?.position;
            let d2 = distance_squared(at, p);
            (d2 <= max_d2 && accept(e)).then_some((id, p, d2))
        })
        .flatten()
    })
    .min_by(|a, b| a.2.total_cmp(&b.2))
    .map(|(id, p, _)| (id, p))
}
pub fn nearest_player(
    world: World<'_>,
    mob: Entity<'_>,
    range: f64,
    accept: impl Fn(Entity<'_>) -> bool,
) -> Option<(i32, [f64; 3])> {
    let api = entities::require().ok()?;
    let at = mob.view()?.position;
    let max_d2 = range * range;
    let self_id = mob.id();
    api.players(world)
        .into_iter()
        .filter(|&id| id != self_id)
        .filter_map(|id| {
            api.with_entity(world, id, |e| {
                let p = e.view()?.position;
                let d2 = distance_squared(at, p);
                (d2 <= max_d2 && accept(e)).then_some((id, p, d2))
            })
            .flatten()
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(id, p, _)| (id, p))
}
pub fn pickup(
    world: World<'_>,
    mob: Entity<'_>,
    state: &mut Held,
    range: f64,
    reach: f64,
    accept: impl Fn(&str) -> bool,
) -> bool {
    pickup_stack(world, mob, state, range, reach, |b| {
        item(b).is_some_and(|id| accept(&id))
    })
}
pub fn pickup_stack(
    world: World<'_>,
    mob: Entity<'_>,
    state: &mut Held,
    range: f64,
    reach: f64,
    accept: impl Fn(&[u8]) -> bool,
) -> bool {
    if !state.stack.is_empty() {
        return false;
    }
    let (Ok(stacks), Ok(api), Ok(ai), Some(view)) = (
        stacks::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return false;
    };
    let at = view.position;
    let max_d2 = range * range;
    let Some((id, p)) = api
        .entities_matching(
            world,
            at.map(|v| v - range),
            at.map(|v| v + range),
            mob.id(),
            entities::ENTITY_HANGING | entities::ENTITY_PUSH_IGNORED | entities::ENTITY_IS_PLAYER,
        )
        .into_iter()
        .filter_map(|id| {
            api.with_entity(world, id, |e| {
                let v = e.view()?;
                if v.kind & entities::ENTITY_ITEM == 0 {
                    return None;
                }
                let d2 = distance_squared(at, v.position);
                (d2 <= max_d2 && stacks.entity_stack(e).is_some_and(|b| accept(&b)))
                    .then_some((id, v.position, d2))
            })
            .flatten()
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(id, p, _)| (id, p))
    else {
        return false;
    };
    if distance(view.position, p) > reach {
        ai.walk_to(mob, p, 1.);
        return true;
    }
    api.with_entity(world, id, |e| {
        let Some(b) = stacks.entity_stack(e) else {
            return false;
        };
        if !accept(&b) {
            return false;
        }
        let thrower = stacks.thrower(e);
        let Some(single) = stacks.take_one(e, &b) else {
            return false;
        };
        state.stack = single;
        state.thrower = thrower;
        state.ticks = 0;
        if !state.save(mob) {
            stacks.spawn(world, p, [0.; 3], &state.stack);
            state.clear();
            return false;
        }
        ai.stop(mob);
        true
    })
    .unwrap_or(false)
}
pub fn tame(world: World<'_>, mob: Entity<'_>, state: &mut Held, success: bool) {
    if state.owner.is_none()
        && state.thrower.is_some()
        && let Ok(mobs) = mobs::require()
    {
        if success {
            state.owner = state.thrower;
            mobs.make_persistent(mob);
        }
        mobs.tame_effect(world, mob, success);
    }
}
pub fn finish_food(world: World<'_>, mob: Entity<'_>, state: &mut Held) {
    if let Some(id) = state.item() {
        let remainder = match id.as_str() {
            "minecraft:honey_bottle" | "minecraft:potion" => Some("minecraft:glass_bottle"),
            "minecraft:milk_bucket" => Some("minecraft:bucket"),
            "minecraft:mushroom_stew"
            | "minecraft:rabbit_stew"
            | "minecraft:beetroot_soup"
            | "minecraft:suspicious_stew" => Some("minecraft:bowl"),
            _ => None,
        };
        if let (Some(id), Some(v), Ok(stacks)) = (remainder, mob.view(), stacks::require()) {
            let nbt = MobNbt::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(1)),
            ]);
            if let Ok(b) = fastnbt::to_bytes(&nbt) {
                stacks.spawn(world, v.position, [0.; 3], &b);
            }
        }
    }
    state.clear();
}
pub fn follow(world: World<'_>, mob: Entity<'_>, owner: Option<[u8; 16]>, start: f64) -> bool {
    let (Some(owner), Ok(mobs), Ok(api), Ok(ai), Some(view)) = (
        owner,
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return false;
    };
    let Some(id) = mobs.by_uuid(world, &owner) else {
        return false;
    };
    api.with_entity(world, id, |e| {
        let Some(p) = e.view().map(|v| v.position) else {
            return false;
        };
        if distance(view.position, p) > start {
            ai.walk_to(mob, p, 1.2);
            true
        } else {
            false
        }
    })
    .unwrap_or(false)
}
pub fn register_lifecycle(
    reg: &mut moddedmc_api::Registry<'_>,
    kind: &str,
) -> Result<(), moddedmc_api::RegistrationError> {
    let missing = |_| moddedmc_api::RegistrationError::InvalidDefinition;
    mob_ai::require()
        .map_err(missing)?
        .replace_goals(reg, kind)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        kind,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )
}

// Vanilla edible items; released extension tags add non-food eggs, sugar and seeds.
