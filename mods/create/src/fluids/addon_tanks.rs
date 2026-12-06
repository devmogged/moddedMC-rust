//! Root-compound, single-fluid tanks declared by dependent mods.
use std::{
    collections::{HashMap, hash_map::Entry},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{Content, EntitySnapshot, World},
    services::{
        self, Services,
        create_fluid_tanks::{FluidFilter, NAME, Table, VERSION},
    },
};

use super::addon_tank_path;
use super::tank::TankInventory;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Spec {
    capacity: u32,
    faces: u8,
    field: String,
}

impl Spec {
    pub(super) fn accessible(&self, face: u8) -> bool {
        face < 6 && self.faces & (1 << face) != 0
    }

    fn valid(&self) -> bool {
        (1..=i32::MAX as u32).contains(&self.capacity)
            && self.faces != 0
            && self.faces & !0x3f == 0
            && addon_tank_path::valid(&self.field)
    }

    fn load(&self, data: &Tag) -> Option<TankInventory> {
        let mut tank = TankInventory::new(self.capacity, 1).ok()?;
        if let Some(content) = addon_tank_path::get(data, &self.field) {
            let Value::Compound(content_map) = content else {
                return None;
            };
            if let Some(Value::Compound(fluid)) = content_map.get("Fluid")
                && !matches!(fluid.get("amount"), Some(Value::Int(amount)) if *amount > 0 && (*amount as u32) <= self.capacity)
            {
                return None;
            }
            tank.read_content_nbt(content).ok()?;
        }
        Some(tank)
    }

    fn store(&self, data: &mut Tag, tank: &TankInventory) -> Option<()> {
        if tank.capacity() != self.capacity {
            return None;
        }
        let Value::Compound(mut next) = tank.content_nbt() else {
            return None;
        };
        let mut content = match addon_tank_path::get(data, &self.field) {
            Some(Value::Compound(content)) => content.clone(),
            Some(_) => return None,
            None => HashMap::new(),
        };
        content.remove("Fluid");
        if let Some(fluid) = next.remove("Fluid") {
            content.insert("Fluid".into(), fluid);
        }
        addon_tank_path::set(data, &self.field, Value::Compound(content))?;
        Some(())
    }
}

type Tag = HashMap<String, Value>;
static HOST: OnceLock<Services> = OnceLock::new();
static DECLARED: Mutex<Option<HashMap<String, Spec>>> = Mutex::new(None);
static STATES: OnceLock<HashMap<u32, Spec>> = OnceLock::new();
static DECLARED_MULTIBLOCKS: Mutex<Vec<(String, FluidFilter)>> = Mutex::new(Vec::new());
static MULTIBLOCKS: OnceLock<HashMap<String, FluidFilter>> = OnceLock::new();
static DECLARED_PORTS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
static PORTS: OnceLock<HashMap<String, String>> = OnceLock::new();
static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    declare_state,
    declare_multiblock,
    declare_portable,
    use_multiblock,
    replaced_multiblock,
    multiblock_events,
};

unsafe extern "C" fn multiblock_events(
    world: abi::WorldRef,
    tick: u64,
    events: *const abi::ContentEvent,
    count: usize,
) {
    if count == 0 || events.is_null() {
        return;
    }
    let _ = catch_unwind(|| {
        // SAFETY: the add-on forwards its live host world and content event slice.
        unsafe {
            let events = std::slice::from_raw_parts(events, count);
            services::with_borrowed_world(world, |world| {
                crate::with_world(world, |kinetics| {
                    for event in events.iter().filter(|event| {
                        [event.state, event.previous]
                            .into_iter()
                            .any(|state| crate::portable_interface::fluid_port(state).is_some())
                    }) {
                        kinetics.portable_interfaces.event(world, event);
                    }
                    if events.iter().any(|event| {
                        super::runtime::is_tank(event.state)
                            || super::runtime::is_tank(event.previous)
                    }) {
                        kinetics.fluid_tanks.tick(world, tick, events);
                    }
                });
            });
        }
    });
}

unsafe extern "C" fn use_multiblock(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    context: *const abi::UseBlock,
) -> i32 {
    // SAFETY: the add-on forwards a borrowed host block-use callback.
    unsafe {
        moddedmc_api::interaction::dispatch_block_use(world, player, stack, context, |context| {
            super::runtime::use_item_on(context)
                .unwrap_or(moddedmc_api::interaction::BlockUseResult::Pass)
        })
    }
}

unsafe extern "C" fn replaced_multiblock(world: abi::WorldRef, event: *const abi::ContentEvent) {
    let _ = catch_unwind(|| {
        // SAFETY: the add-on lends the live event and world until return.
        if let Some(event) = unsafe { event.as_ref() } {
            unsafe {
                services::with_borrowed_world(world, |world| {
                    super::tank_connectivity::replaced(world, event)
                })
            };
        }
    });
}

unsafe extern "C" fn declare_portable(raw_id: abi::Str, raw_tank: abi::Str) -> bool {
    catch_unwind(|| {
        if [raw_id, raw_tank]
            .iter()
            .any(|raw| raw.ptr.is_null() || !(3..=256).contains(&raw.len))
        {
            return false;
        }
        // SAFETY: both identifiers are borrowed for this registration call.
        let (id, tank) = unsafe { (raw_id.str(), raw_tank.str()) };
        let (Some((owner, path)), Some((tank_owner, _))) =
            (id.split_once(':'), tank.split_once(':'))
        else {
            return false;
        };
        if owner.is_empty() || path.is_empty() || owner != tank_owner {
            return false;
        }
        let tanks = DECLARED_MULTIBLOCKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !tanks.iter().any(|(declared, _)| declared == tank) {
            return false;
        }
        let mut ports = DECLARED_PORTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if PORTS.get().is_some() {
            return false;
        }
        let Entry::Vacant(entry) = ports.get_or_insert_with(HashMap::new).entry(id.to_owned())
        else {
            return false;
        };
        entry.insert(tank.to_owned());
        true
    })
    .unwrap_or(false)
}

pub(crate) fn portable() -> &'static HashMap<String, String> {
    PORTS.get_or_init(|| {
        let mut declared = DECLARED_PORTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        declared.take().unwrap_or_default()
    })
}

unsafe extern "C" fn declare_multiblock(id: abi::Str, accepts: FluidFilter) -> bool {
    catch_unwind(|| {
        if id.ptr.is_null() || !(3..=256).contains(&id.len) {
            return false;
        }
        // SAFETY: the add-on borrows the identifier for this call.
        let id = unsafe { id.str() };
        let Some((namespace, path)) = id.split_once(':') else {
            return false;
        };
        if namespace.is_empty()
            || path.is_empty()
            || namespace == "create"
            || namespace == "minecraft"
        {
            return false;
        }
        let mut declared = DECLARED_MULTIBLOCKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if MULTIBLOCKS.get().is_some() || declared.iter().any(|(other, _)| other == id) {
            return false;
        }
        declared.push((id.to_owned(), accepts));
        true
    })
    .unwrap_or(false)
}

pub(super) fn multiblocks() -> &'static HashMap<String, FluidFilter> {
    MULTIBLOCKS.get_or_init(|| {
        let mut declared = DECLARED_MULTIBLOCKS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *declared).into_iter().collect()
    })
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = HOST.set(services::require_host()?);
    Ok(())
}

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    // SAFETY: immutable static table lives until process exit.
    unsafe { host.publish(registry, NAME, VERSION, (&raw const TABLE).cast()) }
}

unsafe extern "C" fn declare_state(
    selector: abi::Str,
    capacity: u32,
    faces: u8,
    field: abi::Str,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if selector.len > 1024 || field.len > 128 {
            return false;
        }
        // SAFETY: the caller lends both strings for this call.
        let (selector, field) = unsafe { (selector.str(), field.str()) };
        let spec = Spec {
            capacity,
            faces,
            field: field.to_owned(),
        };
        if !spec.valid() || !selector.contains(':') || selector.is_empty() {
            return false;
        }
        let mut declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        if STATES.get().is_some() {
            return false;
        }
        match declared
            .get_or_insert_with(HashMap::new)
            .entry(selector.to_owned())
        {
            Entry::Vacant(entry) => {
                entry.insert(spec);
                true
            }
            Entry::Occupied(entry) => *entry.get() == spec,
        }
    }))
    .unwrap_or(false)
}

pub(super) fn states(content: Content) -> &'static HashMap<u32, Spec> {
    STATES.get_or_init(|| {
        let declared = DECLARED.lock().unwrap_or_else(PoisonError::into_inner);
        let mut resolved: HashMap<u32, Option<Spec>> = HashMap::new();
        for (selector, spec) in declared.iter().flat_map(|map| map.iter()) {
            if let Some(state) = content.state(selector) {
                resolved
                    .entry(state)
                    .and_modify(|old| {
                        if old.as_ref() != Some(spec) {
                            *old = None;
                        }
                    })
                    .or_insert_with(|| Some(spec.clone()));
            }
        }
        resolved
            .into_iter()
            .filter_map(|(id, spec)| Some((id, spec?)))
            .collect()
    })
}

pub(super) fn spec(state: u32) -> Option<&'static Spec> {
    states(*crate::CONTENT.get()?).get(&state)
}

pub(super) struct Snapshot {
    pos: Pos,
    state: u32,
    entity: EntitySnapshot,
    data: Tag,
}

impl Snapshot {
    pub(super) fn load(world: World<'_>, pos: Pos, state: u32) -> Option<(Self, TankInventory)> {
        let entity = world.entity_snapshot(pos)?;
        if entity.state != state {
            return None;
        }
        let data = fastnbt::from_bytes(&entity.nbt).ok()?;
        let tank = spec(state)?.load(&data)?;
        Some((
            Self {
                pos,
                state,
                entity,
                data,
            },
            tank,
        ))
    }

    pub(super) fn save(&mut self, world: World<'_>, tank: &TankInventory) -> bool {
        let mut data = self.data.clone();
        if spec(self.state)
            .and_then(|spec| spec.store(&mut data, tank))
            .is_none()
        {
            return false;
        }
        let Ok(bytes) = fastnbt::to_bytes(&data) else {
            return false;
        };
        if !world.compare_entity(self.pos, &self.entity, &bytes) {
            return false;
        }
        // A source refund compares against the state just committed, not its
        // original preimage. Full NBT equality is checked by the host.
        self.entity.nbt = bytes;
        self.data = data;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fluids::{network::FluidHandler, pipe_connection::FluidStack};

    #[test]
    fn tank_codec_preserves_owner_fields_and_rejects_over_capacity() {
        let spec = Spec {
            capacity: 1000,
            faces: 0x3f,
            field: "TankContent".into(),
        };
        assert!(spec.valid());
        assert!((0..6).all(|face| spec.accessible(face)));
        assert!(!spec.accessible(6));
        let mut data = Tag::from([("fuelLevel".into(), Value::Int(2))]);
        let mut tank = spec.load(&data).unwrap();
        let fluid = FluidStack {
            id: "minecraft:lava".into(),
            amount: 1250,
            components: None,
        };
        assert_eq!(tank.fill(&fluid, true), 1000);
        assert_eq!(tank.amount(), 0);
        assert_eq!(tank.fill(&fluid, false), 1000);
        spec.store(&mut data, &tank).unwrap();
        assert_eq!(data.get("fuelLevel"), Some(&Value::Int(2)));
        assert_eq!(spec.load(&data).unwrap().amount(), 1000);
        let Value::Compound(content) = data.get_mut("TankContent").unwrap() else {
            panic!()
        };
        let Value::Compound(fluid) = content.get_mut("Fluid").unwrap() else {
            panic!()
        };
        fluid.insert("amount".into(), Value::Int(1001));
        assert!(spec.load(&data).is_none());
    }

    #[test]
    fn nested_smart_tank_path_preserves_level_and_other_behaviour_data() {
        let spec = Spec {
            capacity: 1000,
            faces: 0x3e,
            field: "Tanks[0].TankContent".into(),
        };
        assert!(spec.valid());
        let mut data = Tag::from([(
            "Tanks".into(),
            Value::List(vec![Value::Compound(Tag::from([
                ("TankContent".into(), Value::Compound(Tag::new())),
                (
                    "Level".into(),
                    Value::Compound(Tag::from([("Value".into(), Value::Float(0.5))])),
                ),
                ("Custom".into(), Value::Int(7)),
            ]))]),
        )]);
        let mut tank = spec.load(&data).unwrap();
        let fluid = FluidStack {
            id: "minecraft:water".into(),
            amount: 500,
            components: None,
        };
        assert_eq!(tank.fill(&fluid, false), 500);
        spec.store(&mut data, &tank).unwrap();
        let Value::List(tanks) = data.get("Tanks").unwrap() else {
            panic!()
        };
        let Value::Compound(segment) = &tanks[0] else {
            panic!()
        };
        assert_eq!(segment.get("Custom"), Some(&Value::Int(7)));
        assert_eq!(
            segment.get("Level"),
            Some(&Value::Compound(Tag::from([(
                "Value".into(),
                Value::Float(0.5)
            )])))
        );
        let Value::Compound(content) = segment.get("TankContent").unwrap() else {
            panic!()
        };
        assert_eq!(
            content.get("Fluid"),
            Some(&Value::Compound(Tag::from([
                ("id".into(), Value::String("minecraft:water".into())),
                ("amount".into(), Value::Int(500)),
            ])))
        );
        assert_eq!(spec.load(&data).unwrap().amount(), 500);
    }
}
