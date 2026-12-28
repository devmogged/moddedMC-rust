//! Headless scenario client for the same exact negotiated worn player menu
//! as the Companion. An OFFER is not an open screen or a paid inventory.
use std::time::{Duration, Instant};

pub const CHANNEL: &str = "moddedmc:worn_cargo";
pub const HELLO: [u8; 2] = [1, 0];
const OFFER: u8 = 1;
const ACK: u8 = 2;
const ACCEPT: u8 = 3;
const REJECT: u8 = 4;
const OWNER_EXIT: u8 = 5;
const CANCEL: u8 = 6;
const MAX_PACKET: usize = 32_768;
const MAX_IDS: usize = 256;
const MAX_ID: usize = 128;
const AGE: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    token: [u8; 16],
    sync: u8,
}

impl Identity {
    fn control(self, op: u8) -> Vec<u8> {
        let mut data = vec![1, op];
        data.extend_from_slice(&self.token);
        data.push(self.sync);
        data
    }
}

struct Offer {
    identity: Identity,
    item: String,
}

fn id_valid(id: &str) -> bool {
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    !namespace.is_empty()
        && !path.is_empty()
        && id.len() <= MAX_ID
        && namespace
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c))
        && path
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_./-".contains(&c))
}

fn read_id<'a>(bytes: &mut &'a [u8]) -> Option<&'a str> {
    let (count, rest) = bytes.split_first()?;
    let count = usize::from(*count);
    if count == 0 || count > MAX_ID || rest.len() < count {
        return None;
    }
    let (name, remain) = rest.split_at(count);
    let name = std::str::from_utf8(name).ok()?;
    if !id_valid(name) {
        return None;
    }
    *bytes = remain;
    Some(name)
}

fn header(packet: &[u8]) -> Option<(u8, Identity, &[u8])> {
    if !(19..=MAX_PACKET).contains(&packet.len())
        || packet[0] != 1
        || !(1..=100).contains(&packet[18])
    {
        return None;
    }
    Some((
        packet[1],
        Identity {
            token: packet[2..18].try_into().ok()?,
            sync: packet[18],
        },
        &packet[19..],
    ))
}

fn offer(identity: Identity, mut body: &[u8]) -> Option<Offer> {
    let item = read_id(&mut body)?.to_owned();
    let count = usize::from(u16::from_be_bytes(body.get(..2)?.try_into().ok()?));
    body = body.get(2..)?;
    if count > MAX_IDS {
        return None;
    }
    // The actual server declares the sorted native blocked tag for client
    // prediction. We do not fabricate slot rules in a headless client, but
    // insist on the complete canonical bounded declaration before ACK.
    let mut previous: Option<&str> = None;
    for _ in 0..count {
        let entry = read_id(&mut body)?;
        if previous.is_some_and(|old| old >= entry) {
            return None;
        }
        previous = Some(entry);
    }
    body.is_empty().then_some(Offer { identity, item })
}

pub enum Event {
    Ignore,
    Send(Vec<u8>),
    Accept(i32),
    Exit(i32),
}

#[derive(Default)]
pub struct Session {
    expected: Option<(String, Instant)>,
    pending: Option<Offer>,
    retired: Option<Identity>,
    active: Option<(Identity, bool)>,
}

impl Session {
    pub fn prepare(&mut self, item: &str, window: i32, owner: bool) -> Result<(), String> {
        if window != 0 || self.active.is_some() || !owner || !id_valid(item) {
            return Err("worn cargo requires the real count-one chest owner in the ordinary player inventory".into());
        }
        if self
            .expected
            .as_ref()
            .is_some_and(|(_, sent)| sent.elapsed() < AGE)
        {
            return Err("a worn cargo offer is already pending".into());
        }
        if let Some(old) = self.pending.take() {
            self.retired = Some(old.identity);
        }
        self.expected = Some((item.to_owned(), Instant::now()));
        Ok(())
    }

    pub fn clear_request(&mut self) {
        self.expected = None;
        self.pending = None;
    }

    pub fn closed(&mut self, window: i32) {
        if self
            .active
            .is_some_and(|(current, _)| i32::from(current.sync) == window)
        {
            self.active = None;
        }
    }

    pub const fn replaced(&mut self) {
        // Keep a matching in-flight OFFER so a delayed ACCEPT can be
        // cancelled by its exact token rather than closing a different view.
        self.active = None;
    }

    pub fn can_click(&self, window: i32) -> bool {
        self.active
            .is_none_or(|(current, exiting)| !exiting && i32::from(current.sync) == window)
    }

    pub fn receive(
        &mut self,
        packet: &[u8],
        window: i32,
        owner: impl Fn(&str) -> bool,
    ) -> Result<Event, String> {
        let (op, identity, body) = header(packet).ok_or("invalid worn cargo header")?;
        if op == OFFER {
            let offered = offer(identity, body).ok_or("invalid worn cargo offer")?;
            if self.pending.is_some()
                || self.active.is_some()
                || window != 0
                || !self
                    .expected
                    .as_ref()
                    .is_some_and(|(item, sent)| *item == offered.item && sent.elapsed() < AGE)
                || !owner(&offered.item)
            {
                return Ok(Event::Ignore);
            }
            self.pending = Some(offered);
            return Ok(Event::Send(identity.control(ACK)));
        }
        if !body.is_empty() {
            return Err("trailing worn cargo control bytes".into());
        }
        match op {
            ACCEPT => {
                // A delayed ACCEPT for the last explicitly retired offer
                // must cancel exactly that token, never another actual view.
                if self.retired == Some(identity) {
                    self.retired = None;
                    return Ok(Event::Send(identity.control(CANCEL)));
                }
                let Some(pending) = self
                    .pending
                    .as_ref()
                    .filter(|pending| pending.identity == identity)
                else {
                    return Ok(Event::Ignore);
                };
                let valid = window == 0
                    && self.active.is_none()
                    && owner(&pending.item)
                    && self
                        .expected
                        .as_ref()
                        .is_some_and(|(_, sent)| sent.elapsed() < AGE);
                self.clear_request();
                if !valid {
                    return Ok(Event::Send(identity.control(CANCEL)));
                }
                self.active = Some((identity, false));
                Ok(Event::Accept(i32::from(identity.sync)))
            }
            REJECT => {
                if self.retired == Some(identity) {
                    self.retired = None;
                }
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.identity == identity)
                {
                    self.clear_request();
                }
                Ok(Event::Ignore)
            }
            OWNER_EXIT => {
                if self.active.is_some_and(|(active, _)| active == identity)
                    && window == i32::from(identity.sync)
                {
                    self.active = Some((identity, true));
                    return Ok(Event::Exit(window));
                }
                Ok(Event::Ignore)
            }
            _ => Err("unexpected worn cargo server opcode".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer_bytes(identity: Identity) -> Vec<u8> {
        let mut b = identity.control(OFFER);
        let owner = b"quark:backpack";
        let owner_len = u8::try_from(owner.len()).unwrap_or_default();
        assert_eq!(usize::from(owner_len), owner.len());
        b.push(owner_len);
        b.extend_from_slice(owner);
        b.extend_from_slice(&1u16.to_be_bytes());
        b.push(owner_len);
        b.extend_from_slice(owner);
        b
    }

    #[test]
    fn only_actual_pending_owner_opens_and_exact_controls_close() {
        let mut session = Session::default();
        let identity = Identity {
            token: [23; 16],
            sync: 7,
        };
        let other = Identity {
            token: [24; 16],
            sync: 7,
        };
        let data = offer_bytes(identity);
        let owner = |id: &str| id == "quark:backpack";
        assert!(matches!(
            session.receive(&data, 0, owner),
            Ok(Event::Ignore)
        ));
        assert!(session.prepare("quark:backpack", 0, true).is_ok());
        assert!(
            matches!(session.receive(&data, 0, owner), Ok(Event::Send(ack)) if ack == identity.control(ACK))
        );
        assert!(matches!(
            session.receive(&other.control(ACCEPT), 0, owner),
            Ok(Event::Ignore)
        ));
        assert!(matches!(
            session.receive(&identity.control(ACCEPT), 0, owner),
            Ok(Event::Accept(7))
        ));
        assert!(session.can_click(7));
        assert!(matches!(
            session.receive(&other.control(OWNER_EXIT), 7, owner),
            Ok(Event::Ignore)
        ));
        assert!(session.can_click(7));
        assert!(matches!(
            session.receive(&identity.control(OWNER_EXIT), 7, owner),
            Ok(Event::Exit(7))
        ));
        assert!(!session.can_click(7));
        session.closed(7);
        assert!(session.can_click(0));
    }

    #[test]
    fn stale_accept_cancels_only_exact_token_and_malformed_offer_never_acks() {
        let mut session = Session::default();
        let identity = Identity {
            token: [26; 16],
            sync: 8,
        };
        let owner = |id: &str| id == "quark:backpack";
        assert!(session.prepare("quark:backpack", 0, true).is_ok());
        let mut data = offer_bytes(identity);
        data.push(0);
        assert!(session.receive(&data, 0, owner).is_err());
        data.pop();
        assert!(matches!(
            session.receive(&data, 0, owner),
            Ok(Event::Send(_))
        ));
        assert!(
            matches!(session.receive(&identity.control(ACCEPT), 9, owner), Ok(Event::Send(cancel)) if cancel == identity.control(CANCEL))
        );
    }
}
