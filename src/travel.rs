//! Dev-mode fast travel (F5) to every bonfire: every bonfire the maps' scripts register, named by the place of the collision it stands on.
//!
//! - The bonfires: each map script's `RegisterBonfire(flag, object, ..)`, at the object's MSB
//!   placement.
//! - The name: the place name id of the collision part under the bonfire (item FMG 19, as the
//!   area banner shows it; a negative id is the same place without the banner), else the map's
//!   own (area * 100 + block * 10: m18_01 = 1810 "Northern Undead Asylum").
//! - The hero arrives 1.3 m from the bonfire, on floor level with it, facing it.
use crate::collide::Collider;
use crate::vfs::Vfs;
use std::collections::HashMap;

/// Every map with bonfires, in the order the menu lists them.
pub const MAPS: [&str; 17] = [
    "m10_02_00_00",
    "m18_01_00_00",
    "m10_01_00_00",
    "m10_00_00_00",
    "m14_00_00_00",
    "m14_01_00_00",
    "m12_00_00_00",
    "m12_01_00_00",
    "m11_00_00_00",
    "m15_00_00_00",
    "m15_01_00_00",
    "m13_00_00_00",
    "m13_01_00_00",
    "m13_02_00_00",
    "m16_00_00_00",
    "m17_00_00_00",
    "m18_00_00_00",
];

#[derive(Debug, Clone, PartialEq)]
pub struct BonfireSpot {
    pub map: String,
    /// The bonfire's flag (on once lit).
    pub flag: i64,
    /// The bonfire object.
    pub pos: [f32; 3],
    /// Where the hero stands on arrival, facing the bonfire.
    pub arrive: [f32; 3],
    pub facing: f32,
    /// "Undead Burg", "Undead Burg 2", ...
    pub name: String,
}

/// Place names by id (item FMG 19: 1010 "Undead Burg", 1810 "Northern Undead Asylum").
pub fn place_names(vfs: &Vfs) -> HashMap<i32, String> {
    let Ok(files) = crate::character::read_bnd(vfs, "/msg/ENGLISH/item.msgbnd.dcx") else { return HashMap::new() };
    let Some(t) = files.iter().find(|f| f.id == 19).and_then(|f| crate::fmg::parse(&f.data).ok()) else { return HashMap::new() };
    t.entries.into_iter().filter(|(_, s)| !s.trim().is_empty()).collect()
}

/// The place name for collision place id `id` in `map` (falling back to the map's own).
fn place(names: &HashMap<i32, String>, map: &str, id: Option<i16>) -> String {
    let area: i32 = map.get(1..3).and_then(|s| s.parse().ok()).unwrap_or(0);
    let block: i32 = map.get(4..6).and_then(|s| s.parse().ok()).unwrap_or(0);
    let own = id.filter(|&i| i != -1).map(|i| (i as i32).abs());
    own.into_iter().chain([area * 100 + block * 10, area * 100]).find_map(|k| names.get(&k).cloned()).unwrap_or_else(|| map.to_string())
}

/// Every registered bonfire of [`MAPS`] (about 0.3 s: each map's script, layout and low-res
/// collision).
pub fn all(vfs: &Vfs) -> Vec<BonfireSpot> {
    let names = place_names(vfs);
    let rd = |p: String| vfs.read(&p).and_then(crate::dcx::maybe_decompress);
    let mut out: Vec<BonfireSpot> = Vec::new();
    for map in MAPS {
        let (Ok(script), Ok(layout)) = (rd(format!("/event/{map}.emevd.dcx")).and_then(|d| crate::emevd::parse(&d)), rd(format!("/map/MapStudio/{map}.msb")).and_then(|d| crate::msb::parse(&d))) else {
            crate::logln!("travel: {map} unreadable");
            continue;
        };
        let mut found: Vec<(i64, i64)> = Vec::new();
        for ins in script.events.iter().flat_map(|e| &e.instructions).filter(|i| (i.bank, i.id) == (2009, 3)) {
            let a = crate::event::decode(2009, 3, &ins.args);
            let (flag, entity) = (a.first().map_or(0, |x| x.i()), a.get(1).map_or(0, |x| x.i()));
            if flag > 0 && entity > 0 && !found.iter().any(|f| f.0 == flag) {
                found.push((flag, entity));
            }
        }
        let coll = crate::map::load_collision_parts(vfs, map, true).ok().map(|c| c.0);
        let collider = coll.as_ref().map(|c| Collider::new(c.tris.clone(), 8.0));
        for (flag, entity) in found {
            let Some(part) = layout.parts.iter().find(|p| p.entity_id as i64 == entity) else { continue };
            let p = part.pos;
            let (mut base, mut id) = (p[1], None);
            if let (Some(c), Some(m)) = (&collider, &coll) {
                if let Some(&(y, tri)) = c.surfaces(p[0], p[2], p[1] + 0.5, 3.0).iter().max_by(|a, b| a.0.total_cmp(&b.0)) {
                    base = y;
                    id = m.groups.iter().position(|g| g.0.contains(&tri)).and_then(|k| m.places.get(k).copied());
                }
            }
            // Of 8 spots around it, the one most level with its floor (not up a step).
            let arrive = collider
                .as_ref()
                .and_then(|c| {
                    (0..8)
                        .map(|k| (part.rot[1].to_radians() + k as f32 * std::f32::consts::FRAC_PI_4).sin_cos())
                        .filter_map(|(s, co)| {
                            let (x, z) = (p[0] + s * 1.3, p[2] + co * 1.3);
                            c.ground(x, z, base + 1.0, 2.0).filter(|g| (g - base).abs() < 0.6).map(|g| [x, g, z])
                        })
                        .min_by(|a, b| (a[1] - base).abs().total_cmp(&(b[1] - base).abs()))
                })
                .unwrap_or([p[0], base, p[2] + 1.3]);
            let facing = (p[0] - arrive[0]).atan2(p[2] - arrive[2]);
            let name = place(&names, map, id);
            out.push(BonfireSpot { map: map.to_string(), flag, pos: p, arrive, facing, name });
        }
    }
    // Several bonfires in one place: "Undead Burg", "Undead Burg 2", ...
    let mut seen: HashMap<String, usize> = HashMap::new();
    for b in &mut out {
        let n = seen.entry(b.name.clone()).or_default();
        *n += 1;
        if *n > 1 {
            b.name = format!("{} {n}", b.name);
        }
    }
    crate::logln!("travel: {} bonfires in {} maps", out.len(), MAPS.len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_fall_back_to_the_maps_own_name() {
        let names: HashMap<i32, String> = [(1010, "Undead Burg"), (1011, "Undead Parish"), (1810, "Northern Undead Asylum"), (1300, "The Catacombs")].into_iter().map(|(k, v)| (k, v.to_string())).collect();
        assert_eq!(place(&names, "m10_01_00_00", Some(1011)), "Undead Parish");
        assert_eq!(place(&names, "m10_01_00_00", Some(-1011)), "Undead Parish", "no banner, same place");
        assert_eq!(place(&names, "m10_01_00_00", Some(-1)), "Undead Burg");
        assert_eq!(place(&names, "m18_01_00_00", None), "Northern Undead Asylum");
        assert_eq!(place(&names, "m13_00_00_00", Some(-1)), "The Catacombs");
        assert_eq!(place(&names, "m99_00_00_00", None), "m99_00_00_00");
    }
}
