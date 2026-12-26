//! Command-line pack builds, optionally using an explicitly pinned public catalog.
//!
//! Builds every target in the pack (or the ones named) into
//! `target/packs/<id>/<target>/`: `pack-<id>[.exe]`, `mods/*.mmc` and `pack.lock`.

mod build;
mod catalog;
mod git_source;
mod manifest;

use std::{path::PathBuf, process::ExitCode};

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

const USAGE: &str = concat!(
    "usage: moddedmc-pack build <pack.toml> [--target <name>]... [--profile pack|release] [--force]",
    "\n    [--public-index-dir <dir> --public-index-sha256 <hex>] [--git-source-dir <dir>]",
);

fn run(args: Vec<String>) -> Result<(), String> {
    build::build(&parse(args)?)
}

fn parse(args: Vec<String>) -> Result<build::Options, String> {
    let mut args = args.into_iter();
    match args.next().as_deref() {
        Some("build") => {}
        _ => return Err(USAGE.into()),
    }
    let mut pack_file = None;
    let mut targets = Vec::new();
    let mut profile = "pack".to_string();
    let mut force = false;
    let mut index_dir = None;
    let mut index_pin = None;
    let mut git_source_dir = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--target" => targets.push(args.next().ok_or(USAGE)?),
            "--profile" => profile = args.next().ok_or(USAGE)?,
            "--force" => force = true,
            "--public-index-dir" if index_dir.is_none() => {
                index_dir = Some(PathBuf::from(args.next().ok_or(USAGE)?));
            }
            "--public-index-sha256" if index_pin.is_none() => {
                index_pin = Some(args.next().ok_or(USAGE)?);
            }
            "--git-source-dir" if git_source_dir.is_none() => {
                git_source_dir = Some(PathBuf::from(
                    args.next()
                        .filter(|v| !v.is_empty() && !v.starts_with("--"))
                        .ok_or(USAGE)?,
                ));
            }
            _ if pack_file.is_none() && !arg.starts_with("--") => {
                pack_file = Some(PathBuf::from(arg))
            }
            _ => return Err(format!("unknown argument {arg}\n{USAGE}")),
        }
    }
    if !matches!(profile.as_str(), "pack" | "release") {
        return Err(format!("profile must be pack or release, not {profile}"));
    }
    let pack_file = pack_file.ok_or(USAGE)?;
    let public_index = match (index_dir, index_pin) {
        (None, None) => None,
        (Some(directory), Some(trusted_sha256)) => Some(build::PublicIndex {
            directory,
            trusted_sha256,
        }),
        _ => return Err("use both --public-index-dir and --public-index-sha256 together".into()),
    };
    Ok(build::Options {
        pack_file,
        targets,
        profile,
        force,
        public_index,
        git_source_dir,
    })
}

#[cfg(test)]
mod option_tests {
    use super::*;

    fn fixture(args: &[&str]) -> Result<build::Options, String> {
        parse(
            ["build", "fixture.toml"]
                .into_iter()
                .chain(args.iter().copied())
                .map(str::to_string)
                .collect(),
        )
    }

    #[test]
    fn git_source_is_explicit_and_unique() {
        assert!(fixture(&[]).unwrap().git_source_dir.is_none());
        assert!(fixture(&["--git-source-dir"]).is_err());
        assert!(fixture(&["--git-source-dir", "--force"]).is_err());
        assert!(fixture(&["--git-source-dir", "one", "--git-source-dir", "two"]).is_err());
        assert_eq!(
            fixture(&["--git-source-dir", "one"])
                .unwrap()
                .git_source_dir,
            Some(PathBuf::from("one"))
        );
    }

    #[test]
    fn the_catalog_is_never_implicitly_enabled() {
        assert!(fixture(&[]).unwrap().public_index.is_none());
        assert!(fixture(&["--public-index-dir", "explicit-fixture"]).is_err());
        assert!(fixture(&["--public-index-sha256", "digest-provided-separately"]).is_err());
        let opts = fixture(&[
            "--public-index-dir",
            "explicit-fixture",
            "--public-index-sha256",
            "digest-provided-separately",
        ])
        .unwrap();
        let index = opts.public_index.unwrap();
        assert_eq!(index.directory, PathBuf::from("explicit-fixture"));
        assert_eq!(index.trusted_sha256, "digest-provided-separately");
    }
}
