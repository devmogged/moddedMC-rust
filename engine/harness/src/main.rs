mod client_runner;
mod diff;
mod oracle;
mod packets;
mod process;
mod runner;
mod scenario;
mod snapshot;
mod world_metrics;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};

use serde::Serialize;

use crate::{diff::Report, process::ServerProgram, runner::Options};

const USAGE: &str = "moddedmc-harness run <scenario> | run-all <directory> | self-test \
--reference <vanilla:jar|oracle:descriptor.json> [--subject <exe|vanilla:jar>] [--subject-mods <directory>] [--bot <exe>] [--run-root <dir>] [--jobs <n>] [--keep] [--json]\nmoddedmc-harness client <scenario> [--subject <exe>] [--subject-mods <directory>] [--empty-kit] [--client-launcher <path>] [--bot <exe>] [--run-root <dir>] [--port <n>] [--uncapped] [--json]\nmoddedmc-harness validate-client <scenario> [<scenario> ...]\nmoddedmc-harness compare-biomes <reference-run-dir> <subject-run-dir> <x0> <y0> <z0> <x1> <y1> <z1>\nmoddedmc-harness compare-blocks <reference-region-dir> <subject-region-dir> <x0> <y0> <z0> <x1> <y1> <z1>\nmoddedmc-harness compare-portal-materials <reference-region-dir> <subject-region-dir> <x0> <y0> <z0> <x1> <y1> <z1>\nmoddedmc-harness compare-lights <reference-region-dir> <subject-region-dir> <x0> <y0> <z0> <x1> <y1> <z1>";
const WORLD_METRICS_USAGE: &str = "moddedmc-harness world-metrics <world-directory>";
const PUMP_COPY_USAGE: &str =
    "moddedmc-harness inspect-pump-copy <copied-region-file> <sha256> <x> <y> <z> [x y z ...]";

#[expect(clippy::print_stderr, reason = "CLI diagnostics")]
fn main() -> ExitCode {
    #[cfg(target_os = "linux")]
    if let Some(result) = moddedmc_harness::linux_client::child() {
        return match result {
            Ok(code) => ExitCode::from(code),
            Err(error) => {
                eprintln!("owned client launcher: {error}");
                ExitCode::from(2)
            }
        };
    }

    match cli(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(result) => ExitCode::from(result),
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn cli(args: &[String]) -> Result<u8, String> {
    let mut args = args.iter().map(String::as_str);
    let mode = args.next().ok_or("missing subcommand")?;
    let path = match mode {
        "--help" | "-h" | "help" => {
            print_help();
            return Ok(0);
        }
        "compare-biomes" => return compare_biomes(args),
        "compare-blocks" => return compare_blocks(args),
        "compare-lights" => return compare_lights(args),
        "canonical-terrain" => return snapshot::canonical_cli(args),
        "compare-portal-materials" => return compare_portal_materials(args),
        "world-metrics" => return world_metrics_cli(args),
        "inspect-pump-copy" => return pump_copy_cli(args),
        "client" => return client_cli(args),
        "client-batch" => return client_batch_cli(args),
        "validate-client" => return validate_client_cli(args),
        "run" | "run-all" => Some(PathBuf::from(
            args.next().ok_or("missing scenario or directory")?,
        )),
        "self-test" => None,
        _ => return Err(format!("unknown subcommand {mode}")),
    };
    let flags = parse_flags(args)?;
    let json = flags.contains_key("--json");
    let reference = ServerProgram::parse(
        flags
            .get("--reference")
            .copied()
            .ok_or("--reference is required")?,
    )?;
    let subject = if mode == "self-test" {
        if !reference.is_vanilla() || flags.contains_key("--subject") {
            return Err("self-test uses the same vanilla --reference on both sides".into());
        }
        reference.clone()
    } else {
        ServerProgram::parse(
            flags
                .get("--subject")
                .copied()
                .ok_or("--subject is required")?,
        )?
    };
    if matches!(subject, ServerProgram::Oracle(_)) {
        return Err("oracle is a reference-only server program".into());
    }
    let subject_mods = subject_mods_for(flags.get("--subject-mods").copied(), &subject)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let sibling = exe.with_file_name(format!("moddedmc-bot{}", std::env::consts::EXE_SUFFIX));
    let bot = flags.get("--bot").map_or(sibling, PathBuf::from);
    let bot = std::path::absolute(bot).map_err(|e| e.to_string())?;
    let root = std::path::absolute(flags.get("--run-root").copied().unwrap_or("run/harness"))
        .map_err(|e| e.to_string())?;
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let available = thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let jobs = flags
        .get("--jobs")
        .map_or(Ok((available / 2).max(1)), |text| {
            text.parse::<usize>()
                .ok()
                .filter(|n| (1..=available).contains(n))
                .ok_or_else(|| format!("--jobs must be between 1 and {available}"))
        })?;
    reference.prepare_bundler()?;
    if subject != reference {
        subject.prepare_bundler()?;
    }
    let options = Options {
        reference,
        subject,
        subject_mods,
        bot,
        root,
        keep: flags.contains_key("--keep"),
    };
    if mode == "self-test" {
        let (reports, verified) = runner::self_test(&options);
        print_reports(&reports, json, Some(verified))?;
        return Ok(u8::from(!verified));
    }
    let path = path.ok_or("missing path")?;
    let reports = if mode == "run" {
        vec![runner::run(&path, &options)]
    } else {
        let mut paths = Vec::new();
        discover(&path, &mut paths)?;
        paths.sort();
        if paths.is_empty() {
            return Err("no .txt scenarios found".into());
        }
        parallel(&paths, jobs, &options)
    };
    print_reports(&reports, json, None)?;
    Ok(report_exit_code(&reports))
}

fn report_exit_code(reports: &[Report]) -> u8 {
    if reports.iter().any(|r| !r.differences.is_empty()) {
        1
    } else if reports.iter().any(|r| r.error.is_some()) {
        2
    } else {
        0
    }
}

#[expect(clippy::print_stdout, reason = "CLI world metrics as JSON")]
fn world_metrics_cli<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<u8, String> {
    let dir = args.next().ok_or(WORLD_METRICS_USAGE)?;
    if args.next().is_some() {
        return Err(WORLD_METRICS_USAGE.into());
    }
    let metrics = world_metrics::inspect(Path::new(dir))?;
    println!(
        "{}",
        serde_json::to_string(&metrics).map_err(|error| error.to_string())?
    );
    Ok(0)
}

#[expect(
    clippy::print_stdout,
    reason = "CLI read-only copied region observation"
)]
fn pump_copy_cli<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<u8, String> {
    let path = args.next().ok_or(PUMP_COPY_USAGE)?;
    let digest = args.next().ok_or(PUMP_COPY_USAGE)?;
    let mut positions = Vec::new();
    while let Some(x) = args.next() {
        if positions.len() == world_metrics::MAX_PUMP_COPY_POSITIONS {
            return Err(PUMP_COPY_USAGE.into());
        }
        let y = args.next().ok_or(PUMP_COPY_USAGE)?;
        let z = args.next().ok_or(PUMP_COPY_USAGE)?;
        let parse = |value: &str| value.parse::<i32>().map_err(|_| PUMP_COPY_USAGE.to_owned());
        positions.push([parse(x)?, parse(y)?, parse(z)?]);
    }
    let observation = world_metrics::inspect_pump_copy(Path::new(path), digest, &positions)?;
    println!(
        "{}",
        serde_json::to_string(&observation).map_err(|error| error.to_string())?
    );
    Ok(0)
}

fn validate_client_cli<'a>(args: impl Iterator<Item = &'a str>) -> Result<u8, String> {
    let mut args = args.peekable();
    if args.peek().is_none() {
        return Err("missing client scenario(s)".into());
    }
    for value in args {
        if value.is_empty() || value.starts_with("--") {
            return Err("validate-client accepts only scenario paths".into());
        }
        let path = Path::new(value);
        client_runner::validate(path).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok(0)
}

#[expect(clippy::print_stdout, reason = "CLI client run report")]
fn client_cli<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<u8, String> {
    let scenario = PathBuf::from(args.next().ok_or("missing client scenario")?);
    let mut flags = BTreeMap::new();
    while let Some(flag) = args.next() {
        let value = match flag {
            "--json" | "--uncapped" | "--empty-kit" => "",
            "--subject"
            | "--subject-mods"
            | "--client-launcher"
            | "--bot"
            | "--run-root"
            | "--port"
            | "--startup-timeout-ms" => args
                .next()
                .filter(|value| !value.starts_with("--"))
                .ok_or_else(|| format!("missing value for {flag}"))?,
            _ => return Err(format!("unknown client flag {flag}")),
        };
        if flags.insert(flag, value).is_some() {
            return Err(format!("repeated flag {flag}"));
        }
    }
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let sibling = exe.with_file_name(format!("pack-dev{}", std::env::consts::EXE_SUFFIX));
    let subject = flags.get("--subject").map_or_else(
        || ServerProgram::parse(&sibling.to_string_lossy()),
        |value| ServerProgram::parse(value),
    )?;
    let mods = subject_mods_for(flags.get("--subject-mods").copied(), &subject)?;
    let sibling_bot = exe.with_file_name(format!("moddedmc-bot{}", std::env::consts::EXE_SUFFIX));
    let bot = std::path::absolute(flags.get("--bot").map_or(sibling_bot, PathBuf::from))
        .map_err(|error| error.to_string())?;
    let launcher = process::file(
        flags
            .get("--client-launcher")
            .copied()
            .unwrap_or("scripts/client.ps1"),
    )?;
    let port = flags.get("--port").map_or(Ok(25660), |value| {
        value
            .parse::<u16>()
            .ok()
            .filter(|port| (1024..65535).contains(port))
            .ok_or("invalid client server port")
    })?;
    let timeout = flags
        .get("--startup-timeout-ms")
        .map_or(Ok(180_000), |value| {
            value
                .parse::<u64>()
                .ok()
                .filter(|value| (1..=1_800_000).contains(value))
                .ok_or("invalid startup timeout")
        })?;
    let empty_kit = empty_client_kit(&flags, mods.as_deref())?;
    subject.prepare_bundler()?;
    let options = client_runner::Options {
        empty_kit,
        subject,
        mods,
        launcher,
        bot,
        port,
        target: PathBuf::from(
            flags
                .get("--run-root")
                .copied()
                .unwrap_or("target/client-runs"),
        ),
        cache: PathBuf::from("cache/client-runs"),
        startup_timeout: std::time::Duration::from_millis(timeout),
        uncapped: flags.contains_key("--uncapped"),
    };
    let report = client_runner::run(&scenario, &options)?;
    if flags.contains_key("--json") {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
        );
    } else {
        for step in &report.steps {
            println!(
                "{:?} line {}: {}{}",
                step.status,
                step.line,
                step.step,
                step.detail
                    .as_ref()
                    .map_or_else(String::new, |detail| format!(" ({detail})"))
            );
        }
        println!("{:?}: {}", report.status, report.directory.display());
        if let Some(error) = &report.error {
            println!("error: {error}");
        }
    }
    Ok(report.status.exit_code())
}

fn build_client_options(flags: &BTreeMap<&str, &str>) -> Result<client_runner::Options, String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let sibling = exe.with_file_name(format!("pack-dev{}", std::env::consts::EXE_SUFFIX));
    let subject = flags.get("--subject").map_or_else(
        || ServerProgram::parse(&sibling.to_string_lossy()),
        |value| ServerProgram::parse(value),
    )?;
    let mods = subject_mods_for(flags.get("--subject-mods").copied(), &subject)?;
    let sibling_bot = exe.with_file_name(format!("moddedmc-bot{}", std::env::consts::EXE_SUFFIX));
    let bot = std::path::absolute(flags.get("--bot").map_or(sibling_bot, PathBuf::from))
        .map_err(|error| error.to_string())?;
    let launcher = process::file(
        flags
            .get("--client-launcher")
            .copied()
            .unwrap_or("scripts/client.ps1"),
    )?;
    let port = flags.get("--port").map_or(Ok(25660), |value| {
        value
            .parse::<u16>()
            .ok()
            .filter(|port| (1024..65535).contains(port))
            .ok_or("invalid client server port")
    })?;
    let timeout = flags
        .get("--startup-timeout-ms")
        .map_or(Ok(180_000), |value| {
            value
                .parse::<u64>()
                .ok()
                .filter(|v| (1..=1_800_000).contains(v))
                .ok_or("invalid startup timeout")
        })?;
    let empty_kit = empty_client_kit(flags, mods.as_deref())?;
    subject.prepare_bundler()?;
    Ok(client_runner::Options {
        empty_kit,
        subject,
        mods,
        launcher,
        bot,
        port,
        target: PathBuf::from(
            flags
                .get("--run-root")
                .copied()
                .unwrap_or("target/client-runs"),
        ),
        cache: PathBuf::from("cache/client-runs"),
        startup_timeout: std::time::Duration::from_millis(timeout),
        uncapped: flags.contains_key("--uncapped"),
    })
}

#[expect(clippy::print_stdout, reason = "CLI client-batch report")]
fn client_batch_cli<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<u8, String> {
    let mut scenarios = Vec::new();
    let mut flags = BTreeMap::new();
    while let Some(arg) = args.next() {
        if !arg.starts_with("--") {
            scenarios.push(PathBuf::from(arg));
            continue;
        }
        let value = match arg {
            "--json" | "--uncapped" | "--empty-kit" => "",
            "--subject"
            | "--subject-mods"
            | "--client-launcher"
            | "--bot"
            | "--run-root"
            | "--port"
            | "--startup-timeout-ms" => args
                .next()
                .filter(|value| !value.starts_with("--"))
                .ok_or_else(|| format!("missing value for {arg}"))?,
            _ => return Err(format!("unknown client-batch flag {arg}")),
        };
        if flags.insert(arg, value).is_some() {
            return Err(format!("repeated flag {arg}"));
        }
    }
    if scenarios.is_empty() {
        return Err("missing client-batch scenario(s)".into());
    }
    let options = build_client_options(&flags)?;
    let reports = client_runner::run_batch(&scenarios, &options)?;
    if flags.contains_key("--json") {
        println!(
            "{}",
            serde_json::to_string_pretty(&reports).map_err(|e| e.to_string())?
        );
    } else {
        for report in &reports {
            println!(
                "{:?}: {} ({})",
                report.status,
                report.scenario.display(),
                report.directory.display()
            );
            if let Some(error) = &report.error {
                println!("  error: {error}");
            }
        }
    }
    Ok(reports
        .iter()
        .map(|r| r.status.exit_code())
        .max()
        .unwrap_or(0))
}

#[expect(clippy::print_stdout, reason = "CLI biome parity report")]
fn compare_biomes<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<u8, String> {
    let reference = args.next().ok_or("missing reference run directory")?;
    let subject = args.next().ok_or("missing subject run directory")?;
    let area = scenario::parse_area(&args.collect::<Vec<_>>().join(" "))?;
    let reference = snapshot::biomes(Path::new(reference), area)?;
    let subject = snapshot::biomes(Path::new(subject), area)?;
    let mut differences = 0;
    for (quart, name) in &reference {
        let actual = subject
            .get(quart)
            .ok_or("subject biome snapshot is incomplete")?;
        if name != actual {
            let [x, y, z] = quart;
            println!("biome @ quart {x} {y} {z}: {name} vs {actual}");
            differences += 1;
        }
    }
    println!(
        "{differences} differences across {} biome quarts",
        reference.len()
    );
    Ok(u8::from(differences != 0))
}

#[expect(clippy::print_stdout, reason = "CLI block parity report")]
fn compare_blocks<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<u8, String> {
    let reference = args.next().ok_or("missing reference region directory")?;
    let subject = args.next().ok_or("missing subject region directory")?;
    let area = scenario::parse_area(&args.collect::<Vec<_>>().join(" "))?;
    let reference = snapshot::block_states(Path::new(reference), area)?;
    let subject = snapshot::block_states(Path::new(subject), area)?;
    let mut states = BTreeMap::new();
    let mut differences = 0;
    for x in area.min[0]..=area.max[0] {
        for z in area.min[2]..=area.max[2] {
            for y in area.min[1]..=area.max[1] {
                let position = [x, y, z];
                let expected = reference
                    .get(&position)
                    .map_or("minecraft:air", String::as_str);
                let actual = subject
                    .get(&position)
                    .map_or("minecraft:air", String::as_str);
                if expected == actual {
                    continue;
                }
                if differences < 20 {
                    println!("block @ {x} {y} {z}: {expected} vs {actual}");
                }
                differences += 1;
                *states.entry((expected, actual)).or_insert(0) += 1;
            }
        }
    }
    for ((expected, actual), count) in states {
        println!("{count} blocks: {expected} vs {actual}");
    }
    let count: i32 = (0..3).map(|i| area.max[i] - area.min[i] + 1).product();
    println!("{differences} differences across {count} blocks");
    Ok(u8::from(differences != 0))
}

#[expect(clippy::print_stdout, reason = "CLI observed portal material report")]
fn compare_portal_materials<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<u8, String> {
    let reference = args.next().ok_or("missing reference region directory")?;
    let subject = args.next().ok_or("missing subject region directory")?;
    let area = scenario::parse_area(&args.collect::<Vec<_>>().join(" "))?;
    let reference = snapshot::portal_materials(Path::new(reference), area)
        .map_err(|error| format!("reference portal materials: {error}"))?;
    let subject = snapshot::portal_materials(Path::new(subject), area)
        .map_err(|error| format!("subject portal materials: {error}"))?;
    for (side, witness) in [("reference", &reference), ("subject", &subject)] {
        println!(
            "{side}: {} observed frame blocks, {} observed unconverted masonry blocks",
            witness.frame_count,
            witness.blocks.len() - witness.frame_count
        );
    }
    let positions = reference
        .blocks
        .keys()
        .chain(subject.blocks.keys())
        .collect::<std::collections::BTreeSet<_>>();
    let mut differences = 0;
    for &&pos in &positions {
        let expected = reference.blocks.get(&pos);
        let actual = subject.blocks.get(&pos);
        if expected != actual {
            if differences < 20 {
                let [x, y, z] = pos;
                println!(
                    "observed portal material @ {x} {y} {z}: {} vs {}",
                    expected.map_or("not observed", String::as_str),
                    actual.map_or("not observed", String::as_str)
                );
            }
            differences += 1;
        }
    }
    println!(
        "{differences} differences across {} observed portal material positions",
        positions.len()
    );
    Ok(u8::from(differences != 0))
}

#[expect(clippy::print_stdout, reason = "CLI saved light parity report")]
fn compare_lights<'a>(mut args: impl Iterator<Item = &'a str>) -> Result<u8, String> {
    let reference = args.next().ok_or("missing reference region directory")?;
    let subject = args.next().ok_or("missing subject region directory")?;
    let area = scenario::parse_area(&args.collect::<Vec<_>>().join(" "))?;
    let report = snapshot::compare_lights(Path::new(reference), Path::new(subject), area)?;
    for sample in &report.examples {
        let [x, y, z] = sample.position;
        println!(
            "light @ {x} {y} {z}: sky {} vs {}, block {} vs {}",
            sample.reference[0], sample.subject[0], sample.reference[1], sample.subject[1]
        );
    }
    println!(
        "{} explicitly sampled voxels with matching saved geometry",
        report.samples
    );
    for (name, channel) in [("sky", &report.sky), ("block", &report.block)] {
        println!(
            "{name} light: {} differences; reference {}..{}, subject {}..{}",
            channel.differences,
            channel.reference_range[0],
            channel.reference_range[1],
            channel.subject_range[0],
            channel.subject_range[1]
        );
    }
    Ok(u8::from(
        report.sky.differences != 0 || report.block.differences != 0,
    ))
}

fn empty_client_kit(flags: &BTreeMap<&str, &str>, mods: Option<&Path>) -> Result<bool, String> {
    if !flags.contains_key("--empty-kit") {
        return Ok(false);
    }
    let mods = mods.ok_or("--empty-kit requires explicit --subject-mods")?;
    oracle::verify_empty_subject_mods(mods)?;
    Ok(true)
}

#[test]
fn empty_client_kit_is_explicit_and_requires_an_empty_directory()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let root_path = root.path().canonicalize()?;
    let mut flags = BTreeMap::new();
    assert!(!empty_client_kit(&flags, None)?);
    flags.insert("--empty-kit", "");
    assert!(empty_client_kit(&flags, None).is_err());
    assert!(empty_client_kit(&flags, Some(&root_path))?);
    fs::write(root_path.join("unexpected"), b"no")?;
    assert!(empty_client_kit(&flags, Some(&root_path)).is_err());
    Ok(())
}

fn subject_mods_for(
    value: Option<&str>,
    subject: &ServerProgram,
) -> Result<Option<PathBuf>, String> {
    value
        .map(|path| {
            if !matches!(subject, ServerProgram::Pumpkin(_)) {
                return Err("--subject-mods requires a pack executable".into());
            }
            let path = std::path::absolute(path).map_err(|error| error.to_string())?;
            if !path.is_dir() {
                return Err(format!("{} is not a mod directory", path.display()));
            }
            Ok(path)
        })
        .transpose()
}

fn parse_flags<'a>(
    mut args: impl Iterator<Item = &'a str>,
) -> Result<BTreeMap<&'a str, &'a str>, String> {
    let mut flags = BTreeMap::new();
    while let Some(flag) = args.next() {
        let value = match flag {
            "--json" | "--keep" => "",
            "--reference" | "--subject" | "--subject-mods" | "--bot" | "--run-root" | "--jobs" => {
                args.next()
                    .filter(|v| !v.starts_with("--"))
                    .ok_or_else(|| format!("missing value for {flag}"))?
            }
            _ => return Err(format!("unknown flag {flag}")),
        };
        if flags.insert(flag, value).is_some() {
            return Err(format!("repeated flag {flag}"));
        }
    }
    Ok(flags)
}

fn discover(dir: &Path, paths: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        let path = entry.path();
        if kind.is_dir() {
            discover(&path, paths)?;
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "txt") {
            paths.push(path);
        }
    }
    Ok(())
}

fn parallel(paths: &[PathBuf], jobs: usize, options: &Options) -> Vec<Report> {
    let next = AtomicUsize::new(0);
    let (send, receive) = mpsc::channel();
    thread::scope(|scope| {
        for _ in 0..jobs.min(paths.len()) {
            let send = send.clone();
            let next = &next;
            scope.spawn(move || {
                while let Some((index, path)) = {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    paths.get(index).map(|path| (index, path))
                } {
                    if send.send((index, runner::run(path, options))).is_err() {
                        break;
                    }
                }
            });
        }
    });
    drop(send);
    receive
        .into_iter()
        .collect::<BTreeMap<_, _>>()
        .into_values()
        .collect()
}

#[derive(Serialize)]
struct Output<'a> {
    reports: &'a [Report],
    self_test_passed: Option<bool>,
}

#[expect(clippy::print_stdout, reason = "CLI usage text")]
fn print_help() {
    println!(
        "{USAGE}\n{WORLD_METRICS_USAGE}\n{PUMP_COPY_USAGE}\n{}",
        snapshot::CANONICAL_TERRAIN_USAGE
    );
}

#[expect(clippy::print_stdout, reason = "CLI diff and summaries")]
fn print_reports(
    reports: &[Report],
    json: bool,
    self_test_passed: Option<bool>,
) -> Result<(), String> {
    if json {
        let result = Output {
            reports,
            self_test_passed,
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    for report in reports {
        println!("{}", report.scenario);
        for difference in &report.differences {
            let at = difference
                .position
                .map_or_else(String::new, |[x, y, z]| format!(" @ {x} {y} {z}"));
            let value = |value: Option<&str>| value.unwrap_or("<missing>").replace('\n', "\\n");
            println!(
                "  {}{at}: {} {} vs {} (line {})",
                difference.check,
                difference.field,
                value(difference.reference.as_deref()),
                value(difference.subject.as_deref()),
                difference.line
            );
        }
        for match_ in &report.allowed {
            println!(
                "  allowed line {}: {} ({})",
                match_.allow_line, match_.difference.field, match_.reason
            );
        }
        if let Some(error) = &report.error {
            println!("  error: {error}");
        }
        println!("  evidence: {}", report.directory);
    }
    println!("\nScenario | Differences | Allowed | Result");
    for report in reports {
        let result = if report.error.is_some() {
            "ERROR"
        } else if report.differences.is_empty() {
            "PASS"
        } else {
            "DIFFERENT"
        };
        println!(
            "{} | {} | {} | {result}",
            report.scenario,
            report.differences.len(),
            report.allowed.len()
        );
    }
    if let Some(passed) = self_test_passed {
        println!("Self-test {}", if passed { "PASS" } else { "FAIL" });
    }
    Ok(())
}
