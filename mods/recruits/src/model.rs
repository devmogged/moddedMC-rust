//! Portable native state for the pinned Recruits 1.15.2 actor taxonomy.
//! State persists per individual mob through the host's native mob ledger.
//! All fixed numeric fields are bounded on load, fail-closed on corruption,
//! and immune to duplicated order packets and client-generated NBT payloads.

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum Class {
    Recruit,
    Shieldman,
    Bowman,
    Crossbowman,
    Horseman,
    Nomad,
    Messenger,
    Scout,
    PatrolLeader,
    Captain,
    Noble,
    SiegeEngineer,
}

pub const CLASSES: [Class; 12] = [
    Class::Recruit,
    Class::Shieldman,
    Class::Bowman,
    Class::Crossbowman,
    Class::Horseman,
    Class::Nomad,
    Class::Messenger,
    Class::Scout,
    Class::PatrolLeader,
    Class::Captain,
    Class::Noble,
    Class::SiegeEngineer,
];

#[derive(Clone, Copy, Debug)]
pub struct Profile {
    pub class: Class,
    pub id: &'static str,
    pub worksite: Option<&'static str>,
    pub carrier: &'static str,
    pub hire_cost: u16,
    pub health: f64,
    pub damage: f32,
    pub speed: f64,
    pub follow_range: f64,
}

impl Class {
    pub const fn profile(self) -> Profile {
        match self {
            Self::Recruit => Profile {
                class: self,
                id: "recruits:recruit",
                worksite: Some("recruits:recruit_block"),
                carrier: "minecraft:villager",
                hire_cost: 4,
                health: 20.0,
                damage: 0.5,
                speed: 0.30,
                follow_range: 32.0,
            },
            Self::Shieldman => Profile {
                class: self,
                id: "recruits:recruit_shieldman",
                worksite: Some("recruits:recruit_shield_block"),
                carrier: "minecraft:villager",
                hire_cost: 10,
                health: 25.0,
                damage: 1.0,
                speed: 0.25,
                follow_range: 32.0,
            },
            Self::Bowman => Profile {
                class: self,
                id: "recruits:bowman",
                worksite: Some("recruits:bowman_block"),
                carrier: "minecraft:villager",
                hire_cost: 6,
                health: 20.0,
                damage: 0.5,
                speed: 0.31,
                follow_range: 64.0,
            },
            Self::Crossbowman => Profile {
                class: self,
                id: "recruits:crossbowman",
                worksite: Some("recruits:crossbowman_block"),
                carrier: "minecraft:villager",
                hire_cost: 8,
                health: 20.0,
                damage: 1.5,
                speed: 0.30,
                follow_range: 64.0,
            },
            Self::Horseman => Profile {
                class: self,
                id: "recruits:horseman",
                worksite: Some("recruits:horseman_block"),
                carrier: "minecraft:villager",
                hire_cost: 20,
                health: 20.0,
                damage: 1.0,
                speed: 0.35,
                follow_range: 64.0,
            },
            Self::Nomad => Profile {
                class: self,
                id: "recruits:nomad",
                worksite: Some("recruits:nomad_block"),
                carrier: "minecraft:villager",
                hire_cost: 19,
                health: 20.0,
                damage: 0.5,
                speed: 0.32,
                follow_range: 64.0,
            },
            Self::Messenger => Profile {
                class: self,
                id: "recruits:messenger",
                worksite: None,
                carrier: "minecraft:villager",
                hire_cost: 4,
                health: 20.0,
                damage: 0.5,
                speed: 0.30,
                follow_range: 32.0,
            },
            Self::Scout => Profile {
                class: self,
                id: "recruits:scout",
                worksite: None,
                carrier: "minecraft:villager",
                hire_cost: 6,
                health: 20.0,
                damage: 0.5,
                speed: 0.30,
                follow_range: 128.0,
            },
            Self::PatrolLeader => Profile {
                class: self,
                id: "recruits:patrol_leader",
                worksite: None,
                carrier: "minecraft:villager",
                hire_cost: 12,
                health: 20.0,
                damage: 0.5,
                speed: 0.30,
                follow_range: 128.0,
            },
            Self::Captain => Profile {
                class: self,
                id: "recruits:captain",
                worksite: None,
                carrier: "minecraft:villager",
                hire_cost: 24,
                health: 20.0,
                damage: 0.5,
                speed: 0.30,
                follow_range: 128.0,
            },
            Self::Noble => Profile {
                class: self,
                id: "recruits:villager_noble",
                worksite: None,
                carrier: "minecraft:villager",
                hire_cost: 24,
                health: 50.0,
                damage: 0.5,
                speed: 0.30,
                follow_range: 32.0,
            },
            Self::SiegeEngineer => Profile {
                class: self,
                id: "recruits:siege_engineer",
                worksite: None,
                carrier: "minecraft:villager",
                hire_cost: 15,
                health: 20.0,
                damage: 0.5,
                speed: 0.30,
                follow_range: 128.0,
            },
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        CLASSES.into_iter().find(|kind| kind.profile().id == id)
    }

    pub fn from_worksite(id: &str) -> Option<Self> {
        CLASSES
            .into_iter()
            .find(|kind| kind.profile().worksite == Some(id))
    }

    pub fn serialized(self) -> u8 {
        CLASSES.iter().position(|class| *class == self).unwrap() as u8
    }
    pub fn deserialize(index: u8) -> Option<Self> {
        CLASSES.get(usize::from(index)).copied()
    }
}

/// Upstream AggroState: 0 neutral, 1 aggressive, 2 raid, 3 passive.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Aggression {
    Neutral,
    Aggressive,
    Raid,
    Passive,
}

impl Aggression {
    pub fn encode(self) -> u8 {
        match self {
            Self::Neutral => 0,
            Self::Aggressive => 1,
            Self::Raid => 2,
            Self::Passive => 3,
        }
    }
    pub fn decode(raw: u8) -> Option<Self> {
        Some(match raw {
            0 => Self::Neutral,
            1 => Self::Aggressive,
            2 => Self::Raid,
            3 => Self::Passive,
            _ => return None,
        })
    }
    pub fn cycle(self) -> Self {
        match self {
            Self::Neutral => Self::Aggressive,
            Self::Aggressive => Self::Raid,
            Self::Raid => Self::Passive,
            Self::Passive => Self::Neutral,
        }
    }
}

/// Upstream FollowState, including its special hold-my-position and protect options.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Order {
    Wander,
    Follow,
    Hold,
    Return,
    HoldHere,
    Protect,
    Work,
}

impl Order {
    pub fn encode(self) -> u8 {
        match self {
            Self::Wander => 0,
            Self::Follow => 1,
            Self::Hold => 2,
            Self::Return => 3,
            Self::HoldHere => 4,
            Self::Protect => 5,
            Self::Work => 6,
        }
    }
    pub fn decode(raw: u8) -> Option<Self> {
        Some(match raw {
            0 => Self::Wander,
            1 => Self::Follow,
            2 => Self::Hold,
            3 => Self::Return,
            4 => Self::HoldHere,
            5 => Self::Protect,
            6 => Self::Work,
            _ => return None,
        })
    }
    pub fn cycle(self) -> Self {
        match self {
            Self::Wander => Self::Follow,
            Self::Follow => Self::HoldHere,
            Self::HoldHere => Self::Wander,
            _ => Self::Follow,
        }
    }
}

const EQUIPMENT_SLOTS: usize = 6;
pub(crate) const MAX_EQUIPMENT_ITEM_BYTES: usize = 512;

fn stack(id: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&std::collections::HashMap::from([
        ("id".to_owned(), fastnbt::Value::String(id.to_owned())),
        ("count".to_owned(), fastnbt::Value::Int(1)),
    ]))
    .ok()
}

fn item_id(stack: &[u8]) -> Option<String> {
    let fields: std::collections::HashMap<String, fastnbt::Value> =
        fastnbt::from_bytes(stack).ok()?;
    match fields.get("id") {
        Some(fastnbt::Value::String(id)) => Some(id.clone()),
        _ => None,
    }
}

// Sixtieths represent the source's per-second drain, melee fractions and
// common food saturation without accumulating floating-point drift.
pub const NEED_SCALE: u16 = 60;
const MAX_NEED: u16 = 100 * NEED_SCALE;

#[derive(Clone, Copy)]
pub struct Food {
    nutrition: i32,
    saturation: f32,
}

impl Food {
    /// The host's effective FOOD component, wrapped in a named-root compound.
    pub fn from_component(bytes: &[u8]) -> Option<Self> {
        use fastnbt::Value;
        let root: std::collections::HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
        let Some(Value::Compound(value)) = root.get("value") else {
            return None;
        };
        let (Some(Value::Int(nutrition)), Some(Value::Float(saturation))) =
            (value.get("nutrition"), value.get("saturation"))
        else {
            return None;
        };
        (*nutrition >= 0 && saturation.is_finite() && *saturation >= 0.0).then_some(Self {
            nutrition: *nutrition,
            saturation: *saturation,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recruit {
    pub class: Class,
    pub owner: Option<[u8; 16]>,
    pub group: Option<[u8; 16]>,
    pub order: Order,
    pub aggression: Aggression,
    pub anchor: [f64; 3],
    pub xp: u32,
    pub level: u16,
    pub kills: u32,
    /// Hunger and morale in sixtieths of a point (0..=6000).
    pub hunger: u16,
    pub morale: u16,
    pub cost: u16,
    pub upkeep_ticks: u32,
    pub color: u8,
    /// Main hand, offhand, feet, legs, chest and head, matching the source inventory.
    pub equipment: [Option<Vec<u8>>; EQUIPMENT_SLOTS],
    /// Entire original villager snapshot preserved for lossless dismissal.
    pub original_villager: Option<Vec<u8>>,
}

impl Recruit {
    /// Preserve the original soldier record when changing to a companion.
    pub fn promoted(&self, owner: [u8; 16], job: Class) -> Option<Self> {
        let minimum = match job {
            Class::Messenger | Class::Scout => 3,
            Class::PatrolLeader => 5,
            _ => return None,
        };
        if self.owner != Some(owner)
            || self.class.profile().worksite.is_none()
            || self.level < minimum
        {
            return None;
        }
        let mut next = self.clone();
        next.class = job;
        next.add_morale(20);
        Some(next)
    }

    pub fn new(class: Class, anchor: [f64; 3]) -> Self {
        let mut equipment = [None, None, None, None, None, None];
        let seed = anchor[0].to_bits() ^ anchor[2].to_bits();
        let (main_hand, off_hand) = match class {
            Class::Recruit => (
                Some(if seed & 1 == 0 {
                    "minecraft:wooden_sword"
                } else {
                    "minecraft:stone_sword"
                }),
                None,
            ),
            Class::Shieldman | Class::Horseman => {
                (Some("minecraft:stone_sword"), Some("minecraft:shield"))
            }
            Class::Bowman | Class::Nomad => (Some("minecraft:bow"), None),
            Class::Crossbowman => (Some("minecraft:crossbow"), None),
            _ => (None, None),
        };
        equipment[0] = main_hand.and_then(stack);
        equipment[1] = off_hand.and_then(stack);
        Self {
            class,
            owner: None,
            group: None,
            order: Order::Wander,
            aggression: Aggression::Neutral,
            anchor,
            xp: 0,
            level: 1,
            kills: 0,
            hunger: MAX_NEED,
            morale: MAX_NEED,
            cost: class.profile().hire_cost,
            upkeep_ticks: 0,
            color: 0,
            equipment,
            original_villager: None,
        }
    }

    pub fn weapon_damage_bonus(&self) -> f32 {
        let Some(id) = self.equipment[0].as_deref().and_then(item_id) else {
            return 0.0;
        };
        if id.ends_with("_sword") {
            if id.contains("netherite") {
                7.0
            } else if id.contains("diamond") {
                6.0
            } else if id.contains("iron") {
                5.0
            } else if id.contains("stone") {
                4.0
            } else {
                3.0
            }
        } else if id.ends_with("_axe") {
            if id.contains("netherite") || id.contains("iron") {
                9.0
            } else if id.contains("stone") {
                8.0
            } else {
                6.0
            }
        } else if id == "minecraft:bow" {
            4.0
        } else if id == "minecraft:crossbow" {
            5.0
        } else if id == "minecraft:trident" {
            8.0
        } else if id == "minecraft:mace" {
            6.0
        } else {
            0.0
        }
    }

    pub fn melee_weapon_bonus(&self) -> f32 {
        match self.equipment[0].as_deref().and_then(item_id).as_deref() {
            Some("minecraft:bow" | "minecraft:crossbow") => 0.0,
            _ => self.weapon_damage_bonus(),
        }
    }

    pub fn is_ranged_weapon(&self) -> bool {
        self.equipment[0]
            .as_deref()
            .and_then(item_id)
            .is_some_and(|id| match self.class {
                Class::Bowman | Class::Nomad => id == "minecraft:bow",
                Class::Crossbowman => id == "minecraft:crossbow",
                _ => false,
            })
    }

    /// Vanilla weapon subset of the release's class-specific canHoldItem
    /// methods. Allow a crossbowman to hold a bow, but it cannot fire it.
    pub fn can_hold_mainhand(&self, id: &str) -> bool {
        let bow = id == "minecraft:bow";
        let crossbow = id == "minecraft:crossbow";
        let sword = id.ends_with("_sword");
        let shield = id == "minecraft:shield";
        match self.class {
            Class::Bowman | Class::Nomad => !(sword || shield || crossbow),
            Class::Crossbowman => !(sword || shield),
            Class::Messenger | Class::Scout => !crossbow,
            _ => !(bow || crossbow),
        }
    }

    /// Armor points and toughness derived from the saved vanilla armor slots.
    pub fn armor_attributes(&self) -> (f64, f64) {
        let mut armor = 0.0;
        let mut toughness = 0.0;
        for (slot, stack) in self.equipment.iter().enumerate().skip(2) {
            let Some(id) = stack.as_deref().and_then(item_id) else {
                continue;
            };
            let (piece, hardiness) = armor_piece(&id, slot);
            armor += piece;
            toughness += hardiness;
        }
        (armor, toughness)
    }

    pub fn hire(&mut self, owner: [u8; 16], at: [f64; 3]) -> bool {
        if self.owner.is_some() || !at.iter().all(|value| value.is_finite()) {
            return false;
        }
        self.owner = Some(owner);
        self.order = Order::Hold;
        self.aggression = Aggression::Neutral;
        self.anchor = at;
        self.morale = MAX_NEED;
        self.upkeep_ticks = 0;
        true
    }

    pub fn cycle_order(&mut self, at: [f64; 3]) {
        self.set_order(self.order.cycle(), at);
    }

    /// Follow state 2 captures the recruit's position only on entry.
    /// State 4 explicitly replaces the anchor with the owner's position.
    /// Returning to a saved position must never overwrite that anchor.
    pub fn set_order(&mut self, order: Order, at: [f64; 3]) {
        if (order == Order::HoldHere || (order == Order::Hold && self.order != order))
            && at.iter().all(|x| x.is_finite())
        {
            self.anchor = at;
        }
        self.order = order;
    }

    /// The release checks once per XP event and discards overflow, including
    /// at the maximum level. Return whether its ten-point heal is due.
    fn add_combat_xp(&mut self, amount: u32) -> bool {
        self.xp = self.xp.saturating_add(amount);
        if self.xp < 250 {
            return false;
        }
        self.xp = 0;
        self.level = self.level.saturating_add(1).min(20);
        self.add_morale(5);
        true
    }

    pub fn reward_hit(&mut self, ranged: bool) -> bool {
        let healed = self.add_combat_xp(if ranged { 2 } else { 1 });
        if !ranged {
            self.hunger = self.hunger.saturating_sub(NEED_SCALE / 10);
            self.morale = (self.morale + NEED_SCALE / 4).min(MAX_NEED);
        }
        healed
    }

    pub fn reward_kill(&mut self, kind: &str) -> bool {
        self.kills = self.kills.saturating_add(1);
        // Only target classes currently admitted by can_attack are rewarded
        // here. Player, villager and golem kills require host permissions.
        let (xp, morale) = match kind.strip_prefix("minecraft:").unwrap_or(kind) {
            "pillager" | "vindicator" | "evoker" | "ravager" | "witch" | "illusioner" => (10, 3),
            "wither" => (104, 10),
            "ender_dragon" => (1004, 50),
            _ => (5, 1),
        };
        self.add_morale(morale);
        self.add_combat_xp(xp)
    }

    pub fn add_morale(&mut self, points: u16) {
        self.morale = self
            .morale
            .saturating_add(points.saturating_mul(NEED_SCALE))
            .min(MAX_NEED);
    }

    pub fn can_regenerate(&self) -> bool {
        self.hunger >= 70 * NEED_SCALE
    }

    /// Source needsToEat eligibility for the stock-client immediate feeding
    /// shortcut. The Java inventory and eating animation are separate.
    pub fn needs_to_eat(&self, health: f32, maximum: f32, fighting: bool) -> bool {
        health.is_finite()
            && maximum.is_finite()
            && health > 0.0
            && maximum > 0.0
            && (self.hunger <= 50 * NEED_SCALE
                || (!fighting
                    && ((self.owner.is_some()
                        && self.hunger <= 70 * NEED_SCALE
                        && health < maximum)
                        || health <= maximum * 0.30)))
    }

    /// Apply the source eating effects; return the amount to heal.
    pub fn eat(&mut self, food: Food) -> f32 {
        if self.hunger < 90 * NEED_SCALE {
            let gain = (f64::from(food.nutrition) * 5.0 + f64::from(food.saturation))
                * f64::from(NEED_SCALE);
            self.hunger = (f64::from(self.hunger) + gain)
                .round()
                .min(f64::from(MAX_NEED)) as u16;
        }
        self.morale = (self.morale + 5 * NEED_SCALE / 2).min(MAX_NEED);
        food.saturation
    }

    /// Advance one loaded 20-tick hunger interval, and morale on every
    /// sixtieth interval. No catch-up for unloaded soldiers. The default
    /// source configuration disables starvation damage.
    pub fn needs_tick(&mut self, update_morale: bool, healthy: bool) -> bool {
        if self.class == Class::Noble {
            return false;
        }
        let previous = (self.hunger, self.morale, self.upkeep_ticks);
        // RecruitEatGoal updates morale before hunger. All three conditions
        // in AbstractRecruitEntity.updateMorale use the original morale.
        if update_morale {
            let morale = i32::from(self.morale);
            let scale = i32::from(NEED_SCALE);
            let mut change = 0;
            if self.owner.is_some() {
                if self.hunger <= NEED_SCALE && morale > 0 {
                    change -= 2 * scale;
                }
                if self.hunger < 90 * NEED_SCALE && morale > 35 * scale {
                    change -= scale;
                }
            }
            if (self.hunger >= 90 * NEED_SCALE || healthy) && morale < 65 * scale {
                change += 2 * scale;
            }
            self.morale = (morale + change).clamp(0, i32::from(MAX_NEED)) as u16;
        }
        self.hunger = self
            .hunger
            .saturating_sub(if self.order == Order::Hold { 1 } else { 2 });
        self.upkeep_ticks = self.upkeep_ticks.saturating_add(20);
        previous != (self.hunger, self.morale, self.upkeep_ticks)
    }

    pub fn attack_multiplier(&self) -> f32 {
        if self.morale < 20 * NEED_SCALE {
            0.5
        } else if self.morale < 40 * NEED_SCALE {
            0.8
        } else if self.morale >= 90 * NEED_SCALE {
            1.1
        } else {
            1.0
        }
    }

    // Versioned wire record: no third-party deserializer, no unknown NBT fields
    // from player-created items. Deserialization checks the entire length.
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(
            85 + 12
                + 2
                + self.original_villager.as_ref().map_or(0, Vec::len)
                + self.equipment.iter().flatten().map(Vec::len).sum::<usize>(),
        );
        bytes.extend_from_slice(b"RC");
        bytes.push(4);
        bytes.push(self.class.serialized());
        bytes.push(u8::from(self.owner.is_some()));
        bytes.extend_from_slice(&self.owner.unwrap_or([0; 16]));
        bytes.push(u8::from(self.group.is_some()));
        bytes.extend_from_slice(&self.group.unwrap_or([0; 16]));
        bytes.push(self.order.encode());
        bytes.push(self.aggression.encode());
        for n in self.anchor {
            bytes.extend_from_slice(&n.to_le_bytes());
        }
        bytes.extend_from_slice(&self.xp.to_le_bytes());
        bytes.extend_from_slice(&self.level.to_le_bytes());
        bytes.extend_from_slice(&self.kills.to_le_bytes());
        bytes.push((self.hunger / NEED_SCALE) as u8);
        bytes.push((self.morale / NEED_SCALE) as u8);
        bytes.extend_from_slice(&self.cost.to_le_bytes());
        bytes.extend_from_slice(&self.upkeep_ticks.to_le_bytes());
        bytes.push(self.color);
        let snapshot = self.original_villager.as_deref().unwrap_or_default();
        bytes.extend_from_slice(&(snapshot.len() as u16).to_le_bytes());
        bytes.extend_from_slice(snapshot);
        for item in &self.equipment {
            let item = item
                .as_deref()
                .filter(|item| item.len() <= MAX_EQUIPMENT_ITEM_BYTES)
                .unwrap_or_default();
            bytes.extend_from_slice(&(item.len() as u16).to_le_bytes());
            bytes.extend_from_slice(item);
        }
        bytes.push((self.hunger % NEED_SCALE) as u8);
        bytes.push((self.morale % NEED_SCALE) as u8);
        bytes
    }

    pub fn decode(raw: &[u8]) -> Option<Self> {
        if raw.len() < 85 || &raw[..2] != b"RC" || !matches!(raw[2], 2..=4) {
            return None;
        }
        let version = raw[2];
        let class = Class::deserialize(raw[3])?;
        let owner = match raw[4] {
            0 => None,
            1 => Some(raw[5..21].try_into().ok()?),
            _ => return None,
        };
        let group = match raw[21] {
            0 => None,
            1 => Some(raw[22..38].try_into().ok()?),
            _ => return None,
        };
        let order = Order::decode(raw[38])?;
        let aggression = Aggression::decode(raw[39])?;
        let mut anchor = [0.; 3];
        for (index, slot) in anchor.iter_mut().enumerate() {
            *slot = f64::from_le_bytes(raw[40 + index * 8..48 + index * 8].try_into().ok()?);
        }
        if !anchor
            .iter()
            .all(|n| n.is_finite() && n.abs() < 30_000_000.)
        {
            return None;
        }
        let xp = u32::from_le_bytes(raw[64..68].try_into().ok()?);
        let level = u16::from_le_bytes(raw[68..70].try_into().ok()?);
        let kills = u32::from_le_bytes(raw[70..74].try_into().ok()?);
        let mut hunger = u16::from(raw[74]) * NEED_SCALE;
        let mut morale = u16::from(raw[75]) * NEED_SCALE;
        let cost = u16::from_le_bytes(raw[76..78].try_into().ok()?);
        let upkeep_ticks = u32::from_le_bytes(raw[78..82].try_into().ok()?);
        let color = raw[82];
        let source_len = usize::from(u16::from_le_bytes(raw[83..85].try_into().ok()?));
        if source_len > 60_000 || raw.len() < 85 + source_len {
            return None;
        }
        let original_villager = (source_len != 0).then(|| raw[85..85 + source_len].to_vec());
        let mut equipment = [None, None, None, None, None, None];
        if version == 2 {
            if raw.len() != 85 + source_len {
                return None;
            }
        } else {
            let mut cursor = 85 + source_len;
            for slot in &mut equipment {
                let length = usize::from(u16::from_le_bytes(
                    raw.get(cursor..cursor + 2)?.try_into().ok()?,
                ));
                cursor += 2;
                if length > MAX_EQUIPMENT_ITEM_BYTES {
                    return None;
                }
                let bytes = raw.get(cursor..cursor + length)?;
                cursor += length;
                *slot = (length != 0).then(|| bytes.to_vec());
            }
            if version == 4 {
                let fractions = raw.get(cursor..cursor + 2)?;
                if fractions
                    .iter()
                    .any(|&fraction| u16::from(fraction) >= NEED_SCALE)
                {
                    return None;
                }
                hunger += u16::from(fractions[0]);
                morale += u16::from(fractions[1]);
                cursor += 2;
            }
            if cursor != raw.len() {
                return None;
            }
        }
        if level == 0
            || level > 20
            || xp > 250
            || hunger > MAX_NEED
            || morale > MAX_NEED
            || cost > 1453
        {
            return None;
        }
        Some(Self {
            class,
            owner,
            group,
            order,
            aggression,
            anchor,
            xp,
            level,
            kills,
            hunger,
            morale,
            cost,
            upkeep_ticks,
            color,
            equipment,
            original_villager,
        })
    }
}

fn armor_piece(id: &str, slot: usize) -> (f64, f64) {
    let (head, chest, legs, feet, toughness) = if id.contains("netherite") {
        (3.0, 8.0, 6.0, 3.0, 3.0)
    } else if id.contains("diamond") {
        (3.0, 8.0, 6.0, 3.0, 2.0)
    } else if id.contains("iron") {
        (2.0, 6.0, 5.0, 2.0, 0.0)
    } else if id.contains("chainmail") {
        (2.0, 5.0, 4.0, 1.0, 0.0)
    } else if id.contains("golden") {
        (2.0, 5.0, 3.0, 1.0, 0.0)
    } else if id.contains("leather") {
        (1.0, 3.0, 2.0, 1.0, 0.0)
    } else if id == "minecraft:turtle_helmet" {
        (2.0, 0.0, 0.0, 0.0, 0.0)
    } else {
        (0.0, 0.0, 0.0, 0.0, 0.0)
    };
    let points = match slot {
        2 => feet,
        3 => legs,
        4 => chest,
        5 => head,
        _ => 0.0,
    };
    (points, if points > 0.0 { toughness } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_pinned_hiring_prices_and_registered_classes() {
        assert_eq!(CLASSES.len(), 12);
        assert_eq!(Class::Recruit.profile().hire_cost, 4);
        assert_eq!(Class::Bowman.profile().hire_cost, 6);
        assert_eq!(Class::Crossbowman.profile().hire_cost, 8);
        assert_eq!(Class::Shieldman.profile().hire_cost, 10);
        assert_eq!(Class::Horseman.profile().hire_cost, 20);
        assert_eq!(Class::Nomad.profile().hire_cost, 19);
        for class in CLASSES {
            assert_eq!(Class::from_id(class.profile().id), Some(class));
            if let Some(worksite) = class.profile().worksite {
                assert_eq!(Class::from_worksite(worksite), Some(class));
            }
        }
    }

    #[test]
    fn roundtrip_every_registered_class_and_reject_corruption() {
        for class in CLASSES {
            let mut recruit = Recruit::new(class, [10.5, 72.0, -400.5]);
            assert!(recruit.hire([10; 16], [12.5, 71.0, -390.5]));
            recruit.group = Some([20; 16]);
            recruit.aggression = Aggression::Aggressive;
            recruit.order = Order::Protect;
            recruit.kills = 17;
            recruit.hunger = 40 * NEED_SCALE + 17;
            recruit.morale = 90 * NEED_SCALE + 15;
            recruit.color = 14;
            let serialized = recruit.encode();
            assert_eq!(
                serialized.len(),
                99 + recruit
                    .equipment
                    .iter()
                    .flatten()
                    .map(Vec::len)
                    .sum::<usize>()
            );
            assert_eq!(Recruit::decode(&serialized), Some(recruit.clone()));
            for offset in [0usize, 2, 3, 4, 21, 38, 39, 74, 75] {
                let mut corrupt = serialized.clone();
                corrupt[offset] = 255;
                assert!(Recruit::decode(&corrupt).is_none(), "offset {offset}");
            }
            assert!(Recruit::decode(&serialized[..84]).is_none());
            assert!(Recruit::decode(&[serialized, vec![0]].concat()).is_none());
        }
    }

    #[test]
    fn hiring_is_one_time_owner_locked_and_orders_cycle_from_source() {
        let mut unit = Recruit::new(Class::Recruit, [0., 64., 0.]);
        assert!(unit.hire([5; 16], [12., 64., 12.]));
        assert!(!unit.hire([6; 16], [0., 64., 0.]));
        assert_eq!(unit.owner, Some([5; 16]));
        assert_eq!(unit.order, Order::Hold);
        unit.cycle_order([10., 64., 10.]);
        assert_eq!(unit.order, Order::Follow);
        unit.cycle_order([7., 65., 8.]);
        assert_eq!(unit.order, Order::HoldHere);
        assert_eq!(unit.anchor, [7., 65., 8.]);
        unit.cycle_order([8., 64., 8.]);
        assert_eq!(unit.order, Order::Wander);
    }

    #[test]
    fn repeated_hold_and_return_preserve_the_saved_position() {
        let mut unit = Recruit::new(Class::Recruit, [0., 64., 0.]);
        unit.set_order(Order::Hold, [2., 64., 3.]);
        unit.set_order(Order::Hold, [10., 64., 10.]);
        assert_eq!(unit.anchor, [2., 64., 3.]);
        unit.set_order(Order::Follow, [15., 64., 15.]);
        unit.set_order(Order::Return, [15., 64., 15.]);
        assert_eq!(unit.anchor, [2., 64., 3.]);
        unit.set_order(Order::HoldHere, [8., 65., 9.]);
        assert_eq!(
            Recruit::decode(&unit.encode()).unwrap().anchor,
            [8., 65., 9.]
        );
    }

    #[test]
    fn xp_levels_up_without_overflow_or_exceeding_the_source_cap() {
        let mut unit = Recruit::new(Class::Captain, [0., 65., 0.]);
        for _ in 0..80_000 {
            unit.reward_kill("minecraft:zombie");
        }
        assert_eq!(unit.level, 20);
        assert_eq!(unit.xp, 0);
        assert_eq!(unit.kills, 80_000);
        assert!(Recruit::decode(&unit.encode()).is_some());
    }

    #[test]
    fn combat_rewards_hits_kills_and_one_level_per_source_check() {
        let mut soldier = Recruit::new(Class::Recruit, [0., 65., 0.]);
        soldier.morale = 40 * NEED_SCALE;
        assert!(!soldier.reward_hit(false));
        assert!(!soldier.reward_hit(true));
        assert_eq!((soldier.xp, soldier.kills), (3, 0));
        assert_eq!(soldier.hunger, MAX_NEED - 6);
        assert!(!soldier.reward_kill("minecraft:zombie"));
        assert!(!soldier.reward_kill("pillager"));
        assert_eq!(
            (soldier.xp, soldier.kills, soldier.morale),
            (18, 2, 44 * NEED_SCALE + 15)
        );
        soldier.xp = 249;
        assert!(soldier.reward_hit(true));
        assert_eq!(
            (soldier.xp, soldier.level, soldier.morale),
            (0, 2, 49 * NEED_SCALE + 15)
        );
        assert!(soldier.reward_kill("minecraft:ender_dragon"));
        assert_eq!(
            (soldier.xp, soldier.level, soldier.morale),
            (0, 3, MAX_NEED)
        );
        assert!(soldier.promoted([1; 16], Class::Scout).is_none());
        soldier.owner = Some([1; 16]);
        assert!(soldier.promoted([1; 16], Class::Scout).is_some());
        assert_eq!(Recruit::decode(&soldier.encode()), Some(soldier.clone()));
        soldier.level = 20;
        soldier.xp = 249;
        assert!(soldier.reward_hit(false));
        assert_eq!((soldier.xp, soldier.level), (0, 20));
    }

    #[test]
    fn survival_needs_do_not_advance_while_unloaded_or_kill_by_default() {
        let mut soldier = Recruit::new(Class::Recruit, [0., 64., 0.]);
        assert!(soldier.hire([1; 16], [0., 64., 0.]));
        soldier.order = Order::Hold;
        for second in 1..=12_000 {
            soldier.needs_tick(second % 60 == 0, false);
        }
        assert_eq!(soldier.hunger, 0);
        assert!(soldier.morale < MAX_NEED);
        assert_eq!(soldier.upkeep_ticks, 240_000);
        let frozen = soldier.clone();
        assert_eq!(Recruit::decode(&soldier.encode()), Some(frozen));
        soldier.morale = 10 * NEED_SCALE;
        assert_eq!(soldier.attack_multiplier(), 0.5);
        soldier.morale = 30 * NEED_SCALE;
        assert_eq!(soldier.attack_multiplier(), 0.8);
        soldier.morale = 95 * NEED_SCALE;
        assert_eq!(soldier.attack_multiplier(), 1.1);
        let mut noble = Recruit::new(Class::Noble, [0., 64., 0.]);
        assert!(!noble.needs_tick(true, false));
        assert_eq!(noble.hunger, MAX_NEED);
    }

    #[test]
    fn morale_uses_original_thresholds_and_independent_recovery() {
        let mut soldier = Recruit::new(Class::Recruit, [0., 64., 0.]);
        assert!(soldier.hire([1; 16], [0., 64., 0.]));
        // Hunger, morale, health >= 85%, expected morale after the interval.
        for (hunger, morale, healthy, expected) in [
            (90, 64, false, 66),
            (89, 64, false, 63),
            (89, 64, true, 65),
            (89, 65, true, 64),
            (89, 35, false, 35),
            (89, 36, false, 35),
            (1, 36, false, 33),
            (1, 36, true, 35),
            (2, 10, false, 10),
            (0, 1, false, 0),
            (0, 0, true, 2),
        ] {
            soldier.hunger = hunger * NEED_SCALE;
            soldier.morale = morale * NEED_SCALE;
            soldier.needs_tick(true, healthy);
            assert_eq!(
                soldier.morale,
                expected * NEED_SCALE,
                "hunger={hunger}, morale={morale}"
            );
            assert_eq!(soldier.hunger, (hunger * NEED_SCALE).saturating_sub(1));
            assert_eq!(Recruit::decode(&soldier.encode()), Some(soldier.clone()));
        }
        soldier.owner = None;
        soldier.hunger = 0;
        soldier.morale = 40 * NEED_SCALE;
        soldier.needs_tick(true, false);
        assert_eq!(soldier.morale, 40 * NEED_SCALE);
        soldier.hunger = 70 * NEED_SCALE + 1;
        soldier.order = Order::Wander;
        soldier.needs_tick(true, true);
        assert_eq!(soldier.hunger, 70 * NEED_SCALE - 1);
        assert_eq!(soldier.morale, 42 * NEED_SCALE);
        assert!(!soldier.can_regenerate());
        assert_eq!(Recruit::decode(&soldier.encode()), Some(soldier));
    }

    #[test]
    fn fractional_needs_survive_reload_and_use_the_current_order() {
        let mut soldier = Recruit::new(Class::Recruit, [0., 64., 0.]);
        assert!(soldier.hire([1; 16], [0., 64., 0.]));
        soldier.hunger = 70 * NEED_SCALE + 1;
        soldier.morale = 35 * NEED_SCALE + 15;
        soldier.needs_tick(false, false);
        assert!(soldier.can_regenerate());
        soldier.order = Order::Follow;
        soldier.needs_tick(false, false);
        assert!(!soldier.can_regenerate());
        assert_eq!(soldier.hunger, 70 * NEED_SCALE - 2);
        assert_eq!(soldier.morale, 35 * NEED_SCALE + 15);
        let mut restored = Recruit::decode(&soldier.encode()).unwrap();
        restored.needs_tick(true, false);
        assert_eq!(restored.hunger, 70 * NEED_SCALE - 4);
        assert_eq!(restored.morale, 34 * NEED_SCALE + 15);
        assert_eq!(restored.upkeep_ticks, 60);
    }

    #[test]
    fn food_uses_source_eligibility_nutrition_saturation_and_morale() {
        let bread = Food {
            nutrition: 5,
            saturation: 6.0,
        };
        let beef = Food {
            nutrition: 8,
            saturation: 12.8,
        };
        let mut soldier = Recruit::new(Class::Recruit, [0., 64., 0.]);
        assert!(soldier.hire([1; 16], [0., 64., 0.]));
        assert!(!soldier.needs_to_eat(20., 20., false));
        assert!(!soldier.needs_to_eat(7., 20., false));
        assert!(soldier.needs_to_eat(6., 20., false));
        assert!(!soldier.needs_to_eat(6., 20., true));
        assert!(!soldier.needs_to_eat(0., 20., false));
        soldier.hunger = 40 * NEED_SCALE;
        soldier.morale = 50 * NEED_SCALE;
        assert!(soldier.needs_to_eat(20., 20., true));
        assert_eq!(soldier.eat(bread), 6.0);
        assert_eq!(soldier.hunger, 71 * NEED_SCALE);
        assert_eq!(soldier.morale, 52 * NEED_SCALE + 30);
        soldier.hunger = 20 * NEED_SCALE;
        assert!((soldier.eat(beef) - 12.8).abs() < 0.0001);
        assert_eq!(soldier.hunger, 72 * NEED_SCALE + 48);
        assert_eq!(soldier.morale, 55 * NEED_SCALE);
        soldier.hunger = 70 * NEED_SCALE;
        assert!(soldier.needs_to_eat(19., 20., false));
        assert!(!soldier.needs_to_eat(20., 20., false));
        assert!(!soldier.needs_to_eat(19., 20., true));
        soldier.hunger += 1;
        assert!(!soldier.needs_to_eat(19., 20., false));
        soldier.hunger = 89 * NEED_SCALE;
        soldier.eat(bread);
        assert_eq!(soldier.hunger, MAX_NEED);
        soldier.hunger = 90 * NEED_SCALE;
        soldier.morale = MAX_NEED - 1;
        soldier.eat(beef);
        assert_eq!(soldier.hunger, 90 * NEED_SCALE);
        assert_eq!(soldier.morale, MAX_NEED);
        soldier.hunger = 10 * NEED_SCALE;
        assert_eq!(
            soldier.eat(Food {
                nutrition: i32::MAX,
                saturation: 0.0
            }),
            0.0
        );
        assert_eq!(soldier.hunger, MAX_NEED);
    }

    #[test]
    fn effective_food_decodes_host_values_and_rejects_invalid_components() {
        use fastnbt::Value;
        use std::collections::HashMap;
        let encode = |nutrition, saturation| {
            fastnbt::to_bytes(&HashMap::from([(
                "value",
                Value::Compound(HashMap::from([
                    ("nutrition".into(), Value::Int(nutrition)),
                    ("saturation".into(), Value::Float(saturation)),
                ])),
            )]))
            .unwrap()
        };
        let food = Food::from_component(&encode(3, 2.75)).unwrap();
        let mut soldier = Recruit::new(Class::Recruit, [0., 64., 0.]);
        soldier.hunger = 40 * NEED_SCALE;
        assert_eq!(soldier.eat(food), 2.75);
        assert_eq!(soldier.hunger, 57 * NEED_SCALE + 45);
        assert!(Food::from_component(&encode(0, 0.0)).is_some());
        assert!(Food::from_component(&encode(-1, 1.0)).is_none());
        assert!(Food::from_component(&encode(1, -1.0)).is_none());
        assert!(Food::from_component(&encode(1, f32::NAN)).is_none());
        assert!(Food::from_component(&[]).is_none());
    }

    #[test]
    fn version_three_needs_migrate_and_version_four_rejects_bad_fractions() {
        let mut soldier = Recruit::new(Class::Recruit, [0., 64., 0.]);
        soldier.hunger = 80 * NEED_SCALE;
        soldier.morale = 42 * NEED_SCALE;
        let encoded = soldier.encode();
        let mut v3 = encoded[..encoded.len() - 2].to_vec();
        v3[2] = 3;
        assert_eq!(Recruit::decode(&v3), Some(soldier));
        assert!(Recruit::decode(&encoded[..encoded.len() - 1]).is_none());
        let mut corrupt = encoded.clone();
        let length = corrupt.len();
        corrupt[length - 2] = 60;
        assert!(Recruit::decode(&corrupt).is_none());
        corrupt[length - 2] = 1;
        corrupt[74] = 100;
        assert!(Recruit::decode(&corrupt).is_none());
    }

    #[test]
    fn equipment_slots_roundtrip_and_legacy_v2_states_remain_readable() {
        let mut soldier = Recruit::new(Class::Shieldman, [4.0, 64.0, 8.0]);
        soldier.equipment[2] = stack("minecraft:diamond_boots");
        soldier.equipment[3] = stack("minecraft:iron_leggings");
        soldier.equipment[4] = stack("minecraft:diamond_chestplate");
        soldier.equipment[5] = stack("minecraft:diamond_helmet");
        let encoded = soldier.encode();
        assert_eq!(Recruit::decode(&encoded), Some(soldier.clone()));
        assert_eq!(soldier.weapon_damage_bonus(), 4.0);
        assert_eq!(soldier.armor_attributes(), (19.0, 6.0));

        let mut legacy = Recruit::new(Class::Messenger, [0.0, 64.0, 0.0]);
        legacy.equipment = [None, None, None, None, None, None];
        let mut legacy_bytes = legacy.encode();
        legacy_bytes.truncate(85);
        legacy_bytes[2] = 2;
        let decoded = Recruit::decode(&legacy_bytes).unwrap();
        assert_eq!(decoded, legacy);
        assert!(decoded.equipment.iter().all(Option::is_none));
    }

    #[test]
    fn source_ranged_starters_and_weapon_tiers_have_distinct_combat_values() {
        let bowman = Recruit::new(Class::Bowman, [0.0, 64.0, 0.0]);
        let crossbowman = Recruit::new(Class::Crossbowman, [0.0, 64.0, 0.0]);
        let nomad = Recruit::new(Class::Nomad, [0.0, 64.0, 0.0]);
        assert!(bowman.is_ranged_weapon());
        assert!(crossbowman.is_ranged_weapon());
        assert!(nomad.is_ranged_weapon());
        assert_eq!(bowman.weapon_damage_bonus(), 4.0);
        assert_eq!(crossbowman.weapon_damage_bonus(), 5.0);

        let mut recruit = Recruit::new(Class::Recruit, [0.0, 64.0, 0.0]);
        recruit.equipment[0] = stack("minecraft:netherite_sword");
        assert_eq!(recruit.weapon_damage_bonus(), 7.0);
        recruit.equipment[0] = stack("minecraft:iron_axe");
        assert_eq!(recruit.weapon_damage_bonus(), 9.0);
    }

    #[test]
    fn promotion_preserves_record_and_requires_owner_and_level() {
        let owner = [7; 16];
        let mut soldier = Recruit::new(Class::Shieldman, [1., 64., 2.]);
        assert!(soldier.hire(owner, [1., 64., 2.]));
        soldier.group = Some([3; 16]);
        soldier.original_villager = Some(vec![10, 0, 0, 0]);
        soldier.order = Order::Hold;
        soldier.morale = 85 * NEED_SCALE;
        soldier.level = 2;
        assert!(soldier.promoted(owner, Class::Scout).is_none());
        soldier.level = 3;
        assert!(soldier.promoted([8; 16], Class::Scout).is_none());
        assert!(soldier.promoted(owner, Class::Captain).is_none());
        assert!(soldier.promoted(owner, Class::PatrolLeader).is_none());
        let scout = soldier.promoted(owner, Class::Scout).unwrap();
        let mut expected = soldier.clone();
        expected.class = Class::Scout;
        expected.morale = MAX_NEED;
        assert_eq!(scout, expected);
        assert_eq!(Recruit::decode(&scout.encode()), Some(expected));
        assert!(scout.promoted(owner, Class::Messenger).is_none());
        soldier.level = 5;
        assert!(soldier.promoted(owner, Class::PatrolLeader).is_some());
    }

    #[test]
    fn equipment_transition_respects_class_and_actual_ranged_goal() {
        let mut bowman = Recruit::new(Class::Bowman, [0., 64., 0.]);
        assert!(!bowman.can_hold_mainhand("minecraft:iron_sword"));
        assert!(!bowman.can_hold_mainhand("minecraft:crossbow"));
        assert!(bowman.can_hold_mainhand("minecraft:iron_axe"));
        assert_eq!(bowman.melee_weapon_bonus(), 0.0);
        bowman.equipment[0] = stack("minecraft:iron_axe");
        assert!(!bowman.is_ranged_weapon());
        assert_eq!(bowman.weapon_damage_bonus(), 9.0);
        assert_eq!(bowman.melee_weapon_bonus(), 9.0);
        let mut crossbowman = Recruit::new(Class::Crossbowman, [0., 64., 0.]);
        assert!(crossbowman.can_hold_mainhand("minecraft:bow"));
        crossbowman.equipment[0] = stack("minecraft:bow");
        assert!(!crossbowman.is_ranged_weapon());
        let mut infantry = Recruit::new(Class::Recruit, [0., 64., 0.]);
        assert!(!infantry.can_hold_mainhand("minecraft:bow"));
        infantry.equipment[0] = stack("minecraft:bow");
        assert!(
            !Recruit::decode(&infantry.encode())
                .unwrap()
                .is_ranged_weapon()
        );
    }
}
