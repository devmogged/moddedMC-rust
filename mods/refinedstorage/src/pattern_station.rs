//! The two real pattern slots in the 3.2.1 Pattern Grid. Ghost samples live in the
//! editor; the input and output here are player property and survive a restart.
use crate::{
    MENU_SLOTS, OPERATIONS, Role, Runtime, SESSIONS, Session, Stack,
    autocrafting::Installed,
    blocks, craft, current_block, decorated, graph, manager, matrix_menu, processing,
    security_manager,
    settings::{self, Compound, Settings},
    special,
};
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
    interaction::PlayerWillDestroy,
    inventory_menu::{Access, Action, Control, ManagedChange},
};

pub(super) const OPEN: u64 = 1347;
const ENCODE: u64 = 1348;
const BACK: u64 = 1349;
const INPUT: usize = 11;
const OUTPUT: usize = 15;
const KEY: &str = "refinedstorage_pattern_inventory";

#[derive(Default)]
struct Stock {
    input: Option<Stack>,
    output: Option<Stack>,
}

impl Settings for Stock {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(v) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(v) = v else { return None };
        Some(Self {
            input: processing::decode_slot(v.get("input")?)?,
            output: processing::decode_slot(v.get("output")?)?,
        })
    }
    fn encode(&self, root: &mut Compound) -> Option<()> {
        root.insert(
            KEY.into(),
            Value::Compound(Compound::from([
                (
                    "input".into(),
                    processing::encode_slot(self.input.as_ref())?,
                ),
                (
                    "output".into(),
                    processing::encode_slot(self.output.as_ref())?,
                ),
            ])),
        );
        Some(())
    }
}

fn icon(id: &str, title: &str) -> Option<Vec<u8>> {
    decorated(&Stack::of(id)?, Some(title), &[], false)
}

pub(super) fn entrance(slot: usize, slots: &mut [Option<Vec<u8>>], controls: &mut Vec<Control>) {
    slots[slot] = icon("minecraft:paper", "Pattern input and output");
    controls.push(Control {
        slot: slot as u8,
        tag: OPEN,
    });
}

fn access() -> Vec<Access> {
    (0..MENU_SLOTS)
        .map(|n| {
            let physical = matches!(n, INPUT | OUTPUT);
            Access {
                take: physical,
                insert: physical,
            }
        })
        .collect()
}

pub(super) fn render(
    nbt: &[u8],
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> Option<Vec<Access>> {
    let bank = Stock::decode(&fastnbt::from_bytes(nbt).ok()?)?;
    slots[INPUT] = bank.input.map(|s| s.raw);
    slots[OUTPUT] = bank.output.map(|s| s.raw);
    slots[13] = icon("minecraft:paper", "Encode pattern");
    slots[45] = icon("minecraft:arrow", "Back to Pattern Grid");
    controls.extend([
        Control {
            slot: 13,
            tag: ENCODE,
        },
        Control {
            slot: 45,
            tag: BACK,
        },
    ]);
    Some(access())
}

pub(super) fn accepts(slot: u8, bytes: &[u8]) -> bool {
    match usize::from(slot) {
        INPUT => Stack::parse(bytes).is_some_and(|s| s.id == "refinedstorage:pattern"),
        OUTPUT => manager::read_pattern(bytes).is_some(),
        _ => false,
    }
}

pub(super) fn route(bytes: &[u8]) -> u64 {
    // Player inventory is bidirectionally connected to the input. The release
    // routes output to the player only: copying requires a direct placement.
    if accepts(INPUT as u8, bytes) {
        1 << INPUT
    } else {
        0
    }
}

fn same(a: Option<&Stack>, b: Option<&Stack>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.count == b.count && a.same_item(b),
        (None, None) => true,
        _ => false,
    }
}

/// Inserting an encoded item, not taking it out, copies its mapped recipe into the
/// ghost editor. Neither the carried item nor any external item inventory is copied.
fn copy_pattern(root: &mut Compound, record: Installed) -> Option<()> {
    let mut processing = processing::Editor::decode(root)?;
    let mut special = special::Editor::decode(root)?;
    processing.enabled = matches!(record, Installed::Processing(_));
    match record {
        Installed::Processing(p) => {
            processing.pattern = p;
            processing.selected = None;
        }
        Installed::Crafting(p) => {
            special.pattern_type = special::PatternType::Crafting;
            p.grid.encode(root)?;
        }
        Installed::Stonecutter(p) => {
            special.pattern_type = special::PatternType::Stonecutter;
            special.stonecutter_input = Some(p.input);
            special.stonecutter_output = Some(p.output);
        }
        Installed::SmithingTable(p) => {
            special.pattern_type = special::PatternType::SmithingTable;
            special.smithing = [Some(p.template), Some(p.base), Some(p.addition)];
        }
    }
    processing.encode(root)?;
    special.encode(root)
}

fn mapped(api: Runtime, world: World<'_>, root: &Compound) -> Option<Installed> {
    let processing = processing::Editor::decode(root)?;
    if processing.enabled {
        return processing
            .pattern
            .inputs
            .iter()
            .any(Option::is_some)
            .then_some(Installed::Processing(processing.pattern));
    }
    let special = special::Editor::decode(root)?;
    if special.pattern_type != special::PatternType::Crafting {
        return crate::special_pattern(api, world, &special);
    }
    let grid = craft::Pattern::decode(root)?;
    let recipe = crate::selected_matching_recipe(api.crafting, world, &grid)?;
    grid.placement(api.crafting, world, &recipe)?;
    crate::autocrafting::RecipePattern::from_live(grid, &recipe).map(Installed::Crafting)
}

pub(super) fn action(api: Runtime, ctx: &Action<'_>, session: &Session, before: &EntitySnapshot) {
    if ctx.tag == BACK {
        crate::show(&ctx.player, ctx.world, session.site, 0, session.opened);
        return;
    }
    if ctx.tag != ENCODE {
        return;
    }
    let encoded = (|| {
        let mut root = fastnbt::from_bytes::<Compound>(&before.nbt).ok()?;
        let mut bank = Stock::decode(&root)?;
        if bank.output.is_none() {
            let offered = bank.input.take()?;
            if offered.id != "refinedstorage:pattern" {
                return None;
            }
            if offered.count > 1 {
                bank.input = Some(Stack::parse(&offered.with_count(offered.count - 1)?)?);
            }
        }
        // createPatternStack constructs a fresh stack; if the output already
        // exists no additional physical blank is removed.
        bank.output = Some(Stack::parse(&mapped(api, ctx.world, &root)?.item_stack()?)?);
        bank.encode(&mut root)?;
        ctx.world
            .compare_entity(session.site, before, &fastnbt::to_bytes(&root).ok()?)
            .then_some(())
    })();
    if encoded.is_some() {
        matrix_menu::queue(&session.dimension, session.site);
    } else {
        ctx.player
            .action_bar("No pattern or valid recipe to encode");
    }
}

pub(super) fn changed(mut event: ManagedChange<'_>, api: Runtime, session: &Session) -> Option<()> {
    let _guard = OPERATIONS.try_lock().ok()?;
    let world = event.change.world;
    let uuid = format!("{:032x}", u128::from_be_bytes(event.change.player_uuid));
    if session.owner_uuid.as_deref() != Some(&uuid)
        || !security_manager::allowed_uuid(
            api,
            world,
            session.site,
            Some(&uuid),
            security_manager::Permission::Open,
        )
        || !current_block(api, world, session.site, Role::PatternGrid)
        || graph(api, world, session.site).is_err()
    {
        return None;
    }
    let before = world.entity_snapshot(session.site)?;
    if before.incarnation != session.incarnation
        || !blocks::same_view_state(api.content, session.state, before.state)
        || before.nbt != session.snapshot
    {
        matrix_menu::queue(&session.dimension, session.site);
        return None;
    }
    let mut root = fastnbt::from_bytes::<Compound>(&before.nbt).ok()?;
    let old = Stock::decode(&root)?;
    let slots: Vec<_> = event.change.slots().collect();
    let read = |n: usize| -> Option<Option<Stack>> {
        match slots.get(n)? {
            None => Some(None),
            Some(bytes) => accepts(n as u8, bytes)
                .then(|| Stack::parse(bytes))
                .flatten()
                .map(Some),
        }
    };
    let bank = Stock {
        input: read(INPUT)?,
        output: read(OUTPUT)?,
    };
    if !same(old.output.as_ref(), bank.output.as_ref())
        && let Some(item) = &bank.output
    {
        copy_pattern(&mut root, manager::read_pattern(&item.raw)?)?;
    }
    bank.encode(&mut root)?;
    let next = fastnbt::to_bytes(&root).ok()?;
    if event.commit_external(|| world.compare_entity(session.site, &before, &next)) {
        matrix_menu::queue(&session.dimension, session.site);
    }
    Some(())
}

pub(super) fn refresh(api: Runtime, world: World<'_>, dim: &str, site: Pos) {
    let Some(before) = world.entity_snapshot(site) else {
        return;
    };
    let ids: Vec<_> = if let Ok(s) = SESSIONS.lock() {
        s.iter()
            .filter(|(_, s)| {
                s.station
                    && s.dimension == dim
                    && s.site == site
                    && before.incarnation == s.incarnation
            })
            .map(|(id, _)| *id)
            .collect()
    } else {
        return;
    };
    if ids.is_empty() {
        return;
    }
    let mut slots = vec![None; MENU_SLOTS];
    let Some(access) = render(&before.nbt, &mut slots, &mut Vec::new()) else {
        return;
    };
    for id in ids {
        if api
            .managed
            .mutate(world, api.matrix_kind, id, &access, &slots, || {
                world.entity_snapshot(site).is_some_and(|now| {
                    now.incarnation == before.incarnation && now.nbt == before.nbt
                })
            })
            && let Ok(mut views) = SESSIONS.lock()
            && let Some(view) = views.get_mut(&id)
        {
            view.snapshot.clone_from(&before.nbt);
        }
    }
}

pub(super) fn drop_items(api: Runtime, ctx: &PlayerWillDestroy<'_>) {
    let Some((before, next, stock)) =
        settings::prepare::<Stock, _>(ctx.world, ctx.position, |stock| {
            (stock.input.is_some() || stock.output.is_some()).then(|| std::mem::take(stock))
        })
    else {
        return;
    };
    if !ctx.world.compare_entity(ctx.position, &before, &next) {
        return;
    }
    for (out, item) in [(false, stock.input), (true, stock.output)] {
        let Some(item) = item else {
            continue;
        };
        if api
            .stacks
            .spawn(ctx.world, ctx.position.center(), [0., 0.05, 0.], &item.raw)
            .is_none()
            && !settings::update::<Stock>(ctx.world, ctx.position, |stock| {
                let slot = if out {
                    &mut stock.output
                } else {
                    &mut stock.input
                };
                if slot.is_some() {
                    return false;
                }
                *slot = Some(item);
                true
            })
        {
            moddedmc_api::error("refinedstorage: could not return stored Pattern Grid item");
        }
    }
}

/// Content calls this before removing the original block entity. Only capture its
/// real stacks here; writing to the level while inside the removal callback can
/// re-enter native block updates.
type Released = (String, Pos, Stock);
static RELEASED: std::sync::Mutex<Vec<Released>> = std::sync::Mutex::new(Vec::new());
static HAS_RELEASED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn replaced(world: World<'_>, event: &moddedmc_api::content::ContentEvent) {
    if event.reason == moddedmc_api::content::MOVED_STATE_CHANGED {
        return;
    }
    let Some(api) = crate::RUNTIME.get().copied() else {
        return;
    };
    let Some((previous, _)) = blocks::kind(api.content, event.previous) else {
        return;
    };
    if previous.role != Role::PatternGrid
        || blocks::kind(api.content, event.state).is_some_and(|(next, _)| next.id == previous.id)
    {
        return;
    }
    let Some((dim, stock)) = (|| {
        let dim = world.dimension_id()?;
        let root: Compound = fastnbt::from_bytes(&world.block_entity(event.position)?).ok()?;
        if !matches!(root.get("id"),Some(Value::String(id)) if id==previous.id) {
            return None;
        }
        let stock = Stock::decode(&root)?;
        (stock.input.is_some() || stock.output.is_some()).then_some((dim, stock))
    })() else {
        return;
    };
    if let Ok(mut pending) = RELEASED.lock() {
        pending.push((dim.to_owned(), event.position, stock));
        HAS_RELEASED.store(true, std::sync::atomic::Ordering::Release);
    }
}

pub(super) fn tick(api: Runtime, world: World<'_>) {
    use std::sync::atomic::Ordering;
    if !HAS_RELEASED.load(Ordering::Acquire) {
        return;
    }
    let Some(dim) = world.dimension_id() else {
        return;
    };
    let due = if let Ok(mut pending) = RELEASED.lock() {
        let due: Vec<_> = pending.extract_if(.., |(name, _, _)| name == dim).collect();
        HAS_RELEASED.store(!pending.is_empty(), Ordering::Release);
        due
    } else {
        return;
    };
    for (_, pos, stock) in due {
        for item in [stock.input, stock.output].into_iter().flatten() {
            if api
                .stacks
                .spawn(world, pos.center(), [0., 0.05, 0.], &item.raw)
                .is_none()
            {
                moddedmc_api::error(
                    "refinedstorage: native item spawn declined the removed Pattern Grid's contents",
                );
            }
        }
    }
}
