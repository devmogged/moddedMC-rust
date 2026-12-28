use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockUpdate, Content, Placement, ShapeBox, State, UNLOADED_STATE, World,
    },
    interaction::{BlockUseResult, RedstoneQuery, UseBlock},
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTENT, DIRECTIONS, STONE, StateIds,
    contraption::Blocks,
    door_control::{self, DoorControl},
    kinetics::{FACES, Kind, Kinetics, face_axis, offset},
};

pub const ID: &str = "create:elevator_pulley";
pub const CONTACT: &str = "create:redstone_contact";
const ELEVATOR_CONTACT: &str = "create:elevator_contact";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Contact {
    facing: u8,
    elevator: bool,
    powered: bool,
    powering: bool,
    calling: bool,
}

impl Contact {
    fn properties(self) -> String {
        let facing = DIRECTIONS[usize::from(self.facing)];
        if self.elevator {
            format!(
                "facing={facing},powered={},powering={},calling={}",
                self.powered, self.powering, self.calling
            )
        } else {
            format!("facing={facing},powered={}", self.powered)
        }
    }

    fn block(self) -> &'static str {
        if self.elevator {
            ELEVATOR_CONTACT
        } else {
            CONTACT
        }
    }

    fn state(self) -> Option<u32> {
        CONTENT
            .get()?
            .state(&format!("{}[{}]", self.block(), self.properties()))
    }

    fn source(self) -> bool {
        if self.elevator {
            self.powering
        } else {
            self.powered
        }
    }

    // Both released contact blocks connect wire on every real side except
    // their front, independently of the output signal being currently on.
    fn wire_connects(self, direction: u8) -> bool {
        direction < 6 && self.facing != direction ^ 1
    }
}

fn contacts(elevator: bool) -> Vec<Contact> {
    let faces = if elevator {
        [3, 2, 4, 5, 0, 1]
    } else {
        [1, 0, 2, 3, 4, 5]
    };
    let mut states = Vec::new();
    for facing in faces {
        for powered in [false, true] {
            for &powering in if elevator {
                &[false, true][..]
            } else {
                &[false]
            } {
                for &calling in if elevator {
                    &[false, true][..]
                } else {
                    &[false]
                } {
                    states.push(Contact {
                        facing,
                        elevator,
                        powered,
                        powering,
                        calling,
                    });
                }
            }
        }
    }
    states
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let model = "create:block/elevator_pulley/block";
    // AllShapes.ELEVATOR_PULLEY, oriented along the shaft axis.
    let x = [
        ShapeBox {
            min: [0, 0, 0],
            max: [2, 16, 16],
        },
        ShapeBox {
            min: [14, 0, 0],
            max: [16, 16, 16],
        },
        ShapeBox {
            min: [2, 0, 2],
            max: [14, 14, 14],
        },
    ];
    let z = [
        ShapeBox {
            min: [0, 0, 0],
            max: [16, 16, 2],
        },
        ShapeBox {
            min: [0, 0, 14],
            max: [16, 16, 16],
        },
        x[2],
    ];
    let facings = [
        ("north", 0, &x),
        ("east", 90, &z),
        ("south", 180, &x),
        ("west", 270, &z),
    ];
    let selectors = facings.map(|(facing, _, _)| format!("facing={facing}"));
    let states = std::array::from_fn::<_, 4, _>(|i| State {
        properties: &selectors[i],
        physical: STONE,
        model,
        rotating_model: "",
        x: 0,
        y: facings[i].1,
        orientation: crate::relay_orientation(if i % 2 == 0 { 0 } else { 2 }),
        shape: facings[i].2,
    });
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Elevator Pulley",
            entity: ID,
            item_model: "create:item/elevator_pulley",
            states: &states,
        },
        Some(crate::placed_state),
    )?;

    for (elevator, id, name, item) in [
        (
            false,
            CONTACT,
            "Redstone Contact",
            "create:block/redstone_contact/block",
        ),
        (true, ELEVATOR_CONTACT, "Elevator Contact", ""),
    ] {
        let contacts = contacts(elevator);
        let selectors: Vec<_> = contacts
            .iter()
            .map(|contact| contact.properties())
            .collect();
        let states: Vec<_> = contacts
            .iter()
            .zip(&selectors)
            .map(|(contact, selector)| {
                let (x, y) = [(180, 0), (0, 0), (90, 0), (90, 180), (90, 270), (90, 90)]
                    [usize::from(contact.facing)];
                let model = match (elevator, contact.source(), contact.calling) {
                    (true, true, _) => "create:block/elevator_contact/block_powered",
                    (true, false, true) => "create:block/elevator_contact/block_dim",
                    (true, false, false) => "create:block/elevator_contact/block",
                    (false, true, _) => "create:block/redstone_contact/block_powered",
                    (false, false, _) => "create:block/redstone_contact/block",
                };
                State {
                    properties: selector,
                    physical: STONE,
                    model,
                    rotating_model: "",
                    x,
                    y,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                }
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id,
                display_name: name,
                entity: if elevator { id } else { "" },
                item_model: item,
                states: &states,
            },
            if elevator {
                None
            } else {
                Some(crate::placed_state)
            },
        )?;
    }
    Ok(())
}

pub fn add_states(content: Content, ids: &mut StateIds) {
    for (facing, name) in DIRECTIONS.iter().enumerate().skip(2) {
        ids.add(
            content,
            ID,
            &format!("facing={name}"),
            Some(Kind::Elevator(facing as u8)),
        );
    }
    for contact in contacts(false).into_iter().chain(contacts(true)) {
        ids.add(content, contact.block(), &contact.properties(), None);
        if let Some(id) = contact.state() {
            ids.contacts.insert(id, contact);
        }
    }
}

pub fn placed_pulley(yaw: f32) -> Option<u32> {
    let look = crate::nearest_looking_direction(yaw, 0.0);
    CONTENT.get()?.state(&format!(
        "{ID}[facing={}]",
        DIRECTIONS[usize::from(look ^ 1)]
    ))
}

pub fn placed_contact(args: &Placement<'_>, look: u8, states: &StateIds) -> Option<u32> {
    let toward_support = args.face ^ 1;
    let facing =
        if args.sneak || has_valid_contact(args.world, states, args.position, toward_support) {
            toward_support
        } else {
            look ^ 1
        };
    Contact {
        facing,
        elevator: false,
        powered: has_valid_contact(args.world, states, args.position, facing),
        powering: false,
        calling: false,
    }
    .state()
}

pub(crate) fn player_placed(world: World<'_>, pos: Pos, state: u32, states: &StateIds) {
    let Some(mut contact) = states.contacts.get(&state).copied() else {
        return;
    };
    if !contact.elevator && column_exists(world, states, pos, contact.facing) {
        contact.elevator = true;
        contact.powering = contact.powered;
        contact.powered = world.has_neighbor_signal(pos);
        write_contact(world, pos, contact, content::UPDATE_ALL);
    }
}

fn column_exists(world: World<'_>, states: &StateIds, pos: Pos, facing: u8) -> bool {
    if facing < 2 {
        return false;
    }
    crate::with_world(world, |kinetics| {
        kinetics
            .iter_kind(crate::kinetics::KindBucket::Elevator)
            .filter_map(|pos| kinetics.get(pos)?.pulley.as_ref())
            .any(|pulley| pulley.is_in_elevator_column(pos, facing))
    }) || column_floors(world, states, pos, facing).any(|floor| floor != pos)
}

fn column_floors(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    facing: u8,
) -> impl Iterator<Item = Pos> {
    column_contacts(world, states, pos, facing)
        .filter_map(|(at, contact)| contact.elevator.then_some(at))
}

fn column_contacts(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    facing: u8,
) -> impl Iterator<Item = (Pos, Contact)> {
    let positions: Vec<_> = moddedmc_api::worldgen_lookup::require()
        .ok()
        .and_then(|lookup| lookup.height_bounds(world))
        .into_iter()
        .flat_map(|(min, max)| (min..max).map(|y| Pos { y, ..pos }))
        .collect();
    let mut ids = vec![UNLOADED_STATE; positions.len()];
    world.read(&positions, &mut ids);
    positions
        .into_iter()
        .zip(ids)
        .filter_map(move |(at, state)| {
            let contact = *states.contacts.get(&state)?;
            (contact.facing == facing).then_some((at, contact))
        })
}

pub(crate) fn rotated_contact(world: World<'_>, pos: Pos, state: u32) -> Option<u32> {
    let states = crate::states()?;
    let mut contact = *states.contacts.get(&state)?;
    let elevator = column_exists(world, states, pos, contact.facing);
    if elevator != contact.elevator {
        contact.elevator = elevator;
        contact.calling = false;
        contact.powering = elevator && has_valid_contact(world, states, pos, contact.facing);
    }
    contact.state()
}

fn read_contact(world: World<'_>, states: &StateIds, position: Pos) -> Option<Contact> {
    let mut ids = [UNLOADED_STATE];
    world.read(&[position], &mut ids);
    states.contacts.get(&ids[0]).copied()
}

fn has_valid_contact(world: World<'_>, states: &StateIds, position: Pos, facing: u8) -> bool {
    read_contact(world, states, offset(position, FACES[usize::from(facing)]))
        .is_some_and(|contact| contact.facing == facing ^ 1)
}

fn write_contact(world: World<'_>, position: Pos, contact: Contact, flags: u8) -> bool {
    contact.state().is_some_and(|state| {
        world.write(&[BlockUpdate {
            position,
            state,
            flags,
        }]) == 1
    })
}

pub(crate) fn plain_contact_matches(world: World<'_>, position: Pos, facing: u8) -> Option<bool> {
    let state = world.block_state(position)?;
    Some(
        crate::states()?
            .contacts
            .get(&state)
            .is_some_and(|contact| !contact.elevator && contact.facing == facing),
    )
}

pub(crate) fn refresh_plain_contact(world: World<'_>, pos: Pos, facing: u8) {
    let Some(states) = crate::states() else {
        return;
    };
    let Some(expected) = world.block_state(pos) else {
        return;
    };
    let Some(mut contact) = states.contacts.get(&expected).copied() else {
        return;
    };
    if contact.elevator || contact.facing != facing {
        return;
    }
    let powered = has_valid_contact(world, states, pos, facing)
        || crate::mounted_contacts::powered(world, pos, facing);
    if powered != contact.powered {
        contact.powered = powered;
        if let Some(next) = contact.state() {
            world.compare_state(pos, expected, next);
        }
    }
}

pub fn event(world: World<'_>, states: &StateIds, event: &content::ContentEvent) {
    if event.reason == content::UNLOADED
        || !(states.contacts.contains_key(&event.state)
            || states.contacts.contains_key(&event.previous))
    {
        return;
    }
    for position in
        std::iter::once(event.position).chain(FACES.map(|face| offset(event.position, face)))
    {
        if let Some(mut contact) =
            read_contact(world, states, position).filter(|contact| !contact.elevator)
        {
            let powered = has_valid_contact(world, states, position, contact.facing)
                || crate::mounted_contacts::powered(world, position, contact.facing);
            if powered != contact.powered {
                contact.powered = powered;
                write_contact(world, position, contact, content::UPDATE_ALL);
            }
        }
    }
}

pub(crate) fn sync_floors(
    world: World<'_>,
    states: &StateIds,
    kinetics: &mut Kinetics,
    events: &[content::ContentEvent],
) {
    let changed: Vec<_> = events
        .iter()
        .filter_map(|event| {
            let contact = |state| {
                states
                    .contacts
                    .get(&state)
                    .filter(|contact| contact.elevator)
                    .map(|contact| contact.facing)
            };
            let before = contact(event.previous);
            let after = contact(event.state);
            (matches!(
                event.reason,
                content::STATE_CHANGED | content::MOVED_STATE_CHANGED | content::LOADED
            ) && (before != after || (after.is_some() && event.reason == content::LOADED)))
                .then_some(event.position)
        })
        .collect();
    if changed.is_empty() {
        return;
    }
    let elevators = kinetics.take_positions_of(crate::kinetics::KindBucket::Elevator);
    for &pos in &elevators {
        let Some(be) = kinetics.get_mut(pos) else {
            continue;
        };
        if let Some(pulley) = &mut be.pulley {
            be.dirty |= pulley.sync_elevator_floors(world, states, &changed);
        }
    }
    kinetics.recycle_positions(elevators);
    for pos in changed {
        let Some(contact) = read_contact(world, states, pos).filter(|contact| contact.elevator)
        else {
            continue;
        };
        if contact_data(world, states, pos, contact.facing).is_some_and(|(_, fields)| {
            !matches!(fields.get("ShortName"), Some(Value::String(name)) if !name.trim().is_empty())
        }) {
            init_floor_names(world, states, contact.facing, column_floors(world, states, pos, contact.facing));
        }
    }
}

pub(crate) fn use_contact(context: &UseBlock<'_>, states: &StateIds) -> Option<BlockUseResult> {
    if states.contacts.get(&context.state)?.elevator {
        door_control::use_block(context)
    } else {
        None
    }
}

pub fn connects(id: u32, direction: u8) -> bool {
    crate::states()
        .and_then(|states| states.contacts.get(&id))
        .is_some_and(|contact| contact.wire_connects(direction))
}

pub fn signal(query: &RedstoneQuery<'_>) -> u8 {
    let Some(states) = crate::states() else {
        return 0;
    };
    let Some(contact) = states.contacts.get(&query.state) else {
        return 0;
    };
    if query.direct || !contact.source() || usize::from(query.direction) >= FACES.len() {
        return 0;
    }
    let target = offset(query.position, FACES[usize::from(query.direction ^ 1)]);
    if contact.elevator {
        if read_contact(query.world, states, target).is_some_and(|target| target.elevator) {
            return 0;
        }
    } else if contact.facing == query.direction ^ 1 {
        return 0;
    }
    15
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ElevatorMotion {
    pub column: [i32; 2],
    pub contact_y: i32,
    side: u8,
    floors: Vec<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reachable: Option<[i32; 2]>,
    pub target: i32,
    pub arrived: bool,
    #[serde(default)]
    pub(crate) door_moved: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_reported_floor: Option<i32>,
}

impl ElevatorMotion {
    pub(crate) fn is_in_column(&self, pos: Pos, facing: u8) -> bool {
        [pos.x, pos.z] == self.column && facing == self.side
    }

    pub(crate) fn sync_floors(
        &mut self,
        world: World<'_>,
        states: &StateIds,
        changed: &[Pos],
    ) -> bool {
        let mut dirty = false;
        let mut added = false;
        for &pos in changed {
            if [pos.x, pos.z] != self.column {
                continue;
            }
            let valid = read_contact(world, states, pos)
                .is_some_and(|contact| contact.elevator && contact.facing == self.side);
            match self.floors.binary_search(&pos.y) {
                Ok(index) if !valid => {
                    self.floors.remove(index);
                    dirty = true;
                }
                Err(index) if valid => {
                    self.floors.insert(index, pos.y);
                    added = true;
                }
                _ => {}
            }
        }
        if added {
            self.init_floor_names(world, states);
            self.last_reported_floor = None;
        }
        dirty || added
    }

    pub fn from_blocks(blocks: &Blocks, anchor: Pos) -> Option<Self> {
        let mut contacts = blocks.block_list.iter().filter_map(|block| {
            let entry = blocks.palette.get(block.palette_index())?;
            let name = entry.properties.get("facing")?;
            let facing = DIRECTIONS.iter().position(|direction| direction == name)?;
            (entry.name == CONTACT && facing >= 2).then_some((block.local_pos(), facing))
        });
        let (local, facing) = contacts.next()?;
        if contacts.next().is_some() {
            return None;
        }
        let contact = offset(offset(anchor, local), FACES[facing]);
        Some(Self {
            column: [contact.x, contact.z],
            contact_y: local[1],
            side: facing as u8 ^ 1,
            floors: Vec::new(),
            reachable: None,
            target: contact.y,
            arrived: true,
            door_moved: false,
            last_reported_floor: None,
        })
    }

    pub fn same_column(&self, other: &Self) -> bool {
        self.column == other.column && self.side == other.side
    }

    fn at(&self, y: i32) -> Pos {
        let [x, z] = self.column;
        Pos { x, y, z }
    }

    pub fn gather_all(
        &mut self,
        world: World<'_>,
        states: &StateIds,
        top: i32,
        range: i32,
    ) -> bool {
        let mut state = [UNLOADED_STATE];
        world.read(&[self.at(self.target)], &mut state);
        if state[0] == UNLOADED_STATE {
            return false;
        }
        self.reachable = Some([top - range, top]);
        self.floors = column_contacts(world, states, self.at(top), self.side)
            .filter_map(|(pos, mut contact)| {
                if contact.elevator {
                    return Some(pos.y);
                }
                contact.elevator = true;
                contact.powering = contact.powered;
                contact.powered = world.has_neighbor_signal(pos);
                write_contact(world, pos, contact, content::UPDATE_ALL).then_some(pos.y)
            })
            .collect();
        self.init_floor_names(world, states);
        true
    }

    pub(crate) fn needs_survey(&self) -> bool {
        self.reachable.is_none()
    }

    fn can_reach(&self, y: i32) -> bool {
        self.reachable
            .is_some_and(|[low, high]| (low..=high).contains(&y))
    }

    pub(crate) fn reachable_target(&self) -> Option<i32> {
        self.can_reach(self.target).then_some(self.target)
    }

    fn init_floor_names(&self, world: World<'_>, states: &StateIds) {
        init_floor_names(
            world,
            states,
            self.side,
            self.floors.iter().map(|&y| self.at(y)),
        );
    }

    /// Broadcast the name of the visited floor to every contact in this column.
    /// Intermediate floors are reported too, not just the requested destination.
    pub(crate) fn report_floor(
        &mut self,
        world: World<'_>,
        states: &StateIds,
        y: i32,
        links: &mut crate::display_link::Active,
    ) -> bool {
        if self.last_reported_floor == Some(y) || !self.floors.contains(&y) {
            return false;
        }
        if self.last_reported_floor.is_none() {
            self.init_floor_names(world, states);
        }
        let Some((_, fields)) = contact_data(world, states, self.at(y), self.side) else {
            return false;
        };
        let Some(Value::String(name)) = fields.get("ShortName") else {
            return false;
        };
        let name = Value::String(name.clone());
        for &floor in &self.floors {
            let Some((before, mut fields)) = contact_data(world, states, self.at(floor), self.side)
            else {
                continue;
            };
            if fields.get("LastReportedCurrentFloor") == Some(&name) {
                continue;
            }
            fields.insert("LastReportedCurrentFloor".into(), name.clone());
            let pos = self.at(floor);
            if fastnbt::to_bytes(&fields)
                .is_ok_and(|bytes| world.compare_entity(pos, &before, &bytes))
            {
                links.notify_source(world, states, pos);
            }
        }
        self.last_reported_floor = Some(y);
        true
    }

    pub fn update_calls(&mut self, world: World<'_>, states: &StateIds) {
        let mut called = None;
        for &y in &self.floors {
            let pos = self.at(y);
            let Some(mut contact) = read_contact(world, states, pos) else {
                continue;
            };
            if !contact.elevator || contact.facing != self.side {
                continue;
            }
            let powered = world.has_neighbor_signal(pos);
            if contact.powered != powered {
                contact.powered = powered;
                if powered && !contact.calling {
                    called = Some(y);
                }
                write_contact(world, pos, contact, content::UPDATE_CLIENTS);
            }
        }
        if let Some(y) = called {
            self.call_floor(world, states, y);
        }
    }

    fn call_floor(&mut self, world: World<'_>, states: &StateIds, y: i32) {
        self.target = y;
        self.arrived = false;
        for &floor in &self.floors {
            let pos = self.at(floor);
            if let Some(mut contact) = read_contact(world, states, pos)
                && contact.elevator
                && contact.facing == self.side
            {
                contact.calling = floor == y;
                if floor != y {
                    contact.powering = has_valid_contact(world, states, pos, self.side);
                }
                write_contact(world, pos, contact, content::UPDATE_ALL);
            }
        }
    }

    pub(crate) fn request_floor(&mut self, world: World<'_>, states: &StateIds, y: i32) -> bool {
        if y == self.target
            || !self.can_reach(y)
            || !self.floors.contains(&y)
            || contact_data(world, states, self.at(y), self.side).is_none()
        {
            return false;
        }
        self.call_floor(world, states, y);
        true
    }

    pub(crate) fn floor_menu_entries(
        &self,
        world: World<'_>,
        states: &StateIds,
    ) -> Vec<(i32, String, String, bool)> {
        self.floors
            .iter()
            .filter_map(|&y| {
                let (_, data) = contact_data(world, states, self.at(y), self.side)?;
                let short = match data.get("ShortName") {
                    Some(Value::String(name)) if !name.is_empty() => name.clone(),
                    _ => y.to_string(),
                };
                let long = match data.get("LongName") {
                    Some(Value::String(name)) => name.clone(),
                    _ => String::new(),
                };
                let reachable = self.can_reach(y);
                let long = if reachable {
                    long
                } else {
                    "Unreachable".into()
                };
                Some((y, short, long, reachable))
            })
            .collect()
    }

    pub(crate) fn door_control(&self, world: World<'_>, states: &StateIds, y: i32) -> DoorControl {
        let pos = self.at(y);
        if read_contact(world, states, pos)
            .is_some_and(|contact| contact.elevator && contact.facing == self.side)
        {
            DoorControl::at(world, pos, ELEVATOR_CONTACT).unwrap_or(DoorControl::None)
        } else {
            DoorControl::None
        }
    }

    pub fn trigger_contact(&self, world: World<'_>, states: &StateIds, y: i32, powered: bool) {
        let pos = self.at(y);
        if let Some(mut contact) = read_contact(world, states, pos)
            && contact.elevator
            && contact.facing == self.side
            && contact.powering != powered
        {
            contact.powering = powered;
            write_contact(world, pos, contact, content::UPDATE_ALL);
        }
    }
}

fn contact_data(
    world: World<'_>,
    states: &StateIds,
    pos: Pos,
    facing: u8,
) -> Option<(content::EntitySnapshot, crate::filtering::Compound)> {
    let before = world.entity_snapshot(pos)?;
    let contact = states.contacts.get(&before.state)?;
    if !contact.elevator || contact.facing != facing {
        return None;
    }
    let fields = fastnbt::from_bytes(&before.nbt).ok()?;
    Some((before, fields))
}

fn init_floor_names(
    world: World<'_>,
    states: &StateIds,
    facing: u8,
    floors: impl Iterator<Item = Pos>,
) {
    let contacts: Vec<_> = floors
        .map(|pos| (pos, contact_data(world, states, pos, facing)))
        .collect();
    let mut names: Vec<_> = contacts
        .iter()
        .map(|(_, contact)| {
            let (_, fields) = contact.as_ref()?;
            Some(match fields.get("ShortName") {
                Some(Value::String(name)) => name.clone(),
                _ => String::new(),
            })
        })
        .collect();
    if !names.iter().flatten().any(|name| name.trim().is_empty()) {
        return;
    }
    init_names(&mut names);
    for ((pos, contact), name) in contacts.into_iter().zip(names) {
        let (Some((before, mut fields)), Some(name)) = (contact, name) else {
            continue;
        };
        let name = Value::String(name);
        if fields.get("ShortName") == Some(&name) {
            continue;
        }
        fields.insert("ShortName".into(), name);
        fields
            .entry("LongName".into())
            .or_insert_with(|| Value::String(String::new()));
        if let Ok(bytes) = fastnbt::to_bytes(&fields) {
            world.compare_entity(pos, &before, &bytes);
        }
    }
}

/// ElevatorColumn.initNames: number blank contacts from the nearest numeric
/// names, retain nonnumeric labels, and clear a conflicting later numeric name.
fn init_names(names: &mut [Option<String>]) {
    let mut previous: Option<i32> = None;
    for i in 0..names.len() {
        let Some(name) = &names[i] else {
            continue;
        };
        let mut current = if name.trim().is_empty() {
            None
        } else {
            let Ok(level) = name.parse::<i32>() else {
                continue;
            };
            Some(level)
        };
        if let Some(level) = previous {
            current = Some(level.wrapping_add(1));
        }
        let mut next = None;
        for name in &mut names[i + 1..] {
            let Some(level) = name.as_ref().and_then(|name| name.parse::<i32>().ok()) else {
                continue;
            };
            if current.is_some_and(|current| current >= level) {
                *name = Some(String::new());
                break;
            }
            next = Some(level);
            break;
        }
        let level = current.unwrap_or_else(|| next.map_or(0, |level| level.wrapping_sub(1)));
        names[i] = Some(level.to_string());
        previous = Some(level);
    }
}

/// ElevatorPulleyBlockEntity.getMovementSpeed.
pub fn movement_speed(rpm: f32, diff: f32, previous: f32) -> f32 {
    let limit = (rpm * 2.0 / 512.0).abs().min(1.99);
    let acceleration = 0.0075 + limit * (0.0175 - 0.0075);
    let deceleration = (2.0 * diff.abs() * acceleration).sqrt();
    diff.clamp(-limit, limit)
        .clamp(previous - acceleration, previous + acceleration)
        .clamp(-deceleration, deceleration)
}

pub const fn shaft_axis(facing: u8) -> u8 {
    face_axis(facing) ^ 2
}

#[cfg(test)]
mod wire_tests {
    use super::*;

    #[test]
    fn released_contact_wire_shape_is_independent_of_signal() {
        for elevator in [false, true] {
            for contact in contacts(elevator) {
                for direction in 0..6 {
                    assert_eq!(
                        contact.wire_connects(direction),
                        contact.facing != direction ^ 1,
                    );
                }
                assert!(!contact.wire_connects(6));
                assert_eq!(
                    contact.source(),
                    if elevator { contact.powering } else { contact.powered },
                );
            }
        }
    }
}
