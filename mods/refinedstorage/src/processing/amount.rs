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

const STEP: u64 = 1372;
const APPLY: u64 = 1371;
const BACK: u64 = 1370;

#[derive(Clone, Copy, Debug)]
pub(crate) struct AmountSlot {
    output: bool,
    index: usize,
    row: usize,
    draft: Option<Quantity>,
}

impl AmountSlot {
    pub(crate) fn new(output: bool, index: usize) -> Self {
        Self {
            output,
            index,
            row: 0,
            draft: None,
        }
    }
    pub(crate) const fn at_row(mut self, row: usize) -> Self {
        self.row = row;
        self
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
        crate::request::increment_controls(slots, controls, STEP);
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
            self.resize(&mut editor, amount)?;
            editor.encode(&mut root)?;
            if !world.compare_entity(session.site, &before, &fastnbt::to_bytes(&root).ok()?) {
                return None;
            }
        }
        crate::show_view(
            player,
            world,
            session.site,
            session.page,
            Opened::AtBlock,
            ViewMode::PatternWindow("", self.row, None),
        );
        Some(())
    }

    fn resize(self, editor: &mut Editor, amount: u64) -> Option<()> {
        let new = match self.sample(editor)? {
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
            // AlternativesScreen.confirm submits the amount, then restores every checked
            // alternative. A quantity-only edit must not discard the player's choices.
            editor.pattern.inputs[self.index] = Some(new);
        }
        Some(())
    }

    pub(crate) fn action(self, api: Runtime, ctx: &Action<'_>, session: &Session) {
        if ctx.tag == APPLY {
            let _ = self.change(api, ctx.world, &ctx.player, session, None);
            return;
        }
        if ctx.tag == BACK {
            crate::show_view(
                &ctx.player,
                ctx.world,
                session.site,
                session.page,
                Opened::AtBlock,
                ViewMode::PatternWindow("", self.row, None),
            );
            return;
        }
        let Some(step) = crate::request::increment(ctx.tag, STEP) else {
            return;
        };
        let Some((initial, limit, fluid)) = self
            .read(&session.snapshot)
            .and_then(|s| Self::units(&s, api))
        else {
            return;
        };
        let draft = Quantity(self.draft.unwrap_or(initial).step(step, fluid).0.min(limit));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fluid_storage;
    use fastnbt::Value;

    #[test]
    fn edit_only_the_chosen_ghost_amount_preserving_resource_and_alternatives()
    -> Result<(), &'static str> {
        let mut editor = Editor {
            enabled: true,
            ..Editor::default()
        };
        let item = Stack::of("minecraft:birch_log").ok_or("item")?;
        let mut marked = item.key;
        marked.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::from([("mark".into(), Value::Int(11))])),
            )])),
        );
        marked.insert("count".into(), Value::Int(1));
        let item =
            Stack::parse(&fastnbt::to_bytes(&marked).map_err(|_| "encoding")?).ok_or("marked")?;
        editor.pattern.inputs[2] = Some(Sample::Item(item.clone()));
        editor.pattern.alternatives[2] = vec!["minecraft:logs".into()];
        let fluid = fluid_storage::Resource {
            id: "create:potion".into(),
            components: Compound::from([(
                "minecraft:potion_contents".into(),
                Value::Compound(Compound::from([(
                    "potion".into(),
                    Value::String("minecraft:healing".into()),
                )])),
            )]),
        };
        editor.pattern.outputs[4] = Some(Sample::Fluid {
            resource: fluid.clone(),
            droplets: 81_000,
        });
        AmountSlot::new(false, 2)
            .resize(&mut editor, 3)
            .ok_or("resize item")?;
        AmountSlot::new(true, 4)
            .resize(&mut editor, 1)
            .ok_or("resize fluid")?;
        assert_eq!(editor.pattern.alternatives[2], ["minecraft:logs"]);
        let edited = editor.pattern.inputs[2]
            .as_ref()
            .and_then(Sample::item)
            .ok_or("edited")?;
        assert!(edited.same_item(&item));
        assert_eq!(edited.count, 3);
        assert_eq!(
            editor.pattern.outputs[4],
            Some(Sample::Fluid {
                resource: fluid,
                droplets: 1
            })
        );
        assert!(AmountSlot::new(false, 4).resize(&mut editor, 8).is_none());
        Ok(())
    }
}
