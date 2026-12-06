//! Each loaded brushable has one active brusher. Only the brusher sees
//! the stroke particles, and the completed private claim is durable.
use super::*;
use fastnbt::Value;
use moddedmc_api::effects::ParticleOption;
use rand::Rng;

const HITS: u8 = 10;
const INTERVAL: i64 = 10;
const RESET_DELAY: i64 = 40;
const RESET_INTERVAL: i64 = 4;
const EXPIRY: i64 = RESET_DELAY + RESET_INTERVAL * (HITS as i64 / 2 - 1);
const MAX_PROGRESS: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Target {
    dimension: String,
    position: [i32; 3],
    incarnation: u64,
}

struct Progress {
    player: [u8; 16],
    hits: u8,
    last: i64,
    face: u8,
    reveal: Option<String>,
}

impl Progress {
    fn owned_by_other(&self, player: [u8; 16], now: i64) -> bool {
        let idle = now.saturating_sub(self.last);
        let expiry = RESET_DELAY + RESET_INTERVAL * i64::from(self.hits.saturating_sub(1) / 2);
        player != self.player && self.hits > 0 && (0..expiry).contains(&idle)
    }

    fn advance(&mut self, now: i64, face: u8) -> Option<u8> {
        let idle = now.saturating_sub(self.last);
        if now < self.last || idle >= EXPIRY {
            self.hits = 0;
        } else if idle < INTERVAL {
            return None;
        } else if idle >= RESET_DELAY {
            let steps = (idle - RESET_DELAY) / RESET_INTERVAL + 1;
            self.hits = self.hits.saturating_sub(2 * steps as u8);
        }
        if self.hits == 0 {
            self.face = face;
        }
        self.hits = self.hits.saturating_add(1).min(HITS);
        self.last = now;
        (self.hits == HITS).then_some(self.face)
    }
}

static PROGRESS: LazyLock<Mutex<HashMap<Target, Progress>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn land(landing: moddedmc_api::block_physics::Landing<'_>) {
    let _ = move_claim(landing);
}

fn move_claim(landing: moddedmc_api::block_physics::Landing<'_>) -> Option<()> {
    use moddedmc_api::block_output::ArchiveEdit;

    let runtime = *RUNTIME.get()?;
    if !variants::kind(runtime.api.content, landing.state)?.brushable() {
        return None;
    }
    let chest: ChestData = fastnbt::from_bytes(landing.nbt).ok()?;
    if chest.id.is_empty() {
        return landing.commit(None).then_some(());
    }
    let world = landing.world;
    let dimension = world.dimension_id()?;
    let from = state::Site {
        dimension: dimension.into(),
        position: position(landing.from),
    };
    let to = state::Site {
        dimension: dimension.into(),
        position: position(landing.to),
    };
    let _guard = LOCK.lock().ok()?;
    if site_decaying(dimension, from.position) || site_decaying(dimension, to.position) {
        return None;
    }
    let index = shards::shard_for(&chest.id)?;
    shards::load_or_init(&mut ShardStore { runtime, world }, index)?;
    let key = runtime.keys[index];
    let before = runtime.api.saved.read(&world, key)?;
    let mut shard = shards::Shard::decode(index, &before)?;
    if !shard.archive.move_site(&chest.id, &from, &to)? {
        return landing.commit(None).then_some(());
    }
    let replacement = shard.encode()?;
    // Newly initialized or normally saved shards can still be cache-only.
    if runtime.api.saved.commit(&world, key, &before) != Some(true) {
        return None;
    }
    landing
        .commit(Some(ArchiveEdit {
            key,
            expected: Some(&before),
            replacement: &replacement,
        }))
        .then_some(())
}

pub(super) fn used(runtime: Runtime, ctx: &mut UseBlock<'_>) -> BlockUseResult {
    if !ctx.with_item {
        return BlockUseResult::Pass;
    }
    let ticks = ctx.held_block_use_ticks();
    if ticks.is_some_and(|ticks| !brush_stroke(ticks)) {
        return BlockUseResult::Consume;
    }
    let Some(stack) = ctx.stack.read() else {
        return BlockUseResult::Pass;
    };
    let Ok(fields) = fastnbt::from_bytes::<HashMap<String, Value>>(&stack) else {
        return BlockUseResult::Fail;
    };
    if !matches!(fields.get("id"), Some(Value::String(id)) if id == "minecraft:brush" || id == "brush")
    {
        return BlockUseResult::Pass;
    }
    let Some(actor) = ctx.player else {
        return BlockUseResult::Fail;
    };
    match ticks {
        None if runtime.api.mobs.game_mode(actor) == Some(3) => BlockUseResult::Consume,
        None if ctx.start_held_block_use() => BlockUseResult::Consume,
        Some(_) if brush(runtime, ctx, actor, &stack).is_some() => BlockUseResult::Consume,
        _ => BlockUseResult::Fail,
    }
}

fn brush_stroke(ticks: u32) -> bool {
    ticks % INTERVAL as u32 == 5
}

fn dust_direction(face: u8, yaw: f32, pitch: f32, right_hand: bool) -> Option<[f64; 2]> {
    let [x, z] = match face {
        0 | 1 => {
            let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
            let horizontal = f64::from(pitch).to_radians().cos();
            [cos * horizontal, sin * horizontal]
        }
        2 => [1.0, -0.1],
        3 => [-1.0, 0.1],
        4 => [-0.1, -1.0],
        5 => [0.1, 1.0],
        _ => return None,
    };
    let side = if right_hand { 3.0 } else { -3.0 };
    Some([x * side, z * side])
}

fn dust(effects: Effects, ctx: &UseBlock<'_>, actor: Entity<'_>) {
    let viewer = actor.id();
    let Some(view) = actor.view().filter(|_| viewer >= 0) else {
        return;
    };
    let right_hand = ctx.right_hand().unwrap_or(ctx.main_hand);
    let Some([x, z]) = dust_direction(ctx.face, view.yaw, view.pitch, right_hand) else {
        return;
    };
    let mut hit = position(ctx.position).map(f64::from);
    for (absolute, local) in hit.iter_mut().zip(ctx.hit) {
        *absolute += f64::from(local);
    }
    if ctx.face == 4 {
        hit[0] -= 1.0e-6;
    } else if ctx.face == 2 {
        hit[2] -= 1.0e-6;
    }
    let mut rng = rand::rng();
    for _ in 0..rng.random_range(7..12) {
        effects.particles_with_options(
            ctx.world,
            "minecraft:block",
            hit,
            [x * rng.random::<f64>(), 0.0, z * rng.random::<f64>()],
            1.0,
            0,
            ParticleOption::Block(ctx.state),
            Some(viewer),
        );
    }
}

fn brush(runtime: Runtime, ctx: &mut UseBlock<'_>, actor: Entity<'_>, stack: &[u8]) -> Option<()> {
    let player = actor.as_player()?;
    if runtime.api.mobs.game_mode(actor)? == 3 {
        return Some(());
    }
    let world = ctx.world;
    let dimension = world.dimension_id()?;
    let site = state::Site {
        dimension: dimension.into(),
        position: position(ctx.position),
    };
    if !within_reach(&player, &site) {
        return None;
    }
    let snapshot = world.entity_snapshot(ctx.position)?;
    if snapshot.state != ctx.state
        || !variants::kind(runtime.api.content, snapshot.state)?.brushable()
    {
        return None;
    }
    let now = clock(world)?;
    let player = inventory_owner(runtime.api.mobs, actor, false)?;
    let target = Target {
        dimension: dimension.into(),
        position: site.position,
        incarnation: snapshot.incarnation,
    };
    let (ready, preview) = {
        let mut progress = PROGRESS.lock().ok()?;
        progress.retain(|key, value| {
            key.dimension != dimension || now.saturating_sub(value.last) <= EXPIRY
        });
        if progress.len() >= MAX_PROGRESS && !progress.contains_key(&target) {
            return None;
        }
        let state = progress.entry(target.clone()).or_insert(Progress {
            player,
            hits: 0,
            last: now.saturating_sub(INTERVAL),
            face: ctx.face,
            reveal: None,
        });
        if state.owned_by_other(player, now) {
            return Some(());
        }
        if state.player != player {
            *state = Progress {
                player,
                hits: 0,
                last: now.saturating_sub(INTERVAL),
                face: ctx.face,
                reveal: None,
            };
        }
        if state.hits == 0 {
            let available = pot::claim(
                runtime,
                world,
                actor,
                ctx.position,
                ctx.state,
                pot::ClaimSource::Brush {
                    incarnation: snapshot.incarnation,
                    face: ctx.face,
                    finish: false,
                },
                None,
            )?;
            if !available {
                progress.remove(&target);
                return Some(());
            }
            if runtime.api.presentation.is_some() {
                state.reveal = POLICY
                    .get()
                    .and_then(|config| inventory_owner(runtime.api.mobs, actor, config.team_loot))
                    .and_then(|owner| reveal(runtime, world, ctx.position, owner));
            }
        }
        let ready = state.advance(now, ctx.face);
        let preview = if ready.is_none() {
            state.reveal.as_ref().map(|item| {
                format!(
                    r#"{{"brush_hits":{},"brush_face":{},"brush_item":"{}"}}"#,
                    state.hits, state.face, item
                )
            })
        } else {
            None
        };
        (ready, preview)
    };
    if let (Some(presentation), Some(preview)) = (runtime.api.presentation, preview.as_deref()) {
        presentation.send(world, ctx.position, actor, preview);
    }
    dust(runtime.api.effects, ctx, actor);
    if let Some(face) = ready {
        let wear = (!ctx.creative).then_some((&mut ctx.stack, stack));
        pot::claim(
            runtime,
            world,
            actor,
            ctx.position,
            ctx.state,
            pot::ClaimSource::Brush {
                incarnation: snapshot.incarnation,
                face,
                finish: true,
            },
            wear,
        )?;
        PROGRESS.lock().ok()?.remove(&target);
        if let Some(presentation) = runtime.api.presentation {
            presentation.send(world, ctx.position, actor, r#"{"brush_hits":0}"#);
        }
    }
    Some(())
}

fn reveal(
    runtime: Runtime,
    world: World<'_>,
    pos: moddedmc_api::Pos,
    owner: [u8; 16],
) -> Option<String> {
    use std::fmt::Write;
    let _guard = LOCK.lock().ok()?;
    let snapshot = world.entity_snapshot(pos)?;
    let chest: ChestData = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let shard = archive(runtime, world, shards::shard_for(&chest.id)?)?;
    let slots = shard.archive.owner_record(&chest.id, owner)?.slots();
    let bytes = slots.first()?.as_ref()?;
    let mut hex = String::new();
    if bytes.len() <= 1800 {
        hex.reserve(bytes.len() * 2);
        for byte in bytes {
            write!(hex, "{byte:02x}").ok()?;
        }
    }
    Some(hex)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dust_sweeps_along_the_hit_face_and_reverses_with_the_hand() {
        let north = dust_direction(2, 0.0, 0.0, true).unwrap();
        let south = dust_direction(3, 0.0, 0.0, true).unwrap();
        let off_hand = dust_direction(2, 0.0, 0.0, false).unwrap();
        assert_eq!(north, [3.0, -0.1 * 3.0]);
        assert_eq!(south, off_hand);
        assert_eq!(dust_direction(1, 0.0, 0.0, true), Some([3.0, 0.0]));
        assert_eq!(dust_direction(6, 0.0, 0.0, true), None);
    }

    #[test]
    fn strokes_begin_on_the_fifth_held_tick() {
        assert_eq!(
            (0..40)
                .filter(|&ticks| brush_stroke(ticks))
                .collect::<Vec<_>>(),
            [5, 15, 25, 35],
        );
    }

    #[test]
    fn brushing_progress_decays_two_strokes_every_four_ticks() {
        let mut progress = Progress {
            player: [1; 16],
            hits: 8,
            last: 90,
            face: 2,
            reveal: None,
        };
        assert_eq!(progress.advance(134, 5), None);
        assert_eq!(progress.face, 2);
        assert_eq!(progress.hits, 5);
        assert_eq!(progress.advance(190, 5), None);
        assert_eq!(progress.face, 5);
        assert_eq!(progress.hits, 1);
    }

    #[test]
    fn different_sites_brush_independently_and_active_brusher_expires() {
        let target = Target {
            dimension: "minecraft:overworld".into(),
            position: [1, 64, 2],
            incarnation: 1,
        };
        let other = Target {
            position: [2, 64, 2],
            ..target.clone()
        };
        let replacement = Target {
            incarnation: 2,
            ..target.clone()
        };
        let mut progress = HashMap::<Target, Progress>::new();
        let mut advance = |key: Target, now: i64| {
            progress
                .entry(key)
                .or_insert(Progress {
                    player: [1; 16],
                    hits: 0,
                    last: now - INTERVAL,
                    face: 2,
                    reveal: None,
                })
                .advance(now, 2)
                .is_some()
        };
        assert!(!advance(target.clone(), 0));
        assert!(!advance(target.clone(), 1));
        assert!(!advance(target.clone(), 10));
        assert!(!advance(other.clone(), 10));
        assert!(!advance(target.clone(), 20));
        assert!(!advance(replacement, 20));
        for tick in (30..90).step_by(10) {
            assert!(!advance(target.clone(), tick));
        }
        assert!(advance(target, 90));
        for tick in (111..201).step_by(10) {
            assert!(!advance(other.clone(), tick));
        }
        assert!(advance(other, 201));
        let active = Progress {
            player: [1; 16],
            hits: 4,
            last: 10,
            face: 2,
            reveal: None,
        };
        assert!(!active.owned_by_other([1; 16], 16));
        assert!(active.owned_by_other([2; 16], 16));
        assert!(active.owned_by_other([2; 16], 53));
        assert!(!active.owned_by_other([2; 16], 54));
    }
}
