//! Exact 2.0.2 magnetic weapon progress; the native host owns tool speed and break settlement.
use moddedmc_api::{
    Pos,
    block_break_progress::{self, BreakerId},
    content::World,
    effects::{self, SOUND_NEUTRAL},
    entities::Entity,
    player_block_mining,
};

#[derive(Default)]
pub(super) struct MiningProgress {
    target: Option<Target>,
    overlay: Option<BreakerId>,
    mining_ticks: u32,
}

struct Target {
    position: Pos,
    state: u32,
    fraction: f32,
}

pub(super) struct Advance {
    pub hit_sound: bool,
    pub complete: bool,
}

impl MiningProgress {
    /// A held remote pick is a source, not a temporary player hand.
    pub fn mine(
        &mut self,
        world: World<'_>,
        owner: Entity<'_>,
        actor: Entity<'_>,
        position: Pos,
        stack: &[u8],
        haste: bool,
    ) -> Option<Vec<u8>> {
        let Ok(mining) = player_block_mining::require_actor_tool() else {
            self.clear(world);
            return None;
        };
        let Some(view) = mining.inspect(world, owner, actor, position, stack) else {
            self.clear(world);
            return None;
        };
        let next = self.advance(
            world,
            position,
            view.state,
            view.speed,
            view.hardness,
            haste,
        )?;
        if next.hit_sound
            && let (Ok(cues), Some(actor)) = (effects::require(), actor.view())
        {
            cues.play_block_hit_sound(
                world,
                actor.position,
                view.state,
                SOUND_NEUTRAL,
                (view.sound_volume + 1.) / 8.,
                view.sound_pitch * 0.5,
            );
        }
        next.complete
            .then(|| mining.mine(world, owner, position, view.state, stack))
            .flatten()
    }

    pub fn active(&self) -> bool {
        self.target.is_some()
    }

    pub fn clear(&mut self, world: World<'_>) {
        if let Some(target) = self.target.take()
            && let Some(overlay) = self.overlay
            && let Ok(progress) = block_break_progress::require()
        {
            progress.set_stage(world, overlay, target.position, -1);
        }
    }

    pub fn advance(
        &mut self,
        world: World<'_>,
        position: Pos,
        state: u32,
        speed: f32,
        hardness: f32,
        ferrous_haste: bool,
    ) -> Option<Advance> {
        // The released speed gate refuses even a valid harvest tool after enough fatigue.
        if !speed.is_finite() || speed <= 1. || !hardness.is_finite() || hardness < 0. {
            self.clear(world);
            return None;
        }
        if self
            .target
            .as_ref()
            .is_some_and(|old| old.position != position || old.state != state)
        {
            self.clear(world);
        }
        let target = self.target.get_or_insert(Target {
            position,
            state,
            fraction: 0.,
        });
        let hit_sound = self.mining_ticks.is_multiple_of(4);
        self.mining_ticks = self.mining_ticks.wrapping_add(1);
        target.fraction += speed / hardness / if ferrous_haste { 8. } else { 10. };
        let complete = target.fraction >= 1.;
        if complete {
            self.clear(world);
        } else if let Ok(progress) = block_break_progress::require() {
            let overlay = *self.overlay.get_or_insert_with(|| progress.allocate());
            progress.set_stage(world, overlay, position, (10. * target.fraction) as i8);
        }
        Some(Advance {
            hit_sound,
            complete,
        })
    }
}
