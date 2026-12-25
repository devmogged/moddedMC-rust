//! Bounded resource-pack object framing, shared by the game-connection transport and its tests.
pub(super) const REQUEST_SIZE: usize = 37;
const SLICE_REQUEST_SIZE: usize = REQUEST_SIZE + 4;
pub(super) const CHUNK_SIZE: usize = 64 * 1024;
pub(super) const ARCHIVE_SLICE_SIZE: u64 = 4 * 1024 * 1024;
pub(super) const MAX_ARCHIVE_SIZE: u64 = 64 * 1024 * 1024;
pub(super) const MAX_WHOLE_ZIP_SIZE: u64 = 128 * 1024 * 1024;
const HEADER: usize = 12;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Kind {
    Manifest,
    Asset,
    ArchiveSlice(u32),
    WholeZipSlice(u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Request {
    pub id: u32,
    pub kind: Kind,
    pub digest: [u8; 32],
}

impl Request {
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        let id = u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?);
        if id == 0 || id > i32::MAX as u32 {
            return None;
        }
        let kind = match (*bytes.get(4)?, bytes.len()) {
            (0, REQUEST_SIZE) => Kind::Manifest,
            (1, REQUEST_SIZE) => Kind::Asset,
            (2, SLICE_REQUEST_SIZE) => {
                let slice = u32::from_be_bytes(bytes.get(REQUEST_SIZE..)?.try_into().ok()?);
                if u64::from(slice) >= MAX_ARCHIVE_SIZE / ARCHIVE_SLICE_SIZE {
                    return None;
                }
                Kind::ArchiveSlice(slice)
            }
            (3, SLICE_REQUEST_SIZE) => {
                let slice = u32::from_be_bytes(bytes.get(REQUEST_SIZE..)?.try_into().ok()?);
                if u64::from(slice) >= MAX_WHOLE_ZIP_SIZE / ARCHIVE_SLICE_SIZE {
                    return None;
                }
                Kind::WholeZipSlice(slice)
            }
            _ => return None,
        };
        Some(Self {
            id,
            kind,
            digest: bytes.get(5..REQUEST_SIZE)?.try_into().ok()?,
        })
    }

    // The engine grants disk time only for previously unseen content. A
    // fixed archive slice has an immutable identity independent of request ID.
    pub(super) fn object_identity(self) -> [u8; 32] {
        use sha2::{Digest, Sha256};

        let (tag, index) = match self.kind {
            Kind::ArchiveSlice(index) => (b"moddedmc-game-pack-archive-slice-v1".as_slice(), index),
            Kind::WholeZipSlice(index) => {
                (b"moddedmc-game-pack-whole-zip-slice-v1".as_slice(), index)
            }
            _ => return self.digest,
        };
        let mut hash = Sha256::new();
        hash.update(tag);
        hash.update(self.digest);
        hash.update(index.to_be_bytes());
        hash.finalize().into()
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
    fn archive_slice_request_is_fixed_and_progress_identity_ignores_wire_id()
    -> Result<(), &'static str> {
        let mut bytes = [0u8; super::SLICE_REQUEST_SIZE];
        bytes[..4].copy_from_slice(&7u32.to_be_bytes());
        bytes[4] = 2;
        bytes[5..REQUEST_SIZE].fill(9);
        bytes[REQUEST_SIZE..].copy_from_slice(&15u32.to_be_bytes());
        let request = Request::decode(&bytes).ok_or("valid bounded slice")?;
        assert_eq!(request.kind, Kind::ArchiveSlice(15));
        assert_ne!(request.object_identity(), request.digest);
        assert!(Request::decode(&bytes[..REQUEST_SIZE]).is_none());
        bytes[..4].copy_from_slice(&8u32.to_be_bytes());
        assert_eq!(
            Request::decode(&bytes).ok_or("retry")?.object_identity(),
            request.object_identity()
        );
        bytes[REQUEST_SIZE..].copy_from_slice(&14u32.to_be_bytes());
        assert_ne!(
            Request::decode(&bytes)
                .ok_or("other slice")?
                .object_identity(),
            request.object_identity()
        );
        bytes[REQUEST_SIZE..].copy_from_slice(&16u32.to_be_bytes());
        assert!(Request::decode(&bytes).is_none());
        bytes[4] = 1;
        assert!(Request::decode(&bytes).is_none());
        Ok(())
    }

    #[test]
    fn whole_zip_slices_are_separate_and_bounded() -> Result<(), &'static str> {
        let mut bytes = [3u8; super::SLICE_REQUEST_SIZE];
        bytes[..4].copy_from_slice(&7u32.to_be_bytes());
        bytes[4] = 3;
        bytes[REQUEST_SIZE..].copy_from_slice(&31u32.to_be_bytes());
        let full = Request::decode(&bytes).ok_or("whole archive final slice")?;
        assert_eq!(full.kind, Kind::WholeZipSlice(31));
        assert!(Request::decode(&bytes[..REQUEST_SIZE]).is_none());
        bytes[..4].copy_from_slice(&8u32.to_be_bytes());
        assert_eq!(
            Request::decode(&bytes).ok_or("retry")?.object_identity(),
            full.object_identity()
        );
        bytes[REQUEST_SIZE..].copy_from_slice(&32u32.to_be_bytes());
        assert!(Request::decode(&bytes).is_none());
        bytes[4] = 3;
        bytes[REQUEST_SIZE..].copy_from_slice(&15u32.to_be_bytes());
        let whole = Request::decode(&bytes).ok_or("whole 15")?;
        assert_ne!(whole.object_identity(), full.object_identity());
        bytes[4] = 2;
        let existing = Request::decode(&bytes).ok_or("old 15")?;
        assert_ne!(whole.object_identity(), existing.object_identity());
        bytes[REQUEST_SIZE..].copy_from_slice(&16u32.to_be_bytes());
        assert!(Request::decode(&bytes).is_none());
        Ok(())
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
