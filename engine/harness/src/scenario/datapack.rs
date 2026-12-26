//! Bounded, authored JSON fixtures for stock headless server comparisons.

use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use super::{MAX_FIXTURES, Scenario, fixture};

const MAX_FILE_BYTES: u64 = 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 4 * MAX_FILE_BYTES;

#[derive(Debug)]
pub(super) struct DatapackFixture {
    source: PathBuf,
    dest: PathBuf,
    bytes: Option<Vec<u8>>,
}

pub(super) fn add(files: &mut Vec<DatapackFixture>, args: &str) -> Result<(), String> {
    if files.len() >= MAX_FIXTURES {
        return Err(format!(
            "a scenario may stage at most {MAX_FIXTURES} datapack files"
        ));
    }
    let file = fixture("datapack-file", args, "world/datapacks")?;
    let parts = file
        .dest
        .iter()
        .map(|part| part.to_str().ok_or("invalid datapack-file destination"))
        .collect::<Result<Vec<_>, _>>()?;
    if !parts.iter().all(|part| datapack_component(part)) {
        return Err("datapack-file destination requires plain lowercase names".into());
    }
    let extension = match parts.as_slice() {
        [_, "pack.mcmeta"] => "mcmeta",
        [_, "data", _, tail @ ..]
            if !tail.is_empty() && file.dest.extension().is_some_and(|ext| ext == "json") =>
        {
            "json"
        }
        _ => {
            return Err(
                "datapack-file requires <pack>/pack.mcmeta or <pack>/data/<namespace>/...json"
                    .into(),
            );
        }
    };
    if file.source.extension().is_none_or(|ext| ext != extension) {
        return Err("datapack-file source extension must match its destination".into());
    }
    if files
        .iter()
        .any(|other| other.dest.starts_with(&file.dest) || file.dest.starts_with(&other.dest))
    {
        return Err("datapack-file destinations overlap".into());
    }
    files.push(DatapackFixture {
        source: file.source,
        dest: file.dest,
        bytes: None,
    });
    Ok(())
}

fn datapack_component(part: &str) -> bool {
    // Reject device-name aliases even on Unix so an authored scenario has the
    // same accepted destination paths on Windows.
    let stem = part.split('.').next().unwrap_or_default();
    let device = matches!(stem, "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].into_iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|digit| digit.len() == 1 && digit.bytes().all(|b| b.is_ascii_digit()))
        });
    !stem.is_empty()
        && !device
        && part.len() <= 128
        && part.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.')
        })
}

pub(super) fn validate_layout(files: &[DatapackFixture]) -> Result<(), String> {
    let mut metadata = BTreeSet::new();
    let mut data = BTreeSet::new();
    for file in files {
        let pack = file.dest.iter().next().ok_or("missing datapack name")?;
        if file.dest.extension().is_some_and(|ext| ext == "mcmeta") {
            metadata.insert(pack);
        } else {
            data.insert(pack);
        }
    }
    if metadata != data {
        return Err(
            "each datapack-file pack requires pack.mcmeta and at least one JSON resource".into(),
        );
    }
    Ok(())
}

fn source_directory(scenario: &Path) -> Result<(PathBuf, PathBuf), String> {
    let scenario = scenario.canonicalize().map_err(|error| error.to_string())?;
    let tests = scenario
        .ancestors()
        .skip(1)
        .find(|path| path.file_name().is_some_and(|name| name == "tests"))
        .ok_or("datapack-file requires a scenario under tests/")?;
    let root = tests.join("fixtures");
    if root.canonicalize().map_err(|error| error.to_string())? != root || !root.is_dir() {
        return Err("datapack-file requires a real tests/fixtures directory".into());
    }
    let parent = scenario.parent().ok_or("scenario has no parent")?;
    Ok((parent.to_path_buf(), root))
}

fn read_source(parent: &Path, root: &Path, file: &DatapackFixture) -> Result<Vec<u8>, String> {
    let source = parent
        .join(&file.source)
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !source.starts_with(root) || !source.is_file() || source.extension() != file.dest.extension()
    {
        return Err("datapack-file requires a regular JSON fixture inside tests/fixtures/".into());
    }
    let source = File::open(&source).map_err(|error| error.to_string())?;
    let metadata = source.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return Err("datapack-file exceeds the file size or type limit".into());
    }
    let mut bytes = Vec::new();
    source
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("datapack-file exceeds the file size limit".into());
    }
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|error| format!("datapack-file JSON: {error}"))?;
    if !value.is_object()
        || (file.dest.extension().is_some_and(|ext| ext == "mcmeta")
            && !value.get("pack").is_some_and(serde_json::Value::is_object))
    {
        return Err(
            "datapack-file requires a JSON object with pack metadata where applicable".into(),
        );
    }
    Ok(bytes)
}

impl Scenario {
    pub const fn has_datapacks(&self) -> bool {
        !self.datapack_fixtures.is_empty()
    }

    pub fn resolve_datapacks(&mut self, scenario: &Path) -> Result<(), String> {
        if !self.has_datapacks() {
            return Ok(());
        }
        let (parent, root) = source_directory(scenario)?;
        let mut total = 0_u64;
        // Resolve once, before either server starts, and keep the same bytes
        // for every checkpoint and both sides of the comparison.
        let mut resolved = Vec::with_capacity(self.datapack_fixtures.len());
        for file in &self.datapack_fixtures {
            let bytes = read_source(&parent, &root, file)?;
            total += bytes.len() as u64;
            if total > MAX_TOTAL_BYTES {
                return Err("datapack-file exceeds the aggregate byte limit".into());
            }
            resolved.push(bytes);
        }
        for (file, bytes) in self.datapack_fixtures.iter_mut().zip(resolved) {
            file.bytes = Some(bytes);
        }
        Ok(())
    }

    pub fn stage_datapacks(&self, dir: &Path) -> Result<(), String> {
        if !self.has_datapacks() {
            return Ok(());
        }
        if self
            .datapack_fixtures
            .iter()
            .any(|file| file.bytes.is_none())
        {
            return Err("datapack-file sources have not been resolved".into());
        }
        // An actual stock harness starts in an exclusively created run
        // directory. Refuse pre-existing world/datapacks roots (including
        // symlinks), then build only paths under that new private tree.
        let world = dir.join("world");
        let root = world.join("datapacks");
        fs::create_dir(&world).map_err(|error| error.to_string())?;
        fs::create_dir(&root).map_err(|error| error.to_string())?;
        for file in &self.datapack_fixtures {
            let bytes = file.bytes.as_deref().ok_or("unresolved datapack-file")?;
            let target = root.join(&file.dest);
            fs::create_dir_all(target.parent().ok_or("datapack-file has no parent")?)
                .map_err(|error| error.to_string())?;
            File::create_new(&target)
                .and_then(|mut output| output.write_all(bytes))
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_FILE_BYTES, MAX_FIXTURES};
    use crate::scenario::{parse, parse_client};
    use std::{
        fs::{self, File},
        io::Write as _,
        path::{Path, PathBuf},
    };

    const META: &str = "datapack-file pack.mcmeta sample/pack.mcmeta";
    const RESOURCE: &str = "datapack-file sample.json sample/data/minecraft/worldgen/test.json";
    const METADATA: &[u8] =
        br#"{"pack":{"description":"authored fixture","min_format":121,"max_format":121}}"#;
    const JSON: &[u8] = b"{\"test\":true}\n";

    fn program(setup: &str) -> String {
        format!("seed 20261120\narea 0 150 0 0 150 0\n{setup}\nstart\nexpect witness\nstop\n")
    }

    fn fixture_program() -> String {
        program(&format!("{META}\n{RESOURCE}"))
    }

    fn test_file(root: &Path) -> std::io::Result<PathBuf> {
        let fixtures = root.join("tests/fixtures");
        fs::create_dir_all(&fixtures)?;
        let scenario = fixtures.join("probe.txt");
        fs::write(&scenario, fixture_program())?;
        fs::write(fixtures.join("pack.mcmeta"), METADATA)?;
        fs::write(fixtures.join("sample.json"), JSON)?;
        Ok(scenario)
    }

    #[test]
    fn only_headless_datapack_directives_are_admitted() {
        assert!(parse(&fixture_program()).is_ok());
        assert!(parse_client(&fixture_program()).is_err());
        for setup in [
            "world-file sample.json world.json",
            "config-file sample.json config.json",
            "client-config-file sample.json config.json",
            META,
            RESOURCE,
        ] {
            assert!(parse(&program(setup)).is_err(), "{setup}");
        }
        for extra in [
            "datapack-file sample.zip sample/pack.mcmeta",
            "datapack-file sample.json sample/data/minecraft/../world.json",
            "datapack-file sample.json sample/data/minecraft/X.json",
            "datapack-file pack.mcmeta sample./pack.mcmeta",
            "datapack-file sample.json sample/data/minecraft/worldgen./test.json",
            "datapack-file sample.json sample/data/nul.json",
            "datapack-file sample.json con/data/minecraft/test.json",
            "datapack-file /outside.json sample/data/minecraft/outside.json",
            "datapack-file sample.json sample/data/minecraft/nul.json",
            "datapack-file sample.json sample/data/minecraft/test.zip",
            "datapack-file sample.json sample/config.json",
            "datapack-file sample.json sample/other.mcmeta",
            META,
            RESOURCE,
            "datapack-file sample.json sample/data/minecraft/worldgen/test.json/child.json",
        ] {
            assert!(
                parse(&program(&format!("{META}\n{RESOURCE}\n{extra}"))).is_err(),
                "{extra}"
            );
        }
        let many = (0..MAX_FIXTURES)
            .map(|n| format!("datapack-file sample.json sample/data/minecraft/{n}.json"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(parse(&program(&format!("{META}\n{many}"))).is_err());
    }

    #[test]
    fn stages_frozen_bytes_to_both_fresh_worlds() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = test_file(dir.path())?;
        let mut scenario = parse(&fixture_program())?;
        let reference = dir.path().join("reference");
        let subject = dir.path().join("subject");
        fs::create_dir(&reference)?;
        fs::create_dir(&subject)?;
        assert!(scenario.stage_datapacks(&reference).is_err());
        assert!(!reference.join("world").exists());
        scenario.resolve_datapacks(&path)?;
        fs::write(path.with_file_name("sample.json"), b"{\"changed\":true}")?;
        for run in [&reference, &subject] {
            scenario.stage_datapacks(run)?;
            let staged = run.join("world/datapacks/sample");
            assert_eq!(fs::read(staged.join("pack.mcmeta"))?, METADATA);
            assert_eq!(
                fs::read(staged.join("data/minecraft/worldgen/test.json"))?,
                JSON
            );
        }
        assert!(scenario.stage_datapacks(&reference).is_err());
        assert_eq!(
            fs::read(reference.join("world/datapacks/sample/data/minecraft/worldgen/test.json"))?,
            JSON
        );
        Ok(())
    }

    #[test]
    fn authored_portal_fixture_stages_unchanged() -> Result<(), Box<dyn std::error::Error>> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/ruined-portal-override/probe.txt");
        let mut scenario = parse(&fs::read_to_string(&path)?)?;
        scenario.resolve_datapacks(&path)?;
        let run = tempfile::tempdir()?;
        scenario.stage_datapacks(run.path())?;
        let target = run.path().join("world/datapacks/portal-probe");
        assert_eq!(
            fs::read(target.join("pack.mcmeta"))?,
            fs::read(path.with_file_name("pack.mcmeta"))?
        );
        assert_eq!(
            fs::read(target.join("data/minecraft/worldgen/structure/ruined_portal_nether.json"))?,
            fs::read(path.with_file_name("ruined_portal_nether.json"))?
        );
        Ok(())
    }

    #[test]
    fn rejects_outside_sources_and_bad_json() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = test_file(dir.path())?;
        fs::write(dir.path().join("tests/elsewhere.json"), JSON)?;
        let mut scenario = parse(&fixture_program().replace("sample.json", "../elsewhere.json"))?;
        assert!(scenario.resolve_datapacks(&path).is_err());
        let outside = dir.path().join("outside.txt");
        fs::write(&outside, fixture_program())?;
        let mut scenario = parse(&fixture_program())?;
        assert!(scenario.resolve_datapacks(&outside).is_err());
        for bad in [b"[".as_slice(), b"[]", b"null"] {
            fs::write(path.with_file_name("sample.json"), bad)?;
            assert!(scenario.resolve_datapacks(&path).is_err());
        }
        fs::write(path.with_file_name("sample.json"), JSON)?;
        fs::write(path.with_file_name("pack.mcmeta"), b"{}")?;
        assert!(scenario.resolve_datapacks(&path).is_err());
        Ok(())
    }

    #[test]
    fn enforces_individual_and_aggregate_limits() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = test_file(dir.path())?;
        let source = path.with_file_name("sample.json");
        File::create(&source)?.set_len(MAX_FILE_BYTES + 1)?;
        let mut scenario = parse(&fixture_program())?;
        assert!(scenario.resolve_datapacks(&path).is_err());
        // Valid JSON with trailing whitespace, exactly one file's limit.
        let mut file = File::create(&source)?;
        file.write_all(JSON)?;
        file.write_all(&vec![b' '; usize::try_from(MAX_FILE_BYTES)? - JSON.len()])?;
        drop(file);
        let setup = (0..4)
            .map(|n| format!("datapack-file sample.json sample/data/minecraft/{n}.json"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut scenario = parse(&program(&format!("{META}\n{setup}")))?;
        assert!(scenario.resolve_datapacks(&path).is_err());
        assert!(parse(&fixture_program())?.resolve_datapacks(&path).is_ok());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escape_is_refused() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = test_file(dir.path())?;
        let outside = dir.path().join("outside.json");
        fs::write(&outside, JSON)?;
        let source = path.with_file_name("sample.json");
        fs::remove_file(&source)?;
        std::os::unix::fs::symlink(&outside, &source)?;
        let mut scenario = parse(&fixture_program())?;
        assert!(scenario.resolve_datapacks(&path).is_err());
        fs::remove_file(&source)?;
        fs::write(&source, JSON)?;
        scenario.resolve_datapacks(&path)?;
        let run = dir.path().join("run");
        let escape = dir.path().join("escape");
        fs::create_dir(&run)?;
        fs::create_dir(&escape)?;
        std::os::unix::fs::symlink(&escape, run.join("world"))?;
        assert!(scenario.stage_datapacks(&run).is_err());
        assert!(!escape.join("datapacks").exists());
        Ok(())
    }
}
