//! Bind the whole rolled Block Spout outcome before touching the live tank.
use super::block_spout::{Completed, Random};
use moddedmc_api::{
    Pos, abi,
    content::{BlockUpdate, EntitySnapshot, UNLOADED_STATE, UPDATE_ALL, World},
    multi_entity_cas::{CellOutput, Participant},
};
use std::sync::Arc;

pub(super) struct WorkCell {
    pub position: Pos,
    pub expected: u32,
    pub replacement: u32,
}

impl WorkCell {
    pub fn is_retained(&self) -> bool {
        self.expected == self.replacement
    }

    pub fn update(&self) -> Option<BlockUpdate> {
        (!self.is_retained()).then_some(BlockUpdate {
            position: self.position,
            state: self.replacement,
            flags: UPDATE_ALL,
        })
    }
}

pub(super) struct Byproduct {
    pub stack: Arc<[u8]>,
    pub position: [f64; 3],
    pub motion: [f64; 3],
}

pub(super) struct Completion {
    pub work: WorkCell,
    pub drops: Vec<Byproduct>,
}

impl Completion {
    pub fn settle_retained(
        &self,
        output: CellOutput,
        world: World<'_>,
        machine: Pos,
        snapshot: &EntitySnapshot,
        replacement: &[u8],
    ) -> bool {
        if !self.work.is_retained() {
            return false;
        }
        let stacks = self
            .drops
            .iter()
            .map(|drop| drop.stack.as_ref())
            .collect::<Vec<_>>();
        // The journal gives the output batch a common motion. Preserve the
        // first rolled motion and publish every exact stack in that decision.
        let (position, motion) = self
            .drops
            .first()
            .map_or(([0.0; 3], [0.0; 3]), |drop| (drop.position, drop.motion));
        output.compare(
            world,
            &[Participant {
                position: machine,
                expected: snapshot,
                replacement,
            }],
            &stacks,
            position,
            motion,
        )
    }

    /// Resolve an explicit block result or an intentional air result. An
    /// unregistered result is not air. Do not advance RNG on refused plans.
    pub fn prepare(
        position: Pos,
        expected: u32,
        rolled: Completed,
        state: impl FnOnce(Option<&str>) -> Option<u32>,
        random: &mut Random,
    ) -> Option<Self> {
        if expected == UNLOADED_STATE
            || rolled.drops.len() > abi::MAX_BLOCK_BREAK_DROPS
            || rolled.drops.iter().any(|stack| stack.is_empty())
        {
            return None;
        }
        let replacement = state(rolled.block.as_deref())?;
        if replacement == UNLOADED_STATE {
            return None;
        }
        let drops_at = [
            f64::from(position.x) + 0.5,
            f64::from(position.y) + 0.5,
            f64::from(position.z) + 0.5,
        ];
        let drops = rolled
            .drops
            .into_iter()
            .map(|stack| Byproduct {
                stack,
                position: drops_at,
                motion: [
                    f64::from(random.next_float()) * 0.1 - 0.05,
                    0.1,
                    f64::from(random.next_float()) * 0.1 - 0.05,
                ],
            })
            .collect();
        Some(Self {
            work: WorkCell {
                position,
                expected,
                replacement,
            },
            drops,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Pos = Pos { x: 8, y: 63, z: -4 };

    fn outcome(block: Option<&str>, drops: Vec<Arc<[u8]>>) -> Completed {
        Completed {
            block: block.map(str::to_owned),
            drops,
            fluid_consumed_mb: 500,
        }
    }

    #[test]
    fn an_unregistered_block_result_never_means_air_or_rolls_drops() {
        let mut random = Random::new(41);
        let mut undisturbed = Random::new(41);
        let plan = Completion::prepare(
            WORK,
            6,
            outcome(Some("cmr:unregistered"), vec![Arc::from(&b"stack"[..])]),
            |result| {
                assert_eq!(result, Some("cmr:unregistered"));
                None
            },
            &mut random,
        );
        assert!(plan.is_none());
        assert_eq!(random.next_float(), undisturbed.next_float());
    }

    #[test]
    fn air_and_equal_state_are_explicit_distinct_outcomes() {
        let mut random = Random::new(41);
        let air = Completion::prepare(
            WORK,
            6,
            outcome(None, vec![]),
            |result| {
                assert!(result.is_none());
                Some(0)
            },
            &mut random,
        )
        .unwrap();
        assert_eq!(air.work.update().unwrap().state, 0);
        let unchanged = Completion::prepare(
            WORK,
            6,
            outcome(Some("minecraft:dirt"), vec![Arc::from(&b"stack"[..])]),
            |_| Some(6),
            &mut random,
        )
        .unwrap();
        assert_eq!(unchanged.work.expected, 6);
        assert!(unchanged.work.update().is_none());
        assert_eq!(unchanged.drops.len(), 1);
    }

    #[test]
    fn byproducts_keep_payload_order_position_and_independent_motion() {
        let first: Arc<[u8]> = Arc::from(&b"first-marked-stack"[..]);
        let second: Arc<[u8]> = Arc::from(&b"second-marked-stack"[..]);
        let plan = Completion::prepare(
            WORK,
            6,
            outcome(
                Some("minecraft:grass_block"),
                vec![first.clone(), second.clone()],
            ),
            |_| Some(11),
            &mut Random::new(41),
        )
        .unwrap();
        assert_eq!(plan.work.expected, 6);
        assert_eq!(plan.work.update().unwrap().state, 11);
        assert_eq!(plan.drops[0].stack, first);
        assert_eq!(plan.drops[1].stack, second);
        assert_eq!(plan.drops[0].position, [8.5, 63.5, -3.5]);
        assert_eq!(plan.drops[1].position, plan.drops[0].position);
        assert_eq!(plan.drops[0].motion[1], 0.1);
        assert_ne!(plan.drops[0].motion, plan.drops[1].motion);
    }

    #[test]
    fn missing_cells_and_unbounded_or_empty_outputs_refuse_the_whole_plan() {
        let empty: Arc<[u8]> = Arc::from(&[][..]);
        let stack: Arc<[u8]> = Arc::from(&b"stack"[..]);
        for (state, output) in [
            (UNLOADED_STATE, vec![]),
            (6, vec![stack.clone(), empty]),
            (6, vec![stack; abi::MAX_BLOCK_BREAK_DROPS + 1]),
        ] {
            assert!(
                Completion::prepare(
                    WORK,
                    state,
                    outcome(None, output),
                    |_| panic!("refused result must not resolve or stage a mutation"),
                    &mut Random::new(41),
                )
                .is_none()
            );
        }
    }
}
