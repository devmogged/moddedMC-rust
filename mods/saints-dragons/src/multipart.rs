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

    fn rotation(rotation: Vec3) -> Self {
        Self::rotate(2, rotation[2])
            .then(Self::rotate(1, -rotation[1]))
            .then(Self::rotate(0, -rotation[0]))
    }

    fn inverse_rotation(self) -> Self {
        Self(std::array::from_fn(|i| {
            std::array::from_fn(|j| if j == 3 { 0.0 } else { self.0[j][i] })
        }))
    }

    fn authored_angles(self) -> Vec3 {
        let m = self.0;
        let y = (-m[2][0]).clamp(-1.0, 1.0).asin();
        let (x, z) = if y.cos().abs() > 1e-8 {
            (m[2][1].atan2(m[2][2]), m[1][0].atan2(m[0][0]))
        } else {
            (0.0, (-m[0][1]).atan2(m[1][1]))
        };
        [-x.to_degrees(), -y.to_degrees(), z.to_degrees()]
    }

    fn axis_angle(axis: Vec3, degrees: f64) -> Self {
        let (s, c) = degrees.to_radians().sin_cos();
        Self(std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                if j == 3 {
                    return 0.0;
                }
                let skew = if i == j {
                    0.0
                } else if (i + 1) % 3 == j {
                    -axis[(i + 2) % 3]
                } else {
                    axis[(j + 2) % 3]
                };
                (if i == j { c } else { 0.0 }) + axis[i] * axis[j] * (1.0 - c) + skew * s
            })
        }))
    }
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn normalized(v: Vec3) -> Option<Vec3> {
    let n = dot(v, v).sqrt();
    (n.is_finite() && n > 1e-8).then(|| v.map(|x| x / n))
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|i| a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3])
}

fn correction(from: Vec3, to: Vec3) -> (Vec3, f64) {
    let angle = dot(from, to).clamp(-1.0, 1.0).acos().to_degrees();
    let axis = normalized(cross(from, to)).unwrap_or_else(|| {
        let other = if from[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        normalized(cross(from, other)).unwrap_or([0.0, 0.0, 1.0])
    });
    (axis, angle)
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
        channel_vector(
            self.value
                .get("pre")
                .or_else(|| self.value.get("post"))
                .unwrap_or(&self.value),
            time,
        )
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
    hold: bool,
    channels: Vec<Channel>,
}

struct Rig {
    bones: Vec<Bone>,
    indices: HashMap<String, usize>,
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
            if REGIONS.iter().any(|(_, names)| names.contains(&name))
                && let Some(cubes) = bone["cubes"].as_array()
            {
                for cube in cubes {
                    corners.extend(cube_corners(cube, bone));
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
                    hold: clip["loop"].as_str() == Some("hold_on_last_frame"),
                    channels,
                },
            );
        }
        Some(Self {
            bones,
            indices,
            regions,
            clips,
        })
    }

    // CollisionRig.animate: a controller replaces only its authored channels.
    fn animate(&self, pose: &mut [[Vec3; 3]], name: &str, time: f64) -> Option<()> {
        let Some(clip) = self.clips.get(name) else {
            return Some(());
        };
        let time = if clip.length > 0.0 && clip.looping {
            time % clip.length
        } else {
            time.min(clip.length)
        };
        for channel in &clip.channels {
            let value = channel.track.sample(time)?;
            pose[channel.bone][channel.component] = if channel.component == 0 {
                std::array::from_fn(|i| value[i] + self.bones[channel.bone].rotation[i])
            } else {
                value
            };
        }
        Some(())
    }

    fn pose_transforms(
        &self,
        base: (&str, f64),
        triggers: [Option<(&str, f64)>; 5],
        view: EntityView,
        steering: &Steering,
        mounted: bool,
        wet: bool,
    ) -> Option<Vec<Transform>> {
        let mut pose: Vec<_> = self.bones.iter().map(|b| [b.rotation, ZERO, ONE]).collect();
        self.animate(&mut pose, base.0, base.1)?;
        let mut skyfall = false;
        for (clip, time) in triggers.into_iter().flatten() {
            if self
                .clips
                .get(clip)
                .is_some_and(|c| c.looping || c.hold || time <= c.length)
            {
                self.animate(&mut pose, clip, time)?;
                skyfall |= clip.starts_with("skyfall");
            }
        }
        if !skyfall && !matches!(base.0, "investigating" | "die") {
            self.steer(&mut pose, view, steering, mounted, wet, base.0);
        }
        let root = Transform::rotate(1, 180.0 - f64::from(view.body_yaw));
        let mut transforms: Vec<Transform> = Vec::with_capacity(self.bones.len());
        for (i, bone) in self.bones.iter().enumerate() {
            let parent = bone.parent.map_or(root, |p| transforms[p]);
            transforms.push(parent.then(Transform::bone(
                bone.pivot, pose[i][0], pose[i][1], pose[i][2],
            )));
        }
        Some(transforms)
    }

    fn bounds(
        &self,
        base: (&str, f64),
        triggers: [Option<(&str, f64)>; 5],
        view: EntityView,
        steering: &Steering,
        mounted: bool,
        wet: bool,
    ) -> Option<(Vec<MultipartRegion>, Option<Vec3>)> {
        let transforms = self.pose_transforms(base, triggers, view, steering, mounted, wet)?;
        let mouth = self
            .indices
            .get("fireBone")
            .map(|&i| transforms[i].point(self.bones[i].pivot));
        let regions = self
            .regions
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
            .collect::<Option<Vec<_>>>()?;
        Some((regions, mouth))
    }

    fn steer(
        &self,
        pose: &mut [[Vec3; 3]],
        view: EntityView,
        state: &Steering,
        mounted: bool,
        wet: bool,
        base: &str,
    ) {
        let mut rotate = |name: &str, axis: usize, degrees: f64, initial: bool| {
            if let Some(&i) = self.indices.get(name) {
                let from = if initial {
                    self.bones[i].rotation[axis]
                } else {
                    pose[i][0][axis]
                };
                pose[i][0][axis] = from + degrees * if axis < 2 { -1.0 } else { 1.0 };
            }
        };
        let flying = state.aerial && !wet;
        let neck = [
            "neck1Controller",
            "neck2Controller",
            "neck3Controller",
            "neck4Controller",
            "headController",
        ];
        let look_weight = 1.0 - state.breath_weight();
        if !mounted && !wet && !matches!(base, "sit" | "sleep" | "stunned") {
            let pitch = -f64::from(view.pitch) * if flying { 0.5 } else { 1.0 };
            let yaw = -wrap(f64::from(view.head_yaw - view.body_yaw)) + state.deviation * 2.0;
            for (i, name) in neck.iter().enumerate() {
                let weight = (0.30 + i as f64 * 0.01) * look_weight;
                rotate(name, 0, pitch * weight, false);
                rotate(name, 1, yaw * weight, false);
            }
        }
        rotate("root", 1, -state.deviation, true);
        rotate(
            "body",
            2,
            -state.bank.clamp(-90.0, 90.0) + state.barrel_roll.to_degrees(),
            true,
        );
        rotate("root", 0, state.flight_pitch.clamp(-90.0, 90.0), true);
        if flying {
            rotate(
                "middlebody",
                2,
                (state.bank / 90.0).clamp(-1.0, 1.0) * 45.0,
                false,
            );
            rotate("hip", 2, (state.bank / 90.0).clamp(-1.0, 1.0) * 60.0, false);
            for (name, angles) in [
                ("wing", [0.0, -30.0, 8.5]),
                ("wingjoint", [0.0, 77.5, -7.5]),
                ("innerphalanges", [-1.833, -60.015, -2.5]),
                ("phalanges", [0.0, 0.0, 0.0]),
                ("middlephalanges", [0.0, -12.5, 0.0]),
                ("outerphalanges", [2.5, -12.5, 0.0]),
            ] {
                for (axis, angle) in angles.into_iter().enumerate() {
                    let actual = angle
                        * state.dive
                        * state.glide_weight(base)
                        * if axis < 2 { -1.0 } else { 1.0 };
                    rotate(&format!("left{name}"), axis, actual, false);
                    rotate(
                        &format!("right{name}"),
                        axis,
                        actual * if axis == 0 { 1.0 } else { -1.0 },
                        false,
                    );
                }
            }
        }
        let turn = if flying {
            0.0
        } else {
            -state.yaw_velocity.clamp(-25.0, 25.0)
        };
        for (i, name) in neck.iter().enumerate() {
            let lean = if mounted && flying {
                -state.bank / 45.0 * 32.0
            } else {
                0.0
            };
            rotate(
                name,
                1,
                (turn + lean) * (0.40 + i as f64 * 0.01) * look_weight,
                false,
            );
        }
        if flying {
            rotate("middlebody", 1, state.tail * 0.15, false);
            rotate("hip", 1, state.tail * 1.5, false);
        }
        for (name, weight) in ["tail1", "tail2", "tail3", "tail4"]
            .into_iter()
            .zip([0.5, 0.75, 1.0, 1.25])
        {
            rotate(name, 1, state.tail * weight, false);
        }
        if let Some(aim) = state.breath_aim {
            self.breath_pose(pose, view.body_yaw, aim, state.breath_weight());
        }
    }

    fn breath_pose(&self, pose: &mut [[Vec3; 3]], yaw: f32, aim: Vec3, weight: f64) {
        let Some(&head) = self.indices.get("headController") else {
            return;
        };
        if weight <= 0.0 {
            return;
        }
        let root = Transform::rotate(1, 180.0 - f64::from(yaw));
        let world_rotations = |pose: &[[Vec3; 3]]| {
            let mut rotations: Vec<Transform> = Vec::with_capacity(self.bones.len());
            for (i, bone) in self.bones.iter().enumerate() {
                rotations.push(
                    bone.parent
                        .map_or(root, |p| rotations[p])
                        .then(Transform::rotation(pose[i][0])),
                );
            }
            rotations
        };
        let initial = world_rotations(pose);
        let (axis, angle) = correction(initial[head].point([0.0, 0.0, -1.0]), aim);
        let angle = angle.min(135.0) * weight;
        for (name, share) in [
            ("neck1Controller", 0.25),
            ("neck2Controller", 0.16),
            ("neck3Controller", 0.22),
            ("neck4Controller", 0.26),
            ("headController", 0.30),
        ] {
            let Some(&i) = self.indices.get(name) else {
                continue;
            };
            let rotations = world_rotations(pose);
            let parent = self.bones[i].parent.map_or(root, |p| rotations[p]);
            let step = Transform::axis_angle(axis, angle * share / 1.19);
            pose[i][0] = parent
                .inverse_rotation()
                .then(step)
                .then(rotations[i])
                .authored_angles();
        }
    }
}

fn wrap(degrees: f64) -> f64 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum FlightMode {
    Glide,
    Flap,
    Sprint,
    #[default]
    Idle,
}

#[derive(Default)]
struct FlightEffort {
    motion: Vec3,
    effort: f64,
    mode: FlightMode,
    pending: FlightMode,
    pending_ticks: u32,
    cruise_ticks: u32,
    flap_ticks: u32,
}

impl FlightEffort {
    // DragonFlightEffort, with the IgnivorusStatProfile flight animation constants.
    #[allow(clippy::too_many_arguments)] // Independent animation inputs mirror the native tick.
    fn tick(
        &mut self,
        measured: Vec3,
        cruise: f64,
        requested: f64,
        ridden: bool,
        sprint: bool,
        holding_dive: bool,
        diving: bool,
    ) {
        let reference = cruise.max(0.1);
        let previous = dot(self.motion, self.motion).sqrt();
        self.motion =
            std::array::from_fn(|i| self.motion[i] + (measured[i] - self.motion[i]) * 0.35);
        let speed = dot(self.motion, self.motion).sqrt();
        if diving {
            self.effort *= 0.8;
            self.mode = FlightMode::Glide;
            self.pending = self.mode;
            self.pending_ticks = 0;
            self.cruise_ticks = 0;
            self.flap_ticks = 0;
            return;
        }
        let ratio = speed / reference;
        let deficit = ((requested - speed) / reference).clamp(0.0, 1.0);
        let acceleration = ((speed - previous) / (reference * 0.08)).clamp(0.0, 1.0);
        let denominator = (reference * 0.35).max(speed * 0.65);
        let climb = (self.motion[1] / denominator).clamp(0.0, 1.0);
        let descent = (-self.motion[1] / denominator).clamp(0.0, 1.0);
        let surplus = if requested > 0.0 {
            ((speed - requested) / (reference * 0.5)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let support = if holding_dive {
            ((ratio - 0.45) / 0.55).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let powered_sprint = sprint && requested > 0.0;
        let mut target: f64 = if requested <= 0.0 {
            0.0
        } else if powered_sprint {
            0.90
        } else {
            0.14
        };
        target += 0.50 * deficit + 0.70 * climb;
        if requested > 0.0 {
            target += 0.25 * acceleration;
        }
        target =
            target.clamp(0.0, 1.0) * (1.0 - 0.95 * descent) * (1.0 - 0.90 * surplus.max(support));
        if powered_sprint {
            target = target.max(0.90);
        }
        let hovering = if ridden {
            requested <= 0.0
        } else {
            ratio
                < if self.mode == FlightMode::Idle {
                    0.20
                } else {
                    0.12
                }
        };
        if requested > 0.0
            && !powered_sprint
            && !hovering
            && !holding_dive
            && descent < 0.15
            && target < 0.50
        {
            if self.cruise_ticks < 100 {
                self.cruise_ticks += 1;
            } else {
                if self.flap_ticks == 0 {
                    self.flap_ticks = 54 + crate::ai::random(41) as u32;
                }
                self.flap_ticks -= 1;
                if self.flap_ticks == 0 {
                    self.cruise_ticks = 0;
                }
                target = target.max(0.50);
            }
        } else {
            self.cruise_ticks = 0;
            self.flap_ticks = 0;
        }
        if hovering {
            target = target.max(0.80);
        }
        self.effort += (target - self.effort) * 0.20;
        let next = if hovering {
            FlightMode::Idle
        } else if powered_sprint
            || self.effort
                >= if self.mode == FlightMode::Sprint {
                    0.68
                } else {
                    0.80
                }
        {
            FlightMode::Sprint
        } else if self.effort
            <= if self.mode == FlightMode::Glide {
                0.22
            } else {
                0.18
            }
        {
            FlightMode::Glide
        } else {
            FlightMode::Flap
        };
        if next == FlightMode::Idle || self.mode == FlightMode::Idle || next == self.mode {
            self.mode = next;
            self.pending = next;
            self.pending_ticks = 0;
        } else {
            if self.pending != next {
                self.pending = next;
                self.pending_ticks = 0;
            }
            self.pending_ticks += 1;
            if self.pending_ticks >= 15 {
                self.mode = next;
                self.pending_ticks = 0;
            }
        }
    }

    fn clip(&self, dive: f64) -> &'static str {
        if dive >= 0.10 {
            return "glide";
        }
        match self.mode {
            FlightMode::Glide => "glide",
            FlightMode::Flap => "flap",
            FlightMode::Sprint => "sprint_flap",
            FlightMode::Idle => "fly_idle",
        }
    }
}

#[derive(Default)]
struct Steering {
    aerial: bool,
    yaw: f64,
    yaw_velocity: f64,
    deviation: f64,
    tail: f64,
    flight_yaw: f64,
    bank_yaw: f64,
    bank: f64,
    barrel_roll: f64,
    flight_pitch: f64,
    rider_pitch: f64,
    vertical_pitch: bool,
    dive: f64,
    flap_weight: f64,
    sprint_weight: f64,
    idle_weight: f64,
    effort: FlightEffort,
    blend_active: bool,
    rider_landing_ticks: u8,
    position: Vec3,
    breath_aim: Option<Vec3>,
    breath_blend: f64,
}

impl Steering {
    // DragonEntity.tickRotationAnimationState, at partial tick 1.
    #[allow(clippy::too_many_arguments)] // Independent animation inputs mirror the native tick.
    fn tick(
        &mut self,
        view: EntityView,
        mounted: bool,
        wet: bool,
        flying: bool,
        aim: Option<Vec3>,
        rider: Option<RiderPitch>,
        landing: bool,
        reset_pitch: bool,
        collided: bool,
        base: &str,
        flight_speed: f64,
    ) {
        let yaw = f64::from(view.body_yaw);
        self.yaw_velocity += (wrap(yaw - self.yaw) * 2.0 - self.yaw_velocity) * 0.25;
        self.yaw = yaw;
        self.tail += (self.yaw_velocity.clamp(-30.0, 30.0) - self.tail) * 0.15;
        let target = if mounted {
            0.0
        } else {
            wrap(f64::from(view.head_yaw - view.body_yaw)) * 0.25
        };
        self.deviation += wrap(target - self.deviation) * 0.25;
        let flight_yaw = f64::from(view.yaw);
        let measured: Vec3 = std::array::from_fn(|i| view.position[i] - self.position[i]);
        let velocity = if mounted { measured } else { view.motion };
        self.position = view.position;
        let flying = flying && !wet;
        self.aerial = flying;
        if flying && mounted {
            self.rider_landing_ticks = self.rider_landing_ticks.saturating_sub(1);
            if rider
                .as_ref()
                .is_some_and(|r| r.near_terrain && (r.down || r.pitch > 30.0))
            {
                self.rider_landing_ticks = 5;
            }
        } else {
            self.rider_landing_ticks = 0;
        }
        if flying && collided {
            self.bank_yaw *= 0.45;
            self.bank *= 0.45;
        } else if flying {
            self.bank_yaw = self.bank_yaw * 0.7 + wrap(flight_yaw - self.flight_yaw) * 0.3;
            self.bank += ((self.bank_yaw * 5.5).clamp(-90.0, 90.0) - self.bank) * 0.32;
        } else {
            self.bank = 0.0;
            self.bank_yaw = 0.0;
        }
        if self.bank.abs() < 0.01 {
            self.bank = 0.0;
        }
        self.flight_yaw = flight_yaw;
        let mut pitch = 0.0;
        if flying && dot(view.motion, view.motion) > 0.06 * 0.06 {
            let vertical = if view.motion[1].abs() < 0.06 {
                0.0
            } else {
                view.motion[1]
            };
            pitch = vertical
                .atan2(view.motion[0].hypot(view.motion[2]).max(0.08))
                .to_degrees();
            if pitch.abs() < 4.0 {
                pitch = 0.0;
            }
        }
        if !flying || reset_pitch {
            self.flight_pitch = 0.0;
            self.rider_pitch = 0.0;
            self.vertical_pitch = false;
        } else if let Some(rider) = rider.as_ref() {
            let vertical = rider.up != rider.down;
            let slow = vertical || self.vertical_pitch;
            let mut raw = if rider.moving || vertical {
                rider.pitch
            } else {
                0.0
            };
            if rider.key_pitch {
                raw = if rider.up {
                    -25.0
                } else if rider.down {
                    25.0
                } else {
                    0.0
                };
            } else if vertical {
                let bias: f64 =
                    if rider.forward { 45.0 } else { 90.0 } * if rider.up { -1.0 } else { 1.0 };
                raw = if raw.signum() != bias.signum() && raw.abs() >= bias.abs() {
                    0.0
                } else {
                    raw + bias
                };
            }
            if rider.moving || vertical || slow {
                self.rider_pitch +=
                    (-raw.clamp(-90.0, 90.0) - self.rider_pitch) * if slow { 0.28 } else { 0.80 };
            } else {
                self.rider_pitch = 0.0;
            }
            let target =
                if rider.near_terrain && (rider.down || (!rider.key_pitch && rider.pitch > 30.0)) {
                    -35.0
                } else {
                    self.rider_pitch
                };
            self.flight_pitch += (target - self.flight_pitch) * if slow { 0.24 } else { 0.62 };
            self.vertical_pitch = vertical
                || (self.vertical_pitch
                    && !rider.up
                    && !rider.down
                    && (self.flight_pitch - target).abs() > 0.01_f64.to_degrees());
        } else {
            self.rider_pitch = 0.0;
            self.vertical_pitch = false;
            if landing {
                pitch = pitch.min(-32.0);
            }
            self.flight_pitch += (pitch - self.flight_pitch) * 0.34;
        }
        if self.flight_pitch.abs() < 0.001_f64.to_degrees() {
            self.flight_pitch = 0.0;
        }
        let dive = if flying && velocity[1] < 0.0 {
            normalized(velocity).map_or(0.0, |v| {
                ((-v[1]).powf(1.5) / 60_f64.to_radians().sin().powf(1.5)).clamp(0.0, 1.0)
            })
        } else {
            0.0
        };
        self.dive += (dive - self.dive) * 0.5;
        if self.dive < 0.001 {
            self.dive = 0.0;
        }
        if flying {
            let active = !landing
                && matches!(base, "glide" | "flap" | "sprint_flap" | "fly_idle")
                && self.rider_landing_ticks == 0;
            self.blend_active = active;
            let diving = self.dive >= 0.10;
            let rider_moving =
                rider.as_ref().is_some_and(|r| r.moving || r.up || r.down) && !reset_pitch;
            let sprint =
                rider.as_ref().is_some_and(|r| r.sprint) || (!mounted && base == "sprint_flap");
            let cruise = flight_speed * if mounted { 3.95 } else { 2.25 };
            let requested = if mounted {
                if rider_moving {
                    if sprint { flight_speed * 4.75 } else { cruise }
                } else {
                    0.0
                }
            } else {
                // Autonomous controller's current commanded motion; the flight worker owns route intent.
                dot(view.motion, view.motion).sqrt()
            };
            if active {
                let measured = if dot(measured, measured) > (8.0_f64.max(cruise * 8.0)).powi(2) {
                    ZERO
                } else {
                    measured
                };
                self.effort
                    .tick(measured, cruise, requested, mounted, sprint, false, diving);
            } else {
                self.effort = FlightEffort::default();
            }
            let idle = active
                && !diving
                && if mounted {
                    !rider_moving
                } else {
                    self.effort.mode == FlightMode::Idle
                };
            if !idle {
                let effort = if active && !diving {
                    (self.effort.effort * 100.0).round() / 100.0
                } else {
                    0.0
                };
                let power = ((effort - 0.18) / (0.50 - 0.18)).clamp(0.0, 1.0);
                let fast = ((effort - 0.50) / (0.90 - 0.50)).clamp(0.0, 1.0);
                self.flap_weight += (power * (1.0 - fast) - self.flap_weight) * 0.30;
                self.sprint_weight += (fast - self.sprint_weight) * 0.30;
            }
            self.idle_weight += (f64::from(u8::from(idle)) - self.idle_weight) * 0.11;
            if self.flap_weight < 0.0001 {
                self.flap_weight = 0.0;
            }
            if self.sprint_weight < 0.0001 {
                self.sprint_weight = 0.0;
            }
            if self.idle_weight < 0.0001 {
                self.idle_weight = 0.0;
            }
            if self.idle_weight > 0.9999 {
                self.idle_weight = 1.0;
            }
        } else {
            self.effort = FlightEffort::default();
            self.blend_active = false;
            self.flap_weight = 0.0;
            self.sprint_weight = 0.0;
            self.idle_weight = 0.0;
        }
        if let Some(aim) = aim.and_then(normalized) {
            self.breath_aim = Some(self.breath_aim.map_or(aim, |previous| {
                let (axis, angle) = correction(previous, aim);
                Transform::axis_angle(axis, angle * 0.45).point(previous)
            }));
            self.breath_blend = (self.breath_blend + 1.0 / 6.0).min(1.0);
        } else {
            self.breath_blend = (self.breath_blend - 1.0 / 8.0).max(0.0);
            if self.breath_blend == 0.0 {
                self.breath_aim = None;
            }
        }
    }

    fn breath_weight(&self) -> f64 {
        self.breath_blend * self.breath_blend * (3.0 - 2.0 * self.breath_blend)
    }

    fn glide_weight(&self, base: &str) -> f64 {
        if self.blend_active && matches!(base, "glide" | "flap" | "sprint_flap" | "fly_idle") {
            (1.0 - self.flap_weight - self.sprint_weight).clamp(0.0, 1.0) * (1.0 - self.idle_weight)
        } else {
            1.0
        }
    }
}

struct RiderPitch {
    pitch: f64,
    moving: bool,
    forward: bool,
    up: bool,
    down: bool,
    sprint: bool,
    near_terrain: bool,
    key_pitch: bool,
}

struct ControllerState {
    base: (&'static str, u64),
    controllers: [Trigger; 5],
    bulldoze: bool,
    aerial: bool,
    taking_off: bool,
    steering: Steering,
    mouth: Option<Vec3>,
    seen: u64,
}

// IgnivorusCollisionState.CONTROLLERS order: movement, flight, action,
// fast action, interaction. Each retains its own trigger clock.
#[derive(Clone, Copy, Default)]
struct Trigger {
    observed: Option<&'static str>,
    active: Option<(&'static str, u64)>,
}

impl Trigger {
    fn fire(&mut self, clip: &'static str, now: u64, rig: &Rig) {
        let name = animation_name(clip);
        if rig.clips.contains_key(name) {
            self.observed = Some(clip);
            self.active = Some((name, now));
        }
    }

    fn observe(&mut self, clip: Option<&'static str>, now: u64, rig: Option<&Rig>) {
        let canonical = |s: &'static str| {
            let s = animation_name(s);
            s.strip_suffix("_ground").unwrap_or(s)
        };
        if self.observed.map(canonical) == clip.map(canonical) {
            return;
        }
        self.observed = clip;
        if let Some(name) = clip.map(animation_name) {
            if rig.is_some_and(|r| r.clips.contains_key(name)) {
                self.active = Some((name, now));
            }
        } else if self.active.is_some_and(|(name, _)| name == "drinking") {
            self.active = None;
        }
    }

    fn stop(&mut self, clip: &'static str) {
        if self
            .active
            .is_some_and(|(active, _)| active == animation_name(clip))
        {
            self.active = None;
        }
        if self.observed == Some(clip) {
            self.observed = None;
        }
    }

    fn sample(&mut self, now: u64, rig: &Rig) -> Option<(&'static str, f64)> {
        let (name, start) = self.active?;
        let age = now.saturating_sub(start) as f64 / 20.0;
        let expired = (name.contains("_charge")
            && age > 0.15
            && !self.observed.is_some_and(|s| s.contains("_charge")))
            || (name == "fire_breathing" && self.observed != Some("fire_breathing"));
        if !expired
            && rig
                .clips
                .get(name)
                .is_some_and(|c| c.looping || c.hold || age <= c.length)
        {
            Some((name, age))
        } else {
            self.active = None;
            None
        }
    }
}

fn action_controller(name: &str) -> usize {
    if name == "eat" {
        4
    } else if name.starts_with("fireball_") {
        3
    } else if matches!(
        name,
        "bite" | "roar" | "fire_breath_start" | "fire_breathing" | "fire_breath_stop"
    ) {
        2
    } else if matches!(
        name,
        "takeoff" | "rider_takeoff" | "phase2_takeoff" | "skyfall_air"
    ) {
        1
    } else {
        0
    }
}

fn animation_name(clip: &'static str) -> &'static str {
    match clip {
        "takeoff" | "rider_takeoff" => "take_off",
        "sit_down" => "down",
        "sit_up" => "up",
        "fire_breath_stop" => "fire_breath_end",
        "stomp_left" => "ignivorus_stomp_left",
        "stomp_right" => "ignivorus_stomp_right",
        "leap" => "ignivorus_leap",
        "leap_impact" => "ignivorus_impact",
        "ignivorus_flex" => "flex",
        "ignivorus_hurt" => "hurt",
        "fireball_level1_shoot" => "fireball_level1_shoots",
        "fireball_level2_shoot" => "fireball_level2_shoots",
        "fireball_level3_shoot" => "fireball_level3_shoots",
        _ => clip,
    }
}

type PendingTriggers = [Option<(&'static str, u64)>; 5];

#[derive(Default)]
struct State {
    generation: u64,
    rig: Option<Rig>,
    clips: HashMap<(usize, i32), ControllerState>,
    pending_triggers: HashMap<(usize, i32), PendingTriggers>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));

/// Explicit ability triggers replace the preceding trigger even between pose ticks.
pub(crate) fn trigger(world: World<'_>, mob: Entity<'_>, clip: &'static str) {
    if !cfg!(feature = "original-assets") {
        return;
    }
    let tick = crate::visuals::display_tick(world);
    STATE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .pending_triggers
        .entry((world.id(), mob.id()))
        .or_default()[action_controller(clip)] = Some((clip, tick));
}

pub(crate) fn stop(world: World<'_>, mob: Entity<'_>, clip: &'static str) {
    if !cfg!(feature = "original-assets") {
        return;
    }
    let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    let key = (world.id(), mob.id());
    let controller = action_controller(clip);
    if let Some(pending) = state.pending_triggers.get_mut(&key)
        && pending[controller].is_some_and(|(name, _)| name == clip)
    {
        pending[controller] = None;
    }
    if let Some(entry) = state.clips.get_mut(&key) {
        entry.controllers[controller].stop(clip);
    }
}

fn apply_triggers(controllers: &mut [Trigger; 5], pending: &PendingTriggers, rig: &Rig) {
    for (controller, event) in controllers.iter_mut().zip(pending) {
        if let Some((clip, tick)) = event {
            controller.fire(clip, *tick, rig);
        }
    }
}

/// Evaluate the animated mouth using current time, transform and pending triggers.
pub(crate) fn fire_origin(world: World<'_>, mob: Entity<'_>) -> Option<Vec3> {
    bone_origin(world, mob, "fireBone")
}

pub(crate) fn bone_origin(world: World<'_>, mob: Entity<'_>, bone: &str) -> Option<Vec3> {
    let view = mob.view()?;
    let now = crate::visuals::display_tick(world);
    let mounted = !crate::MOBS.get()?.passengers(mob).is_empty();
    let wet = matches!(
        world
            .fluid_id(crate::flight::cell(view.position))
            .as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    );
    let state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    let key = (world.id(), mob.id());
    let entry = state.clips.get(&key)?;
    if now.saturating_sub(entry.seen) > 2 {
        return None;
    }
    let rig = state.rig.as_ref()?;
    let mut controllers = entry.controllers;
    if let Some(pending) = state.pending_triggers.get(&key) {
        apply_triggers(&mut controllers, pending, rig);
    }
    let transforms = rig.pose_transforms(
        (entry.base.0, now.saturating_sub(entry.base.1) as f64 / 20.0),
        std::array::from_fn(|i| controllers[i].sample(now, rig)),
        view,
        &entry.steering,
        mounted,
        wet,
    )?;
    let &i = rig.indices.get(bone)?;
    let mouth = transforms[i].point(rig.bones[i].pivot);
    Some(std::array::from_fn(|i| view.position[i] + mouth[i]))
}

// RideableFlyingDragon.getAltitudeAboveCollisionTerrain: inspect the footprint,
// not the heightmap column (which may contain a roof above the dragon).
pub(crate) fn landing_altitude(world: World<'_>, mob: Entity<'_>, view: EntityView) -> f64 {
    landing_altitude_with_depth(world, mob, view, 24)
}

pub(crate) fn volitans_landing_altitude(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
) -> f64 {
    landing_altitude_with_depth(world, mob, view, 16)
}

pub(crate) fn ignivorus_landing_altitude(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
) -> f64 {
    landing_altitude_with_depth(world, mob, view, 10)
}

fn landing_altitude_with_depth(
    world: World<'_>,
    mob: Entity<'_>,
    view: EntityView,
    depth: i32,
) -> f64 {
    let Some(body) = mob.body() else {
        return f64::INFINITY;
    };
    let mut altitude = f64::INFINITY;
    for x in [view.position[0], body.min[0] + 0.25, body.max[0] - 0.25] {
        for z in [view.position[2], body.min[2] + 0.25, body.max[2] - 0.25] {
            let start = body.min[1].floor() as i32;
            for y in (start.saturating_sub(depth)..=start).rev() {
                let pos = crate::flight::cell([x, f64::from(y), z]);
                if world
                    .fluid_id(pos)
                    .is_some_and(|id| id != "minecraft:empty")
                {
                    return f64::INFINITY;
                }
                if let Some(shapes) = world.collision_shape(pos)
                    && let Some(top) = shapes.iter().map(|b| b.max[1]).reduce(f64::max)
                {
                    altitude = altitude.min(body.min[1] - (f64::from(y) + top));
                    break;
                }
            }
        }
    }
    altitude.max(0.0)
}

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
    let passengers = mobs.passengers(mob);
    let mounted = !passengers.is_empty();
    let (locked, up, down, sprint, _) = crate::combat_ignivorus::rider_movement(mob, false);
    let rider = passengers.first().and_then(|id| {
        crate::ENTITIES.get()?.with_entity(world, *id, |rider| {
            let input = rider.body()?.input;
            let keys = mobs.player_input(rider).unwrap_or_default();
            let near_terrain =
                !view.on_ground && ignivorus_landing_altitude(world, mob, view) <= 4.0;
            Some(RiderPitch {
                pitch: f64::from(rider.view()?.pitch),
                moving: input[0].abs() > 0.01 || input[2].abs() > 0.01,
                forward: input[2] > 0.01,
                up: up || keys & moddedmc_api::mobs::PLAYER_INPUT_JUMP != 0,
                down,
                sprint: sprint || keys & moddedmc_api::mobs::PLAYER_INPUT_SPRINT != 0,
                near_terrain,
                key_pitch: crate::combat_ignivorus::rider_key_pitch(mob),
            })
        })?
    });
    let wet = matches!(
        world
            .fluid_id(crate::flight::cell(view.position))
            .as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    );
    let flight = crate::combat_ignivorus::collision_flight(mob);
    let (base, action, phase_two) = crate::combat_ignivorus::collision_clips(
        world,
        mob,
        view,
        wet,
        clip,
        rider.as_ref().map(|r| (r.moving, r.sprint)),
        flight,
    );
    let aim = crate::combat_ignivorus::collision_breath_aim(world, mob, view);
    state
        .clips
        .retain(|(w, _), entry| *w != id || now.saturating_sub(entry.seen) < 100);
    state.pending_triggers.retain(|(w, _), pending| {
        *w != id
            || pending
                .iter()
                .flatten()
                .any(|(_, tick)| now.saturating_sub(*tick) < 100)
    });
    let pending = state.pending_triggers.remove(&(id, mob.id()));
    let rest = crate::roost::sleep_clip(mob.id());
    let bulldoze = matches!(base, "bulldozing" | "bulldozer_idle");
    let State { clips, rig, .. } = &mut *state;
    let entry = clips
        .entry((id, mob.id()))
        .or_insert_with(|| ControllerState {
            base: (base, now),
            controllers: std::array::from_fn(|_| Trigger::default()),
            bulldoze,
            aerial: false,
            taking_off: false,
            mouth: None,
            seen: now,
            steering: Steering {
                aerial: flight.aerial && !wet,
                yaw: f64::from(view.body_yaw),
                flight_yaw: f64::from(view.yaw),
                position: view.position,
                ..Steering::default()
            },
        });
    let mut selected = [None; 5];
    if let Some(action) = action {
        selected[action_controller(action)] = Some(action);
    }
    if let Some(rest) =
        rest.filter(|s| matches!(*s, "sit_down" | "sit_up" | "fall_asleep" | "wake_up"))
    {
        selected[0] = selected[0].or(Some(rest));
    }
    if selected[0].is_none() && entry.bulldoze != bulldoze {
        selected[0] = Some(if bulldoze {
            "bulldozer_enter"
        } else {
            "bulldozer_exit"
        });
    }
    if entry.aerial && !flight.aerial && view.on_ground && !wet && base != "ignivorus_leap" {
        selected[0] = selected[0].or(Some(if phase_two { "phase2_landed" } else { "landed" }));
    }
    if flight.takeoff && !entry.taking_off {
        selected[1] = selected[1].or(Some(if phase_two {
            "phase2_takeoff"
        } else {
            "takeoff"
        }));
    }
    if selected[2].is_none()
        && matches!(
            entry.controllers[2].observed,
            Some("fire_breathing" | "fire_breath_start")
        )
    {
        selected[2] = Some("fire_breath_stop");
    }
    entry.bulldoze = bulldoze;
    entry.aerial = flight.aerial;
    entry.taking_off = flight.takeoff;
    if matches!(base, "stunned" | "die") || now < entry.seen {
        entry.controllers = std::array::from_fn(|_| Trigger::default());
    } else {
        for (i, (controller, clip)) in entry.controllers.iter_mut().zip(selected).enumerate() {
            // Fireball events own the fast-action clock. Sampling only keeps
            // charge liveness current so the rig can expire an interrupted charge.
            // Interaction events use triggerHitboxAnimation in the release.
            // Generic hurt and hunting animations are visual-only.
            if i != 4 {
                controller.observe(clip, now, if i == 3 { None } else { rig.as_ref() });
            }
        }
        if let Some(pending) = pending
            && let Some(rig) = rig.as_ref()
        {
            apply_triggers(&mut entry.controllers, &pending, rig);
        }
    }
    if now != entry.seen {
        entry.steering.tick(
            view,
            mounted,
            wet,
            flight.aerial,
            aim,
            rider,
            flight.landing,
            locked || matches!(base, "stunned" | "sit" | "die"),
            mobs.movement_collided(mob).unwrap_or(false),
            base,
            mob.attribute_value("minecraft:flying_speed")
                .unwrap_or(0.35),
        );
    }
    entry.steering.barrel_roll = crate::rider_flight::roll(mob.id(), moddedmc_api::tick_count());
    let base = if entry.steering.blend_active {
        entry.steering.effort.clip(entry.steering.dive)
    } else {
        base
    };
    if entry.base.0 != base || now < entry.seen {
        entry.base = (base, now);
    }
    entry.seen = now;
    let age = |start| now.saturating_sub(start) as f64 / 20.0;
    let evaluated = rig.as_ref().and_then(|rig| {
        rig.bounds(
            (entry.base.0, age(entry.base.1)),
            std::array::from_fn(|i| entry.controllers[i].sample(now, rig)),
            view,
            &entry.steering,
            mounted,
            wet,
        )
    });
    entry.mouth = evaluated.as_ref().and_then(|(_, mouth)| *mouth);
    let bounds = evaluated.map(|(bounds, _)| bounds);
    drop(state);
    if !mobs.set_multipart_regions(mob, bounds.as_deref().unwrap_or(&[])) {
        mobs.set_multipart_regions(mob, &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopping_a_clip_keeps_a_later_trigger_on_the_same_controller() {
        let mut flight = Trigger {
            observed: Some("skyfall_air"),
            active: Some(("skyfall_air", 12)),
        };
        flight.stop("takeoff");
        assert_eq!(flight.active, Some(("skyfall_air", 12)));
        flight.stop("skyfall_air");
        assert_eq!(flight.active, None);
        assert_eq!(flight.observed, None);
    }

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

    #[test]
    fn action_preserves_unkeyed_movement_channels() {
        let geo = serde_json::json!({"minecraft:geometry": [{"bones": []}]});
        // A tiny synthetic rig isolates the override operation without release assets.
        let mut rig = Rig {
            bones: vec![Bone {
                parent: None,
                pivot: ZERO,
                rotation: [5.0, 0.0, 0.0],
                corners: vec![],
            }],
            indices: HashMap::new(),
            regions: vec![],
            clips: HashMap::new(),
        };
        assert!(Rig::parse(&geo, &serde_json::json!({"animations": {}})).is_none());
        for (name, component, value) in [("base", 1, [1, 2, 3]), ("action", 0, [10, 20, 30])] {
            rig.clips.insert(
                name.into(),
                Clip {
                    length: 1.0,
                    looping: false,
                    hold: false,
                    channels: vec![Channel {
                        bone: 0,
                        component,
                        track: Track::parse(&serde_json::json!(value)).unwrap(),
                    }],
                },
            );
        }
        let mut pose = [[rig.bones[0].rotation, ZERO, ONE]];
        rig.animate(&mut pose, "base", 0.5).unwrap();
        rig.animate(&mut pose, "action", 0.5).unwrap();
        assert_eq!(pose[0], [[15.0, 20.0, 30.0], [1.0, 2.0, 3.0], ONE]);
    }
}
