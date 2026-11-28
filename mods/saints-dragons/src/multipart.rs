//! Server-owned Ignivorus regions evaluated from the locally supplied release rig.
//! Region order is significant when two boxes intersect a ray at the same distance.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    abi::MultipartRegion,
    content::World,
    entities::{Entity, EntityView},
};
use serde_json::Value;

type Vec3 = [f64; 3];
const ZERO: Vec3 = [0.0; 3];
const ONE: Vec3 = [1.0; 3];
const REGIONS: &[(f32, &[&str])] = &[
    (1.25, &["headController", "lowerJawController"]),
    (1.1, &["neck1Controller"]),
    (1.1, &["neck2Controller"]),
    (1.1, &["neck3Controller"]),
    (1.1, &["neck4Controller"]),
    (1.0, &["heightController"]),
    (1.0, &["middlebody"]),
    (1.0, &["hip"]),
    (0.9, &["leftwing"]),
    (0.9, &["leftwingjoint", "leftfinger"]),
    (
        0.9,
        &[
            "leftinnerphalanges",
            "leftphalanges",
            "leftmiddlephalanges",
            "leftouterphalanges",
            "leftouterphanlangesBone",
        ],
    ),
    (0.9, &["rightwing"]),
    (0.9, &["rightwingjoint", "rightfinger"]),
    (
        0.9,
        &[
            "rightinnerphalanges",
            "rightphalanges",
            "rightmiddlephalanges",
            "rightouterphalanges",
            "rightouterphalangesBone",
        ],
    ),
    (0.85, &["tail1"]),
    (0.8, &["tail2"]),
    (0.8, &["tail3"]),
    (0.75, &["tail4"]),
    (1.0, &["leftfrontleg", "leftfrontknee2"]),
    (1.0, &["leftfrontankle2", "leftfrontfeet"]),
    (1.0, &["rightfrontleg", "rightfrontknee2"]),
    (1.0, &["rightfrontankle2", "rightfontfeet"]),
    (1.0, &["leftbackleg", "leftbackknee"]),
    (1.0, &["leftbackankle", "leftbackfeet"]),
    (1.0, &["rightbackleg", "rightbackknee"]),
    (1.0, &["rightbackankle", "rightbackfeet"]),
];

fn vec3(value: &Value, default: Vec3) -> Vec3 {
    std::array::from_fn(|i| value[i].as_f64().unwrap_or(default[i]))
}

fn model_point(point: Vec3) -> Vec3 {
    [-point[0] / 16.0, point[1] / 16.0, point[2] / 16.0]
}

#[derive(Clone, Copy)]
struct Transform([[f64; 4]; 3]);

impl Transform {
    const ID: Self = Self([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);

    fn then(self, rhs: Self) -> Self {
        Self(std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                (0..3).map(|k| self.0[i][k] * rhs.0[k][j]).sum::<f64>()
                    + if j == 3 { self.0[i][3] } else { 0.0 }
            })
        }))
    }

    fn translation(v: Vec3) -> Self {
        let mut result = Self::ID;
        for (i, x) in v.into_iter().enumerate() {
            result.0[i][3] = x;
        }
        result
    }

    fn scale(v: Vec3) -> Self {
        let mut result = Self::ID;
        for (i, x) in v.into_iter().enumerate() {
            result.0[i][i] = x;
        }
        result
    }

    fn rotate(axis: usize, degrees: f64) -> Self {
        let mut result = Self::ID;
        let (s, c) = degrees.to_radians().sin_cos();
        let i = (axis + 1) % 3;
        let j = (axis + 2) % 3;
        result.0[i][i] = c;
        result.0[j][j] = c;
        result.0[i][j] = -s;
        result.0[j][i] = s;
        result
    }

    fn bone(pivot: Vec3, rotation: Vec3, position: Vec3, scale: Vec3) -> Self {
        Self::translation(model_point(position))
            .then(Self::translation(pivot))
            .then(Self::rotate(2, rotation[2]))
            .then(Self::rotate(1, -rotation[1]))
            .then(Self::rotate(0, -rotation[0]))
            .then(Self::scale(scale))
            .then(Self::translation(pivot.map(|v| -v)))
    }

    fn point(self, p: Vec3) -> Vec3 {
        std::array::from_fn(|i| self.0[i][3] + (0..3).map(|j| self.0[i][j] * p[j]).sum::<f64>())
    }
}

struct Bone {
    parent: Option<usize>,
    pivot: Vec3,
    rotation: Vec3,
    corners: Vec<Vec3>,
}

fn cube_corners(cube: &Value, bone: &Value) -> Vec<Vec3> {
    let size = vec3(&cube["size"], ZERO);
    if size.iter().any(|v| *v <= 0.0) {
        return Vec::new();
    }
    let origin = vec3(&cube["origin"], ZERO);
    let inflate = cube["inflate"]
        .as_f64()
        .or_else(|| bone["inflate"].as_f64())
        .unwrap_or(0.0)
        / 16.0;
    let transform = Transform::bone(
        model_point(vec3(&cube["pivot"], ZERO)),
        vec3(&cube["rotation"], ZERO),
        ZERO,
        ONE,
    );
    (0..8)
        .map(|mask| {
            let base = model_point([origin[0] + size[0], origin[1], origin[2]]);
            transform.point(std::array::from_fn(|i| {
                base[i]
                    + if mask & (1 << i) == 0 {
                        -inflate
                    } else {
                        size[i] / 16.0 + inflate
                    }
            }))
        })
        .collect()
}

// The release's Molang channels use arithmetic, anim_time, and degree-based trig.
// Parse only this expression subset; no variables supplied by a client.
struct Expression<'a> {
    input: &'a str,
    time: f64,
}

impl Expression<'_> {
    fn eat(&mut self, s: &str) -> bool {
        self.input = self.input.trim_start();
        if let Some(rest) = self.input.strip_prefix(s) {
            self.input = rest;
            true
        } else {
            false
        }
    }

    fn sum(&mut self) -> Option<f64> {
        let mut x = self.product()?;
        loop {
            if self.eat("+") {
                x += self.product()?;
            } else if self.eat("-") {
                x -= self.product()?;
            } else {
                return Some(x);
            }
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut x = self.atom()?;
        loop {
            if self.eat("*") {
                x *= self.atom()?;
            } else if self.eat("/") {
                x /= self.atom()?;
            } else {
                return Some(x);
            }
        }
    }

    fn atom(&mut self) -> Option<f64> {
        if self.eat("-") {
            return Some(-self.atom()?);
        }
        if self.eat("+") {
            return self.atom();
        }
        if self.eat("query.anim_time") {
            return Some(self.time);
        }
        if self.eat("(") {
            let x = self.sum()?;
            return self.eat(")").then_some(x);
        }
        let trig = if self.eat("math.sin") {
            Some(true)
        } else if self.eat("math.cos") {
            Some(false)
        } else {
            None
        };
        if let Some(sin) = trig {
            if !self.eat("(") {
                return None;
            }
            let x = self.sum()?.to_radians();
            return self.eat(")").then_some(if sin { x.sin() } else { x.cos() });
        }
        let n = self
            .input
            .bytes()
            .take_while(|b| b.is_ascii_digit() || *b == b'.')
            .count();
        let x = self.input[..n].parse().ok()?;
        self.input = &self.input[n..];
        Some(x)
    }
}

fn scalar(value: &Value, time: f64) -> Option<f64> {
    if let Some(number) = value.as_f64() {
        return number.is_finite().then_some(number);
    }
    let input = value.as_str()?;
    if input.len() > 512 {
        return None;
    }
    let mut parser = Expression { input, time };
    let x = parser.sum()?;
    (parser.input.trim().is_empty() && x.is_finite()).then_some(x)
}

fn channel_vector(value: &Value, time: f64) -> Option<Vec3> {
    let value = value.get("vector").unwrap_or(value);
    if value.is_array() {
        Some([
            scalar(&value[0], time)?,
            scalar(&value[1], time)?,
            scalar(&value[2], time)?,
        ])
    } else {
        Some([scalar(value, time)?; 3])
    }
}

struct Key {
    time: f64,
    value: Value,
}

impl Key {
    fn pre(&self, time: f64) -> Option<Vec3> {
        channel_vector(self.value.get("pre").unwrap_or(&self.value), time)
    }
    fn post(&self, time: f64) -> Option<Vec3> {
        channel_vector(
            self.value
                .get("post")
                .or_else(|| self.value.get("pre"))
                .unwrap_or(&self.value),
            time,
        )
    }
    fn smooth(&self) -> bool {
        self.value["lerp_mode"].as_str() == Some("catmullrom")
    }
}

struct Track(Vec<Key>);

impl Track {
    fn parse(value: &Value) -> Option<Self> {
        let mut keys = Vec::new();
        if let Some(object) = value.as_object().filter(|o| {
            !o.contains_key("vector") && !o.contains_key("pre") && !o.contains_key("post")
        }) {
            for (time, value) in object {
                keys.push(Key {
                    time: time.parse().ok()?,
                    value: value.clone(),
                });
            }
        } else {
            keys.push(Key {
                time: 0.0,
                value: value.clone(),
            });
        }
        keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        (!keys.is_empty()).then_some(Self(keys))
    }

    fn sample(&self, time: f64) -> Option<Vec3> {
        let keys = &self.0;
        let next = keys.partition_point(|k| k.time <= time);
        if next == 0 {
            return keys[0].pre(time).or_else(|| keys[0].post(time));
        }
        let left = &keys[next - 1];
        if next == keys.len() {
            return left.post(time);
        }
        let right = &keys[next];
        let a = left.post(time)?;
        let b = right.pre(time).or_else(|| right.post(time))?;
        let u = (time - left.time) / (right.time - left.time);
        if right.smooth() || left.smooth() {
            let p = keys[next.saturating_sub(2)].post(time)?;
            let q = keys[(next + 1).min(keys.len() - 1)]
                .pre(time)
                .or_else(|| keys[(next + 1).min(keys.len() - 1)].post(time))?;
            Some(std::array::from_fn(|i| {
                0.5 * (2.0 * a[i]
                    + (-p[i] + b[i]) * u
                    + (2.0 * p[i] - 5.0 * a[i] + 4.0 * b[i] - q[i]) * u * u
                    + (-p[i] + 3.0 * a[i] - 3.0 * b[i] + q[i]) * u * u * u)
            }))
        } else {
            Some(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * u))
        }
    }
}

struct Channel {
    bone: usize,
    component: usize,
    track: Track,
}

struct Clip {
    length: f64,
    looping: bool,
    channels: Vec<Channel>,
}

struct Rig {
    bones: Vec<Bone>,
    regions: Vec<(f32, Vec<usize>)>,
    clips: HashMap<String, Clip>,
}

impl Rig {
    fn load() -> Option<Self> {
        let resources = *crate::RESOURCES.get()?;
        let read = |name: &str| -> Option<Value> {
            let mut bytes = Vec::new();
            for i in 0..4 {
                let Some(part) =
                    resources.read(&format!("saintsdragons:collision_rig/{name}.{i}.bin"))
                else {
                    break;
                };
                bytes.extend(part);
            }
            serde_json::from_slice(&bytes).ok()
        };
        let geo = read("geometry")?;
        let anim = read("animations")?;
        Self::parse(&geo, &anim)
    }

    fn parse(geo: &Value, anim: &Value) -> Option<Self> {
        let mut bones = Vec::new();
        let mut indices = HashMap::new();
        for bone in geo["minecraft:geometry"][0]["bones"].as_array()? {
            let name = bone["name"].as_str()?;
            let parent = if let Some(p) = bone["parent"].as_str() {
                Some(*indices.get(p)?)
            } else {
                None
            };
            let mut corners = Vec::new();
            if REGIONS.iter().any(|(_, names)| names.contains(&name)) {
                if let Some(cubes) = bone["cubes"].as_array() {
                    for cube in cubes {
                        corners.extend(cube_corners(cube, bone));
                    }
                }
            }
            indices.insert(name.to_owned(), bones.len());
            bones.push(Bone {
                parent,
                pivot: model_point(vec3(&bone["pivot"], ZERO)),
                rotation: vec3(&bone["rotation"], ZERO),
                corners,
            });
        }
        let regions = REGIONS
            .iter()
            .map(|(damage, names)| {
                Some((
                    *damage,
                    names
                        .iter()
                        .map(|name| indices.get(*name).copied())
                        .collect::<Option<Vec<_>>>()?,
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        let mut clips = HashMap::new();
        for (name, clip) in anim["animations"].as_object()? {
            let Some(name) = name.strip_prefix("animation.ignivorus.") else {
                continue;
            };
            let mut channels = Vec::new();
            let mut length = clip["animation_length"].as_f64().unwrap_or(0.0);
            if let Some(source) = clip["bones"].as_object() {
                for (bone, data) in source {
                    let Some(&bone) = indices.get(bone) else {
                        continue;
                    };
                    for (component, property) in
                        ["rotation", "position", "scale"].into_iter().enumerate()
                    {
                        if let Some(value) = data.get(property) {
                            let track = Track::parse(value)?;
                            length = length.max(track.0.last()?.time);
                            channels.push(Channel {
                                bone,
                                component,
                                track,
                            });
                        }
                    }
                }
            }
            clips.insert(
                name.to_owned(),
                Clip {
                    length,
                    looping: clip["loop"].as_bool().unwrap_or(false),
                    channels,
                },
            );
        }
        Some(Self {
            bones,
            regions,
            clips,
        })
    }

    fn bounds(&self, name: &str, time: f64, view: EntityView) -> Option<Vec<MultipartRegion>> {
        let clip = self.clips.get(name).or_else(|| self.clips.get("idle"))?;
        let time = if clip.length > 0.0 && clip.looping {
            time % clip.length
        } else {
            time.min(clip.length)
        };
        let mut pose: Vec<_> = self.bones.iter().map(|b| [b.rotation, ZERO, ONE]).collect();
        for channel in &clip.channels {
            let value = channel.track.sample(time)?;
            pose[channel.bone][channel.component] = if channel.component == 0 {
                std::array::from_fn(|i| value[i] + self.bones[channel.bone].rotation[i])
            } else {
                value
            };
        }
        let root = Transform::rotate(1, 180.0 - f64::from(view.yaw));
        let mut transforms: Vec<Transform> = Vec::with_capacity(self.bones.len());
        for (i, bone) in self.bones.iter().enumerate() {
            let parent = bone.parent.map_or(root, |p| transforms[p]);
            transforms.push(parent.then(Transform::bone(
                bone.pivot, pose[i][0], pose[i][1], pose[i][2],
            )));
        }
        self.regions
            .iter()
            .map(|(damage, bones)| {
                let mut min = [f64::INFINITY; 3];
                let mut max = [f64::NEG_INFINITY; 3];
                for &i in bones {
                    for &corner in &self.bones[i].corners {
                        let p = transforms[i].point(corner);
                        for axis in 0..3 {
                            min[axis] = min[axis].min(p[axis] - 0.12);
                            max[axis] = max[axis].max(p[axis] + 0.12);
                        }
                    }
                }
                min.iter()
                    .all(|x| x.is_finite())
                    .then_some(MultipartRegion {
                        min,
                        max,
                        damage_multiplier: *damage,
                    })
            })
            .collect()
    }
}

#[derive(Default)]
struct State {
    generation: u64,
    rig: Option<Rig>,
    clips: HashMap<(usize, i32), (&'static str, u64, u64)>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));

pub fn tick(world: World<'_>, mob: Entity<'_>, view: EntityView, clip: &'static str) {
    let Some(mobs) = crate::MOBS.get() else {
        return;
    };
    if !cfg!(feature = "original-assets") || crate::eggs::is_juvenile(mob) {
        mobs.set_multipart_regions(mob, &[]);
        return;
    }
    let Some(resources) = crate::RESOURCES.get() else {
        return;
    };
    let generation = resources.generation();
    if generation == 0 {
        return;
    }
    let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    if generation != state.generation {
        state.generation = generation;
        state.rig = Rig::load();
        state.clips.clear();
    }
    let now = crate::visuals::display_tick(world);
    let id = world.id();
    state
        .clips
        .retain(|(w, _), (_, _, seen)| *w != id || now.saturating_sub(*seen) < 100);
    let entry = state
        .clips
        .entry((id, mob.id()))
        .or_insert((clip, now, now));
    if entry.0 != clip || now < entry.2 {
        *entry = (clip, now, now);
    }
    entry.2 = now;
    let time = now.saturating_sub(entry.1) as f64 / 20.0;
    let bounds = state
        .rig
        .as_ref()
        .and_then(|rig| rig.bounds(clip, time, view));
    drop(state);
    if !mobs.set_multipart_regions(mob, bounds.as_deref().unwrap_or(&[])) {
        mobs.set_multipart_regions(mob, &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degree_expressions_and_interpolation() {
        assert_eq!(
            scalar(&Value::from("2+math.sin(query.anim_time*90)*3"), 1.0),
            Some(5.0)
        );
        let track = Track::parse(
            &serde_json::json!({"0.0": {"vector": [0, 2, 4]}, "2.0": {"vector": [2, 4, 6]}}),
        )
        .unwrap();
        assert_eq!(track.sample(1.0), Some([1.0, 3.0, 5.0]));
    }

    #[test]
    fn pivot_and_parent_transform() {
        let t = Transform::bone([1.0, 0.0, 0.0], [0.0, 0.0, 90.0], ZERO, ONE);
        let p = t.point([2.0, 0.0, 0.0]);
        assert!((p[0] - 1.0).abs() < 1e-10 && (p[1] - 1.0).abs() < 1e-10);
    }
}
