use moddedmc_api::Pos;
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub const NATURE: &str = "naturescompass:naturescompass";
pub const EXPLORER: &str = "explorerscompass:explorerscompass";
pub const MAX_NEXT: usize = 10_000;
const LEGACY_DATA_LIMIT: usize = 1024;
const LONG_HISTORY: u8 = 0x40;
const FAILURE_STATS: u8 = 0x20;
/// MCc3 stores wear after the four-byte header, nonce and status.
pub const WEAR_OFFSET: u16 = 4 + 16 + 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Idle,
    Searching,
    Found,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FailureStats {
    pub samples: u32,
    pub radius: Option<i32>,
}

impl FailureStats {
    pub fn new(item: &str, samples: u32, radius: Option<i32>) -> Self {
        let (step, radius) = if item == NATURE {
            (500, Some(radius.unwrap_or(0)))
        } else {
            (250, radius)
        };
        Self {
            samples,
            radius: radius.map(|radius| radius / step * step),
        }
    }

    pub fn details(self, item: &str) -> String {
        let radius = self
            .radius
            .map_or_else(String::new, |radius| format!("Radius: {radius} blocks"));
        if item == NATURE {
            format!("{radius}\nSamples: {}", self.samples)
        } else {
            radius
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub nonce: u128,
    pub target: String,
    /// Explorer group searches store the actual found member in target and
    /// recover its first registered group when searching for the next result.
    pub is_group: bool,
    pub dimension: String,
    pub status: Status,
    pub previous: Vec<Pos>,
    /// Successful non-creative searches since the last fresh-item repair.
    /// Separate from search history: reset/failure must never repair a compass.
    pub wear: u16,
    pub failure_stats: Option<FailureStats>,
}

pub fn nonce() -> u128 {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    (time << 32) ^ u128::from(SEQ.fetch_add(1, Ordering::Relaxed))
}

impl State {
    pub fn blank() -> Self {
        Self {
            nonce: nonce(),
            target: String::new(),
            is_group: false,
            dimension: String::new(),
            status: Status::Idle,
            previous: Vec::new(),
            wear: 0,
            failure_stats: None,
        }
    }

    /// Reset the needle/history and retire any old search, preserving wear.
    pub fn reset_search(&mut self) {
        let wear = self.wear;
        *self = Self::blank();
        self.wear = wear;
    }

    pub fn broken(&self, durability: u16) -> bool {
        durability != 0 && self.wear >= durability
    }

    /// Compute the next wear value for a successful result. The host must
    /// publish it together with the exact-stack result CAS and visible damage.
    pub fn successful_wear(&self, durability: u16, infinite_materials: bool) -> u16 {
        if durability == 0 || infinite_materials || self.broken(durability) {
            self.wear
        } else {
            self.wear + 1
        }
    }

    /// A searching stack is durable, but its worker is tied to a live
    /// player and world. Recover a lost worker as a failed search. Rotate
    /// the nonce so any delayed result or dialog cannot revive it.
    pub fn interrupt(&mut self) {
        self.fail();
        self.nonce = nonce();
    }

    pub fn fail(&mut self) {
        self.status = Status::Failed;
        self.is_group = false;
        self.previous.clear();
        self.failure_stats = None;
    }

    /// The sole source of truth for the vanilla client's needle.
    /// A saved result remains tied to the dimension where it was located;
    /// the current player's dimension must never retarget the component.
    pub fn tracker(&self) -> Option<(&str, Pos)> {
        if self.status != Status::Found {
            return None;
        }
        self.previous
            .last()
            .copied()
            .map(|p| (self.dimension.as_str(), p))
    }

    fn valid(&self, item: &str) -> bool {
        fn resource_id(id: &str) -> bool {
            let Some((namespace, path)) = id.split_once(':') else {
                return false;
            };
            let common = |c: u8| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-' | b'.')
            };
            !namespace.is_empty()
                && !path.is_empty()
                && namespace.bytes().all(common)
                && path.bytes().all(|c| common(c) || c == b'/')
        }
        if !matches!(item, NATURE | EXPLORER)
            || self.previous.len() > MAX_NEXT + 1
            || (item == NATURE && self.is_group)
            || self.wear > 10_000
            || self.failure_stats.is_some_and(|stats| {
                self.status != Status::Failed || stats.radius.is_some_and(|radius| radius < 0)
            })
        {
            return false;
        }
        match self.status {
            Status::Idle => {
                self.target.is_empty()
                    && self.dimension.is_empty()
                    && !self.is_group
                    && self.previous.is_empty()
            }
            Status::Failed | Status::Found | Status::Searching => {
                resource_id(&self.target)
                    && resource_id(&self.dimension)
                    && self.dimension.len() <= 256
                    && match self.status {
                        Status::Failed => !self.is_group && self.previous.is_empty(),
                        Status::Found => !self.previous.is_empty(),
                        _ => true,
                    }
                    && self.previous.iter().all(|p| {
                        p.x.unsigned_abs() <= 30_000_000
                            && p.z.unsigned_abs() <= 30_000_000
                            && (-2048..=2047).contains(&p.y)
                    })
            }
        }
    }

    pub fn encode(&self, item: &str) -> Option<Vec<u8>> {
        if !self.valid(item) {
            return None;
        }
        // Retain the old encoding for ordinary stacks. The extended encoding
        // adds one signed byte per Explorer position (vanilla locate_offset
        // components are bounded to ±16) and a group flag in the status byte.
        // MCc3 stores wear as a u16 and uses the same compact XYZ layout
        // as MCc2 for Explorer. Keep old versions for pristine stacks.
        let mut extended = item == EXPLORER
            && (self.wear != 0 || self.is_group || self.previous.iter().any(|p| p.y != 0));
        let coordinates = if item == NATURE {
            12
        } else if extended {
            9
        } else {
            8
        };
        let estimated =
            28 + self.target.len() + self.dimension.len() + coordinates * self.previous.len();
        let long_history =
            self.previous.len() > usize::from(u8::MAX) || estimated > LEGACY_DATA_LIMIT;
        let worn = self.wear != 0 || long_history;
        extended |= long_history && item == EXPLORER;
        let mut out = Vec::new();
        out.extend_from_slice(if worn {
            b"MCc3"
        } else if extended {
            b"MCc2"
        } else {
            b"MCc1"
        });
        out.extend_from_slice(&self.nonce.to_le_bytes());
        let status = match self.status {
            Status::Idle => 0,
            Status::Searching => 1,
            Status::Found => 2,
            Status::Failed => 3,
        };
        let group = if self.is_group { 0x80 } else { 0 };
        let length_flag = if long_history { LONG_HISTORY } else { 0 };
        let stats_flag = if self.failure_stats.is_some() {
            FAILURE_STATS
        } else {
            0
        };
        out.push(status | group | length_flag | stats_flag);
        if worn {
            debug_assert_eq!(out.len(), usize::from(WEAR_OFFSET));
            out.extend_from_slice(&self.wear.to_le_bytes());
        }
        for s in [&self.target, &self.dimension] {
            out.extend_from_slice(&u16::try_from(s.len()).ok()?.to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        if long_history {
            out.extend_from_slice(&u16::try_from(self.previous.len()).ok()?.to_le_bytes());
        } else {
            out.push(u8::try_from(self.previous.len()).ok()?);
        }
        for p in &self.previous {
            out.extend_from_slice(&p.x.to_le_bytes());
            if item == NATURE {
                out.extend_from_slice(&p.y.to_le_bytes());
            } else if extended {
                if !(-16..=16).contains(&p.y) {
                    return None;
                }
                out.extend_from_slice(&i8::try_from(p.y).ok()?.to_le_bytes());
            }
            out.extend_from_slice(&p.z.to_le_bytes());
        }
        if let Some(stats) = self.failure_stats {
            out.extend_from_slice(&stats.samples.to_le_bytes());
            out.extend_from_slice(&stats.radius.unwrap_or(-1).to_le_bytes());
        }
        (out.len() <= moddedmc_api::interaction::MAX_STACK_DATA).then_some(out)
    }
    pub fn decode(item: &str, mut data: &[u8]) -> Option<Self> {
        fn take<'a>(data: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
            let (head, rest) = data.split_at_checked(n)?;
            *data = rest;
            Some(head)
        }
        fn string(data: &mut &[u8]) -> Option<String> {
            let len = u16::from_le_bytes(take(data, 2)?.try_into().ok()?) as usize;
            Some(std::str::from_utf8(take(data, len)?).ok()?.to_owned())
        }
        fn i32_field(data: &mut &[u8]) -> Option<i32> {
            Some(i32::from_le_bytes(take(data, 4)?.try_into().ok()?))
        }
        if data.len() > moddedmc_api::interaction::MAX_STACK_DATA {
            return None;
        }
        let (extended, worn) = match take(&mut data, 4)? {
            b"MCc1" => (false, false),
            b"MCc2" if item == EXPLORER => (true, false),
            b"MCc3" => (item == EXPLORER, true),
            _ => return None,
        };
        let nonce = u128::from_le_bytes(take(&mut data, 16)?.try_into().ok()?);
        let status_byte = take(&mut data, 1)?[0];
        let is_group = status_byte & 0x80 != 0;
        if is_group && !extended {
            return None;
        }
        let long_history = status_byte & LONG_HISTORY != 0;
        if long_history && !worn {
            return None;
        }
        let status = match status_byte & 0x1f {
            0 => Status::Idle,
            1 => Status::Searching,
            2 => Status::Found,
            3 => Status::Failed,
            _ => return None,
        };
        let wear = if worn {
            let wear = u16::from_le_bytes(take(&mut data, 2)?.try_into().ok()?);
            if wear > 10_000 || (wear == 0 && !long_history) {
                return None;
            }
            wear
        } else {
            0
        };
        let target = string(&mut data)?;
        let dimension = string(&mut data)?;
        let n = if long_history {
            usize::from(u16::from_le_bytes(take(&mut data, 2)?.try_into().ok()?))
        } else {
            usize::from(take(&mut data, 1)?[0])
        };
        if n > MAX_NEXT + 1 {
            return None;
        }
        let mut previous = Vec::with_capacity(n);
        for _ in 0..n {
            let x = i32_field(&mut data)?;
            let y = if item == NATURE {
                i32_field(&mut data)?
            } else if extended {
                let y = i32::from(i8::from_le_bytes(take(&mut data, 1)?.try_into().ok()?));
                if !(-16..=16).contains(&y) {
                    return None;
                }
                y
            } else {
                0
            };
            let z = i32_field(&mut data)?;
            previous.push(Pos { x, y, z });
        }
        let failure_stats = if status_byte & FAILURE_STATS != 0 {
            let samples = u32::from_le_bytes(take(&mut data, 4)?.try_into().ok()?);
            let radius = match i32_field(&mut data)? {
                -1 => None,
                radius if radius >= 0 => Some(radius),
                _ => return None,
            };
            Some(FailureStats { samples, radius })
        } else {
            None
        };
        if !data.is_empty() {
            return None;
        }
        let state = Self {
            nonce,
            target,
            is_group,
            dimension,
            status,
            previous,
            wear,
            failure_stats,
        };
        state.valid(item).then_some(state)
    }
}
