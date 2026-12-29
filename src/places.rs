//! Named places to start at for testing (`opends-play --at <name>`). Each boss place stands in front of
//! the boss's fog wall (or door), on the outside, facing it. The spot is computed from the
//! map's MSB, so no coordinates are typed in here: the gate is the fog object the boss pairs
//! with (nearest real fog gate, height weighted, checked in game), the boss is the entity of the
//! map script's boss health bar (EMEVD 2003[11]). Every place was checked with a screenshot: most
//! show the original's "Traverse the white light" prompt there. Bell Gargoyles' nearest fog
//! (1011992) is the bell tower exit on the roof; the way in is 1011990. Seath's and the Stray
//! Demon's fogs only appear later in the story, and the Asylum balcony fog (1811990) once the
//! demon has dropped into the hall (m18_01 event 11810310, re-armed at every load): its "Traverse
//! the white light" action works without it.

use crate::msb::Msb;

/// A boss's gate: the fog wall or door to walk through, and the boss behind it.
#[derive(Debug, Clone, Copy)]
pub struct Place {
    pub name: &'static str,
    pub map: &'static str,
    /// Entity id of the fog wall (or door) object.
    pub gate: i32,
    /// Entity id of the boss (to tell the gate's outside from its inside).
    pub boss: i32,
    pub what: &'static str,
}

pub const PLACES: &[Place] = &[
    Place { name: "asylum-demon", map: "m18_01_00_00", gate: 1811111, boss: 1810800, what: "Asylum Demon, first fight: the courtyard's main door" },
    Place { name: "asylum-demon-balcony", map: "m18_01_00_00", gate: 1811990, boss: 1810800, what: "Asylum Demon, second fight: the balcony fog" },
    Place { name: "stray-demon", map: "m18_01_00_00", gate: 1811890, boss: 1810810, what: "Stray Demon (Asylum revisit)" },
    Place { name: "taurus-demon", map: "m10_01_00_00", gate: 1011892, boss: 1010700, what: "Taurus Demon (Undead Burg)" },
    Place { name: "bell-gargoyles", map: "m10_01_00_00", gate: 1011990, boss: 1010800, what: "Bell Gargoyles (Undead Parish roof)" },
    Place { name: "capra-demon", map: "m10_01_00_00", gate: 1011790, boss: 1010750, what: "Capra Demon (Lower Undead Burg)" },
    Place { name: "gaping-dragon", map: "m10_00_00_00", gate: 1001990, boss: 1000800, what: "Gaping Dragon (Depths)" },
    Place { name: "moonlight-butterfly", map: "m12_00_00_00", gate: 1201892, boss: 1200801, what: "Moonlight Butterfly (Darkroot Garden)" },
    Place { name: "sif", map: "m12_00_00_00", gate: 1201990, boss: 1200800, what: "Great Grey Wolf Sif (Darkroot Garden)" },
    Place { name: "quelaag", map: "m14_00_00_00", gate: 1401992, boss: 1400800, what: "Chaos Witch Quelaag (Blighttown)" },
    Place { name: "iron-golem", map: "m15_00_00_00", gate: 1501990, boss: 1500800, what: "Iron Golem (Sen's Fortress)" },
    Place { name: "ornstein-smough", map: "m15_01_00_00", gate: 1511990, boss: 1510800, what: "Ornstein and Smough (Anor Londo)" },
    Place { name: "gwyndolin", map: "m15_01_00_00", gate: 1511892, boss: 1510650, what: "Dark Sun Gwyndolin (Anor Londo)" },
    Place { name: "priscilla", map: "m11_00_00_00", gate: 1101990, boss: 1100160, what: "Crossbreed Priscilla (Painted World)" },
    Place { name: "pinwheel", map: "m13_00_00_00", gate: 1301990, boss: 1300800, what: "Pinwheel (Catacombs)" },
    Place { name: "nito", map: "m13_01_00_00", gate: 1311990, boss: 1310800, what: "Gravelord Nito (Tomb of Giants)" },
    Place { name: "demon-firesage", map: "m14_01_00_00", gate: 1411988, boss: 1410400, what: "Demon Firesage (Demon Ruins)" },
    Place { name: "centipede-demon", map: "m14_01_00_00", gate: 1411892, boss: 1410700, what: "Centipede Demon (Demon Ruins)" },
    Place { name: "seath", map: "m17_00_00_00", gate: 1701990, boss: 1700800, what: "Seath the Scaleless (Crystal Cave)" },
    Place { name: "gwyn", map: "m18_00_00_00", gate: 1801990, boss: 1800800, what: "Gwyn, Lord of Cinder (Kiln of the First Flame)" },
    Place { name: "sanctuary-guardian", map: "m12_01_00_00", gate: 1211790, boss: 1210800, what: "Sanctuary Guardian (DLC)" },
    Place { name: "artorias", map: "m12_01_00_00", gate: 1211892, boss: 1210820, what: "Knight Artorias (DLC)" },
    Place { name: "manus", map: "m12_01_00_00", gate: 1211990, boss: 1210840, what: "Manus (DLC)" },
];

/// How far in front of the gate the hero starts (m): close, as some gates have only a small
/// landing outside (Bell Gargoyles: 2.5 m was off the edge).
pub const STAND: f32 = 1.5;

pub fn find(name: &str) -> Option<&'static Place> {
    PLACES.iter().find(|p| p.name.eq_ignore_ascii_case(name))
}

/// Where to stand for `place` in its map's `msb`: [`STAND`] metres in front of the gate on the
/// side away from the boss, facing the gate (position, yaw in radians, 0 = +Z).
pub fn spot(msb: &Msb, place: &Place) -> Option<([f32; 3], f32)> {
    let gate = msb.parts.iter().find(|q| q.entity_id == place.gate)?;
    // The gate's facing: a fog wall's plane is across it (its thin box axis is the local Z).
    let yaw = gate.rot[1].to_radians();
    let n = [yaw.sin(), yaw.cos()];
    // DS1's boss fogs face out of the arena, so the boss is behind them; when the boss stands
    // almost in the gate's plane, trust the facing.
    let behind = msb.parts.iter().find(|q| q.entity_id == place.boss).map_or(-1.0, |b| (b.pos[0] - gate.pos[0]) * n[0] + (b.pos[2] - gate.pos[2]) * n[1]);
    let out = if behind.abs() > 1.0 { -behind.signum() } else { 1.0 };
    let pos = [gate.pos[0] + out * n[0] * STAND, gate.pos[1] + 0.3, gate.pos[2] + out * n[1] * STAND];
    Some((pos, (-out * n[0]).atan2(-out * n[1])))
}

/// `<map>:x:y:z[:yaw degrees]`, e.g. `m10_01_00_00:-6:17:-110:120`.
pub fn parse_coords(s: &str) -> Option<(String, [f32; 3], f32)> {
    let mut it = s.split(':');
    let map = it.next().filter(|m| m.len() == 12 && m.starts_with('m'))?.to_string();
    let v: Vec<f32> = it.map(|x| x.trim().parse().ok()).collect::<Option<_>>()?;
    match v[..] {
        [x, y, z] => Some((map, [x, y, z], 0.0)),
        [x, y, z, yaw] => Some((map, [x, y, z], yaw.to_radians())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_coords_parse() {
        for (i, p) in PLACES.iter().enumerate() {
            assert!(PLACES[i + 1..].iter().all(|q| q.name != p.name), "{}", p.name);
        }
        assert_eq!(find("Taurus-Demon").map(|p| p.gate), Some(1011892));
        let (m, pos, yaw) = parse_coords("m10_01_00_00:-6:17.5:-110:90").unwrap();
        assert_eq!((m.as_str(), pos), ("m10_01_00_00", [-6.0, 17.5, -110.0]));
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert!(parse_coords("m10_01_00_00:1:2").is_none() && parse_coords("taurus").is_none());
    }
}
