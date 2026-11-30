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

#[cfg(test)]
mod tests {
    use super::*;
    const EAST: Offset = [4, 0, 0];
    const WEST: Offset = [-4, 0, 0];
    const NORTH: Offset = [0, 0, -4];

    #[test]
    fn named_port_beats_catch_all_even_through_multiple_conveyors() {
        let mut a = Routes::default();
        let mut b = Routes::default();
        let mut c = Routes::default();
        a.receive_port("*", NORTH);
        c.receive_port("Depot-*", EAST);
        c.advertise_to(WEST, &mut b);
        b.advertise_to(WEST, &mut a);
        assert_eq!(a.exit("Depot-1"), EAST);
        assert_eq!(a.exit("Elsewhere"), NORTH);
    }

    #[test]
    fn advertisement_does_not_send_learned_route_back_to_source() {
        let mut a = Routes::default();
        let mut b = Routes::default();
        a.receive_port("Depot", NORTH);
        a.advertise_to(EAST, &mut b);
        assert_eq!(b.exit("Depot"), WEST);
        let mut receiver = Routes::default();
        b.advertise_to(WEST, &mut receiver);
        assert_eq!(receiver.exit("Depot"), [0; 3]);
    }

    #[test]
    fn refresh_and_expiry_follow_release_tick_boundaries() {
        let mut a = Routes::default();
        a.receive_port("Depot", EAST);
        assert!(a.should_advertise());
        a.advertised();
        for _ in 0..19 {
            a.tick();
        }
        assert_eq!(a.exit("Depot"), EAST);
        a.receive_port("Depot", EAST);
        assert!(!a.should_advertise());
        for _ in 0..99 {
            a.tick();
        }
        assert_eq!(a.exit("Depot"), EAST);
        a.tick();
        assert_eq!(a.exit("Depot"), [0; 3]);
        assert!(a.should_advertise());
    }

    #[test]
    fn shorter_route_is_inserted_before_old_route_and_stale_advertisements_removed() {
        let mut a = Routes::default();
        let mut b = Routes::default();
        a.receive_port("Depot", NORTH);
        a.advertise_to(EAST, &mut b);
        b.receive_port("Depot", EAST);
        assert_eq!(b.exit("Depot"), EAST);
        assert_eq!(b.entries.len(), 2);
        b.tick();
        Routes::default().advertise_to(EAST, &mut b);
        assert_eq!(b.entries.len(), 1);
        assert_eq!(b.exit("Depot"), EAST);
    }
}
