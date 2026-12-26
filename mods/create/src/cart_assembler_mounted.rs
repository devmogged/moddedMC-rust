//! Mounted cargo belongs to one actual native cart UUID. Its views are
//! transient, its assembled blocks remain in the ordinary world save.
use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    sync::{
        Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    block_output::ArchiveEdit,
    content::World,
    entities::{self, EntitiesExtension, Entity},
    mobs::{self, MobsExtension},
    native_minecarts::{self, Minecarts},
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};

use crate::{
    Kinetics,
    cart_assembler_movement::{Mode, Orientation, rail_tangent, turning_width},
    cart_assembler_rail,
    contraption::{
        BlockMovementChecks, Blocks, ContraptionDisplays, MAX_ASSEMBLY_DATA_BYTES, NativeCellEdit,
        StructureTransform,
    },
};

mod paired;
pub(crate) mod portable;

type CartId = [u8; 16];

static SAVE: OnceLock<(SavedData, Minecarts, Key)> = OnceLock::new();
type WorldPassages = HashMap<usize, Pending>;
static PASSAGES: Mutex<Option<WorldPassages>> = Mutex::new(None);
static HAS_PASSAGES: AtomicBool = AtomicBool::new(false);
const CART_UPDATE_DELAY: u64 = 8;
const MARKER: &str = "create:mounted_cart";
const POSE: &str = "create:mounted_cart_orientation";

#[derive(Clone, Copy)]
struct Passage {
    world: usize,
    pos: Pos,
    state: u32,
    incarnation: u64,
    cart: CartId,
    axis: u8,
}

#[derive(Default)]
struct Pending {
    seen: HashSet<(Pos, CartId)>,
    ordered: Vec<Passage>,
    settled: HashSet<CartId>,
    structural_release: HashSet<CartId>,
    refresh: bool,
}

impl Pending {
    fn push(&mut self, passage: Passage) {
        if self.seen.insert((passage.pos, passage.cart)) {
            self.ordered.push(passage);
        }
    }
}

fn with_pending(world: usize, update: impl FnOnce(&mut Pending)) {
    let mut pending = PASSAGES.lock().unwrap_or_else(PoisonError::into_inner);
    update(
        pending
            .get_or_insert_with(HashMap::new)
            .entry(world)
            .or_default(),
    );
    HAS_PASSAGES.store(true, Ordering::Release);
}

fn note(passage: Passage) {
    with_pending(passage.world, |pending| pending.push(passage));
}

pub(crate) fn request_structural_release(world: World<'_>, clicked: CartId) -> bool {
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    let Some((_, archive)) = read(world) else {
        return false;
    };
    let Some(load) = archive
        .loads
        .iter()
        .find(|load| load.dimension == dimension && load.mate.is_some() && load.owns(clicked))
    else {
        return false;
    };
    with_pending(world.id(), |pending| {
        pending.structural_release.insert(load.cart);
    });
    true
}

pub(crate) fn structural_connections(world: World<'_>) -> Vec<(CartId, CartId, i32)> {
    let Some(dimension) = world.dimension_id() else {
        return Vec::new();
    };
    let Some((_, archive)) = read(world) else {
        return Vec::new();
    };
    archive
        .loads
        .into_iter()
        .filter_map(|load| {
            if load.dimension != dimension {
                return None;
            }
            let mate = load.mate?;
            Some((load.cart, mate.id, mate.length() as i32))
        })
        .collect()
}

fn passages(world: World<'_>) -> Pending {
    if !HAS_PASSAGES.load(Ordering::Acquire) {
        return Pending::default();
    }
    let mut pending = PASSAGES.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(worlds) = pending.as_mut() else {
        return Pending::default();
    };
    let notices = worlds.remove(&world.id()).unwrap_or_default();
    HAS_PASSAGES.store(!worlds.is_empty(), Ordering::Release);
    notices
}

pub(super) mod cart_uuid {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::CartId;

    pub(crate) fn serialize<S: Serializer>(
        uuid: &CartId,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        crate::advancements::encode_owner(*uuid).serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<CartId, D::Error> {
        let words = fastnbt::IntArray::deserialize(deserializer)?;
        crate::advancements::decode_owner(&words)
            .ok_or_else(|| serde::de::Error::custom("cart UUID must contain four words"))
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct Load {
    #[serde(with = "cart_uuid")]
    cart: CartId,
    dimension: String,
    origin: [i32; 3],
    from_heading: u8,
    #[serde(default)]
    mode: Mode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placed_heading: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capture: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mate: Option<paired::Mate>,
    blocks: Blocks,
}

impl Load {
    fn owns(&self, cart: CartId) -> bool {
        self.cart == cart || self.mate.as_ref().is_some_and(|mate| mate.id == cart)
    }
}

#[derive(Default, Deserialize, Serialize)]
struct MountedArchive {
    // A named compound wrapper is required by the native NBT codec.
    loads: Vec<Load>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reserved: Vec<Reservation>,
}

#[derive(Deserialize, Serialize)]
struct Reservation {
    #[serde(with = "cart_uuid")]
    cart: CartId,
    dimension: String,
}

#[derive(PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Marker {
    cart: String,
    dimension: String,
}

impl Marker {
    fn new(cart: CartId, dimension: &str) -> Self {
        let mut id = String::with_capacity(36);
        for (index, byte) in cart.into_iter().enumerate() {
            if matches!(index, 4 | 6 | 8 | 10) {
                id.push('-');
            }
            let _ = write!(id, "{byte:02x}");
        }
        Self {
            cart: id,
            dimension: dimension.to_owned(),
        }
    }

    fn matches(&self, existing: &[u8]) -> bool {
        fastnbt::from_bytes::<Self>(existing).is_ok_and(|actual| actual == *self)
    }
}

fn read(world: World<'_>) -> Option<(Option<Vec<u8>>, MountedArchive)> {
    let (save, _, key) = *SAVE.get()?;
    let image = save.read(&world, key);
    let archive = match &image {
        Some(bytes) => fastnbt::from_bytes(bytes).ok()?,
        None => MountedArchive::default(),
    };
    Some((image, archive))
}

fn reserve(
    world: World<'_>,
    cart: Entity<'_>,
    id: CartId,
    dim: &str,
) -> Option<(Vec<u8>, MountedArchive)> {
    let &(save, _, key) = SAVE.get()?;
    let (before, mut archive) = read(world)?;
    if archive.loads.iter().any(|load| load.owns(id)) {
        return None;
    }
    let marker = Marker::new(id, dim);
    let existing = cart.data(MARKER);
    if before.is_none() && existing.is_some() {
        // A bound marker was created only after its archive was initialized.
        // A missing read is not authority to initialize it over live cargo.
        return None;
    }
    if let Some(reserved) = archive.reserved.iter().find(|pending| pending.cart == id) {
        return (reserved.dimension == dim && marker.matches(existing.as_deref()?))
            .then_some((before?, archive));
    }
    // A leftover marker without a load has no authority after settlement.
    if let Some(existing) = existing
        && (!marker.matches(&existing) || !cart.set_data(MARKER, &[]))
    {
        return None;
    }
    let before = match before {
        Some(bytes) => bytes,
        None => {
            let empty = fastnbt::to_bytes(&archive).ok()?;
            (save.commit(&world, key, &empty) == Some(true)).then_some(empty)?
        }
    };
    archive.reserved.push(Reservation {
        cart: id,
        dimension: dim.to_owned(),
    });
    let bytes = fastnbt::to_bytes(&archive).ok()?;
    let mark = fastnbt::to_bytes(&marker).ok()?;
    // This decision binds the exact native cart but does not own any terrain.
    cart.compare_data_archive(MARKER, &[], &mark, key, &before, &bytes)
        .then_some((bytes, archive))
}

unsafe extern "C" fn on_passage(raw: *const abi::NativeRailPass) {
    // SAFETY: the registry callback receives a borrowed, initialized POD.
    let Some(event) = (unsafe { raw.as_ref() }) else {
        return;
    };
    note(Passage {
        world: event.world,
        pos: event.pos,
        state: event.state,
        incarnation: event.incarnation,
        cart: event.cart,
        axis: event.axis,
    });
}

pub(crate) fn pending(world: World<'_>) -> bool {
    HAS_PASSAGES.load(Ordering::Acquire)
        && PASSAGES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|worlds| worlds.contains_key(&world.id()))
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    crate::cart_assembler_movement::register()?;
    let Ok(rails) = native_minecarts::require() else {
        return Ok(());
    };
    if rails.require_straight_rails().is_err() || rails.require_pre_destroy().is_err() {
        // The stationary content already exists on the previous host. Do
        // not enable mounted cargo without its native recovery boundary.
        return Ok(());
    }
    for extension in [EntitiesExtension::Data, EntitiesExtension::JournaledData] {
        entities::require()
            .and_then(|entities| entities.require_extension(extension))
            .map_err(|_| RegistrationError::InvalidDefinition)?;
    }
    mobs::require()
        .and_then(|mobs| mobs.require_extension(MobsExtension::Taming))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    let save = saved_data::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let key = save.register(registry, "cart_assembler_mounted")?;
    rails.register_straight_rail(registry, cart_assembler_rail::ID, on_passage)?;
    rails.register_pre_destroy(registry, MARKER, key, before_destroy)?;
    SAVE.set((save, rails, key))
        .map_err(|_| RegistrationError::DuplicateId)
}

pub(crate) fn has_saved_data(world: World<'_>) -> bool {
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    read(world)
        .is_some_and(|(_, archive)| archive.loads.iter().any(|load| load.dimension == dimension))
}

struct Ride {
    load: Load,
    displays: ContraptionDisplays,
    furnace_empty: bool,
    position: Option<[f64; 3]>,
    pair_angle: Option<f32>,
    dispensing_frame: Option<crate::collider::Frame>,
    orientation: Option<Orientation>,
    contacts: Option<crate::mounted_contacts::Actors>,
    width: f64,
    rail_states: [(u32, Option<[f64; 2]>); 4],
    next_state: usize,
}

impl Ride {
    fn new(load: Load) -> Self {
        Self {
            contacts: load
                .blocks
                .palette
                .iter()
                .any(|entry| entry.name == crate::elevator::CONTACT)
                .then(crate::mounted_contacts::Actors::default),
            width: turning_width(&load.blocks),
            orientation: None,
            rail_states: [(u32::MAX, None); 4],
            next_state: 0,
            load,
            displays: ContraptionDisplays::default(),
            furnace_empty: false,
            position: None,
            pair_angle: None,
            dispensing_frame: None,
        }
    }
}

#[derive(Deserialize, Serialize)]
struct SavedOrientation {
    origin: [i32; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capture: Option<i64>,
    heading: u8,
    orientation: Orientation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    contacts: Option<crate::mounted_contacts::Actors>,
}
impl Load {
    fn pose(
        &self,
        cart: Entity<'_>,
    ) -> Option<(Orientation, Option<crate::mounted_contacts::Actors>)> {
        let initial_heading = self.placed_heading.unwrap_or(self.from_heading);
        if initial_heading > 3 || self.from_heading > 3 {
            return None;
        }
        let initial = Orientation::new(initial_heading);
        let Some(bytes) = cart.data(POSE) else {
            return Some((initial, None));
        };
        let pose = fastnbt::from_bytes::<SavedOrientation>(&bytes).ok()?;
        if pose.capture != self.capture
            || pose.origin != self.origin
            || pose.heading != self.from_heading
        {
            // A later trip may reuse the very same native vehicle.
            return Some((initial, None));
        }
        pose.orientation
            .valid()
            .then_some((pose.orientation, pose.contacts))
    }
    fn save_pose(
        &self,
        cart: Entity<'_>,
        orientation: Orientation,
        contacts: Option<&crate::mounted_contacts::Actors>,
    ) -> bool {
        let pose = SavedOrientation {
            origin: self.origin,
            capture: self.capture,
            heading: self.from_heading,
            orientation,
            contacts: contacts.cloned(),
        };
        fastnbt::to_bytes(&pose).is_ok_and(|nbt| cart.set_data(POSE, &nbt))
    }
}

impl Ride {
    fn power_furnace(&mut self, world: World<'_>, cart: Entity<'_>) {
        use moddedmc_api::entities::{EntityChange, SET_MOTION};

        let Some(&(_, rails, key)) = SAVE.get() else {
            return;
        };
        let Some(furnace) = rails.furnace_state(world, cart, key) else {
            return;
        };
        if furnace.on_rail
            && furnace.fuel > 1
            && let Some(view) = cart.view()
        {
            let [x, y, z] = view.motion;
            let length = x.hypot(y).hypot(z);
            if length.is_finite() {
                let motion = if length < 1.0e-4 {
                    [0.0; 3]
                } else {
                    view.motion.map(|part| part / length)
                };
                if motion != view.motion {
                    cart.change(&EntityChange {
                        mask: SET_MOTION,
                        motion,
                        ..EntityChange::default()
                    });
                }
            }
        }
        if furnace.fuel >= 5 || self.furnace_empty {
            return;
        }
        let Some((Some(before), mut archive)) = read(world) else {
            return;
        };
        let Some(index) = archive.loads.iter().position(|load| {
            load.cart == self.load.cart
                && load.dimension == self.load.dimension
                && load.capture == self.load.capture
        }) else {
            return;
        };
        if !archive.loads[index].blocks.take_furnace_cart_fuel() {
            // Simple mounted containers cannot be opened while riding. Retry
            // an exhausted load only on its next capture or cold load.
            self.furnace_empty = true;
            return;
        }
        if fastnbt::to_bytes(&archive).is_ok_and(|after| {
            rails.refill_furnace(
                world,
                cart,
                furnace.fuel,
                ArchiveEdit {
                    key,
                    expected: Some(&before),
                    replacement: &after,
                },
            )
        }) {
            self.load.blocks = archive.loads.swap_remove(index).blocks;
        }
    }

    fn tangent(&mut self, world: World<'_>, point: [f64; 3]) -> Option<[f64; 2]> {
        let pos = cart_cell(point);
        let below = Pos {
            y: pos.y - 1,
            ..pos
        };
        // Match a native cart's current rail position: below when riding a raised rail, else this cell.
        for cell in [below, pos] {
            let state = world.block_state(cell)?;
            if let Some((_, tangent)) = self.rail_states.iter().find(|(key, _)| *key == state) {
                if tangent.is_some() {
                    return *tangent;
                }
                continue;
            }
            let tangent = crate::CONTENT
                .get()?
                .describe_state(state)
                .and_then(|text| rail_tangent(&text));
            // Fixed tiny cache for the last cells. Never accumulate terrain beneath long routes.
            self.rail_states[self.next_state] = (state, tangent);
            self.next_state = (self.next_state + 1) % self.rail_states.len();
            if tangent.is_some() {
                return tangent;
            }
        }
        None
    }
    fn render(
        &mut self,
        world: World<'_>,
        cart: Entity<'_>,
        point: [f64; 3],
        pair_angle: Option<f32>,
    ) {
        let initial = if let Some(known) = self.orientation {
            known
        } else {
            let Some((orientation, saved)) = self.load.pose(cart) else {
                return;
            };
            if saved.is_some() && self.contacts.is_some() {
                self.contacts = saved;
            }
            orientation
        };
        let mut orientation = initial;
        let delta = self.position.map_or([0.; 3], |prior| {
            std::array::from_fn(|i| point[i] - prior[i])
        });
        let mode = self.load.mode;
        let turning = if mode != Mode::Locked
            && let Some(view) = cart.view()
            && view.motion != [0.0; 3]
        {
            let tangent = self.tangent(world, point);
            orientation.update(mode, view.motion, delta, tangent, self.width)
        } else {
            mode != Mode::Locked && orientation.unfinished_turn()
        };
        let anchor = above(cart_cell(point));
        let pair_angle = pair_angle.or(self.pair_angle);
        let angle = pair_angle.unwrap_or_else(|| orientation.display_angle(self.load.from_heading));
        let pair_turned = self.pair_angle != pair_angle;
        let offset = translate(anchor, point);
        let actor_changed = self.tick_contacts(
            world,
            anchor,
            angle,
            offset,
            self.position != Some(point) || orientation != initial || pair_turned,
            turning && mode == Mode::PauseActors,
        );
        if (orientation != initial || actor_changed)
            && !self
                .load
                .save_pose(cart, orientation, self.contacts.as_ref())
        {
            return;
        }
        self.tick_dispensing(
            world,
            cart,
            anchor,
            angle,
            offset,
            turning && mode == Mode::PauseActors,
        );
        if !(turning && mode == Mode::PauseActors) {
            self.load.blocks.tick_campfires(
                world,
                crate::collider::Frame::rotating(anchor, 1, angle).with_offset(offset),
            );
        }
        if self.position == Some(point) && self.orientation == Some(orientation) && !pair_turned {
            return;
        }
        self.position = Some(point);
        self.orientation = Some(orientation);
        self.pair_angle = pair_angle;
        self.displays.show(
            world,
            &self.load.blocks,
            StructureTransform {
                incline: None,
                anchor,
                axis: 1,
                angle,
            },
            offset.map(|part| part as f32),
        );
    }

    fn tick_contacts(
        &mut self,
        world: World<'_>,
        anchor: Pos,
        angle: f32,
        offset: [f64; 3],
        changed: bool,
        paused: bool,
    ) -> bool {
        let Some(contacts) = &mut self.contacts else {
            return false;
        };
        let owner = crate::mounted_contacts::Owner::Minecart(self.load.cart);
        // ROTATE_PAUSED skips tickActors, including ContactMovementBehaviour's
        // deactivation of the last visit. The next real visit or a stop releases it.
        if paused || !changed && !contacts.has_active_visit() {
            return false;
        }
        let frame = crate::collider::Frame::rotating(anchor, 1, angle).with_offset(offset);
        contacts.tick(world, owner, &self.load.blocks, frame, false)
    }

    fn tick_dispensing(
        &mut self,
        world: World<'_>,
        cart: Entity<'_>,
        anchor: Pos,
        angle: f32,
        offset: [f64; 3],
        paused: bool,
    ) {
        if !self.load.blocks.has_dispensing_actors() {
            return;
        }
        let frame = crate::collider::Frame::rotating(anchor, 1, angle).with_offset(offset);
        let Some(before) = self.dispensing_frame.replace(frame).filter(|_| !paused) else {
            return;
        };
        let visits = crate::mounted_dispensing::Visit::collect(&self.load.blocks, before, frame);
        if visits.is_empty()
            || !cart.data(MARKER).is_some_and(|marker| {
                Marker::new(self.load.cart, &self.load.dimension).matches(&marker)
            })
        {
            return;
        }
        for visit in visits {
            self.settle_dispensing(world, visit);
        }
    }

    fn settle_dispensing(&mut self, world: World<'_>, visit: crate::mounted_dispensing::Visit) {
        let Some((_, _, key)) = SAVE.get().copied() else {
            return;
        };
        let Some((Some(before), mut archive)) = read(world) else {
            return;
        };
        // Rebind the current image; a reused native UUID does not own an old trip.
        let Some(index) = archive.loads.iter().position(|saved| {
            saved.cart == self.load.cart
                && saved.dimension == self.load.dimension
                && saved.origin == self.load.origin
                && saved.capture == self.load.capture
        }) else {
            return;
        };
        let Some((effect, cue)) = visit.prepare(world, &mut archive.loads[index].blocks) else {
            return;
        };
        let Ok(after) = fastnbt::to_bytes(&archive) else {
            return;
        };
        if !effect.commit(
            world,
            ArchiveEdit {
                key,
                expected: Some(&before),
                replacement: &after,
            },
        ) {
            return;
        }
        let changed = &mut archive.loads[index].blocks;
        std::mem::swap(&mut self.load.blocks.block_list, &mut changed.block_list);
        std::mem::swap(
            &mut self.load.blocks.dispensing_actors,
            &mut changed.dispensing_actors,
        );
        if cue {
            visit.cue(world);
        }
    }

    fn clear(&mut self, world: World<'_>) {
        self.dispensing_frame = None;
        self.displays.clear(world);
        if self.contacts.is_some() {
            crate::mounted_contacts::clear_owner(
                world,
                crate::mounted_contacts::Owner::Minecart(self.load.cart),
            );
        }
    }
}

#[derive(Default)]
pub(crate) struct MountedCarts {
    loaded: bool,
    rides: HashMap<CartId, Ride>,
    followers: HashMap<CartId, CartId>,
    next_action: HashMap<Pos, u64>,
}

fn body_position(cart: Entity<'_>) -> Option<[f64; 3]> {
    let supported = match cart.registry_id() {
        "minecraft:minecart" => true,
        "minecraft:chest_minecart" | "minecraft:furnace_minecart" => SAVE
            .get()
            .is_some_and(|&(_, rails, _)| rails.supports_furnace_cargo()),
        _ => false,
    };
    if !supported || cart.flags() & abi::ENTITY_ALIVE == 0 {
        return None;
    }
    let body = cart.body()?;
    let point = [
        (body.min[0] + body.max[0]) * 0.5,
        body.min[1],
        (body.min[2] + body.max[2]) * 0.5,
    ];
    point.iter().all(|v| v.is_finite()).then_some(point)
}

fn translate(anchor: Pos, point: [f64; 3]) -> [f64; 3] {
    [
        point[0] - f64::from(anchor.x) - 0.5,
        point[1] - f64::from(anchor.y) + 1.0,
        point[2] - f64::from(anchor.z) - 0.5,
    ]
}

fn above(pos: Pos) -> Pos {
    Pos {
        y: pos.y + 1,
        ..pos
    }
}

struct Mount {
    passage: Passage,
    heading: u8,
    mode: Mode,
}

struct Landing {
    rail: Pos,
    body_rail: Option<Pos>,
    /// A regular exit aligns the load to its shell; a forced stop preserves it.
    heading: Option<u8>,
    pair_angle: Option<f32>,
    unhook: bool,
}

fn settle_load(
    world: World<'_>,
    carts: (Entity<'_>, Option<Entity<'_>>),
    checks: &BlockMovementChecks,
    before: &[u8],
    mut archive: MountedArchive,
    index: usize,
    landing: Landing,
) -> bool {
    let (cart, peer) = carts;
    let load = archive.loads.swap_remove(index);
    if world.dimension_id() != Some(load.dimension.as_str()) {
        return false;
    }
    let Some(&(_, rails, key)) = SAVE.get() else {
        return false;
    };
    // The regular exit aligns to its own shell. A real destructive landing
    // instead rounds the ride's actual carried orientation, including on a bend.
    let angle = if let Some(angle) = landing.pair_angle {
        angle
    } else if let Some(heading) = landing.heading {
        (f32::from(heading) - f32::from(load.from_heading)) * 90.0
    } else if let Some((orientation, _)) = load.pose(cart) {
        orientation.display_angle(load.from_heading)
    } else {
        return false;
    };
    let transform = StructureTransform {
        incline: None,
        anchor: above(landing.body_rail.unwrap_or(landing.rail)),
        axis: 1,
        angle,
    };
    let Some(plan) = load.blocks.native_placement_cells(world, checks, transform) else {
        return false;
    };
    let Ok(after) = fastnbt::to_bytes(&archive) else {
        return false;
    };
    let edits: Vec<_> = plan.iter().map(NativeCellEdit::edit).collect();
    let edit = ArchiveEdit {
        key,
        expected: Some(before),
        replacement: &after,
    };
    if let Some(other) = peer {
        let Some(peer_cell) = body_position(other).map(cart_cell) else {
            return false;
        };
        rails.settle_mounted_pair(
            world,
            [cart, other],
            [landing.rail, peer_cell],
            if landing.unhook {
                abi::NATIVE_CART_UNHOOK
            } else {
                abi::NATIVE_CART_PLACE
            },
            &edits,
            edit,
        )
    } else {
        rails.settle_mounted_cells(
            world,
            cart,
            landing.rail,
            abi::NATIVE_CART_PLACE,
            &edits,
            edit,
        )
    }
}

fn cart_cell(position: [f64; 3]) -> Pos {
    let [x, y, z] = position.map(|value| value.floor() as i32);
    Pos { x, y, z }
}

fn before_destroy(world: World<'_>, cart: Entity<'_>) -> bool {
    // Host only calls this for our marked ordinary native cart, after the
    // native destruction event accepts it and before the real removal.
    let Some((id, dimension, point, marker)) = (|| {
        let id = mobs::require().ok()?.uuid(cart)?;
        Some((
            id,
            world.dimension_id()?,
            body_position(cart)?,
            cart.data(MARKER)?,
        ))
    })() else {
        return false;
    };
    if !Marker::new(id, dimension).matches(&marker) {
        return false;
    }
    let Some((Some(before), archive)) = read(world) else {
        return false;
    };
    let Some(index) = archive.loads.iter().position(|load| load.owns(id)) else {
        // A canceled reservation or a successfully settled body owns no cargo.
        cancel_reservation(cart, id, Some(&before), archive);
        return true;
    };
    if archive.loads[index].dimension != dimension {
        return false;
    }
    let Some(states) = crate::states() else {
        return false;
    };
    let load = &archive.loads[index];
    let keeper = load.cart;
    let mut landing = Landing {
        rail: cart_cell(point),
        body_rail: None,
        heading: None,
        pair_angle: None,
        unhook: false,
    };
    let settled = if let Some(mate) = load.mate.clone() {
        let (peer_id, primary) = if id == keeper {
            (mate.id, true)
        } else {
            (keeper, false)
        };
        entities::require()
            .ok()
            .and_then(|entities| {
                entities.with_entity_uuid(world, peer_id, |actual, peer| {
                    if actual.id() != world.id() {
                        return false;
                    }
                    let Some(other) = body_position(peer) else {
                        return false;
                    };
                    let (front, rear) = if primary {
                        (point, other)
                    } else {
                        (other, point)
                    };
                    landing.pair_angle = Some(mate.angle(front, rear));
                    landing.body_rail = Some(cart_cell(front));
                    if !settle_load(
                        world,
                        (cart, Some(peer)),
                        &states.contraption_blocks,
                        &before,
                        archive,
                        index,
                        landing,
                    ) {
                        return false;
                    }
                    peer.set_data(MARKER, &[]);
                    peer.set_data(POSE, &[]);
                    true
                })
            })
            .unwrap_or(false)
    } else {
        settle_load(
            world,
            (cart, None),
            &states.contraption_blocks,
            &before,
            archive,
            index,
            landing,
        )
    };
    if !settled {
        return false;
    }
    with_pending(world.id(), |pending| {
        pending.settled.insert(keeper);
    });
    true
}

fn cancel_reservation(
    cart: Entity<'_>,
    id: CartId,
    before: Option<&[u8]>,
    mut archive: MountedArchive,
) {
    let Some(((_, _, key), before, marker)) = SAVE
        .get()
        .and_then(|save| Some((*save, before?, cart.data(MARKER)?)))
    else {
        return;
    };
    let count = archive.reserved.len();
    archive
        .reserved
        .retain(|reservation| reservation.cart != id);
    if count != archive.reserved.len()
        && let Ok(after) = fastnbt::to_bytes(&archive)
    {
        cart.compare_data_archive(MARKER, &marker, &[], key, before, &after);
    }
}

impl MountedCarts {
    fn load_once(&mut self, world: World<'_>, dimension: &str) -> bool {
        if self.loaded {
            return true;
        }
        let Some((_, archive)) = read(world) else {
            return false;
        };
        // A successful portable placement publishes a new UUID in the saved owner.
        // Reconcile projections only: never rebuild a live ride or debit cargo here.
        let present: HashSet<_> = archive
            .loads
            .iter()
            .filter(|load| load.dimension == dimension)
            .map(|load| load.cart)
            .collect();
        self.rides.retain(|id, ride| {
            if present.contains(id) {
                return true;
            }
            ride.clear(world);
            false
        });
        self.followers.clear();
        for load in archive
            .loads
            .into_iter()
            .filter(|l| l.dimension == dimension)
        {
            if let Some(mate) = &load.mate {
                self.followers.insert(mate.id, load.cart);
            }
            self.rides
                .entry(load.cart)
                .or_insert_with(|| Ride::new(load));
        }
        self.loaded = true;
        true
    }

    fn mount(
        &mut self,
        world: World<'_>,
        cart: Entity<'_>,
        checks: &BlockMovementChecks,
        kinetics: &Kinetics,
        mount: Mount,
    ) {
        let Mount {
            passage,
            heading,
            mode,
        } = mount;
        let Some(dimension) = world.dimension_id() else {
            return;
        };
        let Some(body) = checks.scan_excluding(world, passage.pos, 1, kinetics, |pos| {
            paired::aligned_shell(world, passage, pos).is_some()
        }) else {
            return;
        };
        let Some(anchor) = body.anchor() else { return };
        if !(1..=abi::MAX_NATIVE_CART_STRUCTURE_CELLS).contains(&body.blocks.block_list.len()) {
            return;
        }
        let Some(plan) = body.blocks.native_capture_cells(world, checks, anchor) else {
            return;
        };
        let Some(capture_tick) = world.game_time() else {
            return;
        };
        let mate = paired::capture(world, cart, passage, &body.blocks, anchor);
        if mate.as_ref().is_some_and(|mate| {
            !crate::cart_couplings::can_mount_pair(world, passage.cart, mate.id, mate.length())
        }) {
            return;
        }
        let load = Load {
            cart: passage.cart,
            dimension: dimension.to_owned(),
            origin: [anchor.x, anchor.y, anchor.z],
            from_heading: heading,
            mode,
            placed_heading: None,
            capture: Some(capture_tick),
            mate,
            blocks: body.blocks,
        };
        if !fastnbt::to_bytes(&load).is_ok_and(|bytes| bytes.len() <= MAX_ASSEMBLY_DATA_BYTES) {
            return;
        }
        let Some(&(_, rails, key)) = SAVE.get() else {
            return;
        };
        let Some((before, mut archive)) = reserve(world, cart, passage.cart, dimension) else {
            return;
        };
        if load.mate.as_ref().is_some_and(|mate| {
            !rails.supports_mounted_pairs()
                || archive.loads.iter().any(|loaded| loaded.owns(mate.id))
                || archive
                    .reserved
                    .iter()
                    .any(|reservation| reservation.cart == mate.id)
        }) {
            cancel_reservation(cart, passage.cart, Some(&before), archive);
            return;
        }
        archive
            .reserved
            .retain(|pending| pending.cart != passage.cart);
        archive.loads.push(load.clone());
        let edits: Vec<_> = plan.iter().map(NativeCellEdit::edit).collect();
        if !fastnbt::to_bytes(&archive).is_ok_and(|after| {
            let edit = ArchiveEdit {
                key,
                expected: Some(&before),
                replacement: &after,
            };
            let Some(mate) = &load.mate else {
                return rails.settle_mounted_cells(
                    world,
                    cart,
                    passage.pos,
                    abi::NATIVE_CART_CAPTURE,
                    &edits,
                    edit,
                );
            };
            mate.with_cart(world, |other, peer_point| {
                let marker = Marker::new(mate.id, dimension);
                if let Some(saved) = other.data(MARKER) {
                    // The preimage above has no load or reservation for this peer.
                    // A matching tag alone can be left by an uncommitted capture.
                    if !marker.matches(&saved) {
                        return false;
                    }
                } else {
                    let Ok(mark) = fastnbt::to_bytes(&marker) else {
                        return false;
                    };
                    if !other.set_data(MARKER, &mark) {
                        return false;
                    }
                }
                if rails.settle_mounted_pair(
                    world,
                    [cart, other],
                    [passage.pos, cart_cell(peer_point)],
                    abi::NATIVE_CART_CAPTURE,
                    &edits,
                    edit,
                ) {
                    return true;
                }
                other.set_data(MARKER, &[]);
                false
            })
            .unwrap_or(false)
        }) {
            // The source still owns all cells. A failed cleanup only keeps a
            // reusable empty reservation for this exact native carrier.
            if let Some((image, rejected)) = read(world) {
                cancel_reservation(cart, passage.cart, image.as_deref(), rejected);
            }
            return;
        }
        if let Some(mate) = &load.mate {
            self.followers.insert(mate.id, load.cart);
        }
        self.rides.insert(passage.cart, Ride::new(load));
    }

    fn demount(
        &mut self,
        world: World<'_>,
        cart: Entity<'_>,
        checks: &BlockMovementChecks,
        passage: Passage,
        heading: u8,
    ) {
        if !self.rides.contains_key(&passage.cart) {
            return;
        }
        let Some((Some(before), archive)) = read(world) else {
            return;
        };
        let Some(index) = archive
            .loads
            .iter()
            .position(|load| load.cart == passage.cart)
        else {
            return;
        };
        if archive.loads[index].mate.is_some() {
            return;
        }
        let landing = Landing {
            rail: passage.pos,
            body_rail: None,
            heading: Some(heading),
            pair_angle: None,
            unhook: false,
        };
        if settle_load(
            world,
            (cart, None),
            checks,
            &before,
            archive,
            index,
            landing,
        ) {
            // The archive has no live load after a settled debit; a leftover
            // marker (if clearing it is refused) cannot resurrect that owner.
            cart.set_data(MARKER, &[]);
            cart.set_data(POSE, &[]);
            self.clear_ride(world, passage.cart);
        }
    }

    fn clear_ride(&mut self, world: World<'_>, cart: CartId) {
        if let Some(mut ride) = self.rides.remove(&cart) {
            if let Some(mate) = &ride.load.mate {
                self.followers.remove(&mate.id);
            }
            ride.clear(world);
        }
    }

    fn land_pairs(
        &mut self,
        world: World<'_>,
        checks: &BlockMovementChecks,
        requested: &HashSet<CartId>,
    ) {
        if self.followers.is_empty() {
            return;
        }
        let Ok(entities) = entities::require() else {
            return;
        };
        let mut retired = Vec::new();
        for id in self.followers.values() {
            let Some(ride) = self.rides.get(id) else {
                continue;
            };
            let Some(mate) = ride.load.mate.as_ref() else {
                continue;
            };
            let wrench = requested.contains(id);
            let success = entities
                .with_entity_uuid(world, *id, |current, cart| {
                    if current.id() != world.id() {
                        return false;
                    }
                    let Some(primary) = body_position(cart) else {
                        return false;
                    };
                    let primary_cell = cart_cell(primary);
                    mate.with_cart(world, |other, secondary| {
                        let angle = mate.angle(primary, secondary);
                        if !wrench
                            && !paired::matching_exit(
                                world,
                                mate,
                                primary_cell,
                                cart_cell(secondary),
                                angle,
                            )
                        {
                            return false;
                        }
                        let Some((Some(before), archive)) = read(world) else {
                            return false;
                        };
                        let Some(index) = archive.loads.iter().position(|load| {
                            load.cart == *id
                                && load.mate.as_ref().is_some_and(|part| part.id == mate.id)
                        }) else {
                            return false;
                        };
                        if !settle_load(
                            world,
                            (cart, Some(other)),
                            checks,
                            &before,
                            archive,
                            index,
                            Landing {
                                rail: primary_cell,
                                body_rail: None,
                                heading: None,
                                pair_angle: Some(angle),
                                unhook: wrench,
                            },
                        ) {
                            return false;
                        }
                        cart.set_data(MARKER, &[]);
                        cart.set_data(POSE, &[]);
                        other.set_data(MARKER, &[]);
                        true
                    })
                    .unwrap_or(false)
                })
                .unwrap_or(false);
            if success {
                retired.push(*id);
            }
        }
        for id in retired {
            self.clear_ride(world, id);
        }
    }

    pub(crate) fn tick(
        &mut self,
        world: World<'_>,
        time: u64,
        checks: &BlockMovementChecks,
        kinetics: &mut Kinetics,
    ) {
        if SAVE.get().is_none() {
            return;
        }
        let notices = passages(world);
        self.loaded &= !notices.refresh;
        if self.loaded && self.rides.is_empty() && notices.ordered.is_empty() {
            return;
        }
        let Some(dimension) = world.dimension_id() else {
            return;
        };
        let Ok(entities) = entities::require() else {
            return;
        };
        if !self.load_once(world, dimension) {
            return;
        }
        for id in notices.settled {
            self.clear_ride(world, id);
        }
        self.next_action.retain(|_, until| time < *until);
        for passage in notices.ordered {
            let pos = passage.pos;
            if self.next_action.contains_key(&pos) {
                continue;
            }
            let Some(shell) = world.entity_snapshot(pos) else {
                continue;
            };
            if shell.state != passage.state || shell.incarnation != passage.incarnation {
                continue;
            }
            let Some(rail) = cart_assembler_rail::passage_rail(shell.state) else {
                continue;
            };
            if rail.axis() != passage.axis {
                continue;
            }
            entities.with_entity_uuid(world, passage.cart, |actual_world, cart| {
                if actual_world.id() != world.id() || body_position(cart).is_none() {
                    return;
                }
                self.next_action
                    .insert(pos, time.saturating_add(CART_UPDATE_DELAY));
                use cart_assembler_rail::CartAction;
                // Mounted loads use the native cart as their carrier, so a
                // Detector Rail sees that rider even without a physical seat.
                let Ok(mobs) = mobs::require() else { return };
                // Vanilla minecarts carry direct passengers without declaring
                // the named seat map used by modded vehicles.
                let occupied = self.rides.contains_key(&passage.cart)
                    || self.followers.contains_key(&passage.cart)
                    || !mobs.passengers(cart).is_empty();
                let action = rail.action(occupied);
                match action {
                    CartAction::Mount | CartAction::MountAccelerate | CartAction::MountDirected
                        if !occupied =>
                    {
                        if let Some(mode) = fastnbt::from_bytes(&shell.nbt)
                            .ok()
                            .as_ref()
                            .and_then(Mode::from_tag)
                        {
                            self.mount(
                                world,
                                cart,
                                checks,
                                kinetics,
                                Mount {
                                    passage,
                                    heading: rail.heading(),
                                    mode,
                                },
                            );
                        }
                    }
                    CartAction::Demount | CartAction::DemountBrake => {
                        self.demount(world, cart, checks, passage, rail.heading());
                    }
                    _ => {}
                }
                rail.apply_motion(world, pos, cart, action);
            });
        }

        self.land_pairs(world, checks, &notices.structural_release);
        for (uuid, ride) in &mut self.rides {
            let seen = entities
                .with_entity_uuid(world, *uuid, |actual_world, cart| {
                    if actual_world.id() != world.id() {
                        return false;
                    }
                    let Some(mut point) = body_position(cart) else {
                        return false;
                    };
                    let pair_angle = ride.load.mate.as_ref().and_then(|mate| {
                        mate.with_cart(world, |other, _| {
                            crate::cart_couplings::tick_structure(
                                world,
                                [cart, other],
                                mate.length(),
                            );
                            point = body_position(cart).unwrap_or(point);
                            mate.angle(point, body_position(other).unwrap_or(point))
                        })
                    });
                    if cart.registry_id() == "minecraft:furnace_minecart" {
                        ride.power_furnace(world, cart);
                    }
                    ride.render(world, cart, point, pair_angle);
                    true
                })
                .unwrap_or(false);
            if !seen && ride.position.take().is_some() {
                ride.clear(world);
                // Unload and portable pickup both hide a once-visible actor. Only
                // the committed archive distinguishes cold cargo from a retired ride.
                self.loaded = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deduplicates_native_substeps_but_keeps_distinct_carts_in_passage_order() {
        let east = Passage {
            world: 1,
            pos: Pos {
                x: 20,
                y: 64,
                z: 11,
            },
            state: 1,
            incarnation: 2,
            cart: [17; 16],
            axis: 0,
        };
        let mut pending = Pending::default();
        pending.push(east);
        pending.push(east);
        pending.push(Passage {
            cart: [86; 16],
            ..east
        });
        pending.push(Passage {
            pos: Pos { x: 19, ..east.pos },
            ..east
        });
        assert_eq!(pending.ordered.len(), 3);
        assert_eq!(pending.ordered[0].cart, east.cart);
        assert_eq!(pending.ordered[0].pos.x, 20);
        assert_eq!(pending.ordered[1].cart, [86; 16]);
        assert_eq!(pending.ordered[2].pos.x, 19);
    }

    #[test]
    fn restores_exact_cart_identifier_and_origin_across_a_cold_save() {
        let original = MountedArchive {
            loads: vec![Load {
                cart: [
                    0, 17, 127, 128, 255, 116, 221, 239, 37, 47, 95, 133, 11, 25, 143, 201,
                ],
                dimension: "minecraft:overworld".into(),
                origin: [-2571, 102, 2570],
                from_heading: 3,
                mode: Mode::Locked,
                placed_heading: None,
                capture: Some(410),
                mate: None,
                blocks: Blocks::default(),
            }],
            ..MountedArchive::default()
        };
        let saved = fastnbt::to_bytes(&original).unwrap();
        let restored: MountedArchive = fastnbt::from_bytes(&saved).unwrap();
        assert_eq!(restored.loads[0].cart, original.loads[0].cart);
        assert_eq!(restored.loads[0].origin, original.loads[0].origin);
        assert_eq!(restored.loads[0].from_heading, 3);
        assert_eq!(restored.loads[0].mode, Mode::Locked);
        assert_eq!(restored.loads[0].capture, Some(410));
        assert_eq!(restored.loads[0].dimension, "minecraft:overworld");
    }

    #[test]
    fn native_marker_names_the_exact_cart_and_dimension() {
        let cart = [
            0, 17, 127, 128, 255, 116, 221, 239, 37, 47, 95, 133, 11, 25, 143, 201,
        ];
        let marker = Marker::new(cart, "minecraft:overworld");
        let bytes = fastnbt::to_bytes(&marker).unwrap();
        assert_eq!(marker.cart, "00117f80-ff74-ddef-252f-5f850b198fc9");
        assert!(marker.matches(&bytes));
        assert!(!Marker::new(cart, "minecraft:the_nether").matches(&bytes));
    }
}
