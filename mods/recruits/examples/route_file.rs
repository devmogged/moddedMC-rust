//! Client-side migration of Recruits 1.15.2's uncompressed local NBT files.
use serde::{Deserialize, Serialize};
use std::{
    error::Error,
    fs::{File, OpenOptions},
    io::{Read, Write},
};

const MAX_FILE: u64 = 1 << 20;
const MAX_POINTS: usize = 512;
type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RouteFile {
    #[serde(rename = "ID", default, skip_serializing_if = "Option::is_none")]
    id: Option<fastnbt::IntArray>,
    name: String,
    waypoints: Vec<Point>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Point {
    name: String,
    x: i32,
    y: i32,
    z: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    action: Option<Action>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Action {
    action_type: String,
    wait_seconds: i32,
}

impl Point {
    fn wait(&self) -> Result<u16> {
        if let Some(action) = &self.action {
            if action.action_type != "WAIT" {
                return Err("Unsupported legacy waypoint action".into());
            }
            Ok(u16::try_from(action.wait_seconds)?)
        } else {
            Ok(0)
        }
    }

    fn segment(&self) -> Result<String> {
        if [self.x, self.y, self.z]
            .iter()
            .any(|n| n.unsigned_abs() >= 30_000_000)
        {
            return Err("Waypoint is outside the native route coordinate range".into());
        }
        Ok(format!("{},{},{},{}", self.x, self.y, self.z, self.wait()?))
    }
}

fn validate_name(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > 48 || name.chars().any(char::is_control) {
        return Err("Route name must be 1–48 UTF-8 bytes, without control characters".into());
    }
    Ok(())
}

fn read_bounded(path: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err("Route file exceeds one MiB".into());
    }
    Ok(bytes)
}

fn commands(route: &RouteFile) -> Result<Vec<String>> {
    validate_name(&route.name)?;
    if route.waypoints.len() > MAX_POINTS {
        return Err("Route contains more than 512 waypoints".into());
    }
    let escaped = route.name.replace('\\', "\\\\").replace('"', "\\\"");
    let mut result = vec![format!("/recruits route create \"{escaped}\"")];
    for (index, points) in route.waypoints.chunks(3).enumerate() {
        let encoded = points
            .iter()
            .map(Point::segment)
            .collect::<Result<Vec<_>>>()?
            .join(";");
        result.push(format!(
            "/recruits route import \"{escaped}\" {} \"{encoded}\"",
            index * 3 + 1
        ));
    }
    Ok(result)
}

fn parse_segments(name: String, text: &str) -> Result<RouteFile> {
    validate_name(&name)?;
    let mut waypoints = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        // Accept either a copied bare segment or the exact export command.
        let segment = if let Some(command) = line.strip_prefix("/recruits route import ") {
            let (prefix, payload) = command
                .rsplit_once(" \"")
                .ok_or("Missing exported segment")?;
            let (encoded_name, start) = prefix.rsplit_once(' ').ok_or("Missing export index")?;
            let escaped = name.replace('\\', "\\\\").replace('"', "\\\"");
            if encoded_name != format!("\"{escaped}\"")
                || start.parse::<usize>()? != waypoints.len() + 1
            {
                return Err("Export command has a different route or is out of order".into());
            }
            payload.strip_suffix('"').ok_or("Missing closing quote")?
        } else {
            line
        };
        if segment.len() > 128 || segment.split(';').count() > 3 {
            return Err("Expected a native segment of one to three waypoints".into());
        }
        for value in segment.split(';') {
            let parts: Vec<_> = value.split(',').collect();
            if parts.len() != 4 || waypoints.len() == MAX_POINTS {
                return Err("Invalid waypoint or route limit exceeded".into());
            }
            let wait: u16 = parts[3].parse()?;
            let point = Point {
                name: format!("Waypoint {}", waypoints.len() + 1),
                x: parts[0].parse()?,
                y: parts[1].parse()?,
                z: parts[2].parse()?,
                action: (wait != 0).then_some(Action {
                    action_type: "WAIT".into(),
                    wait_seconds: i32::from(wait),
                }),
            };
            point.segment()?;
            waypoints.push(point);
        }
    }
    // The release generates a UUID when loading a legacy file without ID.
    Ok(RouteFile {
        id: None,
        name,
        waypoints,
    })
}

fn run(args: &[String]) -> Result<()> {
    match args {
        [operation, path] if operation == "import" => {
            let route: RouteFile = fastnbt::from_bytes(&read_bounded(path)?)?;
            for command in commands(&route)? {
                println!("{command}");
            }
        }
        [operation, name, path, output] if operation == "export" => {
            let bytes = read_bounded(path)?;
            let route = parse_segments(name.clone(), std::str::from_utf8(&bytes)?)?;
            let encoded = fastnbt::to_bytes(&route)?;
            OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(output)?
                .write_all(&encoded)?;
        }
        _ => return Err(
            "Usage: route_file import <route.nbt> | export <name> <segments.txt> <new-route.nbt>"
                .into(),
        ),
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_segments_roundtrip_through_release_nbt() {
        let route =
            parse_segments("Island run".into(), "-3,64,7,0;4,63,-9,12\n8,70,10,65535").unwrap();
        let bytes = fastnbt::to_bytes(&route).unwrap();
        let decoded: RouteFile = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(decoded, route);
        assert_eq!(
            commands(&decoded).unwrap(),
            vec![
                "/recruits route create \"Island run\"",
                "/recruits route import \"Island run\" 1 \"-3,64,7,0;4,63,-9,12;8,70,10,65535\"",
            ]
        );
    }

    #[test]
    fn preserves_order_and_rejects_replayed_or_invalid_segments() {
        let route = parse_segments("red".into(), "/recruits route import \"red\" 1 \"1,2,3,4\"\n/recruits route import \"red\" 2 \"5,6,7,8\"").unwrap();
        assert_eq!(route.waypoints[1].x, 5);
        assert!(
            parse_segments("red".into(), "/recruits route import \"red\" 2 \"1,2,3,4\"").is_err()
        );
        assert!(parse_segments("red".into(), "30000000,1,1,0").is_err());
        assert!(parse_segments("red".into(), "1,2,3,-1").is_err());
    }
}
