use pumpkin_data::{packet::CURRENT_MC_VERSION, particle::Particle};
use pumpkin_protocol::{
    codec::item_stack_seralizer::ItemStackSerializer, ser::NetworkReadExt as _,
};

const MAX_PACKETS: usize = 4096;

#[derive(Default)]
pub struct Observations {
    active: bool,
    packets: Vec<Observation>,
    failed: bool,
}

struct Observation {
    id: i32,
    position: [f64; 3],
    offset: [f64; 3],
    speed: [f64; 3],
    count: i32,
}

impl Observations {
    pub fn clear(&mut self) {
        self.active = true;
        self.packets.clear();
        self.failed = false;
    }

    pub fn observe(&mut self, payload: &[u8]) {
        if !self.active {
            return;
        }
        if self.packets.len() < MAX_PACKETS
            && let Some(packet) = decode(payload)
        {
            self.packets.push(packet);
        } else {
            self.failed = true;
        }
    }

    pub fn check(&self, input: &str) -> Result<usize, String> {
        if !self.active || self.failed {
            return Err("particle window not started, malformed, ambiguous or full".into());
        }
        let words = input.split_whitespace().collect::<Vec<_>>();
        let [
            id,
            "near",
            x,
            y,
            z,
            "within",
            radius,
            "count",
            count,
            rest @ ..,
        ] = words.as_slice()
        else {
            return Err("expected particle ID near x y z within radius count n".into());
        };
        let id = particle_id(id).ok_or("invalid particle ID")?;
        let position = vector([x, y, z]).ok_or("invalid particle position")?;
        let radius = tolerance(radius).ok_or("invalid particle radius")?;
        let count = count
            .parse::<i32>()
            .ok()
            .filter(|n| *n >= 0)
            .ok_or("invalid particle count")?;
        let (motion, rest) = match rest {
            ["offset", x, y, z, "speed", a, b, c, "within", d, rest @ ..] => {
                let offset = vector([x, y, z]).ok_or("invalid particle offset")?;
                let speed = vector([a, b, c]).ok_or("invalid particle speed")?;
                let d = tolerance(d).ok_or("invalid particle motion tolerance")?;
                (Some((offset, speed, d)), rest)
            }
            _ => (None, rest),
        };
        let expected = match rest {
            [] => None,
            ["packets", n] => Some(n.parse::<usize>().map_err(|_| "invalid packet count")?),
            _ => return Err("invalid particle assertion suffix".into()),
        };
        let actual = self
            .packets
            .iter()
            .filter(|packet| {
                packet.id == id
                    && packet.count == count
                    && distance(packet.position, position) <= radius
                    && motion.is_none_or(|(offset, speed, d)| {
                        distance(packet.offset, offset) <= d && distance(packet.speed, speed) <= d
                    })
            })
            .count();
        if expected.map_or(actual > 0, |n| actual == n) {
            Ok(actual)
        } else {
            Err(format!(
                "particle {id} count {count}: expected {expected:?} matching packets (None means at least one), got {actual}"
            ))
        }
    }
}

fn particle_id(name: &str) -> Option<i32> {
    name.parse::<i32>().ok().filter(|n| *n >= 0).or_else(|| {
        Particle::from_name(name.strip_prefix("minecraft:").unwrap_or(name))
            .map(|particle| particle as i32)
    })
}

fn tolerance(value: &str) -> Option<f64> {
    value
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && *n >= 0.0)
}

fn vector(words: [&str; 3]) -> Option<[f64; 3]> {
    let values = [
        words[0].parse().ok()?,
        words[1].parse().ok()?,
        words[2].parse().ok()?,
    ];
    values.iter().all(|n: &f64| n.is_finite()).then_some(values)
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2])
}

fn decode(mut body: &[u8]) -> Option<Observation> {
    let id = body.get_var_int().ok()?.0;
    match Particle::from_id(u16::try_from(id).ok()?)? {
        Particle::Block
        | Particle::BlockMarker
        | Particle::FallingDust
        | Particle::DustPillar
        | Particle::BlockCrumble => {
            body.get_var_int().ok()?;
        }
        Particle::Dust => body = body.get(8..)?,
        Particle::Item => {
            // Templates may carry components; do not assume a fixed item payload length.
            ItemStackSerializer::read_template_with_version(&mut body, &CURRENT_MC_VERSION).ok()?;
        }
        Particle::Geyser
        | Particle::GeyserBase
        | Particle::GeyserPoof
        | Particle::GeyserPlume
        | Particle::DragonBreath
        | Particle::DustColorTransition
        | Particle::Effect
        | Particle::EntityEffect
        | Particle::TintedLeaves
        | Particle::SculkCharge
        | Particle::Flash
        | Particle::InstantEffect
        | Particle::Vibration
        | Particle::Trail
        | Particle::Shriek => {
            // Other options are opaque. Accept only an unambiguous suffix:
            // two flags, 3 doubles, 6 floats, count VarInt, randomization enum.
            let mut candidates = (1..=5).filter_map(|width| {
                let start = body.len().checked_sub(51 + width)?;
                decode_tail(id, body.get(start..)?)
            });
            let packet = candidates.next()?;
            return candidates.next().is_none().then_some(packet);
        }
        _ => {}
    }
    decode_tail(id, body)
}

fn decode_tail(id: i32, mut body: &[u8]) -> Option<Observation> {
    if body.get_u8().ok()? > 1 || body.get_u8().ok()? > 1 {
        return None;
    }
    let position = [
        body.get_f64_be().ok()?,
        body.get_f64_be().ok()?,
        body.get_f64_be().ok()?,
    ];
    let offset = read_float_vector(&mut body)?;
    let speed = read_float_vector(&mut body)?;
    let count = body.get_var_int().ok()?.0;
    // 26.3 randomization type is a small VarInt enum.
    let randomization = body.get_u8().ok()?;
    (body.is_empty() && count >= 0 && randomization < 128 && position.iter().all(|n| n.is_finite()))
        .then_some(Observation {
            id,
            position,
            offset,
            speed,
            count,
        })
}

fn read_float_vector(body: &mut &[u8]) -> Option<[f64; 3]> {
    let values = [
        f64::from(body.get_f32_be().ok()?),
        f64::from(body.get_f32_be().ok()?),
        f64::from(body.get_f32_be().ok()?),
    ];
    values.iter().all(|n| n.is_finite()).then_some(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_protocol::{ClientPacket, VarInt, java::client::play::CParticle};
    use pumpkin_util::math::vector3::Vector3;

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn observes_wire_particles_only_in_the_current_window() {
        let packet = CParticle::new(
            false,
            false,
            Vector3::new(1.0, 2.0, 3.0),
            Vector3::new(0.25, 0.5, 0.75),
            0.125,
            130,
            VarInt(Particle::Flame as i32),
            &[],
        );
        let mut bytes = Vec::new();
        packet
            .write_packet_data(&mut bytes, &CURRENT_MC_VERSION)
            .unwrap();
        let mut observations = Observations::default();
        observations.observe(&bytes);
        observations.clear();
        let assertion = "minecraft:flame near 1 2 3.01 within 0.02 count 130 offset 0.25 0.5 0.75 speed 0.125 0.125 0.125 within 0.001";
        assert!(observations.check(assertion).is_err());
        observations.observe(&bytes);
        assert_eq!(observations.check(assertion).unwrap(), 1);
        assert!(
            observations
                .check("smoke near 1 2 3 within 1 count 130")
                .is_err()
        );
        assert!(
            observations
                .check("flame near 1 2 4 within 0.5 count 130")
                .is_err()
        );
        assert!(
            observations
                .check("flame near 1 2 3 within 1 count 20")
                .is_err()
        );
        observations.clear();
        assert_eq!(
            observations
                .check(&format!("{assertion} packets 0"))
                .unwrap(),
            0
        );
    }
}
