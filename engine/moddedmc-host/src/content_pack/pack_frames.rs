//! Bounded resource-pack object framing, shared by the game-connection transport and its tests.
pub(super) const REQUEST_SIZE: usize = 37;
pub(super) const CHUNK_SIZE: usize = 64 * 1024;
const HEADER: usize = 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    Manifest,
    Asset,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Request {
    pub id: u32,
    pub kind: Kind,
    pub digest: [u8; 32],
}

impl Request {
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        let bytes: &[u8; REQUEST_SIZE] = bytes.try_into().ok()?;
        let (id, rest) = bytes.split_first_chunk::<4>()?;
        let id = u32::from_be_bytes(*id);
        if id == 0 || id > i32::MAX as u32 {
            return None;
        }
        let kind = match *rest.first()? {
            0 => Kind::Manifest,
            1 => Kind::Asset,
            _ => return None,
        };
        Some(Self {
            id,
            kind,
            digest: rest.get(1..)?.try_into().ok()?,
        })
    }
}

pub(super) fn frame(id: u32, total: i32, offset: u32, bytes: &[u8]) -> Vec<u8> {
    debug_assert!(bytes.len() <= CHUNK_SIZE);
    let mut frame = Vec::with_capacity(HEADER + bytes.len());
    frame.extend_from_slice(&id.to_be_bytes());
    frame.extend_from_slice(&total.to_be_bytes());
    frame.extend_from_slice(&offset.to_be_bytes());
    frame.extend_from_slice(bytes);
    frame
}

#[cfg(test)]
mod tests {
    use super::{Kind, REQUEST_SIZE, Request, frame};

    #[test]
    fn request_accepts_only_exact_known_frames() {
        let mut bytes = [5u8; REQUEST_SIZE];
        bytes[..4].copy_from_slice(&7u32.to_be_bytes());
        bytes[4] = 1;
        assert_eq!(
            Request::decode(&bytes),
            Some(Request {
                id: 7,
                kind: Kind::Asset,
                digest: [5; 32]
            })
        );
        assert_eq!(Request::decode(&bytes[..36]), None);
        bytes[4] = 2;
        assert_eq!(Request::decode(&bytes), None);
        bytes[4] = 0;
        bytes[..4].fill(0);
        assert_eq!(Request::decode(&bytes), None);
    }

    #[test]
    fn response_metadata_is_big_endian_and_not_length_prefixed() {
        assert_eq!(
            frame(7, 9, 4, b"x"),
            vec![0, 0, 0, 7, 0, 0, 0, 9, 0, 0, 0, 4, b'x']
        );
        assert_eq!(
            frame(7, -1, 0, b""),
            vec![0, 0, 0, 7, 255, 255, 255, 255, 0, 0, 0, 0]
        );
    }
}
