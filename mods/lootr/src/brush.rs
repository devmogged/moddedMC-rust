//! Brushing never advances a shared block state. Progress belongs to the
//! physical player and the loaded incarnation; the completed claim is durable.
use super::*;
use fastnbt::Value;

const HITS: u8 = 4;
const INTERVAL: i64 = 10;
const EXPIRY: i64 = 100;
const MAX_PROGRESS: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Target {
    dimension: String,
    position: [i32; 3],
    incarnation: u64,
    player: [u8; 16],
}

#[derive(Clone, Copy)]
struct Progress {
    hits: u8,
    last: i64,
}

impl Progress {
    fn advance(&mut self, now: i64) -> bool {
        if now < self.last || now.saturating_sub(self.last) > EXPIRY {
            self.hits = 0;
        } else if now.saturating_sub(self.last) < INTERVAL {
            return false;
        }
        self.hits = self.hits.saturating_add(1).min(HITS);
        self.last = now;
        self.hits == HITS
    }
}

static PROGRESS: LazyLock<Mutex<HashMap<Target, Progress>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn used(runtime: Runtime, ctx: &mut UseBlock<'_>) -> BlockUseResult {
    if !ctx.with_item {
        return BlockUseResult::Pass;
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
    match brush(runtime, ctx, actor, &stack) {
        Some(()) => {
            if runtime.api.mobs.game_mode(actor) != Some(3) {
                ctx.start_held_block_use();
            }
            BlockUseResult::Consume
        }
        None => BlockUseResult::Fail,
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
    let target = Target {
        dimension: dimension.into(),
        position: site.position,
        incarnation: snapshot.incarnation,
        player: inventory_owner(runtime.api.mobs, actor, false)?,
    };
    let ready = {
        let mut progress = PROGRESS.lock().ok()?;
        progress.retain(|key, value| {
            key.dimension != dimension || now.saturating_sub(value.last) <= EXPIRY
        });
        if progress.len() >= MAX_PROGRESS && !progress.contains_key(&target) {
            return None;
        }
        progress
            .entry(target.clone())
            .or_insert(Progress {
                hits: 0,
                last: now.saturating_sub(INTERVAL),
            })
            .advance(now)
    };
    if ready {
        let claimed = pot::claim(
            runtime,
            world,
            actor,
            ctx.position,
            ctx.state,
            pot::ClaimSource::Brush(snapshot.incarnation),
        )?;
        PROGRESS.lock().ok()?.remove(&target);
        if claimed
            && !ctx.creative
            && let Some(worn) = runtime.api.stacks.damage(stack, 1)
        {
            ctx.stack.write(&worn);
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_independent_and_expires() {
        let target = Target {
            dimension: "minecraft:overworld".into(),
            position: [1, 64, 2],
            incarnation: 1,
            player: [1; 16],
        };
        let other = Target {
            player: [2; 16],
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
                    hits: 0,
                    last: now - INTERVAL,
                })
                .advance(now)
        };
        assert!(!advance(target.clone(), 0));
        assert!(!advance(target.clone(), 1));
        assert!(!advance(target.clone(), 10));
        assert!(!advance(other.clone(), 10));
        assert!(!advance(target.clone(), 20));
        assert!(!advance(replacement, 20));
        assert!(advance(target, 30));
        assert!(!advance(other.clone(), 111));
        assert!(!advance(other.clone(), 121));
        assert!(!advance(other.clone(), 131));
        assert!(advance(other, 141));
    }
}
