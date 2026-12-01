//! Timed Ivy boxing choreography, based on 0.9.88 IvyCombatBrain.
use crate::{ENTITIES, MOB_AI, MOB_HEALTH, MOBS, STACKS, ai::random, ivy_inventory, taming};
use moddedmc_api::{
    content::World,
    entities::{
        ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityBody, EntityChange, SET_MOTION,
    },
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    Entering,
    Closing,
    Keeping,
    CircleLeft,
    CircleRight,
    Attacking,
    Dodging,
    Exiting,
    Retreating,
    Recovering,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Recovery {
    Milk,
    Food,
}
const RECOVERY_DURATION: u64 = 47;
const RECOVERY_CONSUME: u64 = 42;
const RECOVERY_COOLDOWN: u64 = 120;
fn recovery_space(distance_sq: f64, retreat_ticks: u64, waiting: bool) -> bool {
    waiting || distance_sq >= 5.25 * 5.25 || retreat_ticks >= 28 && distance_sq >= 16.
}
fn needs_food(tamed: bool, health: f32, max: f32) -> bool {
    health > 0.
        && if tamed {
            health < 12.
        } else {
            health <= max * 0.45
        }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Attack {
    Jab,
    Hook,
    Cross,
    Triple,
    Uppercut,
    Dash,
    SlashStab,
    CounterLeft,
    CounterRight,
    ThrowProjectiles,
}
#[derive(Clone, Copy, Debug)]
struct Hit {
    tick: u64,
    damage: f32,
    range: f64,
    knock: f64,
    lift: f64,
    reset: bool,
    nudge: f64,
    sword: bool,
}
const fn hit(
    tick: u64,
    damage: f32,
    range: f64,
    knock: f64,
    lift: f64,
    reset: bool,
    nudge: f64,
    sword: bool,
) -> Hit {
    Hit {
        tick,
        damage,
        range,
        knock,
        lift,
        reset,
        nudge,
        sword,
    }
}
#[derive(Clone, Copy)]
struct Move {
    duration: u64,
    hits: [Option<Hit>; 3],
    nudge: Option<(u64, f64)>,
    retreat: Option<u64>,
}
fn movement(a: Attack, sword: bool) -> Move {
    use Attack::*;
    let (duration, hits, nudge, retreat) = match (a, sword) {
        (ThrowProjectiles, _) => (26, [None, None, None], None, None),
        (Jab, false) => (
            10,
            [
                Some(hit(4, 2.5, 2.35, 0.015, 0., false, 0., false)),
                None,
                None,
            ],
            None,
            None,
        ),
        (Jab, true) => (
            8,
            [
                Some(hit(4, 2.5, 2.35, 0.015, 0., false, 0., true)),
                None,
                None,
            ],
            None,
            None,
        ),
        (Hook, false) => (
            13,
            [
                Some(hit(5, 6., 2.45, 0.28, 0.08, false, 0., false)),
                None,
                None,
            ],
            None,
            None,
        ),
        (Hook, true) => (
            12,
            [
                Some(hit(6, 6., 2.45, 0.28, 0.08, false, 0., true)),
                None,
                None,
            ],
            None,
            None,
        ),
        (Cross, s) => (
            20,
            [
                Some(hit(5, 2., 2.55, 0.02, 0., true, 0., false)),
                Some(hit(
                    13,
                    4.,
                    if s { 3.5 } else { 2.95 },
                    0.16,
                    0.04,
                    true,
                    if s { 1.25 } else { 1. },
                    s,
                )),
                None,
            ],
            None,
            Some(15),
        ),
        (Triple, s) => (
            25,
            [
                Some(hit(5, 1.8, 2.45, 0., 0., true, 0., false)),
                Some(hit(11, 1.8, 2.45, 0., 0., true, 0., false)),
                Some(hit(
                    19,
                    5.5,
                    if s { 3.6 } else { 3.05 },
                    0.24,
                    0.06,
                    true,
                    if s { 0.8 } else { 0.55 },
                    s,
                )),
            ],
            None,
            None,
        ),
        (Uppercut, false) => (
            25,
            [
                Some(hit(8, 4., 2.55, 0.015, 0., true, 0., false)),
                Some(hit(16, 6., 3.05, 0.12, 0.50, true, 0.55, false)),
                None,
            ],
            None,
            None,
        ),
        (Uppercut, true) => (
            19,
            [
                Some(hit(6, 4., 2.55, 0.015, 0., true, 0., true)),
                Some(hit(16, 6., 3.6, 0.12, 0.50, true, 0.8, true)),
                None,
            ],
            Some((16, 1.35)),
            None,
        ),
        (Dash, false) => (
            20,
            [
                Some(hit(8, 5., 3.2, 0.28, 0.04, true, 0.2, false)),
                None,
                None,
            ],
            Some((3, 1.15)),
            None,
        ),
        (Dash, true) => (
            19,
            [
                Some(hit(13, 5., 3.2, 0.28, 0.04, true, 0.2, true)),
                None,
                None,
            ],
            Some((4, 0.85)),
            None,
        ),
        (SlashStab, _) => (
            27,
            [
                Some(hit(6, 4.5, 3.1, 0.10, 0., true, 0.25, true)),
                Some(hit(14, 3.5, 2.85, 0.02, 0., true, 0.2, true)),
                Some(hit(22, 3.5, 2.85, 0.12, 0., true, 0.3, true)),
            ],
            None,
            None,
        ),
        (CounterLeft, s) | (CounterRight, s) => (
            if s { 14 } else { 13 },
            [
                Some(hit(
                    if !s {
                        9
                    } else if a == CounterLeft {
                        11
                    } else {
                        8
                    },
                    5.,
                    2.55,
                    0.09,
                    0.,
                    true,
                    0.,
                    s,
                )),
                None,
                None,
            ],
            None,
            None,
        ),
    };
    Move {
        duration,
        hits,
        nudge,
        retreat,
    }
}
#[derive(Clone, Copy)]
struct Action {
    attack: Attack,
    sword: bool,
    start: u64,
    target: i32,
}
#[derive(Clone)]
struct Fight {
    state: State,
    until: u64,
    target: Option<i32>,
    action: Option<Action>,
    last_tick: u64,
    attack_cd: u64,
    combo_cd: u64,
    hook_cd: u64,
    dash_cd: u64,
    throw_cd: u64,
    range_punish_until: u64,
    recovery_cd: u64,
    recovery: Option<Recovery>,
    retreat_ticks: u64,
    backstep_at: u64,
    waiting_for_landing: bool,
    consume_at: Option<u64>,
    dodge_cd: u64,
    commit_cd: u64,
    self_stamp: i32,
    owner_stamp: i32,
    owner_target: Option<i32>,
    dodge_direction: u8,
    last_pos: Option<[f64; 3]>,
    still: u32,
    moving: u32,
    committed_pillager: Option<i32>,
    sword: bool,
    armor: Option<(f64, f64)>,
}
impl Default for Fight {
    fn default() -> Self {
        Self {
            state: State::Idle,
            until: 0,
            target: None,
            action: None,
            last_tick: u64::MAX,
            attack_cd: 0,
            combo_cd: 0,
            hook_cd: 0,
            dash_cd: 0,
            throw_cd: 0,
            range_punish_until: 0,
            recovery_cd: 0,
            recovery: None,
            retreat_ticks: 0,
            backstep_at: 0,
            waiting_for_landing: false,
            consume_at: None,
            dodge_cd: 0,
            commit_cd: 0,
            self_stamp: i32::MIN,
            owner_stamp: i32::MIN,
            owner_target: None,
            dodge_direction: 0,
            last_pos: None,
            still: 0,
            moving: 0,
            committed_pillager: None,
            sword: false,
            armor: None,
        }
    }
}
static FIGHTS: LazyLock<Mutex<HashMap<[u8; 16], Fight>>> = LazyLock::new(Mutex::default);
fn snapshot(id: [u8; 16]) -> Fight {
    FIGHTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(id)
        .or_default()
        .clone()
}
fn store(id: [u8; 16], f: Fight) {
    FIGHTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(id, f);
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn norm(a: [f64; 3]) -> [f64; 3] {
    let n = a.iter().map(|v| v * v).sum::<f64>().sqrt();
    if n > 0.0001 {
        a.map(|v| v / n)
    } else {
        [1., 0., 0.]
    }
}
fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    sub(a, b).iter().map(|v| v * v).sum()
}
fn impulse(e: Entity<'_>, v: [f64; 3], lift: f64, replace: bool) {
    if let Some(view) = e.view() {
        let mut m = view.motion;
        for i in [0, 2] {
            m[i] = v[i] + if replace { 0. } else { m[i] };
        }
        m[1] += lift;
        e.change(&EntityChange {
            mask: SET_MOTION,
            motion: m,
            ..Default::default()
        });
    }
}
fn intersects(a: EntityBody, b: EntityBody, r: f64) -> bool {
    (0..3).all(|i| {
        let d = if i == 1 { 1.15 } else { r };
        a.min[i] - d < b.max[i] && a.max[i] + d > b.min[i]
    })
}
fn valid(ivy: Entity<'_>, e: Entity<'_>) -> bool {
    let Some(m) = MOBS.get() else { return false };
    let owner = taming::owner(ivy);
    if e.id() == ivy.id()
        || e.flags() & ENTITY_ALIVE == 0
        || !e.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
        || owner.is_some_and(|o| m.uuid(e) == Some(o) || taming::owner(e) == Some(o))
    {
        return false;
    }
    let ty = e.type_id().trim_start_matches("minecraft:");
    if m.kind(e).is_none() && matches!(ty, "villager" | "iron_golem" | "wandering_trader") {
        return false;
    }
    if e.view().is_some_and(|v| v.kind & ENTITY_PLAYER != 0) {
        return owner.is_some() && m.game_mode(e).is_some_and(|g| g != 1 && g != 3);
    }
    true
}
#[derive(Clone, Copy)]
struct Target {
    id: i32,
    pos: [f64; 3],
    motion: [f64; 3],
    player: bool,
    rank: u8,
}
fn locate(world: World<'_>, ivy: Entity<'_>, id: i32) -> Option<Target> {
    ENTITIES
        .get()?
        .with_entity(world, id, |e| {
            if !valid(ivy, e) {
                return None;
            }
            let v = e.view()?;
            let rank = match e.type_id().trim_start_matches("minecraft:") {
                "evoker" => 1,
                "pillager" => 2,
                "witch" => 3,
                "vex" => 4,
                _ if MOB_AI.get().and_then(|ai| ai.target(e)) == Some(ivy.id()) => 5,
                _ => 6,
            };
            Some(Target {
                id,
                pos: v.position,
                motion: v.motion,
                player: v.kind & ENTITY_PLAYER != 0,
                rank,
            })
        })
        .flatten()
}
fn select(world: World<'_>, ivy: Entity<'_>, f: &mut Fight) -> Option<Target> {
    let at = ivy.view()?.position;
    let current = f
        .target
        .and_then(|id| locate(world, ivy, id))
        .filter(|t| dist(at, t.pos) <= 32. * 32.);
    if current.is_some_and(|t| t.player) {
        return current;
    }
    let mut best = current;
    if let Some(p) = f
        .committed_pillager
        .and_then(|id| locate(world, ivy, id))
        .filter(|t| dist(at, t.pos) <= 32. * 32.)
    {
        if best.is_none_or(|t| t.rank >= 2) {
            best = Some(p)
        }
    } else {
        f.committed_pillager = None;
    }
    let body = ivy.body()?;
    for id in ENTITIES.get()?.entities_in(
        world,
        body.min.map(|v| v - 16.),
        body.max.map(|v| v + 16.),
        ivy.id(),
    ) {
        let Some(t) = locate(world, ivy, id) else {
            continue;
        };
        if t.rank > 5
            || dist(at, t.pos) > if t.rank == 5 { 64. } else { 36. }
                && !crate::ivy_projectile::visible(
                    world,
                    [at[0], at[1] + 1., at[2]],
                    [t.pos[0], t.pos[1] + 1., t.pos[2]],
                )
        {
            continue;
        }
        if best.is_none_or(|b| {
            t.rank < b.rank
                || (t.rank == b.rank
                    && current.is_none_or(|c| c.id != b.id)
                    && f.committed_pillager != Some(b.id)
                    && dist(at, t.pos) < dist(at, b.pos))
        }) {
            best = Some(t)
        }
    }
    if let Some(t) = best.filter(|t| t.rank == 2) {
        f.committed_pillager = Some(t.id);
    }
    best
}
fn choose(
    sword: bool,
    d: f64,
    still: bool,
    combo: bool,
    hook: bool,
    roll: u64,
    close: u64,
) -> Attack {
    use Attack::*;
    if d < 2.15 * 2.15 && combo {
        return match roll % if sword { 3 } else { 2 } {
            0 => Cross,
            1 => Triple,
            _ => SlashStab,
        };
    }
    if combo && hook && d <= 2.45 * 2.45 && close % 100 < 40 {
        return Uppercut;
    }
    let combos = combo && d >= 1.65 * 1.65;
    let weights = if sword {
        [
            if still { 25 } else { 45 },
            if still { 25 } else { 30 },
            if still { 35 } else { 22 },
            if still { 25 } else { 16 },
            if still { 28 } else { 18 },
        ]
    } else {
        [
            if still { 25 } else { 50 },
            if still { 30 } else { 35 },
            if still { 45 } else { 25 },
            if still { 30 } else { 18 },
            0,
        ]
    };
    let w = [
        weights[0],
        if hook && d <= 2.15 * 2.15 {
            weights[1]
        } else {
            0
        },
        if combos { weights[2] } else { 0 },
        if combos { weights[3] } else { 0 },
        if combos { weights[4] } else { 0 },
    ];
    let mut r = roll % w.iter().sum::<u64>();
    for i in (0..5).rev() {
        if r < w[i] {
            return [Jab, Hook, Cross, Triple, SlashStab][i];
        }
        r -= w[i];
    }
    Jab
}
fn begin(f: &mut Fight, now: u64, target: i32, a: Attack, sword: bool) {
    f.state = if matches!(a, Attack::CounterLeft | Attack::CounterRight) {
        State::Dodging
    } else {
        State::Attacking
    };
    f.sword = sword;
    f.until = now + movement(a, sword).duration;
    f.action = Some(Action {
        attack: a,
        sword,
        start: now,
        target,
    });
    if f.state == State::Dodging {
        f.dodge_cd = now + 26;
        return;
    }
    let cd = match a {
        Attack::Jab | Attack::Cross | Attack::Triple => 5,
        Attack::Hook | Attack::Uppercut => 15,
        _ => 30,
    };
    f.attack_cd = now + if sword { cd.max(20) } else { cd };
    if matches!(a, Attack::Hook | Attack::Uppercut) {
        f.hook_cd = now + 15
    }
    if !matches!(a, Attack::Jab | Attack::Hook) {
        f.combo_cd = now + 30
    }
    if a == Attack::Dash {
        f.dash_cd = now + 45
    }
    if a == Attack::ThrowProjectiles {
        f.throw_cd = now + 100;
    }
}
fn dodge(f: &mut Fight, ivy: Entity<'_>, t: Target, now: u64, counter: u64, sword: bool) {
    let Some(v) = ivy.view() else { return };
    let away = norm(sub(v.position, t.pos));
    let side = [-away[2], 0., away[0]];
    let near = dist(v.position, t.pos) <= 3.25 * 3.25;
    if near && random(100) < counter {
        let left = random(2) == 0;
        begin(
            f,
            now,
            t.id,
            if left {
                Attack::CounterLeft
            } else {
                Attack::CounterRight
            },
            sword,
        );
        let step = norm(std::array::from_fn(|i| {
            side[i] * if left { 0.44 } else { -0.44 } - away[i] * 0.18
        }))
        .map(|v| v * 0.54);
        impulse(ivy, step, 0.08, true);
    } else {
        f.state = State::Dodging;
        f.until = now + 9;
        f.dodge_cd = now + 20;
        f.action = None;
        let r = random(if near { 3 } else { 2 });
        f.dodge_direction = r as u8;
        f.sword = sword;
        impulse(
            ivy,
            if r == 2 {
                away.map(|v| v * 0.48)
            } else {
                side.map(|v| v * if r == 0 { 0.42 } else { -0.42 })
            },
            0.08,
            false,
        );
    }
}
fn component(stack: &[u8], name: &str) -> Option<fastnbt::Value> {
    let bytes = STACKS.get()?.component(stack, name)?;
    let mut root: HashMap<String, fastnbt::Value> = fastnbt::from_bytes(&bytes).ok()?;
    root.remove("value")
}
fn attribute(stack: &[u8], name: &str, slot: &str, base: f64) -> f64 {
    use fastnbt::Value;
    let Some(Value::List(entries)) = component(stack, "minecraft:attribute_modifiers") else {
        return base;
    };
    let mut value = base;
    for entry in entries {
        let Value::Compound(e) = entry else { continue };
        if !matches!(e.get("type"),Some(Value::String(v)) if v==name||v==name.trim_start_matches("minecraft:"))
        {
            continue;
        }
        if matches!(e.get("slot"),Some(Value::String(v)) if v!=slot&&v!="any"&&!(slot=="mainhand"&&v=="hand")&&!(slot!="mainhand"&&v=="armor"))
        {
            continue;
        }
        let amount = match e.get("amount") {
            Some(Value::Double(v)) => *v,
            Some(Value::Float(v)) => f64::from(*v),
            _ => continue,
        };
        if !amount.is_finite() {
            continue;
        }
        value = apply_modifier(
            value,
            base,
            amount,
            match e.get("operation") {
                Some(Value::String(v)) => v.as_str(),
                _ => "add_value",
            },
        );
    }
    value.max(0.)
}
fn apply_modifier(value: f64, base: f64, amount: f64, operation: &str) -> f64 {
    match operation.trim_start_matches("minecraft:") {
        "add_multiplied_base" => value + base * amount,
        "add_multiplied_total" => value * (1. + amount),
        _ => value + amount,
    }
}
fn enchant(stack: &[u8], name: &str) -> u32 {
    use fastnbt::Value;
    let Some(Value::Compound(mut map)) = component(stack, "minecraft:enchantments") else {
        return 0;
    };
    if let Some(Value::Compound(levels)) = map.remove("levels") {
        map = levels;
    }
    match map
        .get(name)
        .or_else(|| map.get(name.trim_start_matches("minecraft:")))
    {
        Some(Value::Int(v)) => u32::try_from(*v).unwrap_or(0),
        _ => 0,
    }
}
fn weapon_bonus(sharp: u32, smite: u32, bane: u32, ty: &str) -> f64 {
    let undead = matches!(
        ty,
        "zombie"
            | "husk"
            | "drowned"
            | "zombie_villager"
            | "zombified_piglin"
            | "skeleton"
            | "stray"
            | "bogged"
            | "wither_skeleton"
            | "wither"
            | "phantom"
            | "skeleton_horse"
            | "zombie_horse"
    );
    let arthropod = matches!(
        ty,
        "spider" | "cave_spider" | "bee" | "silverfish" | "endermite"
    );
    (if sharp > 0 {
        0.5 + 0.5 * f64::from(sharp)
    } else {
        0.
    }) + if undead { 2.5 * f64::from(smite) } else { 0. }
        + if arthropod { 2.5 * f64::from(bane) } else { 0. }
}
fn water_blocked(world: World<'_>, ivy: Entity<'_>) -> bool {
    let Some(v) = ivy.view() else { return true };
    let water = |p| {
        matches!(
            world.fluid_id(crate::flight::cell(p)).as_deref(),
            Some("minecraft:water" | "minecraft:flowing_water")
        )
    };
    if !water(v.position) {
        return false;
    }
    // Grounded one-block shallow water allows wading in the source.
    !v.on_ground
        || water([v.position[0], v.position[1] + 1., v.position[2]])
        || water([v.position[0], v.position[1] - 1., v.position[2]])
}
pub fn interaction_blocked(world: World<'_>, ivy: Entity<'_>) -> bool {
    water_blocked(world, ivy)
        || ivy.vehicle().is_some()
        || MOBS
            .get()
            .and_then(|m| m.uuid(ivy))
            .is_some_and(|id| snapshot(id).state != State::Idle)
}
fn recovery_choice(world: World<'_>, ivy: Entity<'_>, f: &Fight, now: u64) -> Option<Recovery> {
    let tamed = taming::is_tamed(ivy);
    let urgent = MOBS
        .get()?
        .health(ivy)
        .is_some_and(|(hp, max)| needs_food(tamed, hp, max))
        && (!tamed || ivy_inventory::has_cooked_food(world, ivy));
    if !urgent
        && (now < f.recovery_cd
            || now < f.until
                && matches!(f.state, State::Entering | State::Attacking | State::Dodging))
    {
        return None;
    }
    if ivy.has_harmful_effect()
        && (!tamed || ivy_inventory::has_item(world, ivy, "minecraft:milk_bucket"))
    {
        Some(Recovery::Milk)
    } else if urgent {
        Some(Recovery::Food)
    } else {
        None
    }
}
fn consume_recovery(world: World<'_>, ivy: Entity<'_>, recovery: Recovery) {
    let tamed = taming::is_tamed(ivy);
    match recovery {
        Recovery::Milk => {
            if !tamed
                || ivy_inventory::consume_one(
                    world,
                    ivy,
                    "minecraft:milk_bucket",
                    Some("minecraft:bucket"),
                )
            {
                ivy.clear_harmful_effects();
            }
        }
        Recovery::Food => {
            if !tamed || ivy_inventory::consume_cooked_food(world, ivy) {
                if let Some(m) = MOBS.get() {
                    m.heal(ivy, 8.);
                }
            }
        }
    }
}
fn impact(world: World<'_>, ivy: Entity<'_>, a: Action, h: Hit) -> bool {
    let (Some(entities), Some(ai), Some(mobs), Some(body), Some(at)) = (
        ENTITIES.get(),
        MOB_AI.get(),
        MOBS.get(),
        ivy.body(),
        ivy.view(),
    ) else {
        return false;
    };
    entities
        .with_entity(world, a.target, |e| {
            if !valid(ivy, e) || !e.body().is_some_and(|b| intersects(body, b, h.range)) {
                return false;
            }
            let Some(v) = e.view() else { return false };
            let toward = sub(v.position, at.position);
            if h.nudge > 0. {
                impulse(ivy, norm(toward).map(|v| v * h.nudge), 0.02, true);
            }
            let weapon = h
                .sword
                .then(|| ivy_inventory::equipped(world, ivy, 4))
                .flatten();
            let (damage, fire, knock) =
                weapon
                    .as_deref()
                    .map_or((if h.sword { 4. } else { h.damage }, 0, 0), |s| {
                        let base = attribute(s, "minecraft:attack_damage", "mainhand", 1.);
                        (
                            (base
                                + weapon_bonus(
                                    enchant(s, "minecraft:sharpness"),
                                    enchant(s, "minecraft:smite"),
                                    enchant(s, "minecraft:bane_of_arthropods"),
                                    e.type_id().trim_start_matches("minecraft:"),
                                )) as f32,
                            enchant(s, "minecraft:fire_aspect"),
                            enchant(s, "minecraft:knockback"),
                        )
                    });
            if h.reset {
                mobs.reset_hurt_cooldown(e);
            }
            let landed = ai.attack(world, ivy, a.target, damage);
            if landed && fire > 0 {
                mobs.set_on_fire(e, fire.saturating_mul(80));
            }
            if landed && let Some(expected) = weapon.as_deref() {
                ivy_inventory::wear_weapon(world, ivy, expected, 1);
            }
            if toward[0] * toward[0] + toward[2] * toward[2] > 1e-4 {
                impulse(
                    e,
                    toward.map(|v| v * (h.knock + f64::from(knock) * 0.35)),
                    h.lift,
                    false,
                );
            }
            true
        })
        .unwrap_or(false)
}
pub fn tick(world: World<'_>, ivy: Entity<'_>) {
    let (Some(m), Some(ai), Some(entities), Some(v)) =
        (MOBS.get(), MOB_AI.get(), ENTITIES.get(), ivy.view())
    else {
        return;
    };
    let Some(id) = m.uuid(ivy) else { return };
    let now = moddedmc_api::tick_count();
    let mut f = snapshot(id);
    if f.last_tick == now {
        return;
    }
    f.last_tick = now;
    let owner = taming::owner(ivy);
    let gear = if now % 20 == 0 || f.armor.is_none() {
        ivy_inventory::gear(world, ivy)
    } else {
        None
    };
    if let Some(g) = gear.as_ref() {
        let mut armor = (0., 0.);
        for (i, slot) in ["head", "chest", "legs", "feet"].iter().enumerate() {
            if let Some(s) = g[i].as_deref() {
                armor.0 += attribute(s, "minecraft:armor", slot, 0.);
                armor.1 += attribute(s, "minecraft:armor_toughness", slot, 0.);
            }
        }
        if f.armor != Some(armor) {
            if let Some(h) = MOB_HEALTH.get() {
                h.set_attribute(ivy, "minecraft:armor", armor.0);
                h.set_attribute(ivy, "minecraft:armor_toughness", armor.1);
            }
            f.armor = Some(armor);
        }
    }
    if ivy.flags() & ENTITY_ALIVE == 0
        || m.trading_player(ivy).is_some()
        || owner.is_some() && taming::order_name(ivy) == "stay"
        || ivy.vehicle().is_some()
        || water_blocked(world, ivy)
    {
        if f.state != State::Idle {
            ai.stop(ivy);
        }
        f = Fight {
            armor: f.armor,
            recovery_cd: f.recovery_cd,
            last_tick: now,
            self_stamp: f.self_stamp,
            owner_stamp: f.owner_stamp,
            ..Fight::default()
        };
        ai.set_target(world, ivy, None);
        store(id, f);
        return;
    }
    if let Some(owner_id) = owner
        .filter(|_| taming::order_name(ivy) == "follow")
        .and_then(|o| m.by_uuid(world, &o))
    {
        if let Some((attacker, stamp)) = entities
            .with_entity(world, owner_id, |e| ai.last_hurt_by(e))
            .flatten()
        {
            if stamp != f.owner_stamp {
                f.owner_stamp = stamp;
                if locate(world, ivy, attacker).is_some() {
                    f.target = Some(attacker);
                    f.owner_target = Some(attacker);
                }
            }
        }
    } else if f.owner_target.is_some() {
        if f.target == f.owner_target {
            f.target = None;
        }
        f.owner_target = None;
    }
    if let Some((attacker, stamp)) = ai.last_hurt_by(ivy) {
        if stamp != f.self_stamp {
            f.self_stamp = stamp;
            if locate(world, ivy, attacker).is_some() {
                f.target = Some(attacker);
                f.owner_target = None;
            }
        }
    }
    // Recovery consumption continues even when the opponent dies or unloads.
    // Publish the one-shot timer before inventory/effect mutation.
    if f.state == State::Recovering {
        ai.stop(ivy);
        if f.consume_at.is_some_and(|at| now >= at) {
            f.consume_at = None;
            store(id, f.clone());
            if let Some(recovery) = f.recovery {
                consume_recovery(world, ivy, recovery);
            }
            f = snapshot(id);
        }
        if now < f.until {
            store(id, f);
            return;
        }
        f.recovery = None;
        f.consume_at = None;
        f.state = State::Closing;
    }
    let previous = f.target;
    let Some(t) = select(world, ivy, &mut f) else {
        ai.set_target(world, ivy, None);
        if f.state != State::Idle && f.state != State::Exiting {
            ai.stop(ivy);
            f.state = State::Exiting;
            f.until = now + 10;
            f.action = None;
        }
        if f.state == State::Exiting && now >= f.until {
            f.state = State::Idle;
        }
        f.target = None;
        f.recovery = None;
        f.consume_at = None;
        store(id, f);
        return;
    };
    f.target = Some(t.id);
    ai.set_target(world, ivy, Some(t.id));
    ai.look_at(ivy, t.pos);
    if previous != Some(t.id) {
        f.last_pos = None;
        f.still = 0;
        f.moving = 0;
    }
    if f.state == State::Idle || f.state == State::Exiting {
        f.sword = ivy_inventory::equipped(world, ivy, 4).is_some();
        f.state = State::Entering;
        f.until = now + if f.sword { 17 } else { 10 };
        f.action = None;
        ai.stop(ivy);
        store(id, f);
        return;
    }
    if f.state != State::Retreating {
        if let Some(recovery) = recovery_choice(world, ivy, &f, now) {
            f.recovery = Some(recovery);
            f.recovery_cd = now + RECOVERY_COOLDOWN;
            f.retreat_ticks = 0;
            f.backstep_at = now;
            f.waiting_for_landing = false;
            f.action = None;
            f.state = State::Retreating;
            f.until = now;
        }
    }
    if f.state == State::Retreating {
        ai.stop(ivy);
        if now >= f.until {
            let d = dist(v.position, t.pos);
            if recovery_space(d, f.retreat_ticks, f.waiting_for_landing) {
                f.waiting_for_landing = !v.on_ground;
                if v.on_ground {
                    impulse(ivy, [0.; 3], 0., true);
                    f.state = State::Recovering;
                    f.until = now + RECOVERY_DURATION;
                    f.consume_at = Some(now + RECOVERY_CONSUME);
                }
            } else {
                f.retreat_ticks += 1;
                if now >= f.backstep_at {
                    impulse(
                        ivy,
                        norm(sub(v.position, t.pos)).map(|v| v * 1.55),
                        0.08,
                        true,
                    );
                    f.backstep_at = now + 10;
                    f.until = now + 9;
                }
            }
        }
        store(id, f);
        return;
    }
    if let Some(a) = f.action {
        let elapsed = now.saturating_sub(a.start);
        let mv = movement(a.attack, a.sword);
        if elapsed <= mv.duration {
            ai.stop(ivy);
            if a.attack == Attack::ThrowProjectiles {
                if elapsed == 6 || elapsed == 14 {
                    store(id, f.clone());
                    if locate(world, ivy, a.target).is_some() {
                        entities.with_entity(world, a.target, |target| {
                            crate::ivy_projectile::throw(world, ivy, target)
                        });
                    }
                    f = snapshot(id);
                    if !f.action.is_some_and(|current| {
                        current.start == a.start
                            && current.attack == a.attack
                            && current.target == a.target
                    }) {
                        return;
                    }
                } else if elapsed == 19 {
                    if let Some(target) = locate(world, ivy, a.target) {
                        impulse(
                            ivy,
                            norm(sub(target.pos, v.position)).map(|v| v * 0.82),
                            0.03,
                            true,
                        );
                        begin(
                            &mut f,
                            now,
                            a.target,
                            Attack::Dash,
                            ivy_inventory::equipped(world, ivy, 4).is_some(),
                        );
                        store(id, f);
                        return;
                    }
                }
            }
            if let Some((time, strength)) = mv.nudge.filter(|(time, _)| *time == elapsed) {
                let _ = time;
                if let Some(t) = locate(world, ivy, a.target) {
                    impulse(
                        ivy,
                        norm(sub(t.pos, v.position)).map(|v| v * strength),
                        if a.sword { 0.03 } else { 0.02 },
                        true,
                    );
                }
            }
            if mv.retreat == Some(elapsed) {
                if let Some(t) = locate(world, ivy, a.target) {
                    impulse(
                        ivy,
                        norm(sub(v.position, t.pos)).map(|v| v * 1.25),
                        0.04,
                        true,
                    );
                }
            }
            // Publish before damage: never keep a state mutex across a reentrant host callback.
            store(id, f.clone());
            for h in mv.hits.into_iter().flatten().filter(|h| h.tick == elapsed) {
                let hit_valid = a.target >= 0 && impact(world, ivy, a, h);
                f = snapshot(id);
                // A nested source callback may have replaced the action with a dodge.
                if !f.action.is_some_and(|current| {
                    current.start == a.start
                        && current.attack == a.attack
                        && current.target == a.target
                }) {
                    return;
                }
                if !hit_valid {
                    // Preserve animation duration; disable subsequent impacts.
                    if let Some(current) = f.action.as_mut() {
                        current.target = -1;
                    }
                    break;
                }
            }
            if elapsed < mv.duration {
                store(id, f);
                return;
            }
        }
        f.action = None;
    }
    if matches!(f.state, State::Entering | State::Dodging) && now < f.until {
        ai.stop(ivy);
        store(id, f);
        return;
    }
    let d = dist(v.position, t.pos);
    let delta = f.last_pos.map_or([0.; 3], |p| sub(t.pos, p));
    let previous_distance = f.last_pos.map_or(d, |p| dist(v.position, p));
    if delta[0] * delta[0] + delta[2] * delta[2] <= 0.0025 {
        f.still += 1;
        f.moving = 0;
    } else {
        f.moving += 1;
        f.still = 0;
        f.last_pos = Some(t.pos);
    }
    if f.last_pos.is_none() {
        f.last_pos = Some(t.pos);
    }
    let still = f.still >= 14;
    let sword = ivy_inventory::equipped(world, ivy, 4).is_some();
    let radial = norm(sub(t.pos, v.position));
    let horizontal = norm([delta[0], 0., delta[2]]);
    let retreating = delta[0] * delta[0] + delta[2] * delta[2] > 1e-4
        && radial[0] * horizontal[0] + radial[2] * horizontal[2] >= 0.45
        && d > previous_distance + 0.015;
    let skirmishing = retreating
        || f.moving >= 10 && d.sqrt() >= 3.8 && d.sqrt() >= previous_distance.sqrt() - 0.2;
    if now >= f.attack_cd
        && now >= f.throw_cd
        && (25. ..=256.).contains(&d)
        && ((1..=4).contains(&t.rank)
            || t.player && retreating
            || !t.player && (now < f.range_punish_until || skirmishing))
        && crate::ivy_projectile::can_throw(world, ivy)
        && crate::ivy_projectile::visible(
            world,
            [v.position[0], v.position[1] + 1., v.position[2]],
            [t.pos[0], t.pos[1] + 1., t.pos[2]],
        )
    {
        ai.stop(ivy);
        begin(&mut f, now, t.id, Attack::ThrowProjectiles, sword);
        store(id, f);
        return;
    }
    if now >= f.dodge_cd && d < 16. && random(80) == 0 {
        ai.stop(ivy);
        dodge(&mut f, ivy, t, now, 0, sword);
        store(id, f);
        return;
    }
    if f.moving >= 10 && now >= f.commit_cd && d > 2.45 * 2.45 {
        f.commit_cd = now + 18;
        let radial = norm(sub(t.pos, v.position));
        let delta = norm([delta[0], 0., delta[2]]);
        let dot = radial[0] * delta[0] + radial[2] * delta[2];
        if now >= f.attack_cd
            && now >= f.combo_cd
            && now >= f.dash_cd
            && d >= 2.35 * 2.35
            && d <= 4.65 * 4.65
            && dot >= 0.45
            && d > previous_distance + 0.015
            && random(100) < 65
        {
            ai.stop(ivy);
            begin(&mut f, now, t.id, Attack::Dash, sword);
        } else {
            f.state = State::Closing;
            ai.walk_to(
                ivy,
                [
                    t.pos[0] + t.motion[0] * 5.,
                    t.pos[1],
                    t.pos[2] + t.motion[2] * 5.,
                ],
                1.08,
            );
        }
    } else if d <= 2.45 * 2.45 {
        ai.stop(ivy);
        if now >= f.attack_cd {
            let a = choose(
                sword,
                d,
                still,
                now >= f.combo_cd,
                now >= f.hook_cd,
                random(100000),
                random(100),
            );
            begin(&mut f, now, t.id, a, sword);
        } else if t.player && d < 2.15 * 2.15 {
            f.state = State::Keeping;
            impulse(
                ivy,
                norm(sub(v.position, t.pos)).map(|v| v * 0.17),
                0.,
                false,
            );
        }
    } else if !t.player || still || d > 3.8 * 3.8 {
        f.state = State::Closing;
        ai.walk_to(ivy, t.pos, 1.);
    } else {
        ai.stop(ivy);
        if !matches!(f.state, State::CircleLeft | State::CircleRight) || now >= f.until {
            f.state = if random(2) == 0 {
                State::CircleLeft
            } else {
                State::CircleRight
            };
            f.until = now + 18 + random(18);
        }
        let r = norm(sub(v.position, t.pos));
        let s = if f.state == State::CircleLeft {
            1.
        } else {
            -1.
        };
        let correction = (d.sqrt() - 2.9).clamp(-0.75, 0.75) * -0.035;
        impulse(
            ivy,
            [
                -r[2] * 0.13 * s + r[0] * correction,
                0.,
                r[0] * 0.13 * s + r[2] * correction,
            ],
            0.,
            false,
        );
    }
    store(id, f);
}
/// The current pre-hurt ABI supplies no source entity; last_hurt_by is historical.
/// Never cancel an unproven hit (particularly player attacks). Reactive motion is
/// scheduled after the host records a new attacker timestamp in tick().
pub fn on_hurt(_world: World<'_>, _ivy: Entity<'_>, _damage_type: &str, _amount: f32) -> bool {
    true
}

/// Source-aware pre-hit interception. The generic callback must not cancel
/// damage on the basis of a previous attacker.
pub fn on_hurt_by(world: World<'_>, ivy: Entity<'_>, attacker: Entity<'_>, amount: f32) -> bool {
    if amount <= 0.0 || !valid(ivy, attacker) {
        return true;
    }
    let (Some(mobs), Some(ai)) = (MOBS.get(), MOB_AI.get()) else {
        return true;
    };
    let Some(id) = mobs.uuid(ivy) else {
        return true;
    };
    let Some(target) = locate(world, ivy, attacker.id()) else {
        return true;
    };
    let now = moddedmc_api::tick_count();
    let mut f = snapshot(id);
    // Java disables both guaranteed hostile immunity and reactive dodges
    // during the actual drinking/eating animation, not during the retreat.
    if f.state == State::Recovering && now < f.until {
        return true;
    }
    let owner = taming::owner(ivy);
    let blocked = mobs.trading_player(ivy).is_some()
        || owner.is_some() && taming::order_name(ivy) == "stay"
        || ivy.vehicle().is_some()
        || water_blocked(world, ivy);
    // Java's explicit hostile immunity is independent of ordinary dodge cooldown.
    let immune = !target.player
        && matches!(
            attacker.type_id().trim_start_matches("minecraft:"),
            "zombie"
                | "husk"
                | "drowned"
                | "zombie_villager"
                | "pillager"
                | "vindicator"
                | "evoker"
                | "vex"
                | "witch"
        );
    if blocked {
        return !immune;
    }
    if !target.player {
        f.range_punish_until = now + 35;
    }
    // Preserve Java's evoker/pillager commitment on non-player reactive hits.
    if target.player || target.rank == 1 {
        f.target = Some(target.id);
    } else {
        f.target = Some(target.id);
        if let Some(priority) = select(world, ivy, &mut f).filter(|t| t.rank <= 2) {
            f.target = Some(priority.id);
        }
    }
    let target = f
        .target
        .and_then(|id| locate(world, ivy, id))
        .unwrap_or(target);
    f.owner_target = None;
    if f.state == State::Idle || f.state == State::Exiting {
        f.sword = ivy_inventory::equipped(world, ivy, 4).is_some();
        f.state = State::Entering;
        f.until = now + if f.sword { 17 } else { 10 };
        f.action = None;
        ai.set_target(world, ivy, Some(target.id));
        ai.stop(ivy);
        store(id, f);
        return !immune;
    }
    if target.player || f.state == State::Entering && now < f.until {
        store(id, f);
        return !immune;
    }
    let action_active = matches!(f.state, State::Attacking | State::Dodging) && now < f.until;
    if f.state == State::Retreating {
        store(id, f);
        return !immune;
    }
    let should_dodge = if immune {
        !action_active || f.state != State::Dodging
    } else {
        !action_active && now >= f.dodge_cd
    };
    if should_dodge {
        let sword = ivy_inventory::equipped(world, ivy, 4).is_some();
        ai.set_target(world, ivy, Some(target.id));
        ai.stop(ivy);
        ai.look_at(ivy, target.pos);
        dodge(
            &mut f,
            ivy,
            target,
            now,
            if immune { 55 } else { 45 },
            sword,
        );
        store(id, f);
        return false;
    }
    store(id, f);
    !immune
}
fn attack_clip(a: Attack, sword: bool) -> &'static str {
    use Attack::*;
    match (a, sword) {
        (Jab, false) => "orthodox_left_jab",
        (Jab, true) => "sword_quick_stab",
        (Hook, false) => "orthodox_right_hook",
        (Hook, true) => "sword_swing",
        (Cross, false) => "orthodox_left_jab_right_cross",
        (Cross, true) => "orthodox_sword_left_jab_right_swing",
        (Triple, false) => "orthodox_jab_jab_hook",
        (Triple, true) => "orthodox_sword_jab_jab_swing",
        (Uppercut, false) => "orthodox_right_hook_uppercut",
        (Uppercut, true) => "sword_swing_slash",
        (Dash, false) => "orthodox_dash_forward_right_cross",
        (Dash, true) => "sword_dash_forward_spin_slash",
        (SlashStab, _) => "sword_slash_stab_stab",
        (CounterLeft, false) => "dodge_left_liver_shot",
        (CounterRight, false) => "dodge_right_liver_shot",
        (CounterLeft, true) => "sword_dodge_left_parry",
        (CounterRight, true) => "sword_dodge_right_parry",
        (ThrowProjectiles, false) => "orthodox_throw_projectiles",
        (ThrowProjectiles, true) => "sword_throw_projectiles",
    }
}
/// Source clip key for the existing species display publisher.
pub fn visual_clip(ivy: Entity<'_>) -> Option<&'static str> {
    let f = snapshot(MOBS.get()?.uuid(ivy)?);
    if let Some(a) = f.action {
        return Some(attack_clip(a.attack, a.sword));
    }
    let s = f.sword;
    Some(match f.state {
        State::Idle => return None,
        State::Entering => {
            if s {
                "sword_unsheathe"
            } else {
                "to_orthodox"
            }
        }
        State::Exiting => {
            if s {
                "sword_unsheathe"
            } else {
                "exit_orthodox"
            }
        }
        State::Closing => {
            if s {
                "sword_run"
            } else {
                "orthodox_fast_walk"
            }
        }
        State::Keeping => {
            if s {
                "sword_walk_backwards"
            } else {
                "orthodox_walk_backwards"
            }
        }
        State::CircleLeft | State::CircleRight => {
            if s {
                "sword_walk"
            } else {
                "orthodox_walk"
            }
        }
        State::Attacking => {
            if s {
                "sword_idle"
            } else {
                "orthodox_idle"
            }
        }
        State::Dodging => match (s, f.dodge_direction) {
            (false, 0) => "dodge_left",
            (false, 1) => "dodge_right",
            (false, _) => "dodge_backwards",
            (true, 0) => "sword_dodge_left",
            (true, 1) => "sword_dodge_right",
            (true, _) => "sword_dodge_backwards",
        },
        State::Retreating => {
            if s {
                "sword_dodge_backwards"
            } else {
                "dodge_backwards"
            }
        }
        State::Recovering => match (s, f.recovery) {
            (true, Some(Recovery::Milk)) => "sword_retreat_to_drink",
            (true, _) => "sword_retreat_to_eat",
            (false, Some(Recovery::Milk)) => "orthodox_retreat_to_drink",
            (false, _) => "orthodox_retreat_to_eat",
        },
    })
}
pub fn debugging(_world: World<'_>, ivy: Entity<'_>) -> String {
    MOBS.get().and_then(|m| m.uuid(ivy)).map_or_else(
        || "idle".into(),
        |id| {
            let f = snapshot(id);
            format!(
                "{:?} {:?} target={:?} sword={} until={} recovery={:?} consume_at={:?}",
                f.state,
                f.action.map(|a| a.attack),
                f.target,
                f.sword,
                f.until,
                f.recovery,
                f.consume_at
            )
        },
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weapon_operations_and_mob_bonus() {
        assert_eq!(apply_modifier(3., 1., 0.5, "add_multiplied_base"), 3.5);
        assert_eq!(apply_modifier(4., 1., 0.5, "add_multiplied_total"), 6.);
        assert_eq!(weapon_bonus(3, 0, 0, "zombie"), 2.);
        assert_eq!(weapon_bonus(0, 3, 0, "wither_skeleton"), 7.5);
        assert_eq!(weapon_bonus(0, 0, 2, "spider"), 5.);
        assert_eq!(weapon_bonus(0, 3, 2, "player"), 0.);
    }
    #[test]
    fn visual_attack_keys() {
        assert_eq!(
            attack_clip(Attack::CounterRight, true),
            "sword_dodge_right_parry"
        );
        assert_eq!(
            attack_clip(Attack::ThrowProjectiles, false),
            "orthodox_throw_projectiles"
        );
    }
    #[test]
    fn recovery_thresholds_and_timing() {
        assert!(!recovery_space(5.24_f64.powi(2), 0, false));
        assert!(recovery_space(5.25_f64.powi(2), 0, false));
        assert!(!recovery_space(16., 27, false));
        assert!(recovery_space(16., 28, false));
        assert!(!recovery_space(15.99, 28, false));
        assert!(recovery_space(1., 0, true));
        assert_eq!(RECOVERY_DURATION - RECOVERY_CONSUME, 5);
        assert_eq!(RECOVERY_COOLDOWN, 120);
        assert!(needs_food(true, 11.99, 40.));
        assert!(!needs_food(true, 12., 40.));
        assert!(needs_food(false, 18., 40.));
        assert!(!needs_food(false, 18.01, 40.));
        assert!(!needs_food(false, 0., 40.));
    }
    #[test]
    fn timings() {
        assert_eq!(
            movement(Attack::Triple, false)
                .hits
                .map(|h| h.unwrap().tick),
            [5, 11, 19]
        );
        assert_eq!(
            movement(Attack::SlashStab, true)
                .hits
                .map(|h| h.unwrap().tick),
            [6, 14, 22]
        );
        assert_eq!(
            movement(Attack::CounterLeft, true).hits[0].unwrap().tick,
            11
        );
        assert_eq!(
            movement(Attack::CounterRight, true).hits[0].unwrap().tick,
            8
        );
    }
    #[test]
    fn selection() {
        assert_eq!(choose(false, 1., false, true, true, 0, 99), Attack::Cross);
        assert_eq!(
            choose(true, 1., false, true, true, 2, 99),
            Attack::SlashStab
        );
        assert_eq!(choose(false, 5., false, false, false, 0, 0), Attack::Jab);
        assert_eq!(choose(false, 5., false, true, true, 0, 0), Attack::Uppercut);
    }
    #[test]
    fn counter_cooldown() {
        let mut f = Fight::default();
        begin(&mut f, 100, 2, Attack::CounterRight, true);
        assert_eq!(f.state, State::Dodging);
        assert_eq!(f.until, 114);
        assert_eq!(f.dodge_cd, 126);
    }
}
