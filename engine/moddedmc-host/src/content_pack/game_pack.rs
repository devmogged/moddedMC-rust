//! Optional configuration transport for the same immutable files served over HTTP.
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak};

use pumpkin_core::net::java::pending::{
    ConfigurationPackFrame, ConfigurationPackResponse as Response,
};
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};

use super::{
    AssetArchive, BlobIndex, CatalogFiles, MAX_ASSET, MAX_CATALOG_MANIFEST, archive::Archive,
    open_asset_archive,
};
use crate::content_pack::pack_frames::{
    ARCHIVE_SLICE_SIZE, CHUNK_SIZE, Kind, MAX_ARCHIVE_SIZE, MAX_WHOLE_ZIP_SIZE, Request, frame,
};
use std::{
    fs::File,
    io,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

type Frames = Box<dyn Iterator<Item = ConfigurationPackFrame> + Send>;
static SOURCE: OnceLock<Arc<Source>> = OnceLock::new();
// Four maximum-sized assets can reside on the heap, shared by all active joins.
const RESIDENT_KIB: usize = 32 * 1024;

struct CatalogWitness {
    manifest: PathBuf,
    manifest_hash: [u8; 32],
    index: PathBuf,
}

struct Source {
    catalog: Option<CatalogWitness>,
    zip: PathBuf,
    archive: Option<ArchiveWitness>,
    resident: Arc<Semaphore>,
    state: Arc<Mutex<Reader>>,
}

#[derive(Clone, Copy)]
struct ArchiveWitness {
    digest: [u8; 32],
    size: u64,
}

#[derive(Default)]
struct Reader {
    index: Option<BlobIndex>,
    zip: Option<AssetArchive>,
    live: HashMap<(Kind, [u8; 32]), Weak<Object>>,
    inserts: usize,
}

impl Source {
    fn prepare(&self, r: Request, reader: &mut Reader) -> io::Result<ObjectFrames> {
        let key = (r.kind, r.digest);
        if let Some(existing) = reader.live.get(&key).and_then(Weak::upgrade) {
            return ObjectFrames::open(r.id, existing);
        }
        let folder = self.zip.parent().unwrap_or_else(|| Path::new("."));
        let body = match r.kind {
            Kind::Manifest => {
                let catalog = self
                    .catalog
                    .as_ref()
                    .filter(|catalog| r.digest == catalog.manifest_hash)
                    .ok_or(io::ErrorKind::NotFound)?;
                let file = File::open(&catalog.manifest)?;
                let size = file.metadata()?.len();
                Object::read(
                    file,
                    size,
                    MAX_CATALOG_MANIFEST as u64,
                    &self.resident,
                    folder,
                )?
            }
            Kind::Asset => {
                let catalog = self.catalog.as_ref().ok_or(io::ErrorKind::NotFound)?;
                if reader.index.is_none() {
                    reader.index = Some(BlobIndex::load(&catalog.index)?);
                }
                let entry = reader
                    .index
                    .as_ref()
                    .and_then(|index| index.get_digest(&r.digest))
                    .ok_or(io::ErrorKind::NotFound)?;
                if reader.zip.is_none() {
                    reader.zip = Some(open_asset_archive(&self.zip)?);
                }
                let file = reader
                    .zip
                    .as_mut()
                    .ok_or(io::ErrorKind::NotFound)?
                    .by_name(entry)
                    .map_err(io::Error::other)?;
                let size = file.size();
                Object::read(file, size, MAX_ASSET, &self.resident, folder)?
            }
            Kind::ArchiveSlice(index) | Kind::WholeZipSlice(index) => {
                // Kind 2 remains the catalog-bound cold optimization. Kind 3 is
                // available only from an explicitly archive-only source.
                let whole = matches!(r.kind, Kind::WholeZipSlice(_));
                if whole == self.catalog.is_some() {
                    return Err(io::ErrorKind::NotFound.into());
                }
                let archive = self
                    .archive
                    .filter(|archive| archive.digest == r.digest)
                    .ok_or(io::ErrorKind::NotFound)?;
                let offset = u64::from(index) * ARCHIVE_SLICE_SIZE;
                if offset >= archive.size {
                    return Err(io::ErrorKind::NotFound.into());
                }
                let size = (archive.size - offset).min(ARCHIVE_SLICE_SIZE);
                let mut file = File::open(&self.zip)?;
                if file.metadata()?.len() != archive.size {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                file.seek(SeekFrom::Start(offset))?;
                Object::read(
                    file.take(size),
                    size,
                    ARCHIVE_SLICE_SIZE,
                    &self.resident,
                    folder,
                )?
            }
        };
        let object = Arc::new(body);
        // Keep only active payloads; the weak index never pins an asset or a scratch file.
        if reader.inserts.is_multiple_of(256) {
            reader.live.retain(|_, old| old.strong_count() != 0);
        }
        reader.inserts = reader.inserts.wrapping_add(1);
        reader.live.insert(key, Arc::downgrade(&object));
        ObjectFrames::open(r.id, object)
    }
}

enum Object {
    Resident {
        bytes: Box<[u8]>,
        _budget: OwnedSemaphorePermit,
    },
    Spool {
        file: tempfile::NamedTempFile,
        len: usize,
    },
}

impl Object {
    fn read(
        mut input: impl Read,
        size: u64,
        limit: u64,
        memory: &Arc<Semaphore>,
        dir: &Path,
    ) -> io::Result<Self> {
        if size > limit {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let len = usize::try_from(size).map_err(io::Error::other)?;
        let kib = u32::try_from(size.div_ceil(1024)).map_err(io::Error::other)?;
        if let Ok(permit) = memory.clone().try_acquire_many_owned(kib) {
            let mut bytes = vec![0; len].into_boxed_slice();
            input.read_exact(&mut bytes)?;
            if input.read(&mut [0])? != 0 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            return Ok(Self::Resident {
                bytes,
                _budget: permit,
            });
        }
        // A slow link doesn't get to reserve a decompression worker. If live
        // payloads fill the heap allowance, spool a single private copy per
        // distinct live object; the last receiver releases its file.
        let mut file = tempfile::Builder::new()
            .prefix(".game-pack-")
            .tempfile_in(dir)?;
        let actual = io::copy(&mut input.take(size + 1), file.as_file_mut())?;
        if actual != size {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self::Spool { file, len })
    }
}

// If the operator supplies a public pack URL, preserve their existing HTTP/CDN path.
// Otherwise capable companions can join through a game-only tunnel without setup.
fn use_game_transport(mode: Option<&str>, custom_url: bool) -> bool {
    match mode {
        Some("game") => true,
        None | Some("auto") => !custom_url,
        // In particular, an explicit "http" preserves the old behavior.
        _ => false,
    }
}

pub(super) fn configure(catalog: &CatalogFiles, zip: &Path, resource: &Archive) {
    let configured_mode = std::env::var("MODDEDMC_PACK_TRANSPORT").ok();
    if !use_game_transport(
        configured_mode.as_deref(),
        std::env::var_os("MODDEDMC_PACK_URL").is_some(),
    ) {
        return;
    }
    let _ = SOURCE.set(Arc::new(Source {
        catalog: Some(CatalogWitness {
            manifest: catalog.manifest_path.clone(),
            manifest_hash: catalog.manifest_hash,
            index: catalog.blob_index_path.clone(),
        }),
        zip: zip.to_owned(),
        archive: (resource.size > 0 && resource.size <= MAX_ARCHIVE_SIZE).then_some(
            ArchiveWitness {
                digest: resource.sha256,
                size: resource.size,
            },
        ),
        resident: Arc::new(Semaphore::new(RESIDENT_KIB)),
        state: Arc::new(Mutex::new(Reader::default())),
    }));
}

pub fn available() -> bool {
    SOURCE.get().is_some()
}

pub fn archive_bytes() -> Option<u32> {
    let source = SOURCE.get()?;
    source.catalog.as_ref()?;
    u32::try_from(source.archive?.size).ok()
}

// If a hashed catalog cannot be produced, matched clients may still request the
// exact generated ZIP over the game connection. Check the immutable archive's
// ordinary ZIP directory bounds before enabling the new offer.
pub(super) fn configure_whole_zip(zip: &Path, resource: &Archive) {
    let mode = std::env::var("MODDEDMC_PACK_TRANSPORT").ok();
    if !use_game_transport(
        mode.as_deref(),
        std::env::var_os("MODDEDMC_PACK_URL").is_some(),
    ) || resource.size == 0
        || resource.size > MAX_WHOLE_ZIP_SIZE
    {
        return;
    }
    if let Err(error) = super::whole_zip::validate_metadata(zip, resource.size) {
        tracing::info!(%error, "moddedmc: whole ZIP game transport not offered");
        return;
    }
    if SOURCE
        .set(Arc::new(Source {
            catalog: None,
            zip: zip.to_owned(),
            archive: Some(ArchiveWitness {
                digest: resource.sha256,
                size: resource.size,
            }),
            resident: Arc::new(Semaphore::new(RESIDENT_KIB)),
            state: Arc::new(Mutex::new(Reader::default())),
        }))
        .is_ok()
    {
        tracing::info!(
            bytes = resource.size,
            "moddedmc: whole ZIP game transport available"
        );
    }
}

pub fn whole_zip() -> Option<([u8; 32], u32)> {
    let source = SOURCE.get()?;
    if source.catalog.is_some() {
        return None;
    }
    let witness = source.archive?;
    Some((witness.digest, u32::try_from(witness.size).ok()?))
}

struct ObjectFrames {
    request: u32,
    total: i32,
    offset: usize,
    sent_empty: bool,
    // Close a spool reader before the last owner tries to unlink the private file.
    disk: Option<File>,
    object: Arc<Object>,
}

impl ObjectFrames {
    fn open(request: u32, object: Arc<Object>) -> io::Result<Self> {
        let (len, disk) = match object.as_ref() {
            Object::Resident { bytes, .. } => (bytes.len(), None),
            Object::Spool { file, len } => (*len, Some(file.reopen()?)),
        };
        Ok(Self {
            request,
            total: i32::try_from(len).map_err(io::Error::other)?,
            offset: 0,
            sent_empty: false,
            object,
            disk,
        })
    }
}

fn spool_frame(
    file: &mut File,
    len: usize,
    request: u32,
    total: i32,
    offset: u32,
) -> io::Result<Vec<u8>> {
    let read = || {
        let mut chunk = vec![0; len];
        file.read_exact(&mut chunk)?;
        Ok(frame(request, total, offset, &chunk))
    };
    // The server uses a multithread runtime. Hand off its executor core while
    // doing a local-file read; on a standalone synchronous test there is no core.
    if tokio::runtime::Handle::try_current()
        .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread)
    {
        tokio::task::block_in_place(read)
    } else {
        let mut read = read;
        read()
    }
}

impl Iterator for ObjectFrames {
    type Item = ConfigurationPackFrame;

    fn next(&mut self) -> Option<Self::Item> {
        if self.total == 0 && !self.sent_empty {
            self.sent_empty = true;
            return Some(ConfigurationPackFrame {
                data: frame(self.request, self.total, 0, &[]),
                content_bytes: 0,
            });
        }
        if self.offset >= self.total as usize {
            return None;
        }
        let end = (self.offset + CHUNK_SIZE).min(self.total as usize);
        let result = match self.object.as_ref() {
            Object::Resident { bytes, .. } => frame(
                self.request,
                self.total,
                self.offset as u32,
                &bytes[self.offset..end],
            ),
            Object::Spool { .. } => {
                // A fixed-size buffer per emitted frame, independent of total object size.
                let Some(bytes) = self.disk.as_mut().and_then(|f| {
                    spool_frame(
                        f,
                        end - self.offset,
                        self.request,
                        self.total,
                        self.offset as u32,
                    )
                    .ok()
                }) else {
                    self.offset = self.total as usize;
                    return Some(ConfigurationPackFrame {
                        data: frame(self.request, -1, 0, &[]),
                        content_bytes: 0,
                    });
                };
                bytes
            }
        };
        let content_bytes = end - self.offset;
        self.offset = end;
        Some(ConfigurationPackFrame {
            data: result,
            content_bytes,
        })
    }
}

pub fn respond(bytes: Vec<u8>) -> Response {
    Box::pin(async move {
        let request = Request::decode(&bytes)?;
        let source = Arc::clone(SOURCE.get()?);
        let identity = request.object_identity();
        let refused = || -> Frames {
            Box::new(std::iter::once(ConfigurationPackFrame {
                data: frame(request.id, -1, 0, &[]),
                content_bytes: 0,
            }))
        };
        // The archive is read under its own short-lived lock, never while the
        // engine writes frames. A canceled preparation retains that lock only
        // until its bounded blocking read ends.
        let mut state = Arc::clone(&source.state).lock_owned().await;
        let prepared =
            tokio::task::spawn_blocking(move || source.prepare(request, &mut state)).await;
        match prepared {
            Ok(Ok(frames)) => Some((identity, Box::new(frames) as Frames)),
            _ => Some((identity, refused())),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::use_game_transport;

    #[test]
    fn concurrent_senders_do_not_own_the_archive_reader_or_exceed_the_heap_budget()
    -> std::io::Result<()> {
        use super::{
            Arc, BlobIndex, CHUNK_SIZE, CatalogWitness, File, Kind, Mutex, Object, Reader, Request,
            Semaphore, Source,
        };
        use std::{fs, io::Write as _};
        use zip::{ZipWriter, write::SimpleFileOptions};

        let dir = tempfile::tempdir()?;
        let zip = dir.path().join("pack.zip");
        let name = "assets/fixture/sound.ogg";
        let body = vec![7; CHUNK_SIZE + 11];
        let mut archive = ZipWriter::new(File::create(&zip)?);
        archive
            .start_file(name, SimpleFileOptions::default())
            .map_err(std::io::Error::other)?;
        archive.write_all(&body)?;
        drop(archive.finish().map_err(std::io::Error::other)?);
        let index = dir.path().join("index");
        fs::write(
            &index,
            BlobIndex::from_parts(vec![([2; 32], 0, name.len() as u32)], name.into()).encode()?,
        )?;
        let manifest = dir.path().join("manifest");
        fs::write(&manifest, [1; 1024])?;
        let source = Source {
            catalog: Some(CatalogWitness {
                manifest,
                manifest_hash: [1; 32],
                index,
            }),
            zip,
            archive: None,
            resident: Arc::new(Semaphore::new(1)),
            state: Arc::new(Mutex::new(Reader::default())),
        };
        let mut state = Reader::default();
        // Five live readers of the same manifest require a single 1 KiB reservation.
        let open = |id, kind, digest| Request { id, kind, digest };
        let mut slow = Vec::new();
        for id in 1..=5 {
            slow.push(source.prepare(open(id, Kind::Manifest, [1; 32]), &mut state)?);
        }
        assert_eq!(source.resident.available_permits(), 0);
        assert!(slow.iter().all(|r| Arc::ptr_eq(&slow[0].object, &r.object)));
        // A sixth peer can fetch an entirely different object while the prior five
        // haven't read a single byte. Independent file cursors share the single spool.
        let mut a = source.prepare(open(6, Kind::Asset, [2; 32]), &mut state)?;
        let b = source.prepare(open(7, Kind::Asset, [2; 32]), &mut state)?;
        assert!(Arc::ptr_eq(&a.object, &b.object));
        let Object::Spool { file, .. } = a.object.as_ref() else {
            return Err(std::io::Error::other("expected bounded disk backing"));
        };
        let scratch = file.path().to_owned();
        assert_eq!(
            a.next()
                .ok_or_else(|| std::io::Error::other("missing fixture frame"))?
                .data[12..],
            body[..CHUNK_SIZE]
        );
        let bytes: Vec<_> = b.flat_map(|f| f.data.into_iter().skip(12)).collect();
        assert_eq!(bytes, body);
        assert_eq!(
            a.next()
                .ok_or_else(|| std::io::Error::other("missing fixture frame"))?
                .data[12..],
            body[CHUNK_SIZE..]
        );
        assert!(a.next().is_none());
        assert!(scratch.exists());
        drop(a);
        assert!(!scratch.exists());
        drop(slow);
        assert_eq!(source.resident.available_permits(), 1);
        Ok(())
    }

    #[test]
    fn archive_slices_serve_only_current_exact_bounded_zip_ranges() -> std::io::Result<()> {
        use super::{
            ARCHIVE_SLICE_SIZE, Arc, ArchiveWitness, CatalogWitness, File, Kind, Mutex, Reader,
            Request, Semaphore, Source,
        };
        use sha2::{Digest, Sha256};
        use std::{fs, io::Write as _};
        use zip::{ZipWriter, write::SimpleFileOptions};
        let dir = tempfile::tempdir()?;
        let zip = dir.path().join("pack.zip");
        let mut writer = ZipWriter::new(File::create(&zip)?);
        writer
            .start_file(
                "assets/fixture/data.bin",
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )
            .map_err(std::io::Error::other)?;
        writer.write_all(&vec![7; ARCHIVE_SLICE_SIZE as usize + 11])?;
        drop(writer.finish().map_err(std::io::Error::other)?);
        let bytes = fs::read(&zip)?;
        let digest = Sha256::digest(&bytes).into();
        let source = Source {
            catalog: Some(CatalogWitness {
                manifest: dir.path().join("manifest"),
                manifest_hash: [1; 32],
                index: dir.path().join("index"),
            }),
            zip,
            archive: Some(ArchiveWitness {
                digest,
                size: bytes.len() as u64,
            }),
            resident: Arc::new(Semaphore::new(1)),
            state: Arc::new(Mutex::new(Reader::default())),
        };
        let mut state = Reader::default();
        let request = |id, index, digest| Request {
            id,
            kind: Kind::ArchiveSlice(index),
            digest,
        };
        let first = source.prepare(request(1, 0, digest), &mut state)?;
        let repeated = source.prepare(request(2, 0, digest), &mut state)?;
        assert!(Arc::ptr_eq(&first.object, &repeated.object));
        assert_eq!(source.resident.available_permits(), 1);
        let first_bytes: Vec<_> = first.flat_map(|f| f.data.into_iter().skip(12)).collect();
        assert_eq!(first_bytes, bytes[..ARCHIVE_SLICE_SIZE as usize]);
        let second = source.prepare(request(3, 1, digest), &mut state)?;
        let second_bytes: Vec<_> = second.flat_map(|f| f.data.into_iter().skip(12)).collect();
        assert_eq!(second_bytes, bytes[ARCHIVE_SLICE_SIZE as usize..]);
        assert!(source.prepare(request(4, 2, digest), &mut state).is_err());
        assert!(source.prepare(request(5, 0, [0; 32]), &mut state).is_err());
        drop(repeated);
        fs::OpenOptions::new()
            .write(true)
            .open(&source.zip)?
            .set_len(1)?;
        assert!(source.prepare(request(6, 0, digest), &mut state).is_err());
        Ok(())
    }

    #[test]
    fn whole_zip_source_has_no_catalog_and_serves_only_its_exact_ranges() -> std::io::Result<()> {
        use super::{
            ARCHIVE_SLICE_SIZE, Arc, ArchiveWitness, Kind, Mutex, Reader, Request, Semaphore,
            Source,
        };
        use sha2::{Digest, Sha256};
        use std::fs;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("whole.zip");
        let bytes = vec![3; ARCHIVE_SLICE_SIZE as usize + 11];
        fs::write(&path, &bytes)?;
        let digest = Sha256::digest(&bytes).into();
        let source = Source {
            catalog: None,
            zip: path,
            archive: Some(ArchiveWitness {
                digest,
                size: bytes.len() as u64,
            }),
            resident: Arc::new(Semaphore::new(1)),
            state: Arc::new(Mutex::new(Reader::default())),
        };
        let mut state = Reader::default();
        let request = |kind, digest| Request {
            id: 1,
            kind,
            digest,
        };
        for kind in [
            Kind::Manifest,
            Kind::Asset,
            Kind::ArchiveSlice(0),
            Kind::WholeZipSlice(2),
        ] {
            assert!(source.prepare(request(kind, digest), &mut state).is_err());
        }
        assert!(
            source
                .prepare(request(Kind::WholeZipSlice(0), [0; 32]), &mut state)
                .is_err()
        );
        for index in 0..2 {
            let frames = source.prepare(request(Kind::WholeZipSlice(index), digest), &mut state)?;
            let received: Vec<_> = frames.flat_map(|f| f.data.into_iter().skip(12)).collect();
            let start = index as usize * ARCHIVE_SLICE_SIZE as usize;
            let end = (start + ARCHIVE_SLICE_SIZE as usize).min(bytes.len());
            assert_eq!(received, bytes[start..end]);
        }
        Ok(())
    }

    #[test]
    fn default_single_tunnel_and_configured_http_both_remain_usable() {
        assert!(use_game_transport(None, false));
        assert!(!use_game_transport(None, true));
        assert!(use_game_transport(Some("auto"), false));
        assert!(!use_game_transport(Some("auto"), true));
        assert!(use_game_transport(Some("game"), true));
        assert!(!use_game_transport(Some("http"), false));
        assert!(!use_game_transport(Some("invalid"), false));
    }
}
