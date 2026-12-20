//! Refined 3.2.1: a provider's signed priority orders competing patterns at request time.
//! It does not rewrite existing tasks or change which physical machine accepts their orders.
use crate::{
    Opened, Runtime, Session, Stack, ViewMode, autocrafting::Autocrafter, decorated, grid_search,
};
use moddedmc_api::{
    Player, Pos,
    content::World,
    inventory_menu::{Action, Control},
};

pub(super) const OPEN: u64 = 971;
const STEP: u64 = 2700;
const STEPS: [(u8, i32); 6] = [(0, 1), (1, 5), (2, 10), (9, -1), (10, -5), (11, -10)];
const APPLY: u64 = 2720;
const RESET: u64 = 2721;
const BACK: u64 = 2722;

/// PatternRepositoryImpl.getByOutput streams the Java PriorityQueue backing array;
/// it does not poll the queue into a fully sorted list. Preserve its strict upward sift.
pub(super) fn ordered(priorities: &[i32], candidates: impl Iterator<Item = usize>) -> Vec<usize> {
    let mut heap = Vec::new();
    for candidate in candidates {
        let mut at = heap.len();
        heap.push(candidate);
        while at > 0 {
            let parent = (at - 1) / 2;
            if priorities[heap[parent]] >= priorities[candidate] {
                break;
            }
            heap[at] = heap[parent];
            at = parent;
        }
        heap[at] = candidate;
    }
    heap
}

#[derive(Clone, Copy)]
pub(super) struct Edit {
    original: i32,
    pub(super) draft: i32,
}

fn control(
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
    slot: u8,
    tag: u64,
    item: &str,
    label: &str,
) {
    slots[usize::from(slot)] =
        Stack::of(item).and_then(|stack| decorated(&stack, Some(label), &[], false));
    controls.push(Control { slot, tag });
}

pub(super) fn side_button(
    priority: i32,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) {
    control(
        slots,
        controls,
        49,
        OPEN,
        "minecraft:comparator",
        &format!("Pattern priority: {priority}"),
    );
}

impl Edit {
    pub(super) fn read(raw: &[u8]) -> Option<Self> {
        let original = Autocrafter::decode(&fastnbt::from_bytes(raw).ok()?)?.priority;
        Some(Self {
            original,
            draft: original,
        })
    }
    pub(super) fn current(self, raw: &[u8]) -> bool {
        Self::read(raw).is_some_and(|other| self.original == other.original)
    }
    pub(super) fn show(self, player: &Player<'_>, world: World<'_>, site: Pos) {
        crate::show_view(
            player,
            world,
            site,
            0,
            Opened::AtBlock,
            ViewMode::ProviderPriority(self),
        );
    }
    pub(super) fn render(self, slots: &mut [Option<Vec<u8>>], controls: &mut Vec<Control>) {
        for &(slot, amount) in &STEPS {
            let icon = if amount > 0 {
                "minecraft:lime_stained_glass_pane"
            } else {
                "minecraft:red_stained_glass_pane"
            };
            control(
                slots,
                controls,
                slot,
                STEP + u64::from(slot),
                icon,
                &format!("{amount:+}"),
            );
        }
        control(slots, controls, 45, BACK, "minecraft:arrow", "Back");
        control(
            slots,
            controls,
            47,
            RESET,
            "minecraft:gray_dye",
            "Reset to zero",
        );
        control(
            slots,
            controls,
            49,
            APPLY,
            "minecraft:lime_dye",
            &format!("Set priority: {}", self.draft),
        );
    }
    pub(super) fn commit(
        self,
        api: Runtime,
        world: World<'_>,
        player: &Player<'_>,
        session: &Session,
        value: i32,
    ) {
        let Some(before) = grid_search::current(api, world, player, session) else {
            return;
        };
        let Ok(mut root) = fastnbt::from_bytes(&before.nbt) else {
            return;
        };
        let Some(mut state) = Autocrafter::decode(&root) else {
            return;
        };
        if state.priority != self.original {
            return;
        }
        if state.priority != value {
            state.priority = value;
            if state.encode(&mut root).is_none() {
                return;
            }
            let Ok(after) = fastnbt::to_bytes(&root) else {
                return;
            };
            if !world.compare_entity(session.site, &before, &after) {
                return;
            }
        }
        crate::show(player, world, session.site, 0, Opened::AtBlock);
    }
    pub(super) fn action(mut self, api: Runtime, ctx: &Action<'_>, session: &Session) {
        match ctx.tag {
            APPLY => {
                self.commit(api, ctx.world, &ctx.player, session, self.draft);
                return;
            }
            BACK => {
                crate::show(&ctx.player, ctx.world, session.site, 0, Opened::AtBlock);
                return;
            }
            RESET => self.draft = 0,
            tag => {
                let Some(&(_, step)) = STEPS
                    .iter()
                    .find(|(slot, _)| tag == STEP + u64::from(*slot))
                else {
                    return;
                };
                // IntegerAmountOperations adds as a Java int before clamping to the full i32 range.
                self.draft = self.draft.wrapping_add(step);
            }
        }
        self.show(&ctx.player, ctx.world, session.site);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn candidate_iteration_matches_release_heap_including_ties() {
        assert_eq!(ordered(&[0; 4], 0..4), [0, 1, 2, 3]);
        assert_eq!(
            ordered(&[i32::MIN, 10, 2, i32::MAX, 7], 0..5),
            [3, 1, 2, 0, 4]
        );
        assert_eq!(
            ordered(&[-9, 10, 2, 6, -2], [0, 2, 4].into_iter()),
            [2, 0, 4]
        );
    }
}
