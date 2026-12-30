//! Mimic octopus camouflage and form selection from Alex's Mobs 1.22.9.
use super::{MobNbt, pack2::OCTOPUS, pack2_items as items, random};
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, Entity},
    equipment,
    interaction::{UseMob, UseResult},
    mob_ai, mobs, tags,
};

pub(super) const STATE: &str = "alexsmobs:mimic_octopus";

// ServerEvents.onLivingDamageEvent (1.22.9) checks the causing entity,
// not the direct projectile. Only an exact match vetoes the hit; ordinary
// environmental damage and players other than the pet's owner are unaffected.
pub(super) fn player_hurt_allowed(world: World<'_>, player: Entity<'_>) -> bool {
    let Some((attacker, _)) = mob_ai::require().ok().and_then(|ai| ai.damage_source()) else {
        return true;
    };
    if attacker < 0 || attacker == player.id() {
        return true;
    }
    let (Ok(es), Ok(m)) = (entities::require(), mobs::require()) else {
        return true;
    };
    es.with_entity(world, attacker, |mob| {
        m.kind(mob) != Some(OCTOPUS)
            || State::load(mob)
                .owner
                .is_none_or(|id| m.uuid(player) != Some(id))
    })
    .unwrap_or(true)
}

pub(super) fn bucket_released(mob: Entity<'_>) {
    let mut state = State::load(mob);
    state.air = 300;
    state.moist = 60000;
    state.dry_cooldown = 0;
    state.laser_ticks = 0;
    state.scare_ticks = 0;
    state.escape = None;
    state.save(mob);
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Form {
    #[default]
    Overlay,
    Creeper,
    Guardian,
    Pufferfish,
    Mimicube,
}
impl Form {
    fn name(self) -> &'static str {
        match self {
            Self::Overlay => "overlay",
            Self::Creeper => "creeper",
            Self::Guardian => "guardian",
            Self::Pufferfish => "pufferfish",
            Self::Mimicube => "mimicube",
        }
    }
    fn decode(s: &str) -> Self {
        match s {
            "creeper" => Self::Creeper,
            "guardian" => Self::Guardian,
            "pufferfish" => Self::Pufferfish,
            "mimicube" => Self::Mimicube,
            _ => Self::Overlay,
        }
    }
    fn from_mob(id: &str) -> Option<Self> {
        match id {
            "minecraft:creeper" => Some(Self::Creeper),
            "minecraft:guardian" => Some(Self::Guardian),
            "minecraft:pufferfish" => Some(Self::Pufferfish),
            _ => None,
        }
    }
    fn from_item(id: &str) -> Option<Self> {
        [
            ("alexsmobs:mimic_octopus_creeper_items", Self::Creeper),
            ("alexsmobs:mimic_octopus_guardian_items", Self::Guardian),
            ("alexsmobs:mimic_octopus_pufferfish_items", Self::Pufferfish),
        ]
        .into_iter()
        .find_map(|(tag, f)| items::tagged(tag, id).then_some(f))
    }
}
#[derive(Debug, PartialEq)]
struct State {
    form: Form,
    block: Option<String>,
    locked: bool,
    upgraded: bool,
    owner: Option<[u8; 16]>,
    camo: i32,
    stop: i32,
    mimic: i32,
    fish: i32,
    cream: i32,
    command: i32,
    sitting: bool,
    moist: i32,
    air: i32,
    dry_cooldown: i32,
    flee: bool,
    attack_cooldown: i32,
    transition: i32,
    laser_ticks: i32,
    scare_ticks: i32,
    escape: Option<[f64; 3]>,
    owner_hurt: i64,
    owner_attack: i64,
    self_hurt: i64,
}
impl Default for State {
    fn default() -> Self {
        Self {
            form: Form::Overlay,
            block: None,
            locked: false,
            upgraded: false,
            owner: None,
            camo: 0,
            stop: -1,
            mimic: 0,
            fish: 0,
            cream: 0,
            command: 0,
            sitting: false,
            moist: 60000,
            air: 300,
            dry_cooldown: 0,
            flee: false,
            attack_cooldown: 0,
            transition: 0,
            laser_ticks: 0,
            scare_ticks: 0,
            escape: None,
            owner_hurt: -1,
            owner_attack: -1,
            self_hurt: -1,
        }
    }
}
impl State {
    fn decode(b: &[u8]) -> Self {
        let Ok(n) = fastnbt::from_bytes::<MobNbt>(b) else {
            return Self::default();
        };
        let i = |k: &str, d: i32| match n.get(k) {
            Some(Value::Int(v)) => *v,
            _ => d,
        };
        let s = |k: &str| match n.get(k) {
            Some(Value::String(v)) => Some(v.clone()),
            _ => None,
        };
        let stamp = |k: &str| match n.get(k) {
            Some(Value::Long(v)) => *v,
            _ => -1,
        };
        Self {
            form: Form::decode(&s("form").unwrap_or_default()),
            block: s("block"),
            locked: i("locked", 0) != 0,
            upgraded: i("upgraded", 0) != 0,
            owner: match n.get("owner") {
                Some(Value::ByteArray(b)) => b
                    .iter()
                    .map(|&v| v as u8)
                    .collect::<Vec<_>>()
                    .try_into()
                    .ok(),
                _ => None,
            },
            camo: i("camo", 0),
            stop: i("stop", -1),
            mimic: i("mimic", 0),
            fish: i("fish", 0),
            cream: i("cream", 0),
            command: i("command", 0),
            sitting: i("sitting", i32::from(i("command", 0) == 2)) != 0,
            moist: i("moist", 60000),
            air: i("air", 300).clamp(-19, 1200),
            dry_cooldown: i("dry_cooldown", 0).clamp(0, 20),
            flee: i("flee", 0) != 0,
            attack_cooldown: i("attack_cooldown", 0).clamp(0, 300),
            transition: i("transition", 0).clamp(0, 5),
            laser_ticks: i("laser_ticks", 0).clamp(0, 29),
            scare_ticks: i("scare_ticks", 0).clamp(0, 119),
            escape: match n.get("escape") {
                Some(Value::List(at)) => match at.as_slice() {
                    [Value::Double(x), Value::Double(y), Value::Double(z)]
                        if x.is_finite() && y.is_finite() && z.is_finite() =>
                    {
                        Some([*x, *y, *z])
                    }
                    _ => None,
                },
                _ => None,
            },
            owner_hurt: stamp("owner_hurt"),
            owner_attack: stamp("owner_attack"),
            self_hurt: stamp("self_hurt"),
        }
    }
    fn encode(&self) -> Vec<u8> {
        let mut n = MobNbt::from([("form".into(), Value::String(self.form.name().into()))]);
        for (k, v) in [
            ("locked", self.locked as i32),
            ("upgraded", self.upgraded as i32),
            ("camo", self.camo),
            ("stop", self.stop),
            ("mimic", self.mimic),
            ("fish", self.fish),
            ("cream", self.cream),
            ("command", self.command),
            ("sitting", i32::from(self.sitting)),
            ("moist", self.moist),
            ("air", self.air),
            ("dry_cooldown", self.dry_cooldown),
            ("flee", self.flee as i32),
            ("attack_cooldown", self.attack_cooldown),
            ("transition", self.transition),
            ("laser_ticks", self.laser_ticks),
            ("scare_ticks", self.scare_ticks),
        ] {
            n.insert(k.into(), Value::Int(v));
        }
        for (key, stamp) in [
            ("owner_hurt", self.owner_hurt),
            ("owner_attack", self.owner_attack),
            ("self_hurt", self.self_hurt),
        ] {
            n.insert(key.into(), Value::Long(stamp));
        }
        if let Some(at) = self.escape {
            n.insert("escape".into(), Value::List(at.map(Value::Double).into()));
        }
        if let Some(b) = &self.block {
            n.insert("block".into(), Value::String(b.clone()));
        }
        if let Some(o) = self.owner {
            n.insert(
                "owner".into(),
                Value::ByteArray(ByteArray::new(o.iter().map(|&v| v as i8).collect())),
            );
        }
        fastnbt::to_bytes(&n).unwrap_or_default()
    }
    fn load(mob: Entity<'_>) -> Self {
        mob.data(STATE)
            .map_or_else(Self::default, |b| Self::decode(&b))
    }
    fn save(&self, mob: Entity<'_>) -> bool {
        if !mob.set_data(STATE, &self.encode()) {
            return false;
        }
        if let (Some(owner), Ok(mobs)) = (self.owner, mobs::require()) {
            mobs.update_native_pet(mob, owner, self.sitting);
        }
        true
    }
    fn change(&mut self, form: Form, duration: i32, cooldown: i32) {
        self.set_form(form);
        self.block = None;
        self.stop = duration;
        self.mimic = cooldown;
        self.camo = duration;
    }
    fn clear(&mut self) {
        self.set_form(Form::Overlay);
        self.block = None;
        self.stop = -1;
    }

    fn set_form(&mut self, form: Form) {
        if form != self.form {
            self.form = form;
            self.transition = 5;
            self.laser_ticks = 0;
        }
    }

    fn breathe(&mut self, immersed: bool, no_ai: bool) -> bool {
        if no_ai {
            self.air = 300;
        } else if immersed {
            self.air = 1200;
        } else {
            self.air -= 1;
            if self.air == -20 {
                self.air = 0;
                return true;
            }
        }
        false
    }

    fn lose_moisture(&mut self, hydrated: bool) -> bool {
        if hydrated {
            self.moist = 60000;
            return false;
        }
        self.moist = self.moist.saturating_sub(1).max(0);
        if self.moist > 0 {
            return false;
        }
        if self.dry_cooldown > 0 {
            self.dry_cooldown -= 1;
            return false;
        }
        self.dry_cooldown = 20;
        self.sitting = false;
        true
    }
    fn expire(&mut self) {
        self.camo = (self.camo - 1).max(0);
        self.mimic = (self.mimic - 1).max(0);
        self.attack_cooldown = (self.attack_cooldown - 1).max(0);
        self.transition = (self.transition - 1).max(0);
        if self.stop > 0 {
            self.stop -= 1;
        }
        if self.stop == 0 && !self.locked {
            self.clear();
        }
    }
}
fn tame_due(feedings: i32, coin: bool) -> bool {
    feedings > 8 || feedings > 5 && coin
}
fn upgrade_due(feedings: i32, coin: bool) -> bool {
    feedings > 5 || feedings > 2 && coin
}
// The source starts its camouflage descent at AMBlockPos(x, eyeY, z).
fn camouflage_start(position: [f64; 3], eye_height: f64) -> Pos {
    Pos {
        x: position[0] as i32,
        y: (position[1] + eye_height) as i32,
        z: position[2] as i32,
    }
}

fn camouflage(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    if s.locked {
        return;
    }
    let (Ok(c), Some(v)) = (content::require(), mob.view()) else {
        return;
    };
    let start = camouflage_start(v.position, mob.eye_height().unwrap_or_default());
    let (x, z, top) = (start.x, start.z, start.y);
    let bottom = 1.min(top);
    s.stop = random(2200) as i32;
    for y in (bottom..=top).rev() {
        let mut state = [0];
        if !world.read(&[Pos { x, y, z }], &mut state) {
            break;
        }
        let Some(block) = c.describe_state(state[0]) else {
            break;
        };
        let pos = Pos { x, y, z };
        let air = is_air(&block);
        if y > bottom && (air || water_at(world, pos)) {
            continue;
        }
        if !air {
            s.set_form(Form::Overlay);
            s.block = Some(block);
        }
        break;
    }
}

fn is_air(state: &str) -> bool {
    matches!(
        state,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    )
}

fn water_at(world: World<'_>, pos: Pos) -> bool {
    world
        .fluid_id(pos)
        .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}

fn flee_position(
    world: World<'_>,
    ai: mob_ai::MobAi,
    enemy: Entity<'_>,
    origin: [f64; 3],
) -> Option<[f64; 3]> {
    let content = content::require().ok()?;
    let [x, y, z] = origin.map(|component| component.floor() as i32);
    for _ in 0..15 {
        let mut pos = Pos {
            x: x + random(32) as i32 - 16,
            y: y + random(16) as i32,
            z: z + random(32) as i32 - 16,
        };
        let mut state = [0];
        while world.read(&[pos], &mut state) {
            let air = content
                .describe_state(state[0])
                .is_some_and(|block| is_air(&block));
            if !air || pos.y <= 1 {
                if ai
                    .walk_target_value(enemy, pos)
                    .is_none_or(|value| value >= 0.)
                {
                    return Some([pos.x, pos.y, pos.z].map(|component| f64::from(component) + 0.5));
                }
                break;
            }
            pos.y -= 1;
        }
    }
    None
}

fn combat_target(world: World<'_>, mob: Entity<'_>, s: &mut State) -> Option<i32> {
    let (Ok(ai), Ok(mobs), Ok(entities), Some(owner)) = (
        mob_ai::require(),
        mobs::require(),
        entities::require(),
        s.owner,
    ) else {
        return None;
    };
    let valid = |id| {
        id != mob.id()
            && entities.with_entity(world, id, |other| {
                other.flags() & entities::ENTITY_ALIVE != 0
                    && other
                        .view()
                        .is_some_and(|v| v.kind & entities::ENTITY_LIVING != 0)
                    && mobs.uuid(other) != Some(owner)
                    && mobs.pet_owner(other) != Some(owner)
                    && !(mobs.kind(other) == Some(OCTOPUS)
                        && State::load(other).owner == Some(owner))
                    && !matches!(mobs.game_mode(other), Some(1 | 3))
            }) == Some(true)
    };
    let owner_events = mobs
        .by_uuid(world, &owner)
        .and_then(|id| {
            entities.with_entity(world, id, |player| {
                [mobs.last_hurt_by_mob(player), mobs.last_hurt_mob(player)]
            })
        })
        .unwrap_or_default();
    let events = [
        (owner_events[0], &mut s.owner_hurt),
        (owner_events[1], &mut s.owner_attack),
        (mobs.last_hurt_by_mob(mob), &mut s.self_hurt),
    ];
    let mut selected = None;
    for (event, previous) in events {
        if let Some((id, stamp)) = event
            && stamp != *previous
        {
            *previous = stamp;
            if selected.is_none() && valid(id) {
                selected = Some(id);
            }
        }
    }
    let current = ai.target(mob);
    let target = selected.or_else(|| current.filter(|&id| valid(id)));
    if target != current {
        ai.set_target(world, mob, target);
        s.laser_ticks = 0;
        s.scare_ticks = 0;
        s.escape = None;
    }
    target
}

fn reaches(mob: Entity<'_>, target: Entity<'_>, expansion: [f64; 3]) -> bool {
    mob.body().zip(target.body()).is_some_and(|(a, b)| {
        (0..3).all(|i| a.min[i] < b.max[i] && a.max[i] + expansion[i] > b.min[i])
    })
}

fn bubbles(world: World<'_>, from: [f64; 3], to: [f64; 3], ticks: i32) {
    let distance = items::distance(from, to);
    if distance <= 0. {
        return;
    }
    let Ok(effects) = effects::require() else {
        return;
    };
    let progress = f64::from(ticks) / 30.;
    let unit_random = || random(1 << 24) as f64 / (1 << 24) as f64;
    let mut along = unit_random();
    while along < distance {
        along += 1.8 - progress + unit_random() * (1.7 - progress);
        let at = std::array::from_fn(|i| from[i] + (to[i] - from[i]) * along / distance);
        effects.particles(world, "minecraft:bubble", at, [0.; 3], 0., 1);
    }
}

fn attack(
    world: World<'_>,
    mob: Entity<'_>,
    s: &mut State,
    position: [f64; 3],
    immersed: bool,
) -> bool {
    let Some(target) = combat_target(world, mob, s) else {
        s.laser_ticks = 0;
        s.scare_ticks = 0;
        s.escape = None;
        return false;
    };
    if (s.attack_cooldown > 0 && s.scare_ticks == 0) || s.locked && s.form == Form::Overlay {
        s.laser_ticks = 0;
        return false;
    }
    let (Ok(ai), Ok(es)) = (mob_ai::require(), entities::require()) else {
        return false;
    };
    es.with_entity(world, target, |enemy| {
        let Some(view) = enemy.view() else {
            return false;
        };
        if s.scare_ticks > 0 {
            let reached = s.escape.is_none_or(|at| {
                let width = enemy.body().map_or(0.6, |body| body.max[0] - body.min[0]);
                items::distance(view.position, at).powi(2) < 2. * width * width
            });
            if reached {
                s.escape = flee_position(world, ai, enemy, view.position);
            }
            if let Some(at) = s.escape {
                ai.walk_to(enemy, at, 1.5);
                ai.move_control_target(enemy, at, 1.5);
                ai.set_target(world, enemy, None);
            }
            s.camo = s.camo.max(20);
            s.stop = s.stop.max(20);
            s.scare_ticks -= 1;
            if s.scare_ticks == 0 {
                s.escape = None;
                s.laser_ticks = 0;
                if s.upgraded {
                    s.attack_cooldown = s.attack_cooldown.max(30);
                } else {
                    s.attack_cooldown = 100 + random(200) as i32;
                    ai.remember_attacker(mob, None);
                    ai.set_target(world, mob, None);
                }
                return false;
            }
        }

        let distance = items::distance(position, view.position);
        if distance < 3. {
            if !s.locked {
                s.block = None;
                s.set_form(if !immersed {
                    Form::Creeper
                } else if matches!(s.form, Form::Guardian | Form::Pufferfish) {
                    s.form
                } else if random(2) == 0 {
                    Form::Guardian
                } else {
                    Form::Pufferfish
                });
            }
            s.mimic = 40;
            s.stop = s.stop.max(60);
            s.camo = s.camo.max(20);
            if s.scare_ticks == 0 {
                s.scare_ticks = 60 + random(60) as i32;
                mob.broadcast_event(68);
            }
            if s.upgraded && s.transition == 0 && s.attack_cooldown == 0 {
                match s.form {
                    Form::Pufferfish if reaches(mob, enemy, [2., 1.3, 2.]) => {
                        enemy.hurt_by(mob.id(), "minecraft:mob_attack", 4.);
                        enemy.add_effect("minecraft:poison", 400, 2, false, true);
                    }
                    Form::Guardian if reaches(mob, enemy, [1.; 3]) => {
                        enemy.hurt_by(mob.id(), "minecraft:mob_attack", 1.);
                    }
                    Form::Creeper => {
                        if let Ok(fx) = effects::require() {
                            fx.entity_explosion_keep(
                                mob,
                                position,
                                1. + random(1 << 24) as f32 / (1 << 24) as f32,
                                "minecraft:mob_attack",
                            );
                            mob.broadcast_event(69);
                        }
                        s.attack_cooldown = 300;
                    }
                    _ => {}
                }
            }
        }
        let mut eye = position;
        eye[1] += mob.eye_height().unwrap_or(0.5);
        let mut target_eye = view.position;
        target_eye[1] += enemy.eye_height().unwrap_or(0.5);
        let aiming = s.upgraded
            && s.form == Form::Guardian
            && distance < 7.
            && world
                .raycast(eye, target_eye, Some(mob.id()))
                .is_some_and(|(block, _)| block.is_none());
        if aiming && immersed {
            s.laser_ticks += 1;
            let mut middle = view.position;
            middle[1] = enemy
                .body()
                .map_or(target_eye[1], |body| (body.min[1] + body.max[1]) / 2.);
            bubbles(world, eye, middle, s.laser_ticks);
            if s.laser_ticks == 30 {
                enemy.hurt_by(mob.id(), "minecraft:mob_attack", 5.);
                s.laser_ticks = 0;
            }
        } else {
            s.laser_ticks = 0;
        }
        ai.look_at(mob, target_eye);
        if aiming || distance <= 2. || !s.upgraded && distance < 3. {
            ai.stop(mob);
        } else {
            ai.walk_to(mob, view.position, 1.2);
        }
        true
    })
    .unwrap_or(false)
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return;
    };
    if mob.flags() & entities::ENTITY_ALIVE == 0 {
        return;
    }
    let mut s = State::load(mob);
    s.expire();
    let no_ai = mobs::require_lifecycle().is_ok_and(|lifecycle| lifecycle.no_ai(mob) == Some(true));
    let immersed = mob.water_contact().is_some_and(|(body, _, _)| body);
    let out_of_air = s.breathe(immersed, no_ai);
    // Keep the cod carrier from applying a second native dry-out clock.
    mob.set_air_supply(s.air.max(1));
    if out_of_air {
        mob.hurt("minecraft:dry_out", 2.);
    }
    if !no_ai {
        let hydrated = immersed
            || super::raining_on(world, mob, v.position)
            || equipment::require().is_ok_and(|equipment| {
                equipment.living_held_item(mob, true).as_deref() == Some("minecraft:water_bucket")
            });
        if s.lose_moisture(hydrated) && random(2) == 0 {
            mob.hurt("minecraft:dry_out", 1.);
        }
    }
    if mob.age().is_some_and(|age| age > 0 && age % 40 == 0) {
        mobs.heal(mob, 2.);
    }
    if !no_ai && s.camo == 0 && random(300) == 0 {
        camouflage(world, mob, &mut s);
        s.camo = 200 + random(2200) as i32;
    }
    if no_ai {
        s.laser_ticks = 0;
    } else if s.sitting {
        ai.stop(mob);
        s.laser_ticks = 0;
    } else if s.owner.is_none() {
        let fear = items::nearest(world, mob, if s.flee { 20. } else { 10. }, |e| {
            e.flags() & entities::ENTITY_ALIVE != 0
                && (e.registry_id() == "minecraft:player"
                    && !matches!(mobs.game_mode(e), Some(1 | 3))
                    || tags::require().is_ok_and(|t| {
                        t.contains(
                            "entity_type",
                            "alexsmobs:mimic_octopus_fears",
                            e.registry_id(),
                        )
                    }))
        });
        if let Some((_, p)) = fear {
            s.flee = true;
            if s.block.is_none() {
                camouflage(world, mob, &mut s);
            }
            let d = items::distance(v.position, p).max(0.01);
            ai.walk_to(
                mob,
                std::array::from_fn(|i| v.position[i] + (v.position[i] - p[i]) * 12. / d),
                1.2,
            );
        } else {
            if s.flee {
                s.clear();
                s.flee = false;
            }
            if s.form == Form::Overlay
                && !s.locked
                && s.mimic == 0
                && let Some((id, p)) = items::nearest(world, mob, 10., |e| {
                    Form::from_mob(e.registry_id()).is_some()
                        && e.flags() & entities::ENTITY_ALIVE != 0
                })
            {
                if items::distance(v.position, p) < 5.
                    && world
                        .raycast(v.position, p, Some(mob.id()))
                        .is_some_and(|(b, e)| b.is_none() && (e.is_none() || e == Some(id)))
                {
                    if let Ok(api) = entities::require() {
                        api.with_entity(world, id, |e| {
                            if let Some(form) = Form::from_mob(e.registry_id()) {
                                s.change(form, 1200, 40);
                                s.camo = 1240;
                            }
                        });
                    }
                    ai.stop(mob);
                } else {
                    ai.walk_to(mob, p, 1.2);
                }
            } else if random(120) == 0 {
                ai.walk_to(
                    mob,
                    [
                        v.position[0] + random(15) as f64 - 7.,
                        v.position[1] + random(5) as f64 - 2.,
                        v.position[2] + random(15) as f64 - 7.,
                    ],
                    1.,
                );
            }
        }
    } else if !attack(world, mob, &mut s, v.position, immersed) && s.command == 1 {
        items::follow(world, mob, s.owner, 5.);
    }
    let ground = !immersed || (v.on_ground && s.form != Form::Guardian);
    let pose = if s.sitting {
        "sitting"
    } else if s.form == Form::Guardian && immersed {
        "guardian"
    } else if ground && s.form == Form::Creeper {
        "creeper_ground"
    } else if !ground {
        "swim"
    } else {
        ""
    };
    super::marine_rigs::publish(world, mob, pose, s.form.name());
    let layer = if s.form == Form::Overlay {
        // The companion cannot reproduce arbitrary mimicked-block tint.
        ""
    } else {
        s.form.name()
    };
    super::marine_rigs::overlay(world, mob, layer);
    s.save(mob);
}
pub(super) fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    State::load(mob).sitting.then_some([0.; 3])
}
pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(mobs)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let mut s = State::load(mob);
    let id = click
        .stack
        .read()
        .and_then(|b| items::item(&b))
        .unwrap_or_default();
    let tame = s.owner.is_some();
    let mut consume = false;
    if tame && let Some(form) = Form::from_item(&id) {
        if s.mimic == 0 {
            s.change(form, if s.upgraded { 120 } else { 1200 }, 20);
        }
    } else if tame && items::tagged("alexsmobs:mimic_octopus_toggles_mimic", &id) {
        s.locked = !s.locked;
        if !s.locked {
            camouflage(click.world, mob, &mut s);
        }
    } else if items::tagged("alexsmobs:mimic_octopus_tameables", &id) {
        if !tame {
            s.fish += 1;
            consume = true;
            if s.form == Form::Overlay && s.block.is_none() {
                let success = tame_due(s.fish, random(2) == 0);
                if success {
                    s.owner = mobs.uuid(player);
                    mobs.make_persistent(mob);
                }
                mobs.tame_effect(click.world, mob, success);
            }
        } else if mobs.health(mob).is_some_and(|(h, m)| h < m) {
            mobs.heal(mob, 5.);
            consume = true;
        } else {
            return UseResult::Pass;
        }
    } else if id == "minecraft:water_bucket" {
        // EntityMimicOctopus.mobInteract permits any player to bucket a tamed
        // octopus. A pass on a wild one would let the cod carrier be caught.
        return if tame {
            UseResult::Pass
        } else {
            UseResult::Fail
        };
    } else if tame && s.moist < 24000 && items::tagged("alexsmobs:mimic_octopus_moisturizes", &id) {
        s.moist = 48000;
        consume = true;
    } else if tame && !s.upgraded && items::tagged("alexsmobs:mimic_octopus_attack_foods", &id) {
        s.cream += 1;
        consume = true;
        if upgrade_due(s.cream, random(2) == 0) {
            s.upgraded = true;
            s.locked = false;
            s.change(Form::Mimicube, 40, 0);
        }
    } else if tame && items::tagged("alexsmobs:mimic_octopus_breedables", &id) {
        return if mobs.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    } else if tame
        && s.owner == mobs.uuid(player)
        && !click.sneaking
        && !matches!(id.as_str(), "minecraft:bucket" | "minecraft:name_tag")
    {
        s.command = (s.command + 1) % 3;
        s.sitting = s.command == 2;
    } else {
        return UseResult::Pass;
    }
    if !s.save(mob) {
        return UseResult::Fail;
    }
    if consume && !click.creative {
        click.stack.shrink(1);
    }
    UseResult::Success
}
pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    effects::require()
        .and_then(|fx| fx.require_custom_explosion())
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    mob_ai::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_hurt(reg, "minecraft:player", super::hurt_veto)?;
    items::register_lifecycle(reg, OCTOPUS)
}

#[cfg(test)]
mod camouflage_start_tests {
    use super::camouflage_start;

    #[test]
    fn camouflage_start_casts_signed_coordinates_after_eye_height() {
        for (position, eye_height, expected) in [
            ([-2.75, -3.5, -0.25], 0.5, [-2, -3, 0]),
            ([0.75, -1.25, -0.75], 0.5, [0, 0, 0]),
            ([2.75, 3.5, 0.25], 0.5, [2, 4, 0]),
            ([1.0, -2.0, -4.0], 0.5, [1, -1, -4]),
            ([-0.1, -0.3, 0.1], 1.0, [0, 0, 0]),
        ] {
            let start = camouflage_start(position, eye_height);
            assert_eq!([start.x, start.y, start.z], expected);
        }
    }
}
