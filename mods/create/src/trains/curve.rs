//! NBT for Create 6.0.10 BezierConnection.write/read(BlockPos.ZERO).
//! Catnip VecHelper encodes each vector as a compound with a V list of doubles.

use super::{bezier::BezierGeometry, math::Vec3};
use fastnbt::Value;
use moddedmc_api::{Pos, content::World};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A directed curve. BezierConnection.secondary() swaps endpoints and primary.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CurveRecord {
    pub block_positions: [[i32; 3]; 2],
    pub starts: [Vec3; 2],
    pub axes: [Vec3; 2],
    pub normals: [Vec3; 2],
    pub material: String,
    pub primary: bool,
    pub girder: bool,
    pub smoothing: Option<[i32; 2]>,
}

impl CurveRecord {
    pub fn geometry(&self) -> Option<BezierGeometry> {
        let finite = self
            .starts
            .iter()
            .chain(self.axes.iter())
            .chain(self.normals.iter())
            .all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite());
        if !finite {
            return None;
        }
        BezierGeometry::new(self.starts, self.axes, self.primary, self.girder)
    }

    pub fn secondary(&self) -> Self {
        Self {
            block_positions: [self.block_positions[1], self.block_positions[0]],
            starts: [self.starts[1], self.starts[0]],
            axes: [self.axes[1], self.axes[0]],
            normals: [self.normals[1], self.normals[0]],
            material: self.material.clone(),
            primary: !self.primary,
            girder: self.girder,
            smoothing: self.smoothing.map(|s| [s[1], s[0]]),
        }
    }

    pub fn to_nbt_fields(&self) -> Result<HashMap<String, Value>, String> {
        if self.geometry().is_none() {
            return Err("invalid Bezier geometry".into());
        }
        let wire = SavedCurve {
            girder: self.girder,
            material: self.material.clone(),
            primary: self.primary,
            positions: self
                .block_positions
                .iter()
                .map(|[x, y, z]| SavedPosition {
                    pos: SavedBlockPos {
                        x: *x,
                        y: *y,
                        z: *z,
                    },
                })
                .collect(),
            starts: self.starts.iter().copied().map(SavedVec::from).collect(),
            axes: self.axes.iter().copied().map(SavedVec::from).collect(),
            normals: self.normals.iter().copied().map(SavedVec::from).collect(),
            smoothing: self
                .smoothing
                .map(|pair| pair.into_iter().map(|value| SavedInt { value }).collect()),
        };
        let data = fastnbt::to_bytes(&wire).map_err(|e| e.to_string())?;
        fastnbt::from_bytes(&data).map_err(|e| e.to_string())
    }

    pub fn from_nbt_fields(fields: &HashMap<String, Value>) -> Result<Self, String> {
        let bytes = fastnbt::to_bytes(fields).map_err(|e| e.to_string())?;
        let wire: SavedCurve = fastnbt::from_bytes(&bytes).map_err(|e| e.to_string())?;
        let block_positions = pair(wire.positions, |p| [p.pos.x, p.pos.y, p.pos.z])?;
        let starts = pair(wire.starts, |p| p.vec())?;
        let axes = pair(wire.axes, |p| p.vec())?;
        let normals = pair(wire.normals, |p| p.vec())?;
        let smoothing = wire
            .smoothing
            .map(|values| pair(values, |int| int.value))
            .transpose()?;
        let curve = Self {
            block_positions,
            starts,
            axes,
            normals,
            // TrackMaterial.deserialize accepts missing/blank ids from old saves.
            material: if wire.material.trim().is_empty() {
                "create:andesite".to_owned()
            } else {
                wire.material
            },
            primary: wire.primary,
            girder: wire.girder,
            smoothing,
        };
        if curve.geometry().is_none() {
            return Err("invalid Bezier geometry".into());
        }
        Ok(curve)
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Connections {
    #[serde(rename = "Connections", default)]
    curves: Vec<HashMap<String, Value>>,
}

pub(super) fn read(world: World<'_>, pos: Pos) -> Option<Vec<CurveRecord>> {
    let data = world.entity(pos)?;
    let saved: Connections = fastnbt::from_bytes(&data).ok()?;
    saved
        .curves
        .iter()
        .map(|fields| {
            let curve = CurveRecord::from_nbt_fields(fields).ok()?;
            (curve.block_positions[0] == [pos.x, pos.y, pos.z]).then_some(curve)
        })
        .collect()
}

pub(super) fn encode_connections(curves: &[CurveRecord]) -> Option<Vec<u8>> {
    let curves = curves
        .iter()
        .map(CurveRecord::to_nbt_fields)
        .collect::<Result<_, _>>()
        .ok()?;
    fastnbt::to_bytes(&Connections { curves }).ok()
}

pub(super) fn add_connection(
    previous: &[CurveRecord],
    mut connection: CurveRecord,
) -> Option<Vec<u8>> {
    let mut curves = previous.to_vec();
    if let Some(old) = curves
        .iter_mut()
        .find(|c| c.block_positions[1] == connection.block_positions[1])
    {
        // TrackBlockEntity keeps the original material and primary end when the geometry matches.
        let primary = connection.primary;
        let material = std::mem::replace(&mut connection.material, old.material.clone());
        connection.primary = old.primary;
        if *old != connection {
            connection.primary = primary;
            connection.material = material;
            *old = connection;
        }
    } else {
        curves.push(connection);
    }
    encode_connections(&curves)
}

fn pair<T, U>(values: Vec<T>, convert: impl Fn(T) -> U) -> Result<[U; 2], String> {
    let [a, b] = <[T; 2]>::try_from(values)
        .map_err(|_| "Create curve requires exactly two entries".to_owned())?;
    Ok([convert(a), convert(b)])
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedCurve {
    #[serde(rename = "Girder")]
    girder: bool,
    #[serde(rename = "Material", default)]
    material: String,
    #[serde(rename = "Primary")]
    primary: bool,
    #[serde(rename = "Positions")]
    positions: Vec<SavedPosition>,
    #[serde(rename = "Starts")]
    starts: Vec<SavedVec>,
    #[serde(rename = "Axes")]
    axes: Vec<SavedVec>,
    #[serde(rename = "Normals")]
    normals: Vec<SavedVec>,
    #[serde(rename = "Smoothing", skip_serializing_if = "Option::is_none", default)]
    smoothing: Option<Vec<SavedInt>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedBlockPos {
    #[serde(rename = "X")]
    x: i32,
    #[serde(rename = "Y")]
    y: i32,
    #[serde(rename = "Z")]
    z: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedPosition {
    #[serde(rename = "Pos")]
    pos: SavedBlockPos,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedVec {
    #[serde(rename = "V")]
    data: Vec<f64>,
}

impl From<Vec3> for SavedVec {
    fn from(vec: Vec3) -> Self {
        Self {
            data: vec![vec.x, vec.y, vec.z],
        }
    }
}

impl SavedVec {
    fn vec(self) -> Vec3 {
        // Wrong vector length causes non-finite geometry, which is rejected.
        let [x, y, z] = <[f64; 3]>::try_from(self.data).unwrap_or([f64::NAN; 3]);
        Vec3 { x, y, z }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedInt {
    #[serde(rename = "V")]
    value: i32,
}
