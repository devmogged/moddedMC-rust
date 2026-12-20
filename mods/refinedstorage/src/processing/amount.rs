//! The released Processing Grid's per-resource amount editor. This is a recipe
//! sample, not a withdrawal, reservation, or a mutation of the carried stack.
use super::{Compound, Editor, Sample};
use crate::{
    Opened, Runtime, Session, Stack, ViewMode, decorated, graph, grid_search, request::Quantity,
};
use moddedmc_api::{
    Player,
    content::World,
    inventory_menu::{Action, Control},
};

const STEPS: [(u8, i64); 6] = [(0, -64), (1, -10), (2, -1), (6, 1), (7, 10), (8, 64)];
const STEP: u64 = 1372;
const APPLY: u64 = 1371;
const BACK: u64 = 1370;

#[derive(Clone, Copy, Debug)]
pub(crate) struct AmountSlot {
    output: bool,
    index: usize,
    draft: Option<Quantity>,
}

impl AmountSlot {
    pub(crate) fn new(output: bool, index: usize) -> Self {
        Self {
            output,
            index,
            draft: None,
        }
    }
    fn sample(self, editor: &Editor) -> Option<&Sample> {
        if !editor.enabled {
            return None;
        }
        (if self.output {
            &editor.pattern.outputs
        } else {
            &editor.pattern.inputs
        })
        .get(self.index)?
        .as_ref()
    }

    fn read(self, raw: &[u8]) -> Option<Sample> {
        self.sample(&Editor::decode(&fastnbt::from_bytes(raw).ok()?)?)
            .cloned()
    }

    pub(crate) fn populated(self, raw: &[u8]) -> bool {
        self.read(raw).is_some()
    }

    fn units(sample: &Sample, api: Runtime) -> Option<(Quantity, u64, bool)> {
        match sample {
            Sample::Item(item) => Some((
                Quantity(u64::from(item.count)),
                u64::from(api.stacks.info(&item.raw)?.max_count),
                false,
            )),
            Sample::Fluid { droplets, .. } => Some((
                Quantity(*droplets),
                64 * super::DROPLETS_PER_MB * crate::fluid_storage::BUCKET,
                true,
            )),
        }
    }

    pub(crate) fn render(
        self,
        api: Runtime,
        raw: &[u8],
        slots: &mut [Option<Vec<u8>>],
        controls: &mut Vec<Control>,
    ) -> Option<(String, String)> {
        let sample = self.read(raw)?;
        let (initial, limit, fluid) = Self::units(&sample, api)?;
        let amount = self.draft.unwrap_or(initial);
        if amount.0 > limit {
            return None;
        }
        slots[4] = Some(sample.icon(api)?.raw);
        for (n, (slot, step)) in STEPS.iter().enumerate() {
            let id = if *step < 0 {
                "minecraft:red_stained_glass_pane"
            } else {
                "minecraft:lime_stained_glass_pane"
            };
            slots[usize::from(*slot)] =
                decorated(&Stack::of(id)?, Some(&format!("{step:+}")), &[], false);
            controls.push(Control {
                slot: *slot,
                tag: STEP + n as u64,
            });
        }
        for (slot, tag, id, label) in [
            (45, BACK, "minecraft:arrow", "Back"),
            (49, APPLY, "minecraft:lime_dye", "Set amount"),
        ] {
            slots[usize::from(slot)] = decorated(&Stack::of(id)?, Some(label), &[], false);
            controls.push(Control { slot, tag });
        }
        Some((
            format!(
                "Configure {} {}",
                if self.output { "output" } else { "input" },
                self.index + 1
            ),
            amount.input(fluid),
        ))
    }

    pub(crate) fn submit(
        self,
        api: Runtime,
        world: World<'_>,
        player: &Player<'_>,
        session: &Session,
        text: &str,
    ) {
        let _ = self.change(api, world, player, session, Some(text));
    }

    fn change(
        self,
        api: Runtime,
        world: World<'_>,
        player: &Player<'_>,
        session: &Session,
        text: Option<&str>,
    ) -> Option<()> {
        let before = grid_search::current(api, world, player, session)?;
        graph(api, world, session.site).ok()?;
        let mut root: Compound = fastnbt::from_bytes(&before.nbt).ok()?;
        let mut editor = Editor::decode(&root)?;
        let sample = self.sample(&editor)?;
        let (initial, limit, fluid) = Self::units(sample, api)?;
        let draft = self.draft.unwrap_or(initial);
        let typed = match text {
            Some(t) if t != draft.input(fluid) => Quantity::parse(t, fluid)?,
            _ => draft,
        };
        let amount = typed.0.min(limit);
        if amount != initial.0 {
            let new = match sample {
                Sample::Item(item) => Sample::Item(Stack::parse(
                    &item.with_count(u32::try_from(amount).ok()?)?,
                )?),
                Sample::Fluid { resource, .. } => Sample::Fluid {
                    resource: resource.clone(),
                    droplets: amount,
                },
            };
            if self.output {
                editor.pattern.outputs[self.index] = Some(new);
            } else {
                // The release calls ProcessingMatrixInputResourceContainer.setSilently here.
                editor.pattern.inputs[self.index] = Some(new);
                editor.pattern.alternatives[self.index].clear();
            }
            editor.encode(&mut root)?;
            if !world.compare_entity(session.site, &before, &fastnbt::to_bytes(&root).ok()?) {
                return None;
            }
        }
        crate::show(player, world, session.site, session.page, Opened::AtBlock);
        Some(())
    }

    pub(crate) fn action(self, api: Runtime, ctx: &Action<'_>, session: &Session) {
        if ctx.tag == APPLY {
            let _ = self.change(api, ctx.world, &ctx.player, session, None);
            return;
        }
        if ctx.tag == BACK {
            crate::show(
                &ctx.player,
                ctx.world,
                session.site,
                session.page,
                Opened::AtBlock,
            );
            return;
        }
        let Some((_, step)) = ctx
            .tag
            .checked_sub(STEP)
            .and_then(|n| usize::try_from(n).ok())
            .and_then(|n| STEPS.get(n))
        else {
            return;
        };
        let Some((initial, limit, fluid)) = self
            .read(&session.snapshot)
            .and_then(|s| Self::units(&s, api))
        else {
            return;
        };
        let draft = Quantity(
            self.draft
                .unwrap_or(initial)
                .step(*step, fluid)
                .0
                .min(limit),
        );
        crate::show_view(
            &ctx.player,
            ctx.world,
            session.site,
            session.page,
            Opened::AtBlock,
            ViewMode::ProcessingAmount(Self {
                draft: Some(draft),
                ..self
            }),
        );
    }
}
