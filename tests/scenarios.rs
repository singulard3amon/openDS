//! Gameplay scenarios, played headlessly on the real game data: each scenario loads the real
//! map and its events, drives the real hero at his real speed through `World::tick`, and checks
//! the outcome against the original game. Skipped without `OPENDS_GAME_DIR`.
mod common;
use common::{Play, game};

const ASYLUM: &str = "m18_01_00_00";
/// Firelink: the foot of the stairs up to the aqueduct (by the rat), and the aqueduct's far end
/// where the Undead Burg's floor begins.
const STAIR_FOOT: [f32; 3] = [-17.2, -39.0, 14.6];
const AQUEDUCT_END: [f32; 3] = [-104.0, -33.8, -41.0];
const STAIR_TOP: [f32; 3] = [-24.0, -34.0, 10.6];

/// The first Asylum Demon fight: the south door (1811111) stays open and a fog wall rises in
/// its doorway instead of the door shutting. After a death the door is still open (no
/// reopening), the fog rises again once he walks in, and the boss's death clears it.
#[test]
fn asylum_demon_door_is_a_fog_wall_and_stays_open_after_death() {
    use opends::mapevent::FOG_DOOR_OPEN;
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    let door = p.obj(1811111);
    let fd = p.host.fog_doors.iter().find(|f| f.door == door).expect("door 1811111 has a fog wall").clone();
    let (_, lo, hi) = p.host.parts[fd.fog];
    let (_, dlo, dhi) = p.host.parts[door];
    let x = (dlo[0] + dhi[0]) / 2.0;
    // Courtyard side, at the closed door: no fog, the door offers to open.
    p.put([x, 198.1, dhi[2] + 0.8], 180.0);
    assert!(p.host.vis[fd.fog].hidden);
    assert!(p.host.ui.prompt.is_some(), "door offers to open");
    p.press();
    p.wait(7.0);
    assert!(p.flag(11810112), "door opened (ObjAct 11810111)");
    let opened = p.host.vis[door].anim.expect("door animates open");
    // Walk into the hall (region 1812996): the encounter starts, fog rises, door stays open.
    let inside = p.run_to([x, 198.1, -16.0], 8.0);
    assert!(inside[2] < -14.0, "walked into the hall: {inside:?}");
    assert!(p.flag(11810315), "first encounter started");
    assert!(!p.host.vis[fd.fog].hidden, "fog wall raised");
    assert_eq!(p.host.vis[door].anim, Some(opened), "door kept open");
    // The fog blocks the way back out.
    let back = p.run_to([x, 198.1, 2.0], 6.0);
    assert!(back[2] < lo[2], "fog blocks the doorway: {back:?}");
    // Death: the hero comes back outside; the door is still open and the fog has dropped.
    p.die();
    p.put([x, 198.1, dhi[2] + 3.0], 180.0);
    assert!(p.host.vis[fd.fog].hidden, "fog drops after a death");
    assert_eq!(p.host.vis[door].anim, Some(opened), "door still open after a death");
    assert!(p.host.ui.prompt.is_none(), "nothing to open again");
    // He walks straight back in, and the fog rises behind him.
    let again = p.run_to([x, 198.1, lo[2] - 3.0], 6.0);
    assert!(again[2] < lo[2] - 2.0, "walked back in without opening: {again:?}");
    p.step(2);
    assert!(!p.host.vis[fd.fog].hidden, "fog rises again");
    // The boss's death opens the door: the fog clears for good, the open door isn't swung again.
    let before = p.host.vis[door].anim;
    assert!(p.host.fog_door_anim(door, FOG_DOOR_OPEN, None));
    assert_eq!(p.host.vis[door].anim, before);
    p.step(1);
    assert!(p.host.vis[fd.fog].hidden && !p.host.fog_doors[0].armed);
    let out = p.run_to([x, 198.1, hi[2] + 2.0], 6.0);
    assert!(out[2] > hi[2] + 1.0, "free to leave once the boss is dead: {out:?}");
}

/// The escape gate: entering the hall raises the portcullis (1811115), the hero runs out
/// east through the gateway, and once he stands in the corridor (1813120) the gate drops behind
/// him for good: no way back in.
#[test]
fn asylum_escape_gate_lets_the_hero_out_and_drops_behind_him() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    let gate = p.obj(1811115);
    p.put([3.1, 198.1, -23.0], 90.0);
    assert!(p.flag(11810315), "encounter started");
    p.wait(8.0);
    assert_eq!(p.host.vis[gate].anim.map(|a| a.clip), Some(1), "portcullis raised");
    let out = p.run_path(&[[14.4, 198.15, -25.6], [21.0, 198.15, -25.6]], 8.0);
    assert!(out[0] > 18.0, "out through the gateway: {out:?}");
    p.wait(6.0);
    assert!(p.flag(11810312), "escaped (standing on the corridor floor)");
    assert_eq!(p.host.vis[gate].anim.map(|a| a.clip), Some(3), "gate dropped");
    let back = p.run_to([8.0, 198.15, -25.6], 6.0);
    assert!(back[0] > 15.5, "the dropped gate blocks the way back: {back:?}");
}

/// After the escape from the Asylum Demon, the main door (1811111) is shut for good: DS1's
/// escape (event 11810312) switches the door's ObjAct off, and the way back in is the balcony
/// fog gate (1811990, "Traverse the white light").
/// Also the escape's respawn point (MSB SpawnPoint 1812961, by the corridor bonfire) is used.
#[test]
fn asylum_main_door_shuts_after_the_escape_and_the_balcony_fog_leads_back() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    let door = p.obj(1811111);
    let fog = p.host.fog_doors[0].fog;
    let (_, dlo, dhi) = p.host.parts[door];
    let x = (dlo[0] + dhi[0]) / 2.0;
    // First fight: open the door, walk in, escape east through the gate.
    p.put([x, 198.1, dhi[2] + 0.8], 180.0);
    p.press();
    p.wait(7.0);
    p.run_to([x, 198.1, -16.0], 8.0);
    assert!(!p.host.vis[fog].hidden, "fog in the doorway during the fight");
    p.put([3.1, 198.1, -23.0], 90.0);
    p.wait(8.0);
    p.run_path(&[[14.4, 198.15, -25.6], [21.0, 198.15, -25.6]], 8.0);
    p.wait(6.0);
    assert!(p.flag(11810312), "escaped");
    assert!(p.host.vis[fog].hidden, "the stand-in fog is gone");
    assert_eq!(p.host.vis[door].anim.map(|a| a.clip), Some(3), "the main door is shut");
    // The plunge fight, and a death.
    p.put([3.0, 199.0, -27.0], 0.0);
    p.wait(3.0);
    assert!(p.flag(11810314), "second fight started");
    p.die();
    let h = p.hero();
    assert!((h[0] - 33.9).abs() < 0.5 && (h[2] + 25.2).abs() < 0.5, "respawned by the corridor bonfire: {h:?}");
    // The main door: shut, no fog, no prompt, no way through.
    p.put([x, 198.1, dhi[2] + 3.0], 180.0);
    p.step(3);
    assert!(p.host.vis[fog].hidden && p.host.ui.prompt.is_none());
    let r = p.run_to([x, 198.1, dlo[2] - 4.0], 6.0);
    assert!(r[2] > dlo[2] - 1.0, "the shut door blocks: {r:?}");
    // The balcony fog gate offers to traverse and walks the hero through.
    p.put([3.2, 209.1, -35.2], 0.0);
    p.step(3);
    assert_eq!(p.host.ui.prompt, Some(opends::mapevent::Prompt::Msg(10010403)), "Traverse the white light");
    p.press();
    p.wait(3.0);
    assert!(p.hero()[2] > -33.0, "walked through the balcony fog: {:?}", p.hero());
}

/// The boulder: stepping onto the stair landing (1812120) rolls the boulder down; its
/// damage sphere breaks the wall to Oscar's cell (1811210) and the hero can walk in.
#[test]
fn asylum_boulder_breaks_the_wall_to_oscar() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    let wall = p.obj(1811210);
    let r = p.host.regions[&1812120].pos;
    let hp = p.hero_mut().hp;
    p.put(r, 0.0);
    p.wait(4.0);
    let b = p.w.breakables.iter().find(|b| b.part == wall).expect("wall is breakable");
    assert!(!b.intact(), "boulder broke the wall");
    assert!(p.host.vis[wall].hidden || !p.host.solid(wall), "the wall no longer blocks");
    assert!(p.hero_mut().hp < hp, "the boulder hurt the hero on its way");
    // Through the hole, into the cell behind it.
    let (_, lo, hi) = p.host.parts[wall];
    let c = [(lo[0] + hi[0]) / 2.0, lo[1], (lo[2] + hi[2]) / 2.0];
    let (dx, dz) = (c[0] - r[0], c[2] - r[2]);
    let l = dx.hypot(dz);
    let beyond = [c[0] + dx / l * 2.0, c[1], c[2] + dz / l * 2.0];
    let q = p.run_to(beyond, 8.0);
    assert!((q[0] - beyond[0]).hypot(q[2] - beyond[2]) < 1.0, "walked through the broken wall: {q:?} (target {beyond:?})");
}

/// The wall doesn't break from the hero's own swings (object attack below its defense).
#[test]
fn asylum_oscar_wall_survives_sword_swings() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    let wall = p.obj(1811210);
    let r = p.host.regions[&1812120].pos;
    let (_, lo, hi) = p.host.parts[wall];
    let c = [(lo[0] + hi[0]) / 2.0, lo[1], (lo[2] + hi[2]) / 2.0];
    // Stand 1 m in front of the wall (on the boulder's side), facing it. No boulder: its event
    // waits for the landing region, which is behind.
    let (dx, dz) = (c[0] - r[0], c[2] - r[2]);
    let l = dx.hypot(dz);
    p.put([c[0] - dx / l * 1.2, c[1], c[2] - dz / l * 1.2], dx.atan2(dz).to_degrees());
    p.w.cam_yaw = dx.atan2(dz);
    let mut swings = 0;
    for i in 0..30 * 8 {
        let attack = i % 30 == 0;
        swings += attack as u32;
        p.frame(opends::actor::Controls { attack, ..Default::default() });
    }
    let b = p.w.breakables.iter().find(|b| b.part == wall).unwrap();
    assert!(swings >= 8 && b.intact() && !p.host.vis[wall].hidden, "wall survives {swings} swings (hit {} times)", b.hit_by);
}

/// The courtyard floor (o8510/o8511, 1811200/1811202): rolling and swinging on it leaves it
/// whole; only its own event breaks it.
#[test]
fn asylum_courtyard_floor_survives_rolls_and_swings() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    for e in [1811200, 1811202] {
        let f = p.obj(e);
        let (_, lo, hi) = p.host.parts[f];
        p.put([(lo[0] + hi[0]) / 2.0, hi[1] + 0.5, (lo[2] + hi[2]) / 2.0], 0.0);
        for (i, deg) in [0.0f32, 90.0, 180.0, 270.0].into_iter().enumerate() {
            p.w.cam_yaw = deg.to_radians();
            p.frame(opends::actor::Controls { mv: [0.0, 1.0], roll: true, ..Default::default() });
            p.wait(1.2);
            p.frame(opends::actor::Controls { attack: i % 2 == 0, ..Default::default() });
            p.wait(1.0);
        }
        let b = p.w.breakables.iter().find(|b| b.part == f).expect("floor is breakable");
        assert!(b.intact() && !p.host.vis[f].hidden, "floor {e} survives rolls and swings");
    }
}

/// The cell door's message names the key ("<?gdsparam@2010?>" expanded), with no raw
/// tags left on screen.
#[test]
fn asylum_cell_door_message_names_the_key() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    let text = opends::talk::TalkText::load(&v, &p.w.params);
    let door = p.obj(1811103);
    let (_, lo, hi) = p.host.parts[door];
    let c = [(lo[0] + hi[0]) / 2.0, lo[1], (lo[2] + hi[2]) / 2.0];
    let thin_x = hi[0] - lo[0] < hi[2] - lo[2];
    let sides = if thin_x { [[c[0] - 0.9, c[1], c[2]], [c[0] + 0.9, c[1], c[2]]] } else { [[c[0], c[1], c[2] - 0.9], [c[0], c[1], c[2] + 0.9]] };
    p.w.inventory.add(opends::inventory::Item { kind: opends::inventory::ItemKind::Goods, id: 2010, num: 1 });
    let mut shown = Vec::new();
    for s in sides {
        p.put(s, 0.0);
        if p.host.ui.prompt.is_none() {
            continue;
        }
        p.press();
        p.wait(0.5);
        shown.extend(p.host.ui.messages.iter().map(|m| m.0.clone()));
        break;
    }
    let lines: Vec<String> = shown
        .iter()
        .filter_map(|m| match m {
            opends::mapevent::Prompt::Msg(id) => text.menu(*id as i32).map(|s| opends::talk::expand_tags(&s, &p.w.names)),
            _ => None,
        })
        .collect();
    assert!(lines.iter().any(|l| l.contains("Dungeon Cell Key")), "{lines:?}");
    assert!(lines.iter().all(|l| !l.contains("<?")), "{lines:?}");
}

/// Holding guard raises the shield in front of chest and face (a12_0000 held at 0.5 s) over
/// the upper body.
#[test]
fn hero_guard_holds_the_shield_pose() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    p.put([3.1, 198.1, -1.0], 0.0);
    for _ in 0..30 {
        p.frame(opends::actor::Controls { guard: true, ..Default::default() });
    }
    let h = &p.w.hero.as_ref().unwrap().1;
    let chr = &p.chars[0];
    let g = h.clips.guard_pose.expect("guard pose clip resolved");
    assert_eq!(chr.anims.clip_names[g], "a12_0000");
    assert!(h.guarding && h.guard_w > 0.99, "guard raised: {} {}", h.guarding, h.guard_w);
    let pose = h.pose(chr);
    let mut held = chr.skeleton.ref_pose.clone();
    chr.anims.clips[g].sample(opends::actor::GUARD_HOLD_T, &mut held);
    let upper: Vec<usize> = h.clips.upper.iter().enumerate().filter(|(_, u)| **u).map(|(i, _)| i).collect();
    assert!(upper.len() > 10);
    for &i in &upper {
        // Same rotation (q and -q are one rotation).
        let dot: f32 = (0..4).map(|k| pose[i].q[k] * held[i].q[k]).sum();
        assert!(dot.abs() > 0.9999, "upper-body bone {i} holds the shield pose: {:?} vs {:?}", pose[i], held[i]);
    }
}

/// "Make fog walls appear": every fog wall of every map (mesh-less objects with a Havok box;
/// they were invisible walls outside the Asylum) is drawn with the mist material and blocks with
/// its box collision.
#[test]
fn every_fog_gate_is_mist_and_solid() {
    let Some(v) = game() else { return };
    let (mut gates, mut named) = (0, Vec::new());
    for m in opends::names::map_ids() {
        if !v.exists(&format!("/map/MapStudio/{m}.msb")) {
            continue;
        }
        let s = opends::map::Scene::load(&v, &m, &opends::map::Options::low(16)).unwrap();
        let fog = |o: &opends::map::ObjectPart| o.verts.iter().any(|&(b, _, _)| s.materials[s.batches[b].material].info.fog_wall);
        for part in s.object_parts.iter().filter(|o| fog(o) && !o.name.starts_with(opends::map::FOG_DOOR_PREFIX)) {
            gates += 1;
            assert_eq!(part.tris.len(), 12, "{m} {}: box collision", part.name);
            for &(b, _, _) in &part.verts {
                let mat = &s.materials[s.batches[b].material];
                assert!(mat.info.fog_wall && mat.info.blend == opends::material::Blend::Alpha && !mat.info.lit, "{m} {}: {mat:?}", part.name);
            }
            named.push(part.entity_id);
        }
    }
    // The Asylum's three, the Undead Burg's Taurus Demon gate and Capra Demon's.
    for e in [1811990, 1811700, 1811890, 1011990, 1011790] {
        assert!(named.contains(&e), "fog wall {e} drawn");
    }
    assert!(gates >= 100, "{gates} fog walls");
}

/// "Check the ladders": the Undead Burg ladder whose top dummy sits on the ledge lip (it was
/// dropped before), climbed by the real hero: grab, climb, step off onto the landing and stay.
#[test]
fn hero_climbs_the_burg_ladder_to_its_landing() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_01_00_00");
    for n in &mut p.w.npcs {
        n.ai = false;
    }
    let l = *p.s.ladders.iter().find(|l| (l.base[0] - 11.82).abs() < 0.2 && (l.base[2] - 132.81).abs() < 0.2).expect("the ledge-lip ladder is climbable");
    p.put(l.base, l.yaw.to_degrees());
    p.w.cam_yaw = l.yaw;
    p.press();
    assert!(p.hero_mut().body.climbing.is_some(), "grabbed the ladder");
    let mut frames = 0;
    while p.hero_mut().body.climbing.is_some() && frames < 30 * 30 {
        p.frame(opends::actor::Controls { mv: [0.0, 1.0], ..Default::default() });
        frames += 1;
    }
    p.wait(1.0);
    let q = p.hero();
    assert!((q[1] - l.top[1]).abs() < 0.5, "on the landing: {q:?} (top {:?})", l.top);
    assert!(p.hero_mut().body.grounded, "standing, not falling");
}

/// Follows `map`'s navmesh corridor from the hero to `to`, running the whole way (no
/// teleporting between waypoints); stalls at a door are answered with a press. Stops early once
/// `until` holds. Returns the hero's position.
fn walk_navmesh(v: &opends::vfs::Vfs, p: &mut Play, to: [f32; 3], until: &dyn Fn(&Play) -> bool) -> [f32; 3] {
    let nav = opends::nav::NavMesh::load(v, &p.map).unwrap();
    let from = p.hero();
    let route: Vec<[f32; 3]> = nav.corridor(nav.locate(from).unwrap(), nav.locate(to).unwrap()).unwrap().iter().map(|&t| nav.centroid(t)).collect();
    let (mut i, mut presses) = (0, 0);
    while i < route.len() {
        let w = route[i];
        for _ in 0..30 * 6 {
            let q = p.hero();
            if (w[0] - q[0]).hypot(w[2] - q[2]) < 0.4 || until(p) {
                break;
            }
            p.w.cam_yaw = (w[0] - q[0]).atan2(w[2] - q[2]);
            p.frame(opends::actor::Controls { mv: [0.0, 1.0], ..Default::default() });
        }
        if until(p) {
            break;
        }
        let q = p.hero();
        if (q[0] - w[0]).hypot(q[2] - w[2]) > 1.0 {
            assert!(presses < 3 && p.host.ui.prompt.is_some(), "{}: stuck at waypoint {i}/{} {w:?}: {q:?}", p.map, route.len());
            p.press();
            p.wait(3.0);
            presses += 1;
            continue;
        }
        i += 1;
    }
    p.hero()
}

/// Firelink to the Burg on foot: from the foot of the stairs by the rat (after the
/// hollows), up the stairs, through the small arched doorway into Firelink's aqueduct (past an
/// enemy-only wall, hit filter 11, which doesn't stop the hero), along the aqueduct until the hero stands on the Burg's
/// floor (the map switch), then in the Burg along its navmesh, opening the door on the way, to the
/// Burg's start.
#[test]
fn firelink_to_undead_burg_on_foot() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_02_00_00");
    for n in &mut p.w.npcs {
        n.ai = false;
    }
    p.put(STAIR_FOOT, -120.0);
    // Up the stairs along their length (the navmesh's first centroids cut across their 2 m side).
    let top = p.run_to(STAIR_TOP, 6.0);
    assert!((top[1] - STAIR_TOP[1]).abs() < 0.5, "up the stairs: {top:?}");
    let in_burg = |p: &Play| p.standing_in() == Some("m10_01_00_00");
    walk_navmesh(&v, &mut p, AQUEDUCT_END, &in_burg);
    // On past Firelink's navmesh onto the Burg's floor.
    for _ in 0..30 * 3 {
        if in_burg(&p) {
            break;
        }
        let q = p.hero();
        p.w.cam_yaw = (-108.0 - q[0]).atan2(-37.6 - q[2]);
        p.frame(opends::actor::Controls { mv: [0.0, 1.0], ..Default::default() });
    }
    let handover = in_burg(&p).then(|| p.hero());
    let at = handover.unwrap_or_else(|| panic!("reached the Undead Burg's floor along the aqueduct; stopped at {:?}", p.hero()));
    // The Burg, from where Firelink handed over.
    let mut p = Play::new(&v, "m10_01_00_00");
    for n in &mut p.w.npcs {
        n.ai = false;
    }
    p.put(at, 0.0);
    let spawn = p.s.spawn;
    let end = walk_navmesh(&v, &mut p, spawn, &|_| false);
    assert!((end[0] - p.s.spawn[0]).hypot(end[2] - p.s.spawn[2]) < 2.0, "reached the Burg: {end:?}");
    assert_eq!(p.w.deaths, 0);
}

/// The same way back: from the Burg's side of the aqueduct to Firelink (the map switch the other
/// way), back through the arched doorway and down the stairs to the rat.
#[test]
fn undead_burg_to_firelink_on_foot() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_01_00_00");
    for n in &mut p.w.npcs {
        n.ai = false;
    }
    p.put([-107.6, -33.6, -37.6], 110.0);
    let in_firelink = |p: &Play| p.standing_in() == Some("m10_02_00_00");
    for _ in 0..30 * 4 {
        if in_firelink(&p) {
            break;
        }
        p.w.cam_yaw = 110f32.to_radians();
        p.frame(opends::actor::Controls { mv: [0.0, 1.0], ..Default::default() });
    }
    let at = in_firelink(&p).then(|| p.hero()).unwrap_or_else(|| panic!("reached Firelink's floor; stopped at {:?}", p.hero()));
    let mut p = Play::new(&v, "m10_02_00_00");
    for n in &mut p.w.npcs {
        n.ai = false;
    }
    p.put(at, 110.0);
    let end = walk_navmesh(&v, &mut p, STAIR_FOOT, &|_| false);
    assert!((end[0] - STAIR_FOOT[0]).hypot(end[2] - STAIR_FOOT[2]) < 1.5 && (end[1] - STAIR_FOOT[1]).abs() < 1.0, "down at the rat: {end:?}");
    assert_eq!(p.w.deaths, 0);
}

/// The aqueduct doorway as a player steers into it: coming in from up to 20 degrees to either side
/// of its axis and aiming up to 0.25 m off its centre, running straight on gets the hero through
/// (the doorway is 1.0 m wide, the hero 0.8 m).
#[test]
fn firelink_aqueduct_doorway_takes_a_loose_approach() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_02_00_00");
    for n in &mut p.w.npcs {
        n.ai = false;
    }
    // Doorway centre and axis (heading 148 degrees, towards the aqueduct).
    let (c, axis) = ([-25.92f32, -33.7, 7.52], 148.0f32.to_radians());
    let (ax, lat) = ([axis.sin(), axis.cos()], [axis.cos(), -axis.sin()]);
    let mut fails = Vec::new();
    for from_deg in [-20.0f32, 0.0, 20.0] {
        for aim in [-0.25f32, 0.0, 0.25] {
            let a = axis + from_deg.to_radians();
            let start = [c[0] - a.sin() * 1.8, c[1], c[2] - a.cos() * 1.8];
            let target = [c[0] + lat[0] * aim, c[2] + lat[1] * aim];
            let heading = (target[0] - start[0]).atan2(target[1] - start[2]);
            p.put(start, heading.to_degrees());
            for _ in 0..75 {
                p.w.cam_yaw = heading;
                p.frame(opends::actor::Controls { mv: [0.0, 1.0], ..Default::default() });
            }
            let q = p.hero();
            let along = (q[0] - c[0]) * ax[0] + (q[2] - c[2]) * ax[1];
            if along < 1.0 {
                fails.push((from_deg, aim, q));
            }
        }
    }
    assert!(fails.is_empty(), "stopped at the doorway: {fails:?}");
}

/// Seamless world: the map whose border the hero walks towards is the one `opends-play` loads
/// ahead (`map::border_distances`). From Firelink's stair top that is the Burg; at the Burg's
/// end of the aqueduct it is Firelink, not the Depths, though one ConnectCollision box there
/// is listed for both.
#[test]
fn seamless_world_prefetches_the_map_ahead_both_ways() {
    use opends::map::{PREFETCH_DIST, border_distances};
    let Some(v) = game() else { return };
    for (map, at, ahead) in [("m10_02_00_00", STAIR_TOP, "m10_01_00_00"), ("m10_01_00_00", [-107.6, -33.6, -37.6], "m10_02_00_00")] {
        let p = Play::new(&v, map);
        let near = border_distances(&p.s.tris, &p.neighbors, at);
        let best = near.iter().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        assert_eq!(best.0, ahead, "{map} at {at:?}: nearest border {near:?}");
        assert!(best.1 < PREFETCH_DIST, "{map} at {at:?}: {ahead} is {} m away", best.1);
        if let Some(depths) = near.iter().find(|n| n.0 == "m10_00_00_00") {
            assert!(depths.1 > best.1 + 10.0, "the Depths stay clearly farther: {near:?}");
        }
    }
}

/// Equipment model swap: equipping armour and a weapon from the equipment menu rebuilds the
/// hero's model (new armour and weapon meshes on the same skeleton), switches the clips to the
/// new weapon's motion group and keeps the old clips valid; Fists drop the weapon mesh and
/// punch with motion group 42. The hero swings with each.
#[test]
fn equipping_gear_rebuilds_the_hero_model_and_moveset() {
    use opends::actor::{Action, Controls};
    use opends::inventory::{Item, ItemKind};
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_02_00_00");
    let parts = |p: &Play| p.chars[0].parts.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
    let attack_group = |p: &Play| {
        let h = &p.w.hero.as_ref().unwrap().1;
        let c = &p.chars[0];
        h.clips.attacks.iter().map(|&i| c.anims.clip_names[i][..3].to_string()).collect::<Vec<_>>()
    };
    // Settle (idle on the ground, the last combo over), then press attack once.
    let swings = |p: &mut Play| {
        for _ in 0..30 * 5 {
            let h = &p.w.hero.as_ref().unwrap().1;
            if h.action == Action::Idle && h.body.grounded {
                break;
            }
            p.step(1);
        }
        p.frame(Controls { attack: true, ..Default::default() });
        (0..10).any(|_| {
            p.step(1);
            matches!(p.hero_mut().action, Action::Attack(_))
        })
    };
    assert!(swings(&mut p), "swings the class sword");
    let before = parts(&p);
    assert!(before.contains(&"bd_m_9360".into()) && before.contains(&"wp_a_0201".into()), "the warrior's gear: {before:?}");
    let clips_before = p.chars[0].anims.clips.len();
    // Class 3001's chest and class 3002's right-hand weapon (motion group 28).
    p.w.inventory.add(Item { kind: ItemKind::Protector, id: 391000, num: 1 });
    p.w.inventory.add(Item { kind: ItemKind::Weapon, id: 400000, num: 1 });
    assert!(p.w.equip(3, 391000) && p.w.equip(0, 400000));
    assert!(p.w.equip_changed, "equipping flags the model for a rebuild");
    p.w.rebuild_hero(&v, &mut p.chars[0], 3000, 16).unwrap();
    let after = parts(&p);
    assert!(after.contains(&"bd_a_9550".into()) && after.contains(&"wp_a_0400".into()), "new chest and sword: {after:?}");
    assert!(!after.contains(&"bd_m_9360".into()) && !after.contains(&"wp_a_0201".into()), "old pieces gone: {after:?}");
    assert!(after.contains(&"wp_a_1515".into()), "the shield stays: {after:?}");
    assert!(p.chars[0].anims.clips.len() >= clips_before, "decoded clips are kept (their indices stay valid)");
    let g = attack_group(&p);
    assert!(!g.is_empty() && g.iter().all(|a| a == "a28"), "attacks from the new weapon's motion group: {g:?}");
    assert!(p.w.attack_judge.is_some(), "the new swing's stamina judge");
    assert!(swings(&mut p), "swings the new sword");
    // Bare hands: no right weapon mesh, the fists' moveset.
    assert!(p.w.equip(0, -1));
    p.w.rebuild_hero(&v, &mut p.chars[0], 3000, 16).unwrap();
    let bare = parts(&p);
    assert!(!bare.contains(&"wp_a_0400".into()), "no sword in hand: {bare:?}");
    let g = attack_group(&p);
    assert!(!g.is_empty() && g.iter().all(|a| a == "a42"), "fist attacks: {g:?}");
    assert!(swings(&mut p), "punches");
}

/// Save games: a save holds the hero where he stands (gear, items, souls, flags) and reads
/// back exactly; one taken while he lies dead (quitting during the death) resumes as the
/// respawn leaves him: at the bonfire, full HP, his souls in a bloodstain. No escaping a death.
#[test]
fn a_save_restores_the_hero_and_quitting_while_dead_counts_the_death() {
    use opends::game::Home;
    use opends::inventory::{Item, ItemKind};
    use opends::save::Save;
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_02_00_00");
    p.put(STAIR_TOP, 200.0);
    p.w.progress.souls = 500;
    p.w.inventory.add(Item { kind: ItemKind::Protector, id: 391000, num: 1 });
    assert!(p.w.equip(3, 391000));
    let bonfire = Home { map: "m10_02_00_00".into(), pos: [-47.4, -59.9, 53.3], facing: 0.5 };
    p.w.set_home(Some(bonfire.clone()));
    let alive = Save::capture(&p.map, &p.w, &p.flags, 3000).unwrap();
    assert_eq!((alive.map.as_str(), alive.pos, alive.equipment[3], alive.progress.souls), ("m10_02_00_00", p.hero(), 391000, 500));
    assert!(alive.inventory.contains(&Item { kind: ItemKind::Protector, id: 391000, num: 1 }));
    assert_eq!(alive.flags.len(), p.flags.len(), "every flag");
    assert_eq!(alive.home.as_ref(), Some(&bonfire));
    let path = std::env::temp_dir().join(format!("opends-scenario-save-{}.txt", std::process::id()));
    alive.write(&path).unwrap();
    assert_eq!(Save::read(&path).unwrap(), alive, "reads back exactly");
    std::fs::remove_file(&path).unwrap();

    // Dead, before the respawn: the save already counts the death.
    let hurt_at = p.hero();
    p.hero_mut().hurt(1.0e6);
    p.step(2);
    assert!(p.hero_mut().dead());
    let dead = Save::capture(&p.map, &p.w, &p.flags, 3000).unwrap();
    assert_eq!((dead.map.as_str(), dead.pos, dead.facing), (bonfire.map.as_str(), bonfire.pos, bonfire.facing), "resumes at the bonfire");
    assert_eq!(dead.progress.souls, 0);
    let stain = dead.progress.bloodstain.expect("bloodstain");
    assert_eq!(stain.souls, 500);
    assert!((0..3).all(|k| (stain.pos[k] - hurt_at[k]).abs() < 0.5), "the stain where he fell: {stain:?} vs {hurt_at:?}");
    assert_eq!(dead.deaths, p.w.deaths + 1);
    // ... exactly what the game's own respawn does.
    p.die();
    let h = &p.w.hero.as_ref().unwrap().1;
    assert_eq!((dead.hp, dead.estus), (h.max_hp, h.estus.charges));
    assert_eq!((dead.deaths, &dead.progress), (p.w.deaths, &p.w.progress));
    assert!((0..3).all(|k| (h.body.pos[k] - bonfire.pos[k]).abs() < 1.0), "respawned at the bonfire: {:?}", h.body.pos);
}

#[test]
fn dpad_swaps_weapons_and_cycles_the_quick_item() {
    use opends::actor::{Action, Controls};
    use opends::equip::{ESTUS, LEFT, RIGHT, RIGHT2};
    use opends::inventory::{goods_use, GoodsUse, Item, ItemKind};
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_02_00_00");
    let parts = |p: &Play| p.chars[0].parts.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
    let attack_group = |p: &Play| {
        let h = &p.w.hero.as_ref().unwrap().1;
        h.clips.attacks.iter().map(|&i| p.chars[0].anims.clip_names[i][..3].to_string()).collect::<Vec<_>>()
    };
    let settle = |p: &mut Play| {
        for _ in 0..30 * 5 {
            if p.w.hero.as_ref().unwrap().1.free() && p.hero_mut().action == Action::Idle {
                return;
            }
            p.step(1);
        }
        panic!("the hero never settled");
    };
    let rebuild = |p: &mut Play| {
        assert!(std::mem::take(&mut p.w.equip_changed), "a swap flags the model for a rebuild");
        p.w.rebuild_hero(&v, &mut p.chars[0], 3000, 16).unwrap();
    };
    settle(&mut p);
    let sword = p.w.equipment.ids[RIGHT];
    // D-pad right with no second right weapon: bare fists, as in DS1; again: the sword.
    assert!(p.w.cycle_weapon(RIGHT));
    rebuild(&mut p);
    assert!(!parts(&p).contains(&"wp_a_0201".into()), "the sword is put away: {:?}", parts(&p));
    assert!(attack_group(&p).iter().all(|a| a == "a42"), "fists: {:?}", attack_group(&p));
    assert!(p.w.cycle_weapon(RIGHT));
    rebuild(&mut p);
    assert_eq!(p.w.equipment.ids[RIGHT], sword);
    assert!(parts(&p).contains(&"wp_a_0201".into()));
    // A second weapon put in R Weapon 2 through the equipment menu's slot, then swapped in.
    p.w.inventory.add(Item { kind: ItemKind::Weapon, id: 400000, num: 1 });
    assert!(p.w.equip(RIGHT2, 400000));
    let load = p.w.load[0];
    p.w.equip_changed = false;
    assert!(p.w.cycle_weapon(RIGHT));
    rebuild(&mut p);
    assert_eq!((p.w.equipment.ids[RIGHT], p.w.equipment.ids[RIGHT2]), (400000, sword));
    assert!(parts(&p).contains(&"wp_a_0400".into()), "{:?}", parts(&p));
    assert!(attack_group(&p).iter().all(|a| a == "a28"), "the new weapon's moveset: {:?}", attack_group(&p));
    assert!((p.w.load[0] - load).abs() < 1e-3, "spare weapons still weigh: {} vs {load}", p.w.load[0]);
    // Not mid-swing.
    settle(&mut p);
    p.frame(Controls { attack: true, ..Default::default() });
    assert!((0..10).any(|_| {
        p.step(1);
        matches!(p.hero_mut().action, Action::Attack(_))
    }));
    assert!(!p.w.cycle_weapon(LEFT), "no swap while attacking");
    // D-pad down: a soul item, picked up into the first free usable-item slot as in DS1
    // (EquipParamGoods isAutoEquip), becomes the quick item; the item button uses it, not the
    // flask. The Darksign fits a slot but is not put in one; titanite fits none.
    settle(&mut p);
    let soul = 400;
    let GoodsUse::Souls(n) = goods_use(&p.w.params, soul) else { panic!("goods {soul} is a soul item") };
    p.w.obtain(Item { kind: ItemKind::Goods, id: soul, num: 2 });
    p.w.obtain(Item { kind: ItemKind::Goods, id: 117, num: 1 });
    p.w.obtain(Item { kind: ItemKind::Goods, id: 1000, num: 1 });
    assert_eq!(p.w.equipment.items, [ESTUS, soul, -1, -1, -1]);
    assert_eq!(p.w.fitting(opends::equip::Cell::Quick(2)), [117], "the Darksign fits, titanite does not");
    assert_eq!(p.w.quick_item(), ESTUS);
    p.w.cycle_quick();
    assert_eq!(p.w.quick_item(), soul);
    let (souls, charges) = (p.w.progress.souls, p.hero_mut().estus.charges);
    p.frame(opends::actor::Controls { use_item: true, ..Default::default() });
    assert_eq!((p.w.progress.souls, p.w.inventory.count(ItemKind::Goods, soul)), (souls + n, 1));
    assert_eq!(p.hero_mut().estus.charges, charges, "no Estus spent");
    assert!(!matches!(p.hero_mut().action, Action::Drink(_)));
    p.step(2);
    p.frame(opends::actor::Controls { use_item: true, ..Default::default() });
    assert_eq!(p.w.inventory.count(ItemKind::Goods, soul), 0);
    assert_eq!(p.w.quick_item(), ESTUS, "used up: back to the flask");
    p.step(2);
    p.frame(opends::actor::Controls { use_item: true, ..Default::default() });
    assert!((0..5).any(|_| {
        p.step(1);
        matches!(p.hero_mut().action, Action::Drink(_))
    }), "the flask again");
}

/// New Londo's lift: an m16 object (1601200) whose top stop is Firelink's lower landing.
const NEW_LONDO_LIFT: i32 = 1601200;
const FIRELINK_BONFIRE: [f32; 3] = [-51.8, -60.6, 55.7];
/// Firelink's lower landing beside the shaft, and the lift's centre.
const LIFT_LANDING: [f32; 3] = [-51.0, -74.0, 50.0];
const LIFT_SHAFT: [f32; 3] = [-55.0, -74.0, 50.0];
const LIFT_TOP: f32 = -74.0;
const LIFT_BOTTOM: f32 = -136.5;
/// New Londo's floor east of the shaft's foot.
const NEW_LONDO_FOOT: [f32; 3] = [-49.5, -136.5, 50.0];

fn lift_y(p: &Play) -> f32 {
    let i = p.s.object_parts.iter().position(|o| o.entity_id == NEW_LONDO_LIFT).expect("the New Londo lift is loaded");
    p.host.object_center(i)[1]
}

/// Stands on the lift until the hero is near `y` (at most `secs`), checking he rides it.
fn ride(p: &mut Play, y: f32, secs: f32) {
    let hp = p.w.hero.as_ref().unwrap().1.hp;
    let mut rode = false;
    for _ in 0..(secs * 30.0) as usize {
        rode |= p.host.riding(&p.s);
        if (p.hero()[1] - y).abs() < 0.3 && !p.host.anim_playing(p.s.object_parts.iter().position(|o| o.entity_id == NEW_LONDO_LIFT).unwrap()) {
            break;
        }
        p.step(1);
        let h = &p.w.hero.as_ref().unwrap().1;
        assert!(!matches!(h.action, opends::actor::Action::Fall | opends::actor::Action::Land), "rides, not falls: {:?} at {:?}", h.action, h.body.pos);
    }
    assert!((p.hero()[1] - y).abs() < 0.3, "the lift reached {y}: hero at {:?}, lift at {}", p.hero(), lift_y(p));
    assert!(rode, "riding (no autosave) while the lift moved");
    assert_eq!(p.w.hero.as_ref().unwrap().1.hp, hp, "no fall damage");
}

/// The lift to New Londo: it and its events live in New Londo's map, which isn't loaded in
/// Firelink, so Firelink borrows them (`opends::guest`), and the hit-filter-17 pads across the shaft let the rider
/// through.
#[test]
fn firelink_lift_down_to_new_londo_and_back_up() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_02_00_00");
    for n in &mut p.w.npcs {
        n.ai = false;
    }
    p.wait(1.0);
    assert!((lift_y(&p) - LIFT_TOP).abs() < 1.0, "the lift waits at Firelink: {}", lift_y(&p));
    // From the bonfire down to the lower landing, onto the lift.
    p.put(FIRELINK_BONFIRE, 180.0);
    walk_navmesh(&v, &mut p, LIFT_LANDING, &|_| false);
    let at = p.run_to(LIFT_SHAFT, 4.0);
    assert!((at[0] - LIFT_SHAFT[0]).hypot(at[2] - LIFT_SHAFT[2]) < 1.0, "on the lift: {at:?}");
    ride(&mut p, LIFT_BOTTOM, 25.0);
    assert!(!p.host.riding(&p.s), "the lift stopped: autosave may write again");
    // Off the lift onto New Londo's floor: the map switches there.
    p.run_to(NEW_LONDO_FOOT, 4.0);
    p.wait(0.5);
    assert_eq!(p.standing_in(), Some("m16_00_00_00"), "in New Londo at {:?}", p.hero());
    assert_eq!(p.w.deaths, 0);
    // New Londo, with the flags Firelink left: the lift waits at the bottom; back up on it.
    let flags: Vec<(i64, bool)> = p.flags.iter().map(|(k, v)| (*k, *v)).collect();
    let mut q = Play::with_flags(&v, "m16_00_00_00", &flags);
    for n in &mut q.w.npcs {
        n.ai = false;
    }
    q.put(NEW_LONDO_FOOT, 270.0);
    q.wait(1.0);
    assert!((lift_y(&q) - LIFT_BOTTOM).abs() < 1.0, "the lift waits at the bottom: {}", lift_y(&q));
    q.run_to([LIFT_SHAFT[0], LIFT_BOTTOM, LIFT_SHAFT[2]], 4.0);
    ride(&mut q, LIFT_TOP, 25.0);
    q.run_to(LIFT_LANDING, 4.0);
    q.wait(0.5);
    assert_eq!(q.standing_in(), Some("m10_02_00_00"), "back on Firelink's floor at {:?}", q.hero());
}

/// The lift left at the bottom: Firelink's lever calls it up.
#[test]
fn firelink_lever_calls_the_new_londo_lift_up() {
    let Some(v) = game() else { return };
    let mut p = Play::with_flags(&v, "m10_02_00_00", &[(11600201, true)]);
    for n in &mut p.w.npcs {
        n.ai = false;
    }
    p.wait(1.0);
    assert!((lift_y(&p) - LIFT_BOTTOM).abs() < 1.0, "at the bottom: {}", lift_y(&p));
    p.put([-51.05, -73.5, 52.995], -90.0);
    p.step(2);
    assert!(p.host.ui.prompt.is_some(), "the lever offers itself");
    p.press();
    p.wait(15.0);
    assert!((lift_y(&p) - LIFT_TOP).abs() < 1.0, "called up: {}", lift_y(&p));
}

/// Lift levers work every time (they were one-shot like doors).
#[test]
fn new_londo_lever_calls_the_lift_every_time() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m16_00_00_00");
    for n in &mut p.w.npcs {
        n.ai = false;
    }
    let lever = [-50.2, -136.5, 48.6];
    for round in 0..2 {
        p.wait(1.0);
        assert!((lift_y(&p) - LIFT_TOP).abs() < 1.0, "round {round}: the lift is up: {}", lift_y(&p));
        p.put(lever, 225.0);
        p.press();
        p.wait(15.0);
        assert!((lift_y(&p) - LIFT_BOTTOM).abs() < 1.0, "round {round}: called down: {}", lift_y(&p));
        // Ride it up and step off, so it is up again.
        p.put([LIFT_SHAFT[0], LIFT_BOTTOM, LIFT_SHAFT[2]], 0.0);
        ride(&mut p, LIFT_TOP, 25.0);
        p.run_to(LIFT_LANDING, 4.0);
    }
}

/// The Undead Parish borrows Firelink's Parish lift (1021000), and poses it where Firelink's
/// flags leave it (Firelink's constructor poses it by flags 11020300 / 11020302).
#[test]
fn the_parish_borrows_firelinks_lift_where_it_rests() {
    let Some(v) = game() else { return };
    let lift_y = |p: &Play| {
        let i = p.s.object_parts.iter().position(|o| o.entity_id == 1021000).expect("the Parish lift is loaded");
        p.host.object_center(i)[1]
    };
    for flags in [vec![], vec![(11020300, true), (11020302, true)], vec![(11020300, true), (11020302, false)]] {
        let mut home = Play::with_flags(&v, "m10_02_00_00", &flags);
        let mut guest = Play::with_flags(&v, "m10_01_00_00", &flags);
        home.wait(1.0);
        guest.wait(1.0);
        let (h, g) = (lift_y(&home), lift_y(&guest));
        assert!((h - g).abs() < 0.5, "flags {flags:?}: Firelink has the lift at {h}, the Parish at {g}");
    }
}

/// The game's sounds follow what the hero does: an Estus drink, a sword swing, being hit. They
/// are his clips' own (TAE): the gulp `c999999988`, the longsword's whoosh `c000004200`
/// ("swing-sword-large"), the hurt thud `c999999996` and his cry `c000044441`.
#[test]
fn sounds_follow_drinking_swinging_and_hits() {
    use opends::actor::Controls;
    use opends::audio::{Cues, Snap};
    let Some(v) = game() else { return };
    let main = v.read("/sound/frpg_main.fev").unwrap();
    let mut p = Play::new(&v, "m10_01_00_00");
    let hero = p.w.hero.as_ref().unwrap().0;
    let mut cues = Cues::default();
    let mut heard: Vec<&'static str> = Vec::new();
    let mut his: Vec<(i32, i32)> = Vec::new();
    let mut run = |p: &mut Play, c: Controls, frames: usize, heard: &mut Vec<&'static str>, his: &mut Vec<(i32, i32)>| {
        for _ in 0..frames {
            p.frame(c);
            heard.extend(cues.update(Snap::of(&p.w)).into_iter().map(|c| c.0));
            his.extend(p.w.sounds.iter().filter(|s| s.0 == hero && s.1 == 1).map(|s| (s.1, s.2)));
        }
    };
    // Land and settle.
    run(&mut p, Controls::default(), 60, &mut heard, &mut his);
    assert!(p.hero_mut().body.grounded);
    assert!(heard.is_empty(), "standing still is silent: {heard:?}");
    his.clear();
    run(&mut p, Controls { use_item: true, ..Default::default() }, 1, &mut heard, &mut his);
    run(&mut p, Controls::default(), 90, &mut heard, &mut his);
    assert_eq!(his.iter().filter(|s| s.1 == 999_999_988).count(), 1, "one drink, one gulp: {his:?}");
    assert_eq!(opends::fev::event_waves(&main, "c999999988"), ["EST-drink"]);
    run(&mut p, Controls::default(), 90, &mut heard, &mut his);
    assert!(!matches!(p.hero_mut().action, opends::actor::Action::Drink(_)), "the drink is over");
    his.clear();
    run(&mut p, Controls { attack: true, ..Default::default() }, 2, &mut heard, &mut his);
    run(&mut p, Controls::default(), 60, &mut heard, &mut his);
    let swing = his.iter().find(|s| opends::fev::event_waves(&main, &format!("c{:09}", s.1)).iter().any(|w| w.starts_with("swing")));
    assert!(swing.is_some(), "the swing's whoosh: {his:?}");
    // Losing HP without being hit (poison, a fall) makes no hit sound.
    his.clear();
    p.w.hit_sounds.clear();
    let hp = p.hero_mut().hp;
    p.hero_mut().hp = hp - 20.0;
    run(&mut p, Controls::default(), 2, &mut heard, &mut his);
    assert!(his.is_empty() && p.w.hit_sounds.is_empty(), "{his:?} {:?}", p.w.hit_sounds);
    // An attack from the front that gets through and breaks his poise: he flinches (a blow
    // his poise holds makes only its hit sound, as in DS1: the cry is the flinch clip's).
    let h = p.hero();
    let front = [h[0] + p.hero_mut().facing.sin(), h[1], h[2] + p.hero_mut().facing.cos()];
    let blow = opends::combat::Attack { poise_dmg: 200.0, ..opends::combat::Attack::new(50.0, 0.5, [-1, -1]) };
    let (r, _) = p.hero_mut().receive(&blow, front);
    assert_eq!(r, opends::actor::HitResult::Hurt);
    run(&mut p, Controls::default(), 15, &mut heard, &mut his);
    assert!(his.contains(&(1, 999_999_996)) && his.contains(&(1, 44441)), "the thud and his cry: {his:?}");
    assert!(heard.is_empty(), "no flat cues on top: {heard:?}");
}

/// Doors and barred gates block: their drawn triangles are one-sided (or gappy), so their
/// Havok boxes collide too. Every closed ObjAct door of the Asylum (cell doors o8540, the big
/// doors) and of the Burg blocks a run straight at it from either side.
#[test]
fn closed_doors_and_barred_gates_block_from_both_sides() {
    let Some(v) = game() else { return };
    let mut checked = 0;
    for map in [ASYLUM, "m10_01_00_00"] {
        let mut p = Play::new(&v, map);
        // Closed ObjActs prompting "Open" (10010400): doors and gates, not levers, nor doors the
        // map's flags already opened.
        let doors: Vec<usize> = p.host.objacts.iter().filter(|a| a.msg == 10010400 && !a.used).map(|a| a.object).collect();
        for o in doors {
            let part = p.s.object_parts[o].clone();
            let (ex, ez, ey) = (part.hi[0] - part.lo[0], part.hi[2] - part.lo[2], part.hi[1] - part.lo[1]);
            // Door-sized only; Burg door 1011318 is swung open by an event as the
            // hero comes near, as in DS1.
            if ey < 1.5 || ex.max(ez) < 0.8 || part.entity_id == 1011318 {
                continue;
            }
            let c = [(part.lo[0] + part.hi[0]) / 2.0, part.lo[1] + 0.3, (part.lo[2] + part.hi[2]) / 2.0];
            let (nx, nz) = (part.yaw.sin(), part.yaw.cos());
            for side in [-1.0f32, 1.0] {
                let at = |d: f32| [c[0] + nx * side * d, c[1], c[2] + nz * side * d];
                let start = at(2.0);
                // Only where there is floor at the door's level on that side.
                if p.collider.ground(start[0], start[2], start[1] + 1.0, 3.0).is_none_or(|g| (g - part.lo[1]).abs() > 1.0) {
                    continue;
                }
                p.put(start, 0.0);
                let end = p.run_to(at(-2.0), 3.0);
                let past = ((end[0] - c[0]) * nx + (end[2] - c[2]) * nz) * -side;
                assert!(past < 0.0, "{map} {} ({}): ran through from side {side}, {past:.2} m past", part.name, part.model);
                checked += 1;
            }
        }
    }
    assert!(checked >= 30, "{checked} door sides checked");
}

/// Firelink's MSB holds start-disabled treasures whose lot chains list every key item, Estus
/// level, Lord Soul and ember (DS1 uses them to hand back lost key items). Only enabled
/// treasures can be picked up, each gives its own few items, and a set sharing one flag
/// (the Burg's Thief Mask + Black Leather set) comes whole.
#[test]
fn pickups_give_their_own_items_only() {
    let Some(v) = game() else { return };
    for map in [ASYLUM, "m10_02_00_00", "m10_01_00_00"] {
        let p = Play::new(&v, map);
        let hidden = p.host.treasures.iter().filter(|t| t.disabled).count();
        if map == "m10_02_00_00" {
            assert!(hidden >= 8, "Firelink's hidden key-item treasures start disabled ({hidden})");
        }
        for t in p.host.treasures.iter().filter(|t| !t.disabled) {
            let (mut f, mut rng) = (opends::talk::Flags::default(), opends::inventory::Rng::default());
            let items: Vec<_> = t.lots.iter().flat_map(|&l| opends::inventory::award_lot(&p.w.params, l, &mut f, &mut rng)).collect();
            assert!(items.len() <= 6, "{map} treasure {:?} gives {}", t.lots, opends::inventory::describe(&p.w.names, &items));
        }
    }
    let p = Play::new(&v, "m10_01_00_00");
    let (mut f, mut rng) = (opends::talk::Flags::default(), opends::inventory::Rng::default());
    let set = opends::inventory::award_lot(&p.w.params, 1010380, &mut f, &mut rng);
    assert_eq!(opends::inventory::describe(&p.w.names, &set), "Thief Mask, Black Leather Armor, Black Leather Gloves, Black Leather Boots, Target Shield");
}

/// DS1's Start menu: its gesture names are the game's
/// own (menu FMG 70, 127000..), every gesture has its clip on the real hero, and choosing
/// Praise the Sun from the menu plays it and returns to idle.
#[test]
fn start_menu_gestures_play_on_the_hero() {
    use opends::actor::{Action, GESTURE_CLIPS};
    let Some(v) = game() else { return };
    let menu = opends::character::read_bnd(&v, "/msg/ENGLISH/menu.msgbnd.dcx").unwrap();
    let fmg = opends::fmg::parse(&menu.iter().find(|f| f.id == 70).unwrap().data).unwrap();
    for (i, (name, _)) in GESTURE_CLIPS.iter().enumerate() {
        let text = fmg.entries.iter().find(|e| e.0 == 127000 + i as i32).map(|e| e.1.as_str());
        assert_eq!(text, Some(*name), "gesture {i}");
    }
    let mut p = Play::new(&v, ASYLUM);
    p.wait(1.0);
    let missing: Vec<_> = GESTURE_CLIPS.iter().zip(&p.hero_mut().clips.gestures).filter(|(_, c)| c.is_none()).map(|(g, _)| g.0).collect();
    assert!(missing.is_empty(), "gestures without a clip: {missing:?}");
    let praise = GESTURE_CLIPS.iter().position(|g| g.0 == "Praise the Sun").unwrap();
    // A new character lacks it until Solaire teaches it (talk c1_66(7)).
    assert!(!p.w.known_gestures().contains(&praise));
    p.w.talk_item(opends::talk::ItemRequest::Gesture(praise as u8));
    let row = p.w.known_gestures().iter().position(|&g| g == praise).unwrap();
    // The gesture button (G / pad Select), as Select in DS1.
    p.w.toggle_gestures();
    p.w.start_menu_input(row as i32, false, false);
    p.w.start_menu_input(0, true, false);
    assert!(p.w.start_menu.is_none());
    let h = p.hero_mut();
    let clip = h.anim.clip;
    assert_eq!((h.action, Some(clip)), (Action::Gesture, h.clips.gestures[praise]));
    assert_eq!(p.chars[0].anims.clip_names.get(clip).map(String::as_str), Some("a00_6801"));
    p.wait(8.0);
    assert_eq!(p.hero_mut().action, Action::Idle, "the gesture ends");
}

/// Passing through a fog gate is a smooth walk: every frame moves the hero a walking step,
/// none jumps, and he ends 2.5 m on, past the fog, with DS1's own fog walk (a00_7410, 3 s,
/// slow at first), not the walk loop.
#[test]
fn fog_gate_is_walked_through_smoothly() {
    let Some(v) = game() else { return };
    // After the escape (flags as the escape leaves them), at the Asylum Demon's upper fog gate.
    let flags = [(11810002, true), (11810310, true), (11810312, true), (11810315, true), (11810000, true)];
    let mut p = Play::with_flags(&v, ASYLUM, &flags);
    let fog = p.obj(1811990);
    let (_, lo, hi) = p.host.parts[fog];
    p.put([3.2, 211.0, -37.0], 0.0);
    p.step(15);
    let at = p.run_to([3.2, 209.0, -34.6], 4.0);
    assert!(p.host.ui.prompt.is_some(), "the fog gate offers to traverse at {at:?}");
    p.press();
    let start = p.hero();
    let mut last = start;
    let mut longest: f32 = 0.0;
    let (mut frames, mut clips) = (0, std::collections::BTreeSet::new());
    let mut first_second = 0.0;
    for f in 0..150 {
        p.step(1);
        let q = p.hero();
        longest = longest.max((q[0] - last[0]).hypot(q[2] - last[2]));
        last = q;
        if p.hero_mut().fog_walk.is_some() {
            frames = f + 1;
            let c = p.hero_mut().anim.clip;
            clips.insert(p.chars[0].anims.clip_names[c].clone());
        }
        if f == 29 {
            first_second = (q[0] - start[0]).hypot(q[2] - start[2]);
        }
    }
    assert_eq!(clips.into_iter().collect::<Vec<_>>(), ["a00_7410"], "DS1's fog walk clip");
    let secs = frames as f32 * common::DT;
    assert!((2.7..3.3).contains(&secs), "as long as the clip: {secs:.2} s");
    assert!(first_second < 0.9, "slow at first, as the clip: {first_second:.2} m in the first second");
    assert!(longest < 0.1, "no jump: longest step {longest:.2} m");
    assert!(last[2] > hi[2] + 1.0, "walked through to the far side: {last:?} (fog {lo:?}..{hi:?})");
    assert!(p.hero_mut().fog_walk.is_none(), "the walk ended");
}

/// Two kinds of attack: the hero's R2 is the weapon's heavy chain
/// (3300/3301): its own hit window and judge, hitting harder than R1 and costing more stamina.
#[test]
fn heavy_attack_is_its_own_harder_swing() {
    use opends::actor::{Action, Controls, HEAVY};
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    p.wait(1.0);
    let (light, heavy) = (p.w.attack_judge.expect("light judge"), p.w.heavy_judge.expect("heavy judge"));
    assert_ne!(light, heavy);
    let atk = |j| opends::combat::pc_attack(&p.w.params, p.w.weapon, j, &p.w.progress.attrs).unwrap();
    let (l, h) = (atk(light), atk(heavy));
    assert!(h.phys > l.phys && h.stamina >= l.stamina, "heavy {} / {} vs light {} / {}", h.phys, h.stamina, l.phys, l.stamina);
    assert_eq!((p.hero_mut().attack_cost, p.hero_mut().heavy_cost), (l.stamina, h.stamina));
    let st = p.hero_mut().stamina;
    p.frame(Controls { heavy: true, ..Default::default() });
    assert_eq!(p.hero_mut().action, Action::Attack(HEAVY));
    assert!(p.hero_mut().stamina <= st - h.stamina + 1.0);
    // Its hit window opens with the heavy judge.
    assert!((0..90).any(|_| {
        p.step(1);
        p.hero_mut().attack_active
    }));
}

/// The Burg ladder the DS1 way: on from the landing (7020 turns round onto the rungs), down
/// rung by rung with the hands alternating (7021 / 7022, never the same twice), off at the
/// foot (7023 / 7024) standing; then up a few rungs and roll to slide down (7000-7002).
#[test]
fn hero_climbs_down_the_burg_ladder_and_slides() {
    use opends::actor::{Action, Controls};
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_01_00_00");
    for n in &mut p.w.npcs {
        n.ai = false;
    }
    let l = *p.s.ladders.iter().find(|l| (l.base[0] - 11.82).abs() < 0.2 && (l.base[2] - 132.81).abs() < 0.2).unwrap();
    let name = |p: &mut Play, c: usize| p.chars[0].anims.clip_names[c].clone();
    // From the landing.
    p.put(l.top, l.yaw.to_degrees() + 180.0);
    p.wait(0.3);
    p.press();
    assert!(p.hero_mut().body.climbing.is_some(), "grabbed from the top");
    let first = p.hero_mut().anim.clip;
    assert_eq!(name(&mut p, first), "a00_7020");
    let mut rungs: Vec<String> = Vec::new();
    let mut frames = 0;
    while p.hero_mut().body.climbing.is_some() && frames < 30 * 40 {
        p.frame(Controls { mv: [0.0, -1.0], ..Default::default() });
        let c = p.hero_mut().anim.clip;
        let n = name(&mut p, c);
        if rungs.last() != Some(&n) {
            rungs.push(n);
        }
        frames += 1;
    }
    let downs: Vec<&String> = rungs.iter().filter(|n| *n == "a00_7021" || *n == "a00_7022").collect();
    assert!(downs.len() >= 4, "{rungs:?}");
    assert!(downs.windows(2).all(|w| w[0] != w[1]), "hands alternate: {rungs:?}");
    assert!(rungs.iter().any(|n| n == "a00_7023" || n == "a00_7024"), "stepped off at the foot: {rungs:?}");
    p.wait(0.5);
    let q = p.hero();
    assert!((q[1] - l.base[1]).abs() < 0.3 && p.hero_mut().body.grounded, "standing at the foot: {q:?} vs {:?}", l.base);
    assert!(matches!(p.hero_mut().action, Action::Idle | Action::Run | Action::Walk), "{:?}", p.hero_mut().action);
    // Up a few rungs, then roll: slide to the foot. Sprint (B) held all the way up, as when
    // running to the ladder on the pad: it must not slide.
    p.put(l.base, l.yaw.to_degrees());
    p.press();
    for _ in 0..60 {
        p.frame(Controls { mv: [0.0, 1.0], sprint: true, ..Default::default() });
    }
    assert!(p.hero_mut().body.climbing.is_some(), "still on the ladder with B held going up");
    let high = p.hero()[1];
    assert!(high > l.base[1] + 1.5, "climbed: {high}");
    p.frame(Controls { roll: true, ..Default::default() });
    let mut slid = Vec::new();
    for _ in 0..90 {
        p.frame(Controls::default());
        let c = p.hero_mut().anim.clip;
        let n = name(&mut p, c);
        if slid.last() != Some(&n) {
            slid.push(n);
        }
    }
    assert!(slid.starts_with(&["a00_7001".to_string()]) || slid.contains(&"a00_7001".to_string()), "slid: {slid:?}");
    assert!(slid.contains(&"a00_7002".to_string()), "landed: {slid:?}");
    assert!(p.hero_mut().body.climbing.is_none() && (p.hero()[1] - l.base[1]).abs() < 0.3, "at the foot after sliding: {:?}", p.hero());
}

/// DS1's start (the reference walkthrough, part 1, 6:09-8:50): a new game starts in the class's armour with the Straight Sword Hilt and no
/// flask (CharaInitParam 2000 + class). The class's own weapons lie on the Asylum's corpses,
/// only that class's (event 11810400, IfPlayersClass); Oscar's "help" sets 11810590 and the
/// common event 911 hands over lot 1082, the Estus Flask, which comes full.
#[test]
fn a_new_game_starts_with_the_hilt_and_gets_estus_from_oscar() {
    use opends::equip::{is_bare, ESTUS, LEFT, RIGHT};
    use opends::inventory::ItemKind;
    let Some(v) = game() else { return };
    // Class gear lots per class (ItemLotParam 1810100..1810330), the Hunter's bow and arrows
    // chained on 1810220.
    let class_lots: [&[i64]; 10] = [
        &[1810100, 1810110],
        &[1810120, 1810130],
        &[1810140, 1810150],
        &[1810160, 1810170],
        &[1810180, 1810190],
        &[1810200, 1810210, 1810220],
        &[1810230, 1810240, 1810250],
        &[1810260, 1810270, 1810280],
        &[1810290, 1810300, 1810310],
        &[1810320, 1810330],
    ];
    let all: Vec<i64> = class_lots.iter().flat_map(|l| l.iter().copied()).collect();
    for (k, lots) in class_lots.iter().enumerate() {
        let class = 3000 + k as i32;
        let mut p = Play::new_game(&v, class);
        p.step(3);
        let mut open: Vec<i64> = p.host.treasures.iter().filter(|t| !t.disabled).flat_map(|t| t.lots.iter().copied()).filter(|l| all.contains(l)).collect();
        open.sort_unstable();
        assert_eq!(open, lots.to_vec(), "class {class}: only its own corpses");
        if k == 0 {
            assert_eq!(p.w.equipment.ids[RIGHT], 212000, "the Straight Sword Hilt");
            assert!(is_bare(LEFT, p.w.equipment.ids[LEFT]), "no shield");
            assert_eq!(p.w.equipment.ids[3], 211000, "the class's armour stays on");
            assert_eq!((p.hero_mut().estus.max, p.w.quick_item()), (0, -1), "no flask yet");
            // Oscar's gift.
            p.flags.insert(11810590, true);
            p.step(3);
            assert!(p.w.inventory.count(ItemKind::Goods, ESTUS) > 0, "lot 1082 awarded");
            assert!(p.host.ui.got.iter().any(|i| i.kind == ItemKind::Goods && i.id == ESTUS), "in DS1's item box (8:59 \"Estus Flask 5\"): {:?}", p.host.ui.got);
            let e = p.hero_mut().estus;
            assert_eq!((e.max, e.charges, p.w.quick_item()), (5, 5, ESTUS), "a full flask in the first item slot");
        }
    }
}

/// Firelink Shrine's bonfire is kindled from the start (RegisterBonfire's standard level 10): a
/// rest there gives 10 Estus, the Asylum's 5 (the reference walkthrough, part 1: 4 left at 12:43,
/// 10 after resting at 13:01). The flask must have been found first.
#[test]
fn firelinks_bonfire_gives_ten_estus() {
    let Some(v) = game() else { return };
    for (map, flag, want) in [("m10_02_00_00", 11020992, 10), (ASYLUM, 11810984, 5)] {
        let mut p = Play::with_flags(&v, map, &[(flag, true)]);
        let b = p.host.bonfires.iter().find(|b| b.flag == flag).cloned().expect("bonfire registered");
        let at = p.host.parts[b.object].0;
        p.hero_mut().estus.charges = 1;
        // A spent Fireball comes back too (part 1: 7 before the rest, 8 after). The Warrior's
        // Attunement 8 has no slot for it: 10 gives one.
        p.w.progress.attrs[1] = 10;
        p.w.equipment.spells[0] = 4000;
        p.w.equipment.casts[0] = 7;
        p.put([at[0] + 1.0, at[1], at[2]], -90.0);
        p.press();
        p.step(2);
        let e = p.hero_mut().estus;
        assert_eq!((e.max, e.charges), (want, want), "{map}: rest at kindling level {}", b.kindle);
        assert_eq!(p.w.equipment.casts[0], 8, "{map}: spells refilled");
    }
    // No flask yet: a rest gives none.
    let mut p = Play::new_game(&v, 3000);
    p.flags.insert(11810984, true);
    p.step(2);
    let b = p.host.bonfires.iter().find(|b| b.flag == 11810984).cloned().unwrap();
    let at = p.host.parts[b.object].0;
    p.put([at[0] + 1.0, at[1], at[2]], -90.0);
    p.press();
    p.step(2);
    assert_eq!(p.hero_mut().estus.max, 0);
}

/// No rest while the hero is busy (mid-drink): the bonfire does nothing until he is free, so
/// the game never waits for a sit that can't start.
#[test]
fn rest_waits_for_a_free_hero_and_leave_hands_control_back() {
    use opends::actor::Action;
    let Some(v) = game() else { return };
    let mut p = Play::with_flags(&v, ASYLUM, &[(11810984, true)]);
    let b = p.host.bonfires.iter().find(|b| b.flag == 11810984).cloned().expect("bonfire");
    let at = p.host.parts[b.object].0;
    p.put([at[0] + 1.0, at[1], at[2]], -90.0);
    p.frame(opends::actor::Controls { use_item: true, ..Default::default() });
    assert!(matches!(p.hero_mut().action, Action::Drink(_)), "drinking");
    let left = p.hero_mut().estus.charges;
    p.press();
    p.step(2);
    assert_eq!(p.hero_mut().estus.charges, left, "no rest mid-drink");
    assert!(!matches!(p.hero_mut().action, Action::Rest(_)));
    p.wait(4.0);
    p.press();
    p.step(2);
    assert!(matches!(p.hero_mut().action, Action::Rest(_)), "rests once free");
    assert_eq!(p.hero_mut().estus.charges, 5);
    // Seated, the menu opens; Leave stands him up and hands control back.
    p.wait(3.5);
    assert_eq!((p.hero_mut().action, p.w.bonfire_menu), (Action::Rest(1), Some(0)));
    p.w.leave_bonfire();
    p.wait(3.5);
    assert_eq!((p.hero_mut().action, p.w.resting, p.w.bonfire_menu), (Action::Idle, None, None));
    p.frame(opends::actor::Controls { attack: true, ..Default::default() });
    assert!(matches!(p.hero_mut().action, Action::Attack(_)), "free to attack again");
}

/// Stairs: the hero climbs them a step at a time (0.2 m every few frames); the camera glides instead.
#[test]
fn the_camera_glides_over_stairs() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_02_00_00");
    for (from, to, deg) in [(STAIR_FOOT, STAIR_TOP, -120.0f32), (STAIR_TOP, STAIR_FOOT, 60.0)] {
        p.put(from, deg);
        p.step(10);
        let (mut eye, mut feet, mut drawn) = (vec![], vec![], vec![]);
        for _ in 0..180 {
            let h = p.hero();
            let (dx, dz) = (to[0] - h[0], to[2] - h[2]);
            if dx.hypot(dz) < 0.4 {
                break;
            }
            p.w.cam_yaw = dx.atan2(dz);
            p.frame(opends::actor::Controls { mv: [0.0, 1.0], ..Default::default() });
            // Along the camera's own view, as drawn (it is pulled in by the stairs' walls).
            eye.push(p.w.camera(&p.collider, opends::math::dir_from_angles(p.w.cam_yaw, p.w.cam_pitch)).unwrap().0[1]);
            feet.push(p.hero()[1]);
            drawn.push(p.w.draw_y.unwrap());
        }
        let jolt = |y: &[f32]| y.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs()).fold(0.0f32, f32::max);
        assert!((feet[feet.len() - 1] - feet[0]).abs() > 4.0, "the whole flight: {feet:?}");
        assert!(jolt(&feet) > 0.15, "he takes the steps one by one");
        assert!(jolt(&eye) < 0.08, "the camera glides: {} (feet {})", jolt(&eye), jolt(&feet));
        // ... riding the flight's slope: once moving, his feet stay within half a step of the
        // steps (the first quarter second, before the slope is known, at most 0.15 m).
        let gap = |r: std::ops::Range<usize>| drawn[r.clone()].iter().zip(&feet[r]).map(|(d, f)| (d - f).abs()).fold(0.0f32, f32::max);
        let (all, steady) = (gap(0..feet.len()), gap(15..feet.len() - 4));
        assert!(jolt(&drawn) < 0.08, "the drawn body glides too (1.6): {}", jolt(&drawn));
        assert!(all < 0.16 && steady < 0.1, "feet stay near the steps: {all} / {steady}");
        // ... and settles on the landing.
        p.step(30);
        let view = opends::math::dir_from_angles(p.w.cam_yaw, p.w.cam_pitch);
        let y = p.w.camera(&p.collider, view).unwrap().0[1];
        p.step(1);
        assert!((p.w.camera(&p.collider, view).unwrap().0[1] - y).abs() < 0.01);
    }
}

/// Anor Londo starts in the sunset (DrawParam bank slot 0, the day sky m9000 drawn, the night
/// sky 1513401 hidden); with Gwynevere's event done (11510400) the events switch to slot 1 and
/// the night sky.
#[test]
fn anor_londo_stays_sunlit_until_gwynevere_dies() {
    let Some(v) = game() else { return };
    let p = Play::new(&v, "m15_01_00_00");
    assert_eq!(p.host.drawparam_slot, 0);
    assert!(p.host.parts_off.contains(&1513401) && !p.host.parts_off.contains(&1513400), "{:?}", p.host.parts_off);
    let p = Play::with_flags(&v, "m15_01_00_00", &[(11510400, true)]);
    assert_eq!(p.host.drawparam_slot, 1);
    assert!(p.host.parts_off.contains(&1513400) && !p.host.parts_off.contains(&1513401), "{:?}", p.host.parts_off);
    // Slot 0 is the plain "m15_" bank (the map's block number is not a slot).
    assert_eq!(opends::drawparam::Banks::load(&v, "m15_01_00_00").unwrap().prefix, "m15_");
    assert_eq!(opends::drawparam::Banks::load_slot(&v, "m15_01_00_00", 1).unwrap().prefix, "m15_1_");
}

/// The plunging attack (part 1, onto the Asylum Demon). Falling and pressing attack
/// starts it (3800), the blade-down fall loops (3801) until the ground, and the landing is the
/// impact (3810), opening its own hit window at once: what is below is struck as by any swing
/// (the scenario world has no enemies; the swing -> damage path is the attacks' own).
#[test]
fn falling_and_attacking_is_a_plunge_that_strikes_on_landing() {
    use opends::actor::{Action, Controls};
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    p.put([3.2, 198.1, -6.0], 180.0);
    let ground = p.hero();
    // Lift the hero 15 m: the loop shows past 12.6 m of fall (g 22, after 0.5 s and the 0.57 s
    // start clip; the demon drop, ~6 m, goes start -> impact) and 16 m is lethal.
    p.hero_mut().body = opends::player::Player::new([ground[0], ground[1] + 15.0, ground[2]]);
    p.hero_mut().god = true;
    for _ in 0..15 {
        p.frame(Controls::default());
    }
    assert_eq!(p.hero_mut().action, Action::Fall);
    p.frame(Controls { attack: true, ..Default::default() });
    assert_eq!(p.hero_mut().action, Action::Plunge(0));
    let mut seen = vec![];
    let mut impact_window = false;
    let swings0 = p.hero_mut().swings;
    for _ in 0..120 {
        p.frame(Controls::default());
        let h = p.hero_mut();
        if seen.last() != Some(&h.action) {
            seen.push(h.action);
        }
        impact_window |= h.action == Action::Plunge(2) && h.judge.is_some();
    }
    assert!(seen.starts_with(&[Action::Plunge(0), Action::Plunge(1), Action::Plunge(2)]), "{seen:?}");
    assert!(impact_window, "the impact opens a hit window");
    assert!(p.hero_mut().swings >= swings0 + 2, "the fall and the impact are separate swings");
    // Back on his feet afterwards, on the ground.
    assert!(matches!(seen.last(), Some(Action::Idle | Action::Run)), "{seen:?}");
    assert!((p.hero()[1] - ground[1]).abs() < 0.5);
    // Pressed right off the ledge (0.13 s, before the fall registers at 0.3 s): still a plunge.
    p.wait(2.0);
    p.hero_mut().body = opends::player::Player::new([ground[0], ground[1] + 12.0, ground[2]]);
    for i in 0..30 {
        p.frame(Controls { attack: i == 4, ..Default::default() });
    }
    assert!(matches!(p.hero_mut().action, Action::Plunge(_)), "{:?}", p.hero_mut().action);
    p.wait(3.0);
    // A short drop (a stair step's height): he lands first and the press is a normal swing.
    p.hero_mut().body = opends::player::Player::new([ground[0], ground[1] + 0.3, ground[2]]);
    let mut swung = false;
    for i in 0..20 {
        p.frame(Controls { attack: i == 1, ..Default::default() });
        swung |= p.hero_mut().action == Action::Attack(0);
        assert!(!matches!(p.hero_mut().action, Action::Plunge(_)));
    }
    assert!(swung, "the press is kept as a swing");
}

/// DS1's special swings (part 1), from the wiki's controls page. Stick forward and
/// R1 together kicks (3100: a bodily strike, PC behaviour 410 -> AtkParam_Pc 210, no damage
/// but poise 45 and a guard break), with R2 it is the jumping attack (3600); R1 while sprinting
/// is the running attack (3500), R1 right after a roll the rolling attack (3900). Already
/// running (the stick pushed earlier) R1 is the normal first swing.
#[test]
fn forward_with_attack_kicks_or_leaps_and_sprint_or_roll_attacks_differ() {
    use opends::actor::{Action, Controls, JUMP_ATTACK, KICK, ROLL_ATTACK, RUN_ATTACK};
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    let fwd = Controls { mv: [0.0, 1.0], ..Default::default() };
    let settle = |p: &mut Play| {
        p.put([3.2, 198.1, -6.0], 180.0);
        p.hero_mut().stamina = 200.0;
        p.wait(2.0);
    };
    let clip = |p: &mut Play| {
        let i = p.w.hero.as_ref().unwrap().1.anim.clip;
        p.chars[p.w.hero.as_ref().unwrap().0].anims.clip_names[i].clone()
    };
    // Kick: pushed and pressed on the same frame.
    settle(&mut p);
    p.frame(Controls { attack: true, ..fwd });
    assert_eq!(p.hero_mut().action, Action::Attack(KICK));
    assert!(clip(&mut p).ends_with("_3100"), "{}", clip(&mut p));
    let mut row = None;
    for _ in 0..40 {
        p.frame(Controls::default());
        let h = p.hero_mut();
        if h.judge.is_some() {
            row = Some((h.judge.unwrap(), h.judge_row));
        }
    }
    assert_eq!(row, Some((410, true)), "the kick strikes with PC behaviour 410");
    let atk = opends::combat::pc_behavior_attack(&p.w.params, p.w.weapon, 410, &p.w.progress.attrs).expect("kick attack");
    assert_eq!((atk.phys, atk.poise_dmg), (0.0, 45.0), "no damage, poise 45");
    // Jumping attack: pushed with R2.
    settle(&mut p);
    p.frame(Controls { heavy: true, ..fwd });
    assert_eq!(p.hero_mut().action, Action::Attack(JUMP_ATTACK));
    assert!(clip(&mut p).ends_with("_3600"));
    // Running for a second, then R1: the normal first swing.
    settle(&mut p);
    for _ in 0..30 {
        p.frame(fwd);
    }
    p.frame(Controls { attack: true, ..fwd });
    assert_eq!(p.hero_mut().action, Action::Attack(0));
    // Sprinting, then R1: the running attack.
    settle(&mut p);
    for _ in 0..30 {
        p.frame(Controls { sprint: true, ..fwd });
    }
    assert_eq!(p.hero_mut().action, Action::Sprint);
    p.frame(Controls { attack: true, sprint: true, ..fwd });
    assert_eq!(p.hero_mut().action, Action::Attack(RUN_ATTACK));
    assert!(clip(&mut p).ends_with("_3500"));
    // Rolling, then R1 (buffered): the rolling attack.
    settle(&mut p);
    p.frame(Controls { roll: true, ..fwd });
    assert_eq!(p.hero_mut().action, Action::Roll);
    let mut seen = None;
    for i in 0..40 {
        p.frame(Controls { attack: i == 5, ..Default::default() });
        if let Action::Attack(n) = p.hero_mut().action {
            seen = Some(n);
            break;
        }
    }
    assert_eq!(seen, Some(ROLL_ATTACK));
    assert!(clip(&mut p).ends_with("_3900"));
}

/// Two-handing (Y). The weapon takes its two-handed stance (a10: the
/// wepmotionBothHandId group), its swings are the +1000 ids (a23_4000..), blocking uses the
/// weapon's own guard (no parry), Strength counts x1.5 (wikidot controls) and the shield hangs
/// on the back; Y again goes back to one hand.
#[test]
fn y_two_hands_the_weapon_with_its_stance_swings_guard_and_strength() {
    use opends::actor::{Action, Controls};
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    p.put([3.2, 198.1, -6.0], 180.0);
    p.wait(1.0);
    let clip = |p: &Play| {
        let (ci, h) = p.w.hero.as_ref().unwrap();
        p.chars[*ci].anims.clip_names[h.anim.clip].clone()
    };
    assert!(!p.hero_mut().two_handed);
    let one_guard = p.hero_mut().guard.expect("a shield");
    assert!(one_guard.parry);
    p.frame(Controls { two_hand: true, ..Default::default() });
    p.wait(0.5);
    let h = p.hero_mut();
    assert!(h.two_handed);
    let g = h.guard.expect("the weapon blocks");
    assert!(!g.parry, "no parry two-handing");
    assert_ne!(g.cut, one_guard.cut, "the weapon's own guard");
    assert_eq!(clip(&p), "a10_0000", "two-handed stance");
    let ci = p.w.hero.as_ref().unwrap().0;
    assert!(p.chars[ci].left_on_back.get(), "the shield on the back");
    // Its swing is the two-handed one, and Strength counts x1.5.
    p.frame(Controls { attack: true, ..Default::default() });
    assert_eq!(p.hero_mut().action, Action::Attack(0));
    assert_eq!(clip(&p), "a23_4000");
    let attrs = p.w.progress.attrs;
    let one = opends::combat::pc_attack(&p.w.params, p.w.weapon, 0, &attrs).unwrap().phys;
    let two = opends::combat::pc_attack(&p.w.params, p.w.weapon, 0, &opends::combat::two_handed_attrs(&attrs)).unwrap().phys;
    assert!(two > one, "Strength x1.5: {one} -> {two}");
    // Y while swinging does nothing; once idle it goes back to one hand.
    p.frame(Controls { two_hand: true, ..Default::default() });
    assert!(p.hero_mut().two_handed);
    p.wait(3.0);
    p.frame(Controls { two_hand: true, ..Default::default() });
    p.wait(0.5);
    assert!(!p.hero_mut().two_handed);
    assert_eq!(p.hero_mut().guard.map(|g| g.parry), Some(true));
    assert!(!clip(&p).starts_with("a10_"), "{}", clip(&p));
    p.step(1);
    assert!(!p.chars[ci].left_on_back.get());
}

/// Which ambience plays where. Zones (MSB sound type 0 on boxes) play while the
/// hero is inside: the Asylum's "wet" box under the courtyard; small spheres and points are
/// sources heard nearby instead: the cell's burning "fry" (a 0.6 m sphere 1.8 m from the start).
#[test]
fn ambience_zones_hold_the_hero_and_small_regions_are_point_sources() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    p.step(2);
    let cell = p.hero();
    assert_eq!(p.host.ambience(cell), Vec::<String>::new(), "no zone in the cell");
    let near = p.host.emitters(cell, 15.0);
    assert!(near.first().is_some_and(|e| e.0 == "a180100001" && e.2 < 3.0), "{near:?}");
    assert!(p.host.emitters([cell[0] + 40.0, cell[1], cell[2]], 15.0).iter().all(|e| e.0 != "a180100001"), "out of range");
    let wet = p.host.sounds.iter().find(|s| s.sound_id == 180000003).and_then(|s| s.region.clone()).expect("the wet zone");
    let inside = [wet.pos[0], wet.pos[1] + 1.0, wet.pos[2]];
    assert_eq!(p.host.ambience(inside), vec!["a180000003".to_string()]);
}

/// Kindling: at a bonfire, Kindle needs human form and a humanity, adds 10 levels
/// (5 more Estus) and refills the flask at once; past 10 it needs the Rite of Kindling (2607).
/// The level is the hero's (saved), on top of the level the map script registers.
#[test]
fn kindle_spends_humanity_for_more_estus_up_to_the_rite() {
    use opends::progress::KindleError;
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    let k = p.host.bonfires.iter().position(|b| b.kindle == 0).expect("an unkindled bonfire");
    let b = p.host.bonfires[k].clone();
    p.flags.insert(b.flag, true);
    let at = p.host.parts[b.object].0;
    p.put([at[0] + 1.0, at[1], at[2]], 270.0);
    p.hero_mut().estus.max = 5;
    p.press();
    p.wait(1.0);
    assert_eq!(p.host.resting_at, Some(k), "resting at it");
    let kindle = |p: &mut Play| opends::mapevent::kindle(&mut p.w, &p.host);
    assert_eq!(kindle(&mut p), Err(KindleError::Hollow));
    p.w.progress.human = true;
    p.w.progress.humanity = 0;
    assert_eq!(kindle(&mut p), Err(KindleError::NoHumanity));
    p.w.progress.humanity = 3;
    p.hero_mut().estus.charges = 1;
    assert_eq!(kindle(&mut p), Ok(10));
    assert_eq!(p.w.progress.humanity, 2);
    let h = p.hero_mut();
    assert_eq!((h.estus.max, h.estus.charges), (10, 10), "5 more Estus, refilled");
    assert_eq!(kindle(&mut p), Err(KindleError::Full), "no Rite of Kindling");
    p.w.inventory.add(opends::inventory::Item { kind: opends::inventory::ItemKind::Goods, id: opends::progress::RITE_OF_KINDLING, num: 1 });
    assert_eq!(kindle(&mut p), Ok(20));
    assert_eq!(kindle(&mut p), Ok(30));
    assert_eq!(kindle(&mut p), Err(KindleError::Full));
    assert_eq!(p.hero_mut().estus.max, 20);
    assert_eq!(p.w.progress.kindle_level(b.flag, b.kindle), 30);
}

/// The Bell Gargoyles' fight starts: the fog event
/// (11015390) ends with a restart; DS1 sets an event's flag then too, and the intro (11010000)
/// waits on it, so walking onto the Parish roof plays scene 100110 and the boss wakes with its
/// health bar.
#[test]
fn bell_gargoyles_wake_once_the_hero_is_past_the_fog() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_01_00_00");
    p.put([17.4, 47.8, 71.5], 0.0);
    p.step(15);
    let at = p.run_to([17.4, 47.8, 73.4], 3.0);
    assert!(p.host.ui.prompt.is_some(), "the fog offers to traverse at {at:?}");
    p.press();
    p.step(90);
    assert!(p.flag(11015390), "the fog event's restart set its flag");
    assert!(!p.flag(11010000), "no intro yet: the hero is only just past the fog");
    let at = p.run_to([12.7, 48.3, 87.4], 8.0);
    p.step(30);
    assert!(p.flag(11010000), "the intro ran at {at:?}");
    assert!(p.host.cutscenes.iter().any(|c| c.0 == 100110), "scene 100110 queued: {:?}", p.host.cutscenes);
    assert!(p.host.ui.boss_bars.iter().any(|b| b.0 == 1010800), "Bell Gargoyle's bar: {:?}", p.host.ui.boss_bars);
}

/// Tail cuts: the first Bell Gargoyle's tail is a part the script makes
/// once the fight is on (11015397: CreateNpcPart 5350, 65 HP). Swings at it wear it down; at 0
/// the gargoyle reels (8000), its tail meshes (`#00#`, display mask bit 0) go, the cut tail
/// (c5352, 1010810) drops where it came off (dummy 130) and the Gargoyle Tail Axe (lot
/// 53520000) is the hero's. The event's flag is a temporary one (`1AAB5xxx`): after a death the
/// tail is back for the next attempt, but the lot's own flag (51010970) gives the axe only once.
#[test]
fn the_bell_gargoyles_tail_comes_off_for_the_tail_axe() {
    use opends::inventory::ItemKind;
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let axe = gp.int("ItemLotParam", 53520000, "lotItemId01").expect("the tail's lot");
    let mut p = Play::with_enemies(&v, "m10_01_00_00", &["c5350_0000", "c5350_0001", "c5352_0000"]);
    assert!(!p.w.npcs[2].enabled, "the cut tail waits, disabled");
    p.put([17.4, 47.8, 71.5], 0.0);
    p.step(15);
    p.run_to([17.4, 47.8, 73.4], 3.0);
    p.press();
    p.step(90);
    p.run_to([12.7, 48.3, 87.4], 8.0);
    p.wait(2.0);
    let g = p.w.npcs.iter().position(|n| n.entity == 1010800).unwrap_or_else(|| panic!("{:?}", p.w.npcs.iter().filter(|n| n.name.starts_with("c53")).map(|n| (n.entity, &n.name)).collect::<Vec<_>>()));
    assert_eq!(p.w.npcs[g].parts.iter().map(|x| (x.id, x.group, x.hp)).collect::<Vec<_>>(), [(5350, 1, 65.0)]);
    assert!(p.w.npcs[g].disp_mask & 1 != 0, "its tail shows");
    // Held still (no AI, no harm to the hero) with its tail's bones trailing behind it.
    p.w.npcs[g].ai = false;
    p.w.npcs[g].invincible = false;
    p.wait(1.0);
    let n = &p.w.npcs[g];
    assert_eq!(n.tail.len(), 10, "Tail1..Tail10");
    let (root, tip) = (n.tail[0], n.tail[9]);
    let len = (0..3).map(|k| (tip[k] - root[k]).powi(2)).sum::<f32>().sqrt();
    assert!(len > 1.5, "a long tail: {len} m from {root:?} to {tip:?}");
    // The hero beside its tail's far half, facing it, swinging.
    let at = n.tail[6];
    let side = [at[0] + 1.0, at[1], at[2]];
    p.put([side[0], p.hero()[1], side[2]], -90.0);
    let hp0 = p.w.npcs[g].stats.hp;
    for _ in 0..20 {
        p.frame(opends::actor::Controls { attack: true, ..Default::default() });
        p.step(20);
        if p.w.npcs[g].parts[0].hp < 65.0 {
            break;
        }
    }
    let part = p.w.npcs[g].parts[0].hp;
    assert!(part < 65.0 && p.w.npcs[g].stats.hp < hp0, "the swings land on the tail: part {part}, body {} of {hp0}", p.w.npcs[g].stats.hp);
    // Off it comes: the cut tail appears at the gargoyle's dummy 130 (on Tail1, ~1 m behind).
    p.w.npcs[g].parts[0].hp = 0.0;
    let t = p.w.npcs.iter().position(|t| t.entity == 1010810).unwrap();
    let mut frames = 0;
    while !p.w.npcs[t].enabled && frames < 60 {
        p.step(1);
        frames += 1;
    }
    assert!(p.w.npcs[t].enabled, "the cut tail is down");
    p.step(2);
    let (n, tail) = (&p.w.npcs[g], &p.w.npcs[t]);
    let d = ((tail.pos[0] - n.pos[0]).powi(2) + (tail.pos[2] - n.pos[2]).powi(2)).sqrt();
    assert!(d > 0.3 && d < 3.0, "it starts behind the gargoyle, at its dummy 130: {d} m ({:?} vs {:?})", tail.pos, n.pos);
    assert_eq!(tail.facing, n.facing, "turned as the gargoyle");
    p.wait(2.0);
    let n = &p.w.npcs[g];
    assert_eq!(n.disp_mask & 1, 0, "the tail meshes are gone");
    assert!(n.tail_part().is_none() && n.tail.is_empty());
    assert_eq!(p.w.inventory.count(ItemKind::Weapon, axe), 1, "the Gargoyle Tail Axe");
    assert!(p.flag(11015397) && p.flag(51010970), "the event is done, the lot taken");
    // After a death and the map's reload: the tail is back, the axe can't come again.
    p.die();
    p.wait(3.0);
    let n = &p.w.npcs[g];
    assert!(!p.flag(11015397) && n.disp_mask & 1 != 0, "a temporary flag: the tail is back");
    assert!(p.flag(51010970), "the lot's flag holds");
    let again = opends::inventory::award_lot(&p.w.params, 53520000, &mut p.flags, &mut p.w.rng);
    assert!(again.is_empty(), "no second axe: {again:?}");
    assert_eq!(p.w.inventory.count(ItemKind::Weapon, axe), 1);
}

/// Neighbouring maps show, as in DS1: while the player stands on a collision that a
/// ConnectCollision to another map shares, that map is drawn with the ConnectCollision's
/// display groups (in the neighbour's numbering). By Andre, the arch shows Sen's bridge.
#[test]
fn the_parish_and_sens_fortress_show_each_other_through_their_connect_collisions() {
    let Some(v) = game() else { return };
    let sens = "m15_00_00_00";
    let p = Play::new(&v, "m10_01_00_00");
    let arch = [87.5, 15.0, 110.0];
    assert!(p.s.connected_maps_at(&p.collider, arch).iter().any(|m| m == sens));
    let g = p.s.neighbour_groups_at(&p.collider, arch, sens).expect("on the Parish's collision");
    assert!(g[0] & 2 != 0, "Sen's bridge pieces (draw group 1) show from the arch: {g:x?}");
    let andre = [88.0, 3.7, 98.0];
    assert_eq!(p.s.neighbour_groups_at(&p.collider, andre, sens), Some([0; 4]), "nothing of Sen's from Andre's stairs");
    let q = Play::new(&v, sens);
    let far_end = [88.0, 13.2, 152.7];
    assert!(q.s.connected_maps_at(&q.collider, far_end).iter().any(|m| m == "m10_01_00_00"), "the whole bridge keeps the Parish loaded, 44 m from its border");
    assert_eq!(q.s.neighbour_groups_at(&q.collider, far_end, "m10_01_00_00"), Some([0, 0x400, 0, 0]));
}

/// Solaire summoned for the Bell Gargoyles: when he dies, the next attempt can summon him
/// again. DS1's temporary flags (`1AAB5xxx`) clear on the reload, so Solaire's
/// walk into the boss room (event 11015101, which ends at once while its own flag holds) waits
/// for the next summon. The persistent flags stay.
#[test]
fn a_death_rearms_solaires_summon_for_the_next_attempt() {
    let Some(v) = game() else { return };
    // An attempt left these set: Solaire summoned (11015102), the boss room entered (11015393),
    // his walk in done (11015101).
    let left = [(11010000, true), (11015101, true), (11015102, true), (11015393, true)];
    let mut p = Play::with_flags(&v, "m10_01_00_00", &left);
    p.step(2);
    assert!(!p.vm.live(11015101), "his walk in ends at once while its flag holds");
    p.die();
    for id in [11015101, 11015102, 11015393] {
        assert!(!p.flag(id), "temporary flag {id} cleared by the reload");
    }
    assert!(p.flag(11010000), "the persistent intro flag stays");
    assert!(p.vm.live(11015101), "his walk in waits for the next summon");
}

/// Every weapon to try on a boss (`--giveall`, F4). The kit doesn't
/// double when given twice. Every weapon equips and its model builds. One weapon of each
/// motion category swings and the hero is free again afterwards.
#[test]
fn every_weapon_equips_and_each_kind_swings() {
    use opends::actor::{Action, Controls};
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_02_00_00");
    let kit: Vec<i64> = opends::inventory::every_weapon(&p.w.params, &p.w.names).iter().map(|i| i.id).collect();
    let count = |p: &Play, id: i64| p.w.inventory.count(opends::inventory::ItemKind::Weapon, id);
    let owned = kit.iter().filter(|&&id| count(&p, id) > 0).count();
    assert!(owned > 0, "the class's own weapons are in the kit");
    assert_eq!(p.w.give_every_weapon(), kit.len() - owned, "only what the hero lacks is new");
    let after: Vec<u32> = kit.iter().map(|&id| count(&p, id)).collect();
    assert_eq!(p.w.give_every_weapon(), 0, "given again: nothing new");
    assert_eq!(kit.iter().map(|&id| count(&p, id)).collect::<Vec<_>>(), after, "and nothing doubles");
    assert!(after.iter().all(|&n| n >= 1));
    let ci = p.w.hero.as_ref().unwrap().0;
    // Each swing carries the hero forward (root motion). Back to the same spot before each, or
    // he walks off a Firelink ledge.
    let start = p.hero();
    // The class shield can't be in both hands at once: the left hand empties first.
    assert!(p.w.equip(1, -1));
    let mut kinds = std::collections::HashSet::new();
    let mut swung = Vec::new();
    for &id in kit.iter().filter(|&&id| id < 2_000_000 || id >= 9_000_000) {
        assert!(p.w.equip(0, id), "{id} goes in the right hand");
        p.w.rebuild_hero(&v, &mut p.chars[ci], 3000, 16).unwrap_or_else(|e| panic!("{id}: {e}"));
        let kind = p.w.params.int("EquipParamWeapon", id, "wepmotionCategory").unwrap_or(-1);
        if !kinds.insert(kind) {
            continue;
        }
        p.put(start, 0.0);
        p.step(5);
        p.frame(Controls { attack: true, ..Default::default() });
        let attacked = (0..15).any(|_| {
            p.step(1);
            matches!(p.hero_mut().action, Action::Attack(_))
        });
        let free = (0..30 * 6).any(|_| {
            p.step(1);
            p.hero_mut().action == Action::Idle
        });
        let h = p.hero_mut();
        assert!(free, "{id} (motion category {kind}): the hero is free again, not {:?}", h.action);
        swung.push((kind, id, attacked));
    }
    // R1 swings with every kind but catalysts and talismans (41: they cast an attuned spell, and
    // the warrior has none), bows (44: fired only two-handed) and crossbows (46: the warrior
    // has no bolts); `bows_and_crossbows_shoot_arrows_and_bolts` shoots them.
    let none: std::collections::BTreeSet<i64> = swung.iter().filter(|s| !s.2).map(|s| s.0).collect();
    assert_eq!(none, [41, 44, 46].into(), "motion categories without an R1 swing: {swung:?}");
    assert!(swung.len() >= 20, "{} motion categories", swung.len());
}

/// Skinned event objects animate: the Burg corpse slumped in a crate (o0500
/// 1011652 in o1155 1011502, event 11010400) loops its clip 100 there; breaking the crate
/// plays 101 and it falls out onto its treasure, which can then be picked up.
#[test]
fn burg_corpse_falls_out_of_its_broken_crate() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_01_00_00");
    let (corpse, crate_) = (p.obj(1011652), p.obj(1011502));
    let anim = p.host.vis[corpse].anim.expect("the corpse loops its crate pose");
    assert_eq!((anim.clip, anim.looping), (100, true));
    let t = p.host.treasures.iter().position(|t| t.part == Some(corpse)).expect("a treasure on the corpse");
    assert!(p.host.treasures[t].disabled, "nothing to take while it's in the crate");
    // Propped up inside the crate, 2 m from where it falls.
    let c = p.host.object_center(corpse);
    let tp = p.host.treasures[t].pos;
    // Only what can be taken glows.
    let glows = |p: &Play| opends::fx::effects(&p.host, &p.w, &p.flags).glows.iter().any(|&(g, k)| k == opends::fx::Glow::Item && (g[0] - tp[0]).hypot(g[2] - tp[2]) < 0.1);
    assert!(!glows(&p), "no glow while it's in the crate");
    assert!((c[0] - tp[0]).hypot(c[2] - tp[2]) > 1.5, "in the crate: {c:?} vs treasure {tp:?}");
    // Break the crate with swings.
    let (_, lo, hi) = p.host.parts[crate_];
    let cc = [(lo[0] + hi[0]) / 2.0, lo[1], (lo[2] + hi[2]) / 2.0];
    let from = [cc[0] + 1.3, cc[1], cc[2]];
    p.put(from, -90.0);
    p.w.cam_yaw = (-90.0f32).to_radians();
    for i in 0..30 * 6 {
        p.frame(opends::actor::Controls { attack: i % 30 == 0, ..Default::default() });
    }
    let b = p.w.breakables.iter().find(|b| b.part == crate_).expect("the crate is breakable");
    assert!(!b.intact(), "the crate broke (hit {} times)", b.hit_by);
    p.wait(4.0);
    let anim = p.host.vis[corpse].anim.unwrap();
    assert_eq!(anim.clip, 101, "the corpse falls out");
    assert!(!p.host.anim_playing(corpse), "and lies still");
    let c = p.host.object_center(corpse);
    assert!((c[0] - tp[0]).hypot(c[2] - tp[2]) < 1.0, "it lies on its treasure: {c:?} vs {tp:?}");
    assert!(!p.host.treasures[t].disabled, "its treasure can be taken");
    assert!(glows(&p), "and glows");
    let lots = p.host.treasures[t].lots.clone();
    let before = p.w.inventory.clone();
    p.put([tp[0], tp[1] + 0.2, tp[2]], 0.0);
    p.press();
    p.wait(1.0);
    assert!(lots.iter().all(|&l| !opends::inventory::lot_available(&p.w.params, l, &p.flags)) && p.w.inventory != before, "picked up");
    assert!(!glows(&p), "taken: no glow");
    // DS1's item box (F25) waits for the action button, which only closes it.
    assert!(!p.host.ui.got.is_empty(), "the item box is up");
    p.press();
    assert!(p.host.ui.got.is_empty(), "closed");
    // The souls on the floor: the hero's bloodstain glows green until he takes it back.
    let at = p.hero();
    p.w.progress.bloodstain = Some(opends::progress::Bloodstain { pos: at, souls: 300, humanity: 0 });
    assert!(opends::fx::effects(&p.host, &p.w, &p.flags).glows.contains(&(at, opends::fx::Glow::Bloodstain)));
    p.press();
    p.wait(1.0);
    assert_eq!(p.w.progress.bloodstain, None, "taken back");
    assert!(!opends::fx::effects(&p.host, &p.w, &p.flags).glows.iter().any(|g| g.1 == opends::fx::Glow::Bloodstain));
}

/// Using an ObjAct plays the hero's own move from ObjActParam: at a chest
/// (o0110, row 110) he turns to it and lifts the lid (7521) while the lid opens (clip 0); the
/// treasure inside can then be taken.
#[test]
fn opening_a_chest_plays_the_heros_lift() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_01_00_00");
    let chest = p.obj(1011670);
    let at = p.host.parts[chest].0;
    // 1.3 m in front of it, looking away.
    p.put([at[0] + 0.92, at[1], at[2] - 0.92], 135.0);
    p.step(2);
    p.press();
    p.step(3);
    let lift = p.hero_mut().clips.events.iter().find(|e| e.0 == 7521).map(|e| e.1).expect("the hero has 7521");
    let h = p.hero_mut();
    assert_eq!(h.action, opends::actor::Action::Event, "he makes his move");
    assert_eq!(h.anim.clip, lift, "the chest's lift (7521)");
    let want = (at[0] - h.body.pos[0]).atan2(at[2] - h.body.pos[2]);
    assert!(opends::actor::wrap_angle(h.facing - want).abs() < 0.6, "he turned to the chest: {} vs {want}", h.facing);
    let anim = p.host.vis[chest].anim.expect("the lid opens");
    assert_eq!(anim.clip, 0);
    p.wait(3.0);
    assert!(p.hero_mut().action != opends::actor::Action::Event, "and is free again");
    let t = p.host.treasures.iter().position(|t| t.object == Some(chest)).expect("a treasure in the chest");
    let lots = p.host.treasures[t].lots.clone();
    p.press();
    p.wait(1.0);
    assert!(lots.iter().all(|&l| !opends::inventory::lot_available(&p.w.params, l, &p.flags)), "its treasure was taken");
}

/// Sen's Fortress arrow traps: stepping on a pressure plate (event 11505270, plate
/// 1501200 in region 1502200) fires three arrows from the wall slit o5510 1501210 across it
/// (`ShootBullet`, behaviour 5070: bullet 1020, 200 physical). Off the plate nothing fires; the
/// plate is armed again after a death (its flag 11505280 is temporary).
#[test]
fn sens_pressure_plate_fires_arrows_across_it() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m15_00_00_00");
    let plate = p.host.regions[&1502200].pos;
    // Beside the plate: nothing.
    p.put([plate[0] + 3.0, plate[1] + 0.3, plate[2]], 0.0);
    p.wait(2.0);
    assert!(p.w.bullets.is_empty() && !p.flag(11505280), "nothing fires off the plate");
    let hp = p.hero_mut().hp;
    p.put([plate[0], plate[1] + 0.3, plate[2]], 0.0);
    for _ in 0..30 * 4 {
        p.step(1);
        // Stand still on it.
        p.hero_mut().body.pos = [plate[0], p.hero()[1], plate[2]];
    }
    let fired = p.w.bullets_fired;
    assert!(p.flag(11505280), "the plate went down");
    assert_eq!(fired, 3, "three arrows");
    assert!(p.hero_mut().hp < hp, "they hit: {} -> {}", hp, p.hero_mut().hp);
    // After a death the plate is armed again.
    p.die();
    p.wait(3.0);
    assert!(!p.flag(11505280), "armed again after a death");
}

/// Sen's trap arrows (bullet 1020) hit both teams (BulletParam `isHitBothTeam`): a serpent
/// soldier in their way takes the arrow meant for the hero. And an arrow pushes the hero along
/// its flight by its knockbackDist (AtkParam_Npc 5070: 0.45 m), as a swing does.
#[test]
fn sens_trap_arrows_hit_enemies_in_their_way_and_push_the_hero() {
    let Some(v) = game() else { return };
    // Alone on the plate (1502200; the slit 1501210 shoots along -z): the first arrow pushes him.
    let mut p = Play::new(&v, "m15_00_00_00");
    let plate = p.host.regions[&1502200].pos;
    p.put([plate[0], plate[1] + 0.3, plate[2]], 0.0);
    let hp = p.hero_mut().hp;
    let mut hit_at = None;
    for _ in 0..30 * 4 {
        p.step(1);
        if hit_at.is_none() && p.hero_mut().hp < hp {
            hit_at = Some(p.hero());
            break;
        }
    }
    let at = hit_at.expect("an arrow hits the hero on the plate");
    p.wait(0.5);
    let now = p.hero();
    assert!(at[2] - now[2] > 0.3 && (at[0] - now[0]).abs() < 0.1, "pushed along the arrow (-z): {at:?} -> {now:?}");
    // A serpent soldier between the slit and the plate takes the arrows.
    let name = "c2690_0000";
    let mut p = Play::with_enemies(&v, "m15_00_00_00", &[name]);
    let i = p.w.npcs.iter().position(|n| n.name == name).unwrap();
    let plate = p.host.regions[&1502200].pos;
    p.w.npcs[i].pos = [plate[0], plate[1], plate[2] + 6.5];
    p.w.npcs[i].ai = false;
    let (npc_hp, hero_hp) = (p.w.npcs[i].stats.hp, p.hero_mut().hp);
    p.put([plate[0], plate[1] + 0.3, plate[2]], 0.0);
    for _ in 0..30 * 4 {
        p.step(1);
        p.hero_mut().body.pos = [plate[0], p.hero()[1], plate[2]];
        p.w.npcs[i].pos = [plate[0], p.w.npcs[i].pos[1], plate[2] + 6.5];
    }
    assert_eq!(p.w.bullets_fired, 3);
    assert!(p.w.npcs[i].stats.hp < npc_hp, "the serpent soldier is hit: {npc_hp} -> {}", p.w.npcs[i].stats.hp);
    assert_eq!(p.hero_mut().hp, hero_hp, "the arrows stop in it");
}

/// EMEVD ReproduceObjectDestruction (2005[08]): an object an event broke stays broken after a
/// reload. The Burg's crate 1011103 (o1132), which its ambusher 1010102 bursts out of: once
/// event 11015110 has run, the crate is gone on every load (hidden, its breakable gone, so
/// IfObjectDestroyed holds), while a fresh Burg has it whole.
#[test]
fn a_crate_an_event_broke_stays_broken_after_a_reload() {
    let Some(v) = game() else { return };
    for done in [false, true] {
        let mut p = Play::with_flags(&v, "m10_01_00_00", &[(11015110, done)]);
        p.wait(1.0);
        let o = p.obj(1011103);
        let crate_ = p.w.breakables.iter().find(|b| b.part == o).expect("the crate is breakable");
        assert_eq!((p.host.vis[o].hidden, crate_.intact()), (done, !done), "event done: {done}");
    }
}

/// Every Sen's pressure plate hits whoever stands on it (the wiki: "each firing 3 arrows"). The
/// fifth (1501204, flag 11505284) fires none of its own; it sets off event 11505260 instead:
/// four slits along the blade walkway, three volleys, twelve arrows.
#[test]
fn sens_every_pressure_plate_hits_whoever_stands_on_it() {
    let Some(v) = game() else { return };
    for (k, want) in [3usize, 3, 3, 3, 12, 3].into_iter().enumerate() {
        let mut p = Play::new(&v, "m15_00_00_00");
        let region = 1502200 + k as i64;
        let plate = p.host.regions[&region].pos;
        let hp = p.hero_mut().hp;
        p.put([plate[0], plate[1] + 0.3, plate[2]], 0.0);
        for _ in 0..30 * 5 {
            p.step(1);
            p.hero_mut().body.pos = [plate[0], p.hero()[1], plate[2]];
            p.hero_mut().hp = p.hero_mut().hp.max(1.0);
        }
        let fired = p.w.bullets_fired;
        println!("plate {region}: {fired} arrows, hp {hp} -> {}", p.hero_mut().hp);
        assert_eq!(fired, want, "plate {region}: arrows");
        assert!(p.hero_mut().hp < hp, "plate {region}: they hit");
    }
}

/// Where the Parish's arch meets Sen's bridge both maps' high-detail collision stop short
/// (z 111.9 and 113.0); only the Parish's low-detail collision has the floor between. The seam's
/// low-detail floor is kept ([`opends::map::seam_floor`]); the test walks it slowly, the
/// hardest case for a seam.
#[test]
fn the_walk_from_the_parish_arch_onto_sens_bridge_has_floor_all_the_way() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_01_00_00");
    for x in [87.5f32, 88.0, 88.5] {
        for k in 0..8 {
            let z = 111.0 + k as f32 * 0.5;
            assert!(p.collider.ground(x, z, 15.6, 1.5).is_some_and(|g| g > 14.0), "floor at x {x} z {z}");
        }
    }
    p.put([88.0, 15.1, 110.5], 0.0);
    let mut fell = false;
    for _ in 0..30 * 10 {
        p.frame(opends::actor::Controls { mv: [0.0, 0.4], ..Default::default() });
        fell |= p.hero_mut().action == opends::actor::Action::Fall;
    }
    let h = p.hero();
    assert!(!fell, "never falls on the way: ended at {h:?}");
    assert!(h[2] > 116.0 && h[1] > 13.0, "down Sen's first steps onto the bridge: {h:?}");
}

/// Sen's 17 swinging blades
/// (o5000) loop their MSB default animation (0-2), which their TAE loops by default; their
/// `CreateDamagingObject` (dummy 101, the blade's tip; lifespan 0; every 2 s) cuts whoever
/// stands under them, again and again.
#[test]
fn sens_blades_swing_and_cut_whoever_stands_under_them() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m15_00_00_00");
    p.step(1);
    for e in 1501850..=1501866i64 {
        let o = p.host.objects[&e];
        assert!(p.host.vis[o].anim.is_some_and(|s| s.looping), "blade {e} swings");
    }
    let third = p.host.objects[&1501852];
    let a = p.host.dummy_pos(third, 101).expect("the blade's tip");
    p.wait(0.5);
    let b = p.host.dummy_pos(third, 101).unwrap();
    assert!((a[0] - b[0]).hypot(a[1] - b[1]) > 0.5, "the third blade's tip moves: {a:?} -> {b:?}");
    // Under the first blade, on its walkway: put back after every cut.
    let spot = [79.93, 25.3, 224.0];
    p.put(spot, 0.0);
    let mut cuts = 0;
    for _ in 0..30 * 6 {
        let before = p.hero_mut().hp;
        p.step(1);
        if p.hero_mut().hp < before {
            cuts += 1;
            p.hero_mut().hp = before;
            p.put(spot, 0.0);
        }
    }
    assert!(cuts >= 2, "cut again and again: {cuts}");
    // A rest (or a death) restarts the scripts, which make the blades' damage again: once.
    let n = p.host.damagers.len();
    p.host.rested = true;
    p.step(2);
    p.wait(1.0);
    assert_eq!(p.host.damagers.len(), n, "no pile of damage objects after a rest");
}

/// From Andre (c2640, by the Parish bonfire) down past the Titanite Demon (c2300,
/// [87.5, -2.6, 61.5]) the passage ends in Darkroot (m12_00) at z 41: the Parish's collision
/// stops there and Darkroot's low-detail collision has no floor for the next 4 m. A neighbour's
/// border holds its high-detail floor as well as its low one
/// ([`opends::map::neighbor_collision`]), so the hero walks on into Darkroot.
#[test]
fn the_way_from_andre_past_the_titanite_demon_into_darkroot_has_floor() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_01_00_00");
    p.put([87.0, 5.4, 104.5], 180.0);
    let mut fell = false;
    let at = walk_navmesh(&v, &mut p, [87.0, -5.2, 46.0], &|_| false);
    assert!(at[2] < 48.0 && at[1] < -3.0, "down past the Titanite Demon to the passage's end: {at:?}");
    // Through the arch (x 86.5-90; walls either side at z 42).
    p.run_to([88.0, -5.2, 45.0], 3.0);
    p.w.cam_yaw = std::f32::consts::PI;
    for _ in 0..30 * 6 {
        p.frame(opends::actor::Controls { mv: [0.0, 1.0], ..Default::default() });
        fell |= p.hero_mut().action == opends::actor::Action::Fall;
    }
    let h = p.hero();
    assert!(!fell, "never falls into Darkroot: ended at {h:?}");
    assert!(h[2] < 30.0 && h[1] > -8.0, "in Darkroot on its floor: {h:?}");
    assert_eq!(p.standing_in(), Some("m12_00_00_00"), "standing on Darkroot's collision at {h:?}");
}

/// A Sen's Fortress blade's cut (AtkParam 5040: knockbackDist 1.8 m) knocks the hero the way
/// its tip swings; on the 2 m walkway under the first blade that throws him off, down to the
/// floor 18 m below.
#[test]
fn sens_blades_throw_the_hero_off_the_walkway_the_way_they_swing() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m15_00_00_00");
    p.step(1);
    let blade = p.host.objects[&1501850];
    let spot = [79.93, 25.3, 224.0];
    p.put(spot, 0.0);
    let mut tip = p.host.dummy_pos(blade, 101).unwrap();
    let mut swing = None;
    for _ in 0..30 * 4 {
        let before = p.hero_mut().hits_taken;
        p.step(1);
        let t = p.host.dummy_pos(blade, 101).unwrap();
        if p.hero_mut().hits_taken > before {
            swing = Some(t[0] - tip[0]);
            break;
        }
        tip = t;
    }
    let swing = swing.expect("the blade cuts the hero standing under it");
    assert!(swing.abs() > 0.01, "the tip was swinging: {swing}");
    p.wait(2.0);
    let h = p.hero();
    assert!(h[1] < 20.0, "thrown off the walkway (y 25.2): {h:?}");
    assert!((h[0] - spot[0]) * swing > 0.0 && (h[0] - spot[0]).abs() > 1.5, "the way the blade swung ({swing:+.2} in x): {h:?}");
}

/// Where the Depths open into Blighttown (under the Blighttown door, [-215.6, -95.4, -25.8])
/// the Depths' floor and Blighttown's stop 0.18 m apart and no mesh covers the strip. The body
/// is a capsule: its feet stand across such a crack.
#[test]
fn the_depths_floor_into_blighttown_has_no_crack_to_fall_through() {
    let Some(v) = game() else { return };
    let p = Play::new(&v, "m10_00_00_00");
    assert!(p.collider.ground(-215.64, -25.8, -94.4, 1.6).is_none(), "the crack is still there in the collision");
    let mut b = opends::player::Player::new([-215.3, -95.2, -25.8]);
    for _ in 0..10 {
        b.move_by([0.0; 2], false, 1.0 / 30.0, &p.collider);
    }
    assert!(b.grounded, "standing beside the crack: {b:?}");
    b.pos[0] = -215.64;
    for _ in 0..45 {
        b.move_by([0.0; 2], false, 1.0 / 30.0, &p.collider);
    }
    assert!(b.grounded && (b.pos[1] + 95.45).abs() < 0.2, "standing on the crack: {b:?}");
}

/// Hits push the hero: enemy swings push him by their
/// AtkParam knockbackDist, away from the attacker: a Burg hollow's slash 0.45 m (its heavier
/// swings 1.0 m, the Asylum Demon's hammer 1.8 m). The hit clips 2000-2003 carry no root
/// motion, so this is the whole of the push.
#[test]
fn a_hollows_slash_pushes_the_hero_back_by_its_knockback() {
    let Some(v) = game() else { return };
    let name = "c2500_0000";
    let mut p = Play::with_enemies(&v, "m10_01_00_00", &[name]);
    let i = p.w.npcs.iter().position(|n| n.name == name).unwrap();
    let (at, yaw) = (p.w.npcs[i].pos, p.w.npcs[i].facing);
    p.put([at[0] + yaw.sin() * 1.4, at[1] + 0.3, at[2] + yaw.cos() * 1.4], (yaw + std::f32::consts::PI).to_degrees());
    let hits = p.hero_mut().hits_taken;
    let mut hit = None;
    for _ in 0..30 * 10 {
        p.step(1);
        if p.hero_mut().hits_taken > hits {
            hit = Some((p.hero(), p.w.npcs[i].pos));
            break;
        }
    }
    let (h, n) = hit.expect("the hollow slashes the hero in front of it");
    // No second swing while the push plays out.
    p.w.npcs[i].enabled = false;
    p.wait(1.0);
    let q = p.hero();
    let away = [h[0] - n[0], h[2] - n[2]];
    let l = away[0].hypot(away[1]);
    let (dx, dz) = (q[0] - h[0], q[2] - h[2]);
    let along = (dx * away[0] + dz * away[1]) / l;
    let across = (dz * away[0] - dx * away[1]) / l;
    assert!((along - 0.45).abs() < 0.05 && across.abs() < 0.05, "pushed {along:.2} m back, {across:.2} m aside: {h:?} -> {q:?}");
}

/// The hero's swings push enemies back too (AtkParam_Pc knockbackDist, the warrior's longsword
/// slash 0.72 m), less their NpcParam knockbackRate, read as a resistance: hollows 0, the
/// Black Knight 100 (never moved).
#[test]
fn the_heros_slash_pushes_a_hollow_back() {
    let Some(v) = game() else { return };
    let name = "c2500_0034";
    let mut p = Play::with_enemies(&v, "m10_01_00_00", &[name]);
    let stats = |id| opends::combat::npc_stats(&p.w.params, id, -1, -1).knockback_resist;
    assert_eq!((stats(250000), stats(271000), stats(353001)), (0.0, 100.0, 100.0), "the hollow's, the Black Knight's and the Hydra's");
    let i = p.w.npcs.iter().position(|n| n.name == name).unwrap();
    // Sturdy enough not to die of the slash.
    p.w.npcs[i].stats.max_hp = 1000.0;
    p.w.npcs[i].stats.hp = 1000.0;
    let (at, yaw) = (p.w.npcs[i].pos, p.w.npcs[i].facing);
    p.put([at[0] + yaw.sin() * 1.3, at[1] + 0.3, at[2] + yaw.cos() * 1.3], (yaw + std::f32::consts::PI).to_degrees());
    let mut hit = None;
    for f in 0..60 {
        p.frame(opends::actor::Controls { attack: f < 3, ..Default::default() });
        if p.w.npcs[i].stats.hp < 1000.0 {
            hit = Some((p.w.npcs[i].pos, p.hero()));
            break;
        }
    }
    let (n0, h) = hit.expect("the slash lands on the hollow in front of the hero");
    p.wait(0.4);
    let n1 = p.w.npcs[i].pos;
    let away = [n0[0] - h[0], n0[2] - h[2]];
    let along = ((n1[0] - n0[0]) * away[0] + (n1[2] - n0[2]) * away[1]) / away[0].hypot(away[1]);
    assert!((0.62..0.85).contains(&along), "pushed {along:.2} m back (0.72): {n0:?} -> {n1:?}");
}

/// EMEVD ForceCharacterTreasure: a killed NPC's drop comes back on every load until it is
/// picked up (event 11010520 starts with "if it died before, force its treasure"). The Burg's
/// Undead Merchant (6230, slot 4) drops lot 25100100: weapon 500000, pickup flag 51010960.
#[test]
fn a_killed_npcs_drop_comes_back_on_every_load_until_taken() {
    let Some(v) = game() else { return };
    // He died before: 11010520's own flag for slot 4.
    let mut p = Play::with_flags_and_enemies(&v, "m10_01_00_00", &[(11010524, true)], &["c2510_0000"]);
    p.step(2);
    let his = |p: &Play| p.w.drops.iter().filter(|d| d.from == 6230).cloned().collect::<Vec<_>>();
    let d = his(&p);
    assert_eq!(d.len(), 1, "his treasure lies where he stood: {:?}", p.w.drops);
    assert_eq!(d[0].items.iter().map(|(i, f)| (i.id, *f)).collect::<Vec<_>>(), [(500000, 51010960)]);
    // A reload (the hero's death) puts no second one down.
    p.die();
    assert_eq!(his(&p).len(), 1, "still one");
    // Picked up: the weapon is the hero's and its flag set.
    let i = p.w.npcs.iter().position(|n| n.entity == 6230).unwrap();
    p.w.npcs[i].enabled = false;
    p.put(d[0].pos, 0.0);
    p.press();
    p.step(2);
    assert!(his(&p).is_empty() && p.flag(51010960), "taken");
    assert_eq!(p.w.inventory.count(opends::inventory::ItemKind::Weapon, 500000), 1);
    // Gone for good: no drop on the next load either.
    p.die();
    assert!(his(&p).is_empty(), "not again: {:?}", p.w.drops);
}

/// DS1's fall-death planes (collision hit filters 13-15) hang in the chasms of every map; they
/// are not floor. Off the Parish's edge at [3.0, 46.5, 94.3] the plane 1.8 m down
/// kills him, as in DS1.
#[test]
fn stepping_off_the_parish_edge_is_a_fall_to_death_not_an_invisible_floor() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_01_00_00");
    assert!(p.collider.ground(0.5, 94.3, 52.0, 40.0).is_none(), "nothing solid past the edge");
    p.put([3.01, 46.45, 94.28], 0.0);
    assert!(p.hero_mut().body.grounded, "on the edge");
    let deaths = p.w.deaths;
    p.run_to([-0.75, 44.7, 94.3], 3.0);
    p.wait(1.0);
    let h = p.hero();
    assert!(p.hero_mut().dead() || p.w.deaths > deaths, "fell to his death: {h:?} grounded {}", p.hero_mut().body.grounded);
    assert!(h[1] < 44.7 || p.w.deaths > deaths, "through the plane, not standing on it: {h:?}");
}

/// A blow sounds by the weapon's and the target's materials ([`opends::combat::HitSound`]) where it
/// lands, and the hero's hurt clip plays its own thud (`c999999996`) and his voice (TAE 130,
/// `c000044441` "voice-m-damage"; a woman's one id up).
#[test]
fn blows_sound_by_their_materials_and_the_heros_hurt_clip_cries_out() {
    let Some(v) = game() else { return };
    let name = "c2500_0034";
    let mut p = Play::with_enemies(&v, "m10_01_00_00", &[name]);
    let i = p.w.npcs.iter().position(|n| n.name == name).unwrap();
    assert_eq!(p.w.npcs[i].stats.material, 59, "a hollow is flesh");
    p.w.npcs[i].stats.max_hp = 1000.0;
    p.w.npcs[i].stats.hp = 1000.0;
    let (at, yaw) = (p.w.npcs[i].pos, p.w.npcs[i].facing);
    p.put([at[0] + yaw.sin() * 1.3, at[1] + 0.3, at[2] + yaw.cos() * 1.3], (yaw + std::f32::consts::PI).to_degrees());
    p.w.hit_sounds.clear();
    for f in 0..60 {
        p.frame(opends::actor::Controls { attack: f < 3, ..Default::default() });
        if p.w.npcs[i].stats.hp < 1000.0 {
            break;
        }
    }
    let blow: Vec<&String> = p.w.hit_sounds.iter().map(|h| &h.0).collect();
    assert_eq!(blow, ["z000000059"], "the longsword's iron cut into the hollow's flesh");
    let main = v.read("/sound/frpg_main.fev").unwrap();
    assert!(opends::fev::event_waves(&main, "z000000059").iter().all(|w| w.starts_with("iron-cut-meat")));
    // Its answer: on the hero's armour, and his hurt clip's thud and cry.
    p.w.hit_sounds.clear();
    p.w.sounds.clear();
    let hero = p.w.hero.as_ref().unwrap().0;
    let hits = p.hero_mut().hits_taken;
    p.w.npcs[i].stats.hp = 1000.0;
    for _ in 0..30 * 10 {
        p.step(1);
        if p.hero_mut().hits_taken > hits {
            break;
        }
    }
    assert!(p.hero_mut().hits_taken > hits, "the hollow strikes back");
    // The world's sounds last a frame (they are played and cleared).
    let mut his: Vec<(i32, i32)> = Vec::new();
    for _ in 0..15 {
        his.extend(p.w.sounds.iter().filter(|s| s.0 == hero).map(|s| (s.1, s.2)));
        p.step(1);
    }
    let material = p.hero_mut().material;
    assert!(p.w.hit_sounds.iter().any(|h| h.0.ends_with(&format!("{material:03}"))), "on his armour ({material}): {:?}", p.w.hit_sounds);
    assert!(his.contains(&(1, 999_999_996)) && his.contains(&(1, 44441)), "the thud and his cry: {his:?}");
}

/// The fall clips: a00_7030 and 7031/7033 are the ladder's hold and its hits (an arm reaching
/// up, a knee on a rung); DS1's fall is 1500 (upright, arms up) and the landings 1750/1755/1760 by
/// weight, each weapon style with its own. Dropped over the Asylum courtyard: a short drop
/// lands lightly, a higher one (still unhurt) with the medium landing.
#[test]
fn falls_play_ds1s_fall_and_landings_not_the_ladders_clips() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    p.put([2.0, 212.0, -85.0], 0.0);
    p.wait(1.0);
    let ground = p.hero()[1];
    let names = |p: &mut Play, h: f32| {
        let mut seen: Vec<String> = Vec::new();
        let at = p.hero();
        let hero = p.hero_mut();
        hero.body = opends::player::Player::new([at[0], ground + h, at[2]]);
        for _ in 0..150 {
            p.frame(opends::actor::Controls::default());
            let h = p.hero_mut();
            let (clip, action) = (h.anim.clip, h.action);
            let name = p.chars[0].anims.clip_names[clip].clone();
            if matches!(action, opends::actor::Action::Fall | opends::actor::Action::Land) && seen.last() != Some(&name) {
                seen.push(name);
            }
        }
        seen
    };
    let short = names(&mut p, 2.0);
    assert!(short.len() == 2 && short[0].ends_with("_1500") && short[1].ends_with("_1750"), "{short:?}");
    let high = names(&mut p, opends::actor::LAND_MID_DROP + 1.5);
    assert!(high.len() == 2 && high[0].ends_with("_1500") && high[1].ends_with("_1755"), "{high:?}");
    let h = p.hero_mut();
    assert_eq!(h.hp, h.max_hp, "unhurt");
}

/// Firelink's Fire Keeper (talk
/// t102606) offers "Reinforce Estus Flask" once the flask is had (flag 716, set by common
/// event 716 from Oscar's lot flag 50000082); with a Fire Keeper Soul (goods 390..396, `f16`)
/// she asks, takes the soul (`c1_52(3, 390, -1)`) and swaps the flask for the next level
/// (`c1_59(201, 203, 1)`: goods 200..215 are levels 0..7, empty and full). The flask then
/// heals that level's SpEffect: 400 HP at +1.
#[test]
fn the_fire_keeper_reinforces_the_estus_flask_with_a_fire_keeper_soul() {
    use opends::inventory::{Item, ItemKind};
    use opends::talk::{TalkButtons, TalkNpc, TalkSystem};
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_02_00_00");
    p.w.inventory.add(Item { kind: ItemKind::Goods, id: 390, num: 1 });
    p.w.apply_equipment();
    assert_eq!(p.hero_mut().estus.heal, 300.0, "+0");
    let mut t = TalkSystem::load(&v, &p.w.params, "m10_02_00_00");
    t.text.names = opends::inventory::ItemNames::load(&v);
    t.flags.insert(716, true);
    let keeper = TalkNpc { index: 0, talk_id: 102606, pos: [0.0, 0.0, 1.5], facing: std::f32::consts::PI, hostile: false, attacked: false, hp_pct: 100.0, dead: false };
    let mut menus = Vec::new();
    for f in 0..400 {
        t.items = p.w.owned_items();
        // Talk, then take the first entry of each menu: Reinforce, then YES.
        let interact = f == 15 || (t.ui.menu.is_some() && f % 10 == 0);
        t.update(&[keeper], [0.0; 3], false, TalkButtons { interact, ..Default::default() }, 1.0 / 30.0);
        if let Some((items, _)) = &t.ui.menu {
            if menus.last() != Some(items) {
                menus.push(items.clone());
            }
        }
        for r in std::mem::take(&mut t.item_requests) {
            p.w.talk_item(r);
        }
    }
    assert_eq!(menus.first().map(|m| m[0].as_str()), Some("Reinforce Estus Flask"), "{menus:?}");
    assert!(menus.iter().any(|m| m == &["YES", "NO"]), "she asks: {menus:?}");
    assert_eq!(p.w.progress.estus_level, 1);
    assert_eq!(p.hero_mut().estus.heal, 400.0, "+1");
    assert_eq!(p.w.inventory.count(ItemKind::Goods, 390), 0, "the soul is hers");
    assert!(p.w.owned_items().contains(&(3, 203)), "the flask is +1");
    // Without the flag there is no such entry.
    let mut t = TalkSystem::load(&v, &p.w.params, "m10_02_00_00");
    let mut first = None;
    for f in 0..60 {
        t.update(&[keeper], [0.0; 3], false, TalkButtons { interact: f == 15, ..Default::default() }, 1.0 / 30.0);
        first = first.or(t.ui.menu.clone());
    }
    assert_eq!(first.map(|m| m.0), Some(vec!["Leave".to_string()]));
}

/// The Titanite Demon's lightning (clip a00_3009 fires TAE 2 at 2.1 s: dummy 14, judge 200 ->
/// BehaviorParam 223000200 -> bullet 23000, 232 lightning at 18 m/s): the bolt leaves the staff's tip for the hero's chest when
/// he is within the bullet's 45 degrees (`lockShootLimitAng`) of the demon's facing (it faces
/// +z, up the passage), hurts him and is drawn as a lightning orb, not an arrow; behind the
/// demon he isn't aimed at.
#[test]
fn the_titanite_demons_lightning_bolt_flies_and_hurts() {
    use opends::fx::Element;
    let Some(v) = game() else { return };
    let (bolt, hurt, p) = demon_bolt(&v, [87.5, -2.6, 70.0]);
    let (f, id, element, at) = bolt.expect("the bolt is fired");
    assert_eq!((id, element), (23000, Some(Element::Lightning)));
    assert!((55..75).contains(&f), "at 2.1 s into the clip: frame {f}");
    assert!(at[1] > -2.6 + 1.0 && at[2] > 63.0, "from the staff's tip ahead of it: {at:?}");
    let (g, dmg) = hurt.expect("the bolt hurts him");
    assert!(g > f && dmg > 50.0, "frame {g}: {dmg}");
    assert!(p.w.hit_sounds.iter().any(|s| s.0.starts_with("z00")), "its hit sound: {:?}", p.w.hit_sounds);
    // Behind the demon: the bolt flies on up the passage.
    let (bolt, hurt, _) = demon_bolt(&v, [87.5, -2.6, 53.0]);
    assert!(bolt.is_some() && hurt.is_none(), "{hurt:?}");
}

type Bolt = Option<(usize, i64, Option<opends::fx::Element>, [f32; 3])>;

fn demon_bolt(v: &opends::vfs::Vfs, hero: [f32; 3]) -> (Bolt, Option<(usize, f32)>, Play) {
    use opends::fx::Element;
    let mut p = Play::with_enemies(v, "m10_01_00_00", &["c2300_0000"]);
    p.put(hero, 0.0);
    p.hero_mut().max_hp = 2000.0;
    p.hero_mut().hp = 2000.0;
    let ci = p.w.npcs[0].chr;
    let clip = p.chars[ci].anims.find(&[0], 3009).expect("its lightning clip");
    {
        let n = &mut p.w.npcs[0];
        n.anim.play(clip, false, 0.1);
        n.state = opends::actor::AiState::Attack;
        n.forced = true;
    }
    let mut bolt = None;
    let mut hurt = None;
    for f in 0..150 {
        p.frame(opends::actor::Controls::default());
        if let Some(b) = p.w.bullets.first() {
            bolt = bolt.or(Some((f, b.def.id, Element::of(&b.def.attack), b.pos)));
        }
        if p.hero_mut().hp < 2000.0 {
            hurt = Some((f, 2000.0 - p.hero_mut().hp));
            break;
        }
    }
    (bolt, hurt, p)
}

/// Casting: R1 casts with a catalyst, talisman or flame in the right hand
/// and L1 with one in the left: the hero plays a00_6500 / 6400 + the spell's `refType` and at
/// its TAE 64 a cast is spent and the spell works. Soul Arrow flies (bullet 3000, AtkParam_Pc
/// 10000: 110 magic x the catalyst's Magic Adjust / 100) into the locked-on Titanite Demon;
/// Fireball (bullet 6000) arcs from the left hand and becomes its explosion (6010, 200 fire);
/// Heal (SpEffect 1400) gives back 300 HP.
#[test]
fn spells_cast_from_either_hand_hit_and_heal() {
    use opends::actor::{Action, Controls};
    use opends::equip::{LEFT, RIGHT};
    let Some(v) = game() else { return };
    // The Sorcerer: Soul Arrow from the right hand.
    let mut p = caster(&v, 3006, 1300000, RIGHT);
    let hp0 = p.w.npcs[0].stats.hp;
    p.frame(Controls { attack: true, ..Default::default() });
    assert_eq!(p.hero_mut().action, Action::Cast);
    let ids = fly(&mut p, 90);
    assert_eq!(ids.first(), Some(&3000), "{ids:?}");
    assert_eq!(p.w.equipment.casts[0], 29);
    let arrow = hp0 - p.w.npcs[0].stats.hp;
    let adjust = opends::combat::magic_adjust(&p.w.params, 1300000, &p.w.progress.attrs);
    let atk = opends::bullet::by_id(&p.w.params, 3000, true, adjust / 100.0).unwrap().attack;
    assert!((atk.elem[0] - 110.0 * adjust / 100.0).abs() < 0.01 && (109.0..142.0).contains(&adjust), "INT {}: {adjust}", p.w.progress.attrs[6]);
    let (def, elem) = p.w.npcs[0].defences();
    let want = opends::combat::hit_damage(&atk, def, elem) * p.w.npcs[0].effects.mods().dmg_cut;
    assert!((arrow - want).abs() < 1.0, "Soul Arrow did {arrow}, its magic x Magic Adjust {want}");
    // A cast needs its catalyst: with the dagger in the right hand R1 swings.
    let mut p = caster(&v, 3006, 100000, RIGHT);
    p.frame(Controls { attack: true, ..Default::default() });
    assert!(matches!(p.hero_mut().action, Action::Attack(_)), "{:?}", p.hero_mut().action);
    // The Pyromancer: Fireball from the flame in the left hand, with L1.
    let mut p = caster(&v, 3007, 1330000, LEFT);
    let hp0 = p.w.npcs[0].stats.hp;
    p.frame(Controls { guard: true, ..Default::default() });
    assert_eq!(p.hero_mut().action, Action::Cast);
    let ids = fly(&mut p, 90);
    assert!(ids.starts_with(&[6000]) && ids.contains(&6010), "carrier then explosion: {ids:?}");
    let fire = hp0 - p.w.npcs[0].stats.hp;
    assert!(fire > 40.0, "Fireball did {fire}");
    // The Cleric: Heal.
    let mut p = caster(&v, 3008, 1360000, LEFT);
    p.hero_mut().hp = 100.0;
    p.frame(Controls { guard: true, ..Default::default() });
    fly(&mut p, 120);
    let h = p.hero_mut();
    assert!((h.hp - 400f32.min(h.max_hp)).abs() < 1.0, "healed to {}", h.hp);
    assert_eq!(p.w.equipment.casts[0], 4);
}

/// A caster of `class` (its attributes and attuned spell) holding `catalyst` in `hand`, 5.5 m
/// in front of the Titanite Demon, locked on.
fn caster(v: &opends::vfs::Vfs, class: i64, catalyst: i64, hand: usize) -> Play {
    let mut p = Play::with_enemies(v, "m10_01_00_00", &["c2300_0000"]);
    p.put([87.5, -2.6, 67.0], 180.0);
    p.w.progress = opends::progress::Progress::from_class(&p.w.params, class).unwrap();
    p.w.equipment = opends::equip::Equipment::from_class(&p.w.params, class);
    p.w.equipment.ids[hand] = catalyst;
    p.w.apply_equipment();
    p.w.npcs[0].ai = false;
    p.w.lock = Some(0);
    p.step(2);
    p
}

/// Runs `frames` frames; the bullet rows seen in flight, in order.
fn fly(p: &mut Play, frames: usize) -> Vec<i64> {
    let mut ids = Vec::new();
    for _ in 0..frames {
        p.frame(opends::actor::Controls::default());
        for b in &p.w.bullets {
            if !ids.contains(&b.def.id) {
                ids.push(b.def.id);
            }
        }
    }
    ids
}

/// Half of New Londo's hollows
/// (c2670 in start pose 9000) hang 2.2 m under a ledge with their AI off; a script
/// (11605050/11605001) wakes each one when the hero comes by: SetSpecialAnimationS with
/// cancel animation 9060, then AI on. The woken hollow climbs up (9060's root motion), lands
/// on the ledge and attacks.
#[test]
fn new_londos_ambushers_climb_onto_the_ledge_and_attack() {
    let Some(v) = game() else { return };
    let mut p = Play::with_enemies(&v, "m16_00_00_00", &["c2670_0031"]);
    let wake = p.host.regions.get(&1602271).map(|r| r.pos).expect("its wake area");
    p.put([99.0, -143.0, 52.0], 0.0);
    p.step(10);
    let n = &p.w.npcs[0];
    assert!(!n.ai && n.pos[1] < -145.0, "hanging under the ledge, waiting: {:?}", n.pos);
    p.put([wake[0], -143.0, wake[2]], 0.0);
    p.hero_mut().max_hp = 5000.0;
    p.hero_mut().hp = 5000.0;
    let mut climbed = false;
    for _ in 0..300 {
        p.frame(opends::actor::Controls::default());
        climbed |= p.w.npcs[0].forced && p.chars[0].anims.clip_names.len() > 0;
        if p.hero_mut().hp < 5000.0 {
            break;
        }
    }
    let n = &p.w.npcs[0];
    assert!(n.ai && climbed, "woken, climbing");
    assert!((n.pos[1] + 143.2).abs() < 0.3, "on the ledge: {:?}", n.pos);
    assert!(p.hero_mut().hp < 5000.0, "and it attacks");
}

/// Waking on a neighbour's battle (4[09], AI state). In the Depths a crouching c2660 (1000099, pose
/// 9000) leaps out (cancel animation 9060) when the hero comes within 7 m, hits it, breaks a
/// barrel, or when its neighbour 1000110 is in battle (aiState 3: script 11005050). With the
/// hero 9 m away, only the neighbour fighting him can wake it.
#[test]
fn a_depths_ambusher_wakes_when_its_neighbour_fights() {
    let Some(v) = game() else { return };
    let mut p = Play::with_enemies(&v, "m10_00_00_00", &["c2660_0000", "c3340_0002"]);
    p.put([-102.5, -70.2, -29.0], 270.0);
    p.hero_mut().god = true;
    let (crouch, neighbour) = (0, 1);
    let mut woke = None;
    for f in 0..240 {
        p.frame(opends::actor::Controls::default());
        let n = &p.w.npcs[crouch];
        if woke.is_none() && n.forced {
            let h = p.hero();
            let d = ((n.pos[0] - h[0]).powi(2) + (n.pos[2] - h[2]).powi(2)).sqrt();
            woke = Some((f, p.w.npcs[neighbour].engaged(), d, n.hit_by));
        }
    }
    let (f, fighting, d, hit) = woke.expect("it leaps out");
    assert!(fighting, "because its neighbour fights (frame {f})");
    assert!(d > 7.0 && hit == 0, "not because the hero came within 7 m ({d:.1}) or hit it");
}

/// Changing an NPC's think row (2004[19]). DLC NPC 6720 (model c4110; no name text) has no think
/// row in the MSB. On load, script 11210910 gives it row 411001 (battle goal 411000, sight
/// 40 m); after flag 11210911 row 411000 (blind, the same goal).
#[test]
fn scripts_change_an_npcs_ai_row() {
    let Some(v) = game() else { return };
    let mut p = Play::with_enemies(&v, "m12_01_00_00", &["c4110_0000"]);
    p.put([1054.0, -300.2, 700.0], 0.0);
    p.step(5);
    let s = &p.w.npcs[0].stats;
    assert_eq!((s.battle_goal, s.eye_dist, s.leash), (411000, 40.0, 75.0), "row 411001");
    p.die();
    let s = &p.w.npcs[0].stats;
    assert_eq!((s.battle_goal, s.eye_dist), (411000, 40.0), "row 411001 again after a death");
    p.flags.insert(11210911, true);
    p.step(5);
    assert_eq!(p.w.npcs[0].stats.eye_dist, 0.0, "row 411000 sees nothing");
}

/// Invulnerable objects (2005[13]). Anor Londo's object 1511400 stays whole
/// against any blow until Gwynevere is gone (11510400) and the hero is near it (11510401);
/// the script then breaks it itself.
#[test]
fn scripts_keep_objects_unbreakable_until_they_allow_it() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m15_01_00_00");
    p.step(3);
    let o = p.host.objects[&1511400];
    let k = p.w.breakables.iter().position(|b| b.part == o).expect("a breakable object");
    let b = &mut p.w.breakables[k];
    assert!(b.invulnerable, "{}: held by the script", b.name);
    assert!(!b.damage(10_000.0, [0.0; 3]) && b.intact(), "a blow does nothing");
    p.die();
    let k = p.w.breakables.iter().position(|b| b.part == o).unwrap();
    assert!(p.w.breakables[k].invulnerable, "still held after a death reloads the events");
    p.flags.insert(11510400, true);
    let c = p.s.object_parts[o].pos;
    p.put([c[0] + 3.0, c[1], c[2]], 0.0);
    p.step(5);
    assert!(!p.w.breakables[k].invulnerable, "Gwynevere gone and the hero near: the script lets it break");
    assert!(p.host.vis[o].hidden, "and breaks it");
}

/// The Asylum's floor messages (MSB message events, FMG 2): orange
/// writing on the floor offers "Read message"; reading shows the line with the key the
/// player presses ("<?cancel?> : Backstep" -> "Space : Backstep"). Hidden ones (the developers'
/// messages, Seek Guidance) stay hidden; `SetVisibilityOfMessage` shows the class hints.
#[test]
fn the_asylums_floor_messages_are_read_with_their_keys() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    p.step(2);
    let msgs = &p.host.floor_messages;
    let shown = |id: i64| msgs.iter().find(|m| m.msg == id).map(|m| m.visible);
    assert_eq!(msgs.len(), 27);
    assert_eq!(shown(8110), Some(false), "Seek Guidance's hidden one");
    // The class hints by the balcony (11810400): a Warrior gets none of the catalyst, flame,
    // bow or talisman ones. The Estus lines (11810450) wait for the Estus.
    assert_eq!([9012, 9013, 9014, 9015, 9024].map(shown), [Some(false); 5], "class hints");
    assert_eq!([9008, 9009].map(shown), [Some(false); 2], "Estus lines before the Estus");
    assert_eq!(msgs.iter().filter(|m| m.visible).count(), 19, "the other tutorial lines");
    // And so after a death reloads the map's events.
    p.hero_mut().god = false;
    p.die();
    let shown = |id: i64| p.host.floor_messages.iter().find(|m| m.msg == id).map(|m| m.visible);
    assert_eq!([9012, 9013, 9014, 9015, 9024, 9008, 9009, 8110].map(shown), [Some(false); 8], "after a death");
    // "<?cancel?> : Backstep | Left stick + <?cancel?> : Roll" lies at (2, 202, 15).
    let m = p.host.floor_messages.iter().find(|m| m.msg == 9005).unwrap().clone();
    p.put([m.pos[0], m.pos[1], m.pos[2] - 1.0], 0.0);
    p.step(2);
    assert_eq!(p.host.ui.prompt, Some(opends::mapevent::Prompt::Msg(opends::mapevent::MSG_READ_MESSAGE)), "Read message");
    p.press();
    p.step(1);
    let read = p.host.ui.messages.iter().find_map(|(m, _)| match m {
        opends::mapevent::Prompt::Floor(id) => Some(*id),
        _ => None,
    });
    assert_eq!(read, Some(9005));
    let text = opends::talk::TalkText::load(&v, &p.w.params);
    let line = opends::talk::expand_tags(text.floor(9005).unwrap(), &p.w.names);
    assert_eq!(line, "Space : Backstep\nLeft stick + Space : Roll");
}


/// The bonfire's Attune Magic. A Sorcerer (Attunement 15: three slots,
/// fextralife's table) fills them from the spells he carries; a two-slot spell (Magic 4500,
/// slotLength 2) needs two free; the White Seance Ring adds one and, taken off, its spell goes;
/// closing the list goes back to the bonfire's menu, and the attuned spells outlive a death.
#[test]
fn attune_magic_fills_the_slots_at_a_bonfire() {
    use opends::equip::AttuneError;
    use opends::inventory::{Item, ItemKind};
    let Some(v) = game() else { return };
    let mut p = Play::new_game(&v, 3006);
    p.flags.insert(11810984, true);
    p.step(2);
    assert_eq!(p.w.attune_slots(), 3, "Attunement 15");
    assert_eq!(p.w.equipment.spells[0], 3000, "the Sorcerer's Soul Arrow");
    // Soul Arrow as `opends-play` gives it (the class's goods), and three more.
    for id in [3000, 3010, 3020, 4500] {
        p.w.inventory.add(Item { kind: ItemKind::Goods, id, num: 1 });
    }
    let b = p.host.bonfires.iter().find(|b| b.flag == 11810984).cloned().unwrap();
    let at = p.host.parts[b.object].0;
    p.put([at[0] + 1.0, at[1], at[2]], -90.0);
    p.press();
    p.step(2);
    p.wait(3.5);
    assert_eq!(p.w.bonfire_menu, Some(0), "seated, the bonfire's menu");
    p.w.open_attune();
    assert_eq!((p.w.bonfire_menu, p.w.attune_menu), (None, Some(0)));
    p.step(2);
    assert_eq!(p.w.bonfire_menu, None, "the list stays up");
    let spells = opends::equip::owned_spells(&p.w.params, &p.w.inventory.items);
    assert!([3000, 3010, 3020, 4500].iter().all(|s| spells.contains(s)), "{spells:?}");
    assert_eq!(p.w.attune_toggle(3010), Ok(true));
    assert_eq!(p.w.attune_toggle(4500), Err(AttuneError::NoRoom), "two slots, one free");
    assert_eq!(p.w.attune_toggle(3020), Ok(true));
    assert_eq!(p.w.equipment.slots_used(&p.w.params), 3);
    // Soul Arrow out, the two-slot spell in.
    assert_eq!(p.w.attune_toggle(3000), Ok(false));
    assert!(p.w.equipment.current_spell().is_some(), "a spell still at hand");
    assert_eq!(p.w.attune_toggle(3010), Ok(false));
    assert_eq!(p.w.attune_toggle(4500), Ok(true));
    let k = p.w.equipment.spells.iter().position(|&s| s == 4500).unwrap();
    assert_eq!(p.w.equipment.casts[k], opends::equip::spell_casts(&p.w.params, 4500), "full casts");
    // The White Seance Ring: a fourth slot.
    p.w.equipment.ids[6] = 114;
    assert_eq!(p.w.attune_slots(), 4);
    assert_eq!(p.w.attune_toggle(3010), Ok(true));
    p.step(2);
    assert_eq!(p.w.equipment.slots_used(&p.w.params), 4, "kept while worn");
    p.w.equipment.ids[6] = -1;
    p.step(1);
    assert_eq!(p.w.equipment.slots_used(&p.w.params), 3, "ring off: a spell goes");
    assert!(p.w.equipment.current_spell().is_some(), "a spell still at hand");
    // The other menus stay shut over the list (G: gestures).
    p.w.toggle_gestures();
    assert_eq!(p.w.start_menu, None);
    assert!(p.w.equipment.spells.contains(&4500));
    // Two copies of Heavy Soul Arrow: it takes two slots ("attuned to multiple slots for more
    // total charges"); A again takes both out.
    assert_eq!(p.w.attune_toggle(4500), Ok(false));
    p.w.inventory.add(Item { kind: ItemKind::Goods, id: 3020, num: 1 });
    assert_eq!((p.w.attune_toggle(3020), p.w.attune_toggle(3020)), (Ok(true), Ok(true)));
    assert_eq!(p.w.equipment.spells.iter().filter(|&&s| s == 3020).count(), 2);
    assert_eq!(p.w.equipment.slots_used(&p.w.params), 3, "with Great Soul Arrow");
    assert_eq!(p.w.attune_toggle(3020), Ok(false));
    assert_eq!(p.w.equipment.slots_used(&p.w.params), 1);
    assert_eq!(p.w.attune_toggle(4500), Ok(true));
    // B: back to the bonfire's menu.
    p.w.attune_menu = None;
    p.step(2);
    assert_eq!(p.w.bonfire_menu, Some(0));
    let attuned = p.w.equipment.spells;
    p.die();
    assert_eq!((p.w.attune_menu, p.w.bonfire_menu), (None, None));
    assert_eq!(p.w.equipment.spells, attuned, "attuned spells outlive a death");
}

/// Bows and crossbows shoot. A bow fires only two-handed (fextralife:
/// "Bows can only be fired while held with both hands"; a44 has no one-handed shot), its
/// a44_4000 releasing (TAE 2, judge 300) the arrow's own bullet: Standard Arrow 1000 ->
/// BehaviorParam_PC 101000300 -> BulletParam 500, for the bow's attack plus the arrow's. Each
/// shot spends an arrow; with none the bow isn't drawn. A crossbow fires one-handed (a46_3000)
/// and from the left hand with L1 (a46_5000, judge 400): bolts 1100 -> BulletParam 600.
#[test]
fn bows_and_crossbows_shoot_arrows_and_bolts() {
    use opends::actor::{Action, Controls, LEFT_SHOT};
    use opends::equip::{LEFT, RIGHT};
    use opends::inventory::{Item, ItemKind};
    let Some(v) = game() else { return };
    let (bow, arrow, crossbow, bolt) = (1200000, 2000000, 1250000, 2100000);
    let armed = |v: &opends::vfs::Vfs, right: i64, left: i64| {
        let mut p = caster(v, 3005, right, RIGHT);
        p.w.equipment.ids[LEFT] = left;
        p.w.equipment.ammo = [arrow, -1, bolt, -1];
        p.w.inventory.add(Item { kind: ItemKind::Weapon, id: arrow, num: 10 });
        p.w.inventory.add(Item { kind: ItemKind::Weapon, id: bolt, num: 10 });
        p.w.rebuild_hero(v, &mut p.chars[0], 3005, 16).unwrap();
        p.w.apply_equipment();
        p.step(2);
        p
    };
    let clip = |p: &mut Play| {
        let i = p.hero_mut().anim.clip;
        p.chars[0].anims.clip_names[i].clone()
    };
    // The damage the shot's bullet does to the demon (an arrow at 30 m/s is born and lands
    // within a frame or two, so its flight isn't watched).
    let expect = |p: &mut Play, weapon: i64, ammo: i64, judge: i64, two: bool| {
        let attrs = if two { opends::combat::two_handed_attrs(&p.w.progress.attrs) } else { p.w.progress.attrs };
        let def = opends::combat::shot(&p.w.params, weapon, ammo, judge, &attrs).unwrap();
        let (d, e) = p.w.npcs[0].defences();
        (def.id, opends::combat::hit_damage(&def.attack, d, e) * p.w.npcs[0].effects.mods().dmg_cut, def.attack.phys)
    };
    let fire = |p: &mut Play, c: Controls| {
        let hp0 = p.w.npcs[0].stats.hp;
        p.frame(c);
        let started = p.hero_mut().action;
        let name = clip(p);
        p.wait(2.0);
        (started, name, hp0 - p.w.npcs[0].stats.hp)
    };
    let mut p = armed(&v, bow, 900000);
    // One-handed: nothing.
    let (a, _, did) = fire(&mut p, Controls { attack: true, ..Default::default() });
    assert!(!matches!(a, Action::Attack(_)) && did == 0.0, "a one-handed bow doesn't fire: {a:?}");
    p.frame(Controls { two_hand: true, ..Default::default() });
    p.wait(1.0);
    assert!(p.hero_mut().two_handed);
    let (bullet, want, phys) = expect(&mut p, bow, arrow, 300, true);
    assert_eq!(bullet, 500, "the Standard Arrow's bullet");
    let rating = opends::combat::weapon_rating(&p.w.params, bow, &opends::combat::two_handed_attrs(&p.w.progress.attrs)).unwrap().0;
    assert!((phys - (rating[0] + 45.0)).abs() < 0.01, "bow {} + arrow 45 = {phys}", rating[0]);
    let (a, name, did) = fire(&mut p, Controls { attack: true, ..Default::default() });
    assert_eq!((a, name.as_str()), (Action::Attack(0), "a44_4000"));
    assert!((did - want).abs() < 1.0 && did > 0.0, "the arrow did {did}, bow + arrow {want}");
    assert_eq!(p.w.inventory.count(ItemKind::Weapon, arrow), 9, "one arrow spent");
    // No arrows left: the bow isn't drawn.
    p.w.inventory.remove(ItemKind::Weapon, arrow, 9);
    let (a, _, did) = fire(&mut p, Controls { attack: true, ..Default::default() });
    assert!(!matches!(a, Action::Attack(_)) && did == 0.0, "no arrows, no shot: {a:?}");
    // A crossbow, one-handed: R1 shoots a bolt.
    let mut p = armed(&v, crossbow, 900000);
    let (bullet, want, _) = expect(&mut p, crossbow, bolt, 300, false);
    assert_eq!(bullet, 600, "the Standard Bolt's bullet");
    let (a, name, did) = fire(&mut p, Controls { attack: true, ..Default::default() });
    assert_eq!((a, name.as_str()), (Action::Attack(0), "a46_3000"));
    assert!((did - want).abs() < 1.0 && did > 0.0, "the bolt did {did}, want {want}");
    assert_eq!(p.w.inventory.count(ItemKind::Weapon, bolt), 9);
    // In the left hand: L1.
    let mut p = armed(&v, 100000, crossbow);
    let (_, want, _) = expect(&mut p, crossbow, bolt, 400, false);
    let (a, name, did) = fire(&mut p, Controls { guard: true, ..Default::default() });
    assert_eq!((a, name.as_str()), (Action::Attack(LEFT_SHOT), "a46_5000"));
    assert!((did - want).abs() < 1.0 && did > 0.0, "the left-hand bolt did {did}, want {want}");
    assert_eq!(p.w.inventory.count(ItemKind::Weapon, bolt), 9);
}

/// Thrown goods and the way home. The item button throws a Throwing Knife
/// (a00_7540, BulletParam 100: 100 physical, as fextralife says) or a Firebomb (a00_7550,
/// carrier 110 bursting into 111's fire) when the clip's TAE 65 comes. The Homeward Bone
/// (a00_7560, SpEffect 3220 `stateInfo` 16) takes the hero to the last bonfire rested at, alive
/// and keeping what he carries ("player loses neither souls nor humanity"); in another map the
/// loader carries him. The Darksign (3226) does too but "All carried Souls and Humanity are
/// lost, and cannot be retrieved": no bloodstain, the old one stays, a human isn't hollowed,
/// and it isn't used up.
#[test]
fn thrown_goods_hit_and_the_homeward_bone_and_darksign_go_home() {
    use opends::actor::{Action, Controls};
    use opends::inventory::{Item, ItemKind};
    let Some(v) = game() else { return };
    let mut p = Play::with_enemies(&v, "m10_01_00_00", &["c2300_0000"]);
    let home = p.w.spawn;
    p.put([87.5, -2.6, 67.0], 180.0);
    p.w.npcs[0].ai = false;
    p.w.lock = Some(0);
    for (id, n) in [(290, 5), (292, 3), (330, 2), (117, 1), (291, 2), (293, 2)] {
        p.w.inventory.add(Item { kind: ItemKind::Goods, id, num: n });
    }
    p.w.equipment.items = [290, 292, 330, 117, -1];
    p.step(2);
    let clip = |p: &mut Play| {
        let i = p.hero_mut().anim.clip;
        p.chars[0].anims.clip_names[i].clone()
    };
    let damage = |p: &Play, bullet: i64| {
        let atk = opends::bullet::by_id(&p.w.params, bullet, true, 1.0).unwrap().attack;
        let (d, e) = p.w.npcs[0].defences();
        opends::combat::hit_damage(&atk, d, e) * p.w.npcs[0].effects.mods().dmg_cut
    };
    let use_it = |p: &mut Play, id: i64| {
        if !p.w.equipment.items.contains(&id) {
            p.w.equipment.items[4] = id;
        }
        p.w.equipment.quick = id;
        let hp0 = p.w.npcs[0].stats.hp;
        p.frame(Controls { use_item: true, ..Default::default() });
        let (a, name) = (p.hero_mut().action, clip(p));
        p.wait(3.0);
        (a, name, hp0 - p.w.npcs[0].stats.hp)
    };
    // The knife.
    let (a, name, did) = use_it(&mut p, 290);
    assert_eq!((a, name.as_str()), (Action::Item, "a00_7540"));
    let want = damage(&p, 100);
    assert!((did - want).abs() < 1.0 && did > 0.0, "the knife did {did}, its 100 physical {want}");
    assert_eq!(p.w.inventory.count(ItemKind::Goods, 290), 4);
    // The Firebomb: its burst's fire.
    let (a, name, did) = use_it(&mut p, 292);
    assert_eq!((a, name.as_str()), (Action::Item, "a00_7550"));
    let want = damage(&p, 111);
    assert!((did - want).abs() < 1.0 && did > 0.0, "the Firebomb did {did}, its burst {want}");
    assert_eq!(p.w.inventory.count(ItemKind::Goods, 292), 2);
    // Their SpEffects land with them: the Poison Throwing Knife's poison builds on the demon,
    // the Dung Pie's toxic on him and on the thrower.
    let (a, _, did) = use_it(&mut p, 291);
    assert!(a == Action::Item && did > 0.0);
    let n = &p.w.npcs[0];
    assert!(n.effects.gauge[0] > 0.0 || n.effects.afflicted(opends::speffect::Status::Poison), "poison builds: {:?}", n.effects.gauge);
    let (a, _, _) = use_it(&mut p, 293);
    assert_eq!(a, Action::Item);
    let h = p.hero_mut();
    assert!(h.effects.gauge[1] > 0.0 || h.effects.afflicted(opends::speffect::Status::Toxic), "the thrower's toxic: {:?}", h.effects.gauge);
    p.hero_mut().effects.clear_all();
    // The Homeward Bone: home, nothing lost, nothing refilled.
    p.w.progress.souls = 500;
    p.hero_mut().hp = 200.0;
    let estus = p.hero_mut().estus.charges;
    let (a, name, _) = use_it(&mut p, 330);
    assert_eq!((a, name.as_str()), (Action::Item, "a00_7560"));
    let at = p.hero();
    assert!((at[0] - home.0[0]).hypot(at[2] - home.0[2]) < 0.5, "home at {:?}, not {at:?}", home.0);
    assert_eq!((p.w.progress.souls, p.hero_mut().hp, p.hero_mut().estus.charges), (500, 200.0, estus));
    assert_eq!(p.w.inventory.count(ItemKind::Goods, 330), 1);
    assert!(p.w.warp_trip.is_none(), "the bonfire is in this map");
    // The Darksign: everything carried goes, the old bloodstain stays, still human.
    p.put([87.5, -2.6, 67.0], 180.0);
    p.step(2);
    let stain = opends::progress::Bloodstain { pos: [1.0, 2.0, 3.0], souls: 70, humanity: 1 };
    (p.w.progress.souls, p.w.progress.humanity, p.w.progress.human, p.w.progress.bloodstain) = (1234, 3, true, Some(stain.clone()));
    let (a, _, _) = use_it(&mut p, 117);
    assert_eq!(a, Action::Item);
    let pr = &p.w.progress;
    assert_eq!((pr.souls, pr.humanity, pr.human, pr.bloodstain.clone()), (0, 0, true, Some(stain)));
    assert!((p.hero()[0] - home.0[0]).abs() < 0.5, "home");
    assert_eq!(p.w.inventory.count(ItemKind::Goods, 117), 1, "the Darksign stays");
    // No knives left: the button goes to the next item, the Firebomb.
    p.w.inventory.remove(ItemKind::Goods, 290, 4);
    let (a, name, _) = use_it(&mut p, 290);
    assert_eq!((a, name.as_str()), (Action::Item, "a00_7550"));
    assert_eq!(p.w.inventory.count(ItemKind::Goods, 292), 1);
    // The bonfire in another map: the loader takes him there.
    p.w.set_home(Some(opends::game::Home { map: "m10_02_00_00".into(), pos: [0.0, 1.0, 2.0], facing: 0.0 }));
    use_it(&mut p, 330);
    assert_eq!(p.w.warp_trip.as_ref().map(|h| h.map.as_str()), Some("m10_02_00_00"));
}

/// What a death costs. A human hero dies: hollow ("If the player dies in
/// Human Form, they will also respawn in Hollowed form", fextralife), his souls and humanity in
/// a bloodstain where he last stood, back at the bonfire with full HP, Estus and his spells'
/// casts. Dying again before taking it back loses that stain; taking it back returns the souls
/// and humanity, not the human form. A worn Ring of Sacrifice shatters instead: "souls and
/// humanity are not lost", human form kept, "No bloodstain will be left behind" and the old
/// one stays.
#[test]
fn death_hollows_and_leaves_a_bloodstain_unless_a_ring_of_sacrifice_breaks() {
    use opends::inventory::{Item, ItemKind};
    let Some(v) = game() else { return };
    let mut p = Play::with_flags(&v, ASYLUM, &[(11810984, true)]);
    p.w.progress.attrs[1] = 10;
    p.w.equipment.spells[0] = 3000;
    p.w.equipment.casts[0] = 2;
    p.wait(1.0);
    let at = p.hero();
    let pr = &mut p.w.progress;
    (pr.souls, pr.humanity, pr.human) = (500, 3, true);
    p.hero_mut().hp = 10.0;
    p.hero_mut().estus.charges = 0;
    p.die();
    let pr = &p.w.progress;
    assert_eq!((pr.souls, pr.humanity, pr.human), (0, 0, false), "hollow, nothing carried");
    let stain = pr.bloodstain.clone().expect("a bloodstain");
    assert_eq!((stain.souls, stain.humanity), (500, 3));
    assert!((stain.pos[0] - at[0]).hypot(stain.pos[2] - at[2]) < 1.0, "where he stood: {:?} vs {at:?}", stain.pos);
    let full = opends::equip::spell_casts(&p.w.params, p.w.equipment.spells[0]);
    assert_eq!(p.w.equipment.casts[0], full, "the casts back");
    let h = p.hero_mut();
    assert_eq!((h.hp, h.estus.charges), (h.max_hp, h.estus.max), "full HP and Estus");
    assert!(h.estus.max > 0);
    // Again, before taking it back (3 m off, clear of the item by the bonfire, which would
    // take the button first): that stain is gone, the new one holds what he had.
    p.put([at[0], at[1] + 1.0, at[2] - 3.0], 0.0);
    p.wait(1.0);
    let at2 = p.hero();
    p.w.progress.souls = 40;
    p.die();
    let stain = p.w.progress.bloodstain.clone().expect("the new stain");
    assert_eq!((stain.souls, stain.humanity), (40, 0), "the first stain is lost");
    assert!((stain.pos[0] - at2[0]).hypot(stain.pos[2] - at2[2]) < 1.0, "where he stood: {:?} vs {at2:?}", stain.pos);
    // Taken back: the souls, not the human form.
    p.put(stain.pos, 0.0);
    p.wait(0.5);
    p.press();
    p.step(2);
    let pr = &p.w.progress;
    assert_eq!((pr.souls, pr.bloodstain.is_none(), pr.human), (40, true, false));
    // The Ring of Sacrifice: nothing lost, the ring breaks.
    p.w.inventory.add(Item { kind: ItemKind::Accessory, id: 126, num: 1 });
    p.w.equipment.ids[6] = 126;
    let old = opends::progress::Bloodstain { pos: [1.0, 2.0, 3.0], souls: 9, humanity: 0 };
    let pr = &mut p.w.progress;
    (pr.souls, pr.humanity, pr.human, pr.bloodstain) = (700, 2, true, Some(old.clone()));
    p.die();
    let pr = &p.w.progress;
    assert_eq!((pr.souls, pr.humanity, pr.human, pr.bloodstain.clone()), (700, 2, true, Some(old)), "nothing lost, the old stain stays");
    assert_eq!(p.w.equipment.ids[6], opends::equip::BARE[6], "the ring shattered");
    assert_eq!(p.w.inventory.count(ItemKind::Accessory, 126), 0);
    // Without it, the next death costs again.
    p.die();
    assert_eq!((p.w.progress.souls, p.w.progress.human), (0, false));
}

/// DS1's item box and band (part 1, 6:07-6:13). A new game: "Pick up" in
/// the band by the Dungeon Cell Key; taken, its row (menu.drb F25) shows "Dungeon Cell Key 1"
/// alone, then with "OK" in the band, until the action button, whose press does nothing else
/// (only the press closes it, as in the original); at the cell door "Used
/// Dungeon Cell Key" takes the band.
#[test]
fn the_cell_key_shows_in_ds1s_item_box_until_the_button() {
    use opends::inventory::{Item, ItemKind};
    use opends::mapevent::{Band, Prompt};
    let Some(v) = game() else { return };
    let text = opends::talk::TalkText::load(&v, &opends::gameparam::GameParams::load(&v).unwrap());
    let mut p = Play::new_game(&v, 8);
    let gives_key = |p: &Play, t: &opends::mapevent::Treasure| {
        let (mut f, mut rng) = (opends::talk::Flags::new(), p.w.rng.clone());
        t.lots.iter().flat_map(|&l| opends::inventory::award_lot(&p.w.params, l, &mut f, &mut rng)).any(|i| i.kind == ItemKind::Goods && i.id == 2010)
    };
    let key = p.host.treasures.iter().position(|t| gives_key(&p, t)).expect("the key's treasure");
    // Oscar drops the corpse with it once the hero is up.
    for _ in 0..40 {
        if !p.host.treasures[key].disabled {
            break;
        }
        p.wait(0.5);
    }
    assert!(!p.host.treasures[key].disabled, "the key lies there");
    let at = p.host.treasures[key].pos;
    p.put([at[0], at[1] + 0.5, at[2] + 0.5], 180.0);
    p.wait(0.5);
    assert!(matches!(p.host.ui.band(true), Some(Band::Action(Prompt::Text("Pick up")))), "{:?}", p.host.ui.band(true));
    p.press();
    let k = Item { kind: ItemKind::Goods, id: 2010, num: 1 };
    assert_eq!(p.host.ui.got, [k]);
    assert_eq!(p.host.ui.band(true), None, "the row alone at first");
    p.wait(0.5);
    assert_eq!(p.host.ui.band(true), Some(Band::Ok), "then OK");
    // Up still at the cell door: the press there closes the box and doesn't open the door.
    let door = p.obj(1811103);
    let (_, lo, hi) = p.host.parts[door];
    let c = [(lo[0] + hi[0]) / 2.0, lo[1], (lo[2] + hi[2]) / 2.0];
    let thin_x = hi[0] - lo[0] < hi[2] - lo[2];
    let sides = if thin_x { [[c[0] - 0.9, c[1], c[2]], [c[0] + 0.9, c[1], c[2]]] } else { [[c[0], c[1], c[2] - 0.9], [c[0], c[1], c[2] + 0.9]] };
    let mut used = None;
    for s in sides {
        p.put(s, 0.0);
        p.step(2);
        if p.host.ui.prompt.is_none() {
            continue;
        }
        let (inv, flags) = (p.w.inventory.clone(), p.flags.clone());
        p.press();
        p.step(2);
        assert!(p.host.ui.got.is_empty(), "closed");
        assert!(p.w.inventory == inv && p.flags == flags && p.host.ui.messages.is_empty(), "and nothing else: the key kept, the door shut");
        assert!(matches!(p.host.ui.band(true), Some(Band::Action(_))), "the door's prompt is back");
        p.press();
        p.wait(0.5);
        used = match p.host.ui.band(true) {
            Some(Band::Message(Prompt::Msg(id))) => text.menu(*id as i32).map(|s| opends::talk::expand_tags(&s, &p.w.names)),
            b => Some(format!("{b:?}")),
        };
        break;
    }
    let used = used.expect("the door's prompt");
    assert!(used.contains("Dungeon Cell Key"), "{used}");
    // Unpressed, a box stays up: the recordings' boxes went within 1-2 s because the player
    // pressed.
    p.host.give(&mut p.w, vec![Item { kind: ItemKind::Goods, id: 380, num: 1 }]);
    p.wait(8.0);
    assert_eq!(p.host.ui.got.len(), 1, "still up at 8 s");
    p.press();
    p.step(2);
    assert!(p.host.ui.got.is_empty(), "the press closes it");
}

/// DS1 names the place the hero steps into (part 1, 6:08.8-6:11.8: "Northern Undead Asylum"
/// fades in over the cell, holds, fades out): the place comes from the MSB collision under
/// the hero (-1 = the map's own name), drawn as menu.drb F23_MapName's sprite.
#[test]
fn stepping_into_a_place_shows_its_name_once() {
    let Some(v) = game() else { return };
    let mut p = Play::with_flags(&v, ASYLUM, &[(11810984, true)]);
    p.wait(0.5);
    assert_eq!(p.host.ui.place, Some(1810), "Northern Undead Asylum");
    let (id, t) = p.host.ui.place_banner.expect("its banner");
    assert_eq!(id, 1810);
    assert!(opends::mapevent::place_alpha(t).is_some_and(|a| a > 0.0 && a < 1.0), "fading in at {t}");
    p.wait(3.0);
    assert_eq!((p.host.ui.place, p.host.ui.place_banner), (Some(1810), None), "gone, and not again");
    // Resting reloads the map's state, not the place: no name again.
    p.host.rested = true;
    p.wait(1.0);
    assert_eq!((p.host.ui.place, p.host.ui.place_banner), (Some(1810), None), "not after a rest");
    let ids = opends::travel::place_names(&v);
    assert_eq!(ids[&1810], "Northern Undead Asylum");
    for (map, want) in [("m10_02_00_00", 1020), ("m10_01_00_00", 1010)] {
        let mut p = Play::new(&v, map);
        p.wait(0.5);
        assert_eq!(p.host.ui.place_banner.map(|b| b.0), Some(want), "{map}: {}", ids[&want]);
    }
}

/// As in the original, after a death and respawn the area's name doesn't show.
/// In the Burg: he dies on the Parish's ground and wakes at the map's start in the Burg, a
/// different place, with no banner; walking back into the Parish names it again.
#[test]
fn no_place_name_after_a_respawn() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_01_00_00");
    p.wait(0.5);
    let home = p.host.ui.place;
    // A point on a floor of the Parish (place 1011).
    let parish = p.s.hit_groups.iter().zip(&p.s.hit_places).filter(|(_, pl)| **pl == 1011).flat_map(|((r, _), _)| r.clone()).find_map(|i| {
        let t = p.s.tris[i];
        let n = { let (a, b) = ([t[1][0] - t[0][0], t[1][1] - t[0][1], t[1][2] - t[0][2]], [t[2][0] - t[0][0], t[2][1] - t[0][1], t[2][2] - t[0][2]]); a[2] * b[0] - a[0] * b[2] };
        let c = [(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][1] + t[1][1] + t[2][1]) / 3.0, (t[0][2] + t[1][2] + t[2][2]) / 3.0];
        let area = { let (a, b) = ([t[1][0] - t[0][0], t[1][1] - t[0][1], t[1][2] - t[0][2]], [t[2][0] - t[0][0], t[2][1] - t[0][1], t[2][2] - t[0][2]]); ((a[1] * b[2] - a[2] * b[1]).powi(2) + n.powi(2) + (a[0] * b[1] - a[1] * b[0]).powi(2)).sqrt() / 2.0 };
        (n.abs() / (2.0 * area.max(1e-6)) > 0.95 && area > 4.0).then_some(c)
    }).expect("a Parish floor");
    p.put([parish[0], parish[1] + 0.3, parish[2]], 0.0);
    p.wait(1.0);
    assert_eq!(p.host.ui.place, Some(1011), "in the Parish");
    assert_ne!(home, Some(1011), "the start is elsewhere");
    for _ in 0..40 {
        p.step(1);
    }
    p.die();
    p.wait(1.0);
    assert_eq!(p.host.ui.place, home, "back at the start");
    assert_eq!(p.host.ui.place_banner, None, "no name after the respawn");
    p.put([parish[0], parish[1] + 0.3, parish[2]], 0.0);
    p.wait(0.5);
    assert_eq!(p.host.ui.place_banner.map(|b| b.0), Some(1011), "walking in names it again");
}

/// NPC summons. In the real Burg, human: the script places Solaire's sign (NPC 6540 at
/// region 1012000; event 11015100), the hero touches it, "Summon this phantom?", OK, and after
/// the summoning Solaire stands there on the hero's side, his summon flag set. Hollow, no sign
/// shows.
#[test]
fn solaires_sign_before_the_gargoyles_summons_him_in_human_form() {
    use opends::actor::Controls;
    let Some(v) = game() else { return };
    // Solaire's phantom (part c0000_0004) and his Firelink self (c0000_0002, 6001).
    let mut p = Play::with_enemies(&v, "m10_01_00_00", &["c0000_0004", "c0000_0002"]);
    p.w.progress.human = false;
    p.wait(1.0);
    assert!(p.host.signs.is_empty(), "hollow: the script places no sign");
    p.w.progress.human = true;
    p.wait(1.0);
    let sign = p.host.signs.iter().find(|s| s.npc == 6540).cloned().expect("Solaire's sign placed");
    assert_eq!(sign.summon_flag, 11015102);
    p.put([sign.at[0] + 0.4, sign.at[1], sign.at[2]], 0.0);
    p.w.progress.human = false;
    p.wait(0.3);
    p.frame(Controls { interact: true, ..Default::default() });
    assert_eq!(p.host.sign_question, None, "hollow: the sign doesn't answer");
    p.w.progress.human = true;
    p.wait(0.3);
    p.frame(Controls { interact: true, ..Default::default() });
    assert_eq!(p.host.sign_question, Some(0), "Summon this phantom?");
    p.host.answer_sign(true);
    p.wait(opends::mapevent::SUMMON_TIME + 0.5);
    let s = p.w.npcs.iter().find(|n| n.entity == 6540).expect("Solaire");
    assert!(s.enabled && s.ally && !s.stats.hostile, "summoned on the hero's side: enabled {} ally {} hostile {}", s.enabled, s.ally, s.stats.hostile);
    assert!(p.flag(11015102), "his summon flag");
    assert_eq!(p.host.phantoms.len(), 1);
    // DS1 strengthens its NPC phantoms: his summon row (NpcParam 6540, "...NPC multi use") wears
    // SpEffect 7700, "NPC ... multi doping": HP and defence x1.85, attack x1.15. So 1291 HP, where
    // the wikis list his bare 698 (VIT 16).
    assert_eq!(s.stats.max_hp, 1291.0);
    assert!((s.def_scale[0] - 1.85).abs() < 1e-3, "defence {:?}", s.def_scale);
    assert!((s.effects.mods().atk_rate - 1.15).abs() < 1e-3, "attack {}", s.effects.mods().atk_rate);
}

/// Solaire's Lightning Spear. His kit is CharaInitParam 6540's: the Sunlight
/// Straight Sword and, second in the right hand, the Sunlight Talisman (its mesh hidden until he
/// takes it), spells 15500 (an NPC Lightning Spear: bullet 9000, AtkParam_Pc 16000's 270
/// lightning) and 15010. His battle script's Act05 calls common_func2's CommonNPC_ChangeWepR2
/// (`if ai:GetEquipWeaponIndex(ARM_R) ~= WEP_Secondary then` NPC_ATK_ChangeWep_R2 14), casts
/// NPC_ATK_MagicR 21 and later takes the sword back (13). The spear flies at the enemy and
/// spares the hero.
#[test]
fn solaire_takes_his_talisman_and_throws_a_lightning_spear_at_the_enemy() {
    use opends::actor::Controls;
    let Some(v) = game() else { return };
    let mut p = Play::with_enemies(&v, "m10_01_00_00", &["c0000_0004", "c2500_0000"]);
    p.lua_ai(&v);
    p.w.progress.human = true;
    p.wait(1.0);
    let sign = p.host.signs.iter().find(|s| s.npc == 6540).cloned().expect("Solaire's sign placed");
    p.put([sign.at[0] + 0.4, sign.at[1], sign.at[2]], 0.0);
    p.wait(0.3);
    p.frame(Controls { interact: true, ..Default::default() });
    p.host.answer_sign(true);
    p.wait(opends::mapevent::SUMMON_TIME + 0.5);
    let s = p.w.npcs.iter().position(|n| n.entity == 6540).expect("Solaire");
    let kit = p.w.npcs[s].human.clone().expect("a human NPC");
    assert_eq!((kit.right, kit.right_cate, kit.slot), ([206003, 1365000], [0, 4], 0), "sword in hand, the talisman (WEP_CATE_Wand) second");
    assert_eq!(kit.spells, vec![15500, 15010]);
    assert_eq!(kit.parts, [Some("wp_a_0231".to_string()), Some("wp_a_0907".to_string())]);
    // The hollow where it stands, held still with plenty of HP; Solaire 7 m in front of it, the
    // hero 3 m behind him.
    let h = p.w.npcs.iter().position(|n| n.name == "c2500_0000").unwrap();
    let (at, f) = (p.w.npcs[h].pos, p.w.npcs[h].facing);
    let ahead = |d: f32| [at[0] + f.sin() * d, at[1] + 0.3, at[2] + f.cos() * d];
    p.w.npcs[s].pos = ahead(7.0);
    p.w.npcs[s].facing = f + std::f32::consts::PI;
    p.put(ahead(10.0), (f + std::f32::consts::PI).to_degrees());
    p.w.npcs[h].frozen = true;
    p.w.npcs[h].stats.max_hp = 1e5;
    p.w.npcs[h].stats.hp = 1e5;
    p.w.npcs[s].invincible = true;
    let hero_hp = p.hero_mut().hp;
    // A part's first skin matrix: zero while hidden.
    let shown = |p: &Play, name: &str| {
        let chr = &p.chars[p.w.npcs[s].chr];
        let part = chr.parts.iter().find(|x| x.name == name).unwrap();
        p.w.npc_skins[s][part.first_slot] != [[0.0; 4]; 3]
    };
    p.step(1);
    assert!(shown(&p, "wp_a_0231") && !shown(&p, "wp_a_0907"), "the sword in hand, the talisman hidden");
    let (mut moves, mut spear, mut talisman_shown, mut cast_slots) = (Vec::new(), None, false, Vec::new());
    for _ in 0..30 * 90 {
        let before = p.w.bullets.iter().filter(|b| b.owner == 6540).count();
        p.step(1);
        if p.w.bullets.iter().filter(|b| b.owner == 6540).count() > before {
            cast_slots.push(p.w.npcs[s].human.as_ref().unwrap().slot);
        }
        if let Some(opends::aigoal::AiCmd::Act { anim }) = p.w.npcs[s].cmd {
            if anim < 30 && moves.last() != Some(&anim) {
                moves.push(anim);
            }
        }
        if spear.is_none() {
            spear = p.w.bullets.iter().find(|b| b.owner == 6540).map(|b| (b.def.id, b.def.attack.elem, b.from_hero, b.target, p.w.npcs[s].human.as_ref().unwrap().slot));
        }
        talisman_shown |= shown(&p, "wp_a_0907") && !shown(&p, "wp_a_0231");
    }
    let k = moves.iter().position(|&m| m == 14).unwrap_or_else(|| panic!("he takes the talisman: {moves:?}"));
    assert_eq!(moves.get(k + 1), Some(&21), "then casts: {moves:?}");
    assert!(moves[k..].contains(&13), "and takes the sword back: {moves:?}");
    let (id, elem, ally, target, slot) = spear.expect("a Lightning Spear");
    assert_eq!((id, ally, target, slot), (9000, true, Some(opends::bullet::Target::Npc(h)), 1), "bullet 9000 from the talisman at the hollow");
    assert!(elem[2] > 270.0 && elem[0] == 0.0, "lightning: 270 x his summon doping: {elem:?}");
    assert!(talisman_shown, "the talisman shows in his hand while he holds it");
    // Every spear from the talisman: a change of weapon has no target (TARGET_NONE) and once
    // waited out its turnTime (180) facing its own spot, so later casts left from the sword.
    assert!(cast_slots.len() >= 2 && cast_slots.iter().all(|&k| k == 1), "slots at each cast: {cast_slots:?} ({moves:?})");
    assert!(p.w.npcs[h].stats.hp < 1e5, "the hollow is hurt");
    assert_eq!(p.hero_mut().hp, hero_hp, "the hero is spared");
}

/// The Sunlight Medal: a boss beaten with a Warrior of Sunlight's
/// phantom still standing earns one (wikidot: "if the survivors include at least one Gold
/// Phantom (..., including NPC Phantom Knight Solaire)"; fextralife: "make sure he lives until
/// the end"). Gold is Solaire's covenant, CharaInitParam `vowType` 3. If he falls first, no
/// medal.
#[test]
fn beating_the_gargoyles_with_solaire_alive_earns_a_sunlight_medal() {
    use opends::actor::Controls;
    use opends::inventory::ItemKind;
    let Some(v) = game() else { return };
    for solaire_survives in [true, false] {
        let mut p = Play::with_enemies(&v, "m10_01_00_00", &["c0000_0004", "c5350_0000", "c5350_0001"]);
        p.w.progress.human = true;
        p.wait(1.0);
        let sign = p.host.signs.iter().find(|s| s.npc == 6540).cloned().expect("Solaire's sign placed");
        p.put([sign.at[0] + 0.4, sign.at[1], sign.at[2]], 0.0);
        p.wait(0.3);
        p.frame(Controls { interact: true, ..Default::default() });
        p.host.answer_sign(true);
        p.wait(opends::mapevent::SUMMON_TIME + 0.5);
        let s = p.w.npcs.iter().position(|n| n.entity == 6540).expect("Solaire");
        assert_eq!(p.w.npcs[s].human.as_ref().map(|h| h.vow), Some(opends::actor::SUNLIGHT_VOW), "a gold phantom");
        if !solaire_survives {
            p.w.npcs[s].hurt(1e6);
            p.wait(0.5);
        }
        assert_eq!(p.w.inventory.count(ItemKind::Goods, opends::actor::SUNLIGHT_MEDAL), 0);
        // The first gargoyle below 60%: the second swoops in (event 11015396) with its bar; then
        // both fall.
        let g = |p: &Play, e: i32| p.w.npcs.iter().position(|n| n.entity == e).expect("a gargoyle");
        let first = g(&p, 1010800);
        p.w.npcs[first].enabled = true;
        p.w.npcs[first].hurt(550.0);
        for _ in 0..30 * 15 {
            p.step(1);
            if p.host.ui.boss_bars.iter().any(|b| b.0 == 1010801) {
                break;
            }
        }
        assert!(p.host.ui.boss_bars.iter().any(|b| b.0 == 1010801), "the second gargoyle comes with its bar: {:?}", p.host.ui.boss_bars);
        for e in [1010800, 1010801] {
            let k = g(&p, e);
            assert!(p.w.npcs[k].hurt(1e6), "gargoyle {e} dies");
        }
        p.wait(3.0);
        assert!(p.flag(11010001) && p.host.ui.banner.is_some_and(|b| b.0 == 1), "the boss is beaten: VICTORY ACHIEVED");
        assert!(p.host.ui.boss_bars.is_empty(), "both gargoyles' bars go: {:?}", p.host.ui.boss_bars);
        let medals = p.w.inventory.count(ItemKind::Goods, opends::actor::SUNLIGHT_MEDAL);
        assert_eq!(medals, solaire_survives as u32, "Solaire survives: {solaire_survives}");
        if solaire_survives {
            assert!(p.host.ui.got.iter().any(|it| it.id == opends::actor::SUNLIGHT_MEDAL), "shown in the item box");
        }
    }
}

/// A drop that kills plays DS1's own fall to death: the flail in
/// the air (a00_6066) and the impact (6067), not the ordinary fall and the standing death.
#[test]
fn a_fatal_fall_flails_and_dies_on_impact() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m10_02_00_00");
    p.put(STAIR_FOOT, 0.0);
    let g = p.hero()[1];
    p.hero_mut().body = opends::player::Player::new([STAIR_FOOT[0], g + opends::player::FALL_LETHAL + 8.0, STAIR_FOOT[2]]);
    let ci = p.w.hero.as_ref().unwrap().0;
    let mut seen: Vec<String> = Vec::new();
    for _ in 0..30 * 4 {
        p.step(1);
        let clip = p.hero_mut().anim.clip;
        let name = p.chars[ci].anims.clip_names[clip].clone();
        if seen.last() != Some(&name) {
            seen.push(name);
        }
    }
    assert!(seen.iter().any(|s| s.ends_with("_6066")), "the flail: {seen:?}");
    assert!(p.hero_mut().dead(), "the landing killed");
    assert!(seen.last().is_some_and(|s| s.ends_with("_6067")), "the fall's own death: {seen:?}");
}

/// DS1's camera changes with the ground: the Asylum's halls name LockCamParam 103 (5 m back,
/// looking at 1.6 m) and the rest the default row (4 m, 1.42 m). Walking in, the camera backs
/// out to 5 m; back on default ground it returns to 4 m.
#[test]
fn the_camera_follows_the_grounds_lock_cam_param() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    p.put([2.5, 197.8, -27.2], 0.0);
    p.step(60);
    assert_eq!(p.w.cam.row, 103, "the hall's far camera");
    assert_eq!((p.w.cam.dist, p.w.cam.height), (5.0, 1.6));
    assert!(p.w.cam_dist.unwrap() > 4.2, "backed out past the default 4 m: {:?}", p.w.cam_dist);
    p.put([-13.75, 184.74, -44.5], 0.0);
    p.step(60);
    assert_eq!((p.w.cam.row, p.w.cam.dist), (-1, opends::game::CAM_DIST), "the cell: the default");
    assert!(p.w.cam_dist.unwrap() <= opends::game::CAM_DIST + 1e-3);
}

/// DS1's running jump (a00_0900) is airborne about 0.6 s, then plays its own landing: he can't
/// run on until its TAE movement window (JumpTable 11) opens at 1.6 s, about a second after
/// touching down.
#[test]
fn a_running_jump_lands_with_ds1s_recovery() {
    use opends::actor::{Action, Controls};
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, ASYLUM);
    p.put([3.1, 196.0, 4.0], -90.0);
    let ci = p.w.hero.as_ref().unwrap().0;
    let sprint = Controls { mv: [0.0, 1.0], sprint: true, ..Default::default() };
    for _ in 0..24 {
        p.frame(sprint);
    }
    assert_eq!(p.hero_mut().action, Action::Sprint);
    p.frame(Controls { roll: true, ..sprint });
    assert_eq!(p.hero_mut().action, Action::Jump);
    let mut seen: Vec<(Action, String, f32, bool)> = Vec::new();
    for _ in 0..90 {
        p.frame(sprint);
        let h = p.hero_mut();
        let (a, clip, t, g) = (h.action, h.anim.clip, h.anim.time, h.body.grounded);
        seen.push((a, p.chars[ci].anims.clip_names[clip].clone(), t, g));
    }
    let air = seen.iter().take_while(|s| s.0 == Action::Jump).count() as f32 / 30.0;
    assert!((0.5..0.8).contains(&air), "airborne {air:.2} s");
    let land = seen.iter().position(|s| s.0 == Action::Land).expect("lands");
    assert!(seen[land].1.ends_with("_0900") && seen[land].2 >= opends::actor::JUMP_LANDS, "the jump's own landing: {:?}", seen[land]);
    let on = seen.iter().skip(land).position(|s| matches!(s.0, Action::Run | Action::Sprint)).map(|k| land + k).expect("runs on");
    assert!(seen[on - 1].2 >= 1.55, "runs on only at the movement window: {:?}", &seen[on - 1]);
}

/// DS1 lights the characters by the LightBank row of the collision they stand on, not by the
/// map pieces' row: Anor Londo's arrival floor is row 30 (a warm sun of 2.4), its pieces
/// around are 20-23 (white 0.7-1.0, lightmapped), which left the hero nearly black.
#[test]
fn anor_londos_hero_is_lit_by_the_collision_underfoot() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m15_01_00_00");
    p.put([178.0, 208.2, 132.0], 0.0);
    p.step(2);
    let k = p.host.hero_env.expect("standing on Anor Londo's collision");
    let (chr, map) = (&p.s.envs[k], &p.s.envs[p.s.spawn_env]);
    assert!(chr.source.contains("LightBank[30]") || chr.source.contains("LightBank[31]"), "{}", chr.source);
    let sum = |e: &opends::drawparam::Env| e.lights[0].color.iter().sum::<f32>();
    assert!(sum(chr) > 2.0 * sum(map), "{} vs {}", chr.source, map.source);
    assert!(chr.lights[0].color[0] > chr.lights[0].color[2], "warm: {:?}", chr.lights[0].color);
}

#[test]
fn human_npcs_show_the_face_and_hair_their_armour_leaves_bare() {
    let Some(v) = game() else { return };
    // Every human's NpcParam display mask is 0, yet DS1 draws their faces: the `#NN#` face and
    // hair pieces hide only where the worn armour's invisibleFlagNN says. The Crestfallen
    // Warrior: bare head (hair #6#, face #12# #13# #15# shown; the hat-hair #00# #03# hidden).
    // Petrus: a hood that leaves the face. c0000_0019: a closed helm that hides it.
    let p = Play::with_enemies(&v, "m10_02_00_00", &["c0000_0018", "c0000_0017", "c0000_0019"]);
    let mask = |name: &str| p.w.npcs.iter().find(|n| n.name == name).unwrap_or_else(|| panic!("{name}")).look().mask;
    let shown = |m: u64, bits: &[u32]| bits.iter().map(|&b| m >> b & 1 == 1).collect::<Vec<_>>();
    let m = mask("c0000_0018");
    assert_eq!(shown(m, &[6, 12, 13, 15, 0, 3]), [true, true, true, true, false, false], "crestfallen {m:#x}");
    let m = mask("c0000_0017");
    assert_eq!(shown(m, &[12, 13, 15]), [true; 3], "petrus {m:#x}");
    let m = mask("c0000_0019");
    assert_eq!(shown(m, &[12, 13, 15]), [false; 3], "closed helm {m:#x}");
    // Hair is loaded under a hat or hood too (the bare head's flags for hat-hair only make
    // sense so): Petrus (CharaInitParam 6130) wears hair style 5 under his hood (230000),
    // which leaves its `#7#` pieces and hides its `#8#` ones.
    let lo = opends::character::resolve_loadout_gp(&v, &p.w.params, 6130).unwrap();
    assert!(lo.parts.iter().any(|s| s == "hr_m_0005"), "{:?}", lo.parts);
    assert_eq!(shown(mask("c0000_0017"), &[7, 8]), [true, false], "petrus' hair");
    // Flags 32..47 count too: Solaire's chest (161000) hides the leggings' waistband (`#42#`).
    let s = Play::with_enemies(&v, "m10_01_00_00", &["c0000_0002"]);
    let m = s.w.npcs[0].look().mask;
    assert_eq!(shown(m, &[42]), [false], "solaire {m:#x}");
    // The hero draws by his own armour: the Warrior's helm (210000) leaves the face; a closed
    // helm (20000) hides it.
    let mut h = Play::new(&v, "m10_02_00_00");
    let hero = |h: &Play| h.w.instances().last().unwrap().3.mask;
    assert_eq!(shown(hero(&h), &[12, 13, 15, 0]), [true, true, true, false], "warrior {:#x}", hero(&h));
    h.w.equipment.ids[2] = 20000;
    h.w.apply_equipment();
    assert_eq!(shown(hero(&h), &[12, 13, 15]), [false; 3], "closed helm {:#x}", hero(&h));
}

/// A lit bonfire lights its room (an Anor Londo screenshot and part 3 at 8:48:20: the walls by
/// the fire glow gold). Anor Londo's first
/// bonfire (flag 11510992) casts the bonfire light over its fire once lit, and none before.
#[test]
fn a_lit_bonfire_casts_its_light() {
    let Some(v) = game() else { return };
    let at = [169.8, 173.4 + opends::fx::BONFIRE_LIGHT_HEIGHT, 255.0];
    let near = |l: &[([f32; 3], opends::drawparam::PointLight)]| l.iter().find(|(p, _)| (0..3).all(|k| (p[k] - at[k]).abs() < 0.05)).map(|x| x.1);
    let unlit = Play::new(&v, "m15_01_00_00");
    let fx = opends::fx::effects(&unlit.host, &unlit.w, &unlit.flags);
    assert_eq!(near(&opends::fx::bonfire_lights(&fx.lit)), None, "unlit");
    let lit = Play::with_flags(&v, "m15_01_00_00", &[(11510992, true)]);
    let fx = opends::fx::effects(&lit.host, &lit.w, &lit.flags);
    let l = near(&opends::fx::bonfire_lights(&fx.lit)).expect("lit bonfire's light");
    assert_eq!((l.begin, l.end), (2.0, 7.0));
    assert!(l.color[0] > l.color[1] && l.color[1] > l.color[2] * 2.0, "orange: {:?}", l.color);
}

#[test]
fn the_eye_adapts_by_the_tone_map_of_the_collision_underfoot() {
    let Some(v) = game() else { return };
    // Oscar's cell: the Asylum's cell collisions pick ToneMapBank row 20, lum 0.15-0.21 (so DS1's
    // exposure there stays within 0.85-1.19).
    let mut p = Play::new(&v, "m18_01_00_00");
    p.put([-13.75, 185.75, -44.5], 0.0);
    p.step(2);
    let k = p.host.hero_env.expect("standing in the cell");
    let t = p.s.envs[k].tone_map;
    assert_eq!(p.s.env_keys[k].3, 20, "{:?}", p.s.env_keys[k]);
    assert!((t.key - 0.18).abs() < 1e-3 && (t.min_lum - 0.15).abs() < 1e-3 && (t.max_lum - 0.21).abs() < 1e-3, "{t:?}");
    // Firelink's ground: key 0.20, speed 3.
    let mut f = Play::new(&v, "m10_02_00_00");
    f.put([-49.5, -60.6, 57.5], 0.0);
    f.step(2);
    let t = f.s.envs[f.host.hero_env.expect("on Firelink's ground")].tone_map;
    assert!((t.key - 0.2).abs() < 1e-3 && t.speed == 3.0, "{t:?}");
    // No row a collision (or the spawn light) reaches runs the exposure away: the Asylum's
    // cutscene rows (key 10, min 0) are on none; Ash Lake's 2.25 is the most anywhere.
    for map in ["m18_01_00_00", "m13_02_00_00"] {
        let p = Play::new(&v, map);
        for &k in p.s.hit_envs.iter().chain([&p.s.spawn_env]) {
            assert!(p.s.envs[k].tone_map.target(0.0) < 2.5, "{map}: {}", p.s.envs[k].source);
        }
    }
}

/// Blighttown's swamp (hit material 23: SpEffect 4100 slowdown + 4020, which runs out into
/// 4021's poison buildup of 3) poisons a hero who stands in it: fextralife's "Build-up 25/s",
/// then 4 HP a second.
#[test]
fn blighttown_swamp_poisons_and_slows_the_hero() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m14_00_00_00");
    p.put([-155.99, -215.0, 134.92], 0.0);
    assert_eq!(p.w.hero_ground, Some(23), "on the swamp");
    assert_eq!(p.hero_mut().effects.move_type(), opends::actor::SLOWED, "wading");
    assert!(p.w.wade > 0.0, "the legs go under");
    let mut poisoned = None;
    for f in 0..300 {
        p.step(1);
        if p.hero_mut().effects.afflicted(opends::speffect::Status::Poison) {
            poisoned = Some(f as f32 / 30.0);
            break;
        }
    }
    // Resistance 88 at 25 a second, less 5 a second of decay: about 4.6 s.
    let t = poisoned.expect("poisoned within 10 s");
    assert!((2.5..8.0).contains(&t), "poisoned after {t:.1} s");
    let hp = p.hero_mut().hp;
    p.wait(3.0);
    let lost = hp - p.hero_mut().hp;
    assert!((8.0..=16.0).contains(&lost), "4 HP a second: lost {lost}");
}

/// Darkroot's lake (hit material 21: SpEffect 4100, moveType 4) slows the hero to MoveParam
/// 1005's heavy walk (a00_0300, 1.62 m/s, no run); the Rusted Iron Ring's 2120 (same
/// category, better priority) lets him run as on land.
#[test]
fn darkroot_lake_slows_the_hero_unless_he_wears_the_rusted_iron_ring() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m12_00_00_00");
    let speed = |p: &mut Play| {
        p.put([140.0, -71.0, -180.0], 0.0);
        p.w.cam_yaw = (10.0f32).atan2(-20.0);
        for _ in 0..10 {
            p.frame(opends::actor::Controls { mv: [0.0, 1.0], ..Default::default() });
        }
        let a = p.hero();
        for _ in 0..45 {
            p.frame(opends::actor::Controls { mv: [0.0, 1.0], ..Default::default() });
        }
        let b = p.hero();
        (b[0] - a[0]).hypot(b[2] - a[2]) / 1.5
    };
    let slow = speed(&mut p);
    assert_eq!(p.w.hero_ground, Some(21), "in the lake");
    let clip = { let h = p.w.hero.as_ref().unwrap(); p.chars[h.0].anims.clip_names[h.1.anim.clip].clone() };
    assert_eq!(clip, "a00_0300", "MoveParam 1005's walk");
    assert!((1.3..1.9).contains(&slow), "wading at {slow:.2} m/s");
    p.w.inventory.add(opends::inventory::Item { kind: opends::inventory::ItemKind::Accessory, id: 125, num: 1 });
    assert!(p.w.equip(6, 125), "Rusted Iron Ring on");
    let free = speed(&mut p);
    assert!(free > 3.0, "the ring lets him run: {free:.2} m/s");
    assert!(p.hero_mut().effects.resident_ids().contains(&2120), "the ring's effect stays on");
}

/// Steps sound by the floor under them, as DS1's do: the TAE's step id
/// (1001 walk, 2001 run: stone) takes the floor's hit material in its last two digits, from
/// frpg_main or the area's bank. Darkroot's lake (21) wades ("asioto-mizu"), Blighttown's
/// swamp (23) squelches (frpg_m14's "wet_foot4"), the Burg's stone stays stone.
#[test]
fn the_heros_steps_sound_by_the_floor_he_walks_on() {
    use opends::actor::Controls;
    let Some(v) = game() else { return };
    let banks: std::collections::HashMap<&str, Vec<u8>> = ["frpg_main", "frpg_m10", "frpg_m12", "frpg_m14"].into_iter().map(|b| (b, v.read(&format!("/sound/{b}.fev")).unwrap())).collect();
    let steps = |map: &str, at: [f32; 3], yaw: f32| {
        let mut p = Play::new(&v, map);
        p.put(at, 0.0);
        p.w.cam_yaw = yaw;
        let hero = p.w.hero.as_ref().unwrap().0;
        let area = format!("frpg_m{}", &map[1..3]);
        let mut heard = Vec::new();
        for _ in 0..60 {
            p.frame(Controls { mv: [0.0, 1.0], ..Default::default() });
            for &(ci, kind, id, pos) in &p.w.sounds {
                if ci != hero || kind != 8 {
                    continue;
                }
                let floor = opends::game::ground_material(&p.collider, &p.w.hit_materials, pos);
                let pick = opends::audio::pick_anim_sound(kind, id, floor, &["frpg_main", &area], |b, n| banks.get(b).is_some_and(|d| !opends::fev::event_waves(d, n).is_empty()));
                if let Some((bank, name)) = pick {
                    let waves = opends::fev::event_waves(&banks[bank.as_str()], &name);
                    heard.push((floor, name, waves.first().cloned().unwrap_or_default()));
                }
            }
        }
        heard
    };
    let lake = steps("m12_00_00_00", [140.0, -71.0, -180.0], (10.0f32).atan2(-20.0));
    assert!(!lake.is_empty(), "steps in the lake");
    assert!(lake.iter().all(|h| h.0 == Some(21) && h.1.ends_with("21") && h.2.starts_with("asioto-mizu")), "the lake wades: {lake:?}");
    let swamp = steps("m14_00_00_00", [-155.99, -215.0, 134.92], 0.0);
    assert!(!swamp.is_empty(), "steps in the swamp");
    assert!(swamp.iter().filter(|h| h.0 == Some(23)).all(|h| h.1.ends_with("23") && h.2.starts_with("wet_foot")), "the swamp squelches: {swamp:?}");
    assert!(swamp.iter().any(|h| h.0 == Some(23)), "on the swamp: {swamp:?}");
    let burg = steps("m10_01_00_00", [-47.77, -21.84, -35.62], 0.0);
    assert!(!burg.is_empty() && burg.iter().all(|h| h.2.starts_with("foot-")), "the Burg's ground: {burg:?}");
}

/// Lava (hit material 27) burns whoever stands in it: SpEffect 4030 (BehaviorParam 5090:
/// AtkParam_Npc 250 fire) and 4031 (5091: 30 fire), each 0.2 s long and renewed while he
/// stands there, strike every 0.5 s against his fire defence. The Orange Charred Ring (139:
/// SpEffect 2210, category 1002 at priority 1) keeps 4030 (priority 255) out, so only the 30
/// burns (wikidot: it "reduces damage taken from lava").
#[test]
fn lava_burns_every_half_second_and_the_orange_charred_ring_takes_the_worst_away() {
    let Some(v) = game() else { return };
    let mut p = Play::new(&v, "m14_01_00_00");
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let burn = |p: &mut Play| {
        p.put([294.2, -303.9, 91.8], 0.0);
        p.step(1);
        let h = p.hero_mut();
        (h.max_hp, h.hp) = (1e5, 1e5);
        p.step(60);
        assert_eq!(p.w.hero_ground, Some(27), "in the lava");
        let h = p.hero_mut();
        let per = |b: i64| opends::combat::hit_damage(&opends::combat::effect_attack(&gp, b).expect("an attack"), h.def, h.def_elem);
        (1e5 - h.hp, per(5090), per(5091))
    };
    let (lost, big, small) = burn(&mut p);
    assert!(big > 150.0 && small > 10.0, "250 and 30 fire less his defence: {big:.0}, {small:.0}");
    let ticks = lost / (big + small);
    assert!((ticks - ticks.round()).abs() < 0.02 && (4.0..=5.0).contains(&ticks.round()), "both burn every 0.5 s for 2 s: {lost:.0} = {ticks:.2} x {:.0}", big + small);
    p.w.inventory.add(opends::inventory::Item { kind: opends::inventory::ItemKind::Accessory, id: 139, num: 1 });
    assert!(p.w.equip(6, 139), "Orange Charred Ring on");
    // The 250's last renewal runs out.
    p.step(15);
    let (lost, _, _) = burn(&mut p);
    let ticks = lost / small;
    assert!((ticks - ticks.round()).abs() < 0.02 && (4.0..=5.0).contains(&ticks.round()), "the ring: only the 30 burns: {lost:.0} = {ticks:.2} x {small:.0}");
    // Drained (event 11410800 once 11410801 is set: the lava's hit part 1413100 and its
    // surface o4500 go; while the lava stands the event keeps the bed's floor, 1413101, off),
    // the ground there is the lava bed's soil.
    let ground = |p: &Play| opends::game::ground_material(&p.collider, &p.w.hit_materials, [393.2, -304.0, 120.0]);
    assert_eq!(ground(&p), Some(27), "the lava sheet, under its seen-only surface");
    let mut d = Play::with_flags(&v, "m14_01_00_00", &[(11410801, true)]);
    d.step(3);
    assert_eq!(ground(&d), Some(3), "drained: soil, no lava");
}

/// The Depths' small rat (c1201) bites with AtkParam_Npc 1201xx, which carries SpEffect 5251:
/// poison buildup 45 a bite, then 9 HP a second (fextralife: Small Undead Rat "45", "9 HP/s").
/// A fresh hero (resistance 88) is poisoned on the third bite.
#[test]
fn a_depths_rat_bite_builds_poison_into_the_hero() {
    let Some(v) = game() else { return };
    let mut p = Play::with_enemies(&v, "m10_00_00_00", &["c1201_0001"]);
    p.put([-169.5, -84.1, -15.5], 270.0);
    let mut most = 0.0f32;
    let mut poisoned = false;
    for _ in 0..(20 * 30) {
        p.step(1);
        let e = &p.hero_mut().effects;
        if e.afflicted(opends::speffect::Status::Poison) {
            poisoned = true;
            break;
        }
        most = most.max(e.gauge[0]);
    }
    assert!(poisoned, "poisoned within 20 s (gauge reached {most})");
    assert!((40.0..=88.0).contains(&most), "bites of 45 against 88: {most}");
    assert!(p.hero_mut().effects.ids().contains(&5251), "the rat's poison");
}
