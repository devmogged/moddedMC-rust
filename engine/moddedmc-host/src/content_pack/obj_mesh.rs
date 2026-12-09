//! Convert explicitly declared, textured triangle and quad OBJ assets to companion meshes.
//! Assets are read from the installed release, so the mod need not redistribute them.
use std::collections::BTreeMap;

use serde_json::{Value, json};

const LIMIT: usize = 8192;

fn vector<const N: usize>(
    mut fields: std::str::SplitWhitespace<'_>,
    limit: f64,
) -> Option<[f64; N]> {
    let mut result = [0.0; N];
    for coordinate in &mut result {
        let value = fields.next()?.parse::<f64>().ok()?;
        if !value.is_finite() || value.abs() > limit {
            return None;
        }
        *coordinate = value;
    }
    fields.next().is_none().then_some(result)
}

pub(super) fn convert(bytes: &[u8], textures: &BTreeMap<String, String>) -> Option<Vec<u8>> {
    if bytes.len() > 2 * 1024 * 1024 || textures.is_empty() || textures.len() > 32 {
        return None;
    }
    let mut positions = Vec::new();
    let mut uvs = Vec::new();
    let mut layers: BTreeMap<&str, Vec<[[f64; 5]; 4]>> = BTreeMap::new();
    let mut material = None;
    let mut faces = 0;
    for line in std::str::from_utf8(bytes).ok()?.lines() {
        let mut fields = line.split('#').next()?.split_whitespace();
        match fields.next() {
            Some("v") => {
                if positions.len() >= LIMIT * 4 {
                    return None;
                }
                positions.push(vector::<3>(fields, 256.0)?);
            }
            Some("vt") => {
                if uvs.len() >= LIMIT * 4 {
                    return None;
                }
                uvs.push(vector::<2>(fields, 63.0)?);
            }
            Some("usemtl") => {
                material = Some(textures.get(fields.next()?)?.as_str());
                if fields.next().is_some() {
                    return None;
                }
            }
            Some("f") => {
                faces += 1;
                if faces > LIMIT {
                    return None;
                }
                let mut quad = [[0.0; 5]; 4];
                let mut previous = [0.0; 5];
                for (index, point) in quad.iter_mut().enumerate() {
                    let Some(vertex) = fields.next() else {
                        if index != 3 {
                            return None;
                        }
                        // The renderer submits quads as two triangles. Repeat the final
                        // vertex so a source triangle has one degenerate half.
                        *point = previous;
                        break;
                    };
                    let mut indices = vertex.split('/');
                    let position = indices.next()?.parse::<usize>().ok()?.checked_sub(1)?;
                    let uv = indices.next()?.parse::<usize>().ok()?.checked_sub(1)?;
                    if indices
                        .next()
                        .is_some_and(|n| n.parse::<usize>().ok().is_none_or(|n| n == 0))
                        || indices.next().is_some()
                    {
                        return None;
                    }
                    let [x, y, z] = *positions.get(position)?;
                    let [u, v] = *uvs.get(uv)?;
                    *point = [x, y, z, u, 1.0 - v];
                    previous = *point;
                }
                if fields.next().is_some() {
                    return None;
                }
                layers.entry(material?).or_default().push(quad);
            }
            None | Some("vn" | "mtllib" | "o" | "g" | "s") => (),
            _ => return None,
        }
    }
    if layers.is_empty() {
        return None;
    }
    let layers: Vec<Value> = layers
        .into_iter()
        .map(|(texture, quads)| json!({"texture":texture,"quads":quads}))
        .collect();
    serde_json::to_vec(&json!({"version":1,"layers":layers})).ok()
}

#[test]
fn converts_textured_quads_and_triangles_and_rejects_invalid_faces() -> std::io::Result<()> {
    let obj = b"v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nusemtl m_0\nf 1/1 2/2 3/3 4/4\n";
    let textures = BTreeMap::from([("m_0".into(), "test:textures/rail.png".into())]);
    let decoded: Value = serde_json::from_slice(
        &convert(obj, &textures).ok_or_else(|| std::io::Error::other("OBJ conversion"))?,
    )?;
    assert_eq!(
        decoded["layers"][0]["quads"][0][0],
        json!([0.0, 0.0, 0.0, 0.0, 1.0])
    );
    assert_eq!(
        decoded["layers"][0]["quads"][0][2],
        json!([1.0, 1.0, 0.0, 1.0, 0.0])
    );
    assert!(convert(obj, &BTreeMap::new()).is_none());
    let triangle: Value = serde_json::from_slice(
        &convert(&[obj.as_slice(), b"f 1/1 2/2 3/3\n"].concat(), &textures)
            .ok_or_else(|| std::io::Error::other("triangle conversion"))?,
    )?;
    assert_eq!(
        triangle["layers"][0]["quads"][1][2],
        triangle["layers"][0]["quads"][1][3]
    );
    assert!(convert(&[obj.as_slice(), b"f 1/1 2/2\n"].concat(), &textures).is_none());
    assert!(
        convert(
            &[obj.as_slice(), b"f 1/1 2/2 3/3 4/4 1/1\n"].concat(),
            &textures
        )
        .is_none()
    );
    assert!(
        convert(
            &[obj.as_slice(), b"f 1/1 2/2 3/3 99/4\n"].concat(),
            &textures
        )
        .is_none()
    );
    Ok(())
}
