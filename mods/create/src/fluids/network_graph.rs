//! Create 6.0.10 FluidNetwork.tick's breadth-first flow discovery.
//! Transfer of the discovered endpoints is handled separately in network.rs.

use std::collections::{HashSet, VecDeque};

use moddedmc_api::Pos;

use crate::kinetics::{FACES, offset};

use super::network::transfer_speed;
use super::pipe_connection::{FluidStack, PipeConnection};

const CYCLES_PER_TICK: usize = 16;
const PROPAGATION_PAUSE_TICKS: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockFace {
    pub pos: Pos,
    pub side: u8,
}

impl BlockFace {
    pub fn connected_pos(self) -> Pos {
        offset(self.pos, FACES[usize::from(self.side)])
    }

    pub fn opposite(self) -> Self {
        Self {
            pos: self.connected_pos(),
            side: self.side ^ 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A chunk boundary or a source still waiting to be discovered.
    Undetermined,
    Endpoint,
    Other,
}

/// FluidTransportBehaviour and FlowSource queries without chunk loading.
pub trait NetworkTopology {
    fn is_loaded(&self, pos: Pos) -> bool;
    fn connection(&self, face: BlockFace) -> Option<PipeConnection>;
    fn source(&self, face: BlockFace) -> Source;
}

/// Persistent FluidNetwork state. Calls to tick expand at most 16 cycles;
/// a source's flow and target list remain until reset() or network removal.
pub struct FluidNetworkGraph {
    pub start: BlockFace,
    pub queued: VecDeque<BlockFace>,
    pub frontier: HashSet<BlockFace>,
    pub visited: HashSet<Pos>,
    pub targets: Vec<BlockFace>,
    pub fluid: Option<FluidStack>,
    pub transfer_speed: u32,
    pause_before_propagation: u8,
}

impl FluidNetworkGraph {
    pub fn new(start: BlockFace) -> Self {
        let mut graph = Self {
            start,
            queued: VecDeque::new(),
            frontier: HashSet::new(),
            visited: HashSet::new(),
            targets: Vec::new(),
            fluid: None,
            transfer_speed: 0,
            pause_before_propagation: 0,
        };
        graph.reset();
        graph
    }

    pub fn reset(&mut self) {
        self.frontier.clear();
        self.visited.clear();
        self.targets.clear();
        self.queued.clear();
        self.fluid = None;
        self.queued.push_back(self.start);
        self.pause_before_propagation = PROPAGATION_PAUSE_TICKS;
    }

    /// FluidNetwork.tick up to the endpoint-transfer phase. A source and
    /// target FluidHandler must be resolved on the server tick before moving mB.
    pub fn tick(&mut self, world: &impl NetworkTopology) {
        if self.pause_before_propagation > 0 {
            self.pause_before_propagation -= 1;
            return;
        }
        for _ in 0..CYCLES_PER_TICK {
            let mut pending = VecDeque::new();
            while let Some(face) = self.queued.pop_front() {
                // Java retains unloaded queue entries; they can become reachable later.
                if !world.is_loaded(face.pos) {
                    pending.push_back(face);
                    continue;
                }
                let Some(connection) = world.connection(face) else {
                    continue;
                };
                if face == self.start {
                    self.transfer_speed = transfer_speed(connection.pressure[0]);
                }
                self.frontier.insert(face);
            }
            self.queued = pending;

            let mut should_continue = false;
            let frontier: Vec<_> = self.frontier.iter().copied().collect();
            for face in frontier {
                let Some(connection) = world.connection(face) else {
                    continue;
                };
                let Some(flow) = connection.flow.as_ref() else {
                    continue;
                };

                if self.fluid.as_ref().is_some_and(|fluid| {
                    !fluid.is_empty() && !fluid.same_fluid_same_components(&flow.fluid)
                }) {
                    self.frontier.remove(&face);
                    continue;
                }
                if !flow.inbound {
                    if connection.compare_pressure() >= 0.0 {
                        self.frontier.remove(&face);
                    }
                    continue;
                }
                if !flow.complete {
                    continue;
                }
                if self.fluid.is_none() {
                    self.fluid = Some(flow.fluid.clone());
                }

                let mut remove = true;
                for side in 0..6u8 {
                    if side == face.side {
                        continue;
                    }
                    let adjacent = BlockFace {
                        pos: face.pos,
                        side,
                    };
                    let Some(other) = world.connection(adjacent) else {
                        continue;
                    };
                    let Some(out_flow) = other.flow.as_ref() else {
                        if other.has_pressure() && other.pressure[1] > 0.0 {
                            remove = false;
                        }
                        continue;
                    };
                    if out_flow.inbound {
                        if other.compare_pressure() > 0.0 {
                            remove = false;
                        }
                        continue;
                    }
                    if !out_flow.complete {
                        remove = false;
                        continue;
                    }
                    match world.source(adjacent) {
                        Source::Undetermined => {
                            remove = false;
                        }
                        Source::Endpoint => {
                            self.targets.push(adjacent);
                        }
                        Source::Other => {
                            let connected = adjacent.connected_pos();
                            if self.visited.insert(connected) {
                                self.queued.push_back(adjacent.opposite());
                                should_continue = true;
                            }
                        }
                    }
                }
                if remove {
                    self.frontier.remove(&face);
                }
            }
            if !should_continue {
                break;
            }
        }
    }
}
