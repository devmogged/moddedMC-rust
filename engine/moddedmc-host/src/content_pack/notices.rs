//! Preserve the bundled license with the resources a client actually downloads.

use super::{Arc, AssetRoot, AssetRoots, BTreeMap, Pack, ShippedAsset, io, read_shipped_asset};
use crate::mmc_archive::MmcArchive;

impl AssetRoots {
    pub(super) fn register_archive(&mut self, id: &str, archive: Arc<MmcArchive>) {
        if let Some((index, size)) = archive.root_notice {
            self.notices.insert(
                id.to_owned(),
                ShippedAsset::Archive(Arc::clone(&archive), index, size),
            );
        }
        self.push(AssetRoot::Mmc(archive));
    }
}

impl Pack {
    pub(super) fn add_notices(
        &mut self,
        notices: &BTreeMap<String, ShippedAsset>,
    ) -> io::Result<()> {
        for (id, notice) in notices {
            let bytes = read_shipped_asset(notice).ok_or_else(|| {
                io::Error::other(format!("could not read bundled license for {id}"))
            })?;
            let prefix = format!("assets/{id}/moddedmc/notices/license");
            // Preserve prior notices or other client content; pick a stable vacant slot.
            for slot in 0_usize.. {
                let path = if slot == 0 {
                    format!("{prefix}.txt")
                } else {
                    format!("{prefix}-{slot}.txt")
                };
                match self.files.entry(path) {
                    std::collections::btree_map::Entry::Occupied(entry)
                        if entry.get() != &bytes =>
                    {
                        continue;
                    }
                    std::collections::btree_map::Entry::Occupied(_) => {}
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        if slot != 0 {
                            tracing::info!(path = %entry.key(), "moddedmc: preserved existing notice; bundled license uses alternate path");
                        }
                        entry.insert(bytes);
                    }
                }
                break;
            }
        }
        Ok(())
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
