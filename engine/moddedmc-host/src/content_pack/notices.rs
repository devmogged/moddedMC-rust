//! Preserve explicit distribution notices with the resources a client actually downloads.

use super::{Arc, AssetRoot, AssetRoots, BTreeMap, Pack, ShippedAsset, io, read_shipped_asset};
use crate::mmc_archive::MmcArchive;

// A root license precedes the explicit namespaced license so its existing path stays stable.
// When their bytes differ, both survive. Avoid copying arbitrary text or another mod’s metadata.
pub(super) type PackageNotices = BTreeMap<(String, &'static str), Vec<ShippedAsset>>;

impl AssetRoots {
    pub(super) fn register_archive(&mut self, id: &str, archive: Arc<MmcArchive>) {
        for name in ["license", "credit"] {
            let path = format!("assets/{id}/moddedmc/notices/{name}.txt");
            let sources = (name == "license")
                .then_some(archive.root_notice)
                .flatten()
                .into_iter()
                .chain(archive.entry_meta(&path))
                .map(|(index, size)| ShippedAsset::Archive(Arc::clone(&archive), index, size))
                .collect::<Vec<_>>();
            if !sources.is_empty() {
                self.notices.insert((id.to_owned(), name), sources);
            }
        }
        self.push(AssetRoot::Mmc(archive));
    }
}

impl Pack {
    pub(super) fn add_notices(&mut self, notices: &PackageNotices) -> io::Result<()> {
        for ((id, name), sources) in notices {
            let prefix = format!("assets/{id}/moddedmc/notices/{name}");
            for notice in sources {
                let bytes = read_shipped_asset(notice).ok_or_else(|| {
                    io::Error::other(format!("could not read bundled {name} for {id}"))
                })?;
                self.insert_notice(&prefix, bytes);
            }
        }
        Ok(())
    }

    fn insert_notice(&mut self, prefix: &str, bytes: Vec<u8>) {
        // Preserve prior notices or other client content; pick a stable vacant slot.
        for slot in 0usize.. {
            let path = if slot == 0 {
                format!("{prefix}.txt")
            } else {
                format!("{prefix}-{slot}.txt")
            };
            match self.files.entry(path) {
                std::collections::btree_map::Entry::Occupied(entry) if entry.get() != &bytes => {
                    continue;
                }
                std::collections::btree_map::Entry::Occupied(_) => {}
                std::collections::btree_map::Entry::Vacant(entry) => {
                    if slot != 0 {
                        tracing::info!(path = %entry.key(), "moddedmc: preserved existing notice; bundled notice uses alternate path");
                    }
                    entry.insert(bytes);
                }
            }
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, fs::File};

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::{
        content_pack::{BlobIndex, hex, open_asset_archive, read_zip_asset},
        mmc_archive::write_test_zip,
    };

    #[test]
    fn existing_notice_content_is_never_overwritten() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut roots = AssetRoots::default();
        let native = dir.path().join("fixture.mmc");
        write_test_zip(&native, &[("LICENSE.md", b"canonical")])?;
        let archive = MmcArchive::from_file("fixture".into(), native).map_err(io::Error::other)?;
        roots.register_archive("fixture", archive);
        let mut pack = Pack::default();
        let prefix = "assets/fixture/moddedmc/notices/license";
        for (name, bytes) in [
            (".txt", b"custom notice".as_slice()),
            ("-1.txt", b"other credits"),
        ] {
            pack.files.insert(format!("{prefix}{name}"), bytes.to_vec());
        }
        pack.add_notices(&roots.notices)?;
        pack.add_notices(&roots.notices)?;
        assert_eq!(pack.files.len(), 3);
        assert_eq!(pack.files[&format!("{prefix}.txt")], b"custom notice");
        assert_eq!(pack.files[&format!("{prefix}-1.txt")], b"other credits");
        assert_eq!(pack.files[&format!("{prefix}-2.txt")], b"canonical");
        Ok(())
    }

    #[test]
    fn only_own_canonical_notices_are_served_and_distinct_licenses_survive() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let native = dir.path().join("saints.mmc");
        let license = "assets/saints/moddedmc/notices/license.txt";
        let credit = "assets/saints/moddedmc/notices/credit.txt";
        write_test_zip(
            &native,
            &[
                ("LICENSE.md", b"root"),
                (license, b"original-license"),
                (credit, b"credit\r\n"),
                ("assets/other/moddedmc/notices/credit.txt", b"wrong owner"),
                (
                    "assets/saints/moddedmc/notices/notes.txt",
                    b"not a distribution notice",
                ),
                ("CREDIT.md", b"unselected"),
            ],
        )?;
        let mut roots = AssetRoots::default();
        let archive = MmcArchive::from_file("saints".into(), native).map_err(io::Error::other)?;
        roots.register_archive("saints", archive);
        let mut pack = Pack::default();
        pack.add_notices(&roots.notices)?;
        pack.add_notices(&roots.notices)?;
        let zip_path = dir.path().join("pack.zip");
        drop(pack.write_zip(File::create(&zip_path)?)?);
        let mut zip = open_asset_archive(&zip_path)?;
        let catalog = pack
            .catalog("saints", dir.path())?
            .ok_or_else(|| io::Error::other("no catalog"))?;
        let index = BlobIndex::load(&catalog.blob_index_path)?;
        let alternate = "assets/saints/moddedmc/notices/license-1.txt";
        assert_eq!(zip.len(), 3);
        for (path, bytes) in [
            (license, b"root".as_slice()),
            (alternate, b"original-license"),
            (credit, b"credit\r\n"),
        ] {
            assert_eq!(read_zip_asset(&mut zip, path)?.as_ref(), bytes);
            assert_eq!(index.get(&hex(&Sha256::digest(bytes))), Some(path));
        }
        Ok(())
    }

    #[test]
    fn loaded_package_licenses_match_served_zip_and_catalog() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut roots = AssetRoots::default();
        let cases: [(&str, Option<&[u8]>); 3] = [
            ("farmersdelight", Some(b"Synthetic FD notice\r\n")),
            ("other", Some(b"Synthetic other notice\n")),
            ("no_notice", None),
        ];
        for (id, notice) in cases {
            let path = dir.path().join(format!("{id}.mmc"));
            let mut entries: Vec<(&str, &[u8])> = vec![
                ("README.md", b"not a license"),
                ("assets/fixture/lang/en_us.json", b"{}"),
            ];
            if let Some(bytes) = notice {
                entries.push(("LICENSE.md", bytes));
            }
            write_test_zip(&path, &entries)?;
            let archive = MmcArchive::from_file(id.into(), path).map_err(io::Error::other)?;
            assert_eq!(archive.asset_paths().len(), 1);
            assert!(archive.data_paths().is_empty());
            roots.register_archive(id, archive);
        }
        let mut pack = Pack::default();
        pack.add_notices(&roots.notices)?;
        let zip_path = dir.path().join("pack.zip");
        drop(pack.write_zip(File::create(&zip_path)?)?);
        let mut zip = open_asset_archive(&zip_path)?;
        let catalog = pack
            .catalog("fixture", dir.path())?
            .ok_or_else(|| io::Error::other("expected small catalog"))?;
        let index = BlobIndex::load(&catalog.blob_index_path)?;
        let manifest_bytes = fs::read(catalog.manifest_path)?;
        assert_eq!(
            hex(&catalog.manifest_hash),
            hex(&Sha256::digest(&manifest_bytes))
        );
        let manifest: serde_json::Value = serde_json::from_slice(&manifest_bytes)?;
        let assets = manifest["assets"]
            .as_array()
            .ok_or_else(|| io::Error::other("missing catalog entries"))?;
        assert_eq!(zip.len(), 2);
        assert_eq!(assets.len(), 2);
        for (id, expected) in cases {
            let path = format!("assets/{id}/moddedmc/notices/license.txt");
            let Some(bytes) = expected else {
                assert!(zip.by_name(&path).is_err());
                continue;
            };
            let from_zip = read_zip_asset(&mut zip, &path)?;
            assert_eq!(from_zip.as_ref(), bytes);
            let entry = assets
                .iter()
                .find(|asset| asset["path"] == path)
                .ok_or_else(|| io::Error::other("missing notice"))?;
            assert_eq!(entry["size"], bytes.len());
            let hash = hex(&Sha256::digest(&from_zip));
            assert_eq!(entry["sha256"], hash);
            assert_eq!(index.get(&hash), Some(path.as_str()));
        }
        Ok(())
    }
}
