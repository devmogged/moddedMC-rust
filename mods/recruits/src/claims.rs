//! Territory geometry and authorization from Recruits 1.15.2.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use crate::factions::Factions;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ClaimConfig {
    pub enabled: bool,
    pub cost: u32,
    pub chunk_cost: u32,
    pub max_chunks: usize,
    pub cascade: bool,
    pub require_claim: bool,
    pub protect_explosions: bool,
    pub siege_threshold: u32,
    pub conquer_minutes: u32,
    pub siege_owner_online: bool,
}

impl Default for ClaimConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            cost: 64,
            chunk_cost: 15,
            max_chunks: 50,
            cascade: false,
            require_claim: false,
            protect_explosions: false,
            siege_threshold: 10,
            conquer_minutes: 10,
            siege_owner_online: false,
        }
    }
}

impl ClaimConfig {
    pub fn parse(o: &serde_json::Map<String, serde_json::Value>) -> Option<Self> {
        let d = Self::default();
        let boolean = |key: &str, default: bool| match o.get(key) {
            Some(v) => v.as_bool(),
            None => Some(default),
        };
        let number = |key: &str, default: u32, min: u32, max: u32| match o.get(key) {
            Some(v) => u32::try_from(v.as_u64()?)
                .ok()
                .filter(|n| (min..=max).contains(n)),
            None => Some(default),
        };
        Some(Self {
            enabled: boolean("AllowClaiming", d.enabled)?,
            cost: number("ClaimingCost", d.cost, 0, 1453)?,
            chunk_cost: number("ChunkCost", d.chunk_cost, 0, 1453)?,
            max_chunks: number("MaxClaimChunks", d.max_chunks as u32, 25, 4096)? as usize,
            cascade: boolean("CascadeThePriceOfClaims", d.cascade)?,
            require_claim: boolean("BlockPlacingBreakingOnlyWhenClaimed", d.require_claim)?,
            protect_explosions: boolean("ExplosionBreaksBlocksInClaims", d.protect_explosions)?,
            siege_threshold: number("SiegeClaimsRecruitsAmount", d.siege_threshold, 0, 1453)?,
            conquer_minutes: number("SiegeClaimsConquerTime", d.conquer_minutes, 0, 1453)?,
            siege_owner_online: boolean("SiegeRequiresOwnerOnline", d.siege_owner_online)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct Chunk(pub i32, pub i32);

impl Chunk {
    pub fn from_block(x: i32, z: i32) -> Self {
        Self(x.div_euclid(16), z.div_euclid(16))
    }

    fn near(self, other: Self, distance: u32) -> bool {
        self.0.abs_diff(other.0) <= distance && self.1.abs_diff(other.1) <= distance
    }

    fn neighbors(self) -> [Self; 4] {
        [
            Self(self.0 + 1, self.1),
            Self(self.0 - 1, self.1),
            Self(self.0, self.1 + 1),
            Self(self.0, self.1 - 1),
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Claim {
    pub id: u64,
    pub name: String,
    pub owner: [u8; 16],
    pub team: String,
    pub chunks: BTreeSet<Chunk>,
    pub center: Chunk,
    pub interaction: bool,
    pub placement: bool,
    pub breaking: bool,
    pub admin: bool,
    pub health: u32,
    #[serde(default)]
    pub main_attacker: Option<String>,
    #[serde(default)]
    pub pending_siege: bool,
}

#[derive(Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Claims {
    next_id: u64,
    pub territories: Vec<Claim>,
}

impl Claims {
    pub fn at(&self, chunk: Chunk) -> Option<&Claim> {
        self.territories.iter().find(|c| c.chunks.contains(&chunk))
    }

    fn available(&self, chunk: Chunk, team: &str) -> bool {
        self.at(chunk).is_none()
            && !self
                .territories
                .iter()
                .any(|c| c.team != team && c.chunks.iter().any(|p| p.near(chunk, 3)))
    }

    pub fn create(
        &mut self,
        cfg: ClaimConfig,
        owner: [u8; 16],
        team: &str,
        name: &str,
        center: Chunk,
    ) -> Result<u32, &'static str> {
        if !cfg.enabled {
            return Err("Claiming is disabled");
        }
        let chunks: BTreeSet<_> = (-2..=2)
            .flat_map(|x| (-2..=2).map(move |z| Chunk(center.0 + x, center.1 + z)))
            .collect();
        if !chunks.iter().all(|p| self.available(*p, team)) {
            return Err("Claim overlaps another claim or its faction buffer");
        }
        let multiplier = if cfg.cascade {
            1 + self.territories.iter().filter(|c| c.team == team).count() as u32
        } else {
            1
        };
        let cost = cfg.cost.saturating_mul(multiplier);
        self.next_id = self.next_id.checked_add(1).ok_or("Claim ID exhausted")?;
        self.territories.push(Claim {
            id: self.next_id,
            owner,
            team: team.to_owned(),
            name: safe_name(name, team),
            chunks,
            center,
            interaction: false,
            placement: false,
            breaking: false,
            admin: false,
            health: 60 * cfg.conquer_minutes,
            main_attacker: None,
            pending_siege: false,
        });
        Ok(cost)
    }

    pub fn extend(
        &mut self,
        cfg: ClaimConfig,
        id: u64,
        owner: [u8; 16],
        chunk: Chunk,
        player: Chunk,
    ) -> Result<u32, &'static str> {
        if !cfg.enabled {
            return Err("Claiming is disabled");
        }
        let c = self
            .territories
            .iter()
            .find(|c| c.id == id)
            .ok_or("Unknown claim")?;
        if c.owner != owner || c.admin {
            return Err("Only the claim owner can manage it");
        }
        if c.chunks.len() >= cfg.max_chunks {
            return Err("Claim chunk limit reached");
        }
        if !player.near(chunk, 4) || !chunk.neighbors().iter().any(|p| c.chunks.contains(p)) {
            return Err("New chunk must be adjacent and within four chunks of you");
        }
        if !self.available(chunk, &c.team) {
            return Err("Chunk overlaps a claim or faction buffer");
        }
        let c = self
            .territories
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or("Unknown claim")?;
        c.chunks.insert(chunk);
        c.update_center();
        Ok(cfg.chunk_cost)
    }

    pub fn remove(
        &mut self,
        cfg: ClaimConfig,
        id: u64,
        owner: [u8; 16],
        chunk: Chunk,
        player: Chunk,
    ) -> Result<(), &'static str> {
        if !cfg.enabled {
            return Err("Claiming is disabled");
        }
        let c = self
            .territories
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or("Unknown claim")?;
        if c.owner != owner || c.admin {
            return Err("Only the claim owner can manage it");
        }
        if !player.near(chunk, 4)
            || !c.chunks.contains(&chunk)
            || chunk
                .neighbors()
                .iter()
                .filter(|p| !c.chunks.contains(p))
                .count()
                < 2
        {
            return Err("Only an exposed claim chunk within four chunks can be removed");
        }
        c.chunks.remove(&chunk);
        if c.chunks.is_empty() {
            self.territories.retain(|c| c.id != id);
        } else {
            c.update_center();
        }
        Ok(())
    }
}

pub(crate) fn safe_name(name: &str, fallback: &str) -> String {
    let name = if name.trim().is_empty() {
        fallback
    } else {
        name
    };
    name.chars().take(32).collect()
}

impl Claim {
    pub(crate) fn under_siege(&self) -> bool {
        self.pending_siege || self.main_attacker.is_some()
    }

    pub(crate) fn set_siege(&mut self, enabled: bool) {
        self.pending_siege = enabled && self.main_attacker.is_none();
        if !enabled {
            self.main_attacker = None;
        }
    }

    pub(crate) fn faction_id(&self) -> Option<&str> {
        self.team.strip_prefix("faction:")
    }

    pub(crate) fn can_manage(&self, actor: [u8; 16], factions: &Factions) -> bool {
        if self.admin {
            return false;
        }
        match self.faction_id() {
            Some(id) => factions.teams.get(id).is_some_and(|faction| {
                faction.leader == actor
                    || (self.owner == actor && factions.team_of(actor) == Some(id))
            }),
            None => self.owner == actor,
        }
    }

    /// ClaimEvents: keep a qualifying main attacker even if a larger force
    /// arrives, and reset health if the total hostile force drops below the
    /// threshold. Detection and damage run on separate source tick intervals.
    pub(crate) fn siege_step(
        &mut self,
        cfg: ClaimConfig,
        factions: &Factions,
        counts: &BTreeMap<String, u32>,
        owner_online: bool,
        detection: bool,
    ) -> bool {
        let before = (
            self.health,
            self.main_attacker.clone(),
            self.team.clone(),
            self.pending_siege,
        );
        if self.admin {
            if self.under_siege() {
                self.set_siege(false);
                self.health = 60 * cfg.conquer_minutes;
            }
            return before
                != (
                    self.health,
                    self.main_attacker.clone(),
                    self.team.clone(),
                    self.pending_siege,
                );
        }
        if self.faction_id().is_none() {
            return false;
        }
        let threshold = cfg.siege_threshold.max(1);
        let enough = counts.values().copied().fold(0u32, u32::saturating_add) >= threshold;
        if self.main_attacker.is_none() {
            if self.pending_siege {
                self.pending_siege = false;
                if enough {
                    self.main_attacker = strongest(counts, 1);
                } else {
                    self.health = 60 * cfg.conquer_minutes;
                }
            } else if !detection || !enough || (cfg.siege_owner_online && !owner_online) {
                return false;
            } else {
                self.main_attacker = strongest(counts, 1);
            }
        } else if !enough {
            self.main_attacker = None;
            self.health = 60 * cfg.conquer_minutes;
        } else {
            let previous = self.main_attacker.as_deref();
            let present = previous.and_then(|id| counts.get(id)).copied().unwrap_or(0);
            if present < threshold {
                self.main_attacker = strongest(counts, threshold)
                    .or_else(|| (present > 0).then(|| previous.unwrap_or_default().to_owned()))
                    .or_else(|| strongest(counts, 1));
            }
            self.health = self.health.saturating_sub(3);
            if self.health == 0
                && let Some(id) = self.main_attacker.as_deref()
                && let Some(winner) = factions.teams.get(id)
            {
                self.owner = winner.leader;
                self.team = format!("faction:{id}");
                self.main_attacker = None;
                self.health = 60 * cfg.conquer_minutes;
            }
        }
        before
            != (
                self.health,
                self.main_attacker.clone(),
                self.team.clone(),
                self.pending_siege,
            )
    }

    fn update_center(&mut self) {
        let min_x = self.chunks.iter().map(|p| p.0).min().unwrap_or(0);
        let max_x = self.chunks.iter().map(|p| p.0).max().unwrap_or(0);
        let min_z = self.chunks.iter().map(|p| p.1).min().unwrap_or(0);
        let max_z = self.chunks.iter().map(|p| p.1).max().unwrap_or(0);
        self.center = Chunk(
            ((i64::from(min_x) + i64::from(max_x)) / 2) as i32,
            ((i64::from(min_z) + i64::from(max_z)) / 2) as i32,
        );
    }
}

fn strongest(counts: &BTreeMap<String, u32>, minimum: u32) -> Option<String> {
    counts
        .iter()
        .filter(|(_, count)| **count >= minimum)
        .max_by_key(|(_, count)| **count)
        .map(|(id, _)| id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faction_claim_management_and_siege_follow_current_membership() {
        use crate::factions::{Faction, Member};
        let mut factions = Factions::default();
        for (id, leader) in [("red", [1; 16]), ("blue", [2; 16]), ("green", [3; 16])] {
            factions.teams.insert(
                id.to_owned(),
                Faction {
                    id: id.to_owned(),
                    display_name: id.to_owned(),
                    leader,
                    members: vec![Member {
                        uuid: leader,
                        name: id.to_owned(),
                    }],
                    invitations: vec![],
                    requests: vec![],
                    unit_color: 0,
                    team_color: 0,
                    banner: vec![],
                    max_npcs_per_player: None,
                    friendly_fire: false,
                },
            );
        }
        let cfg = ClaimConfig {
            siege_threshold: 10,
            siege_owner_online: true,
            conquer_minutes: 1,
            ..Default::default()
        };
        let mut claims = Claims::default();
        claims
            .create(cfg, [1; 16], "faction:red", "Home", Chunk(0, 0))
            .unwrap();
        let claim = &mut claims.territories[0];
        assert!(claim.can_manage([1; 16], &factions));
        assert!(!claim.can_manage([2; 16], &factions));
        let mut counts = BTreeMap::from([("blue".to_owned(), 10)]);
        assert!(!claim.siege_step(cfg, &factions, &counts, false, true));
        assert!(claim.siege_step(cfg, &factions, &counts, true, true));
        assert_eq!(claim.main_attacker.as_deref(), Some("blue"));
        counts.insert("green".into(), 20);
        assert!(claim.siege_step(cfg, &factions, &counts, false, false));
        assert_eq!(claim.main_attacker.as_deref(), Some("blue"));
        counts.insert("blue".into(), 9);
        assert!(claim.siege_step(cfg, &factions, &counts, false, false));
        assert_eq!(claim.main_attacker.as_deref(), Some("green"));
        claim.health = 3;
        assert!(claim.siege_step(cfg, &factions, &counts, false, false));
        assert_eq!(claim.team, "faction:green");
        assert_eq!(claim.owner, [3; 16]);
        assert!(claim.main_attacker.is_none());
        assert_eq!(claim.health, 60);
        assert!(!claim.can_manage([1; 16], &factions));
        assert!(claim.can_manage([3; 16], &factions));
    }

    #[test]
    fn geometry_costs_and_owner_checks() {
        let cfg = ClaimConfig {
            cascade: true,
            ..ClaimConfig::default()
        };
        let mut claims = Claims::default();
        assert_eq!(Chunk::from_block(-1, -17), Chunk(-1, -2));
        assert_eq!(
            claims.create(cfg, [1; 16], "a", "Home", Chunk(0, 0)),
            Ok(64)
        );
        assert_eq!(claims.territories[0].chunks.len(), 25);
        assert!(
            claims
                .create(cfg, [2; 16], "b", "Other", Chunk(7, 0))
                .is_err()
        );
        assert_eq!(
            claims.create(cfg, [1; 16], "a", "Second", Chunk(5, 0)),
            Ok(128)
        );
        assert!(
            claims
                .extend(cfg, 1, [2; 16], Chunk(0, 3), Chunk(0, 3))
                .is_err()
        );
        assert_eq!(
            claims.extend(cfg, 1, [1; 16], Chunk(0, 3), Chunk(0, 3)),
            Ok(15)
        );
        assert!(
            claims
                .remove(cfg, 1, [1; 16], Chunk(0, 0), Chunk(0, 0))
                .is_err()
        );
        assert_eq!(
            claims.remove(cfg, 1, [1; 16], Chunk(0, 3), Chunk(0, 3)),
            Ok(())
        );
        let bytes = serde_json::to_vec(&claims).unwrap();
        let restored: Claims = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored.territories, claims.territories);
        assert_eq!(restored.next_id, 2);
    }
}
