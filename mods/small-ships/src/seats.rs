use serde::{Deserialize, Serialize};

/// Stable helm assignment. The stock carrier does not expose fixed seat offsets,
/// but a passenger must never become the captain just because a driver leaves.
#[derive(Default, Serialize, Deserialize)]
pub struct Seats {
    driver: [i32; 4],
}

fn uuid_words(uuid: [u8; 16]) -> [i32; 4] {
    std::array::from_fn(|i| i32::from_be_bytes(uuid[i * 4..i * 4 + 4].try_into().unwrap()))
}

impl Seats {
    /// Missing state is an unused helm; malformed saved state is not.
    pub fn decode(data: Option<&[u8]>) -> Option<Self> {
        match data {
            Some(bytes) => fastnbt::from_bytes(bytes).ok(),
            None => Some(Self::default()),
        }
    }

    pub fn is_driver(&self, uuid: [u8; 16]) -> bool {
        self.driver != [0; 4] && self.driver == uuid_words(uuid)
    }

    pub fn vacant(&self) -> bool {
        self.driver == [0; 4]
    }

    pub fn assign_driver(&mut self, uuid: [u8; 16]) -> bool {
        if !self.vacant() || uuid == [0; 16] {
            return false;
        }
        self.driver = uuid_words(uuid);
        true
    }

    pub fn clear_absent_driver(&mut self, driver_present: bool) -> bool {
        if self.vacant() || driver_present {
            return false;
        }
        self.driver = [0; 4];
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_helm_state_is_not_a_vacant_helm() {
        assert!(Seats::decode(None).unwrap().vacant());
        assert!(Seats::decode(Some(&[0])).is_none());
        let bytes = fastnbt::to_bytes(&Seats::default()).unwrap();
        assert!(Seats::decode(Some(&bytes)).unwrap().vacant());
        assert!(!Seats::default().assign_driver([0; 16]));
    }

    #[test]
    fn helm_is_persistent_and_never_passes_to_a_guest_implicitly() {
        let captain = [0xf0; 16];
        let guest = [0x42; 16];
        let mut seats = Seats::default();
        assert!(seats.assign_driver(captain));
        assert!(!seats.assign_driver(guest));
        let bytes = fastnbt::to_bytes(&seats).unwrap();
        let mut seats: Seats = fastnbt::from_bytes(&bytes).unwrap();
        assert!(seats.is_driver(captain));
        assert!(!seats.is_driver(guest));
        assert!(!seats.clear_absent_driver(true));
        assert!(seats.clear_absent_driver(false));
        assert!(!seats.is_driver(guest));
        assert!(seats.assign_driver(guest));
        assert!(seats.is_driver(guest));
        assert!(!seats.is_driver(captain));
    }
}
