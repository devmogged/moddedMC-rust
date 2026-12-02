//! Capsid and void worm blocks from the 1.22.9 release.
use fastnbt::Value;
use moddedmc_api::{
    Pos, Registry, RegistrationError, InterfaceUnavailable,
    content::{self, Block, BlockMaterial, ContentEvent, Placement, State, World, WorldExtension},
    interaction::{BlockUseResult, UseBlock},
    item_input::{self, Offer},
    stacks,
};
use serde::{Deserialize, Serialize};
use std::{collections::{HashMap, HashSet}, sync::{LazyLock, Mutex}};

pub const CAPSID: &str = "alexsmobs:capsid";
const HORIZONTAL: [&str; 4] = ["north", "south", "west", "east"];

pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    c.require_replaced()?;
    c.require_extension(WorldExtension::BlockEntity)?;
    item_input::require()?;
    Ok(())
}

fn is_block(c: content::Content, state: u32, id: &str) -> bool {
    c.describe_state(state).is_some_and(|name| name.split('[').next() == Some(id))
}

pub fn place(p: Placement<'_>) -> Option<u32> {
    let c = content::require().ok()?;
    let index = ((p.yaw / 90.).round() as i32).rem_euclid(4) as usize;
    let facing = ["south", "west", "north", "east"][index];
    c.state(&format!("{CAPSID}[facing={facing}]"))
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let c = content::require().map_err(missing)?;
    let props = HORIZONTAL.map(|f| format!("facing={f}"));
    let states = props.iter().map(|properties| State {
        properties,
        physical: "minecraft:purple_stained_glass",
        model: "minecraft:block/purple_stained_glass",
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0., 0., 0., 1.],
        shape: &[],
    }).collect::<Vec<_>>();
    c.add_block(reg, &Block {
        id: CAPSID,
        display_name: "Capsid",
        entity: CAPSID,
        item_model: "minecraft:block/purple_stained_glass",
        states: &states,
    }, Some(super::feeder::place))?;
    c.set_block_material(reg, CAPSID, &BlockMaterial {
        template: "minecraft:glass",
        hardness: Some(1.5),
        map_color: Some("color_purple"),
    })?;
    c.on_replaced(reg, replaced)?;
    item_input::require().map_err(missing)?.register(reg, &[CAPSID], receive)?;
    Ok(())
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Capsid {
    stack: Option<super::MobNbt>,
    transform: u16,
}
impl Capsid {
    fn load(world: World<'_>, pos: Pos) -> Self {
        world.entity(pos).and_then(|b| fastnbt::from_bytes(&b).ok()).unwrap_or_default()
    }
    fn save(&self, world: World<'_>, pos: Pos) -> bool {
        fastnbt::to_bytes(self).is_ok_and(|b| world.set_entity(pos, &b))
    }
    fn insert(&mut self, mut incoming: super::MobNbt, max: u32) -> bool {
        incoming.insert("count".into(), Value::Int(1));
        if let Some(current) = &mut self.stack {
            let Some(Value::Int(count)) = current.get("count") else { return false };
            if current.get("id") != incoming.get("id") || *count < 1 || (*count as u32).saturating_add(1) >= max {
                return false;
            }
            current.insert("count".into(), Value::Int(count + 1));
        } else {
            self.stack = Some(incoming);
            self.transform = 0;
        }
        true
    }
}

fn center(pos: Pos) -> [f64; 3] {
    [f64::from(pos.x) + 0.5, f64::from(pos.y) + 0.5, f64::from(pos.z) + 0.5]
}

pub fn use_capsid(click: &mut UseBlock<'_>) -> BlockUseResult {
    if click.sneaking { return BlockUseResult::Pass; }
    let Ok(st) = stacks::require() else { return BlockUseResult::Fail };
    let raw = click.stack.read();
    let incoming = raw.as_deref().and_then(|b| fastnbt::from_bytes::<super::MobNbt>(b).ok());
    if incoming.as_ref().is_some_and(|s| s.get("id") == Some(&Value::String(CAPSID.into()))) {
        return BlockUseResult::Pass;
    }
    let mut capsid = Capsid::load(click.world, click.position);
    if let Some((item, info)) = incoming.zip(raw.as_deref().and_then(|b| st.info(b)))
        && info.count > 0 && capsid.insert(item, info.max_count)
    {
        if !capsid.save(click.world, click.position) { return BlockUseResult::Fail; }
        if !click.creative { click.stack.shrink(1); }
        return BlockUseResult::Success;
    }
    if let Some(item) = capsid.stack.take() {
        let Ok(raw) = fastnbt::to_bytes(&item) else { return BlockUseResult::Fail };
        capsid.transform = 0;
        if !capsid.save(click.world, click.position) { return BlockUseResult::Fail; }
        if st.spawn(click.world, center(click.position), [0.; 3], &raw).is_none() {
            capsid.stack = Some(item);
            capsid.save(click.world, click.position);
            return BlockUseResult::Fail;
        }
    }
    BlockUseResult::Success
}

fn receive(offer: Offer<'_>) -> u32 {
    let (Ok(st), Ok(item)) = (stacks::require(), fastnbt::from_bytes::<super::MobNbt>(offer.stack)) else { return 0 };
    let Some(info) = st.info(offer.stack) else { return 0 };
    let mut capsid = Capsid::load(offer.world, offer.position);
    u32::from(capsid.insert(item, info.max_count) && (offer.simulate || capsid.save(offer.world, offer.position)))
}

fn replaced(world: World<'_>, event: &ContentEvent) {
    let Ok(c) = content::require() else { return };
    if !is_block(c, event.previous, CAPSID) || is_block(c, event.state, CAPSID) || event.reason == content::MOVED_STATE_CHANGED { return; }
    if let Some(capsid) = world.block_entity(event.position).and_then(|b| fastnbt::from_bytes::<Capsid>(&b).ok())
        && let Some(item) = capsid.stack
        && let (Ok(raw), Ok(st)) = (fastnbt::to_bytes(&item), stacks::require())
    {
        st.spawn(world, center(event.position), [0.; 3], &raw);
    }
}

static LOADED: LazyLock<Mutex<HashMap<usize, HashSet<Pos>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn tick(world: World<'_>, events: &[ContentEvent]) {
    let Ok(c) = content::require() else { return };
    let mut positions = LOADED.lock().unwrap_or_else(|e| e.into_inner()).remove(&world.id()).unwrap_or_default();
    for event in events {
        if event.reason != content::UNLOADED && is_block(c, event.state, CAPSID) {
            positions.insert(event.position);
        } else {
            positions.remove(&event.position);
        }
    }
    for &pos in &positions {
        let mut data = Capsid::load(world, pos);
        let Some(item) = &data.stack else { continue };
        let above = Pos { y: pos.y + 1, ..pos };
        let mut state = [0];
        if !world.read(&[above], &mut state) || is_block(c, state[0], CAPSID) { continue; }
        if item.get("id") != Some(&Value::String("alexsmobs:mosquito_larva".into())) { continue; }
        // The released mysterious worm capsid recipe takes 120 ticks, with conversion
        // on transformTime > 120. Other recipe outputs are not registered yet.
        if data.transform <= 120 {
            data.transform += 1;
            data.save(world, pos);
            continue;
        }
        let mut extra = item.clone();
        let remaining = match extra.get("count") { Some(Value::Int(n)) => n - 1, _ => 0 };
        data.stack = Some(super::MobNbt::from([
            ("id".into(), Value::String(super::pack6f_extras::WORM.into())),
            ("count".into(), Value::Int(1)),
        ]));
        data.transform = 0;
        if data.save(world, pos) && remaining > 0 {
            extra.insert("count".into(), Value::Int(remaining));
            if let (Ok(st), Ok(raw)) = (stacks::require(), fastnbt::to_bytes(&extra)) {
                st.spawn(world, center(pos), [0.; 3], &raw);
            }
        }
    }
    LOADED.lock().unwrap_or_else(|e| e.into_inner()).insert(world.id(), positions);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capsid_inserts_one_and_respects_strict_release_stack_limit() {
        let item = super::super::MobNbt::from([("id".into(), Value::String("minecraft:stone".into())), ("count".into(), Value::Int(64))]);
        let mut data = Capsid::default();
        assert!(data.insert(item.clone(), 3));
        assert!(data.insert(item.clone(), 3));
        assert!(!data.insert(item, 3));
        assert_eq!(data.stack.unwrap()["count"], Value::Int(2));
    }
}
