//! Mod-owned survival player actions without a connected or visible player.
use crate::{InterfaceUnavailable, abi, content::World, require_interface};

#[derive(Clone, Copy)]
pub struct ConnectionlessPlayers(&'static abi::ConnectionlessPlayerV1);

pub fn require() -> Result<ConnectionlessPlayers, InterfaceUnavailable> {
    // SAFETY: this is the published v1 table.
    unsafe { require_interface(abi::CONNECTIONLESS_PLAYER, 1) }.map(ConnectionlessPlayers)
}

/// An owned runtime handle. Persist the identity and stack outputs in the mod's
/// own block/entity state, and recreate this handle after loading.
pub struct Actor {
    table: &'static abi::ConnectionlessPlayerV1,
    handle: u64,
}

impl std::fmt::Debug for Actor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionlessPlayer")
            .field("handle", &self.handle)
            .finish()
    }
}

impl Drop for Actor {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this value and released exactly once.
        unsafe { (self.table.release)(self.handle) };
    }
}

impl ConnectionlessPlayers {
    pub fn create(self, world: World<'_>, identity: [u8; 16], name: &str) -> Option<Actor> {
        // SAFETY: the world, UUID and name are borrowed for the call.
        let handle = unsafe { (self.0.create)(world.raw(), &identity, name.into()) };
        (handle != 0).then(|| Actor {
            table: self.0,
            handle,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub position: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
}

#[derive(Clone, Copy, Debug)]
pub enum Action {
    UseBlock {
        position: abi::Pos,
        face: u8,
        cursor: [f32; 3],
    },
    UseItem,
    Interact(i32),
    Attack(i32),
    PunchBlock {
        position: abi::Pos,
        face: u8,
        ticks: u32,
    },
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Rejected,
    Pass,
    Applied,
}

#[derive(Debug)]
pub struct Outputs {
    pub outcome: Outcome,
    pub hand: Vec<u8>,
    pub overflow: Vec<Vec<u8>>,
    pub experience: u64,
}

unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
    // SAFETY: the synchronous sink borrows the caller's output for this call.
    let output = unsafe { &mut *ctx.cast::<Outputs>() };
    let bytes = unsafe { value.bytes() }.to_vec();
    if key == 0 {
        output.hand = bytes;
    } else {
        output.overflow.push(bytes);
    }
}

impl Actor {
    /// Run one native survival action. The returned hand and overflow are exact
    /// saved stack images. None means dispatch never began.
    pub fn perform(
        &mut self,
        world: World<'_>,
        pose: Pose,
        hand: &[u8],
        action: Action,
    ) -> Option<Outputs> {
        let mut request = abi::ConnectionlessPlayerAction {
            position: abi::Vec3(pose.position),
            yaw: pose.yaw,
            pitch: pose.pitch,
            hand: abi::Str::new(hand),
            action: abi::ACTOR_CANCEL,
            face: 0,
            target_block: abi::Pos::default(),
            cursor: [0.5; 3],
            target_entity: 0,
            mining_ticks: 0,
        };
        request.action = match action {
            Action::UseBlock {
                position,
                face,
                cursor,
            } => {
                request.target_block = position;
                request.face = face;
                request.cursor = cursor;
                abi::ACTOR_USE_BLOCK
            }
            Action::UseItem => abi::ACTOR_USE_ITEM,
            Action::Interact(id) => {
                request.target_entity = id;
                abi::ACTOR_INTERACT
            }
            Action::Attack(id) => {
                request.target_entity = id;
                abi::ACTOR_ATTACK
            }
            Action::PunchBlock {
                position,
                face,
                ticks,
            } => {
                request.target_block = position;
                request.face = face;
                request.mining_ticks = ticks;
                abi::ACTOR_PUNCH_BLOCK
            }
            Action::Cancel => abi::ACTOR_CANCEL,
        };
        let mut output = Outputs {
            outcome: Outcome::Rejected,
            hand: Vec::new(),
            overflow: Vec::new(),
            experience: 0,
        };
        let sink = abi::Sink {
            ctx: (&raw mut output).cast(),
            put: collect,
        };
        let mut experience = 0;
        // SAFETY: the handle is live; all request and output pointers are borrowed synchronously.
        let status = unsafe {
            (self.table.perform)(world.raw(), self.handle, &request, sink, &mut experience)
        };
        output.experience = experience;
        output.outcome = match status {
            abi::ACTOR_REJECTED => Outcome::Rejected,
            abi::ACTOR_PASS => Outcome::Pass,
            abi::ACTOR_APPLIED => Outcome::Applied,
            _ => return None,
        };
        Some(output)
    }
}
