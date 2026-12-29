//! Guest lifts. DS1 keeps neighbouring maps loaded, so a lift one map owns can serve the
//! next. New Londo's lift (m16 object 1601200) rests at Firelink's lower landing and is
//! called by Firelink's lever. Firelink's own lift (1021000) carries the hero up into the
//! Undead Parish. openDS loads one map at a time, so the current map borrows such lifts from
//! its neighbours: the lift objects, the regions their events watch, and those events.
//!
//! A neighbour event is a *lift event* when it animates one of the neighbour's objects
//! (ForceAnimationPlayback 2003[18], ReproduceObjectAnimation 2005[7]) and tests the player
//! against a region (IfInOutsideArea 3[2] for entity 10000, IfAllPlayersInOutsideArea 3[7]).
//! It is a guest of this map when one of those regions lies on this map's floor. Every
//! neighbour event that mentions a guest lift's objects or regions comes along (such as the
//! "lift in use" prompt). The guest constructor starts only those events.
use crate::collide::Collider;
use crate::emevd::{Emevd, Event, Instruction};
use crate::msb::{self, Msb};
use std::collections::BTreeSet;

/// The player's entity id in event scripts.
const PLAYER: i64 = 10000;
/// A region lies on a map's floor when that floor is within this distance below or above it.
const FLOOR_BELOW: f32 = 1.5;
const FLOOR_ABOVE: f32 = 1.0;
/// ...and within this horizontal distance (lift shafts are holes: the landing is around them;
/// the Parish lift's top landing is 6 m from its region).
const FLOOR_REACH: f32 = 6.5;

/// SkipUnconditionally(0): stands in for a constructor instruction a guest doesn't need.
const NOP: Instruction = Instruction { bank: 1000, id: 3, args: Vec::new() };

/// What a neighbour lends: its objects (parts), regions and ObjActs, and the events.
#[derive(Debug, Clone, Default)]
pub struct Guest {
    pub map: String,
    pub models: Vec<msb::ModelRef>,
    /// Parts with `model` indexing `models`.
    pub parts: Vec<msb::Part>,
    pub regions: Vec<msb::Region>,
    /// ObjActs with `part` indexing `parts`.
    pub objacts: Vec<msb::ObjAct>,
    pub events: Emevd,
}

/// A lift event: the event, the objects it animates and the player regions it tests.
#[derive(Debug, Clone, PartialEq)]
pub struct Lift {
    pub event: u32,
    pub objects: Vec<i64>,
    pub regions: Vec<i64>,
}

fn int_args(i: &Instruction) -> Vec<i64> {
    crate::event::decode(i.bank, i.id, &i.args).into_iter().map(|a| a.i()).collect()
}

/// The lift events of a map's script, `objects` being its object entity ids.
pub fn lifts(e: &Emevd, objects: &BTreeSet<i64>) -> Vec<Lift> {
    let mut out = Vec::new();
    for ev in &e.events {
        let (mut objs, mut regions) = (BTreeSet::new(), BTreeSet::new());
        for i in &ev.instructions {
            let a = int_args(i);
            match (i.bank, i.id) {
                (2003, 18) | (2005, 7) if a.first().is_some_and(|o| objects.contains(o)) => {
                    objs.insert(a[0]);
                }
                (3, 2) if a.get(2) == Some(&PLAYER) => {
                    regions.extend(a.get(3));
                }
                (3, 7) => {
                    regions.extend(a.get(2));
                }
                _ => {}
            }
        }
        if !objs.is_empty() && !regions.is_empty() {
            out.push(Lift { event: ev.id, objects: objs.into_iter().collect(), regions: regions.into_iter().collect() });
        }
    }
    out
}

/// True when `floor` has a surface near the region at `p`: within [`FLOOR_REACH`] across and
/// [`FLOOR_BELOW`] / [`FLOOR_ABOVE`] in height.
pub fn on_floor(floor: &Collider, p: [f32; 3]) -> bool {
    let mut pts = vec![(p[0], p[2])];
    for r in [1.25, 2.5, 4.0, 5.25, FLOOR_REACH] {
        for k in 0..8 {
            let a = k as f32 * std::f32::consts::FRAC_PI_4;
            pts.push((p[0] + r * a.cos(), p[2] + r * a.sin()));
        }
    }
    pts.iter().any(|&(x, z)| !floor.surfaces(x, z, p[1] + FLOOR_ABOVE, FLOOR_ABOVE + FLOOR_BELOW).is_empty())
}

/// What neighbour `map` (its layout and script) lends to a map whose floor is `floor`.
/// `None` when none of its lifts stop there.
pub fn borrow(map: &str, layout: &Msb, script: &Emevd, floor: &Collider) -> Option<Guest> {
    let objects: BTreeSet<i64> = layout.parts.iter().filter(|p| p.kind == msb::PART_OBJECT && p.entity_id > 0).map(|p| p.entity_id as i64).collect();
    let region_at = |id: i64| layout.regions.iter().find(|r| r.entity_id as i64 == id);
    let guests: Vec<Lift> = lifts(script, &objects).into_iter().filter(|l| l.regions.iter().filter_map(|&r| region_at(r)).any(|r| on_floor(floor, r.pos))).collect();
    if guests.is_empty() {
        return None;
    }
    // Everything the guest lifts touch, then every event mentioning any of it.
    let mut ids: BTreeSet<i64> = guests.iter().flat_map(|l| l.objects.iter().chain(&l.regions)).copied().collect();
    let mentions = |ev: &Event, ids: &BTreeSet<i64>| ev.instructions.iter().any(|i| (i.bank, i.id) != (2000, 0) && int_args(i).iter().any(|a| ids.contains(a)));
    let events: Vec<&Event> = script.events.iter().filter(|ev| ev.id != 0 && ev.id != 50 && mentions(ev, &ids)).collect();
    for ev in &events {
        for i in &ev.instructions {
            ids.extend(int_args(i).into_iter().filter(|&a| a > 0 && (objects.contains(&a) || region_at(a).is_some())));
        }
    }
    let wanted: BTreeSet<u32> = events.iter().map(|e| e.id).collect();
    let mut g = Guest { map: map.to_string(), ..Default::default() };
    // The constructors (0 and 50), keeping only what concerns the borrowed lifts: starting
    // their events and posing their objects (Firelink poses its Parish lift by flags in event
    // 0), with the flag skips and ends around them. Everything else becomes a no-op, so skip
    // counts stay right.
    for ctor in script.events.iter().filter(|e| e.id == 0 || e.id == 50) {
        let keep = |i: &Instruction| match (i.bank, i.id) {
            (2000, 0) => int_args(i).get(1).is_some_and(|id| wanted.contains(&(*id as u32))),
            (1000, 3) | (1000, 4) | (1003, 1..=4) => true,
            _ => int_args(i).iter().any(|a| *a > 0 && ids.contains(a)),
        };
        let instructions = ctor.instructions.iter().map(|i| if keep(i) { i.clone() } else { NOP.clone() }).collect();
        g.events.events.push(Event { id: ctor.id, restart: 0, instructions, params: Vec::new() });
    }
    g.events.events.extend(events.into_iter().cloned());
    for (k, p) in layout.parts.iter().enumerate() {
        if p.kind != msb::PART_OBJECT || p.entity_id <= 0 || !ids.contains(&(p.entity_id as i64)) {
            continue;
        }
        let Some(m) = layout.models.get(p.model) else { continue };
        let mi = g.models.iter().position(|x| x.name == m.name).unwrap_or_else(|| {
            g.models.push(m.clone());
            g.models.len() - 1
        });
        g.parts.push(msb::Part { model: mi, ..p.clone() });
        let at = (g.parts.len() - 1) as i32;
        g.objacts.extend(layout.objacts.iter().filter(|o| o.part == k as i32).map(|o| msb::ObjAct { part: at, ..o.clone() }));
    }
    g.regions = layout.regions.iter().filter(|r| r.entity_id > 0 && ids.contains(&(r.entity_id as i64))).cloned().collect();
    crate::logln!("guest lifts from {map}: events {:?}, objects {:?}, regions {:?}", g.events.events.iter().map(|e| e.id).collect::<Vec<_>>(), g.parts.iter().map(|p| &p.name).collect::<Vec<_>>(), g.regions.iter().map(|r| r.entity_id).collect::<Vec<_>>());
    Some(g)
}

/// A map's guest lifts and its lift stops: where its own and its guest lifts stop. Every
/// neighbour's collision around a stop joins the map's (a lift can end on the next map's floor).
pub fn for_map(vfs: &crate::vfs::Vfs, map: &str, layout: &Msb, neighbors: &[String], floor_tris: &[crate::collide::Tri]) -> (Vec<Guest>, Vec<[f32; 3]>) {
    let read = |p: String| vfs.read(&p).and_then(crate::dcx::maybe_decompress);
    let script = |m: &str| read(format!("/event/{m}.emevd.dcx")).and_then(|d| crate::emevd::parse(&d));
    let objects = |l: &Msb| -> BTreeSet<i64> { l.parts.iter().filter(|p| p.kind == msb::PART_OBJECT && p.entity_id > 0).map(|p| p.entity_id as i64).collect() };
    let region_pos = |l: &Msb, id: i64| l.regions.iter().find(|r| r.entity_id as i64 == id).map(|r| r.pos);
    let mut stops: Vec<[f32; 3]> = Vec::new();
    if let Ok(own) = script(map) {
        stops.extend(lifts(&own, &objects(layout)).iter().flat_map(|l| l.regions.iter().filter_map(|&r| region_pos(layout, r))));
    }
    let mut floor: Option<Collider> = None;
    let mut guests = Vec::new();
    for n in neighbors {
        let (Ok(s), Ok(l)) = (script(n), read(format!("/map/MapStudio/{n}.msb")).and_then(|d| msb::parse(&d))) else { continue };
        if lifts(&s, &objects(&l)).is_empty() {
            continue;
        }
        let f = floor.get_or_insert_with(|| Collider::new(floor_tris.to_vec(), 8.0));
        if let Some(g) = borrow(n, &l, &s, f) {
            stops.extend(g.regions.iter().map(|r| r.pos));
            guests.push(g);
        }
    }
    (guests, stops)
}

/// Adds `g` to `layout`: its models, parts, regions and ObjActs (indices remapped).
pub fn merge(layout: &mut Msb, g: &Guest) {
    let base = layout.parts.len() as i32;
    for p in &g.parts {
        let name = &g.models[p.model].name;
        let mi = layout.models.iter().position(|m| &m.name == name).unwrap_or_else(|| {
            layout.models.push(g.models[p.model].clone());
            layout.models.len() - 1
        });
        layout.parts.push(msb::Part { model: mi, ..p.clone() });
    }
    layout.regions.extend(g.regions.iter().cloned());
    layout.objacts.extend(g.objacts.iter().map(|o| msb::ObjAct { part: o.part + base, ..o.clone() }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ins(bank: u32, id: u32, words: &[i32]) -> Instruction {
        Instruction { bank, id, args: words.iter().flat_map(|w| w.to_le_bytes()).collect() }
    }

    /// A condition: `cond` (i8) and `state` (u8), padding, then i32 words.
    fn cond(bank: u32, id: u32, c: i8, state: u8, words: &[i32]) -> Instruction {
        Instruction { bank, id, args: [c as u8, state, 0, 0].into_iter().chain(words.iter().flat_map(|w| w.to_le_bytes())).collect() }
    }

    #[test]
    fn lift_events_animate_an_object_and_test_the_player_in_a_region() {
        let objects: BTreeSet<i64> = [500, 501].into();
        let lift = Event {
            id: 7,
            restart: 0,
            instructions: vec![
                cond(3, 2, 1, 1, &[10000, 900]),
                // ForceAnimationPlayback(entity, anim, loop, wait, ignore): i i B B B.
                Instruction { bank: 2003, id: 18, args: [500i32.to_le_bytes(), 1i32.to_le_bytes()].concat().into_iter().chain([0, 1, 0, 0]).collect() },
                cond(3, 7, 0, 0, &[901]),
            ],
            params: Vec::new(),
        };
        let enemy_area = Event { id: 8, restart: 0, instructions: vec![cond(3, 2, 1, 1, &[1234, 902]), ins(2005, 7, &[501, 0])], params: Vec::new() };
        let door = Event { id: 9, restart: 0, instructions: vec![ins(2005, 7, &[501, 0])], params: Vec::new() };
        let e = Emevd { events: vec![lift, enemy_area, door] };
        assert_eq!(lifts(&e, &objects), [Lift { event: 7, objects: vec![500], regions: vec![900, 901] }]);
    }

    #[test]
    fn regions_count_on_a_floor_next_to_the_shaft() {
        // A 10x10 floor at y 0 with a 2x2 hole in the middle (the shaft).
        let mut tris = Vec::new();
        let quad = |tris: &mut Vec<[[f32; 3]; 3]>, x0: f32, z0: f32, x1: f32, z1: f32| {
            tris.push([[x0, 0.0, z0], [x1, 0.0, z0], [x1, 0.0, z1]]);
            tris.push([[x0, 0.0, z0], [x1, 0.0, z1], [x0, 0.0, z1]]);
        };
        quad(&mut tris, -5.0, -5.0, 5.0, -1.0);
        quad(&mut tris, -5.0, 1.0, 5.0, 5.0);
        quad(&mut tris, -5.0, -1.0, -1.0, 1.0);
        quad(&mut tris, 1.0, -1.0, 5.0, 1.0);
        let c = Collider::new(tris, 8.0);
        assert!(on_floor(&c, [0.0, 0.0, 0.0]), "in the hole, next to the landing");
        assert!(on_floor(&c, [0.0, 1.4, 0.0]) && on_floor(&c, [0.0, -0.9, 0.0]));
        assert!(!on_floor(&c, [0.0, -62.0, 0.0]), "the shaft bottom is another map's");
        assert!(!on_floor(&c, [0.0, 5.0, 0.0]));
    }
}
