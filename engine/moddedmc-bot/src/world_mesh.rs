//! Observe public mesh packets without interpreting or rendering their geometry.
use std::collections::HashMap;

#[derive(Default)]
pub struct Meshes(HashMap<String, Mesh>);

struct Mesh {
    texture: String,
    color: u32,
    lighting: u8,
    quads: u16,
}

fn take<'a>(bytes: &mut &'a [u8], len: usize) -> Result<&'a [u8], String> {
    let (head, tail) = bytes.split_at_checked(len).ok_or("truncated world mesh")?;
    *bytes = tail;
    Ok(head)
}

fn byte(bytes: &mut &[u8]) -> Result<u8, String> {
    Ok(take(bytes, 1)?[0])
}

fn short(bytes: &mut &[u8]) -> Result<u16, String> {
    let data = take(bytes, 2)?;
    Ok(u16::from_be_bytes([data[0], data[1]]))
}

fn id(bytes: &mut &[u8]) -> Result<String, String> {
    let length = usize::from(short(bytes)?);
    if length == 0 || length > 256 {
        return Err("bad mesh id length".into());
    }
    std::str::from_utf8(take(bytes, length)?)
        .map(str::to_owned)
        .map_err(|e| e.to_string())
}

impl Meshes {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn observe(&mut self, mut bytes: &[u8]) -> Result<String, String> {
        let version = byte(&mut bytes)?;
        if !matches!(version, 1 | 2) {
            return Err("unknown world mesh version".into());
        }
        let key = id(&mut bytes)?;
        let _dimension = id(&mut bytes)?;
        match byte(&mut bytes)? {
            0 if bytes.is_empty() => {
                self.0.remove(&key);
                Ok(format!("clear {key}"))
            }
            1 => {
                let texture = id(&mut bytes)?;
                let color =
                    u32::from_be_bytes(take(&mut bytes, 4)?.try_into().map_err(|_| "mesh color")?);
                take(&mut bytes, 24)?; // origin
                let lighting = byte(&mut bytes)?;
                take(&mut bytes, 24)?; // anchors
                let quads = short(&mut bytes)?;
                if !(1..=128).contains(&quads)
                    || (version == 1 && lighting > 3)
                    || (version == 2 && lighting != 4)
                    || bytes.len() != usize::from(quads) * if version == 1 { 96 } else { 104 }
                {
                    return Err("invalid world mesh descriptor".into());
                }
                let message = format!("show {key} {texture} {quads} {lighting} {color:08x}");
                self.0.insert(
                    key,
                    Mesh {
                        texture,
                        color,
                        lighting,
                        quads,
                    },
                );
                Ok(message)
            }
            _ => Err("invalid world mesh operation".into()),
        }
    }

    pub fn check(&self, assertion: &str) -> Result<(), String> {
        let args: Vec<_> = assertion.split_whitespace().collect();
        match args.as_slice() {
            ["count", count] => {
                let count = count.parse::<usize>().map_err(|e| e.to_string())?;
                if self.0.len() == count {
                    Ok(())
                } else {
                    Err(format!(
                        "expected {count} world meshes, got {}",
                        self.0.len()
                    ))
                }
            }
            [key, "absent"] => {
                if self.0.contains_key(*key) {
                    Err(format!("world mesh {key} still visible"))
                } else {
                    Ok(())
                }
            }
            [key, texture, quads, lighting] | [key, texture, quads, lighting, _] => {
                let quads = quads.parse::<u16>().map_err(|e| e.to_string())?;
                let lighting = lighting.parse::<u8>().map_err(|e| e.to_string())?;
                let mesh = self
                    .0
                    .get(*key)
                    .ok_or_else(|| format!("world mesh {key} missing"))?;
                let color = args
                    .get(4)
                    .map(|c| u32::from_str_radix(c, 16))
                    .transpose()
                    .map_err(|e| e.to_string())?;
                if mesh.texture == *texture
                    && mesh.quads == quads
                    && mesh.lighting == lighting
                    && color.is_none_or(|c| c == mesh.color)
                {
                    Ok(())
                } else {
                    Err(format!(
                        "world mesh {key}: got {} {} {} {:08x}",
                        mesh.texture, mesh.quads, mesh.lighting, mesh.color
                    ))
                }
            }
            _ => Err(
                "world-mesh requires count n, key absent, or key texture quads lighting [argb]"
                    .into(),
            ),
        }
    }
}
