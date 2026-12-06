//! Portable native state for the pinned Recruits 1.15.2 actor taxonomy.
//! State persists per individual mob through the host's native mob ledger.
//! All fixed numeric fields are bounded on load, fail-closed on corruption,
//! and immune to duplicated order packets and client-generated NBT payloads.

use moddedmc_api::content::World;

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
    pub range: f64,
    pub follow_range: f64,
}

impl Class {
    /// Source entity attribute builders (e.g. RecruitShieldmanEntity.java:51).
    pub const fn base_knockback_resistance(self) -> f64 {
        match self {
            Self::Shieldman => 0.2,
            Self::Bowman | Self::Crossbowman | Self::Horseman | Self::Nomad => 0.05,
            _ => 0.1,
        }
    }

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
                range: 2.6,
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
                range: 2.6,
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
                range: 15.0,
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
                range: 13.0,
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
                range: 3.0,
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
                range: 13.0,
                follow_range: 64.0,
            },
            Self::Messenger => Profile {
                class: self,
                id: "recruits:messenger",
                worksite: None,
                carrier: "minecraft:villager",
                hire_cost: 32,
                health: 20.0,
                damage: 0.5,
                speed: 0.30,
                range: 2.0,
                follow_range: 32.0,
            },
            Self::Scout => Profile {
                class: self,
                id: "recruits:scout",
                worksite: None,
                carrier: "minecraft:villager",
                hire_cost: 32,
                health: 20.0,
                damage: 0.5,
                speed: 0.30,
                range: 10.0,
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
                range: 2.8,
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
                range: 2.8,
                follow_range: 128.0,
            },
            Self::Noble => Profile {
                class: self,
                id: "recruits:villager_noble",
                worksite: None,
                carrier: "minecraft:villager",
                hire_cost: 64,
                health: 50.0,
                damage: 0.5,
                speed: 0.30,
                range: 2.5,
                follow_range: 32.0,
            },
            Self::SiegeEngineer => Profile {
                class: self,
                id: "recruits:siege_engineer",
                worksite: None,
                carrier: "minecraft:villager",
                hire_cost: 48,
                health: 20.0,
                damage: 0.5,
                speed: 0.30,
                range: 3.0,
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
            // Java stores HoldHere as Return (state 3); both advance to Wander.
            Self::Return | Self::HoldHere => Self::Wander,
            _ => Self::Follow,
        }
    }
}

const EQUIPMENT_SLOTS: usize = 6;
pub(crate) const MAX_EQUIPMENT_ITEM_BYTES: usize = 512;

pub(crate) fn stack(id: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&std::collections::HashMap::from([
        ("id".to_owned(), fastnbt::Value::String(id.to_owned())),
        ("count".to_owned(), fastnbt::Value::Int(1)),
    ]))
    .ok()
}

pub(crate) fn item_id(stack: &[u8]) -> Option<String> {
    let fields: std::collections::HashMap<String, fastnbt::Value> =
        fastnbt::from_bytes(stack).ok()?;
    match fields.get("id") {
        Some(fastnbt::Value::String(id)) => Some(id.clone()),
        _ => None,
    }
}

pub(crate) fn stack_count(stack: &[u8]) -> Option<u32> {
    let fields: std::collections::HashMap<String, fastnbt::Value> =
        fastnbt::from_bytes(stack).ok()?;
    let count = match fields.get("count").or_else(|| fields.get("Count"))? {
        fastnbt::Value::Int(value) => u32::try_from(*value).ok()?,
        fastnbt::Value::Byte(value) => u32::try_from(*value).ok()?,
        _ => return None,
    };
    (count > 0 && count <= 99).then_some(count)
}

pub(crate) fn with_stack_count(stack: &[u8], count: u32) -> Option<Vec<u8>> {
    if !(1..=99).contains(&count) {
        return None;
    }
    if stack_count(stack) == Some(count) {
        return Some(stack.to_vec());
    }
    let mut fields: std::collections::HashMap<String, fastnbt::Value> =
        fastnbt::from_bytes(stack).ok()?;
    fields.remove("Count");
    fields.insert("count".into(), fastnbt::Value::Int(count as i32));
    let encoded = fastnbt::to_bytes(&fields).ok()?;
    (encoded.len() <= MAX_EQUIPMENT_ITEM_BYTES).then_some(encoded)
}

fn same_stack_components(first: &[u8], second: &[u8]) -> bool {
    let fields = |stack: &[u8]| {
        let mut fields: std::collections::HashMap<String, fastnbt::Value> =
            fastnbt::from_bytes(stack).ok()?;
        fields.remove("count");
        fields.remove("Count");
        Some(fields)
    };
    fields(first).is_some_and(|first| fields(second) == Some(first))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recruit {
    pub class: Class,
    pub owner: Option<[u8; 16]>,
    /// Changes when an ownership tenure ends, even if the same owner returns.
    pub(crate) ownership_epoch: u64,
    /// Applied companion assignment, reconciled against the authored army archive.
    pub(crate) army_leader: Option<([u8; 16], u64)>,
    /// Former faction after an unpaid dismissal with DISBAND_KEEP_TEAM.
    pub(crate) retained_faction: Option<String>,
    pub group: Option<[u8; 16]>,
    pub order: Order,
    pub aggression: Aggression,
    pub anchor: [f64; 3],
    pub move_target: Option<[i32; 3]>,
    pub xp: u32,
    pub level: u16,
    pub kills: u32,
    pub hunger: u8,
    pub morale: u8,
    hunger_sixtieths: u8,
    morale_quarters: u8,
    pub cost: u16,
    pub upkeep_ticks: u32,
    pub(crate) upkeep: Option<crate::upkeep::Upkeep>,
    pub(crate) payment_ticks: u32,
    pub(crate) payment_credit: u16,
    /// Eight reserve food slots, independent of equipped weapons and shields.
    pub(crate) food_reserve: Vec<Vec<u8>>,
    /// Backup equipment and other retained items in the nine non-equipment slots.
    pub(crate) spare_equipment: Vec<Vec<u8>>,
    /// Slot order from the equipment screen. Earlier saves use compact order.
    pub(crate) reserve_layout: Option<[u8; 9]>,
    pub color: u8,
    /// Main hand, offhand, feet, legs, chest and head, matching the source inventory.
    pub equipment: [Option<Vec<u8>>; EQUIPMENT_SLOTS],
    /// Plain vanilla arrows held in the recruit's reserve.
    pub arrows: u8,
    /// Entire original villager snapshot preserved for lossless dismissal.
    pub original_villager: Option<Vec<u8>>,
    pub(crate) patrol: Option<crate::patrols::Patrol>,
    pub(crate) mission: Option<crate::special::Mission>,
    pub(crate) noble: Option<crate::noble::Trader>,
    pub(crate) route: Option<crate::routes::ActiveRoute>,
    /// Horizontal offset in the owner's local formation frame.
    pub(crate) formation: Option<[f64; 2]>,
    pub(crate) hold_formation: bool,
    /// Remembered index shared by the upstream non-V formation layouts.
    pub(crate) formation_index: Option<u16>,
    pub(crate) target_order: Option<crate::orders::TargetOrder>,
    pub(crate) remembered_mount: Option<[u8; 16]>,
    pub(crate) had_horse: bool,
    pub(crate) force_shield: bool,
    /// Naturally spawned, unowned village defender.
    pub(crate) village_guard: bool,
    /// Permanent spawn modifiers for health, attack, knockback resistance and speed.
    pub(crate) spawn_bonuses: [f64; 4],
}

impl Recruit {
    pub fn new(class: Class, anchor: [f64; 3]) -> Self {
        Self::with_spawn_seed(class, anchor, anchor[0].to_bits() ^ anchor[2].to_bits())
    }

    pub(crate) fn new_in_world(
        class: Class,
        anchor: [f64; 3],
        world: moddedmc_api::content::World<'_>,
    ) -> Self {
        let mut state = match world.random_int(i32::MAX) {
            Some(seed) => Self::with_spawn_seed(class, anchor, seed as u64),
            None => Self::new(class, anchor),
        };
        state.roll_spawn_bonuses(world);
        state
    }

    pub(crate) fn roll_spawn_bonuses(&mut self, world: moddedmc_api::content::World<'_>) {
        // AbstractRecruitEntity.java:330?335 rolls each permanent modifier independently.
        self.spawn_bonuses =
            [0.5, 0.5, 0.1, 0.1].map(|maximum| world.random_double().unwrap_or_default() * maximum);
    }

    pub(crate) fn with_spawn_seed(class: Class, anchor: [f64; 3], seed: u64) -> Self {
        let mut equipment = [None, None, None, None, None, None];
        // RecruitsServerConfig.java:99-110; AbstractRecruitEntity.java:1046-1082.
        let alternate = seed.count_ones() & 1 != 0;
        let (main_hand, off_hand) = match class {
            Class::Recruit => (
                Some(if alternate {
                    "minecraft:stone_sword"
                } else {
                    "minecraft:wooden_sword"
                }),
                None,
            ),
            Class::Shieldman | Class::Noble => (
                Some(if alternate {
                    "minecraft:wooden_axe"
                } else {
                    "minecraft:stone_sword"
                }),
                Some("minecraft:shield"),
            ),
            Class::Horseman => (
                Some(if alternate {
                    "minecraft:iron_sword"
                } else {
                    "minecraft:stone_sword"
                }),
                Some("minecraft:shield"),
            ),
            Class::Bowman | Class::Nomad => (Some("minecraft:bow"), None),
            Class::Crossbowman => (Some("minecraft:crossbow"), None),
            _ => (None, None),
        };
        equipment[0] = main_hand.and_then(stack);
        equipment[1] = off_hand.and_then(stack);
        if let Some(configured) = crate::config::starting_equipment(class, seed.rotate_right(13)) {
            equipment = configured;
        }
        Self {
            class,
            owner: None,
            ownership_epoch: 0,
            army_leader: None,
            retained_faction: None,
            group: None,
            order: Order::Wander,
            aggression: Aggression::Neutral,
            anchor,
            move_target: None,
            xp: 0,
            level: 1,
            kills: 0,
            // AbstractRecruitEntity.java:387,1103-1105 initializes hunger to 50.
            hunger: 50,
            // AbstractRecruitEntity.java:388 initializes morale to 50.
            morale: 50,
            hunger_sixtieths: 0,
            morale_quarters: 0,
            cost: crate::config::hire_cost(class),
            upkeep_ticks: 0,
            upkeep: None,
            payment_ticks: 0,
            payment_credit: 0,
            food_reserve: Vec::new(),
            spare_equipment: Vec::new(),
            reserve_layout: None,
            color: 0,
            equipment,
            arrows: if crate::config::require_arrows()
                && matches!(class, Class::Bowman | Class::Crossbowman)
            {
                // RecruitsPatrolSpawn.java:572-575: 24 + nextInt(32).
                24 + (seed.wrapping_mul(0x9e3779b97f4a7c15).rotate_right(32) % 32) as u8
            } else {
                0
            },
            original_villager: None,
            patrol: None,
            mission: None,
            noble: None,
            route: None,
            formation: None,
            hold_formation: false,
            formation_index: None,
            target_order: None,
            remembered_mount: None,
            had_horse: false,
            force_shield: false,
            village_guard: false,
            spawn_bonuses: [0.; 4],
        }
    }

    pub fn weapon_damage_bonus(&self) -> f32 {
        let Some(id) = self.equipment[0].as_deref().and_then(item_id) else {
            return 0.0;
        };
        Self::weapon_damage_for(&id)
    }

    pub(crate) fn weapon_damage_for(id: &str) -> f32 {
        // Default vanilla main-hand attack-damage modifiers, excluding the
        // player's own base attack damage. Bows have no melee modifier.
        match id {
            "minecraft:wooden_sword" | "minecraft:golden_sword" => 3.0,
            "minecraft:stone_sword" | "minecraft:copper_sword" => 4.0,
            "minecraft:iron_sword" => 5.0,
            "minecraft:diamond_sword" => 6.0,
            "minecraft:netherite_sword" => 7.0,
            "minecraft:wooden_axe" | "minecraft:golden_axe" => 6.0,
            "minecraft:stone_axe"
            | "minecraft:copper_axe"
            | "minecraft:iron_axe"
            | "minecraft:diamond_axe"
            | "minecraft:trident" => 8.0,
            "minecraft:netherite_axe" => 9.0,
            "minecraft:mace" => 5.0,
            _ => 0.0,
        }
    }

    pub fn is_ranged_weapon(&self) -> bool {
        self.equipment[0]
            .as_deref()
            .and_then(item_id)
            .is_some_and(|id| id == "minecraft:bow" || id == "minecraft:crossbow")
    }

    pub(crate) fn add_arrows(&mut self, count: u32) -> u32 {
        let accepted = count.min(u32::from(64 - self.arrows));
        self.arrows += accepted as u8;
        accepted
    }

    // BowmanEntity.java:185-190; CrossbowWeapon.java:154-157.
    // Infinity still requires an arrow in reserve, but only bows retain it.
    pub(crate) fn debit_arrow(&mut self, required: bool, infinity: bool) -> Option<bool> {
        if !required {
            return Some(false);
        }
        if self.arrows == 0 {
            return None;
        }
        if infinity && self.class != Class::Crossbowman {
            return Some(false);
        }
        self.arrows -= 1;
        Some(true)
    }

    pub(crate) fn arrow_stack(&self) -> Option<Vec<u8>> {
        if self.arrows == 0 {
            return None;
        }
        fastnbt::to_bytes(&std::collections::HashMap::from([
            (
                "id".to_owned(),
                fastnbt::Value::String("minecraft:arrow".into()),
            ),
            (
                "count".to_owned(),
                fastnbt::Value::Int(i32::from(self.arrows)),
            ),
        ]))
        .ok()
    }

    /// AbstractRecruitEntity.java:891–903,1433–1443 applies the bonus using
    /// the previous level: the first ten advances buff all four attributes,
    /// and subsequent advances buff only health.
    pub fn level_bonuses(&self) -> (f64, f32, f64, f64) {
        let advances = f64::from(self.level.saturating_sub(1));
        let combat_advances = advances.min(10.0);
        (
            advances * 2.0,
            (combat_advances * 0.03) as f32,
            combat_advances * 0.0012,
            combat_advances * 0.0025,
        )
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
        self.army_leader = None;
        self.village_guard = false;
        self.retained_faction = None;
        self.force_shield = false;
        self.patrol = None;
        self.mission = None;
        self.noble = None;
        self.route = None;
        self.clear_formation();
        self.target_order = None;
        self.order = Order::Hold;
        self.aggression = Aggression::Neutral;
        self.anchor = at;
        // AbstractRecruitEntity.java:1305-1344 preserves morale on hiring.
        self.upkeep_ticks = 0;
        self.upkeep = None;
        self.payment_ticks = 0;
        true
    }

    /// AbstractRecruitEntity.java:2083-2099: release the old group, transfer
    /// without repricing, and follow the new owner.
    pub(crate) fn transfer(&mut self, owner: [u8; 16], recipient: [u8; 16]) -> bool {
        if self.owner != Some(owner) || owner == recipient {
            return false;
        }
        let Some(epoch) = self.ownership_epoch.checked_add(1) else {
            return false;
        };
        self.ownership_epoch = epoch;
        self.owner = Some(recipient);
        self.army_leader = None;
        self.retained_faction = None;
        self.force_shield = false;
        self.mission = None;
        self.group = None;
        self.route = None;
        self.clear_formation();
        self.target_order = None;
        self.color = 0;
        self.remembered_mount = None;
        self.order = Order::Follow;
        self.aggression = Aggression::Neutral;
        self.move_target = None;
        self.upkeep_ticks = 0;
        self.upkeep = None;
        self.payment_ticks = 0;
        true
    }

    /// AbstractRecruitEntity.java:860–889: release ownership and reprice the
    /// same recruit, retaining its experience and equipment.
    pub fn dismiss(&mut self) -> bool {
        if self.owner.is_none() || self.original_villager.is_some() {
            return false;
        }
        self.release(None)
    }

    pub(crate) fn release(&mut self, faction: Option<String>) -> bool {
        if self.owner.is_none() {
            return false;
        }
        let Some(epoch) = self.ownership_epoch.checked_add(1) else {
            return false;
        };
        self.ownership_epoch = epoch;
        self.recalculate_cost();
        self.owner = None;
        self.army_leader = None;
        self.upkeep = None;
        self.retained_faction = faction;
        self.force_shield = false;
        self.mission = None;
        self.group = None;
        self.route = None;
        self.clear_formation();
        self.target_order = None;
        self.move_target = None;
        self.remembered_mount = None;
        true
    }

    pub(crate) fn clear_formation(&mut self) {
        self.formation = None;
        self.hold_formation = false;
    }

    pub fn cycle_order(&mut self, at: [f64; 3]) {
        if let Some(upkeep) = &mut self.upkeep {
            upkeep.finish_visit();
        }
        self.route = None;
        self.clear_formation();
        self.target_order = None;
        self.move_target = None;
        self.order = self.order.cycle();
        if matches!(self.order, Order::HoldHere | Order::Hold) && at.iter().all(|x| x.is_finite()) {
            self.anchor = at;
        }
    }

    // AbstractRecruitEntity.java:948-961,977-984: entering Raid cancels movement
    // orders and resumes wandering, without replacing the saved hold post.
    /// Returns whether the caller must clear the live combat target.
    pub fn set_aggression(&mut self, aggression: Aggression) -> bool {
        // CommandEvents.java:319-345 skips an already active state.
        if self.aggression == aggression {
            return false;
        }
        if aggression == Aggression::Raid {
            self.route = None;
            self.clear_formation();
            self.target_order = None;
            self.order = Order::Wander;
            self.move_target = None;
        }
        self.aggression = aggression;
        // AbstractRecruitEntity.java:948-954 clears the target on Neutral or Passive.
        matches!(aggression, Aggression::Neutral | Aggression::Passive)
    }

    pub fn move_to(&mut self, target: [i32; 3]) {
        if let Some(upkeep) = &mut self.upkeep {
            upkeep.finish_visit();
        }
        self.route = None;
        self.clear_formation();
        self.target_order = None;
        self.order = Order::Wander;
        self.move_target = Some(target);
    }

    // RecruitMoveToPosGoal.java:37-47 and AbstractRecruitEntity.java:236-239.
    pub fn finish_move(&mut self, current: [f64; 3]) -> bool {
        let Some([x, _, z]) = self.move_target else {
            return false;
        };
        if (current[0] - f64::from(x)).powi(2) + (current[2] - f64::from(z)).powi(2) >= 10.0 {
            return false;
        }
        self.move_target = None;
        self.order = Order::Hold;
        self.anchor = current;
        true
    }

    /// AbstractRecruitEntity.java:1806-1845. Only targets permitted by the
    /// current combat policy reach this path.
    pub fn reward_kill(&mut self, victim: &str, world: Option<World<'_>>) -> bool {
        self.kills = self.kills.saturating_add(1);
        let (xp, morale): (u32, u8) = match victim.strip_prefix("minecraft:").unwrap_or(victim) {
            "player" => (50, 10),
            "pillager" | "vindicator" | "evoker" | "illusioner" | "ravager" | "witch" => (10, 3),
            "wither" => (104, 10),
            "ender_dragon" => (1004, 50),
            // AbstractRecruitEntity.java:1805-1807,1831-1834: the
            // initial +1 and subsequent -1 cancel unless already at 100.
            "iron_golem" => (54, 0),
            _ => (5, 1),
        };
        self.adjust_morale(i16::from(morale) * 4);
        if matches!(victim, "minecraft:iron_golem" | "iron_golem") && self.morale == 100 {
            self.adjust_morale(-4);
        }
        self.gain_xp(xp, crate::config::xp_threshold(), world)
    }

    /// AbstractRecruitEntity.java:1421-1430 grants XP, costs 0.1 hunger and
    /// adds 0.25 morale even on a failed swing.
    pub fn reward_melee_attempt(&mut self, world: Option<World<'_>>) -> bool {
        self.adjust_hunger(-6);
        let leveled = self.gain_xp(1, crate::config::xp_threshold(), world);
        self.adjust_morale(1);
        leveled
    }

    /// AbstractRecruitEntity.java:1364-1372: being hurt costs a quarter morale point.
    pub(crate) fn record_hurt(&mut self) -> bool {
        if self.morale == 0 && self.morale_quarters == 0 {
            return false;
        }
        self.adjust_morale(-1);
        true
    }

    /// AbstractRecruitEntity.java:891-903,1626-1640: reset XP (including
    /// overflow), cap the level, and reward every completed XP threshold.
    pub(crate) fn gain_xp(
        &mut self,
        amount: u32,
        threshold: u32,
        world: Option<World<'_>>,
    ) -> bool {
        self.gain_xp_with_cap(amount, threshold, crate::config::max_xp_level(), world)
    }

    fn gain_xp_with_cap(
        &mut self,
        amount: u32,
        threshold: u32,
        max_level: u16,
        world: Option<World<'_>>,
    ) -> bool {
        self.xp = self.xp.saturating_add(amount);
        if self.xp < threshold {
            return false;
        }
        self.xp = 0;
        self.level = self.level.saturating_add(1).min(max_level);
        self.recalculate_cost();
        self.adjust_morale(20);
        if let Some(trader) = self.noble.as_mut() {
            trader.add_progress(20, || crate::noble::stock_roll(world));
        }
        true
    }

    /// AbstractRecruitEntity.java:1646–1661.
    fn recalculate_cost(&mut self) {
        let shield = self.equipment[1]
            .as_deref()
            .and_then(item_id)
            .is_some_and(|id| id == "minecraft:shield");
        let (armor, _) = self.armor_attributes();
        let (_, _, _, speed_bonus) = self.level_bonuses();
        let speed = ((self.class.profile().speed + speed_bonus) * 2.0) as u16;
        let increase = u16::from(shield) * 10 + speed + 4 + armor as u16 * 2 + self.level * 2;
        // The configured starting-price limit does not cap earned prices.
        // shortcut: saturate only at the existing u16 record's capacity.
        self.cost = self.cost.saturating_add(increase);
    }

    fn adjust_hunger(&mut self, sixtieths: i16) {
        let next = (i16::from(self.hunger) * 60 + i16::from(self.hunger_sixtieths))
            .saturating_add(sixtieths)
            .clamp(0, 6000);
        self.hunger = (next / 60) as u8;
        self.hunger_sixtieths = (next % 60) as u8;
    }

    pub(crate) fn morale_value(&self) -> f32 {
        f32::from(self.morale) + f32::from(self.morale_quarters) * 0.25
    }

    pub(crate) fn hunger_value(&self) -> f32 {
        f32::from(self.hunger) + f32::from(self.hunger_sixtieths) / 60.0
    }

    pub(crate) fn restore_needs(&mut self, hunger: Option<f64>, morale: Option<f64>) {
        if let Some(hunger) = hunger.filter(|value| value.is_finite()) {
            let units = (hunger.clamp(0.0, 100.0) * 60.0).round() as u16;
            self.hunger = (units / 60) as u8;
            self.hunger_sixtieths = (units % 60) as u8;
        }
        if let Some(morale) = morale.filter(|value| value.is_finite()) {
            let units = (morale.clamp(0.0, 100.0) * 4.0).round() as u16;
            self.morale = (units / 4) as u8;
            self.morale_quarters = (units % 4) as u8;
        }
    }

    pub(crate) fn adjust_morale(&mut self, quarters: i16) {
        let next =
            (i16::from(self.morale) * 4 + i16::from(self.morale_quarters) + quarters).clamp(0, 400);
        self.morale = (next / 4) as u8;
        self.morale_quarters = (next % 4) as u8;
    }

    /// Advance a loaded 20-tick hunger interval (RecruitEatGoal.java:28–36,
    /// AbstractRecruitEntity.java:1563–1586). No chunk
    /// catch-up on restart: an unloaded soldier cannot draw resources or die.
    /// Starvation damage is evaluated separately after this interval.
    pub fn needs_interval(&mut self) -> bool {
        if self.class == Class::Noble {
            return false;
        }
        let previous = (self.hunger, self.hunger_sixtieths, self.upkeep_ticks);
        self.adjust_hunger(if self.order == Order::Hold { -1 } else { -2 });
        self.upkeep_ticks = self.upkeep_ticks.saturating_add(20);
        previous != (self.hunger, self.hunger_sixtieths, self.upkeep_ticks)
    }

    /// Prepaid wages substitute for the unavailable native recruit inventory.
    /// Only loaded, owned recruits accrue payroll time.
    pub(crate) fn advance_payment(&mut self, rules: crate::config::PaymentRules) -> Option<bool> {
        if !rules.enabled || self.owner.is_none() {
            return None;
        }
        self.payment_ticks = self.payment_ticks.saturating_add(20);
        if self.payment_ticks < rules.interval_ticks {
            return None;
        }
        self.payment_ticks = 0;
        if self.payment_credit >= rules.amount {
            self.payment_credit -= rules.amount;
            Some(true)
        } else {
            Some(false)
        }
    }

    pub(crate) fn prepay(&mut self, count: u32) -> u32 {
        let accepted = count.min(u32::from(1453 - self.payment_credit));
        self.payment_credit += accepted as u16;
        accepted
    }

    pub(crate) fn unpaid_morale_loss(&mut self) {
        let current = i16::from(self.morale) * 4 + i16::from(self.morale_quarters);
        self.adjust_morale(current * 7 / 10 - current);
    }

    // AbstractRecruitEntity.java:1559–1581: nobles are exempt and the
    // configured starvation hit occurs only after hunger reaches exact zero.
    pub(crate) fn starvation_damage(&self, enabled: bool) -> Option<f32> {
        (enabled && self.class != Class::Noble && self.hunger == 0 && self.hunger_sixtieths == 0)
            .then_some(0.25)
    }

    /// AbstractRecruitEntity.java:1509–1532,1622–1628.
    pub fn update_morale(&mut self, healthy: bool) -> bool {
        if self.class == Class::Noble {
            return false;
        }
        let current = i16::from(self.morale) * 4 + i16::from(self.morale_quarters);
        let mut next = current;
        let saturated = self.hunger >= 90;
        if self.owner.is_some() {
            if (self.hunger == 0 || (self.hunger == 1 && self.hunger_sixtieths == 0)) && current > 0
            {
                next -= 8;
            }
            if !saturated && current > 140 {
                next -= 4;
            }
        }
        if (saturated || healthy) && current < 260 {
            next += 8;
        }
        self.adjust_morale(next - current);
        current != i16::from(self.morale) * 4 + i16::from(self.morale_quarters)
    }

    /// AbstractRecruitEntity.java:1600–1608.
    pub(crate) fn needs_to_eat(&self, health: f32, maximum: f32, has_target: bool) -> bool {
        let hunger = u16::from(self.hunger) * 60 + u16::from(self.hunger_sixtieths);
        hunger <= 50 * 60
            || (!has_target
                && ((hunger <= 70 * 60 && health != maximum && self.owner.is_some())
                    || health <= maximum * 0.30))
    }

    pub(crate) fn stock_food(&mut self, item: Vec<u8>, count: u32) -> u32 {
        let max = moddedmc_api::stacks::require()
            .ok()
            .and_then(|api| api.info(&item))
            .map_or(1, |info| info.max_count);
        self.stock_food_with_limit(item, count, max)
    }

    fn stock_food_with_limit(&mut self, item: Vec<u8>, count: u32, max: u32) -> u32 {
        if item.is_empty()
            || item.len() > MAX_EQUIPMENT_ITEM_BYTES
            || stack_count(&item) != Some(1)
            || !(1..=99).contains(&max)
        {
            return 0;
        }
        let mut remaining = count;
        for existing in &mut self.food_reserve {
            if remaining == 0 {
                break;
            }
            if !same_stack_components(existing, &item) {
                continue;
            }
            let Some(current) = stack_count(existing) else {
                continue;
            };
            let accepted = remaining.min(max.saturating_sub(current));
            if accepted != 0
                && let Some(next) = with_stack_count(existing, current + accepted)
            {
                *existing = next;
                remaining -= accepted;
            }
        }
        let slots = 8usize
            .saturating_sub(self.food_reserve.len())
            .min(9usize.saturating_sub(self.food_reserve.len() + self.spare_equipment.len()));
        // Leave space for the other bounded record trailers (e.g. a new
        // movement order or retained faction) before taking any player items.
        let mut room =
            (moddedmc_api::mobs::MAX_STATE - 512).saturating_sub(self.encode().len() + 3);
        for _ in 0..slots {
            let accepted = remaining.min(max);
            if accepted == 0 {
                break;
            }
            let Some(next) = with_stack_count(&item, accepted) else {
                break;
            };
            if room < next.len() + 2 {
                break;
            }
            room -= next.len() + 2;
            self.food_reserve.push(next);
            remaining -= accepted;
        }
        count - remaining
    }

    pub(crate) fn stock_equipment(&mut self, item: Vec<u8>) -> bool {
        if item.is_empty()
            || item.len() > MAX_EQUIPMENT_ITEM_BYTES
            || self.food_reserve.len() + self.spare_equipment.len() >= 9
            || self.encode().len() + item.len() + 5 > moddedmc_api::mobs::MAX_STATE - 512
        {
            return false;
        }
        self.spare_equipment.push(item);
        true
    }

    /// Store a consumption remainder in the existing general reserve. The
    /// caller publishes the cloned record only after the whole item fits.
    pub(crate) fn stock_remainder(&mut self, item: Vec<u8>, limit: u32) -> bool {
        let Some(count) = stack_count(&item) else {
            return false;
        };
        if item.len() > MAX_EQUIPMENT_ITEM_BYTES || count > limit || limit > 99 {
            return false;
        }
        for existing in &mut self.spare_equipment {
            if !same_stack_components(existing, &item) {
                continue;
            }
            if let Some(total) = stack_count(existing).and_then(|n| n.checked_add(count))
                && total <= limit
                && let Some(next) = with_stack_count(existing, total)
            {
                *existing = next;
                return true;
            }
        }
        self.stock_equipment(item)
    }

    /// RecruitEatGoal.java:79–100. Hunger is rounded to sixtieths.
    pub fn eat(&mut self, nutrition: i32, saturation: f32) {
        if self.hunger < 90 {
            self.adjust_hunger(((nutrition as f32 * 5.0 + saturation) * 60.0).round() as i16);
        }
        self.adjust_morale(10);
    }

    pub fn attack_multiplier(&self) -> f32 {
        if self.morale < 20 {
            0.5
        } else if self.morale < 40 {
            0.8
        } else if self.morale >= 90 {
            1.1
        } else {
            1.0
        }
    }

    // Versioned wire record: no third-party deserializer, no unknown NBT fields
    // from player-created items. Deserialization checks the entire length.
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(
            85 + 15
                + 12
                + self.original_villager.as_ref().map_or(0, Vec::len)
                + self.equipment.iter().flatten().map(Vec::len).sum::<usize>(),
        );
        bytes.extend_from_slice(b"RC");
        let version = if self.route.is_some() {
            11
        } else if self.noble.is_some() {
            10
        } else if self.mission.is_some() {
            9
        } else if self.patrol.is_some() {
            8
        } else if self.move_target.is_some() {
            7
        } else {
            6
        };
        bytes.push(if self.target_order.is_some() {
            13
        } else if self.formation.is_some() {
            12
        } else {
            version
        });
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
        bytes.push(self.hunger);
        bytes.push(self.morale);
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
        bytes.push(self.arrows);
        bytes.push(self.hunger_sixtieths);
        bytes.push(self.morale_quarters);
        if self.mission.is_some() {
            bytes.push(u8::from(self.move_target.is_some()));
        }
        if self.noble.is_some() {
            bytes.push(if self.patrol.is_some() {
                2
            } else {
                u8::from(self.move_target.is_some())
            });
        }
        if let Some(target) = self.move_target {
            for coordinate in target {
                bytes.extend_from_slice(&coordinate.to_le_bytes());
            }
        }
        if let Some(noble) = &self.noble {
            noble.encode(&mut bytes);
        }
        if let Some(patrol) = &self.patrol {
            patrol.encode(&mut bytes);
        }
        if let Some(mission) = &self.mission {
            mission.encode(&mut bytes);
        }
        if let Some(route) = &self.route {
            route.encode(&mut bytes);
        }
        if let Some(offset) = self.formation {
            bytes.push(version);
            for coordinate in offset {
                bytes.extend_from_slice(&coordinate.to_le_bytes());
            }
        }
        if let Some(target) = self.target_order {
            bytes.push(version);
            target.encode(&mut bytes);
        }
        if self.had_horse {
            bytes.push(bytes[2]);
            bytes[2] = 14;
        }
        if self.force_shield {
            bytes.push(bytes[2]);
            bytes[2] = 15;
        }
        if self.payment_ticks != 0 || self.payment_credit != 0 {
            bytes.push(bytes[2]);
            bytes.extend_from_slice(&self.payment_ticks.to_le_bytes());
            bytes.extend_from_slice(&self.payment_credit.to_le_bytes());
            bytes[2] = 16;
        }
        if !self.food_reserve.is_empty() {
            let start = bytes.len();
            bytes.push(bytes[2]);
            for item in &self.food_reserve {
                bytes.extend_from_slice(&(item.len() as u16).to_le_bytes());
                bytes.extend_from_slice(item);
            }
            let length = (bytes.len() - start) as u16;
            bytes.extend_from_slice(&length.to_le_bytes());
            bytes[2] = 17;
        }
        if let Some(faction) = &self.retained_faction {
            bytes.push(bytes[2]);
            bytes.extend_from_slice(faction.as_bytes());
            bytes.push(faction.len() as u8);
            bytes[2] = 18;
        }
        if !self.spare_equipment.is_empty() {
            let start = bytes.len();
            bytes.push(bytes[2]);
            for item in &self.spare_equipment {
                bytes.extend_from_slice(&(item.len() as u16).to_le_bytes());
                bytes.extend_from_slice(item);
            }
            let length = (bytes.len() - start) as u16;
            bytes.extend_from_slice(&length.to_le_bytes());
            bytes[2] = 19;
        }
        if self.village_guard {
            bytes.push(bytes[2]);
            bytes[2] = 20;
        }
        if let Some(upkeep) = &self.upkeep {
            let start = bytes.len();
            bytes.push(bytes[2]);
            upkeep.encode(&mut bytes);
            let length = (bytes.len() - start) as u16;
            bytes.extend_from_slice(&length.to_le_bytes());
            bytes[2] = 21;
        }
        if self.ownership_epoch != 0 {
            bytes.push(bytes[2]);
            bytes.extend_from_slice(&self.ownership_epoch.to_le_bytes());
            bytes[2] = 22;
        }
        if let Some((leader, epoch)) = self.army_leader {
            bytes.push(bytes[2]);
            bytes.extend_from_slice(&leader);
            bytes.extend_from_slice(&epoch.to_le_bytes());
            bytes[2] = 23;
        }
        if let Some(index) = self.formation_index {
            bytes.push(bytes[2]);
            bytes.extend_from_slice(&index.to_le_bytes());
            bytes[2] = 24;
        }
        if let Some(mount) = self.remembered_mount {
            bytes.push(bytes[2]);
            bytes.extend_from_slice(&mount);
            bytes[2] = 25;
        }
        if let Some(layout) = self.reserve_layout {
            bytes.push(bytes[2]);
            bytes.extend_from_slice(&layout);
            bytes[2] = 26;
        }
        if self.spawn_bonuses != [0.; 4] {
            bytes.push(bytes[2]);
            for bonus in self.spawn_bonuses {
                bytes.extend_from_slice(&bonus.to_le_bytes());
            }
            bytes[2] = 27;
        }
        if self.hold_formation && self.order == Order::HoldHere {
            bytes.push(bytes[2]);
            bytes[2] = 28;
        }
        bytes
    }

    pub fn decode(raw: &[u8]) -> Option<Self> {
        if raw.len() < 85 || &raw[..2] != b"RC" || !matches!(raw[2], 2..=28) {
            return None;
        }
        let hold_formation = raw[2] == 28;
        let (raw, version) = if hold_formation {
            let (&version, base) = raw.split_last()?;
            if base.len() < 85 || !matches!(version, 2..=27) {
                return None;
            }
            (base, version)
        } else {
            (raw, raw[2])
        };
        let (raw, version, spawn_bonuses) = if version == 27 {
            let (base, trailer) = raw.split_at(raw.len().checked_sub(33)?);
            let (&version, values) = trailer.split_first()?;
            if base.len() < 85 || !matches!(version, 2..=26) {
                return None;
            }
            let (values, []) = values.as_chunks::<8>() else {
                return None;
            };
            let mut bonuses = [0.; 4];
            for ((bonus, &bytes), maximum) in
                bonuses.iter_mut().zip(values).zip([0.5, 0.5, 0.1, 0.1])
            {
                *bonus = f64::from_le_bytes(bytes);
                if !(0. ..maximum).contains(bonus) {
                    return None;
                }
            }
            (base, version, bonuses)
        } else {
            (raw, version, [0.; 4])
        };
        let (raw, version, reserve_layout) = if version == 26 {
            let (base, trailer) = raw.split_at(raw.len().checked_sub(10)?);
            let (&version, layout) = trailer.split_first()?;
            if base.len() < 85 || !matches!(version, 2..=25) || layout.iter().any(|slot| *slot > 2)
            {
                return None;
            }
            (base, version, Some(layout.try_into().ok()?))
        } else {
            (raw, version, None)
        };
        let (raw, version, remembered_mount) = if version == 25 {
            let (base, trailer) = raw.split_at(raw.len().checked_sub(17)?);
            let version = trailer[0];
            if base.len() < 85 || !matches!(version, 2..=24) {
                return None;
            }
            (base, version, Some(trailer[1..].try_into().ok()?))
        } else {
            (raw, version, None)
        };
        let (raw, version, formation_index) = if version == 24 {
            let (base, trailer) = raw.split_at(raw.len().checked_sub(3)?);
            let version = trailer[0];
            if base.len() < 85 || !matches!(version, 2..=23) {
                return None;
            }
            (
                base,
                version,
                Some(u16::from_le_bytes(trailer[1..].try_into().ok()?)),
            )
        } else {
            (raw, version, None)
        };
        let (raw, version, army_leader) = if version == 23 {
            let (base, trailer) = raw.split_at(raw.len().checked_sub(25)?);
            let version = trailer[0];
            if base.len() < 85 || !matches!(version, 2..=22) {
                return None;
            }
            let leader = trailer[1..17].try_into().ok()?;
            let epoch = u64::from_le_bytes(trailer[17..25].try_into().ok()?);
            (base, version, Some((leader, epoch)))
        } else {
            (raw, version, None)
        };
        let (raw, version, ownership_epoch) = if version == 22 {
            let (base, trailer) = raw.split_at(raw.len().checked_sub(9)?);
            let version = trailer[0];
            let epoch = u64::from_le_bytes(trailer[1..].try_into().ok()?);
            if base.len() < 85 || !matches!(version, 2..=21) || epoch == 0 {
                return None;
            }
            (base, version, epoch)
        } else {
            (raw, version, 0)
        };
        let (raw, version, upkeep) = if version == 21 {
            let end = raw.len().checked_sub(2)?;
            let length = usize::from(u16::from_le_bytes(raw[end..].try_into().ok()?));
            let start = end.checked_sub(length)?;
            let (base, trailer) = raw[..end].split_at(start);
            let (&version, data) = trailer.split_first()?;
            if base.len() < 85 || !matches!(version, 2..=20) {
                return None;
            }
            (base, version, Some(crate::upkeep::Upkeep::decode(data)?))
        } else {
            (raw, version, None)
        };
        let village_guard = version == 20;
        let (raw, version) = if village_guard {
            let (&version, base) = raw.split_last()?;
            if base.len() < 85 || !matches!(version, 6..=19) {
                return None;
            }
            (base, version)
        } else {
            (raw, version)
        };
        let mut spare_equipment = Vec::new();
        let (raw, outer_version) = if version == 19 {
            let end = raw.len().checked_sub(2)?;
            let length = usize::from(u16::from_le_bytes(raw[end..].try_into().ok()?));
            let start = end.checked_sub(length)?;
            let (base, trailer) = raw[..end].split_at(start);
            let (&version, mut items) = trailer.split_first()?;
            if base.len() < 85 || !matches!(version, 6..=18) || items.is_empty() {
                return None;
            }
            while !items.is_empty() {
                let length = usize::from(u16::from_le_bytes(items.get(..2)?.try_into().ok()?));
                if length == 0 || length > MAX_EQUIPMENT_ITEM_BYTES || spare_equipment.len() == 9 {
                    return None;
                }
                let item = items.get(2..2 + length)?;
                item_id(item)?;
                spare_equipment.push(item.to_vec());
                items = &items[2 + length..];
            }
            (base, version)
        } else {
            (raw, version)
        };
        let (raw, outer, retained_faction) = if outer_version == 18 {
            let (&length, rest) = raw.split_last()?;
            let start = rest.len().checked_sub(usize::from(length) + 1)?;
            let (base, trailer) = rest.split_at(start);
            let (&version, name) = trailer.split_first()?;
            if base.len() < 85
                || !matches!(version, 6..=17)
                || name.is_empty()
                || name.len() > 32
                || !name
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
            {
                return None;
            }
            (
                base,
                version,
                Some(std::str::from_utf8(name).ok()?.to_owned()),
            )
        } else {
            (raw, outer_version, None)
        };
        let mut food_reserve = Vec::new();
        let (raw, version) = if outer == 17 {
            let end = raw.len().checked_sub(2)?;
            let length = u16::from_le_bytes(raw[end..].try_into().ok()?) as usize;
            let start = end.checked_sub(length)?;
            let (base, trailer) = raw[..end].split_at(start);
            let (&version, mut items) = trailer.split_first()?;
            if base.len() < 85 || !matches!(version, 6..=16) {
                return None;
            }
            while !items.is_empty() {
                let length = u16::from_le_bytes(items.get(..2)?.try_into().ok()?) as usize;
                if length == 0 || length > MAX_EQUIPMENT_ITEM_BYTES || food_reserve.len() == 8 {
                    return None;
                }
                let item = items.get(2..2 + length)?;
                item_id(item)?;
                stack_count(item)?;
                food_reserve.push(item.to_vec());
                items = &items[2 + length..];
            }
            (base, version)
        } else {
            (raw, outer)
        };
        if spare_equipment.len() + food_reserve.len() > 9 {
            return None;
        }
        let (raw, payment_version, payment_ticks, payment_credit) = if version == 16 {
            let (base, trailer) = raw.split_at(raw.len().checked_sub(7)?);
            let version = trailer[0];
            let ticks = u32::from_le_bytes(trailer[1..5].try_into().ok()?);
            let credit = u16::from_le_bytes(trailer[5..7].try_into().ok()?);
            if base.len() < 85 || !matches!(version, 6..=15) || ticks > 1453 * 1200 || credit > 1453
            {
                return None;
            }
            (base, version, ticks, credit)
        } else {
            (raw, version, 0, 0)
        };
        let force_shield = payment_version == 15;
        let (raw, outer_version) = if force_shield {
            let (&version, base) = raw.split_last()?;
            if base.len() < 85 || !matches!(version, 6..=14) {
                return None;
            }
            (base, version)
        } else {
            (raw, payment_version)
        };
        let had_horse = outer_version == 14;
        let (raw, wire_version) = if had_horse {
            let (&version, base) = raw.split_last()?;
            if base.len() < 85 || !matches!(version, 6..=13) {
                return None;
            }
            (base, version)
        } else {
            (raw, outer_version)
        };
        let (raw, target_version, target_order) = if wire_version == 13 {
            let end = raw
                .len()
                .checked_sub(1 + crate::orders::TargetOrder::SIZE)?;
            let (base, trailer) = raw.split_at(end);
            if base.len() < 85 || !matches!(trailer[0], 6 | 9) {
                return None;
            }
            (
                base,
                trailer[0],
                Some(crate::orders::TargetOrder::decode(&trailer[1..])?),
            )
        } else {
            (raw, wire_version, None)
        };
        let (raw, version, formation) = if wire_version == 12 {
            let end = raw.len().checked_sub(17)?;
            let (base, trailer) = raw.split_at(end);
            let version = trailer[0];
            if base.len() < 85 || !matches!(version, 6 | 9) {
                return None;
            }
            let offset = [
                f64::from_le_bytes(trailer[1..9].try_into().ok()?),
                f64::from_le_bytes(trailer[9..17].try_into().ok()?),
            ];
            if !offset
                .iter()
                .all(|v| v.is_finite() && v.abs() < 30_000_000.)
            {
                return None;
            }
            (base, version, Some(offset))
        } else {
            (raw, target_version, None)
        };
        let class = Class::deserialize(raw[3])?;
        if had_horse && !matches!(class, Class::Horseman | Class::Nomad) {
            return None;
        }
        let owner = match raw[4] {
            0 => None,
            1 => Some(raw[5..21].try_into().ok()?),
            _ => return None,
        };
        if owner.is_some() && retained_faction.is_some() {
            return None;
        }
        if army_leader.is_some() && owner.is_none() {
            return None;
        }
        if village_guard
            && (owner.is_some()
                || !matches!(
                    class,
                    Class::Recruit | Class::Shieldman | Class::Bowman | Class::Crossbowman
                ))
        {
            return None;
        }
        let group = match raw[21] {
            0 => None,
            1 => Some(raw[22..38].try_into().ok()?),
            _ => return None,
        };
        let order = Order::decode(raw[38])?;
        if formation.is_some() && (owner.is_none() || order != Order::Follow) {
            return None;
        }
        if hold_formation && (owner.is_none() || order != Order::HoldHere) {
            return None;
        }
        if target_order.is_some_and(|target| owner.is_none() || target.order() != order) {
            return None;
        }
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
        let hunger = raw[74];
        let morale = raw[75];
        let cost = u16::from_le_bytes(raw[76..78].try_into().ok()?);
        let upkeep_ticks = u32::from_le_bytes(raw[78..82].try_into().ok()?);
        let color = raw[82];
        let source_len = usize::from(u16::from_le_bytes(raw[83..85].try_into().ok()?));
        if source_len > 60_000 || raw.len() < 85 + source_len {
            return None;
        }
        let original_villager = (source_len != 0).then(|| raw[85..85 + source_len].to_vec());
        let mut equipment = [None, None, None, None, None, None];
        let mut arrows = 0;
        let mut hunger_sixtieths = 0;
        let mut morale_quarters = 0;
        let mut move_target = None;
        let mut patrol = None;
        let mut mission = None;
        let mut noble = None;
        let mut route = None;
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
            if version >= 4 {
                arrows = *raw.get(cursor)?;
                cursor += 1;
                if arrows > 64 {
                    return None;
                }
            }
            if version >= 5 {
                let fraction = *raw.get(cursor)?;
                morale_quarters = *raw.get(cursor + 1)?;
                cursor += 2;
                let limit = if version == 5 { 10 } else { 60 };
                if fraction >= limit
                    || morale_quarters >= 4
                    || (hunger == 100 && fraction != 0)
                    || (morale == 100 && morale_quarters != 0)
                {
                    return None;
                }
                hunger_sixtieths = if version == 5 { fraction * 6 } else { fraction };
            }
            let mut noble_patrol = false;
            let has_move = if matches!(version, 9 | 10) {
                let flag = *raw.get(cursor)?;
                cursor += 1;
                match flag {
                    0 => false,
                    1 => true,
                    2 if version == 10 => {
                        noble_patrol = true;
                        false
                    }
                    _ => return None,
                }
            } else {
                version == 7
            };
            if has_move {
                let mut target = [0i32; 3];
                for coordinate in &mut target {
                    *coordinate = i32::from_le_bytes(raw.get(cursor..cursor + 4)?.try_into().ok()?);
                    cursor += 4;
                }
                if order != Order::Wander || target.iter().any(|n| n.unsigned_abs() >= 30_000_000) {
                    return None;
                }
                move_target = Some(target);
            }
            if version == 8 {
                if owner.is_some() || group.is_none() {
                    return None;
                }
                patrol = Some(crate::patrols::Patrol::decode(raw.get(cursor..)?)?);
                cursor = raw.len();
            }
            if version == 9 {
                mission = Some(crate::special::Mission::decode(
                    class,
                    owner?,
                    raw.get(cursor..)?,
                )?);
                cursor = raw.len();
            }
            if version == 10 {
                if class != Class::Noble || owner.is_some() {
                    return None;
                }
                let end = cursor + crate::noble::Trader::encoded_size(*raw.get(cursor)?);
                noble = Some(crate::noble::Trader::decode(raw.get(cursor..end)?)?);
                cursor = end;
                if noble_patrol {
                    group?;
                    patrol = Some(crate::patrols::Patrol::decode(raw.get(cursor..)?)?);
                    cursor = raw.len();
                }
            }
            if version == 11 {
                if !matches!(class, Class::PatrolLeader | Class::Captain)
                    || owner.is_none()
                    || order != Order::Wander
                    || original_villager.is_some()
                {
                    return None;
                }
                route = Some(crate::routes::ActiveRoute::decode(raw.get(cursor..)?)?);
                cursor = raw.len();
            }
            if cursor != raw.len() {
                return None;
            }
        }
        // Accept progress earned under any supported threshold, even after a
        // restart with a lower threshold (AbstractRecruitEntity.java:1626-1640).
        if level == 0
            || level > crate::config::MAX_XP_LEVEL
            || xp > crate::config::MAX_XP_THRESHOLD
            || hunger > 100
            || morale > 100
        {
            return None;
        }
        Some(Self {
            class,
            owner,
            ownership_epoch,
            army_leader,
            retained_faction,
            group,
            order,
            aggression,
            anchor,
            move_target,
            xp,
            level,
            kills,
            hunger,
            morale,
            hunger_sixtieths,
            morale_quarters,
            cost,
            upkeep_ticks,
            upkeep,
            payment_ticks,
            payment_credit,
            food_reserve,
            spare_equipment,
            reserve_layout,
            color,
            equipment,
            arrows,
            original_villager,
            patrol,
            mission,
            noble,
            route,
            formation,
            hold_formation,
            formation_index,
            target_order,
            remembered_mount,
            had_horse,
            force_shield,
            village_guard,
            spawn_bonuses,
        })
    }
}

pub(crate) fn armor_piece(id: &str, slot: usize) -> (f64, f64) {
    // Do not infer armor from arbitrary custom item names or skulls.
    let Some(id) = id.strip_prefix("minecraft:") else {
        return (0.0, 0.0);
    };
    let suffix = match slot {
        2 => "_boots",
        3 => "_leggings",
        4 => "_chestplate",
        5 => "_helmet",
        _ => return (0.0, 0.0),
    };
    let Some(material) = id.strip_suffix(suffix) else {
        return (0.0, 0.0);
    };
    let (head, chest, legs, feet, toughness) = if material == "netherite" {
        (3.0, 8.0, 6.0, 3.0, 3.0)
    } else if material == "diamond" {
        (3.0, 8.0, 6.0, 3.0, 2.0)
    } else if material == "iron" {
        (2.0, 6.0, 5.0, 2.0, 0.0)
    } else if material == "chainmail" {
        (2.0, 5.0, 4.0, 1.0, 0.0)
    } else if material == "golden" {
        (2.0, 5.0, 3.0, 1.0, 0.0)
    } else if material == "leather" {
        (1.0, 3.0, 2.0, 1.0, 0.0)
    } else if material == "turtle" {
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
    fn spawn_modifiers_roundtrip_and_reject_unknown_values() {
        let mut recruit = Recruit::new(Class::Recruit, [0., 64., 0.]);
        let legacy = recruit.encode();
        assert_eq!(Recruit::decode(&legacy).unwrap().spawn_bonuses, [0.; 4]);
        recruit.spawn_bonuses = [0.21, 0.49, 0.02, 0.09];
        assert_eq!(Recruit::decode(&recruit.encode()), Some(recruit.clone()));
        recruit.spawn_bonuses[1] = 0.5;
        assert!(Recruit::decode(&recruit.encode()).is_none());
    }

    #[test]
    fn unpaid_release_retains_faction_and_food_until_rehired() {
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        assert!(recruit.hire([1; 16], [0.; 3]));
        recruit.group = Some([1; 16]);
        recruit.food_reserve.push(stack("minecraft:bread").unwrap());
        assert!(recruit.release(Some("red".into())));
        let mut restored = Recruit::decode(&recruit.encode()).unwrap();
        assert_eq!(restored, recruit);
        assert_eq!(restored.owner, None);
        assert_eq!(restored.group, None);
        assert!(restored.hire([2; 16], [0.; 3]));
        assert_eq!(restored.retained_faction, None);
        assert_eq!(restored.food_reserve.len(), 1);
    }

    #[test]
    fn payroll_preserves_credit_and_elapsed_time_and_penalizes_only_when_due() {
        let rules = crate::config::PaymentRules {
            enabled: true,
            interval_ticks: 40,
            amount: 2,
            ..Default::default()
        };
        let mut recruit = Recruit::new(Class::Horseman, [0.; 3]);
        assert_eq!(recruit.advance_payment(rules), None);
        assert!(recruit.hire([1; 16], [0.; 3]));
        recruit.had_horse = true;
        recruit.force_shield = true;
        assert_eq!(recruit.prepay(3), 3);
        assert_eq!(recruit.advance_payment(rules), None);
        let mut recruit = Recruit::decode(&recruit.encode()).unwrap();
        assert!(recruit.had_horse && recruit.force_shield);
        assert_eq!(recruit.advance_payment(rules), Some(true));
        assert_eq!(recruit.payment_credit, 1);
        assert_eq!(recruit.advance_payment(rules), None);
        assert_eq!(recruit.advance_payment(rules), Some(false));
        recruit.unpaid_morale_loss();
        assert_eq!(recruit.morale, 35);
        assert_eq!(recruit.payment_credit, 1);
    }

    #[test]
    fn forced_shield_order_survives_reload_and_ownership_changes_clear_it() {
        let mut recruit = Recruit::new(Class::Horseman, [0.; 3]);
        assert!(recruit.hire([1; 16], [0.; 3]));
        recruit.had_horse = true;
        recruit.force_shield = true;
        let mut restored = Recruit::decode(&recruit.encode()).unwrap();
        assert!(restored.force_shield);
        assert!(restored.had_horse);
        assert!(restored.transfer([1; 16], [2; 16]));
        assert!(!restored.force_shield);
        assert!(!Recruit::decode(&restored.encode()).unwrap().force_shield);
    }

    #[test]
    fn formation_slot_survives_reload_and_clears_on_move() {
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        assert!(recruit.hire([1; 16], [0.; 3]));
        recruit.order = Order::Follow;
        recruit.formation = Some([2.5, -3.]);
        recruit.formation_index = Some(7);
        let mut restored = Recruit::decode(&recruit.encode()).unwrap();
        assert!(
            restored
                .formation
                .is_some_and(|slot| (slot[0] - 2.5).abs() < 1e-9 && (slot[1] + 3.).abs() < 1e-9)
        );
        restored.move_to([1, 2, 3]);
        assert!(restored.formation.is_none());
        assert_eq!(
            Recruit::decode(&restored.encode()).unwrap().formation_index,
            Some(7)
        );
    }

    #[test]
    fn holding_a_formation_survives_reload_and_clears_on_new_orders() {
        let mut recruit = Recruit::new(Class::Recruit, [0., 64., 0.]);
        assert!(recruit.hire([1; 16], [0., 64., 0.]));
        recruit.order = Order::HoldHere;
        recruit.hold_formation = true;
        recruit.formation_index = Some(4);
        recruit.spawn_bonuses = [0.4, 0.4, 0.05, 0.05];

        let mut loaded = Recruit::decode(&recruit.encode()).unwrap();
        assert!(loaded.hold_formation);
        assert_eq!(loaded.formation_index, Some(4));
        assert_eq!(loaded.spawn_bonuses, recruit.spawn_bonuses);
        loaded.move_to([1, 64, 0]);
        assert!(!Recruit::decode(&loaded.encode()).unwrap().hold_formation);
    }

    #[test]
    fn exact_pinned_hiring_prices_and_registered_classes() {
        assert_eq!(CLASSES.len(), 12);
        assert_eq!(Class::Recruit.profile().hire_cost, 4);
        assert_eq!(Class::Bowman.profile().hire_cost, 6);
        assert_eq!(Class::Crossbowman.profile().hire_cost, 8);
        assert_eq!(Class::Shieldman.profile().hire_cost, 10);
        assert_eq!(Class::Horseman.profile().hire_cost, 20);
        assert_eq!(Class::Nomad.profile().hire_cost, 19);
        assert_eq!(Class::Messenger.profile().hire_cost, 32);
        assert_eq!(Class::Scout.profile().hire_cost, 32);
        assert_eq!(Class::SiegeEngineer.profile().hire_cost, 48);
        assert_eq!(Class::Noble.profile().hire_cost, 64);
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
            recruit.hunger = 40;
            recruit.morale = 90;
            recruit.color = 14;
            let serialized = recruit.encode();
            assert_eq!(
                serialized.len(),
                100 + recruit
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
    fn move_order_preserves_previous_post_until_horizontal_arrival() {
        let mut unit = Recruit::new(Class::Recruit, [1., 64., 2.]);
        assert!(unit.hire([5; 16], [1., 64., 2.]));
        unit.move_to([20, 70, 30]);
        assert_eq!(unit.anchor, [1., 64., 2.]);
        let mut unit = Recruit::decode(&unit.encode()).unwrap();
        assert_eq!(unit.move_target, Some([20, 70, 30]));
        assert!(!unit.finish_move([21., 70., 33.]));
        assert!(unit.finish_move([21., 65., 32.]));
        assert_eq!(unit.order, Order::Hold);
        assert_eq!(unit.anchor, [21., 65., 32.]);
        assert_eq!(unit.move_target, None);
        assert_eq!(Recruit::decode(&unit.encode()), Some(unit.clone()));
        unit.move_to([40, 70, 50]);
        unit.cycle_order([0.; 3]);
        assert_eq!(unit.move_target, None);
    }

    #[test]
    fn entering_raid_cancels_movement_and_preserves_saved_post() {
        let mut unit = Recruit::new(Class::Recruit, [1., 64., 2.]);
        unit.order = Order::Follow;
        unit.set_aggression(Aggression::Raid);
        assert_eq!(unit.order, Order::Wander);
        unit.set_aggression(Aggression::Aggressive);
        unit.move_to([20, 70, 30]);
        unit.set_aggression(Aggression::Raid);
        let mut restored = Recruit::decode(&unit.encode()).unwrap();
        assert_eq!(restored.aggression, Aggression::Raid);
        assert_eq!(restored.order, Order::Wander);
        assert_eq!(restored.move_target, None);
        assert!(
            restored
                .anchor
                .iter()
                .zip([1., 64., 2.])
                .all(|(a, b)| (*a - b).abs() < 1e-9)
        );
        restored.order = Order::Follow;
        restored.set_aggression(Aggression::Raid);
        assert_eq!(restored.order, Order::Follow);
    }

    #[test]
    fn aggression_transitions_clear_targets_only_on_entering_neutral_or_passive() {
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        unit.aggression = Aggression::Neutral;
        assert!(!unit.set_aggression(Aggression::Neutral));
        assert!(!unit.set_aggression(Aggression::Aggressive));
        assert!(unit.set_aggression(Aggression::Neutral));
        assert!(!unit.set_aggression(Aggression::Raid));
        assert!(unit.set_aggression(Aggression::Passive));
        assert!(!unit.set_aggression(Aggression::Passive));
        assert!(unit.set_aggression(Aggression::Neutral));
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
    fn returning_recruit_cycles_to_wander_without_changing_saved_post() {
        let post = [12., 64., 12.];
        let mut unit = Recruit::new(Class::Recruit, post);
        unit.order = Order::Return;
        unit.cycle_order([8., 64., 8.]);
        assert_eq!(unit.order, Order::Wander);
        assert!(
            unit.anchor
                .iter()
                .zip(post)
                .all(|(a, b)| (a - b).abs() < 1e-9)
        );
    }

    #[test]
    fn spawn_hunger_is_half_full_and_hiring_preserves_it_across_reload() {
        for class in CLASSES {
            let mut unit = Recruit::new(class, [0.; 3]);
            assert_eq!((unit.hunger, unit.hunger_sixtieths), (50, 0));
            unit.adjust_hunger(-1);
            let mut unit = Recruit::decode(&unit.encode()).unwrap();
            assert!(unit.hire([1; 16], [0.; 3]));
            assert_eq!((unit.hunger, unit.hunger_sixtieths), (49, 59));
        }
    }

    #[test]
    fn hiring_preserves_morale_across_dismissal_and_reload() {
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        assert_eq!((unit.morale, unit.morale_quarters), (50, 0));
        assert!(unit.hire([1; 16], [0.; 3]));
        assert_eq!((unit.morale, unit.morale_quarters), (50, 0));
        unit.adjust_morale(-79);
        assert!(unit.dismiss());
        let mut unit = Recruit::decode(&unit.encode()).unwrap();
        assert!(unit.hire([2; 16], [0.; 3]));
        assert_eq!((unit.morale, unit.morale_quarters), (30, 1));
    }

    #[test]
    fn xp_levels_up_without_overflow_or_exceeding_the_source_cap() {
        let mut unit = Recruit::new(Class::Captain, [0., 65., 0.]);
        for _ in 0..80_000 {
            unit.reward_kill("minecraft:zombie", None);
        }
        assert_eq!(unit.level, 20);
        assert_eq!(unit.xp, 0);
        assert_eq!(unit.kills, 80_000);
        assert!(Recruit::decode(&unit.encode()).is_some());
    }

    #[test]
    fn custom_xp_threshold_preserves_progress_across_reload_and_resets_on_level_up() {
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        assert!(!unit.gain_xp(499, 500, None));
        unit = Recruit::decode(&unit.encode()).unwrap();
        assert_eq!((unit.xp, unit.level), (499, 1));
        assert!(unit.gain_xp(5, 500, None));
        assert_eq!((unit.xp, unit.level), (0, 2));

        assert!(!unit.gain_xp(49, 50, None));
        assert!(unit.gain_xp(1, 50, None));
        assert_eq!((unit.xp, unit.level), (0, 3));
        assert!(!unit.gain_xp(14_529, 14_530, None));
        unit = Recruit::decode(&unit.encode()).unwrap();
        assert!(unit.gain_xp(1, 250, None));
        assert_eq!((unit.xp, unit.level), (0, 4));
        unit.xp = 14_531;
        assert!(Recruit::decode(&unit.encode()).is_none());
    }

    #[test]
    fn configurable_level_cap_allows_higher_levels_and_preserves_saved_progress() {
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        unit.level = 20;
        assert!(unit.gain_xp_with_cap(250, 250, 21, None));
        assert_eq!((unit.level, unit.xp), (21, 0));
        unit = Recruit::decode(&unit.encode()).unwrap();
        assert!(unit.gain_xp_with_cap(250, 250, 21, None));
        assert_eq!((unit.level, unit.xp), (21, 0));
        assert!(unit.gain_xp_with_cap(250, 250, 10, None));
        assert_eq!((unit.level, unit.xp), (10, 0));
        unit.level = crate::config::MAX_XP_LEVEL;
        assert!(Recruit::decode(&unit.encode()).is_some());
        unit.level += 1;
        assert!(Recruit::decode(&unit.encode()).is_none());
    }

    #[test]
    fn combat_xp_uses_source_kill_rewards_and_resets_overflow() {
        // AbstractRecruitEntity.java:1425-1428,1630-1639,1809-1845.
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        unit.morale = 30;
        assert!(!unit.reward_kill("minecraft:zombie", None));
        assert_eq!((unit.xp, unit.morale, unit.kills), (5, 31, 1));
        assert!(!unit.reward_kill("minecraft:pillager", None));
        assert_eq!((unit.xp, unit.morale), (15, 34));
        assert!(!unit.reward_kill("minecraft:wither", None));
        assert_eq!((unit.xp, unit.morale), (119, 44));
        assert!(unit.reward_kill("minecraft:ender_dragon", None));
        assert_eq!((unit.xp, unit.level, unit.morale), (0, 2, 99));
        unit.xp = 249;
        assert!(unit.reward_melee_attempt(None));
        assert_eq!((unit.xp, unit.level, unit.morale), (0, 3, 100));
        unit.level = 20;
        unit.xp = 249;
        assert!(unit.reward_melee_attempt(None));
        assert_eq!((unit.xp, unit.level), (0, 20));
    }

    #[test]
    fn iron_golem_kills_preserve_fractional_morale_below_full() {
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        for (morale, quarters, expected) in [(99, 3, (99, 3)), (50, 0, (50, 0)), (100, 0, (99, 0))]
        {
            unit.morale = morale;
            unit.morale_quarters = quarters;
            unit.xp = 0;
            unit.reward_kill("minecraft:iron_golem", None);
            assert_eq!((unit.morale, unit.morale_quarters), expected);
            assert_eq!(unit.xp, 54);
        }
    }

    #[test]
    fn permitted_player_kills_grant_the_source_bonus() {
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        unit.morale = 30;
        assert!(!unit.reward_kill("minecraft:player", None));
        assert_eq!((unit.xp, unit.morale, unit.kills), (50, 40, 1));
    }

    #[test]
    fn ownership_transfer_preserves_the_recruit_and_clears_old_group_and_orders() {
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        assert!(unit.hire([1; 16], [0.; 3]));
        unit.group = Some([2; 16]);
        unit.color = 14;
        unit.xp = 42;
        unit.cost = 21;
        unit.original_villager = Some(vec![1]);
        unit.move_to([10, 64, 10]);
        unit.aggression = Aggression::Aggressive;
        unit.upkeep_ticks = 100;
        let before = unit.clone();
        assert!(!unit.transfer([3; 16], [4; 16]));
        assert!(!unit.transfer([1; 16], [1; 16]));
        assert_eq!(unit, before);
        assert!(unit.transfer([1; 16], [4; 16]));
        let unit = Recruit::decode(&unit.encode()).unwrap();
        assert_eq!(unit.owner, Some([4; 16]));
        assert_eq!(unit.group, None);
        assert_eq!(unit.color, 0);
        assert_eq!(unit.order, Order::Follow);
        assert_eq!(unit.aggression, Aggression::Neutral);
        assert_eq!(unit.move_target, None);
        assert_eq!(unit.upkeep_ticks, 0);
        assert_eq!(unit.xp, before.xp);
        assert_eq!(unit.cost, before.cost);
        assert_eq!(unit.equipment, before.equipment);
        assert_eq!(unit.original_villager, before.original_villager);
    }

    #[test]
    fn dismissed_standalone_recruit_can_be_rehired_after_reload() {
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        assert!(unit.hire([1; 16], [0.; 3]));
        unit.group = Some([2; 16]);
        let shield = stack("minecraft:shield").unwrap();
        unit.equipment[1] = Some(shield.clone());
        unit.xp = 42;
        unit.move_to([10, 64, 10]);
        assert!(unit.dismiss());
        let mut unit = Recruit::decode(&unit.encode()).unwrap();
        assert_eq!(unit.owner, None);
        assert_eq!(unit.group, None);
        assert_eq!(unit.move_target, None);
        assert_eq!(unit.cost, 20);
        assert_eq!(unit.xp, 42);
        assert_eq!(unit.equipment[1], Some(shield));
        assert!(!unit.dismiss());
        assert!(unit.hire([3; 16], [1., 64., 1.]));
        assert_eq!(unit.owner, Some([3; 16]));
        assert_eq!(unit.cost, 20);
        unit.original_villager = Some(vec![1]);
        assert!(!unit.dismiss());
        assert_eq!(unit.owner, Some([3; 16]));
    }

    #[test]
    fn xp_threshold_recalculates_persisted_hire_cost() {
        // AbstractRecruitEntity.java:1630–1661.
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        unit.equipment[1] = stack("minecraft:shield");
        unit.equipment[2] = stack("minecraft:diamond_boots");
        unit.xp = 248;
        assert!(!unit.reward_melee_attempt(None));
        assert_eq!(unit.cost, 4);
        assert!(unit.reward_melee_attempt(None));
        // Previous cost 4 + shield 10 + weapon 4 + armor 6 + level 4.
        assert_eq!(unit.cost, 28);
        let mut unit = Recruit::decode(&unit.encode()).unwrap();
        unit.equipment[1] = None;
        unit.equipment[2] = None;
        unit.level = 20;
        unit.xp = 249;
        assert!(unit.reward_melee_attempt(None));
        assert_eq!(unit.cost, 72);
    }

    #[test]
    fn earned_hire_cost_can_exceed_the_configured_starting_price_limit() {
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        unit.cost = 1450;
        assert!(unit.gain_xp_with_cap(250, 250, 20, None));
        assert_eq!(unit.cost, 1458);
        let mut unit = Recruit::decode(&unit.encode()).unwrap();
        assert_eq!(unit.cost, 1458);
        unit.cost = u16::MAX - 1;
        unit.recalculate_cost();
        assert_eq!(Recruit::decode(&unit.encode()).unwrap().cost, u16::MAX);
    }

    #[test]
    fn level_bonuses_follow_previous_level_and_survive_reload() {
        // AbstractRecruitEntity.java:891–903,1433–1443.
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        assert_eq!(unit.level_bonuses(), (0., 0., 0., 0.));
        unit.level = 10;
        unit.xp = 249;
        assert!(unit.reward_melee_attempt(None));
        assert_eq!(unit.level, 11);
        let (health, damage, knockback, speed) = unit.level_bonuses();
        assert_eq!(health, 20.);
        assert!((damage - 0.30).abs() < 0.00001);
        assert!((knockback - 0.012).abs() < 0.00001);
        assert!((speed - 0.025).abs() < 0.00001);
        unit.xp = 249;
        assert!(unit.reward_melee_attempt(None));
        let next = Recruit::decode(&unit.encode()).unwrap().level_bonuses();
        assert_eq!(next, (22., damage, knockback, speed));
        unit.level = 20;
        unit.xp = 249;
        assert!(unit.reward_melee_attempt(None));
        assert_eq!(unit.level_bonuses(), (38., damage, knockback, speed));
    }

    #[test]
    fn hurt_morale_decrements_by_quarters_and_survives_reload() {
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        unit.morale = 20;
        assert!(unit.record_hurt());
        unit = Recruit::decode(&unit.encode()).unwrap();
        assert_eq!((unit.morale, unit.morale_quarters), (19, 3));
        unit.morale = 0;
        unit.morale_quarters = 1;
        assert!(unit.record_hurt());
        assert!(!unit.record_hurt());
        assert_eq!((unit.morale, unit.morale_quarters), (0, 0));
    }

    #[test]
    fn melee_needs_accumulate_across_saves_and_clamp_at_bounds() {
        // AbstractRecruitEntity.java:1425-1429.
        let mut unit = Recruit::new(Class::Recruit, [0.; 3]);
        unit.morale = 35;
        for _ in 0..3 {
            assert!(!unit.reward_melee_attempt(None));
        }
        assert_eq!((unit.hunger, unit.hunger_sixtieths), (49, 42));
        assert_eq!((unit.morale, unit.morale_quarters), (35, 3));
        let encoded = unit.encode();
        unit = Recruit::decode(&encoded).unwrap();
        unit.reward_melee_attempt(None);
        assert_eq!((unit.morale, unit.morale_quarters), (36, 0));
        for _ in 0..6 {
            unit.reward_melee_attempt(None);
        }
        assert_eq!((unit.hunger, unit.hunger_sixtieths), (49, 0));
        unit.hunger = 0;
        unit.morale = 100;
        unit.morale_quarters = 0;
        unit.reward_melee_attempt(None);
        assert_eq!((unit.hunger, unit.hunger_sixtieths), (0, 0));
        assert_eq!((unit.morale, unit.morale_quarters), (100, 0));

        let mut legacy = encoded.clone();
        legacy.truncate(legacy.len() - 2);
        legacy[2] = 4;
        let decoded = Recruit::decode(&legacy).unwrap();
        assert_eq!((decoded.hunger_sixtieths, decoded.morale_quarters), (0, 0));
        let mut corrupt = encoded;
        *corrupt.last_mut().unwrap() = 4;
        assert!(Recruit::decode(&corrupt).is_none());
    }

    #[test]
    fn survival_needs_do_not_advance_while_unloaded_or_kill_by_default() {
        let mut soldier = Recruit::new(Class::Recruit, [0., 64., 0.]);
        assert!(soldier.hire([1; 16], [0., 64., 0.]));
        soldier.order = Order::Hold;
        for _ in 0..200 {
            soldier.update_morale(false);
            for _ in 0..60 {
                soldier.needs_interval();
            }
        }
        assert_eq!(soldier.hunger, 0);
        assert!(soldier.morale < 100);
        assert_eq!(soldier.upkeep_ticks, 240_000);
        let frozen = soldier.clone();
        assert_eq!(Recruit::decode(&soldier.encode()), Some(frozen));
        soldier.morale = 10;
        assert_eq!(soldier.attack_multiplier(), 0.5);
        soldier.morale = 30;
        assert_eq!(soldier.attack_multiplier(), 0.8);
        soldier.morale = 95;
        assert_eq!(soldier.attack_multiplier(), 1.1);
        let mut noble = Recruit::new(Class::Noble, [0., 64., 0.]);
        assert!(!noble.needs_interval());
        assert_eq!(noble.hunger, 50);
    }

    #[test]
    fn hunger_tracks_each_seconds_order_and_migrates_legacy_fractions() {
        // AbstractRecruitEntity.java:1563–1579; RecruitEatGoal.java:28–36.
        let mut soldier = Recruit::new(Class::Recruit, [0.; 3]);
        soldier.order = Order::Hold;
        for _ in 0..30 {
            assert!(soldier.needs_interval());
        }
        assert_eq!((soldier.hunger, soldier.hunger_sixtieths), (49, 30));
        let mut legacy = soldier.encode();
        legacy[2] = 5;
        let fraction_index = legacy.len() - 2;
        legacy[fraction_index] = 5;
        assert_eq!(Recruit::decode(&legacy), Some(soldier.clone()));
        legacy[fraction_index] = 10;
        assert!(Recruit::decode(&legacy).is_none());
        soldier.order = Order::Follow;
        for _ in 0..30 {
            soldier = Recruit::decode(&soldier.encode()).unwrap();
            assert!(soldier.needs_interval());
        }
        assert_eq!((soldier.hunger, soldier.hunger_sixtieths), (48, 30));
        assert_eq!(soldier.upkeep_ticks, 1200);
    }

    #[test]
    fn morale_uses_source_thresholds_and_original_value_for_each_condition() {
        // AbstractRecruitEntity.java:1509–1532,1622–1628.
        let mut soldier = Recruit::new(Class::Recruit, [0., 64., 0.]);
        assert!(soldier.hire([1; 16], [0., 64., 0.]));
        for (hunger, morale, healthy, expected) in [
            (89, 36, false, 35),
            (89, 35, false, 35),
            (90, 64, false, 66),
            (90, 65, false, 65),
            (1, 36, false, 33),
            (2, 36, false, 35),
            (0, 1, false, 0),
            (0, 36, true, 35),
            (50, 34, true, 36),
        ] {
            soldier.hunger = hunger;
            soldier.morale = morale;
            assert_eq!(soldier.update_morale(healthy), morale != expected);
            assert_eq!(soldier.morale, expected);
        }
        soldier.owner = None;
        soldier.hunger = 0;
        soldier.morale = 40;
        assert!(!soldier.update_morale(false));
        let mut noble = Recruit::new(Class::Noble, [0., 64., 0.]);
        noble.morale = 10;
        assert!(!noble.update_morale(true));
    }

    #[test]
    fn eating_requires_source_hunger_or_idle_injury_thresholds() {
        let mut soldier = Recruit::new(Class::Recruit, [0., 64., 0.]);
        assert!(soldier.needs_to_eat(20., 20., true));
        soldier.hunger_sixtieths = 1;
        assert!(!soldier.needs_to_eat(20., 20., false));
        soldier.hunger = 70;
        soldier.hunger_sixtieths = 0;
        assert!(!soldier.needs_to_eat(19., 20., false));
        soldier.owner = Some([1; 16]);
        assert!(soldier.needs_to_eat(19., 20., false));
        assert!(!soldier.needs_to_eat(19., 20., true));
        soldier.hunger_sixtieths = 1;
        assert!(!soldier.needs_to_eat(19., 20., false));
        soldier.hunger = 100;
        soldier.hunger_sixtieths = 0;
        assert!(soldier.needs_to_eat(6., 20., false));
        assert!(!soldier.needs_to_eat(6., 20., true));
        assert!(!soldier.needs_to_eat(7., 20., false));
    }

    #[test]
    fn food_reserve_is_bounded_and_survives_payroll_and_reload() {
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        let bread = stack("minecraft:bread").unwrap();
        recruit.payment_credit = 2;
        assert_eq!(recruit.stock_food(bread.clone(), 10), 8);
        assert_eq!(recruit.stock_food(bread.clone(), 1), 0);
        let mut restored = Recruit::decode(&recruit.encode()).unwrap();
        assert_eq!(restored, recruit);
        assert_eq!(restored.food_reserve.remove(0), bread);
        assert_eq!(Recruit::decode(&restored.encode()).unwrap(), restored);
    }

    #[test]
    fn food_reserve_stacks_matching_components_up_to_item_limit() {
        let mut recruit = Recruit::new(Class::Recruit, [0.; 3]);
        let bread = stack("minecraft:bread").unwrap();
        let apple = stack("minecraft:apple").unwrap();
        assert_eq!(recruit.stock_food_with_limit(bread.clone(), 70, 64), 70);
        assert_eq!(recruit.stock_food_with_limit(apple, 3, 64), 3);
        assert_eq!(recruit.stock_food_with_limit(bread, 4, 64), 4);
        assert_eq!(
            recruit
                .food_reserve
                .iter()
                .map(|item| stack_count(item).unwrap())
                .collect::<Vec<_>>(),
            [64, 10, 3]
        );
        assert_eq!(Recruit::decode(&recruit.encode()), Some(recruit));
    }

    #[test]
    fn feeding_uses_food_properties_and_respects_saturation() {
        // RecruitEatGoal.java:79–100; preserve fractional morale.
        let mut soldier = Recruit::new(Class::Recruit, [0., 64., 0.]);
        soldier.hunger = 20;
        soldier.morale = 40;
        soldier.eat(5, 6.0);
        assert_eq!((soldier.hunger, soldier.morale), (51, 42));
        soldier.eat(8, 12.8);
        assert_eq!((soldier.hunger, soldier.morale), (100, 45));
        soldier.hunger = 90;
        soldier.morale = 99;
        soldier.eat(5, 6.0);
        assert_eq!((soldier.hunger, soldier.morale), (90, 100));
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
    fn default_melee_starters_include_both_source_weapon_variants() {
        for (class, first, second, shield) in [
            (
                Class::Recruit,
                "minecraft:wooden_sword",
                "minecraft:stone_sword",
                None,
            ),
            (
                Class::Shieldman,
                "minecraft:stone_sword",
                "minecraft:wooden_axe",
                Some("minecraft:shield"),
            ),
            (
                Class::Noble,
                "minecraft:stone_sword",
                "minecraft:wooden_axe",
                Some("minecraft:shield"),
            ),
            (
                Class::Horseman,
                "minecraft:stone_sword",
                "minecraft:iron_sword",
                Some("minecraft:shield"),
            ),
        ] {
            for (seed, weapon) in [(0, first), (1, second)] {
                let recruit = Recruit::with_spawn_seed(class, [0., 64., 0.], seed);
                let recruit = Recruit::decode(&recruit.encode()).unwrap();
                assert_eq!(
                    recruit.equipment[0].as_deref().and_then(item_id).as_deref(),
                    Some(weapon)
                );
                assert_eq!(
                    recruit.equipment[1].as_deref().and_then(item_id).as_deref(),
                    shield
                );
            }
        }
    }

    #[test]
    fn source_ranged_starters_and_weapon_tiers_have_distinct_combat_values() {
        let bowman = Recruit::new(Class::Bowman, [0.0, 64.0, 0.0]);
        let crossbowman = Recruit::new(Class::Crossbowman, [0.0, 64.0, 0.0]);
        let nomad = Recruit::new(Class::Nomad, [0.0, 64.0, 0.0]);
        assert!(bowman.is_ranged_weapon());
        assert!(crossbowman.is_ranged_weapon());
        assert!(nomad.is_ranged_weapon());
        assert_eq!(bowman.weapon_damage_bonus(), 0.0);
        assert_eq!(crossbowman.weapon_damage_bonus(), 0.0);

        let mut recruit = Recruit::new(Class::Recruit, [0.0, 64.0, 0.0]);
        recruit.equipment[0] = stack("minecraft:netherite_sword");
        assert_eq!(recruit.weapon_damage_bonus(), 7.0);
        recruit.equipment[0] = stack("minecraft:iron_axe");
        assert_eq!(recruit.weapon_damage_bonus(), 8.0);
        recruit.equipment[0] = stack("minecraft:diamond_axe");
        assert_eq!(recruit.weapon_damage_bonus(), 8.0);
        recruit.equipment[0] = stack("minecraft:mace");
        assert_eq!(recruit.weapon_damage_bonus(), 5.0);
        recruit.equipment[0] = stack("example:netherite_sword");
        assert_eq!(recruit.weapon_damage_bonus(), 0.0);
    }

    #[test]
    fn ammunition_is_bounded_persistent_and_only_consumed_when_required() {
        let mut bowman = Recruit::new(Class::Bowman, [0.; 3]);
        assert_eq!(bowman.debit_arrow(false, false), Some(false));
        assert_eq!(bowman.debit_arrow(true, true), None);
        assert_eq!(bowman.add_arrows(100), 64);
        assert_eq!(bowman.debit_arrow(true, true), Some(false));
        assert_eq!(bowman.debit_arrow(true, false), Some(true));
        assert_eq!(bowman.arrows, 63);
        assert_eq!(Recruit::decode(&bowman.encode()), Some(bowman.clone()));
        let mut legacy = bowman.encode();
        legacy.truncate(legacy.len() - 3);
        legacy[2] = 3;
        bowman.arrows = 0;
        assert_eq!(Recruit::decode(&legacy), Some(bowman));
        let mut crossbowman = Recruit::new(Class::Crossbowman, [0.; 3]);
        assert_eq!(crossbowman.add_arrows(1), 1);
        assert_eq!(crossbowman.debit_arrow(true, true), Some(true));
        assert_eq!(crossbowman.debit_arrow(true, false), None);
    }
}
