use std::{
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

use moddedmc_world_converter::{Format, convert};
use serde_json::{Value, json};

fn main() -> ExitCode {
    let mut stdout = io::stdout().lock();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match run(&args, &mut stdout) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = line(
                &mut stdout,
                &json!({"event":"error", "message": error.to_string()}),
            );
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[std::ffi::OsString], stdout: &mut impl Write) -> io::Result<()> {
    let [target, source, destination] = args else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: moddedmc-world-converter <anvil|pump> <source> <destination>",
        ));
    };
    let format = match target.to_str() {
        Some("anvil") => Format::Anvil,
        Some("pump") => Format::Pump,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "format must be anvil or pump",
            ));
        }
    };
    let summary = convert(
        Path::new(source),
        Path::new(destination),
        format,
        |progress| line(stdout, &json!({"event":"progress", "progress": progress})),
    )?;
    line(stdout, &json!({"event":"result", "summary": summary}))
}

fn line(stdout: &mut impl Write, value: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *stdout, value)?;
    stdout.write_all(b"\n")?;
    stdout.flush()
}
