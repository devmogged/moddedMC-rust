//! Factory Gauge monitoring, ingredient requests and restocking (Create 6.0.10).
use crate::{
    CONTENT, DIRECTIONS, STACKS, StateIds,
    belt_inventory::{count, with_count},
    belt_tunnel::{read, shift},
    filtering::{Compound, compound, same_item},
    logistics_network::{self as network, Frequency, Promises},
    logistics_packager as packager,
    logistics_stock::{self as stock, Entries, Entry, Order},
    processing_recipes::item_id,
};
mod connection_visual;
mod crafting;
mod relocation;
mod visual;
use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Menu, MenuButton, Player, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox,
        State, World,
    },
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

pub(crate) const ID: &str = "create:factory_gauge";
const SLOTS: [&str; 4] = ["top_left", "top_right", "bottom_left", "bottom_right"];
const REQUEST_INTERVAL: i32 = 100;
const PREFIX: &str = "create:factory/";
static STATES: OnceLock<HashMap<u32, GaugeState>> = OnceLock::new();
type Loaded = HashMap<usize, HashSet<Pos>>;
static LOADED: LazyLock<Mutex<Loaded>> = LazyLock::new(Mutex::default);
type PlacementHits = HashMap<(usize, i32), (Pos, [f32; 3], u64)>;
static PLACEMENT_HITS: LazyLock<Mutex<PlacementHits>> = LazyLock::new(Mutex::default);

#[derive(Clone, Copy)]
struct GaugeState {
    face: u8,
    facing: u8,
    powered: bool,
    wet: bool,
}
impl GaugeState {
    fn variants() -> Vec<Self> {
        let mut out = Vec::with_capacity(48);
        for face in 0..3 {
            for facing in 2..6 {
                for powered in [false, true] {
                    for wet in [false, true] {
                        out.push(Self {
                            face,
                            facing,
                            powered,
                            wet,
                        });
                    }
                }
            }
        }
        out
    }
    fn properties(self) -> String {
        format!(
            "face={},facing={},powered={},waterlogged={}",
            ["floor", "ceiling", "wall"][usize::from(self.face)],
            DIRECTIONS[usize::from(self.facing)],
            self.powered,
            self.wet
        )
    }
    fn id(self) -> Option<u32> {
        CONTENT
            .get()?
            .state(&format!("{ID}[{}]", self.properties()))
    }
    fn outward(self) -> u8 {
        match self.face {
            0 => 1,
            1 => 0,
            _ => self.facing,
        }
    }
    fn angles(self) -> (i16, i16) {
        let x = [0, 180, 90][usize::from(self.face)];
        // Catnip AngleHelper.horizontalAngle negates toYRot on the X axis.
        // Confirmed against the Ponder jar bundled in Create 6.0.10.
        let y = [0, 0, 180, 0, -90, 90][usize::from(self.facing)]
            + if self.face == 1 { 180 } else { 0 };
        (x, y)
    }
    fn shape(self) -> ShapeBox {
        let (min, max) = match self.outward() {
            0 => ([0, 14, 0], [16, 16, 16]),
            1 => ([0, 0, 0], [16, 2, 16]),
            2 => ([0, 0, 14], [16, 16, 16]),
            3 => ([0, 0, 0], [16, 16, 2]),
            4 => ([14, 0, 0], [16, 16, 16]),
            _ => ([0, 0, 0], [2, 16, 16]),
        };
        ShapeBox { min, max }
    }
    fn slot(self, hit: [f32; 3]) -> usize {
        let (x, y) = self.angles();
        let rotate = |p: [f32; 3], axis: usize, angle: i16| {
            let (sin, cos) = f32::from(angle).to_radians().sin_cos();
            let (a, b) = if axis == 0 { (1, 2) } else { (2, 0) };
            let mut v = p;
            v[a] = (p[a] - 0.5) * cos - (p[b] - 0.5) * sin + 0.5;
            v[b] = (p[a] - 0.5) * sin + (p[b] - 0.5) * cos + 0.5;
            v
        };
        (0..4)
            .min_by(|&a, &b| {
                let distance = |slot| {
                    let p = [
                        if slot % 2 == 0 { 0.75 } else { 0.25 },
                        0.,
                        if slot < 2 { 0.75 } else { 0.25 },
                    ];
                    let p = rotate(rotate(rotate(p, 1, 180), 0, x), 1, y);
                    p.iter().zip(hit).map(|(a, b)| (a - b).powi(2)).sum::<f32>()
                };
                distance(a).total_cmp(&distance(b))
            })
            .unwrap_or(2)
    }
}
fn state(id: u32) -> Option<GaugeState> {
    STATES.get()?.get(&id).copied()
}
pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let variants: Vec<_> = GaugeState::variants()
        .into_iter()
        .map(|s| (s, s.properties(), [s.shape()]))
        .collect();
    let states: Vec<_> = variants
        .iter()
        .map(|(_, p, shape)| {
            State {
                properties: p,
                physical: "minecraft:iron_block",
                model: "",
                // Particle-only released base; occupied slots are projected
                // independently from their persisted panel data.
                rotating_model: "create:block/factory_gauge/block",
                x: 0,
                y: 0,
                orientation: [0., 0., 0., 1.],
                shape,
            }
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Factory Gauge",
            entity: "create:factory_panel",
            item_model: "create:item/factory_gauge",
            states: &states,
        },
        Some(crate::placed_state),
    )?;
    content.set_block_material(
        registry,
        ID,
        &BlockMaterial {
            template: "minecraft:iron_block",
            hardness: None,
            map_color: None,
        },
    )?;
    Ok(())
}
pub(crate) fn add_states(content: Content, ids: &mut StateIds) {
    let mut map = HashMap::new();
    for s in GaugeState::variants() {
        ids.add(content, ID, &s.properties(), None);
        if let Some(id) = s.id() {
            map.insert(id, s);
        }
    }
    let _ = STATES.set(map);
}
pub(crate) fn place(args: &Placement<'_>) -> Option<u32> {
    let mut s = state(args.state)?;
    let look = crate::nearest_looking_direction(args.yaw, 0.);
    // Pumpkin's placement context points from the destination back to its support,
    // unlike the clicked face carried by UseOnBlock.
    let outward = args.face ^ 1;
    s.face = match outward {
        0 => 1,
        1 => 0,
        _ => 2,
    };
    s.facing = if s.face == 2 {
        outward
    } else if s.face == 0 {
        look
    } else {
        look ^ 1
    };
    s.wet = crate::states()?.wet(read(args.world, args.position));
    s.powered = false;
    s.id()
}
pub(crate) fn use_item_on(ctx: &UseOnBlock<'_>) -> Option<UseResult> {
    if ctx.item == crate::WRENCH && ctx.sneaking && state(read(ctx.world, ctx.position)).is_some() {
        return Some(remove_clicked_panel(ctx));
    }
    if ctx.item != ID {
        return None;
    }
    let item = fastnbt::from_bytes::<Value>(&ctx.stack.read()?).ok()?;
    let Some(freq) = stock::tuned_frequency(&item) else {
        ctx.action_bar("Tune factory gauge on a stock link first");
        return Some(UseResult::Fail);
    };
    if let Some(player) = ctx.player {
        if !network::may_interact(ctx.world, freq, player) {
            return Some(UseResult::Fail);
        }
        let destination = shift(ctx.position, ctx.face);
        let local = [
            ctx.hit[0] + (ctx.position.x - destination.x) as f32,
            ctx.hit[1] + (ctx.position.y - destination.y) as f32,
            ctx.hit[2] + (ctx.position.z - destination.z) as f32,
        ];
        let now = moddedmc_api::tick_count();
        let mut hits = PLACEMENT_HITS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        hits.retain(|_, (_, _, time)| now.saturating_sub(*time) < 20);
        hits.insert((ctx.world.id(), player.id()), (destination, local, now));
    }
    None
}
fn snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, GaugeState, Compound)> {
    let before = world.entity_snapshot(pos)?;
    let s = state(before.state)?;
    let fields = fastnbt::from_bytes(&before.nbt).ok()?;
    Some((before, s, fields))
}
fn save(world: World<'_>, pos: Pos, before: &EntitySnapshot, fields: &Compound) -> bool {
    fastnbt::to_bytes(fields)
        .is_ok_and(|b| b.len() <= 60_000 && world.compare_entity(pos, before, &b))
}
fn slot_fields(fields: &Compound, slot: usize) -> Option<Compound> {
    compound(fields.get(SLOTS[slot])?).cloned()
}
fn put(fields: &mut Compound, slot: usize, panel: Compound) {
    fields.insert(SLOTS[slot].into(), Value::Compound(panel));
}
fn integer(fields: &Compound, key: &str, default: i32) -> i32 {
    match fields.get(key) {
        Some(Value::Int(n)) => *n,
        _ => default,
    }
}
fn boolean(fields: &Compound, key: &str) -> bool {
    matches!(fields.get(key), Some(Value::Byte(1)))
}
fn string<'a>(fields: &'a Compound, key: &str) -> &'a str {
    match fields.get(key) {
        Some(Value::String(s)) => s,
        _ => "",
    }
}
fn flag(fields: &mut Compound, key: &str, v: bool) {
    fields.insert(key.into(), Value::Byte(i8::from(v)));
}
fn number(fields: &mut Compound, key: &str, v: i32) {
    fields.insert(key.into(), Value::Int(v));
}
fn filter(panel: &Compound) -> Option<&Value> {
    panel
        .get("Filter")
        .filter(|i| item_id(i).is_some_and(|id| id != "minecraft:air"))
}
fn newly_satisfied(was_satisfied: bool, panel: &Compound) -> bool {
    !was_satisfied
        && boolean(panel, "Satisfied")
        && integer(panel, "FilterAmount", 0) > 0
        && filter(panel).is_some()
}

fn play_confirmation(world: World<'_>, pos: Pos) {
    if let Some(effects) = crate::EFFECTS.get() {
        let at = [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5);
        let category = moddedmc_api::effects::SOUND_PLAYERS;
        // AllSoundEvents wraps the note-block bell at volume 0.5 and pitch 0.8.
        effects.play_sound(
            world,
            at,
            "create:confirm",
            category,
            0.075 * 0.5,
            1.0 * 0.8,
        );
        effects.play_sound(
            world,
            at,
            "create:confirm_2",
            category,
            0.125 * 0.5,
            0.575 * 0.8,
        );
    }
}
fn new_panel(freq: Frequency) -> Compound {
    let mut fields = Compound::new();
    stock::set_freq(&mut fields, freq);
    number(&mut fields, "FilterAmount", 0);
    number(&mut fields, "RecipeOutput", 1);
    number(&mut fields, "PromiseClearingInterval", -1);
    fields
}
pub(crate) fn player_placed(
    world: World<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    pos: Pos,
) {
    let Some((before, s, mut fields)) = snapshot(world, pos) else {
        return;
    };
    if SLOTS.iter().any(|s| fields.contains_key(*s)) {
        return;
    }
    let Some(freq) = stock::frequency(&fields) else {
        return;
    };
    let hit = PLACEMENT_HITS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(world.id(), player.id()))
        .filter(|(p, _, time)| *p == pos && moddedmc_api::tick_count().saturating_sub(*time) < 20)
        .map(|(_, hit, _)| hit);
    put(
        &mut fields,
        hit.map_or(2, |hit| s.slot(hit)),
        new_panel(freq),
    );
    fields.remove("Freq");
    let _ = save(world, pos, &before, &fields);
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PanelPosition {
    pos: IntArray,
    slot: String,
}
impl PanelPosition {
    fn new(pos: Pos, slot: usize) -> Self {
        Self {
            pos: IntArray::new(vec![pos.x, pos.y, pos.z]),
            slot: SLOTS[slot].into(),
        }
    }
    fn location(&self) -> Option<(Pos, usize)> {
        let [x, y, z] = <&[i32; 3]>::try_from(&self.pos[..]).ok()?;
        Some((
            Pos {
                x: *x,
                y: *y,
                z: *z,
            },
            SLOTS.iter().position(|s| *s == self.slot)?,
        ))
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Connection {
    position: PanelPosition,
    amount: i32,
    arrow_bending: i32,
}
type SupportIndex = HashMap<(usize, Pos), Vec<PanelPosition>>;
static SUPPORTS: LazyLock<Mutex<SupportIndex>> = LazyLock::new(Mutex::default);

#[derive(Clone, Copy)]
enum SupportState {
    Redstone(crate::redstone_link::LinkState),
    Display(crate::display_link::Link),
}
impl SupportState {
    fn facing(self) -> u8 {
        match self {
            Self::Redstone(link) => link.facing,
            Self::Display(link) => link.facing,
        }
    }
    fn is_display(self) -> bool {
        matches!(self, Self::Display(_))
    }
}
fn support_state(raw: u32) -> Option<SupportState> {
    let states = crate::states()?;
    states
        .links
        .get(&raw)
        .copied()
        .map(SupportState::Redstone)
        .or_else(|| {
            states
                .display_links
                .get(&raw)
                .copied()
                .map(SupportState::Display)
        })
}
fn index_support(world: World<'_>, pos: Pos, panels: Vec<PanelPosition>) {
    SUPPORTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert((world.id(), pos), panels);
}
fn support_panels(world: World<'_>, pos: Pos) -> Option<Vec<PanelPosition>> {
    let fields = fastnbt::from_bytes::<Compound>(&world.entity(pos)?).ok()?;
    list(&fields, "LinkedGauges")
}

fn reconcile_support_links(world: World<'_>, pos: Pos) {
    let Some(before) = world.entity_snapshot(pos) else {
        return;
    };
    if support_state(before.state).is_none() {
        return;
    }
    let Ok(mut fields) = fastnbt::from_bytes::<Compound>(&before.nbt) else {
        return;
    };
    let Some(mut panels) = list::<PanelPosition>(&fields, "LinkedGauges") else {
        return;
    };
    let old = panels.clone();
    panels.retain(|panel| {
        let Some((gauge_pos, slot)) = panel.location() else {
            return false;
        };
        if read(world, gauge_pos) == content::UNLOADED_STATE {
            return true;
        }
        snapshot(world, gauge_pos)
            .and_then(|(_, _, gauge)| slot_fields(&gauge, slot))
            .is_some_and(|gauge| {
                list::<Connection>(&gauge, "TargetedByLinks").is_some_and(|links| {
                    links.iter().any(|link| {
                        link.position
                            .location()
                            .is_some_and(|(support, _)| support == pos)
                    })
                })
            })
    });
    if old != panels
        && (!put_list(&mut fields, "LinkedGauges", &panels) || !save(world, pos, &before, &fields))
    {
        return;
    }
    if panels.is_empty() {
        SUPPORTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(world.id(), pos));
    } else {
        index_support(world, pos, panels);
    }
}

/// Ordered read-only projection of FactoryPanelSupportBehaviour.getLinkedPanels.
/// The display source consumes this without editing factory or network state.
pub(crate) struct GaugeStatus {
    pub(crate) position: Pos,
    pub(crate) slot: usize,
    pub(crate) filter: Option<Value>,
    pub(crate) level: i32,
    pub(crate) promised: i32,
    pub(crate) demand: i32,
    pub(crate) satisfied: bool,
    pub(crate) color: u32,
}

pub(crate) fn linked_gauge_status(world: World<'_>, pos: Pos) -> Vec<GaugeStatus> {
    if !support_state(read(world, pos)).is_some_and(SupportState::is_display) {
        return Vec::new();
    }
    support_panels(world, pos)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|target| {
            let (position, slot) = target.location()?;
            let (_, _, fields) = snapshot(world, position)?;
            let panel = slot_fields(&fields, slot)?;
            // A replaced panel at the same coordinates is not the old connection.
            if !list::<Connection>(&panel, "TargetedByLinks")?
                .iter()
                .any(|c| c.position.location().is_some_and(|(p, _)| p == pos))
            {
                return None;
            }
            let item = filter(&panel).cloned();
            let amount = integer(&panel, "FilterAmount", 0).max(0);
            let demand = amount.saturating_mul(if boolean(&panel, "UpTo") {
                1
            } else {
                item.as_ref().and_then(max_count).unwrap_or(1)
            });
            Some(GaugeStatus {
                position,
                slot,
                filter: item,
                level: integer(&panel, "LastLevel", 0),
                promised: integer(&panel, "LastPromised", 0),
                demand,
                satisfied: boolean(&panel, "Satisfied"),
                color: ingredient_status_color(&panel, boolean(&fields, "Restocker")),
            })
        })
        .collect()
}

fn ingredient_status_color(panel: &Compound, restocker: bool) -> u32 {
    let missing_address = (restocker
        || list::<Connection>(panel, "TargetedBy").is_some_and(|c| !c.is_empty()))
        && string(panel, "RecipeAddress").trim().is_empty();
    if integer(panel, "FilterAmount", 0) == 0
        || missing_address
        || boolean(panel, "RedstonePowered")
    {
        0x888898
    } else if boolean(panel, "Waiting") {
        0x5B3B3B
    } else if boolean(panel, "Satisfied") {
        0x9EFF7F
    } else if boolean(panel, "PromisedSatisfied") {
        0x22AFAF
    } else {
        0x3D6EBD
    }
}
pub(crate) fn support_tracked(world: World<'_>, pos: Pos) -> bool {
    SUPPORTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(&(world.id(), pos))
}
/// A missing chunk preserves the previously transmitted value, as in
/// FactoryPanelSupportBehaviour.shouldBePoweredTristate.
pub(crate) fn support_power(world: World<'_>, pos: Pos) -> Option<i32> {
    let panels = SUPPORTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&(world.id(), pos))
        .cloned()
        .unwrap_or_default();
    for panel in panels {
        let Some((p, slot)) = panel.location() else {
            continue;
        };
        if read(world, p) == content::UNLOADED_STATE {
            return None;
        }
        if let Some((_, _, fields)) = snapshot(world, p)
            && let Some(fields) = slot_fields(&fields, slot)
            && boolean(&fields, "Satisfied")
            && integer(&fields, "FilterAmount", 0) != 0
        {
            return Some(15);
        }
    }
    Some(0)
}
fn update_support(world: World<'_>, pos: Pos, panel: &PanelPosition, add: bool) -> bool {
    let Some(before) = world.entity_snapshot(pos) else {
        return false;
    };
    if support_state(before.state).is_none() {
        return false;
    }
    let Ok(mut fields) = fastnbt::from_bytes::<Compound>(&before.nbt) else {
        return false;
    };
    let Some(mut panels) = list::<PanelPosition>(&fields, "LinkedGauges") else {
        return false;
    };
    if add {
        if !panels.contains(panel) {
            panels.push(panel.clone());
        }
    } else {
        panels.retain(|p| p != panel);
    }
    if !put_list(&mut fields, "LinkedGauges", &panels) || !save(world, pos, &before, &fields) {
        return false;
    }
    index_support(world, pos, panels);
    true
}
fn check_redstone(world: World<'_>, panel: &mut Compound) {
    let Some(links) = list::<Connection>(panel, "TargetedByLinks") else {
        return;
    };
    let mut powered = false;
    for connection in links {
        let Some((p, _)) = connection.position.location() else {
            return;
        };
        let Some(state) = support_state(read(world, p)) else {
            return;
        };
        if !support_tracked(world, p)
            && let Some(panels) = support_panels(world, p)
        {
            index_support(world, p, panels);
        }
        if let SupportState::Redstone(state) = state {
            powered |= state.receiver && state.powered;
        }
    }
    if powered != boolean(panel, "RedstonePowered") {
        flag(panel, "RedstonePowered", powered);
        number(panel, "Timer", 1);
    }
}
fn list<T: serde::de::DeserializeOwned>(fields: &Compound, key: &str) -> Option<Vec<T>> {
    let Some(value) = fields.get(key) else {
        return Some(Vec::new());
    };
    #[derive(Deserialize)]
    struct List<T> {
        list: Vec<T>,
    }
    let b = fastnbt::to_bytes(&fastnbt::nbt!({"list":value.clone()})).ok()?;
    Some(fastnbt::from_bytes::<List<T>>(&b).ok()?.list)
}
fn put_list<T: Serialize>(fields: &mut Compound, key: &str, items: &[T]) -> bool {
    #[derive(Serialize)]
    struct List<'a, T> {
        list: &'a [T],
    }
    let Some(mut map) = fastnbt::to_bytes(&List { list: items })
        .ok()
        .and_then(|b| fastnbt::from_bytes::<Compound>(&b).ok())
    else {
        return false;
    };
    let Some(v) = map.remove("list") else {
        return false;
    };
    fields.insert(key.into(), v);
    true
}
fn local_promises(panel: &Compound) -> Promises {
    panel
        .get("Promises")
        .and_then(|v| fastnbt::to_bytes(v).ok())
        .and_then(|b| fastnbt::from_bytes(&b).ok())
        .unwrap_or_default()
}
fn put_promises(panel: &mut Compound, promises: &Promises) {
    if let Some(v) = fastnbt::to_bytes(promises)
        .ok()
        .and_then(|b| fastnbt::from_bytes(&b).ok())
    {
        panel.insert("Promises".into(), v);
    }
}
fn quantity(items: &[(Value, i32)], item: &Value) -> i32 {
    items
        .iter()
        .find(|(s, _)| same_item(s, item, true))
        .map_or(0, |(_, n)| *n)
}
fn max_count(item: &Value) -> Option<i32> {
    Some(
        STACKS
            .get()?
            .info(&fastnbt::to_bytes(item).ok()?)?
            .max_count as i32,
    )
}
fn expiry(panel: &Compound) -> i64 {
    match integer(panel, "PromiseClearingInterval", -1) {
        n if n < 0 => -1,
        0 => 600,
        n => i64::from(n) * 1200,
    }
}
fn expiry_label(panel: &Compound) -> String {
    match integer(panel, "PromiseClearingInterval", -1) {
        n if n < 0 => "never".into(),
        0 => "30 seconds".into(),
        n => format!("{n} minutes"),
    }
}
fn near(a: Pos, b: Pos) -> bool {
    let delta = [
        i64::from(a.x) - i64::from(b.x),
        i64::from(a.y) - i64::from(b.y),
        i64::from(a.z) - i64::from(b.z),
    ];
    delta.iter().all(|v| v.abs() < 16) && delta.iter().map(|v| v * v).sum::<i64>() < 256
}
fn same_surface(a: Pos, sa: GaugeState, b: Pos, sb: GaugeState) -> bool {
    sa.face == sb.face
        && sa.facing == sb.facing
        && near(a, b)
        && match sa.outward() {
            0 | 1 => a.y == b.y,
            2 | 3 => a.z == b.z,
            _ => a.x == b.x,
        }
}

fn update_backlink(
    world: World<'_>,
    source: &PanelPosition,
    target: &PanelPosition,
    add: bool,
) -> bool {
    let Some((pos, slot)) = source.location() else {
        return false;
    };
    let Some((before, _, mut fields)) = snapshot(world, pos) else {
        return false;
    };
    let Some(mut panel) = slot_fields(&fields, slot) else {
        return false;
    };
    let Some(mut links) = list::<PanelPosition>(&panel, "Targeting") else {
        return false;
    };
    if add {
        if links.contains(target) {
            return true;
        }
        links.push(target.clone());
    } else {
        links.retain(|p| p != target);
    }
    if !put_list(&mut panel, "Targeting", &links) {
        return false;
    }
    put(&mut fields, slot, panel);
    save(world, pos, &before, &fields)
}
fn disconnect_panel(world: World<'_>, position: &PanelPosition, panel: &Compound) {
    for link in list::<Connection>(panel, "TargetedByLinks").unwrap_or_default() {
        if let Some((pos, _)) = link.position.location() {
            let _ = update_support(world, pos, position, false);
        }
    }
    for link in list::<Connection>(panel, "TargetedBy").unwrap_or_default() {
        let _ = update_backlink(world, &link.position, position, false);
    }
    for target in list::<PanelPosition>(panel, "Targeting").unwrap_or_default() {
        let Some((pos, slot)) = target.location() else {
            continue;
        };
        let Some((before, _, mut fields)) = snapshot(world, pos) else {
            continue;
        };
        let Some(mut other) = slot_fields(&fields, slot) else {
            continue;
        };
        let Some(mut incoming) = list::<Connection>(&other, "TargetedBy") else {
            continue;
        };
        incoming.retain(|c| &c.position != position);
        if put_list(&mut other, "TargetedBy", &incoming) {
            put(&mut fields, slot, other);
            let _ = save(world, pos, &before, &fields);
        }
    }
}

fn linked_panel(
    world: World<'_>,
    here: Pos,
    fields: &Compound,
    position: &PanelPosition,
) -> Option<Compound> {
    let (pos, slot) = position.location()?;
    if pos == here {
        slot_fields(fields, slot)
    } else {
        snapshot(world, pos).and_then(|(_, _, fields)| slot_fields(&fields, slot))
    }
}

/// Remove stale reciprocal ingredient links after their peer is loaded again.
/// A missing state is meaningful only when the peer position is loaded; the
/// UNLOADED sentinel must retain the link until that chunk can be inspected.
fn reconcile_panel_links(world: World<'_>, pos: Pos, fields: &mut Compound) {
    let self_positions: [PanelPosition; 4] =
        std::array::from_fn(|slot| PanelPosition::new(pos, slot));
    for (slot, self_position) in self_positions.iter().enumerate() {
        let Some(mut panel) = slot_fields(fields, slot) else {
            continue;
        };
        if let Some(mut outgoing) = list::<PanelPosition>(&panel, "Targeting") {
            outgoing.retain(|target| {
                let Some((target_pos, _)) = target.location() else {
                    return false;
                };
                if read(world, target_pos) == content::UNLOADED_STATE {
                    return true;
                }
                linked_panel(world, pos, fields, target).is_some_and(|other| {
                    list::<Connection>(&other, "TargetedBy").is_some_and(|incoming| {
                        incoming
                            .iter()
                            .any(|connection| &connection.position == self_position)
                    })
                })
            });
            let _ = put_list(&mut panel, "Targeting", &outgoing);
        }
        if let Some(mut incoming) = list::<Connection>(&panel, "TargetedBy") {
            incoming.retain(|connection| {
                let Some((source_pos, _)) = connection.position.location() else {
                    return false;
                };
                if read(world, source_pos) == content::UNLOADED_STATE {
                    return true;
                }
                linked_panel(world, pos, fields, &connection.position).is_some_and(|source| {
                    list::<PanelPosition>(&source, "Targeting")
                        .is_some_and(|targets| targets.contains(self_position))
                })
            });
            let _ = put_list(&mut panel, "TargetedBy", &incoming);
        }
        if let Some(mut supports) = list::<Connection>(&panel, "TargetedByLinks") {
            supports.retain(|connection| {
                let Some((support_pos, _)) = connection.position.location() else {
                    return false;
                };
                if read(world, support_pos) == content::UNLOADED_STATE {
                    return true;
                }
                support_state(read(world, support_pos)).is_some()
                    && support_panels(world, support_pos)
                        .is_some_and(|panels| panels.contains(self_position))
            });
            let _ = put_list(&mut panel, "TargetedByLinks", &supports);
        }
        put(fields, slot, panel);
    }
}

/// The release stores the bend of an outgoing arrow on the receiving panel.
/// All visible outgoing and redstone arrows of the clicked panel share one mode.
fn cycle_arrow_paths(ctx: &UseBlock<'_>) -> Option<BlockUseResult> {
    let (_, s, fields) = snapshot(ctx.world, ctx.position)?;
    let slot = s.slot(ctx.hit);
    let panel = slot_fields(&fields, slot)?;
    let targets = list::<PanelPosition>(&panel, "Targeting")?;
    let links = list::<Connection>(&panel, "TargetedByLinks")?;
    if targets.is_empty() && links.is_empty() {
        return None;
    }
    let Some(player) = ctx.player.filter(|p| p.may_build()) else {
        return Some(BlockUseResult::Fail);
    };
    if !stock::frequency(&panel).is_some_and(|f| network::may_interact(ctx.world, f, player)) {
        return Some(BlockUseResult::Fail);
    }
    let source = PanelPosition::new(ctx.position, slot);
    let mut mode = None;
    for target in targets {
        let Some((pos, target_slot)) = target.location() else {
            continue;
        };
        let Some((before, _, mut fields)) = snapshot(ctx.world, pos) else {
            continue;
        };
        let Some(mut panel) = slot_fields(&fields, target_slot) else {
            continue;
        };
        let Some(mut incoming) = list::<Connection>(&panel, "TargetedBy") else {
            continue;
        };
        let Some(connection) = incoming.iter_mut().find(|c| c.position == source) else {
            continue;
        };
        let next = *mode.get_or_insert_with(|| (connection.arrow_bending.clamp(-1, 3) + 1) % 4);
        connection.arrow_bending = next;
        if put_list(&mut panel, "TargetedBy", &incoming) {
            put(&mut fields, target_slot, panel);
            let _ = save(ctx.world, pos, &before, &fields);
        }
    }
    // Re-read the source because an outgoing arrow may end at another slot
    // in this same block. Never overwrite that newly committed peer state.
    if !links.is_empty()
        && let Some((before, _, mut fields)) = snapshot(ctx.world, ctx.position)
        && let Some(mut panel) = slot_fields(&fields, slot)
        && let Some(mut links) = list::<Connection>(&panel, "TargetedByLinks")
    {
        for connection in &mut links {
            connection.arrow_bending =
                *mode.get_or_insert_with(|| (connection.arrow_bending.clamp(-1, 3) + 1) % 4);
        }
        if put_list(&mut panel, "TargetedByLinks", &links) {
            put(&mut fields, slot, panel);
            let _ = save(ctx.world, ctx.position, &before, &fields);
        }
    }
    if let Some(mode) = mode {
        let boxes: String = (0..4).map(|i| if i == mode { '■' } else { '□' }).collect();
        ctx.action_bar(&format!("Arrow path: {boxes}"));
    }
    Some(BlockUseResult::Success)
}

fn remove_clicked_panel(ctx: &UseOnBlock<'_>) -> UseResult {
    let Some(player) = ctx.player.filter(|p| p.may_build()) else {
        return UseResult::Fail;
    };
    let Some((before, s, mut fields)) = snapshot(ctx.world, ctx.position) else {
        return UseResult::Fail;
    };
    let slot = s.slot(ctx.hit);
    let Some(panel) = slot_fields(&fields, slot) else {
        return UseResult::Success;
    };
    if !stock::frequency(&panel).is_some_and(|f| network::may_interact(ctx.world, f, player)) {
        return UseResult::Fail;
    }
    fields.remove(SLOTS[slot]);
    fields.remove("Freq");
    if !save(ctx.world, ctx.position, &before, &fields) {
        return UseResult::Fail;
    }
    disconnect_panel(ctx.world, &PanelPosition::new(ctx.position, slot), &panel);
    if !SLOTS.iter().any(|key| fields.contains_key(*key)) {
        let _ = ctx.world.destroy(ctx.position, false);
    }
    if !ctx.creative
        && let Ok(bytes) = fastnbt::to_bytes(&fastnbt::nbt!({"id":ID,"count":1i32}))
    {
        let _ = ctx.give(&bytes);
    }
    UseResult::Success
}

static CREATIVE_BREAKS: LazyLock<Mutex<HashMap<(usize, Pos), u64>>> = LazyLock::new(Mutex::default);
pub(crate) fn player_will_destroy(ctx: &moddedmc_api::interaction::PlayerWillDestroy<'_>) {
    if ctx.creative && state(ctx.state).is_some() {
        let now = moddedmc_api::tick_count();
        let mut breaks = CREATIVE_BREAKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        breaks.retain(|_, tick| now.saturating_sub(*tick) < 20);
        breaks.insert((ctx.world.id(), ctx.position), now);
    }
}

pub(crate) fn replaced(world: World<'_>, event: &ContentEvent) {
    if event.reason == content::STATE_CHANGED
        && let Some(previous) = support_state(event.previous)
        && support_state(event.state).is_none_or(|next| previous.is_display() != next.is_display())
    {
        for target in support_panels(world, event.position).unwrap_or_default() {
            if let Some((p, slot)) = target.location()
                && let Some((before, _, mut fields)) = snapshot(world, p)
                && let Some(mut panel) = slot_fields(&fields, slot)
                && let Some(mut links) = list::<Connection>(&panel, "TargetedByLinks")
            {
                links.retain(|c| {
                    c.position
                        .location()
                        .is_none_or(|(p, _)| p != event.position)
                });
                if put_list(&mut panel, "TargetedByLinks", &links) {
                    put(&mut fields, slot, panel);
                    let _ = save(world, p, &before, &fields);
                }
            }
        }
        SUPPORTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(world.id(), event.position));
    }
    if event.reason != content::STATE_CHANGED
        || state(event.previous).is_none()
        || state(event.state).is_some()
    {
        return;
    }
    let Some(fields) = world
        .entity(event.position)
        .and_then(|bytes| fastnbt::from_bytes::<Compound>(&bytes).ok())
    else {
        return;
    };
    let mut active = 0i32;
    for slot in 0..4 {
        if let Some(panel) = slot_fields(&fields, slot) {
            active += 1;
            disconnect_panel(world, &PanelPosition::new(event.position, slot), &panel);
        }
    }
    let creative = CREATIVE_BREAKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(world.id(), event.position))
        .is_some_and(|t| moddedmc_api::tick_count().saturating_sub(t) < 20);
    if active > 1
        && !creative
        && let Some(stacks) = STACKS.get()
        && let Ok(bytes) = fastnbt::to_bytes(&fastnbt::nbt!({"id":ID,"count":active - 1}))
    {
        let p = event.position;
        let _ = stacks.spawn(
            world,
            [
                f64::from(p.x) + 0.5,
                f64::from(p.y) + 0.5,
                f64::from(p.z) + 0.5,
            ],
            [0.; 3],
            &bytes,
        );
    }
}
fn crafting_context(panel: &Compound) -> Vec<Value> {
    let Some(Value::List(items)) = panel.get("Craft") else {
        return Vec::new();
    };
    if items.is_empty() || items.len() > 9 {
        return Vec::new();
    }
    let entries: Vec<_> = items
        .iter()
        .map(|item| fastnbt::nbt!({"item_stack":with_count(item,1),"count":1i32}))
        .collect();
    vec![fastnbt::nbt!({"pattern":{"entries":entries},"count":1i32})]
}
type RequestFeedback = Vec<((Pos, usize), bool)>;

struct IngredientGroup {
    item: Value,
    amount: i32,
    sources: Vec<(Pos, usize)>,
}

fn issue_ingredients(
    world: World<'_>,
    pos: Pos,
    panel: &Compound,
    feedback: &mut RequestFeedback,
) -> bool {
    let Some(connections) = list::<Connection>(panel, "TargetedBy") else {
        return false;
    };
    if connections.is_empty() || connections.len() > 9 {
        return false;
    }
    let mut groups: HashMap<Frequency, Vec<IngredientGroup>> = HashMap::new();
    let mut empty = Vec::new();
    let mut craft_inputs = Vec::new();
    for link in connections {
        let Some((source, slot)) = link.position.location() else {
            return false;
        };
        if !near(pos, source) || link.amount < 0 || link.amount > 4096 {
            return false;
        }
        let Some((_, _, fields)) = snapshot(world, source) else {
            return false;
        };
        let Some(source_panel) = slot_fields(&fields, slot) else {
            return false;
        };
        let Some(freq) = stock::frequency(&source_panel) else {
            return false;
        };
        let Some(item) = filter(&source_panel) else {
            empty.push(((source, slot), false));
            continue;
        };
        if crafting::active(panel) {
            craft_inputs.push((item.clone(), link.amount));
        }
        let entries = groups.entry(freq).or_default();
        if let Some(group) = entries.iter_mut().find(|g| same_item(&g.item, item, true)) {
            group.amount = group.amount.saturating_add(link.amount);
            group.sources.push((source, slot));
        } else {
            entries.push(IngredientGroup {
                item: item.clone(),
                amount: link.amount,
                sources: vec![(source, slot)],
            });
        }
    }
    if !crafting::inputs_match(panel, &craft_inputs) {
        return false;
    }
    // Release feedback describes availability of each consolidated ingredient,
    // not whether the later all-or-nothing packaging transaction succeeds.
    feedback.extend(empty);
    for (freq, entries) in &groups {
        let summary = stock::summary(world, *freq);
        for group in entries {
            let success = group.amount > 0 && quantity(&summary, &group.item) >= group.amount;
            feedback.extend(group.sources.iter().map(|&source| (source, success)));
        }
    }
    if feedback.iter().any(|(_, success)| !success) {
        return false;
    }
    let crafts = crafting_context(panel);
    let mut orders = Vec::new();
    for (freq, entries) in groups {
        if stock::unavailable_links(world, freq) != Some(0) {
            return false;
        }
        let items: Vec<_> = entries.into_iter().map(|g| (g.item, g.amount)).collect();
        let order = Order {
            ordered_stacks: Entries {
                entries: items
                    .iter()
                    .map(|(item, n)| Entry {
                        item_stack: item.clone(),
                        count: *n,
                    })
                    .collect(),
            },
            ordered_crafts: crafts.clone(),
        };
        let Some(context) = fastnbt::to_bytes(&order)
            .ok()
            .and_then(|b| fastnbt::from_bytes::<Value>(&b).ok())
        else {
            return false;
        };
        orders.push((
            stock::sources(world, freq),
            items,
            context,
            stock::order_id(),
        ));
    }
    packager::request_groups(
        world,
        orders
            .iter()
            .map(|(sources, items, context, id)| {
                (
                    sources.clone(),
                    packager::StockRequest {
                        items,
                        address: string(panel, "RecipeAddress"),
                        order_id: *id,
                        order_context: context,
                        allow_partial: false,
                        queue_limit: 10,
                    },
                )
            })
            .collect(),
    )
}
fn monitor(
    world: World<'_>,
    pos: Pos,
    panel: &mut Compound,
    restock: Option<Pos>,
    now: i64,
    feedback: &mut RequestFeedback,
) {
    let Some(freq) = stock::frequency(panel) else {
        return;
    };
    let Some(item) = filter(panel).cloned() else {
        flag(panel, "Satisfied", true);
        flag(panel, "PromisedSatisfied", true);
        return;
    };
    let Some(max) = max_count(&item).filter(|&n| n > 0) else {
        return;
    };
    let demand = integer(panel, "FilterAmount", 0)
        .max(0)
        .saturating_mul(if boolean(panel, "UpTo") { 1 } else { max });
    let mut local = local_promises(panel);
    let (level, promised, unloaded) = if let Some(p) = restock {
        let items = packager::stock_items(world, p);
        let level = items.as_ref().map_or(0, |items| {
            items
                .iter()
                .filter(|s| same_item(s, &item, true))
                .map(count)
                .fold(0i32, i32::saturating_add)
        });
        (
            level,
            local.expire(&item, now, expiry(panel)),
            i32::from(items.is_none()),
        )
    } else {
        let level = quantity(&stock::monitor_summary(world, freq), &item);
        let Some(promised) = network::promised(world, freq, &item, expiry(panel)) else {
            return;
        };
        let Some(unloaded) = stock::unavailable_links(world, freq) else {
            return;
        };
        (level, promised, i32::try_from(unloaded).unwrap_or(i32::MAX))
    };
    let satisfied = level >= demand;
    let promised_satisfied = level.saturating_add(promised) >= demand;
    number(panel, "LastLevel", level);
    number(panel, "LastPromised", promised);
    number(panel, "LastUnloadedLinks", unloaded);
    flag(panel, "Satisfied", satisfied);
    flag(panel, "PromisedSatisfied", promised_satisfied);
    flag(panel, "Waiting", unloaded > 0);
    if restock.is_some() {
        put_promises(panel, &local);
    }
    if satisfied || promised_satisfied || unloaded > 0 || boolean(panel, "RedstonePowered") {
        return;
    }
    let timer = integer(panel, "Timer", 0).clamp(0, REQUEST_INTERVAL);
    if timer > 0 {
        number(panel, "Timer", timer - 1);
        return;
    }
    number(panel, "Timer", REQUEST_INTERVAL);
    let address = string(panel, "RecipeAddress");
    if address.trim().is_empty() {
        return;
    }
    if let Some(p) = restock {
        let Some(target) = packager::stock_identity(world, p) else {
            return;
        };
        let sources: Vec<_> = stock::sources(world, freq)
            .into_iter()
            .filter(|s| {
                world.dimension_id() != Some(s.dimension.as_str())
                    || packager::stock_identity(world, s.pos) != Some(target)
            })
            .collect();
        let available = sources
            .iter()
            .filter_map(|s| s.visit(world, packager::stock_items).flatten())
            .flatten()
            .filter(|s| same_item(s, &item, true))
            .map(|s| count(&s))
            .fold(0i32, i32::saturating_add);
        let n = demand
            .saturating_sub(level)
            .saturating_sub(promised)
            .clamp(0, max.saturating_mul(9))
            .min(available);
        if n <= 0 {
            return;
        }
        let order = Order {
            ordered_stacks: Entries {
                entries: vec![Entry {
                    item_stack: item.clone(),
                    count: n,
                }],
            },
            ordered_crafts: vec![],
        };
        let Some(context) = fastnbt::to_bytes(&order)
            .ok()
            .and_then(|b| fastnbt::from_bytes(&b).ok())
        else {
            return;
        };
        if packager::request_stock(
            world,
            &sources,
            packager::StockRequest {
                items: &[(item.clone(), n)],
                address,
                order_id: stock::order_id(),
                order_context: &context,
                allow_partial: false,
                queue_limit: 10,
            },
        ) {
            local.add(&item, n, now);
            put_promises(panel, &local);
        }
    } else if network::exists(world, freq) && issue_ingredients(world, pos, panel, feedback) {
        let _ = network::promise(
            world,
            freq,
            &item,
            integer(panel, "RecipeOutput", 1).clamp(1, 4096),
        );
    }
}
pub(crate) fn arrived(world: World<'_>, packager: Pos, item: &Value, n: i32) {
    for d in 0..6 {
        let pos = shift(packager, d);
        let Some((before, s, mut fields)) = snapshot(world, pos) else {
            continue;
        };
        if s.outward() != d {
            continue;
        }
        let mut changed = false;
        for slot in 0..4 {
            let Some(mut panel) = slot_fields(&fields, slot) else {
                continue;
            };
            let old = local_promises(&panel);
            let mut promises = old.clone();
            promises.arrive(item, n);
            if old != promises {
                put_promises(&mut panel, &promises);
                put(&mut fields, slot, panel);
                changed = true;
            }
        }
        if changed {
            let _ = save(world, pos, &before, &fields);
        }
    }
}
pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    if !events.is_empty() {
        let mut has_unloaded = false;
        for e in events {
            if e.reason == content::UNLOADED {
                has_unloaded = true;
                continue;
            }
            if support_state(e.state).is_none() {
                continue;
            }
            if e.reason == content::LOADED {
                reconcile_support_links(world, e.position);
            }
            if support_state(read(world, e.position)).is_some()
                && !support_tracked(world, e.position)
                && let Some(panels) = support_panels(world, e.position)
                && !panels.is_empty()
            {
                index_support(world, e.position, panels);
            }
        }
        if has_unloaded {
            let mut supports = SUPPORTS.lock().unwrap_or_else(PoisonError::into_inner);
            if !supports.is_empty() {
                for e in events {
                    if e.reason == content::UNLOADED {
                        supports.remove(&(world.id(), e.position));
                    }
                }
            }
        }
    }
    let positions = {
        let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(positions) = loaded.get_mut(&world.id()) {
            for e in events {
                if e.reason == content::UNLOADED || state(e.state).is_none() {
                    if positions.remove(&e.position) {
                        visual::clear(world, e.position);
                    }
                } else {
                    positions.insert(e.position);
                }
            }
            if positions.is_empty() {
                Vec::new()
            } else {
                positions.iter().copied().collect::<Vec<_>>()
            }
        } else if events.is_empty() {
            Vec::new()
        } else {
            let mut added = HashSet::new();
            for e in events {
                if e.reason != content::UNLOADED && state(e.state).is_some() {
                    added.insert(e.position);
                }
            }
            if added.is_empty() {
                Vec::new()
            } else {
                let list = added.iter().copied().collect::<Vec<_>>();
                loaded.insert(world.id(), added);
                list
            }
        }
    };
    let has_supports = !SUPPORTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_empty();
    if positions.is_empty() && !has_supports {
        return;
    }
    let Some(now) = world.game_time() else {
        return;
    };
    if has_supports && now % 40 == 0 {
        let supports = SUPPORTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .filter_map(|(world_id, pos)| (*world_id == world.id()).then_some(*pos))
            .collect::<Vec<_>>();
        for pos in supports {
            reconcile_support_links(world, pos);
        }
    }
    for pos in positions {
        let Some((_, s, _)) = snapshot(world, pos) else {
            visual::clear(world, pos);
            continue;
        };
        let support = shift(pos, s.outward() ^ 1);
        let support_state = read(world, support);
        let restock = if support_state == content::UNLOADED_STATE {
            snapshot(world, pos)
                .and_then(|(_, _, fields)| boolean(&fields, "Restocker").then_some(support))
        } else {
            packager::is_packager(support_state).then_some(support)
        };
        if world
            .collision_shape(support)
            .is_some_and(|shape| shape.is_empty())
        {
            let _ = world.destroy(pos, true);
            visual::clear(world, pos);
            continue;
        }
        if let Some(p) = restock {
            let _ = stock::sample_packager(world, p);
        }
        let Some((before, _, mut fields)) = snapshot(world, pos) else {
            continue;
        };
        let old = fields.clone();
        if now % 40 == 0 {
            reconcile_panel_links(world, pos, &mut fields);
        }
        if !SLOTS.iter().any(|s| fields.contains_key(*s)) {
            if let Some(freq) = stock::frequency(&fields) {
                put(&mut fields, 2, new_panel(freq));
            } else {
                continue;
            }
        }
        flag(&mut fields, "Restocker", restock.is_some());
        let mut confirmations = 0;
        let mut feedback: [RequestFeedback; 4] = std::array::from_fn(|_| Vec::new());
        for (slot, effects) in feedback.iter_mut().enumerate() {
            let Some(mut panel) = slot_fields(&fields, slot) else {
                continue;
            };
            check_redstone(world, &mut panel);
            let was_satisfied = boolean(&panel, "Satisfied");
            monitor(world, pos, &mut panel, restock, now, effects);
            if newly_satisfied(was_satisfied, &panel) {
                confirmations += 1;
            }
            put(&mut fields, slot, panel);
        }
        if fields == old || save(world, pos, &before, &fields) {
            for _ in 0..confirmations {
                play_confirmation(world, pos);
            }
            visual::update(world, pos, s, &fields, now, &feedback);
        }
    }
}

#[derive(Clone)]
struct Session {
    world: usize,
    pos: Pos,
    incarnation: u64,
    slot: usize,
    frequency: Frequency,
    expires: u64,
    nonce: u64,
}
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);
static CONNECTIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);
static RELOCATIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);
static NONCE: AtomicU64 = AtomicU64::new(1);
fn show(
    player: &Player<'_>,
    world: World<'_>,
    mut session: Session,
    panel: &Compound,
    address: bool,
) {
    session.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    session.expires = moddedmc_api::tick_count().saturating_add(1200);
    let action = |op: &str| format!("{PREFIX}{}/{op}", session.nonce);
    let button = |label: String, op: &str| MenuButton {
        label,
        tooltip: String::new(),
        action: action(op),
    };
    let mut buttons = Vec::new();
    let body = if address {
        let set = action("set_address");
        let clear = action("clear_address");
        buttons.push(MenuButton{label:"Edit address".into(),action:"moddedmc:pack_screen".into(),tooltip:serde_json::json!({"id":"create:logistics_config","state":{"title":"Factory Gauge","current":string(panel,"RecipeAddress"),"keyboard_rows":true,"rows":[{"label":"Save address","action":clear,"typed":set,"free_text":true,"close":true},{"label":"Clear address","action":clear,"close":true}]},"actions":{(set.clone()):true,(clear):false},"free_text_actions":[set]}).to_string()});
        format!("Address: {}", string(panel, "RecipeAddress"))
    } else {
        let active_craft = crafting::active(panel);
        if active_craft {
            buttons.push(button("Deactivate crafting recipe".into(), "craft/off"));
        } else if crafting::discover(world, session.pos, panel).is_some() {
            buttons.push(button("Activate crafting recipe".into(), "craft/on"));
        }
        buttons.push(button(
            format!("Target amount: {}", integer(panel, "FilterAmount", 0)),
            "noop",
        ));
        for delta in [-64, -16, -1, 1, 16, 64] {
            buttons.push(button(
                format!("Target {delta:+}"),
                &format!("amount/{delta}"),
            ));
        }
        buttons.push(button(
            if boolean(panel, "UpTo") {
                "Unit: items"
            } else {
                "Unit: stacks"
            }
            .into(),
            "unit",
        ));
        buttons.push(button(
            format!("Recipe output: {}", integer(panel, "RecipeOutput", 1)),
            "noop",
        ));
        if !active_craft {
            buttons.push(button("Output +1".into(), "output/1"));
            buttons.push(button("Output -1".into(), "output/-1"));
        }
        buttons.push(button("Edit destination".into(), "address"));
        buttons.push(button(
            format!("Promise expiry: {}", expiry_label(panel)),
            "noop",
        ));
        buttons.push(button("Expiry +1".into(), "expiry/1"));
        buttons.push(button("Expiry -1".into(), "expiry/-1"));
        buttons.push(button("Clear promises".into(), "clear_promises"));
        buttons.push(button("Reset gauge".into(), "reset"));
        buttons.push(button("Relocate gauge".into(), "relocate"));
        if list::<Connection>(panel, "TargetedByLinks").is_some_and(|links| !links.is_empty()) {
            buttons.push(button("Disconnect all support links".into(), "reset_links"));
        }
        buttons.push(button("Connect ingredient gauge".into(), "connect"));
        buttons.push(button("Connect redstone link".into(), "connect"));
        buttons.push(button("Connect display link".into(), "connect"));
        for (i, c) in list::<Connection>(panel, "TargetedByLinks")
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            if let Some((p, _)) = c.position.location() {
                buttons.push(button(
                    format!("Disconnect support link {}, {}, {}", p.x, p.y, p.z),
                    &format!("remove_link/{i}"),
                ));
            }
        }
        for (i, c) in list::<Connection>(panel, "TargetedBy")
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            if active_craft {
                buttons.push(button(
                    format!("Ingredient {}: {}", i + 1, c.amount),
                    "noop",
                ));
            } else {
                buttons.push(button(
                    format!("Ingredient {}: {} (+1)", i + 1, c.amount),
                    &format!("ingredient/{i}/1"),
                ));
                buttons.push(button(
                    format!("Ingredient {} (-1)", i + 1),
                    &format!("ingredient/{i}/-1"),
                ));
            }
            buttons.push(button(
                format!("Disconnect ingredient {}", i + 1),
                &format!("remove/{i}"),
            ));
        }
        buttons.push(button("Clear filter".into(), "clear_filter"));
        format!(
            "{} | Stock {} | Promised {} | Missing links {} | Destination {}{}",
            filter(panel).and_then(item_id).unwrap_or("No filter"),
            integer(panel, "LastLevel", 0),
            integer(panel, "LastPromised", 0),
            integer(panel, "LastUnloadedLinks", 0),
            string(panel, "RecipeAddress"),
            crafting::description(panel)
        )
    };
    let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let now = moddedmc_api::tick_count();
    sessions.retain(|_, s| s.expires > now);
    sessions.insert(player.name().into(), session);
    drop(sessions);
    player.show_menu(&Menu {
        title: "Factory Gauge".into(),
        body,
        buttons,
    });
}
fn session_valid(
    world: World<'_>,
    player: moddedmc_api::entities::Entity<'_>,
    session: &Session,
) -> Option<(EntitySnapshot, Compound, Compound)> {
    if world.id() != session.world
        || moddedmc_api::tick_count() >= session.expires
        || !player.may_build()
        || !network::may_interact(world, session.frequency, player)
    {
        return None;
    }
    let (before, _, fields) = snapshot(world, session.pos)?;
    if before.incarnation != session.incarnation {
        return None;
    }
    let panel = slot_fields(&fields, session.slot)?;
    (stock::frequency(&panel) == Some(session.frequency)).then_some((before, fields, panel))
}
pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, op)) = action.strip_prefix(PREFIX).and_then(|s| s.split_once('/')) else {
        return;
    };
    let Ok(nonce) = nonce.parse::<u64>() else {
        return;
    };
    let session = {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if sessions.get(player.name()).is_none_or(|s| s.nonce != nonce) {
            return;
        }
        let Some(session) = sessions.remove(player.name()) else {
            return;
        };
        session
    };
    let _ = player.with_entity_context(|world, entity| {
        let p = player.position();
        let distance = [
            p.x - f64::from(session.pos.x) - 0.5,
            p.y - f64::from(session.pos.y) - 0.5,
            p.z - f64::from(session.pos.z) - 0.5,
        ]
        .iter()
        .map(|d| d * d)
        .sum::<f64>();
        if distance > 64. {
            return;
        }
        let Some((before, mut fields, mut panel)) = session_valid(world, entity, &session) else {
            return;
        };
        if op == "address" {
            show(player, world, session, &panel, true);
            return;
        }
        if op == "connect" {
            RELOCATIONS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(player.name());
            CONNECTIONS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(player.name().into(), session);
            player.action_bar("Click an ingredient gauge, redstone link or display link");
            return;
        }
        if op == "relocate" {
            if boolean(&fields, "Restocker") {
                player.action_bar("Cannot relocate a restocker");
                return;
            }
            CONNECTIONS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(player.name());
            let mut moves = RELOCATIONS.lock().unwrap_or_else(PoisonError::into_inner);
            moves.retain(|_, s| s.expires > moddedmc_api::tick_count());
            moves.insert(player.name().into(), session);
            player.action_bar("Click an empty slot on a matching Factory Gauge");
            return;
        }
        let mut disconnected = None;
        let mut disconnected_link = None;
        let mut disconnected_links = Vec::new();
        let mut reset_panel = None;
        let mut clear_network = None;
        match op {
            "noop" => {}
            "craft/on" => {
                if boolean(&fields, "Restocker")
                    || !crafting::activate(world, session.pos, &mut panel)
                {
                    player.action_bar("No matching crafting recipe");
                    show(player, world, session, &panel, false);
                    return;
                }
            }
            "craft/off" => {
                panel.remove("Craft");
            }
            "unit" => {
                let v = !boolean(&panel, "UpTo");
                flag(&mut panel, "UpTo", v);
            }
            "clear_filter" => {
                panel.remove("Filter");
                panel.remove("Craft");
            }
            "clear_address" => {
                panel.remove("RecipeAddress");
            }
            "reset" => {
                let old = panel.clone();
                panel = new_panel(session.frequency);
                flag(&mut panel, "UpTo", boolean(&old, "UpTo"));
                if let Some(item) = filter(&old).cloned() {
                    if boolean(&fields, "Restocker") {
                        let mut promises = local_promises(&old);
                        promises.clear(&item);
                        put_promises(&mut panel, &promises);
                    } else {
                        clear_network = Some(item);
                    }
                }
                reset_panel = Some(old);
            }
            "reset_links" => {
                let Some(links) = list::<Connection>(&panel, "TargetedByLinks") else {
                    return;
                };
                disconnected_links = links
                    .into_iter()
                    .filter_map(|link| link.position.location().map(|(pos, _)| pos))
                    .collect();
                panel.remove("TargetedByLinks");
                flag(&mut panel, "RedstonePowered", false);
                number(&mut panel, "Timer", 1);
            }
            "clear_promises" => {
                let Some(item) = filter(&panel).cloned() else {
                    return;
                };
                if boolean(&fields, "Restocker") {
                    let mut promises = local_promises(&panel);
                    promises.clear(&item);
                    put_promises(&mut panel, &promises);
                } else {
                    clear_network = Some(item);
                }
                number(&mut panel, "Timer", REQUEST_INTERVAL / 2);
            }
            "expiry/1" | "expiry/-1" => {
                let delta = if op == "expiry/1" { 1 } else { -1 };
                let n = integer(&panel, "PromiseClearingInterval", -1)
                    .saturating_add(delta)
                    .clamp(-1, 30);
                number(&mut panel, "PromiseClearingInterval", n);
            }
            _ if op.starts_with("set_address/") => {
                let s = &op[12..];
                if !crate::logistics_config::address_valid(s) {
                    return;
                }
                panel.insert("RecipeAddress".into(), Value::String(s.into()));
            }
            _ if op.starts_with("amount/") || op.starts_with("output/") => {
                if op.starts_with("output/") && crafting::active(&panel) {
                    return;
                }
                let Some((kind, n)) = op.split_once('/') else {
                    return;
                };
                let Ok(delta) = n.parse::<i32>() else {
                    return;
                };
                let (key, min) = if kind == "amount" {
                    ("FilterAmount", 0)
                } else {
                    ("RecipeOutput", 1)
                };
                let n = integer(&panel, key, min)
                    .saturating_add(delta)
                    .clamp(min, 4096);
                number(&mut panel, key, n);
            }
            _ if op.starts_with("ingredient/") || op.starts_with("remove/") => {
                let mut parts = op.split('/');
                let kind = parts.next().unwrap_or("");
                let Some(i) = parts.next().and_then(|s| s.parse::<usize>().ok()) else {
                    return;
                };
                let Some(mut connections) = list::<Connection>(&panel, "TargetedBy") else {
                    return;
                };
                if i >= connections.len() {
                    return;
                }
                if kind == "remove" {
                    disconnected = Some(connections.remove(i).position);
                    panel.remove("Craft");
                } else {
                    if crafting::active(&panel) {
                        return;
                    }
                    let Some(delta) = parts.next().and_then(|s| s.parse::<i32>().ok()) else {
                        return;
                    };
                    connections[i].amount =
                        connections[i].amount.saturating_add(delta).clamp(1, 4096);
                }
                let _ = put_list(&mut panel, "TargetedBy", &connections);
            }
            _ if op.starts_with("remove_link/") => {
                let Some(i) = op[12..].parse::<usize>().ok() else {
                    return;
                };
                let Some(mut links) = list::<Connection>(&panel, "TargetedByLinks") else {
                    return;
                };
                if i >= links.len() {
                    return;
                }
                disconnected_link = links.remove(i).position.location().map(|(p, _)| p);
                if !put_list(&mut panel, "TargetedByLinks", &links) {
                    return;
                }
            }
            _ => return,
        }
        put(&mut fields, session.slot, panel.clone());
        if save(world, session.pos, &before, &fields) {
            if let Some(item) = clear_network
                && !network::clear_promises(world, session.frequency, &item)
            {
                player.action_bar("Could not clear network promises");
            }
            if let Some(link) = disconnected_link {
                let _ = update_support(
                    world,
                    link,
                    &PanelPosition::new(session.pos, session.slot),
                    false,
                );
            }
            let position = PanelPosition::new(session.pos, session.slot);
            if let Some(old) = reset_panel {
                disconnect_panel(world, &position, &old);
            }
            for link in disconnected_links {
                let _ = update_support(world, link, &position, false);
            }
            if let Some(source) = disconnected {
                let _ = update_backlink(
                    world,
                    &source,
                    &PanelPosition::new(session.pos, session.slot),
                    false,
                );
            }
            show(player, world, session, &panel, false);
        }
    });
}
pub(crate) fn use_block(ctx: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    if let Some(link) = support_state(read(ctx.world, ctx.position)) {
        let entity = ctx.player?;
        let player = entity.as_player()?;
        let target = CONNECTIONS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(player.name())?;
        if let Some(s) = state(read(ctx.world, target.pos))
            && s.outward() == link.facing()
            && near(target.pos, ctx.position)
            && match s.outward() {
                0 | 1 => target.pos.y == ctx.position.y,
                2 | 3 => target.pos.z == ctx.position.z,
                _ => target.pos.x == ctx.position.x,
            }
            && let Some((before, mut fields, mut panel)) = session_valid(ctx.world, entity, &target)
            && let Some(mut links) = list::<Connection>(&panel, "TargetedByLinks")
            && links.len() < 64
            && !links.iter().any(|c| {
                c.position
                    .location()
                    .is_some_and(|(p, _)| p == ctx.position)
            })
        {
            let dest = PanelPosition::new(target.pos, target.slot);
            links.push(Connection {
                position: PanelPosition::new(ctx.position, 0),
                amount: 1,
                arrow_bending: -1,
            });
            if put_list(&mut panel, "TargetedByLinks", &links) {
                put(&mut fields, target.slot, panel);
                if save(ctx.world, target.pos, &before, &fields) {
                    if update_support(ctx.world, ctx.position, &dest, true) {
                        ctx.action_bar(if link.is_display() {
                            "Display link connected"
                        } else {
                            "Redstone link connected"
                        });
                    } else if let Ok(nbt) = fastnbt::to_bytes(&fields) {
                        let published = EntitySnapshot {
                            state: before.state,
                            incarnation: before.incarnation,
                            nbt,
                        };
                        let _ = ctx
                            .world
                            .compare_entity(target.pos, &published, &before.nbt);
                    }
                }
            }
        }
        return Some(BlockUseResult::Success);
    }
    let (before, s, mut fields) = snapshot(ctx.world, ctx.position)?;
    let entity = ctx.player?;
    if !entity.may_build() {
        return Some(BlockUseResult::Fail);
    }
    let player = entity.as_player()?;
    let slot = s.slot(ctx.hit);
    if ctx.main_hand
        && let Some(source) = RELOCATIONS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(player.name())
    {
        if ctx.sneaking {
            ctx.action_bar("Gauge relocation cancelled");
        } else if relocation::move_panel(ctx.world, entity, &source, ctx.position, slot) {
            ctx.action_bar("Factory Gauge relocated");
        } else {
            ctx.action_bar("Gauge relocation rejected");
        }
        return Some(BlockUseResult::Success);
    }
    let held = ctx
        .stack
        .read()
        .and_then(|b| fastnbt::from_bytes::<Value>(&b).ok())
        .filter(|v| count(v) > 0);
    if let Some(item) = held.as_ref().filter(|i| item_id(i) == Some(ID)) {
        let Some(freq) = stock::tuned_frequency(item) else {
            ctx.action_bar("Tune factory gauge first");
            return Some(BlockUseResult::Success);
        };
        if slot_fields(&fields, slot).is_none() && network::may_interact(ctx.world, freq, entity) {
            put(&mut fields, slot, new_panel(freq));
            if save(ctx.world, ctx.position, &before, &fields) && !ctx.creative {
                ctx.stack.shrink(1);
            }
        }
        return Some(BlockUseResult::Success);
    }
    let mut panel = slot_fields(&fields, slot)?;
    let freq = stock::frequency(&panel)?;
    if !network::may_interact(ctx.world, freq, entity) {
        ctx.action_bar("Stock network locked");
        return Some(BlockUseResult::Success);
    }
    if !ctx.sneaking
        && held
            .as_ref()
            .is_some_and(|i| item_id(i) == Some(crate::WRENCH))
        && let Some(result) = cycle_arrow_paths(ctx)
    {
        return Some(result);
    }
    if let Some(target) = CONNECTIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(player.name())
    {
        if state(read(ctx.world, target.pos))
            .is_some_and(|other_s| same_surface(target.pos, other_s, ctx.position, s))
            && (target.pos != ctx.position || target.slot != slot)
            && filter(&panel).is_some()
            && !packager::is_packager(read(ctx.world, shift(ctx.position, s.outward() ^ 1)))
            && let Some((other_before, mut other_fields, mut other)) =
                session_valid(ctx.world, entity, &target)
            && !boolean(&other_fields, "Restocker")
            && filter(&other).is_some()
            && let Some(mut links) = list::<Connection>(&other, "TargetedBy")
            && links.len() < 9
            && !links
                .iter()
                .any(|c| c.position == PanelPosition::new(ctx.position, slot))
        {
            let source = PanelPosition::new(ctx.position, slot);
            let dest = PanelPosition::new(target.pos, target.slot);
            links.push(Connection {
                position: source.clone(),
                amount: 1,
                arrow_bending: -1,
            });
            if !put_list(&mut other, "TargetedBy", &links) {
                return Some(BlockUseResult::Fail);
            }
            other.remove("Craft");
            put(&mut other_fields, target.slot, other);
            let connected = if target.pos == ctx.position {
                let Some(mut outgoing) = list::<PanelPosition>(&panel, "Targeting") else {
                    return Some(BlockUseResult::Fail);
                };
                if !outgoing.contains(&dest) {
                    outgoing.push(dest);
                }
                if !put_list(&mut panel, "Targeting", &outgoing) {
                    return Some(BlockUseResult::Fail);
                }
                put(&mut other_fields, slot, panel);
                save(ctx.world, target.pos, &other_before, &other_fields)
            } else if save(ctx.world, target.pos, &other_before, &other_fields) {
                if update_backlink(ctx.world, &source, &dest, true) {
                    true
                } else {
                    if let Ok(nbt) = fastnbt::to_bytes(&other_fields) {
                        let published = EntitySnapshot {
                            state: other_before.state,
                            incarnation: other_before.incarnation,
                            nbt,
                        };
                        let _ = ctx
                            .world
                            .compare_entity(target.pos, &published, &other_before.nbt);
                    }
                    false
                }
            } else {
                false
            };
            if connected {
                ctx.action_bar("Ingredient gauge connected");
            }
        }
        return Some(BlockUseResult::Success);
    }
    if filter(&panel).is_none()
        && let Some(item) = held
            .as_ref()
            .filter(|i| item_id(i).is_some_and(|id| id != "minecraft:air"))
    {
        panel.insert("Filter".into(), with_count(item, 1));
        put(&mut fields, slot, panel);
        let _ = save(ctx.world, ctx.position, &before, &fields);
        return Some(BlockUseResult::Success);
    }
    if let Some(result) = stock::tune_item(ctx, freq) {
        return Some(result);
    }
    show(
        &player,
        ctx.world,
        Session {
            world: ctx.world.id(),
            pos: ctx.position,
            incarnation: before.incarnation,
            slot,
            frequency: freq,
            expires: 0,
            nonce: 0,
        },
        &panel,
        false,
    );
    Some(BlockUseResult::Success)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn confirmation_requires_real_satisfaction_edge_and_positive_demand() {
        let mut panel = new_panel([1, 2, 3, 4]);
        flag(&mut panel, "Satisfied", true);
        assert!(!newly_satisfied(false, &panel));
        number(&mut panel, "FilterAmount", 1);
        assert!(!newly_satisfied(false, &panel));
        panel.insert(
            "Filter".into(),
            fastnbt::nbt!({"id":"minecraft:diamond","count":1i32}),
        );
        assert!(newly_satisfied(false, &panel));
        assert!(!newly_satisfied(true, &panel));
        flag(&mut panel, "Satisfied", false);
        flag(&mut panel, "PromisedSatisfied", true);
        assert!(!newly_satisfied(false, &panel));
    }
    #[test]
    fn ingredient_status_color_matches_release_priority() {
        let mut panel = new_panel([1, 2, 3, 4]);
        assert_eq!(ingredient_status_color(&panel, false), 0x888898);
        number(&mut panel, "FilterAmount", 1);
        assert_eq!(ingredient_status_color(&panel, false), 0x3D6EBD);
        flag(&mut panel, "PromisedSatisfied", true);
        assert_eq!(ingredient_status_color(&panel, false), 0x22AFAF);
        flag(&mut panel, "Satisfied", true);
        assert_eq!(ingredient_status_color(&panel, false), 0x9EFF7F);
        flag(&mut panel, "Waiting", true);
        assert_eq!(ingredient_status_color(&panel, false), 0x5B3B3B);
        flag(&mut panel, "RedstonePowered", true);
        assert_eq!(ingredient_status_color(&panel, false), 0x888898);
        flag(&mut panel, "RedstonePowered", false);
        assert_eq!(ingredient_status_color(&panel, true), 0x888898);
        panel.insert("RecipeAddress".into(), Value::String("Delivery".into()));
        assert_eq!(ingredient_status_color(&panel, true), 0x5B3B3B);
    }
    #[test]
    fn release_states_and_panel_position() {
        assert_eq!(GaugeState::variants().len(), 48);
        let p = Pos { x: 1, y: 2, z: 3 };
        for s in 0..4 {
            assert_eq!(PanelPosition::new(p, s).location(), Some((p, s)));
        }
    }
    #[test]
    fn connections_roundtrip_and_expiry() {
        let mut panel = new_panel([1, 2, 3, 4]);
        let c = Connection {
            position: PanelPosition::new(Pos { x: 1, y: 2, z: 3 }, 2),
            amount: 3,
            arrow_bending: -1,
        };
        assert!(put_list(&mut panel, "TargetedBy", std::slice::from_ref(&c)));
        assert_eq!(list::<Connection>(&panel, "TargetedBy").unwrap(), vec![c]);
        assert_eq!(expiry(&panel), -1);
        assert_eq!(expiry_label(&panel), "never");
        number(&mut panel, "PromiseClearingInterval", 0);
        assert_eq!(expiry(&panel), 600);
        assert_eq!(expiry_label(&panel), "30 seconds");
        number(&mut panel, "PromiseClearingInterval", 30);
        assert_eq!(expiry(&panel), 36000);
    }
}
