//! Create 6.0.10 ChainConveyorRoutingTable, using relative block offsets.
//! The routing table is a transient advertisement cache, not package ownership.
use crate::logistics_package::match_address;

pub(super) type Offset = [i32; 3];
const ENTRY_TIMEOUT: u16 = 100;
const PORT_TIMEOUT: u16 = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    port: String,
    distance: u32,
    connection: Offset,
    timeout: u16,
    end: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Routes {
    entries: Vec<Entry>,
    last_update: u16,
    changed: bool,
}

impl Routes {
    pub(super) fn tick(&mut self) {
        for entry in &mut self.entries {
            entry.timeout = entry.timeout.saturating_sub(1);
        }
        let before = self.entries.len();
        self.entries.retain(|entry| entry.timeout != 0);
        self.changed |= self.entries.len() != before;
        self.last_update = self.last_update.saturating_add(1);
    }

    pub(super) fn should_advertise(&self) -> bool {
        self.changed || self.last_update > ENTRY_TIMEOUT - PORT_TIMEOUT
    }

    pub(super) fn advertised(&mut self) {
        self.changed = false;
        self.last_update = 0;
    }

    pub(super) fn remove_connection(&mut self, connection: Offset) {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.connection != connection);
        self.changed |= self.entries.len() != before;
    }

    pub(super) fn receive_port(&mut self, filter: &str, connection: Offset) {
        self.insert(Entry {
            port: filter.into(),
            distance: if filter == "*" { 1000 } else { 0 },
            connection,
            timeout: PORT_TIMEOUT,
            end: true,
        });
    }

    pub(super) fn exit(&self, address: &str) -> Offset {
        self.entries
            .iter()
            .find(|entry| match_address(address, &entry.port))
            .map_or([0; 3], |entry| entry.connection)
    }

    pub(super) fn advertise_to(&self, connection: Offset, other: &mut Self) {
        let back = connection.map(|v| -v);
        for entry in &self.entries {
            if entry.end || entry.connection != connection {
                other.insert(Entry {
                    port: entry.port.clone(),
                    distance: entry.distance.saturating_add(1),
                    connection: back,
                    timeout: ENTRY_TIMEOUT,
                    end: false,
                });
            }
        }
        other.entries.retain(|entry| {
            entry.timeout == ENTRY_TIMEOUT || entry.end || entry.connection != back
        });
    }

    fn insert(&mut self, entry: Entry) {
        let mut index = 0;
        for other in &mut self.entries {
            if other.distance > entry.distance {
                break;
            }
            if other.port == entry.port {
                if other.distance == entry.distance && other.connection == entry.connection {
                    // The release refreshes an existing local port to the full
                    // entry timeout too, not just PORT_TIMEOUT.
                    other.timeout = ENTRY_TIMEOUT;
                }
                return;
            }
            index += 1;
        }
        self.entries.insert(index, entry);
        self.changed = true;
    }
}
