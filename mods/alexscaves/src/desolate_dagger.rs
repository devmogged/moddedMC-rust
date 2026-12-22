//! The 2.0.2 Desolate Dagger creates an ephemeral follow-up after a melee hit.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    content::World,
    effects::{self, SOUND_PLAYERS},
    entities::{self, ENTITY_ALIVE, Entity},
    equipment, mobs,
    native_entity::{Event, Phase},
    projectile_world::{self, ProjectileFactory},
    stacks::{self, ItemDisplay},
};

pub(crate) const ID: &str = "alexscaves:desolate_dagger";
const SUMMON: &str = "alexscaves:desolate_dagger_summon";
const IMPACT: &str = "alexscaves:desolate_dagger_hit";
const IMPENDING: &str = "alexscaves:impending_stab";
const DOUBLE: &str = "alexscaves:double_stab";
const THRUST_TICKS: u8 = 5;

type Compound = HashMap<String, Value>;
type ActiveStabs = HashMap<[u8; 16], Stab>;
static STABS: LazyLock<Mutex<ActiveStabs>> = LazyLock::new(|| Mutex::new(HashMap::new()));

struct Stab {
    target: [u8; 16],
    weapon: Vec<u8>,
    wait: u8,
    drive: u8,
    damage: f32,
    display: Option<i32>,
    age: u8,
}

impl Stab {
    fn advance(&mut self, alive: bool) -> bool {
        if self.wait != 0 && alive {
            self.wait -= 1;
        } else {
            self.drive += 1;
        }
        self.drive == THRUST_TICKS
    }

    fn draw(&mut self, world: World<'_>, at: [f64; 3], center: [f64; 3]) {
        if self.weapon.is_empty() {
            return;
        }
        let Ok(api) = stacks::require_displays() else {
            return;
        };
        let [x, y, z] = std::array::from_fn(|i| center[i] - at[i]);
        let yaw = x.atan2(z) as f32;
        let pitch = -y.atan2(x.hypot(z)) as f32;
        let (sy, cy) = (yaw * 0.5).sin_cos();
        let (sp, cp) = (pitch * 0.5).sin_cos();
        let display = ItemDisplay {
            position: at,
            rotation: [sp * cy, cp * sy, -sp * sy, cp * cy],
            scale: 1.,
            context: 0,
            interpolation: 1,
        };
        if self
            .display
            .is_some_and(|id| api.update(world, id, &display))
        {
            return;
        }
        self.display = api.spawn_item(world, &self.weapon, &display);
    }

    fn clear(self, world: World<'_>) {
        if let Some(display) = self.display
            && let Ok(api) = stacks::require_displays()
        {
            api.remove(world, display);
        }
    }
}

pub(crate) struct Factory;

impl ProjectileFactory for Factory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        (kind == ID).then(|| ID.as_bytes().to_vec())
    }
}

fn level(bytes: &[u8], enchant: &str, max: i32) -> i32 {
    let Ok(item) = fastnbt::from_bytes::<Compound>(bytes) else {
        return 0;
    };
    let Some(Value::Compound(components)) = item.get("components") else {
        return 0;
    };
    let Some(Value::Compound(enchantments)) = components.get("minecraft:enchantments") else {
        return 0;
    };
    match enchantments.get(enchant) {
        Some(Value::Int(level)) => (*level).clamp(0, max),
        _ => 0,
    }
}

pub(crate) fn melee(world: World<'_>, attacker: Entity<'_>, victim: Entity<'_>) {
    let (Some(origin), Ok(equipment), Ok(mobs), Ok(spawn)) = (
        attacker.view(),
        equipment::require(),
        mobs::require(),
        projectile_world::require_named(),
    ) else {
        return;
    };
    let Some(target) = mobs.uuid(victim) else {
        return;
    };
    let weapon = equipment
        .living_held_stack(attacker, true)
        .unwrap_or_default();
    let impending = level(&weapon, IMPENDING, 3);
    for _ in 0..=level(&weapon, DOUBLE, 1) {
        let Some(roll) = attacker.combat_random_int(10) else {
            return;
        };
        let mut uuid = rand::random::<[u8; 16]>();
        uuid[6] = uuid[6] & 0x0f | 0x40;
        uuid[8] = uuid[8] & 0x3f | 0x80;
        let stab = Stab {
            target,
            weapon: weapon.clone(),
            wait: ((if impending == 0 { 20 } else { 40 }) + roll) as u8,
            damage: (2 + impending * 2) as f32,
            drive: 0,
            display: None,
            age: 0,
        };
        STABS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(uuid, stab);
        if !spawn.spawn(world, ID, uuid, origin.position, ID.as_bytes()) {
            STABS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&uuid);
        }
    }
}

fn noise(state: &mut u64, bits: u8) -> u32 {
    *state = state.wrapping_mul(0x0005_deec_e66d).wrapping_add(11) & ((1 << 48) - 1);
    (*state >> (48 - bits)) as u32
}

fn initial_noise(actor: i32) -> u64 {
    (i64::from(actor).cast_unsigned() ^ 0x0005_deec_e66d) & ((1 << 48) - 1)
}

fn orbit(actor: i32, first: bool, center: [f64; 3], w: f64, h: f64, drive: u8) -> [f64; 3] {
    // Java's cosmetic RandomSource resets to the runtime actor ID every tick.
    // It draws the cached heading only the first time (or when it equals zero).
    let mut seed = initial_noise(actor);
    let angle = loop {
        let bits = noise(&mut seed, 31);
        let value = bits % 360;
        if bits - value + 359 < (1 << 31) {
            break value;
        }
    };
    if !first && angle != 0 {
        seed = initial_noise(actor);
    }
    let next = |seed: &mut u64| f64::from(noise(seed, 24)) / f64::from(1 << 24);
    let scale = 1. - f64::from(drive) / f64::from(THRUST_TICKS);
    let rise = (h + next(&mut seed)) * scale;
    let out = (w + next(&mut seed)) * scale;
    let (sin, cos) = f64::from(angle).to_radians().sin_cos();
    [
        center[0] + sin * out,
        center[1] + rise,
        center[2] + cos * out,
    ]
}

fn sound(world: World<'_>, at: [f64; 3], id: &str) {
    if let Ok(api) = effects::require() {
        api.play_sound(world, at, id, SOUND_PLAYERS, 1., 1.);
    }
}

fn tick(event: &Event<'_>, stab: &mut Stab) -> bool {
    let (world, actor) = (event.world, event.actor.entity);
    let (Ok(api), Ok(mobs)) = (entities::require(), mobs::require()) else {
        return false;
    };
    stab.age = stab.age.saturating_add(1);
    if stab.age == 1
        && let Some(view) = actor.view()
    {
        sound(world, view.position, SUMMON);
    }
    let Some(id) = mobs.by_uuid(world, &stab.target) else {
        return stab.age <= 3;
    };
    api.with_entity(world, id, |victim| {
        let (Some(view), Some(body)) = (victim.view(), victim.body()) else {
            return false;
        };
        let h = body.max[1] - body.min[1];
        let w = body.max[0] - body.min[0];
        let [x, y, z] = view.position;
        let center = [x, y + h * 0.25, z];
        let at = orbit(actor.id(), stab.age == 1, center, w, h, stab.drive);
        actor.set_position(at);
        if stab.advance(victim.flags() & ENTITY_ALIVE != 0) {
            // The released item's call copies attacker position, not ownership.
            // Its saved PlayerId normally stays unset; attribute to the apparition
            // rather than awarding a manufactured second player attack.
            if mobs.hurt_from(victim, actor, actor, ID, stab.damage) == Some(true) {
                sound(world, at, IMPACT);
            }
            false
        } else {
            stab.draw(world, at, center);
            true
        }
    })
    .unwrap_or(false)
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    if event.actor.data().as_deref() != Some(ID.as_bytes()) {
        return false;
    }
    let uuid = event.actor.uuid;
    match event.phase {
        Phase::Loaded => {
            if let Ok(named) = projectile_world::require_named_actors() {
                named.assign(event.actor.entity, ID);
            }
        }
        Phase::Tick => {
            let pending = STABS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&uuid);
            if let Some(mut stab) = pending {
                if tick(event, &mut stab) {
                    STABS
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(uuid, stab);
                    return true;
                }
                stab.clear(event.world);
            }
            // Nothing combat-relevant is serialized by the released apparition.
            // A saved/unowned shell never replays damage after a chunk reload.
            event.actor.entity.discard();
        }
        Phase::Removed | Phase::Unloaded => {
            let pending = STABS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&uuid);
            if let Some(stab) = pending {
                stab.clear(event.world);
            }
        }
        Phase::Used => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dagger_converges_on_the_actual_quarter_height_target() {
        let center = [34., -13.5, 26.];
        let start = orbit(234, true, center, 0.8, 1.8, 0);
        assert!(start[1] > center[1]);
        assert_ne!(start, center);
        assert_eq!(orbit(234, false, center, 0.8, 1.8, 5), center);
    }

    #[test]
    fn living_target_waits_and_dead_target_shortens_only_the_clock() {
        let mut stab = Stab {
            target: [0; 16],
            weapon: vec![],
            wait: 20,
            drive: 0,
            damage: 2.,
            display: None,
            age: 0,
        };
        assert!((0..24).all(|_| !stab.advance(true)));
        assert!(stab.advance(true));
        stab.drive = 0;
        stab.wait = 20;
        assert!((0..4).all(|_| !stab.advance(false)));
        assert!(stab.advance(false));
        assert_eq!(stab.wait, 20);
    }
}
