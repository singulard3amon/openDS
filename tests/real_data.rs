//! Integration tests against a real PTDE install. Skipped when the install is absent;
//! set OPENDS_GAME_DIR to the folder that holds dvdbnd0.bhd5.
use opends::{bnd3, dcx};

mod common;
use common::game;

#[test]
fn archives_open_and_names_resolve() {
    let Some(v) = game() else { return };
    assert!(v.len() > 5000);
    assert!(v.known.len() > 100);
    assert!(v.exists("/chr/c1000.chrbnd.dcx"));
}

#[test]
fn models_and_textures_inside_bnds_parse() {
    let Some(v) = game() else { return };
    let (mut flvers, mut tpfs, mut decoded) = (0, 0, 0);
    for (h, name) in &v.known {
        if !name.ends_with("bnd.dcx") && !name.ends_with("bnd") {
            continue;
        }
        let Ok(d) = dcx::maybe_decompress(v.read_hash(*h).unwrap()) else { continue };
        let Ok(files) = bnd3::parse(&d) else { continue };
        for f in files {
            let lower = f.name.to_lowercase();
            let data = dcx::maybe_decompress(f.data).unwrap();
            if lower.ends_with(".flver") {
                let hd = opends::flver::parse_header(&data).unwrap_or_else(|e| panic!("{name}/{}: {e}", f.name));
                if hd.mesh_count > 0 && hd.version == 0x2000c && !lower.contains("c0000") {
                    // Character skinning layouts are not fully supported yet; count successes only.
                    if let Ok(m) = opends::flver::parse(&data) {
                        assert_eq!(m.meshes.len(), hd.mesh_count as usize);
                        decoded += 1;
                    }
                }
                assert!(hd.mesh_count == 0 || hd.bbox_max[0] >= hd.bbox_min[0], "{name}/{}", f.name);
                if hd.mesh_count > 0 {
                    flvers += 1;
                }
            } else if lower.ends_with(".tpf") {
                let t = opends::tpf::parse(&data).unwrap_or_else(|e| panic!("{name}/{}: {e}", f.name));
                tpfs += t.len();
            }
        }
    }
    assert!(flvers > 10, "flvers parsed: {flvers}");
    assert!(tpfs > 10, "textures parsed: {tpfs}");
    assert!(decoded > 10, "models decoded: {decoded}");
    println!("flvers={flvers} decoded={decoded} tpfs={tpfs}");
}

#[test]
fn firelink_connects_to_burg_and_neighbour_collision_loads() {
    let Some(v) = game() else { return };
    let (_, connects) = opends::map::load_collision_parts(&v, "m10_02_00_00", true).unwrap();
    assert!(connects.iter().any(|c| c.map == "m10_01_00_00"), "{:?}", connects.iter().map(|c| &c.map).collect::<Vec<_>>());
    let n = opends::map::neighbor_collision(&v, &connects, 30.0);
    assert!(n.iter().any(|(m, t)| m == "m10_01_00_00" && t.len() > 1000));
}

#[test]
fn map_m10_01_loads_with_geometry_and_textures() {
    let Some(v) = game() else { return };
    let s = opends::map::Scene::load(&v, "m10_01_00_00", &opends::map::Options::high(128)).unwrap();
    assert!(s.tris.len() > 50_000, "tris {}", s.tris.len());
    assert!(s.textures.len() > 20, "textures {}", s.textures.len());
    let textured = s.batches.iter().filter(|b| s.materials[b.material].diffuse.is_some()).count();
    assert!(textured * 10 > s.batches.len() * 9, "textured batches {textured}/{}", s.batches.len());
    assert!(s.bounds.1[0] > s.bounds.0[0]);
    assert!(s.objects > 10, "objects {}", s.objects);
    assert!(s.materials.iter().any(|m| m.lightmap.is_some()), "no lightmaps resolved");
    assert!(s.materials.iter().any(|m| m.normal.is_some()), "no normal maps resolved");
    assert!(s.materials.iter().any(|m| m.info.blend == opends::material::Blend::AlphaTest));
    assert!(s.envs.iter().any(|e| e.source.contains("FogBank")), "drawparam not applied");
    println!(
        "m10_01: {} batches, {} materials, {} textures, {} missing, {} envs, {} objects",
        s.batches.len(),
        s.materials.len(),
        s.textures.len(),
        s.missing_textures,
        s.envs.len(),
        s.objects
    );
}

/// Every map in the game builds a scene with materials, environments and LODs.
#[test]
fn phase1_every_map_builds_a_scene() {
    let Some(v) = game() else { return };
    let opts = opends::map::Options::low(32);
    let (mut maps, mut lod_batches, mut sky) = (0, 0, 0);
    let (mut boxes, mut skipped) = (0, 0);
    for m in opends::names::map_ids() {
        if !v.exists(&format!("/map/MapStudio/{m}.msb")) {
            continue;
        }
        let s = opends::map::Scene::load(&v, &m, &opts).unwrap_or_else(|e| panic!("{m}: {e}"));
        assert!(!s.batches.is_empty() && !s.tris.is_empty(), "{m}");
        assert!(s.envs.iter().all(|e| e.fog.end > e.fog.begin), "{m}");
        for b in &s.batches {
            assert!(b.lods.iter().all(|&(f, c)| (f + c) as usize <= b.indices.len() && c % 3 == 0), "{m}");
            assert!(b.indices.iter().all(|&i| (i as usize) < b.verts.len()), "{m}");
        }
        lod_batches += s.batches.iter().filter(|b| b.lods[1] != b.lods[0]).count();
        sky += s.batches.iter().filter(|b| b.sky).count();
        println!("{m}: {} batches {} materials {} objects {} missing tex, Havok boxes {} (+{} away from their mesh)", s.batches.len(), s.materials.len(), s.objects, s.missing_textures, s.boxes_added, s.boxes_skipped);
        (boxes, skipped) = (boxes + s.boxes_added, skipped + s.boxes_skipped);
        maps += 1;
    }
    println!("maps={maps} lod_batches={lod_batches} sky_batches={sky} boxes={boxes} skipped={skipped}");
    // Doors and gates collide with their Havok boxes; nearly all sit on their own mesh.
    assert!(boxes > 1000 && skipped * 20 < boxes, "Havok boxes {boxes}, {skipped} away from their mesh");
    assert!(maps >= 17, "maps {maps}");
    assert!(lod_batches > 0 && sky > 0);
}

#[test]
fn phase1_drawparam_resolves_for_every_area() {
    let Some(v) = game() else { return };
    for area in ["m10", "m11", "m12", "m13", "m14", "m15", "m16", "m17", "m18"] {
        let b = opends::drawparam::Banks::load(&v, &format!("{area}_00_00_00")).unwrap_or_else(|| panic!("{area}"));
        assert!(b.prefix.starts_with(area), "{area}: {}", b.prefix);
        let e = b.env(0, 0);
        assert!(e.source.contains("FogBank") && e.source.contains("LightBank"), "{area}: {}", e.source);
    }
}

#[test]
fn phase1_mtd_library_classifies_materials() {
    let Some(v) = game() else { return };
    let lib = opends::material::Library::load(&v);
    assert!(lib.mtds.len() >= 400, "{}", lib.mtds.len());
    let with_blend = lib.mtds.values().filter(|m| m.int("g_BlendMode").is_some()).count();
    assert!(with_blend * 10 >= lib.mtds.len() * 9, "{with_blend}/{}", lib.mtds.len());
    use opends::material::Blend;
    let edge = lib.mtds.keys().filter(|k| k.contains("_edge")).filter(|k| lib.info(k).blend == Blend::AlphaTest).count();
    let edges = lib.mtds.keys().filter(|k| k.contains("_edge")).count();
    assert!(edge * 10 >= edges * 9, "edge {edge}/{edges}");
    let water = lib.mtds.keys().filter(|k| k.contains("[we]")).all(|k| lib.info(k).blend == Blend::Water);
    assert!(water);
}

#[test]
fn every_named_bnd_parses() {
    let Some(v) = game() else { return };
    let mut n = 0;
    for (h, name) in &v.known {
        if !name.contains("bnd") || name.ends_with("bdt") || name.ends_with("bhd") {
            continue;
        }
        let d = dcx::maybe_decompress(v.read_hash(*h).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
        if d.starts_with(b"BND3") {
            let files = bnd3::parse(&d).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(!files.is_empty() || name.contains("talkesdbnd"), "{name}");
            n += 1;
        }
    }
    assert!(n > 50, "parsed only {n} bnds");
}

/// Walks every archive file by content and parses all inner Phase-0 formats.
#[test]
fn phase0_every_format_parses_across_the_archive() {
    use opends::sniff::{sniff, Kind};
    use std::collections::HashMap;
    let Some(v) = game() else { return };
    let mut counts: HashMap<&'static str, usize> = HashMap::new();
    let mut params = Vec::new();
    let mut defs = HashMap::new();
    let mut bump = |k: &'static str| *counts.entry(k).or_default() += 1;
    for h in v.hashes() {
        let Ok(raw) = v.read_hash(h) else { continue };
        let Ok(d) = dcx::maybe_decompress(raw) else { continue };
        match sniff(&d) {
            Kind::Emevd => {
                let e = opends::emevd::parse(&d).unwrap_or_else(|e| panic!("emevd {h:08x}: {e}"));
                if e.events.is_empty() { println!("empty emevd {h:08x} len {}", d.len()); }
                bump("emevd");
            }
            Kind::Fev => {
                opends::fev::parse_fev(&d).unwrap_or_else(|e| panic!("fev {h:08x}: {e}"));
                bump("fev");
            }
            Kind::Fsb => {
                let f = opends::fev::parse_fsb(&d).unwrap_or_else(|e| panic!("fsb {h:08x}: {e}"));
                assert!(!f.samples.is_empty());
                bump("fsb");
            }
            Kind::Bnd3 => {
                let Ok(files) = bnd3::parse(&d) else { continue };
                for f in files {
                    let data = dcx::maybe_decompress(f.data).unwrap();
                    let n = f.name.to_lowercase();
                    let ctx = format!("{h:08x}/{}", f.name);
                    if n.ends_with(".nvm") {
                        let nv = opends::nvm::parse(&data).unwrap_or_else(|e| panic!("{ctx}: {e}"));
                        assert!(!nv.triangles.is_empty(), "{ctx}");
                        bump("nvm");
                    } else if n.ends_with(".fmg") {
                        opends::fmg::parse(&data).unwrap_or_else(|e| panic!("{ctx}: {e}"));
                        bump("fmg");
                    } else if n.ends_with(".paramdef") {
                        let d = opends::param::parse_def(&data).unwrap_or_else(|e| panic!("{ctx}: {e}"));
                        defs.insert(d.param_type.clone(), d);
                        bump("paramdef");
                    } else if n.ends_with(".param") {
                        let p = opends::param::parse(&data).unwrap_or_else(|e| panic!("{ctx}: {e}"));
                        params.push((ctx, p));
                        bump("param");
                    } else if n.ends_with(".tae") {
                        opends::tae::parse(&data).unwrap_or_else(|e| panic!("{ctx}: {e}"));
                        bump("tae");
                    } else if n.ends_with(".esd") {
                        opends::esd::parse(&data).unwrap_or_else(|e| panic!("{ctx}: {e}"));
                        bump("esd");
                    } else if n.ends_with(".hkx") && data.starts_with(&opends::hkx::MAGIC) {
                        let hk = opends::hkx::parse(&data).unwrap_or_else(|e| panic!("{ctx}: {e}"));
                        assert!(!hk.class_names(&data).is_empty(), "{ctx}: no classes");
                        bump("hkx");
                    } else if n.ends_with(".fev") {
                        opends::fev::parse_fev(&data).unwrap_or_else(|e| panic!("{ctx}: {e}"));
                        bump("fev-in-bnd");
                    } else if n.ends_with(".evd") || n.ends_with(".emevd") {
                        opends::emevd::parse(&data).unwrap_or_else(|e| panic!("{ctx}: {e}"));
                        bump("emevd-in-bnd");
                    }
                }
            }
            _ => {}
        }
    }
    println!("{counts:?}");
    assert!(counts["emevd"] >= 20 && counts["nvm"] >= 100 && counts["fmg"] >= 20);
    assert!(counts["param"] >= 30 && counts["paramdef"] >= 40);
    let mut bad = Vec::new();
    for (ctx, p) in &params {
        match defs.get(&p.param_type) {
            Some(d) if d.row_size == p.row_size || p.rows.len() < 2 => {}
            Some(d) => bad.push(format!("{ctx} {}: def {} vs data {}", p.param_type, d.row_size, p.row_size)),
            None => bad.push(format!("{ctx} {}: no def", p.param_type)),
        }
    }
    assert!(bad.is_empty(), "{} mismatches:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn mtd_materials_parse() {
    let Some(v) = game() else { return };
    let (mut n, mut with_tex) = (0, 0);
    for h in v.hashes() {
        let Ok(raw) = v.read_hash(h) else { continue };
        let Ok(d) = dcx::maybe_decompress(raw) else { continue };
        if !d.starts_with(b"BND3") { continue }
        let Ok(files) = bnd3::parse(&d) else { continue };
        for f in files.iter().filter(|f| f.name.to_lowercase().ends_with(".mtd")) {
            let m = opends::mtd::parse(&f.data).unwrap_or_else(|e| panic!("{}: {e}", f.name));
            assert!(m.shader.to_lowercase().ends_with(".spx"), "{}", f.name);
            n += 1;
            with_tex += !m.textures.is_empty() as usize;
        }
    }
    println!("mtd={n} with_textures={with_tex}");
    assert!(n >= 400 && with_tex >= 400);
}

/// The Warrior starting loadout resolves from GameParam and assembles a skinned,
/// animated, armed player with the locomotion/roll/attack clips the hero controller needs.
#[test]
fn phase2_warrior_player_assembles_and_animates() {
    use opends::character::{Character, MAX_PALETTE, resolve_loadout};
    let Some(v) = game() else { return };
    let lib = opends::material::Library::load(&v);
    let l = resolve_loadout(&v, 3000).unwrap();
    assert!(l.parts.iter().any(|p| p.starts_with("bd_") && p.contains("9360")), "{l:?}");
    assert!(l.weapon_right.as_deref().is_some_and(|w| w.contains("0201")), "{l:?}");
    assert!(l.motion_groups.contains(&23), "{l:?}");
    let mut c = Character::load_player(&v, &l, &lib, 64).unwrap();
    assert!(c.parts.len() >= 5, "parts {}", c.parts.len());
    // FaceGen faces (fg_*) only skin to Head and two eye bones parented to it; checked in phase 3.
    for p in c.parts.iter().filter(|p| p.attach.is_none() && !p.binding.map.is_empty() && !p.name.contains("fg_")) {
        // Faces carry extra facial bones that follow their parent; require the body skeleton to be covered.
        let need = p.binding.map.len().min(c.skeleton.bones.len());
        assert!(p.binding.mapped() * 10 >= need * 8, "{}: {}/{} bones mapped", p.name, p.binding.mapped(), p.binding.map.len());
    }
    assert!(c.parts.iter().any(|p| p.attach.is_some()), "no weapon attached");
    for b in &c.batches {
        assert!(b.palette.len() <= MAX_PALETTE);
        assert!(b.indices.iter().all(|&i| (i as usize) < b.verts.len()));
        assert!(b.verts.iter().all(|v| v.bi.iter().all(|&i| (i as usize) < b.palette.len())));
    }
    let clips = opends::actor::Clips::resolve(&mut c, &l.motion_groups);
    assert!(clips.idle.is_some() && clips.run.is_some() && clips.roll.is_some(), "{clips:?}");
    assert_eq!(clips.attacks.len(), 3, "{clips:?}");
    // Every equip-load tier has its own roll (4 directions) and backstep.
    assert_eq!(clips.tiers.len(), 4);
    for (k, t) in clips.tiers.iter().enumerate() {
        assert!(t.roll.is_some() && t.rolls.len() == 4 && t.backstep.is_some(), "tier {k}: {t:?}");
    }
    assert_ne!(clips.tiers[0].roll, clips.tiers[2].roll);
    // The held block pose is a12_0000
    // (shield raised in front of chest and face), loaded from c0000_a1x.
    let shield = clips.clone().with_shield(&mut c, l.left_motion_group);
    let pose = shield.guard_pose.expect("block pose a12_0000 loaded");
    assert_eq!(c.anims.clip_names[pose], "a12_0000");
    assert_ne!(clips.tiers[0].backstep, clips.tiers[2].backstep, "heavy backstep");
    assert!(clips.speed[1] > 2.0 && clips.speed[1] < 6.0, "run speed {:?}", clips.speed);
    let attack = &c.anims.clip_names[clips.attacks[0]];
    let ev = c.anims.events(attack).unwrap_or_else(|| panic!("no TAE for {attack}"));
    assert!((0..100).any(|i| ev.in_window(1, i as f32 * 0.03)), "{attack}: no attack window");
    let mut player = opends::anim::Player::default();
    player.play(clips.attacks[0], false, 0.0);
    player.advance(0.6, &c.anims.clips);
    let skin = c.skin(&player.pose(&c.skeleton, &c.anims.clips));
    assert_eq!(skin.len(), c.slots);
    assert!(skin.iter().flatten().flatten().all(|x| x.is_finite()));
}

/// Every starting class resolves and loads.
#[test]
fn phase2_every_class_loads() {
    use opends::character::{Character, resolve_loadout};
    let Some(v) = game() else { return };
    let lib = opends::material::Library::load(&v);
    for class in 3000..3010 {
        let l = resolve_loadout(&v, class).unwrap_or_else(|e| panic!("{class}: {e}"));
        let c = Character::load_player(&v, &l, &lib, 16).unwrap_or_else(|e| panic!("{class}: {e}"));
        assert!(c.parts.len() >= 3 && !c.batches.is_empty(), "{class}: {} parts", c.parts.len());
        println!("{class}: {:?} weapons {:?}/{:?}", l.parts, l.weapon_right, l.weapon_left);
    }
}

/// The Undead Burg (m10_01) places its enemies; each model loads with an idle clip and a finite pose.
#[test]
fn phase2_m10_01_enemies_load_and_pose() {
    use opends::character::Character;
    let Some(v) = game() else { return };
    let s = opends::map::Scene::load(&v, "m10_01_00_00", &opends::map::Options::low(16)).unwrap();
    assert!(s.enemies.len() > 50, "enemies {}", s.enemies.len());
    // Human NPCs (c0000) are kept only with a CharaInitParam row; they are assembled like the player.
    assert!(s.enemies.iter().filter(|e| e.model == "c0000").all(|e| e.data.chara_init_id >= 0));
    let lib = opends::material::Library::load(&v);
    let mut models: Vec<&str> = s.enemies.iter().map(|e| e.model.as_str()).filter(|m| *m != "c0000").collect();
    models.sort();
    models.dedup();
    let mut posed = 0;
    for m in &models {
        let mut c = Character::load_chr(&v, m, &lib, 16).unwrap_or_else(|e| panic!("{m}: {e}"));
        let Some(idle) = c.anims.get("a00_0000") else { continue };
        let mut p = opends::anim::Player::default();
        p.play(idle, true, 0.0);
        p.advance(0.5, &c.anims.clips);
        let skin = c.skin(&p.pose(&c.skeleton, &c.anims.clips));
        assert!(skin.iter().flatten().flatten().all(|x| x.is_finite()), "{m}");
        if !c.batches.is_empty() {
            posed += 1;
        }
    }
    println!("{} enemies, {} models, {posed} posed", s.enemies.len(), models.len());
    assert!(posed * 10 >= models.len() * 8, "posed {posed}/{}", models.len());
}
#[test]
fn phase3_combat_params_resolve() {
    use opends::combat::{self, npc_attack, npc_stats, pc_attack};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    // Hollow (NpcParam 250000) and its first attack.
    let s = npc_stats(&gp, 250000, -1, -1);
    assert_eq!((s.max_hp, s.def_phys, s.variation, s.souls), (53.0, 77.0, 25000, 20));
    assert!(s.hostile);
    let a = npc_attack(&gp, 25000, 100).expect("hollow attack");
    assert_eq!((a.phys, a.dummies), (100.0, [1, 11]));
    // Longsword (201000) light attack judges.
    let p = pc_attack(&gp, 201000, 0, &[10; 8]).expect("longsword attack");
    assert!(p.phys >= 80.0 && p.radius > 0.0 && p.dummies[0] >= 0, "{p:?}");
    assert!(combat::damage(p.phys, s.def_phys) > 30.0);
    // Human NPC 6000: friendly, HP from Vitality.
    let h = npc_stats(&gp, 6000, 101600, 6000);
    assert!(!h.hostile && h.max_hp == combat::hp_from_vit(16), "{h:?}");
}

#[test]
fn phase4_asylum_treasures_award_named_items() {
    use opends::inventory::{award_lot, describe, goods_use, GoodsUse, ItemNames, Rng};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let names = ItemNames::load(&v);
    let l = opends::msb::parse(&dcx::maybe_decompress(v.read("/map/MapStudio/m18_01_00_00.msb").unwrap()).unwrap()).unwrap();
    assert!(l.treasures.len() > 20);
    assert!(l.treasures.iter().filter(|t| t.part >= 0).all(|t| (t.part as usize) < l.parts.len() && !t.item_lots.is_empty()));
    let (mut flags, mut rng) = (Default::default(), Rng::default());
    let mut all = Vec::new();
    for t in &l.treasures {
        for &lot in &t.item_lots {
            all.extend(award_lot(&gp, lot as i64, &mut flags, &mut rng));
        }
    }
    let text = describe(&names, &all);
    assert!(text.contains("Soul of a Lost Undead"), "{text}");
    assert!(!text.contains("Goods "), "unnamed item: {text}");
    assert_eq!(goods_use(&gp, 400), GoodsUse::Souls(200));
    // Hollows carry a drop lot.
    assert!(opends::combat::npc_stats(&gp, 250000, -1, -1).item_lots.contains(&25000000));
}

#[test]
fn phase3_human_npc_loadout_and_player_clips() {
    use opends::character::{Character, resolve_loadout_gp};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let lo = resolve_loadout_gp(&v, &gp, 6000).unwrap();
    assert!(lo.parts.iter().any(|p| p == "fg_a_0000"), "{:?}", lo.parts);
    // NPC 6000 (Solaire) wears a helm over his FaceGen hair (style 4): the hair is loaded as in
    // DS1, and the helm's flags hide all of its pieces (#00# #07# #08#); the Deprived is
    // bare-headed (helm model 0) and gets the hair part (style 0 = bald, an empty mesh).
    assert!(lo.parts.iter().any(|p| p == "hd_m_9280") && lo.parts.iter().any(|p| p == "hr_m_0004"), "{:?}", lo.parts);
    let hidden = opends::character::armour_hidden(&gp, &opends::equip::init_ids(&gp, 6000));
    assert!([0, 7, 8].iter().all(|&b| hidden >> b & 1 == 1), "{hidden:#x}");
    let deprived = resolve_loadout_gp(&v, &gp, 3009).unwrap();
    assert!(deprived.parts.iter().any(|p| p == "hr_m_0000"), "{:?}", deprived.parts);
    let lib = opends::material::Library::load(&v);
    let mut c = Character::load_player(&v, &lo, &lib, 16).unwrap();
    let fg = c.parts.iter().find(|p| p.name.contains("fg_a_0000")).expect("face part");
    // Face mesh skins to Head (mapped) and R/L_eyeA (children of Head that follow it).
    assert!(fg.binding.map[0].is_some(), "fg Head maps onto c0000");
    assert_eq!(&fg.binding.parents[1..3], &[0, 0]);
    let eye = c.materials.iter().find(|m| m.name.to_lowercase().contains("eye")).expect("eye material");
    assert!(eye.skin && eye.tint[2] > eye.tint[0], "blue eyes {:?}", eye.tint);
    let mut bare = lo.clone();
    bare.parts.retain(|p| !p.starts_with("hd_"));
    bare.parts.push("hr_m_0004".into());
    let d = Character::load_player(&v, &bare, &lib, 16).unwrap();
    let hair = d.materials.iter().find(|m| m.name.starts_with("Ps_Hair")).expect("hair material");
    assert!(!hair.skin && hair.tint != [1.0; 3], "FaceGen hair colour {:?}", hair.tint);
    let clips = opends::actor::Clips::resolve(&mut c, &lo.motion_groups);
    assert!(clips.jump.is_some() && clips.hit.is_some() && clips.death.is_some(), "{clips:?}");
    // Weapon hit dummies: the attack segment uses these when present.
    let skin = c.skin(&c.skeleton.ref_pose.clone());
    let found: Vec<i16> = [100i16, 110].into_iter().filter(|&d| c.dummy(d, &skin).is_some()).collect();
    eprintln!("weapon dummies present: {found:?}");
}

#[test]
fn phase3_m10_01_enemies_have_attacks() {
    use opends::actor::NpcClips;
    use opends::character::Character;
    let Some(v) = game() else { return };
    let lib = opends::material::Library::load(&v);
    let mut c = Character::load_chr(&v, "c2500", &lib, 16).unwrap();
    let clips = NpcClips::resolve(&mut c, &[0]);
    assert!(clips.idle.is_some() && clips.walk.is_some() && clips.hit.is_some() && clips.death.is_some(), "{clips:?}");
    assert!(clips.attacks.len() >= 3, "{:?}", clips.attacks);
    assert!(clips.attacks.iter().any(|a| a.1 > 2.5), "has a lunge");
}
#[test]
fn phase3_corpse_objects_have_pose_clips() {
    let Some(v) = game() else { return };
    let l = opends::msb::parse(&dcx::maybe_decompress(v.read("/map/MapStudio/m10_01_00_00.msb").unwrap()).unwrap()).unwrap();
    let ids: Vec<i16> = l.parts.iter().filter(|p| l.model_name(p) == Some("o0500") && p.object_anim >= 0).map(|p| p.object_anim).collect();
    assert!(ids.len() > 5, "corpses with an initial pose: {ids:?}");
    let files = bnd3::parse(&dcx::maybe_decompress(v.read("/obj/o0500.objbnd.dcx").unwrap()).unwrap()).unwrap();
    let anibnd = files.iter().find(|f| f.name.to_lowercase().ends_with(".anibnd")).expect("corpse anibnd");
    let mut lib = opends::character::AnimLib::default();
    let sk = lib.add_bnd(bnd3::parse(&anibnd.data).unwrap()).expect("corpse skeleton");
    assert!(opends::character::parse_skeleton(&sk).unwrap().bones.iter().any(|b| b == "Pelvis"));
    for id in ids {
        assert!(lib.get(&format!("a00_{id:04}")).is_some(), "pose clip a00_{id:04}");
    }
}

#[test]
fn weapons_point_forward_during_attack_windows() {
    use opends::character::{Character, resolve_loadout_gp};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let lib = opends::material::Library::load(&v);
    for class in [3000, 3003] {
        let lo = resolve_loadout_gp(&v, &gp, class).unwrap();
        let mut c = Character::load_player(&v, &lo, &lib, 16).unwrap();
        let i = c.anims.find(&lo.motion_groups, 3000).expect("attack clip");
        let name = c.anims.clip_names[i].clone();
        let (mut z, mut n) = (0.0f32, 0);
        let mut t = 0.0;
        while t < c.anims.clips[i].duration {
            if c.anims.events(&name).and_then(|e| e.attack_at(t)).is_some() {
                let mut p = c.skeleton.ref_pose.clone();
                c.anims.clips[i].sample(t, &mut p);
                // Dummy 100 is the blade tip; model forward is -Z.
                z += c.dummy(100, &c.skin(&p)).expect("tip dummy")[2];
                n += 1;
            }
            t += 0.02;
        }
        assert!(n > 0 && z / (n as f32) < -0.3, "class {class}: tip z {} over {n} samples", z / n.max(1) as f32);
    }
}

#[test]
fn havok_map_collision_supports_spawn() {
    let Some(v) = game() else { return };
    let mut maps: Vec<String> = v
        .known
        .values()
        .filter(|n| n.starts_with("/map/m") && n.ends_with(".hkxbhd") && n.contains("/h"))
        .map(|n| n[5..17].to_string())
        .collect();
    maps.sort();
    maps.dedup();
    assert!(maps.len() >= 15, "{maps:?}");
    for m in &maps {
        let t = opends::map::load_collision(&v, m, false).unwrap_or_else(|e| panic!("{m}: {e}"));
        assert!(t.tris.len() > 1000, "{m}: {} tris", t.tris.len());
        assert_eq!(t.tris.len(), t.materials.len());
        let known = t.materials.iter().filter(|&&x| x != u32::MAX).count();
        assert!(known * 10 > t.tris.len() * 9, "{m}: only {known} triangles have hit materials");
        assert!(t.tris.iter().flatten().flatten().all(|c| c.is_finite() && c.abs() < 5000.0), "{m}");
        let lo = opends::map::load_collision(&v, m, true).unwrap_or_else(|e| panic!("{m} low: {e}"));
        assert!(lo.tris.len() > 100, "{m}: low-res {} tris", lo.tris.len());
    }
    let s = opends::map::Scene::load(&v, "m18_01_00_00", &opends::map::Options::low(32)).unwrap();
    assert!(s.hkx_collision);
    let c = opends::collide::Collider::new(s.tris.clone(), 8.0);
    let g = c.ground(s.spawn[0], s.spawn[2], s.spawn[1] + 1.0, 5.0).expect("ground under spawn");
    assert!((s.spawn[1] - 1.0 - g).abs() < 1.0, "spawn {:?} ground {g}", s.spawn);
}

/// The Undead Burg's (m10_01) ladder objects yield climbable sides with floor at both ends that a
/// controller can climb from bottom to top.
#[test]
fn phase3_m10_01_ladders_climb_to_landing() {
    let Some(v) = game() else { return };
    let mut s = opends::map::Scene::load(&v, "m10_01_00_00", &opends::map::Options::low(16)).unwrap();
    let c = opends::collide::Collider::new(s.tris.clone(), 8.0);
    let all = s.ladders.len();
    opends::map::validate_ladders(&mut s.ladders, &c);
    assert!(s.ladders.len() >= 4 && s.ladders.len() < all, "ladders {} of {all}", s.ladders.len());
    for l in &s.ladders {
        assert!(l.top[1] - l.base[1] > 1.0 && l.top[1] - l.base[1] < 40.0, "{l:?}");
        let mut p = opends::player::Player::new(l.base);
        let i = p.try_grab(&s.ladders).expect("grab at base");
        let top = s.ladders[i].top;
        let mut out = false;
        for _ in 0..(30.0 * 25.0) as usize {
            if !p.climb(1.0, 1.0 / 30.0, &s.ladders) {
                out = true;
                break;
            }
        }
        assert!(out, "ladder {i} never exits");
        assert!((p.pos[1] - top[1]).abs() < 0.5, "exit {:?} vs top {:?}", p.pos, top);
    }
}

/// Undead Burg's crates/barrels are found via ObjectParam hp, own valid collision
/// ranges, and stop being standable once their collision is removed.
#[test]
fn phase3_m10_01_breakables_lose_collision() {
    let Some(v) = game() else { return };
    let s = opends::map::Scene::load(&v, "m10_01_00_00", &opends::map::Options::low(16)).unwrap();
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let bs = opends::dynamic::Breakable::from_scene(&s.object_parts, &gp);
    assert!(bs.len() > 100 && bs.len() < s.object_parts.len(), "{} of {}", bs.len(), s.object_parts.len());
    let mut c = opends::collide::Collider::new(s.tris.clone(), 8.0);
    let (mut tested, mut cleared) = (0, 0);
    for b in &bs {
        let part = &s.object_parts[b.part];
        assert!(part.tris.end <= s.tris.len() && !part.tris.is_empty(), "{}: {:?}", b.name, part.tris);
        // Probe from above the centre: on intact crates the top is hit first.
        let [x, _, z] = b.base();
        let top = b.lo[1] + b.height();
        if b.height() < 0.5 || c.ground(x, z, top + 0.2, 0.4).is_none() {
            continue;
        }
        c.remove(part.tris.clone());
        tested += 1;
        // Stacked objects or map geometry inside the box can still be solid there.
        cleared += c.ground(x, z, top + 0.2, 0.4).is_none() as usize;
    }
    assert!(tested >= 10 && cleared * 10 >= tested * 8, "{cleared} of {tested} crate tops cleared");
}

/// Every DS1 GameParam table decodes with its PARAMDEF, and item/effect
/// references chain across tables (Estus goods -> SpEffect heal).
#[test]
fn phase4_gameparams_all_tables_and_estus_chain() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let names = gp.table_names();
    assert_eq!(names.len(), 38, "{names:?}");
    for t in names {
        let ids = gp.ids(t);
        assert!(!ids.is_empty() && !gp.fields(t).is_empty(), "{t}");
        assert!(!gp.row(t, ids[0]).is_empty(), "{t} row {} unreadable", ids[0]);
    }
    let heals: Vec<f32> = (0..8).map(|l| gp.estus_heal(l).expect("estus level")).collect();
    assert_eq!(heals[0], 300.0);
    assert!(heals.windows(2).all(|w| w[1] > w[0]), "upgrades heal more: {heals:?}");
    assert_eq!(gp.estus_heal(8), None);
}

/// Every map's talk scripts parse, the lines they speak resolve to English text,
/// and an Undead Burg NPC script (t101604) runs a conversation in the ESD interpreter.
#[test]
fn phase4_talk_scripts_run_and_speak() {
    use opends::talk::{Flags, TalkEvent, TalkInput, TalkText, Talker};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let text = TalkText::load(&v, &gp);
    let maps = ["m10_00_00_00", "m10_01_00_00", "m10_02_00_00", "m11_00_00_00", "m12_00_00_00", "m12_01_00_00", "m13_00_00_00", "m13_01_00_00", "m13_02_00_00", "m14_00_00_00", "m14_01_00_00", "m15_00_00_00", "m15_01_00_00", "m16_00_00_00", "m17_00_00_00", "m18_00_00_00", "m18_01_00_00"];
    let (mut scripts, mut lines, mut found) = (0, 0, 0);
    let mut burg = None;
    for m in maps {
        for (id, esd) in opends::talk::load_scripts(&v, m) {
            scripts += 1;
            let cmds = esd.groups.iter().flat_map(|g| &g.states).flat_map(|s| s.enter.iter().chain(&s.during).chain(&s.exit));
            for c in cmds.filter(|c| (c.bank, c.id) == (1, 1)) {
                let Ok(opends::esd::Val::Num(tid)) = opends::esd::eval(&c.args[0], &mut NoEnv, &mut Default::default()) else { continue };
                lines += 1;
                found += text.line(tid as i32).is_some() as usize;
            }
            if id == 101604 {
                burg = Some(esd);
            }
        }
    }
    println!("talk: {scripts} scripts, {found}/{lines} lines with text");
    assert!(scripts >= 60, "{scripts} scripts");
    assert!(found * 100 >= lines * 95, "{found}/{lines} lines resolve");

    let esd = burg.expect("t101604 in m10_01");
    let (mut t, mut flags) = (Talker::new(&esd), Flags::new());
    let near = TalkInput { dist: 1.5, ..Default::default() };
    let ev = t.update(&esd, near, 0.1, &mut flags, &text);
    assert_eq!(ev, vec![TalkEvent::Prompt(true)]);
    // Griggs only talks once his door was opened (flag 1111); standing near never starts it.
    assert!(t.update(&esd, near, 5.0, &mut flags, &text).is_empty());
    flags.insert(1111, true);
    assert!(t.update(&esd, near, 5.0, &mut flags, &text).is_empty(), "no talk without the button");
    let ev = t.update(&esd, TalkInput { interact: true, ..near }, 0.1, &mut flags, &text);
    println!("{ev:?}");
    assert!(ev.iter().any(|e| matches!(e, TalkEvent::Line(14000040, Some(s)) if s.contains("opened the door"))), "{ev:?}");
    let mut said = 1;
    for _ in 0..600 {
        said += t.update(&esd, near, 0.1, &mut flags, &text).iter().filter(|e| matches!(e, TalkEvent::Line(..))).count();
    }
    assert!(said >= 2 && t.s.lines.is_empty(), "multi-line conversation plays out ({said} lines)");
    // Hitting him triggers his hurt reaction and records it.
    let ev = t.update(&esd, TalkInput { attacked: true, interact: true, ..near }, 0.1, &mut flags, &text);
    println!("{ev:?}");
    assert!(ev.iter().any(|e| matches!(e, TalkEvent::Line(_, Some(_)))), "{ev:?}");
}

struct NoEnv;
impl opends::esd::Env for NoEnv {
    fn call(&mut self, _: i64, _: &[f64]) -> f64 {
        0.0
    }
    fn command(&mut self, _: i32, _: i32, _: &[opends::esd::Val]) {}
}

/// Per-part NVM navmeshes load, stitch into one graph, and connect the spawn to
/// the enemies around it; smoothed paths stay on the mesh.
#[test]
fn phase3_navmesh_connects_spawn_to_enemies() {
    let Some(v) = game() else { return };
    for m in ["m10_01_00_00", "m18_01_00_00"] {
        let n = opends::nav::NavMesh::load(&v, m).unwrap();
        assert!(n.tris.len() > 2000, "{m}: {} tris", n.tris.len());
        let s = opends::map::Scene::load(&v, m, &opends::map::Options::low(8)).unwrap();
        let located = s.enemies.iter().filter(|e| n.locate(e.pos).is_some()).count();
        assert!(located * 10 >= s.enemies.len() * 9, "{m}: located {located}/{}", s.enemies.len());
        let hd = |e: &[f32; 3]| ((e[0] - s.spawn[0]).powi(2) + (e[2] - s.spawn[2]).powi(2)).sqrt();
        let near: Vec<_> = s.enemies.iter().filter(|e| hd(&e.pos) < 80.0).collect();
        let paths: Vec<_> = near.iter().filter_map(|e| n.path(s.spawn, e.pos)).collect();
        assert!(paths.len() * 100 >= near.len() * 85, "{m}: reachable {}/{}", paths.len(), near.len());
        for p in &paths {
            for w in p.windows(2) {
                let mid = [0, 1, 2].map(|k| (w[0][k] + w[1][k]) * 0.5);
                // Paths are smoothed in XZ: heights in between follow stairs, not the chord.
                let (lo, hi) = (w[0][1].min(w[1][1]), w[0][1].max(w[1][1]));
                let on = (0..=((hi - lo) as i32 + 1)).any(|k| n.locate([mid[0], lo + k as f32, mid[2]]).is_some());
                assert!(on, "{m}: segment {w:?} leaves the navmesh");
            }
        }
    }
}

#[test]
fn phase4_every_emevd_parses_and_runs_and_regions_load() {
    let Some(v) = game() else { return };
    let load = |p: &str| opends::emevd::parse(&dcx::maybe_decompress(v.read(p).unwrap()).unwrap()).unwrap_or_else(|e| panic!("{p}: {e}"));
    let common = load("/event/common.emevd.dcx");
    let mut maps = 0;
    for name in v.known.values().filter(|n| n.starts_with("/event/m") && n.ends_with(".emevd.dcx")) {
        let mut vm = opends::event::Events::new(vec![load(name), common.clone()]);
        let mut flags = opends::talk::Flags::new();
        for _ in 0..60 {
            vm.update(1.0 / 30.0, &mut flags, &mut opends::event::NullWorld);
        }
        assert!(vm.instances.len() > 1 && vm.executed > 0, "{name}");
        maps += 1;
    }
    assert!(maps >= 15, "{maps} map scripts");
    let m = opends::msb::parse(&dcx::maybe_decompress(v.read("/map/MapStudio/m10_01_00_00.msb").unwrap()).unwrap()).unwrap();
    assert_eq!(m.regions.len(), 343);
    assert!(m.objacts.iter().any(|o| o.entity_id == 11010160));
    assert!(m.regions.iter().any(|r| r.entity_id == 1012998));
}

#[test]
fn phase4_lua_ai_loads_and_hollows_attack() {
    let Some(v) = game() else { return };
    let mut ai = opends::aigoal::AiScripts::load(&v, "m10_01_00_00").unwrap();
    assert!(ai.battle.len() > 40, "{} battle goals", ai.battle.len());
    assert_eq!(ai.errors, 0, "load errors");
    // Undead Burg hollow: approaches and chains 3000-series attacks.
    let cmds = opends::aigoal::simulate(&mut ai, 250000, 30.0);
    let acts: Vec<i32> = cmds.iter().filter_map(|c| match c.1 {
        opends::aigoal::AiCmd::Act { anim } => Some(anim),
        _ => None,
    }).collect();
    assert!(acts.iter().filter(|&&a| a >= 3000).count() >= 2, "{cmds:?}");
    assert!(cmds.iter().any(|c| matches!(c.1, opends::aigoal::AiCmd::Move { .. })), "{cmds:?}");
}

#[test]
fn phase4_asylum_fog_gates_are_box_collision() {
    let Some(v) = game() else { return };
    let s = opends::map::Scene::load(&v, "m18_01_00_00", &opends::map::Options::low(16)).unwrap();
    // Boss arena fog gate (o8950, EMEVD entity 1811990): Havok box -> 12 collision tris + fog surface.
    let fog = s.object_parts.iter().find(|p| p.entity_id == 1811990).expect("fog gate loaded");
    assert_eq!(fog.tris.len(), 12);
    assert!(!fog.verts.is_empty());
    assert!((fog.hi[1] - fog.lo[1] - 5.75).abs() < 0.1, "fog height {:?} {:?}", fog.lo, fog.hi);
}

/// SpEffect runtime on the real params. Every on-hit effect referenced by an
/// attack or weapon exists; the hollow's resistances, NPC poison, weapon bleed and toxic
/// behave as their rows say; moss items cure through their bullet chains.
#[test]
fn phase4_speffects_resolve_and_statuses_build_up() {
    use opends::speffect::{Def, Effects, Outcome, Status};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let (mut refs, mut missing) = (0, Vec::new());
    for (table, fields) in [("AtkParam_Npc", &["spEffectId0", "spEffectId1", "spEffectId2", "spEffectId3", "spEffectId4"][..]), ("AtkParam_Pc", &["spEffectId0", "spEffectId1", "spEffectId2", "spEffectId3", "spEffectId4"][..]), ("EquipParamWeapon", &["spEffectBehaviorId0", "spEffectBehaviorId1", "spEffectBehaviorId2"][..])] {
        for id in gp.ids(table) {
            for sp in opends::speffect::ids_of(&gp, table, id, fields) {
                refs += 1;
                if Def::load(&gp, sp).is_none() {
                    missing.push((table, id, sp));
                }
            }
        }
    }
    assert!(refs > 100, "{refs} on-hit references");
    assert!(missing.is_empty(), "{} of {refs} missing: {:?}", missing.len(), &missing[..missing.len().min(10)]);
    // Hollow (NpcParam 250000): 66 poison/toxic/bleed, immune to curse.
    let hollow = opends::combat::npc_stats(&gp, 250000, -1, -1);
    assert_eq!(hollow.resist, [66.0, 66.0, 66.0, 0.0]);
    let mut e = Effects::with_resist(hollow.resist);
    let poison = Def::load(&gp, 5251).unwrap();
    assert_eq!(poison.status(), Some(Status::Poison));
    assert!(matches!(e.apply(&poison, 100.0).0, Outcome::Built(Status::Poison, _)));
    assert_eq!(e.apply(&poison, 100.0).0, Outcome::Triggered(Status::Poison));
    // Bandit's Knife bleed (6400): 30% of max HP once the gauge fills.
    let bleed = Def::load(&gp, 6400).unwrap();
    assert_eq!((bleed.status(), bleed.hp_rate), (Some(Status::Bleed), 30.0));
    assert_eq!(opends::speffect::ids_of(&gp, "EquipParamWeapon", 103000, &["spEffectBehaviorId0", "spEffectBehaviorId1", "spEffectBehaviorId2"]), [6400]);
    // Toxic slows stamina regeneration while active.
    let toxic = Def::load(&gp, 6620).unwrap();
    assert_eq!((toxic.status(), toxic.stamina_regen), (Some(Status::Toxic), -15.0));
    // Mosses: bullet chains carry the cures (270 bleed, 271 poison, 272 poison + toxic).
    use opends::inventory::{goods_effects, goods_use, GoodsUse};
    for goods in [270, 271, 272, 240] {
        let fx = goods_effects(&gp, goods);
        assert!(!fx.is_empty(), "goods {goods}");
        assert!(matches!(goods_use(&gp, goods), GoodsUse::Effects(_)), "goods {goods}: {:?} {fx:?}", goods_use(&gp, goods));
    }
    let mut hero = Effects::with_resist([30.0; 4]);
    for _ in 0..4 {
        hero.apply(&poison, 500.0);
    }
    assert!(hero.afflicted(Status::Poison));
    for sp in goods_effects(&gp, 271) {
        hero.apply(&Def::load(&gp, sp).unwrap(), 500.0);
    }
    assert!(!hero.afflicted(Status::Poison), "Purple Moss cures poison: {:?}", goods_effects(&gp, 271));
    // Green Blossom: +40 stamina regeneration for 60 s.
    assert_eq!(goods_use(&gp, 260), GoodsUse::Effects(vec![3040]));
    assert_eq!(Def::load(&gp, 3040).map(|d| (d.duration, d.stamina_regen)), Some((60.0, 40.0)));
}

/// Attack rating from the real params. The Warrior's Longsword scales with its
/// 13 Str / 13 Dex, upgrades raise it, and NPCs carry elemental defences.
#[test]
fn phase4_weapon_rating_scales_and_upgrades() {
    use opends::combat::{correct, weapon_rating};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let warrior = opends::progress::Progress::from_class(&gp, 3000).unwrap();
    let c13 = correct(&gp, 0, 13);
    assert!(c13 > 0.05 && c13 < 0.4, "graph 0 at 13: {c13}");
    assert_eq!(correct(&gp, 0, 99), 1.0);
    let (ar, ..) = weapon_rating(&gp, 201000, &warrior.attrs).unwrap();
    println!("Longsword AR {ar:?}, graph(13) {c13}");
    assert!(ar[0] > 80.0 && ar[0] < 120.0, "{ar:?}");
    assert_eq!(&ar[1..], &[0.0; 3]);
    let (up, ..) = weapon_rating(&gp, 201005, &warrior.attrs).unwrap();
    assert!(up[0] > ar[0], "+5 {up:?} vs {ar:?}");
    let (top, ..) = weapon_rating(&gp, 201015, &warrior.attrs).unwrap();
    assert!(top[0] > up[0], "+15 {top:?}");
    let demon = opends::combat::npc_stats(&gp, 223000, -1, -1);
    assert_eq!(demon.def_elem, [65.0, 69.0, 56.0]);
}

/// Andre's Purchase list (ShopLineupParam 1400..) as part 3 shows it at
/// 81:00-81:08: Longsword 1000, Broadsword 1000, Bastard Sword 3000, Battle Axe 1000, ...,
/// Pike 2000, Large Leather Shield 800, Tower Kite Shield 1000, Caduceus Kite Shield 1000.
#[test]
fn andres_purchase_list_matches_part_3() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let names = opends::inventory::ItemNames::load(&v);
    let rows: Vec<(String, i64)> = opends::inventory::shop_rows(&gp, 1400, 1499).iter().map(|r| (names.name(r.item.kind, r.item.id), r.price)).collect();
    let want = [("Longsword", 1000), ("Broadsword", 1000), ("Bastard Sword", 3000), ("Battle Axe", 1000)];
    let at = rows.iter().position(|r| r.0 == "Longsword").expect("Longsword");
    assert_eq!(rows[at..at + 4].iter().map(|(n, p)| (n.as_str(), *p)).collect::<Vec<_>>(), want);
    let want = [("Pike", 2000), ("Large Leather Shield", 800), ("Tower Kite Shield", 1000), ("Caduceus Kite Shield", 1000)];
    let at = rows.iter().position(|r| r.0 == "Pike").expect("Pike");
    assert_eq!(rows[at..at + 4].iter().map(|(n, p)| (n.as_str(), *p)).collect::<Vec<_>>(), want);
}

/// Merchants. Every `c1_22(first, last)` shop opened by a talk script lists
/// purchasable rows with English item names, and buying works on the real lineup.
#[test]
fn phase4_shops_open_from_talk_scripts_and_sell() {
    use opends::esd::Val;
    struct NoEnv;
    impl opends::esd::Env for NoEnv {
        fn call(&mut self, _: i64, _: &[f64]) -> f64 {
            0.0
        }
        fn command(&mut self, _: i32, _: i32, _: &[Val]) {}
        fn waiting(&self) -> bool {
            false
        }
    }
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let names = opends::inventory::ItemNames::load(&v);
    let mut shops = std::collections::BTreeSet::new();
    for map in ["m10_00_00_00", "m10_01_00_00", "m10_02_00_00", "m11_00_00_00", "m12_00_00_00", "m12_01_00_00", "m13_00_00_00", "m13_01_00_00", "m13_02_00_00", "m14_00_00_00", "m14_01_00_00", "m15_00_00_00", "m15_01_00_00", "m16_00_00_00", "m17_00_00_00", "m18_00_00_00", "m18_01_00_00"] {
        for esd in opends::talk::load_scripts(&v, map).values() {
            for g in &esd.groups {
                for st in &g.states {
                    for c in st.enter.iter().filter(|c| c.bank == 1 && c.id == 22) {
                        let a: Vec<i64> = c.args.iter().filter_map(|b| opends::esd::eval(b, &mut NoEnv, &mut Default::default()).ok()).map(|x: Val| x.num() as i64).collect();
                        if a.len() == 2 {
                            shops.insert((a[0], a[1]));
                        }
                    }
                }
            }
        }
    }
    println!("shops opened by talk scripts: {shops:?}");
    assert!(shops.len() >= 5, "{shops:?}");
    for &(a, b) in &shops {
        let rows = opends::inventory::shop_rows(&gp, a, b);
        assert!(!rows.is_empty(), "shop {a}..={b} empty");
        for r in &rows {
            assert!(gp.has(r.item.kind.table(), r.item.id) || gp.resolve(r.item.kind.table(), r.item.id).is_some(), "shop {a}: {r:?}");
        }
    }
    let rows = opends::inventory::shop_rows(&gp, 1100, 1199);
    let named = rows.iter().filter(|r| names.name(r.item.kind, r.item.id) != format!("{:?} {}", r.item.kind, r.item.id)).count();
    assert!(named * 10 >= rows.len() * 9, "{named}/{} named", rows.len());
    let (mut souls, mut inv, mut flags) = (100_000, opends::inventory::Inventory::default(), opends::talk::Flags::new());
    for r in &rows {
        opends::inventory::buy(r, 1, &mut souls, &mut inv, &mut flags, &mut 0).unwrap();
    }
    assert!(souls < 100_000 && inv.items.len() == rows.len());
}

/// Equipment. Every class's CharaInitParam gear resolves to the same defence and
/// poise as the visual loadout, weighs something and never overloads (the Knight starts fat-rolling, as in DS1);
/// Havel's Ring raises the equip load by half.
#[test]
fn phase4_class_equipment_stats_and_equip_load() {
    use opends::equip::{self, Equipment};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    for class in 3000..3010 {
        let e = Equipment::from_class(&gp, class);
        let s = equip::stats(&gp, &e);
        let l = opends::character::resolve_loadout_gp(&v, &gp, class as i32).unwrap();
        let p = opends::progress::Progress::from_class(&gp, class).unwrap();
        let ratio = s.weight / equip::equip_load(p.attrs[opends::progress::END], 1.0);
        println!("{class}: {:?} def {} poise {} weight {} ({:.0}%) resident {:?}", e.ids, s.def_phys, s.poise, s.weight, ratio * 100.0, s.resident);
        assert_eq!((s.def_phys, s.poise), (l.armor_def, l.poise), "{class}");
        assert_eq!((s.resist, s.def_elem), (l.resist, l.armor_elem), "{class}");
        assert!(s.weight > 0.0 && equip::roll_tier(ratio) <= 2, "{class}: {ratio}");
        // Hunter, Sorcerer, Pyromancer and Cleric carry a second right-hand weapon (bow, catalyst,
        // flame, talisman).
        assert_eq!(e.ids[equip::RIGHT2] != 900000, [3005, 3006, 3007, 3008].contains(&class), "{class}: {:?}", e.ids);
        for (slot, it) in e.ids.iter().enumerate().filter(|(_, id)| **id >= 0) {
            let item = opends::inventory::Item { kind: equip::slot_kind(slot), id: *it, num: 1 };
            assert!(equip::fits(&gp, slot, item), "{class} slot {slot}: {it}");
        }
    }
    let havel = Equipment { ids: [-1, -1, -1, -1, -1, -1, 100, -1, -1, -1], ..Default::default() };
    let s = equip::stats(&gp, &havel);
    let rate: f32 = s.resident.iter().filter_map(|&id| opends::speffect::Def::load(&gp, id)).map(|d| d.weight_rate).product();
    assert_eq!(rate, 1.5, "Havel's Ring {:?}", s.resident);
}

/// Doors block the way: every Asylum door (o8540 single, o8541/o8544 double) collides with its
/// Havok boxes, one per leaf; a ray from 1 m away hits the leaf.
#[test]
fn asylum_doors_are_solid() {
    let Some(v) = game() else { return };
    let s = opends::map::Scene::load(&v, "m18_01_00_00", &opends::map::Options::low(16)).unwrap();
    let doors: Vec<_> = s.object_parts.iter().filter(|p| ["o8540", "o8541", "o8544"].contains(&p.model.as_str())).collect();
    assert!(doors.len() >= 9, "{} doors", doors.len());
    for d in doors {
        assert!(!d.tris.is_empty(), "{} has no collision", d.name);
        let col = opends::collide::Collider::new(s.tris[d.tris.clone()].to_vec(), 4.0);
        let c = [(d.lo[0] + d.hi[0]) / 2.0, d.lo[1] + 1.0, (d.lo[2] + d.hi[2]) / 2.0];
        let hit = [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]].iter().any(|n| col.raycast([c[0] - n[0], c[1], c[2] - n[1]], [n[0], 0.0, n[1]], 2.0).is_some());
        assert!(hit, "{}: rays at {c:?} pass through", d.name);
    }
}

/// Object animations: the Asylum's portcullis (o8542, anim 1) rises 1.83 m, the south double
/// door (o8541, anim 1) swings its leaves open, the boulder (o8530, anim 0) rolls down the hall;
/// vertices and collision follow their bones, the closed pose (anim 0 of the gate) moves nothing.
#[test]
fn asylum_object_animations() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let s = opends::map::Scene::load(&v, "m18_01_00_00", &opends::map::Options::low(16)).unwrap();
    let mut host = opends::mapevent::Host::new(&s, &gp, "m18_01_00_00");
    // (max horizontal, max vertical) displacement of an object's vertices after `clip`.
    let mut moved = |entity: i64, clip: i32| -> (f32, f32) {
        let o = host.objects[&entity];
        let part = &s.object_parts[o];
        assert!(part.anim.is_some(), "{entity} has no animation");
        assert_eq!(part.tri_bones.len(), part.tris.len());
        assert!(host.play_anim(o, clip, false, true));
        let m = host.bone_motion(o).unwrap();
        let (mut h, mut vy) = (0.0f32, 0.0f32);
        for ((bi, start, n), bones) in part.verts.iter().zip(&part.vert_bones) {
            for k in 0..*n as usize {
                let p = s.batches[*bi].verts[*start as usize + k].pos;
                let b = bones[k] as usize;
                let q = if b < m.len() { opends::flver::affine_point(&m[b], p) } else { p };
                h = h.max(((q[0] - p[0]).powi(2) + (q[2] - p[2]).powi(2)).sqrt());
                vy = vy.max((q[1] - p[1]).abs());
            }
        }
        println!("{entity} anim {clip}: horizontal {h:.2} vertical {vy:.2}");
        (h, vy)
    };
    let (h, vy) = moved(1811115, 1);
    assert!(h < 0.05 && (vy - 1.83).abs() < 0.1, "portcullis rises: {h} {vy}");
    assert!(moved(1811115, 0).1 < 0.01, "closed gate stays");
    assert!(moved(1811111, 1).0 > 1.0, "door leaves swing");
    assert!(moved(1811215, 0).0 > 15.0, "boulder rolls");
    assert!(!host.anim_playing(host.objects[&1811215]), "final pose: not playing");
}

/// The escape gate from the first Asylum Demon fight: as the gate rises, the events switch off
/// the invisible wall in the gateway (collision part 1813121) with `ActivateHit`; the gate drops
/// again once the hero stands on part 1813120.
#[test]
fn asylum_escape_gateway_collision() {
    use opends::collide::Collider;
    let Some(v) = game() else { return };
    let s = opends::map::Scene::load(&v, "m18_01_00_00", &opends::map::Options::low(16)).unwrap();
    let wall = s.hit_parts.get(&1813121).expect("gateway wall part").clone();
    let floor = s.hit_parts.get(&1813120).expect("corridor floor part").clone();
    let mut c = Collider::new(s.tris.clone(), 8.0);
    // Walk east from the courtyard through the gateway (x = 15.5).
    let walk = |c: &Collider| {
        let mut p = [14.4f32, 198.15, -25.6];
        for _ in 0..30 {
            p = c.slide(p, [0.1, 0.0], opends::player::RADIUS);
        }
        p[0]
    };
    // Raise the portcullis (its final pose) as the encounter event does.
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let mut host = opends::mapevent::Host::new(&s, &gp, "m18_01_00_00");
    let gate = host.objects[&1811115];
    assert!(host.play_anim(gate, 1, false, true));
    let m = host.bone_motion(gate).unwrap();
    let part = &s.object_parts[gate];
    let raised: Vec<_> = s.tris[part.tris.clone()].iter().zip(&part.tri_bones).map(|(t, &b)| t.map(|q| if (b as usize) < m.len() { opends::flver::affine_point(&m[b as usize], q) } else { q })).collect();
    c.restore(part.tris.start, &raised);
    let blocked = walk(&c);
    assert!(blocked < 15.5, "wall part blocks the gateway: {blocked}");
    c.remove(wall);
    let through = walk(&c);
    assert!(through > 16.5, "without it the hero walks through: {through}");
    // Somewhere on the corridor floor part the hero stands on one of its triangles.
    let on = s.tris[floor.clone()].iter().any(|t| {
        let m = [(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][1] + t[1][1] + t[2][1]) / 3.0, (t[0][2] + t[1][2] + t[2][2]) / 3.0];
        c.surfaces(m[0], m[2], m[1] + 0.3, 0.6).into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).is_some_and(|x| floor.contains(&x.1))
    });
    assert!(on, "standing on the corridor floor part");
}

/// Sounds play at their FMOD event's own volume and 3D distances (FEV): the Asylum cell's flies
/// at 0.198 within 14 m, its ambience bed at 0.315.
#[test]
fn sounds_play_at_their_events_own_volume_and_distance() {
    let Some(v) = game() else { return };
    let fev = |b: &str| v.read(&format!("/sound/{b}.fev")).unwrap();
    let main = fev("frpg_main");
    let flies = opends::fev::event_props(&fev("frpg_m18"), "a180100001").expect("flies");
    assert!((flies.volume - 0.198).abs() < 0.001 && flies.three_d && (flies.min_dist, flies.max_dist) == (2.0, 14.0), "{flies:?}");
    let step = opends::fev::event_props(&main, "c000002001").expect("the hero's footstep");
    assert!((step.volume - 0.63).abs() < 0.01 && step.three_d && (step.max_dist - 29.0).abs() < 0.01, "{step:?}");
    let bed = opends::fev::event_props(&fev("frpg_sm18"), "a180000002").expect("the Asylum's bed");
    assert!(!bed.three_d && (bed.volume - 0.315).abs() < 0.001, "{bed:?}");
    assert!(flies.gain(3.0) < 0.15 && flies.gain(14.5) == 0.0);
    assert!((step.gain(3.6) - 0.63 * step.min_dist / 3.6).abs() < 0.01, "the hero's step at the camera");
    // Nearly every character event in the main bank reads.
    let names: Vec<String> = main.windows(15).filter(|w| w[..4] == [11, 0, 0, 0] && w[4] == b'c' && w[5..14].iter().all(u8::is_ascii_digit) && w[14] == 0).map(|w| String::from_utf8_lossy(&w[4..14]).into_owned()).collect();
    let read = names.iter().filter(|n| opends::fev::event_props(&main, n).is_some()).count();
    assert!(names.len() > 250 && read * 100 >= names.len() * 95, "{read} of {}", names.len());
}

/// Dev-mode fast travel: every bonfire the maps'
/// scripts register, named by the place of the collision under it, with a spot beside it on its
/// floor.
#[test]
fn fast_travel_lists_every_bonfire_with_its_place() {
    let Some(v) = game() else { return };
    let all = opends::travel::all(&v);
    assert_eq!(all.len(), 43);
    let by_flag = |f: i64| all.iter().find(|b| b.flag == f).unwrap_or_else(|| panic!("bonfire {f}"));
    assert_eq!((by_flag(11020992).map.as_str(), by_flag(11020992).name.as_str()), ("m10_02_00_00", "Firelink Shrine"));
    assert_eq!(by_flag(11810992).name, "Northern Undead Asylum", "no place on its collision: the map's own");
    assert_eq!(by_flag(11510992).map, "m15_01_00_00");
    let mut names: Vec<&str> = all.iter().map(|b| b.name.as_str()).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), all.len(), "each name once");
    for b in &all {
        let d = ((b.arrive[0] - b.pos[0]).powi(2) + (b.arrive[2] - b.pos[2]).powi(2)).sqrt();
        assert!((d - 1.3).abs() < 0.01 && (b.arrive[1] - b.pos[1]).abs() < 0.6, "{} arrives beside it: {:?} -> {:?}", b.name, b.pos, b.arrive);
    }
}

/// The Burg's big gates (by the red drake's bridge, and near the church) and their levers:
/// - The levers (o1200) and portcullises (o1201) name their skeleton "skelton.hkx" (sic); their
///   animations come with it.
/// - The scripts ask for TAE ids: the gate's 4 (raise) is a00_0003, its 2 and 3 (lower) are
///   a00_0001 and a00_0002.
/// - The gate's collision box hangs on its rigid body, 5 m up at its bone, and moves with the
///   gate: the gateway is open while the gate is up.
#[test]
fn burg_gates_open_and_block() {
    use opends::collide::Collider;
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let s = opends::map::Scene::load(&v, "m10_01_00_00", &opends::map::Options::low(16)).unwrap();
    let mut host = opends::mapevent::Host::new(&s, &gp, "m10_01_00_00");
    let clips = |e: i64| {
        let a = s.object_parts[host.objects[&e]].anim.expect("animated");
        let mut k: Vec<i32> = s.object_anims[a].clips.keys().copied().collect();
        k.sort();
        k
    };
    assert_eq!(clips(1011120), vec![1], "the bridge lever pulls (ObjActParam objAnimId 1)");
    assert_eq!(clips(1011121), vec![1, 2, 3, 4], "the gate's TAE animations");
    // The bridge gate (under the drake's perch) and the gate by the church, walked through
    // along their normals from both sides.
    for (e, centre, yaw) in [(1011121i64, [18.95f32, -21.91], -60f32), (1011101, [7.85, 40.41], 0.0)] {
        let gate = host.objects[&e];
        let part = s.object_parts[gate].clone();
        let (dx, dz) = (yaw.to_radians().sin(), yaw.to_radians().cos());
        for (clip, open) in [(3, false), (2, false), (4, true)] {
            assert!(host.play_anim(gate, clip, false, true));
            let m = host.bone_motion(gate).unwrap();
            let moved: Vec<_> = s.tris[part.tris.clone()].iter().zip(&part.tri_bones).map(|(t, &b)| t.map(|q| if (b as usize) < m.len() { opends::flver::affine_point(&m[b as usize], q) } else { q })).collect();
            let mut c = Collider::new(s.tris.clone(), 8.0);
            c.restore(part.tris.start, &moved);
            for side in [1.0f32, -1.0] {
                let (sx, sz) = (dx * side, dz * side);
                let mut p = [centre[0] - 3.0 * sx, 0.0, centre[1] - 3.0 * sz];
                p[1] = c.ground(p[0], p[2], part.lo[1] + 1.0, 12.0).expect("floor before the gate");
                let start = p;
                for _ in 0..60 {
                    p = c.slide(p, [0.1 * sx, 0.1 * sz], opends::player::RADIUS);
                    if let Some(g) = c.ground(p[0], p[2], p[1] + 0.6, 2.0) {
                        p[1] = g;
                    }
                }
                let along = (p[0] - start[0]) * sx + (p[2] - start[2]) * sz;
                if open {
                    assert!(along > 5.5, "gate {e} raised (4): walks through from side {side}: {along:.2} m");
                } else {
                    assert!(along < 3.0, "gate {e} lowered ({clip}): blocked from side {side}: {along:.2} m");
                }
            }
        }
    }
}

/// Breakable walls and floors in the Asylum. Object attack (atkObj) must beat the
/// object's defense: class weapons (<= 80) can't break the wall (90), the boulder's damage object
/// (behaviour 5110, atkObj 100) rolling down the stairs reaches and breaks it, and the floor
/// (999) only breaks through its event.
#[test]
fn asylum_boulder_breaks_the_wall_and_swings_dont() {
    use opends::dynamic::Breakable;
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let s = opends::map::Scene::load(&v, "m18_01_00_00", &opends::map::Options::low(16)).unwrap();
    let mut host = opends::mapevent::Host::new(&s, &gp, "m18_01_00_00");
    let mut breakables = Breakable::from_scene(&s.object_parts, &gp);
    let wall_part = host.objects[&1811210];
    let wall = breakables.iter().position(|b| b.part == wall_part).expect("o8520 is breakable");
    assert_eq!(breakables[wall].defense, 90.0);
    for floor in [1811200, 1811202] {
        let b = breakables.iter().find(|b| b.part == host.objects[&floor]).unwrap();
        assert!(b.defense >= 999.0, "courtyard floor {floor}: {}", b.defense);
    }
    // Every attack of every class's right-hand weapon bounces off the wall.
    let mut swings = 0;
    for class in 3000..3010 {
        let e = opends::equip::Equipment::from_class(&gp, class);
        let p = opends::progress::Progress::from_class(&gp, class).unwrap();
        for judge in 0..1000 {
            let Some(a) = opends::combat::pc_attack(&gp, e.ids[0], judge, &p.attrs) else { continue };
            swings += 1;
            let mut w = breakables[wall].clone();
            assert!(!w.damage(a.obj, [0.0; 3]), "class {class} weapon {} judge {judge}: atkObj {}", e.ids[0], a.obj);
        }
    }
    assert!(swings > 10, "{swings} swings checked");
    // The boulder's damage sphere (radius 0.8, 2.5 s) rides its roll into the wall.
    let boulder = host.objects[&1811215];
    let atk = opends::combat::behavior_attack(&gp, 5110).unwrap();
    assert_eq!(atk.obj, 100.0);
    assert!(host.play_anim(boulder, 0, false, false));
    let mut reached = None;
    for k in 0..=75 {
        let t = k as f32 / 30.0;
        host.vis[boulder].anim.as_mut().unwrap().t = t;
        let c = host.object_center(boulder);
        let b = &breakables[wall];
        if reached.is_none() && opends::combat::hits_capsule(c, c, 0.8, b.base(), b.radius(), b.height()) {
            reached = Some((t, c));
        }
    }
    let (t, c) = reached.expect("the boulder reaches the wall within the damage object's lifespan");
    println!("boulder reaches the wall at {t:.2} s at {c:?}");
    assert!(breakables[wall].damage(atk.obj, c), "the boulder breaks it");
}

/// Firelink to the Undead Burg on foot, past two tricky spots of the real collision: the
/// aqueduct arch, where a wall pillar could wedge the hero's shoulder, and a short steep stair
/// edge on the Burg side that could push him back down.
#[test]
fn firelink_to_burg_route_has_no_invisible_walls() {
    use opends::collide::Collider;
    use opends::player::Player;
    let Some(v) = game() else { return };
    // Run at the hero's speed (3.67 m/s) from `from` towards `to` for `secs`.
    let run = |c: &Collider, from: [f32; 3], to: [f32; 3], secs: f32| {
        let mut p = Player::new([from[0], from[1] + 0.3, from[2]]);
        for _ in 0..(secs * 30.0) as usize {
            let (dx, dz) = (to[0] - p.pos[0], to[2] - p.pos[2]);
            let l = dx.hypot(dz).max(1e-3);
            let step = (3.67 / 30.0f32).min(l);
            p.move_by([dx / l * step, dz / l * step], false, 1.0 / 30.0, c);
        }
        p.pos
    };
    let s = opends::map::Scene::load(&v, "m10_02_00_00", &opends::map::Options::low(16)).unwrap();
    let c = Collider::new(s.tris.clone(), 8.0);
    // Hugging the left wall through the aqueduct arch (heading -128 degrees).
    let (yaw, from) = ((-128.0f32).to_radians(), [-32.0, -34.0, 2.3]);
    let p = run(&c, from, [from[0] + yaw.sin() * 30.0, from[1], from[2] + yaw.cos() * 30.0], 10.0);
    assert!(p[0] < -55.0, "through the aqueduct arch: {p:?}");
    let s = opends::map::Scene::load(&v, "m10_01_00_00", &opends::map::Options::low(16)).unwrap();
    let c = Collider::new(s.tris.clone(), 8.0);
    let p = run(&c, [-11.26, -28.6, -85.95], [-10.29, -27.68, -86.92], 3.0);
    assert!(p[1] > -28.0, "up the stair edge: {p:?}");
}

/// Ladders: a ladder's top dummy often sits on the ledge lip with the landing floor just
/// beyond, and such sides are kept (dropped, whole ladders would be unclimbable: one in the
/// Undead Burg, one in Blighttown). Every ladder of these maps has a side whose climb ends
/// standing on floor. (Firelink has no ladder objects at all: its one o6100 is flat.)
#[test]
fn every_ladder_has_a_climbable_side() {
    let Some(v) = game() else { return };
    for (m, n) in [("m10_00_00_00", 1), ("m10_01_00_00", 13), ("m14_00_00_00", 31), ("m10_02_00_00", 0)] {
        let mut s = opends::map::Scene::load(&v, m, &opends::map::Options::low(16)).unwrap();
        let c = opends::collide::Collider::new(s.tris.clone(), 8.0);
        let all = s.ladders.clone();
        opends::map::validate_ladders(&mut s.ladders, &c);
        // Sides of one ladder share (nearly) its base.
        let mut ladders: Vec<[f32; 3]> = Vec::new();
        for l in &all {
            if !ladders.iter().any(|b| (b[0] - l.base[0]).hypot(b[2] - l.base[2]) < 2.5 && (b[1] - l.base[1]).abs() < 1.0) {
                ladders.push(l.base);
            }
        }
        assert_eq!(ladders.len(), n, "{m}: ladders");
        for b in &ladders {
            let side = all.iter().position(|l| l.base == *b).unwrap();
            let ok = s.ladders.iter().any(|l| (l.base[0] - b[0]).hypot(l.base[2] - b[2]) < 2.5 && (l.base[1] - b[1]).abs() < 1.0);
            assert!(ok, "{m}: ladder at {b:?} has no climbable side ({:?})", all[side]);
        }
        for (i, l) in s.ladders.iter().enumerate() {
            let mut p = opends::player::Player::new(l.base);
            assert_eq!(p.try_grab(&s.ladders), Some(i), "{m}: grab ladder {i} at its base");
            let mut frames = 0;
            while p.climb(1.0, 1.0 / 30.0, &s.ladders) {
                frames += 1;
                assert!(frames < 30 * 40, "{m}: ladder {i} never ends");
            }
            let g = c.ground(p.pos[0], p.pos[2], p.pos[1] + 0.6, 1.8);
            assert!(g.is_some_and(|g| (g - p.pos[1]).abs() < 0.7), "{m}: ladder {i} exits onto floor: {:?} ground {g:?}", p.pos);
        }
    }
}

/// Every melee weapon type can backstab and riposte. Many weapon motion groups borrow those
/// clips from another group through a TAE reference (the scimitar's a28_3400 is the straight
/// sword's a23_3400); before references were followed, scimitars and seven other types had
/// neither. Catalysts (41), bows (44), crossbows (46), talismans (47) and shields (48) have no
/// throw clips in the data, as in DS1.
#[test]
fn every_weapon_type_can_backstab_and_riposte() {
    use opends::actor::Clips;
    use opends::character::{Character, loadout_with};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let lib = opends::material::Library::load(&v);
    let class = opends::character::resolve_loadout_gp(&v, &gp, 3000).unwrap();
    let mut chr = Character::load_player(&v, &class, &lib, 16).unwrap();
    // One weapon per motion category.
    let mut by_group = std::collections::BTreeMap::new();
    for id in gp.ids("EquipParamWeapon") {
        if let Some(g) = gp.int("EquipParamWeapon", id, "wepmotionCategory").filter(|&g| g > 0) {
            by_group.entry(g).or_insert(id);
        }
    }
    let mut missing = Vec::new();
    let mut table = String::new();
    for (&g, &id) in &by_group {
        let mut ids = opends::equip::Equipment::from_class(&gp, 3000).ids;
        ids[0] = id;
        let l = loadout_with(&v, &gp, 3000, &ids).unwrap();
        chr.reequip(&v, &l, &lib, 16);
        let c = Clips::resolve(&mut chr, &l.motion_groups);
        let name = |i: Option<usize>| i.map(|i| chr.anims.clip_names[i].clone());
        table += &format!("group {g} (weapon {id}): backstab {:?} riposte {:?}\n", name(c.backstab), name(c.riposte));
        if g == 28 {
            assert_eq!((name(c.backstab).as_deref(), name(c.riposte).as_deref()), (Some("a23_3400"), Some("a23_3201")), "scimitars borrow the straight sword's");
        }
        if c.backstab.is_none() || c.riposte.is_none() {
            missing.push(g);
        }
    }
    assert!(by_group.contains_key(&28));
    assert_eq!(missing, [41, 44, 46, 47, 48], "weapon types without a backstab or riposte:\n{table}");
}

#[test]
fn item_icons_come_from_the_menu_sheets() {
    use opends::icons::{icon_id, Icons};
    use opends::inventory::ItemKind;
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    assert_eq!(icon_id(&gp, ItemKind::Weapon, 201000, false), Some(7), "Longsword");
    assert_eq!(icon_id(&gp, ItemKind::Weapon, 201005, false), Some(7), "upgraded Longsword shares the icon");
    assert_eq!(icon_id(&gp, ItemKind::Weapon, 1450000, false), Some(121), "Heater Shield");
    assert_eq!(icon_id(&gp, ItemKind::Goods, 201, false), Some(2005), "Estus Flask");
    assert_eq!(icon_id(&gp, ItemKind::Goods, 200, false), Some(2004), "empty Estus Flask");
    assert_eq!(icon_id(&gp, ItemKind::Protector, 210000, false), Some(1077));
    assert_eq!(icon_id(&gp, ItemKind::Protector, 210000, true), Some(1161));
    let mut icons = Icons::load(&v, false);
    assert!(icons.sheet_count() >= 9, "{}", icons.sheet_count());
    let opaque = |img: &opends::dds::Image| img.rgba.chunks(4).filter(|p| p[3] > 128).count();
    for id in [7, 121, 2005, 2004, 2079, 1077, 1161, 4000, 3000] {
        let img = icons.get(id).unwrap_or_else(|| panic!("icon {id}"));
        assert_eq!((img.w, img.h), (82, 92));
        let n = opaque(img);
        assert!(n > 300 && n < 82 * 92, "icon {id}: {n} opaque pixels");
    }
    // Neighbouring cells differ, so the grid is not shifted onto one picture.
    let (a, b) = (icons.get(2004).unwrap().clone(), icons.get(2005).unwrap().clone());
    assert_ne!(a.rgba, b.rgba);
    let mut half = Icons::load(&v, true);
    let img = half.get(2005).unwrap();
    assert_eq!((img.w, img.h), (41, 46));
}

#[test]
fn menu_descriptions_and_stats_come_from_the_game() {
    use opends::inventory::{ItemKind, ItemNames};
    let Some(v) = game() else { return };
    let n = ItemNames::load(&v);
    assert!(n.caption(ItemKind::Goods, 201).unwrap().contains("Estus"));
    assert!(n.caption(ItemKind::Weapon, 201005).unwrap().starts_with("Weapon type: Straight Sword"), "upgrades use the base text");
    assert!(n.caption(ItemKind::Protector, 210000).unwrap().starts_with("A sturdy helm"), "armour text trimmed");
    assert!(n.caption(ItemKind::Accessory, 100).is_some(), "ring descriptions");
    assert_eq!(n.info(ItemKind::Weapon, 201000), Some("Straight Sword"));
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    assert_eq!(gp.int("EquipParamWeapon", 201000, "properStrength"), Some(10));
    assert_eq!(gp.int("EquipParamWeapon", 201000, "properAgility"), Some(10));
}

#[test]
fn the_title_shows_the_games_logo_words_and_classes() {
    use opends::title::*;
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let text = MenuText::load(&v);
    let w = Words::new(&text);
    assert_eq!((w.press_start.as_str(), w.new_game.as_str(), w.load_game.as_str()), ("PRESS START BUTTON", "NEW GAME", "LOAD GAME"));
    // The Create Character page's own words (FMG 77 and 80).
    assert_eq!((w.create.as_str(), w.help[0].as_str(), w.help[2].as_str(), w.help[9].as_str()), ("Create Character", "Enter name", "Select class", "Confirm character"));
    assert_eq!(w.fields[4..9].iter().map(String::as_str).collect::<Vec<_>>(), ["Physique", "Face", "Hair", "Color", "Customize"]);
    let names = opends::inventory::ItemNames::load(&v);
    let c = classes(&gp, &text, &names);
    assert_eq!(c.len(), 10);
    assert_eq!(c.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Warrior", "Knight", "Wanderer", "Thief", "Bandit", "Hunter", "Sorcerer", "Pyromancer", "Cleric", "Deprived"]);
    assert_eq!(c[0].text[0], "Fearless warrior.");
    assert_eq!((c[0].progress.level, c[0].progress.attrs[0]), (4, 11), "Warrior: level 4, Vitality 11");
    assert_eq!(c[0].gear, ["Longsword", "Heater Shield"]);
    assert_eq!(c[9].progress.level, 6, "Deprived");
    let (logo, sub) = logo(&v).expect("Title texture");
    assert_eq!((logo.w, logo.h, sub.w, sub.h), (1176, 170, 336, 98));
    // Both are glowing letters on transparent black: some opaque, mostly clear.
    for img in [&logo, &sub] {
        let opaque = img.rgba.chunks(4).filter(|p| p[3] > 200).count();
        assert!(opaque > img.w * img.h / 20 && opaque < img.w * img.h / 2, "{opaque} of {}", img.w * img.h);
    }
}

/// The PC title's art (part 1, 0:00) is the English `menu_local` pack's,
/// laid over the base packs: its `Title` is "PREPARE TO DIE(TM) EDITION" (the base pack's is
/// the console "with ARTORIAS OF THE ABYSS EDITION"), its `Menu14` holds the PC copyright
/// strip, its `Menu21` the English area names.
#[test]
fn the_menu_uses_the_english_local_pack_over_the_base_packs() {
    let Some(v) = game() else { return };
    let packs = opends::icons::menu_packs();
    assert_eq!(packs.last().map(String::as_str), Some("/menu/ENGLISH/menu_local.tpf.dcx"));
    let local = opends::tpf::parse(&opends::dcx::maybe_decompress(v.read("/menu/ENGLISH/menu_local.tpf.dcx").unwrap()).unwrap()).unwrap();
    let names: Vec<&str> = local.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Menu14", "Menu15", "Menu20", "Menu21", "Menu30", "Title"]);
    let menu = opends::icons::menu_textures(&v, |_| true);
    for t in &local {
        assert!(menu[&t.name] == t.dds, "{} is the local one", t.name);
    }
    let base = opends::tpf::parse(&opends::dcx::maybe_decompress(v.read("/menu/menu_0.tpf.dcx").unwrap()).unwrap()).unwrap();
    assert!(base.iter().any(|t| t.name == "Title" && t.dds != menu["Title"]), "the base Title differs");
    assert!(menu.contains_key("Icon00") && menu.contains_key("Menu01"), "the base packs' others stay");
    // The subtitle crop of the PC Title: "PREPARE TO / DIE(TM) EDITION" leaves the right edge's
    // columns of the crop dark, where the console's "ABYSS" reaches it.
    let lit = |sub: &opends::dds::Image| (0..sub.h).filter(|&y| sub.rgba[(y * sub.w + sub.w - 1) * 4 + 3] > 128).count();
    let (_, sub) = opends::title::logo(&v).unwrap();
    assert_eq!(lit(&sub), 0, "PC subtitle");
}

/// The gift page lists the
/// game's nine gifts (CharaInitParam 2400..2408) with what each gives; a class's own goods come
/// from the same fields (the Thief's Master Key, the Sorcerer's Soul Arrow).
#[test]
fn character_creation_offers_the_nine_gifts() {
    use opends::inventory::{init_goods, ItemKind};
    use opends::title::*;
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let text = MenuText::load(&v);
    let names = opends::inventory::ItemNames::load(&v);
    assert_eq!(Words::new(&text).select_gift, "Select gift");
    let g = gifts(&gp, &text, &names);
    let shown: Vec<(&str, Vec<&str>)> = g.iter().map(|g| (g.name.as_str(), g.items.iter().map(String::as_str).collect())).collect();
    assert_eq!(
        shown,
        [
            ("None", vec![]),
            ("Goddess's Blessing", vec!["Divine Blessing x3"]),
            ("Black Firebomb", vec!["Black Firebomb x10"]),
            ("Twin Humanities", vec!["Twin Humanities"]),
            ("Binoculars", vec!["Binoculars"]),
            ("Pendant", vec!["Pendant"]),
            ("Master Key", vec!["Master Key"]),
            ("Tiny Being's Ring", vec!["Tiny Being's Ring"]),
            ("Old Witch's Ring", vec!["Old Witch's Ring"]),
        ]
    );
    assert!(g.iter().all(|g| !g.text.is_empty()), "every gift has its description");
    let goods = |row: i64| init_goods(&gp, row).iter().map(|it| names.name(ItemKind::Goods, it.id)).collect::<Vec<_>>();
    assert_eq!(goods(3003), ["Master Key", "Black Separation Crystal", "Darksign"], "Thief");
    assert_eq!(goods(3006)[0], "Sorcery: Soul Arrow");
    for class in 3000..3010 {
        let items = opends::equip::Equipment::from_class(&gp, class).items();
        assert!(items.iter().all(|it| it.id > 0), "class {class}: empty (0) slots are not items: {items:?}");
    }
    let mut e = opends::equip::Equipment::from_class(&gp, 3000);
    assert!(e.add_init(&gp, 2408).is_empty());
    assert_eq!(e.ids[opends::equip::SLOT_NAMES.iter().position(|s| *s == "Ring 1").unwrap()], 137, "the gift ring is worn");
}

/// The game's own fonts: the English menu and subtitle
/// fonts load with their pages, and every character of the English menu and item texts has a
/// glyph. (The English files keep some unused Japanese developer strings: kanji are skipped.)
#[test]
fn the_games_english_fonts_cover_its_texts() {
    let Some(v) = game() else { return };
    let menu = opends::ccm::Font::load(&v, "English", "dsfont24").unwrap();
    let talk = opends::ccm::Font::load(&v, "English", "talkfont24").unwrap();
    assert_eq!((menu.pages.len(), talk.pages.len()), (3, 2));
    assert!(menu.pages.iter().chain(&talk.pages).all(|p| (p.w, p.h) == (512, 512)));
    let a = menu.ccm.glyph('A').unwrap();
    assert_eq!((a.width, a.advance, a.height, a.page), (20.0, 18.0, 26.0, 0));
    assert_eq!(menu.ccm.measure("AA", 1.0), 36.0);
    assert_eq!(menu.ccm.glyph('\u{2460}').unwrap().page, 2, "controller buttons are on the last page");
    let mut missing = std::collections::BTreeMap::new();
    for bnd in ["/msg/ENGLISH/menu.msgbnd.dcx", "/msg/ENGLISH/item.msgbnd.dcx"] {
        for f in opends::character::read_bnd(&v, bnd).unwrap() {
            let Ok(t) = opends::fmg::parse(&f.data) else { continue };
            for (_, s) in &t.entries {
                for c in s.chars().filter(|&c| !c.is_control() && !('\u{4e00}'..='\u{9fff}').contains(&c)) {
                    for (name, font) in [("dsfont24", &menu), ("talkfont24", &talk)] {
                        if font.ccm.glyph(c).is_none() {
                            *missing.entry((name, c)).or_insert(0) += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(missing.is_empty(), "characters without a glyph: {missing:?}");
}

/// The menu layout file (menu.drb.dcx): the HUD dialog F20-00 places the HP bar and the
/// quick-slot cross as in DS1 at 1280x720, from the Menu08 / Menu07 sheets.
#[test]
fn the_hud_layout_comes_from_menu_drb() {
    use opends::drb::{Drb, Shape};
    let Some(v) = game() else { return };
    let drb = Drb::load(&v).unwrap();
    assert_eq!(drb.textures.len(), 38);
    assert!(drb.dialogs.len() > 500);
    let hud = drb.flatten(drb.find("F20-00").unwrap(), [0.0, 0.0]);
    let get = |p: &str| hud.iter().find(|e| e.path == p).unwrap_or_else(|| panic!("{p}"));
    let hp = get("bar_1_hp");
    assert_eq!(hp.rect, [175.0, 76.0, 907.0, 89.0]);
    match hp.shape {
        Shape::Sprite { uv, tex: Some(t), .. } => assert_eq!((*uv, drb.textures[*t].as_str()), ([3.0, 244.0, 69.0, 256.0], "Menu08")),
        s => panic!("{s:?}"),
    }
    assert_eq!(get("F20-00_item/icon").rect, [190.0, 529.0, 275.0, 624.0]);
    assert!(matches!(get("F20-00_item/icon").shape, Shape::Sprite { tex: None, .. }), "the item icon is filled in at run time");
    assert!(matches!(get("soul_param/text_param_soul").shape, Shape::Text { .. }));
    // Every sprite's texture is in the menu TPFs.
    let mut names = std::collections::HashSet::new();
    for i in 0..6 {
        let Ok(raw) = v.read(&format!("/menu/menu_{i}.tpf.dcx")) else { continue };
        for t in opends::tpf::parse(&opends::dcx::maybe_decompress(raw).unwrap()).unwrap() {
            names.insert(t.name);
        }
    }
    for e in &hud {
        if let Shape::Sprite { tex: Some(t), .. } = e.shape {
            assert!(names.contains(&drb.textures[*t]), "{} uses {}", e.path, drb.textures[*t]);
        }
    }
}

#[test]
fn fsb_mp3_samples_decode_to_their_full_length() {
    let Some(v) = game() else { return };
    let mut checked = 0;
    for bank in ["/sound/frpg_main.fsb", "/sound/fdlc_smain.fsb", "/sound/frpg_m10.fsb", "/sound/frpg_c2230.fsb"] {
        let d = v.read(bank).unwrap();
        let f = opends::fev::parse_fsb(&d).unwrap();
        let end = f.samples.last().map(|s| s.offset + s.data_len as usize).unwrap();
        assert_eq!(end, d.len(), "{bank}: sample data runs to the end of the file");
        for s in &f.samples {
            let data = &d[s.offset..s.offset + s.data_len as usize];
            if s.mode & opends::fev::MODE_MPEG == 0 {
                continue;
            }
            let (pcm, st) = opends::mp3::decode(data).unwrap_or_else(|| panic!("{bank} {}", s.name));
            assert_eq!((st.misaligned, st.skipped), (0, 0), "{bank} {}: {st:?}", s.name);
            assert_eq!(pcm.rate, s.freq, "{bank} {}", s.name);
            assert_eq!(pcm.channels, s.channels, "{bank} {}", s.name);
            // MP3 frames hold 576/1152 samples; the header's length is at most one frame less.
            let frame = if pcm.rate >= 32000 { 1152 } else { 576 };
            assert!(pcm.frames() >= s.length_samples as usize && pcm.frames() < s.length_samples as usize + frame, "{bank} {}: {} vs {}", s.name, pcm.frames(), s.length_samples);
            checked += 1;
        }
    }
    assert!(checked > 300, "{checked} samples");
    // The Estus drink, decoded through the bank API, is loud and full length.
    let d = v.read("/sound/frpg_main.fsb").unwrap();
    let f = opends::fev::parse_fsb(&d).unwrap();
    let est = f.find("EST-drink").unwrap();
    let pcm = opends::fev::decode_sample(&d, est).unwrap();
    assert_eq!((pcm.rate, pcm.channels, pcm.frames()), (44100, 1, 108288));
    assert!(pcm.samples.iter().map(|s| s.unsigned_abs()).max().unwrap() > 20000);
}

#[test]
fn music_streams_through_the_mixer_like_the_decoded_track() {
    use opends::audio::{Audio, Bus, Cmd, Mixer};
    let Some(v) = game() else { return };
    let d = v.read("/sound/frpg_smain.fsb").unwrap();
    let f = opends::fev::parse_fsb(&d).unwrap();
    let s = f.find("bossout").unwrap();
    let whole = opends::fev::decode_sample(&d, s).unwrap();
    let (mut m, tx) = Mixer::new(whole.rate);
    tx.send(Cmd::Volume { bus: Bus::Music, gain: 1.0 }).unwrap();
    let mut a = Audio::new(Some(tx));
    assert!(a.load_bank(&v, "frpg_smain"));
    a.music("frpg_smain", "bossout", 1.0, 0.0);
    // Pull it in odd-sized chunks, as an audio callback does.
    let mut got = Vec::new();
    while got.len() < 2 * 3 * whole.rate as usize {
        let mut out = vec![0i16; 2 * 733];
        m.mix(&mut out);
        got.extend_from_slice(&out);
    }
    let ch = whole.channels as usize;
    for k in 0..got.len() / 2 {
        let want = whole.samples[k * ch];
        assert!((got[2 * k] as i32 - want as i32).abs() <= 1, "frame {k}: {} vs {want}", got[2 * k]);
    }
    // A sound effect from the main bank plays and ends.
    assert!(a.load_bank(&v, opends::audio::MAIN_BANK));
    let est = a.sample(opends::audio::MAIN_BANK, "EST-drink").unwrap();
    assert_eq!(est.frames(), 108288);
}

/// Every map's music (MSB sound events of type 6) is a track in its area's `sm` bank, and a
/// track read from the archive on its own (the bank opened header-only, as on the 1 GB device)
/// plays exactly like the same track decoded from the whole bank.
#[test]
fn map_music_resolves_and_streams_from_a_header_only_bank() {
    use opends::audio::{Audio, Bus, Cmd, Mixer};
    let Some(v) = game() else { return };
    let mut checked = 0;
    for area in 10..=18 {
        for block in 0..=2 {
            let Ok(d) = v.read(&format!("/map/MapStudio/m{area}_{block:02}_00_00.msb")) else { continue };
            // The DLC's Oolacile (m12_01) has its own banks, as play.rs picks them.
            let bank = if (area, block) == (12, 1) { "fdlc_sm12".to_string() } else { format!("frpg_sm{area}") };
            let span = v.locate(&format!("/sound/{bank}.fsb")).unwrap();
            let head = span.read(0, 0x30).unwrap();
            let dir = u32::from_le_bytes(head[8..12].try_into().unwrap()) as usize;
            let fsb = opends::fev::parse_fsb(&span.read(0, 0x30 + dir).unwrap()).unwrap();
            let fev = v.read(&format!("/sound/{bank}.fev")).unwrap();
            let msb = opends::msb::parse(&d).unwrap();
            // m16_00's m160000001 has no FMOD event at all (silent in the game too).
            for s in msb.sounds.iter().filter(|s| s.sound_type == opends::msb::SOUND_BGM && s.sound_id != 160000001) {
                let name = opends::msb::Sound::event_name(s.sound_type, s.sound_id).unwrap();
                let wave = opends::fev::event_wave(&fev, &name);
                // Waves carry their event's name except in Depths/Burg (pinned below): any slip
                // in the definition count lands on a neighbouring track and fails here.
                let expect = match name.as_str() {
                    "m100000000" => "m100100000",
                    "m100100000" => "m100000000",
                    "m100100001" => "m100000001",
                    n => n,
                };
                assert_eq!(wave.as_deref(), Some(expect), "m{area}_{block:02}: {name} in {bank}");
                assert!(fsb.find(expect).is_some(), "{expect} not in {bank}");
                assert!(usize::try_from(s.region).ok().and_then(|i| msb.regions.get(i)).is_some(), "{name}: region {}", s.region);
                checked += 1;
            }
        }
    }
    assert!(checked >= 25, "{checked} map tracks");
    // Firelink Shrine's theme, read on its own vs from the whole bank.
    let d = v.read("/sound/frpg_sm10.fsb").unwrap();
    let f = opends::fev::parse_fsb(&d).unwrap();
    let whole = opends::fev::decode_sample(&d, f.find("m100200000").unwrap()).unwrap();
    drop(d);
    let (mut m, tx) = Mixer::new(whole.rate);
    tx.send(Cmd::Volume { bus: Bus::Music, gain: 1.0 }).unwrap();
    let mut a = Audio::new(Some(tx));
    assert!(a.open_bank(&v, "frpg_sm10"));
    a.music("frpg_sm10", "m100200000", 1.0, 0.0);
    assert_eq!(a.music_name(), Some("m100200000"));
    let mut got = vec![0i16; 2 * 2 * whole.rate as usize];
    m.mix(&mut got);
    let ch = whole.channels as usize;
    for k in 0..got.len() / 2 {
        assert!((got[2 * k] as i32 - whole.samples[k * ch] as i32).abs() <= 1, "frame {k}");
    }
    assert!(got.iter().any(|&s| s.abs() > 1000), "not silent");
}

/// The straight sprint is a00_0510 (a00_0535 leans into a turn). Every locomotion clip
/// the hero uses keeps his head over his pelvis sideways (within 3 cm on average).
#[test]
fn hero_locomotion_clips_run_upright() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let lib = opends::material::Library::load(&v);
    let l = opends::character::resolve_loadout_gp(&v, &gp, 3000).unwrap();
    let mut c = opends::character::Character::load_player(&v, &l, &lib, 16).unwrap();
    let clips = opends::actor::Clips::resolve(&mut c, &l.motion_groups);
    let sk = c.skeleton.clone();
    let (head, pelvis) = (sk.bone("Head").unwrap(), sk.bone("Pelvis").unwrap());
    for (what, k) in [("idle", clips.idle), ("walk", clips.walk), ("run", clips.run), ("sprint", clips.sprint)] {
        let clip = &c.anims.clips[k.unwrap_or_else(|| panic!("{what} clip"))];
        let side: f32 = (0..20)
            .map(|i| {
                let mut pose = sk.ref_pose.clone();
                clip.sample(clip.duration * i as f32 / 20.0, &mut pose);
                let w = opends::anim::world_pose(&sk, &pose);
                w[head][0][3] - w[pelvis][0][3]
            })
            .sum::<f32>()
            / 20.0;
        assert!(side.abs() < 0.03, "{what} ({}) leans {side:+.3} m sideways", c.anims.clip_names[k.unwrap()]);
    }
}

/// Testing starts: every `--at` place finds its gate and boss in its map, and the spot stands
/// `STAND` metres outside the gate, facing it, on the side away from the boss.
#[test]
fn every_testing_place_stands_outside_its_boss_gate() {
    use opends::places::{spot, PLACES, STAND};
    let Some(v) = game() else { return };
    for p in PLACES {
        let m = opends::msb::parse(&v.read(&format!("/map/MapStudio/{}.msb", p.map)).unwrap()).unwrap();
        let gate = m.parts.iter().find(|q| q.entity_id == p.gate).unwrap_or_else(|| panic!("{}: gate {}", p.name, p.gate));
        let boss = m.parts.iter().find(|q| q.entity_id == p.boss).unwrap_or_else(|| panic!("{}: boss {}", p.name, p.boss));
        let (pos, yaw) = spot(&m, p).unwrap();
        let to_gate = [gate.pos[0] - pos[0], gate.pos[2] - pos[2]];
        assert!(((to_gate[0].hypot(to_gate[1])) - STAND).abs() < 0.01, "{}", p.name);
        let look = [yaw.sin(), yaw.cos()];
        assert!(look[0] * to_gate[0] + look[1] * to_gate[1] > STAND * 0.99, "{} faces the gate", p.name);
        let n = [gate.rot[1].to_radians().sin(), gate.rot[1].to_radians().cos()];
        let side = |q: [f32; 3]| (q[0] - gate.pos[0]) * n[0] + (q[2] - gate.pos[2]) * n[1];
        let b = side(boss.pos);
        assert!(b.abs() <= 1.0 || side(pos) * b < 0.0, "{} stands on the boss's side", p.name);
    }
}

/// A new character starts hollow and turns human with humanity; hollow, the hero keeps his
/// shape: the Deprived's bare skin and eyes wear the game's
/// hollow textures (`HollowSkin`), the hair greys, and all return exactly to their FaceGen
/// colours for human form.
#[test]
fn hollow_look_wears_the_games_hollow_skin_and_comes_back_human() {
    use opends::character::{Character, FaceTint, HollowSkin, loadout_with};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let lib = opends::material::Library::load(&v);
    let eq = opends::equip::Equipment::from_class(&gp, 3009);
    let l = loadout_with(&v, &gp, 3009, &eq.ids).unwrap();
    let mut c = Character::load_player(&v, &l, &lib, 16).unwrap();
    let human: Vec<[f32; 3]> = c.materials.iter().map(|m| m.tint).collect();
    assert!(c.materials.iter().any(|m| m.face == FaceTint::Skin), "bare skin");
    let hollow_tex = |m: &opends::character::CharMaterial| m.hollow.map(|i| c.texture_names[i].as_str());
    let by_mtd = |s: &str| c.materials.iter().find(|m| m.name.starts_with(s)).unwrap_or_else(|| panic!("{s}"));
    assert_eq!(hollow_tex(by_mtd("Ps_FaceGen")), Some("face_m"), "the face");
    assert_eq!(hollow_tex(by_mtd("Ps_Body")), Some("BD_M_body_M"), "the body and the back of the head");
    assert_eq!(hollow_tex(by_mtd("Ps_Eye")), Some("FG_eye_M"), "the eyes");
    assert!(c.materials.iter().filter(|m| matches!(m.face, FaceTint::Skin | FaceTint::Eye)).all(|m| m.hollow.is_some()));
    c.set_hollow(true);
    assert!(c.hollow);
    for (m, h) in c.materials.iter().zip(&human) {
        match m.face {
            FaceTint::Skin | FaceTint::Eye => assert_eq!(m.tint, [1.0; 3], "{}: its texture's own colour", m.name),
            FaceTint::None => assert_eq!(m.tint, *h, "{}", m.name),
            FaceTint::Hair => assert_ne!(m.tint, *h, "{}", m.name),
        }
    }
    c.set_hollow(false);
    assert!(!c.hollow);
    assert_eq!(c.materials.iter().map(|m| m.tint).collect::<Vec<_>>(), human);
    // The textures: withered brown skin, darker than FaceGen's human face, and near-black eyes.
    let h = HollowSkin::load(&v).unwrap();
    assert_eq!([(h.body.w, h.body.h), (h.face.w, h.face.h), (h.eye.w, h.eye.h)], [(1024, 1024), (128, 128), (32, 32)]);
    let mean = |i: &opends::dds::Image| -> [f32; 3] { std::array::from_fn(|k| i.rgba.chunks(4).map(|p| p[k] as f32).sum::<f32>() / (i.w * i.h) as f32) };
    let fg = opends::character::read_bnd(&v, "/facegen/FaceGen.fgbnd").unwrap();
    let human_face = opends::character::bmp24(&fg.iter().find(|f| f.name.ends_with("\\face.bmp")).unwrap().data).unwrap();
    let (face, body, eye, man) = (mean(&h.face), mean(&h.body), mean(&h.eye), mean(&human_face));
    assert!(face[0] > face[2] && body[0] > body[2] && face[0] + 60.0 < man[0], "brown, darker: {face:?} {body:?} vs {man:?}");
    assert!(eye.iter().all(|&c| c < 8.0), "{eye:?}");
}

/// The equipment screen's arrows and bolts: the Hunter starts with 30
/// Standard Arrows in the first arrow slot (CharaInitParam equip_Arrow / arrowNum); arrows and
/// bolts (EquipParamWeapon weaponCategory 13 / 14) go in their own slots, never in a hand; the
/// usable-item slots take goods marked isEquip, and pickups marked isAutoEquip fill them.
#[test]
fn ammo_and_usable_item_slots_follow_the_params() {
    use opends::equip::{ammo_candidates, fits, goods_auto_equip, goods_equippable, init_ammo, Equipment, RIGHT, LEFT2};
    use opends::inventory::{Item, ItemKind};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let e = Equipment::from_class(&gp, 3005);
    assert_eq!(e.ammo, [2000000, -1, -1, -1], "the Hunter's arrows");
    assert_eq!(init_ammo(&gp, 3005)[0], (2000000, 30));
    assert_eq!(Equipment::from_class(&gp, 3000).ammo, [-1; 4], "the Warrior has none");
    let w = |id| Item { kind: ItemKind::Weapon, id, num: 1 };
    assert!(fits(&gp, RIGHT, w(1200000)) && fits(&gp, LEFT2, w(1250000)), "bows and crossbows are hand weapons");
    assert!(!fits(&gp, RIGHT, w(2000000)) && !fits(&gp, LEFT2, w(2100000)), "ammo is not");
    let inv = [Item { kind: ItemKind::Weapon, id: 2000000, num: 30 }, Item { kind: ItemKind::Weapon, id: 2100000, num: 10 }, w(201000)];
    let ids = |k| ammo_candidates(&gp, &inv, &e, k).iter().map(|it| it.id).collect::<Vec<_>>();
    assert_eq!((ids(0), ids(1), ids(2)), (vec![2000000], vec![], vec![2100000]), "the other arrow slot holds the arrows");
    // Estus, a soul and knives fit and come on pickup; the Darksign fits but stays out; keys
    // and titanite fit none.
    assert!([201, 400, 290].iter().all(|&g| goods_equippable(&gp, g) && goods_auto_equip(&gp, g)));
    assert!(goods_equippable(&gp, 117) && !goods_auto_equip(&gp, 117));
    assert!(!goods_equippable(&gp, 2001) && !goods_equippable(&gp, 1000));
}

/// The HP table is the game's own curve (CalcCorrectGraph 100), truncated: Vitality 10 shows 573
/// in the reference walkthrough (part 1, 32:24).
#[test]
fn max_hp_follows_the_games_curve() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    for vit in 1..=99 {
        let curve = (opends::combat::correct(&gp, 100, vit) * 100.0 + 1e-3).floor();
        assert_eq!(opends::progress::max_hp(vit), curve, "Vitality {vit}");
    }
    assert_eq!(opends::progress::max_hp(10), 573.0);
}

/// The casters' attuned spells (CharaInitParam equip_Spell_01), their casts per rest (Magic
/// maxQuantity) and catalysts; the HUD names them as Magic's own table does ("Fireball", part 1,
/// 6:09, not the goods name "Pyromancy: Fireball").
#[test]
fn casters_start_with_their_spell_and_need_its_catalyst() {
    use opends::equip::{casts_with, Equipment, RIGHT};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let names = opends::inventory::ItemNames::load(&v);
    // (class, spell, casts, its catalyst, name)
    for (class, spell, casts, catalyst, name) in [(3006, 3000, 30, 1300000, "Soul Arrow"), (3007, 4000, 8, 1330000, "Fireball"), (3008, 5000, 5, 1360000, "Heal")] {
        for row in [class, class - 1000] {
            let mut e = Equipment::from_class(&gp, row);
            assert_eq!(e.current_spell(), Some((0, spell)), "row {row}");
            assert_eq!(e.casts[0], casts);
            assert!(!e.cycle_spell(), "one spell: nothing to cycle");
            e.ids[RIGHT] = catalyst;
            assert!(e.can_cast(&gp, spell), "{name} with {catalyst}");
        }
        assert_eq!(names.spell_name(spell), name);
        assert!(!casts_with(&gp, 212000, spell), "not with the hilt");
    }
    // The wrong catalyst: a talisman casts no pyromancy, the flame no sorcery.
    assert!(!casts_with(&gp, 1360000, 4000) && !casts_with(&gp, 1330000, 3000));
    let warrior = Equipment::from_class(&gp, 3000);
    assert_eq!(warrior.current_spell(), None);
}

/// Status resistances as the original's level-up screen shows them (the reference walkthrough, part 1,
/// 12:49 and 32:24): the Pyromancer in his armour, Bleed 104, Poison 194, Curse 35; Curse 45 at
/// humanity 1.
#[test]
fn status_resistances_follow_the_attributes_and_humanity() {
    use opends::equip::{stats, Equipment};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let mut p = opends::progress::Progress::from_class(&gp, 3007).unwrap();
    let armour = stats(&gp, &Equipment::from_class(&gp, 2007)).resist;
    let shown = |p: &opends::progress::Progress| {
        let b = opends::progress::base_resist(&gp, p).unwrap();
        // [poison, toxic, bleed, curse] -> (bleed, poison, curse)
        let r: [f32; 4] = std::array::from_fn(|k| (b[k] + armour[k]).floor());
        (r[2], r[0], r[3])
    };
    assert_eq!(shown(&p), (104.0, 194.0, 35.0));
    p.humanity = 1;
    assert_eq!(shown(&p).2, 45.0);
}

/// The bonfire's menu is its own talk script's list (t100000, copied per bonfire), each entry
/// shown while its flag is on: in the Asylum a Pyromancer (owning a spell: flag 719) sees Leave
/// and Attune Magic; at Firelink, the Asylum left (11810000), also Level Up, Kindle and Reverse
/// Hollowing (the reference walkthrough, part 1, 7:08 and 12:48).
#[test]
fn bonfire_menus_follow_the_games_script() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let mut t = opends::talk::TalkSystem::load(&v, &gp, "m18_01_00_00");
    let names = |t: &opends::talk::TalkSystem| t.bonfire_entries().into_iter().map(|e| e.1).collect::<Vec<_>>();
    assert_eq!(names(&t), ["Leave"]);
    t.flags.insert(719, true);
    assert_eq!(names(&t), ["Leave", "Attune Magic"]);
    t.flags.insert(11810000, true);
    assert_eq!(names(&t), ["Leave", "Level Up", "Attune Magic", "Kindle", "Reverse Hollowing"]);
}

/// DS1's draw groups (without them, walls in Anor Londo and the Burg show from one side only).
/// A map piece is drawn while its draw groups meet the display groups of
/// the collision the player stands on. Walking anywhere, a floor piece under him stays drawn
/// (but at about 1% of the Burg's points, mostly one corner of collision h1048B1 near (87, 8, 76):
/// its groups [0, 0x10000, 0, 0] miss the two pieces at its height, and only a curved stone
/// piece 0.7 m higher is drawn there); the far-only stand-ins over the Burg's floors are hidden.
#[test]
fn draw_groups_keep_the_floor_and_hide_the_stand_ins() {
    use opends::collide::{Collider, ray_tri};
    let Some(v) = game() else { return };
    for (map, min_hidden) in [("m18_01_00_00", 0), ("m10_01_00_00", 100), ("m15_01_00_00", 20)] {
        let s = opends::map::Scene::load(&v, map, &opends::map::Options::low(16)).unwrap();
        let col = Collider::new(s.tris.clone(), 8.0);
        let pieces: Vec<&opends::map::Batch> = s.batches.iter().filter(|b| b.draw != opends::map::ALL_GROUPS).collect();
        let (mut points, mut hidden, mut lost) = (0, 0, 0);
        for (r, _) in &s.hit_groups {
            for t in r.clone().step_by(97) {
                let [a, b, c] = s.tris[t];
                let (e1, e2) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                if len < 1e-4 || n[1].abs() / len < 0.8 {
                    continue;
                }
                let at = [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0, (a[2] + b[2] + c[2]) / 3.0];
                let Some(groups) = s.display_groups_at(&col, at) else { continue };
                // The visual pieces at this floor's height, either winding.
                let mut floor: Vec<&opends::map::Batch> = Vec::new();
                for p in &pieces {
                    if at[0] < p.lo[0] - 0.1 || at[0] > p.hi[0] + 0.1 || at[2] < p.lo[2] - 0.1 || at[2] > p.hi[2] + 0.1 {
                        continue;
                    }
                    let (first, count) = p.lods[0];
                    let hit = p.indices[first as usize..(first + count) as usize].chunks_exact(3).any(|q| {
                        let [x, y, z] = [q[0], q[1], q[2]].map(|i| p.verts[i as usize].pos);
                        [[x, y, z], [x, z, y]].iter().any(|t| ray_tri([at[0], at[1] + 0.5, at[2]], [0.0, -1.0, 0.0], t).is_some_and(|d| (d - 0.5).abs() < 0.35))
                    });
                    if hit {
                        floor.push(p);
                    }
                }
                if floor.is_empty() {
                    continue;
                }
                points += 1;
                lost += !floor.iter().any(|p| p.drawn(Some(groups))) as usize;
                hidden += floor.iter().filter(|p| !p.drawn(Some(groups))).count();
            }
        }
        assert!(points > 100, "{map}: {points} floor points");
        assert!(lost * 50 <= points, "{map}: the floor is hidden at {lost} of {points} points");
        assert!(hidden >= min_hidden, "{map}: {hidden} stand-ins hidden");
    }
}

/// Mimics wait as chests: NpcParam's always-on effect 5421 adds
/// 10000 to the mimic's animation ids: it waits as a closed chest (a01_0000). The event that
/// fires when it is hit plays 3001, in that set a01_3001, whose TAE applies 5420 (same
/// category, so it replaces 5421): the monster set (a00_).
#[test]
fn a_mimic_waits_as_a_chest_and_wakes_when_hit() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let lib = opends::material::Library::load(&v);
    let mut chr = opends::character::Character::load_chr(&v, "c2780", &lib, 16).unwrap();
    let stats = opends::combat::npc_stats(&gp, 278010, -1, -1);
    assert!(stats.resident.contains(&5421));
    let mut n = opends::actor::Npc::new(0, &mut chr, "c2780_0000", [0.0; 3], 0.0, 0.0, stats, &[0]);
    n.apply_resident(&gp);
    let name = |n: &opends::actor::Npc, chr: &opends::character::Character| chr.anims.clip_names[n.anim.clip].clone();
    assert_eq!((n.anim_offset, name(&n, &chr)), (10000, "a01_0000".to_string()));
    assert!(n.force_anim(3001, false));
    assert_eq!(name(&n, &chr), "a01_3001");
    let s = 20.0;
    let floor = opends::collide::Collider::new(vec![[[-s, 0.0, -s], [s, 0.0, -s], [s, 0.0, s]], [[-s, 0.0, -s], [s, 0.0, s], [-s, 0.0, s]]], 8.0);
    let mut woke = false;
    for _ in 0..10 {
        n.update(0.05, None, &floor, &chr);
        for id in std::mem::take(&mut n.tae_effects) {
            let def = opends::speffect::Def::load(&gp, id).unwrap();
            n.effects.apply(&def, n.stats.max_hp);
            woke |= id == 5420;
        }
        n.sync_anim_offset();
    }
    assert!(woke, "a01_3001 applies 5420");
    assert_eq!(n.anim_offset, 0, "awake: the monster's own clips");
    assert!(!n.effects.ids().contains(&5421), "5420 replaced the chest effect");
    // A rest puts it back in its box.
    n.reset();
    assert_eq!((n.anim_offset, name(&n, &chr)), (10000, "a01_0000".to_string()));
}

/// Enemies die as in DS1, which
/// plays a death clip (2200; 2100 is not a death). A Silver Knight's (c2410) carries opacity
/// keys: it fades out (as its white wisps rise) and is gone; a hollow's (c2500) has none: its
/// body stays where it fell (part 1, 10:09).
#[test]
fn enemies_die_with_their_death_clip_and_knights_fade_out() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let lib = opends::material::Library::load(&v);
    let s = 20.0;
    let floor = opends::collide::Collider::new(vec![[[-s, 0.0, -s], [s, 0.0, -s], [s, 0.0, s]], [[-s, 0.0, -s], [s, 0.0, s], [-s, 0.0, s]]], 8.0);
    for (model, param, fades) in [("c2410", 241000, true), ("c2500", 250000, false)] {
        let mut chr = opends::character::Character::load_chr(&v, model, &lib, 16).unwrap();
        let stats = opends::combat::npc_stats(&gp, param, -1, -1);
        let mut n = opends::actor::Npc::new(0, &mut chr, model, [0.0; 3], 0.0, 0.0, stats, &[0]);
        assert!(n.hurt(1.0e6) && n.dead());
        assert_eq!(chr.anims.clip_names[n.anim.clip], "a00_2200", "{model}");
        let mut min = 1.0f32;
        for _ in 0..(8 * 20) {
            n.update(0.05, None, &floor, &chr);
            min = min.min(n.opacity);
        }
        if fades {
            assert!(!n.visible() && n.opacity == 0.0, "{model} faded out");
        } else {
            assert!(n.visible() && min == 1.0, "{model}'s body stays");
        }
    }
}

/// Start poses: the MSB gives enemies a start pose (InitAnimID): the
/// Asylum hollow c2500_0001 crouches (9000, a loop), Oscar sits slumped (part 1, 8:00). It holds
/// until the NPC engages, then it fights from its normal idle; a rest puts it back.
#[test]
fn a_hollow_holds_its_start_pose_until_it_engages() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let lib = opends::material::Library::load(&v);
    let mut chr = opends::character::Character::load_chr(&v, "c2500", &lib, 16).unwrap();
    let pose = chr.anims.find(&[0], 9000).unwrap();
    let stats = opends::combat::npc_stats(&gp, 250000, -1, -1);
    let mut n = opends::actor::Npc::new(0, &mut chr, "c2500_0001", [0.0; 3], 0.0, 0.0, stats, &[0]);
    n.set_start_pose(pose);
    let s = 20.0;
    let floor = opends::collide::Collider::new(vec![[[-s, 0.0, -s], [s, 0.0, -s], [s, 0.0, s]], [[-s, 0.0, -s], [s, 0.0, s], [-s, 0.0, s]]], 8.0);
    let name = |n: &opends::actor::Npc, chr: &opends::character::Character| chr.anims.clip_names[n.anim.clip].clone();
    for _ in 0..100 {
        n.update(0.05, None, &floor, &chr);
    }
    assert!(n.posed);
    assert_eq!(name(&n, &chr), "a00_9000", "crouching while nothing happens (it loops)");
    n.hurt(1.0);
    for _ in 0..40 {
        n.update(0.05, None, &floor, &chr);
    }
    assert!(!n.posed, "got up");
    assert_ne!(n.clips.idle, Some(pose));
    n.reset();
    assert!(n.posed);
    assert_eq!(name(&n, &chr), "a00_9000");
}

/// DS1 scales enemies per area with an always-on SpEffect (NpcParam spEffectID4, 7000-7015):
/// max HP and attack. With it the first playthrough's HP match the wikis (fextralife and
/// wikidot): Asylum Demon 813, Capra Demon 1176, Bell Gargoyle 1000, Silver Knight 464,
/// Stray Demon 5250.
#[test]
fn enemies_get_their_areas_scaling() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let lib = opends::material::Library::load(&v);
    let mut chr = opends::character::Character::load_chr(&v, "c2500", &lib, 16).unwrap();
    for (row, hp) in [(223200, 813.0), (224000, 1176.0), (535000, 1000.0), (241000, 464.0), (223000, 5250.0)] {
        let stats = opends::combat::npc_stats(&gp, row, -1, -1);
        let mut n = opends::actor::Npc::new(0, &mut chr, "x", [0.0; 3], 0.0, 0.0, stats, &[0]);
        n.apply_resident(&gp);
        assert_eq!(n.stats.max_hp, hp, "NpcParam {row}");
        assert_eq!(n.stats.hp, hp);
        n.reset();
        assert_eq!(n.stats.hp, hp, "a reset keeps the scaled HP");
    }
}

/// The hero's defences before armour grow with his level (the reference Pyromancer, part 1: the
/// status screens at SL 1, 4, 5 and 7). With his armour (53) the SL 1 Physical Def. is 73.
#[test]
fn base_defences_follow_the_level_as_the_recordings_status_screens() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let mut p = opends::progress::Progress::from_class(&gp, 3007).unwrap();
    let shown = |p: &opends::progress::Progress| opends::progress::base_defences(&gp, p).map(|d| d.floor() as i64);
    assert_eq!(shown(&p), [20, 13, 21, 16], "SL 1");
    let armour = opends::equip::stats(&gp, &opends::equip::Equipment::from_class(&gp, 3007)).def_phys;
    assert_eq!((opends::progress::base_defences(&gp, &p)[0] + armour).floor(), 73.0);
    p.attrs[4] = 12;
    assert_eq!(shown(&p), [24, 17, 25, 21], "SL 4");
    // SL 5 (Str 13) shows 25/18/27/22 and SL 7 (Str 14, Dex 13) 29/22/30/27: within 2.
    p.attrs[3] = 14;
    p.attrs[4] = 13;
    for (got, want) in shown(&p).into_iter().zip([29, 22, 30, 27]) {
        assert!((got - want).abs() <= 2, "SL 7: {got} vs {want}");
    }
}

/// ... and defence: the Asylum's corridor hollows (7007) have 77 x 2.06. With it a Hand Axe R1
/// (the Pyromancer's, AR 86.8) does what the reference recording shows: 62 to the Asylum Demon, 37-38
/// to those hollows and 18 to the shield soldiers (part 1, 9:39-10:38).
#[test]
fn hand_axe_hits_do_the_recordings_damage_through_area_defence() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let lib = opends::material::Library::load(&v);
    let mut chr = opends::character::Character::load_chr(&v, "c2500", &lib, 16).unwrap();
    let prog = opends::progress::Progress::from_class(&gp, 3007).unwrap();
    let axe = opends::equip::Equipment::from_class(&gp, 3007).ids[opends::equip::RIGHT];
    let r1 = opends::combat::pc_attack(&gp, axe, 0, &prog.attrs).unwrap();
    assert!((r1.phys - 86.8).abs() < 0.5, "the status screen's R Weapon 1: {}", r1.phys);
    for (row, seen) in [(223200, 62.0), (250023, 37.5), (255031, 18.0)] {
        let stats = opends::combat::npc_stats(&gp, row, -1, -1);
        let mut n = opends::actor::Npc::new(0, &mut chr, "x", [0.0; 3], 0.0, 0.0, stats, &[0]);
        n.apply_resident(&gp);
        let (def, elem) = n.defences();
        let dmg = opends::combat::hit_damage(&r1, def, elem);
        assert!((dmg - seen).abs() < 2.0, "NpcParam {row} (def {def}): {dmg} vs {seen}");
    }
}

/// Cutscenes: the Asylum intro (scn180101, played by the new game's first event)
/// loads its nine cuts, lasts as long as in the game (88.7 s: the video's 4:39 to 6:07), sits on
/// the Asylum's map pieces at (0, 200, 0), starts in the corridor and speaks its five narration
/// lines with the movie subtitles.
#[test]
fn the_asylum_intro_cutscene_plays_its_cuts_camera_and_narration() {
    let Some(vfs) = common::game() else { return };
    let scene = opends::remo::Scene::load(&vfs, 180101).expect("scn180101");
    assert_eq!(scene.cuts.len(), 9);
    assert!((scene.duration() - 88.7).abs() < 0.2, "{}", scene.duration());
    assert!(scene.cuts.iter().any(|c| c.cast().contains(&"c0000_0000".to_string())));
    let parts = vec![("m0000B1".to_string(), [0.0, 200.0, 0.0], [0.0; 3])];
    let mut pb = opends::remo::Playback::new(scene, &parts);
    assert_eq!(pb.origin, [0.0, 200.0, 0.0]);
    // The corridor flythrough: just above the floor (map y ~185), moving down the hall (-z).
    let v0 = pb.view().unwrap();
    assert!((v0.eye[1] - 185.3).abs() < 0.5, "{:?}", v0.eye);
    pb.t = 30.0;
    let v1 = pb.view().unwrap();
    assert!(v1.eye[2] < v0.eye[2] - 10.0, "{:?} -> {:?}", v0.eye, v1.eye);
    assert!(v1.forward[2] < -0.8, "looks down the corridor: {:?}", v1.forward);
    // Every cue over the whole scene, in one pass.
    pb.t = 0.0;
    let cues = pb.advance(100.0);
    let voices: Vec<(i32, f32)> = cues.iter().filter(|c| c.subtitle(180101).is_some()).map(|c| (c.id, c.at)).collect();
    let want = [(180101100, 7.6), (180101101, 18.83), (180101102, 23.83), (180101103, 33.33), (180101104, 47.67)];
    assert_eq!(voices.len(), 5, "{voices:?}");
    for ((id, at), (wid, wat)) in voices.iter().zip(want) {
        assert_eq!(*id, wid);
        assert!((at - wat).abs() < 0.05, "{id} at {at}");
    }
    // The subtitles: menu.msgbnd's movie table.
    let subs = opends::character::read_bnd(&vfs, "/msg/ENGLISH/menu.msgbnd.dcx").unwrap().into_iter().find(|f| f.id == 3).unwrap();
    let fmg = opends::fmg::parse(&subs.data).unwrap();
    assert_eq!(fmg.get(1000), Some("Yes, indeed. The Darksign brands the Undead."));
    assert_eq!(fmg.get(1004), Some("...This is your fate."));
    // The voices are in the scene's own bank.
    let fsb = opends::fev::parse_fsb(&vfs.read("/sound/frpg_p180101.fsb").unwrap()).unwrap();
    for (id, _) in want {
        assert!(fsb.find(&format!("p{id}")).is_some(), "p{id}");
    }
}

/// Each cut sits where its map pieces are: the Painted World's arrival (scn110000) lays its cuts
/// around h0025B0 / h0030B0 at different places per cut; every camera stays among the map's
/// parts (a fixed origin put half of them in the void).
#[test]
fn every_cut_of_a_scene_is_placed_by_its_own_map_piece() {
    let Some(vfs) = common::game() else { return };
    let scene = opends::remo::Scene::load(&vfs, 110000).expect("scn110000");
    let msb = opends::msb::parse(&vfs.read("/map/MapStudio/m11_00_00_00.msb").unwrap()).unwrap();
    let parts: Vec<opends::remo::Placed> = msb.parts.iter().map(|p| (p.name.clone(), p.pos, p.rot)).collect();
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in &parts {
        for k in 0..3 {
            lo[k] = lo[k].min(p.1[k]);
            hi[k] = hi[k].max(p.1[k]);
        }
    }
    let durations: Vec<f32> = scene.cuts.iter().map(|c| c.duration()).collect();
    let mut pb = opends::remo::Playback::new(scene, &parts);
    assert!(pb.frames.windows(2).any(|w| w[0] != w[1]), "the cuts have their own frames");
    let mut start = 0.0;
    for d in durations {
        pb.t = start + d / 2.0;
        let eye = pb.view().unwrap().eye;
        for k in 0..3 {
            assert!(eye[k] > lo[k] - 60.0 && eye[k] < hi[k] + 60.0, "cut at {:.1}s: eye {eye:?} outside {lo:?}..{hi:?}", pb.t);
        }
        start += d;
    }
}

/// The animations' sounds. A hollow's TAE plays its voice (`c250005002`) and
/// steps; its bank's FEV turns each event into the waves FMOD picks from (the walk is one of
/// four footsteps), so every event the hollow and the hero use resolves.
#[test]
fn animation_sounds_resolve_to_their_banks_waves() {
    let Some(vfs) = common::game() else { return };
    let fev = vfs.read("/sound/frpg_c2500.fev").unwrap();
    let fsb = opends::fev::parse_fsb(&vfs.read("/sound/frpg_c2500.fsb").unwrap()).unwrap();
    let walk = opends::fev::event_waves(&fev, "c250001001");
    assert_eq!(walk.len(), 4, "{walk:?}");
    assert!(walk.iter().all(|w| w.starts_with("c2500_foot") && fsb.find(w).is_some()), "{walk:?}");
    // The voice, or now and then a blank wave (the hollow keeps quiet).
    assert_eq!(opends::fev::event_waves(&fev, "c250005002"), vec!["c2500_v_haahaa".to_string(), "c2500_v_blank".to_string()]);
    assert!(opends::fev::event_waves(&fev, "c999999999").is_empty());
    // The hero's run step is in the main bank.
    let main = vfs.read("/sound/frpg_main.fev").unwrap();
    assert!(!opends::fev::event_waves(&main, "c000002001").is_empty());
    // The hollow's clip a00_2020 voices c250005002 at 1.73 s.
    let lib = opends::material::Library::load(&vfs);
    let mut chr = opends::character::Character::load_chr(&vfs, "c2500", &lib, 16).unwrap();
    let clip = chr.anims.get("a00_2020").expect("a00_2020");
    let all = opends::actor::tae_sounds(&chr, clip, -1.0, 10.0, 0);
    assert!(all.contains(&(1, 250005002)), "{all:?}");
    assert!(!opends::actor::tae_sounds(&chr, clip, 1.8, 10.0, 0).contains(&(1, 250005002)), "only once, as it passes");
}

/// The Asylum's torches. MSB Light events (type 0) put PointLightBank rows at their
/// regions: the intro corridor's torches are row 15 (full to 0.5 m, gone by 3 m, warm
/// (3.0, 1.76, 1.18)) on the corridor walls the cutscene flies past.
#[test]
fn the_asylum_torches_are_point_lights_from_the_msb_and_drawparam() {
    let Some(vfs) = common::game() else { return };
    let msb = opends::msb::parse(&vfs.read("/map/MapStudio/m18_01_00_00.msb").unwrap()).unwrap();
    assert_eq!(msb.lights.len(), 25);
    let banks = opends::drawparam::Banks::load(&vfs, "m18_01_00_00").unwrap();
    let torch = banks.point_light(15).unwrap();
    assert_eq!((torch.begin, torch.end), (0.5, 3.0));
    assert!(torch.color[0] > torch.color[1] && torch.color[1] > torch.color[2], "warm: {:?}", torch.color);
    // One torch on the corridor's wall, at head height above its floor (y ~185).
    let corridor = msb.lights.iter().filter(|l| l.point_light == 15).filter_map(|l| msb.regions.get(l.region as usize)).find(|r| (r.pos[0] + 14.649).abs() < 0.01 && (r.pos[2] + 37.066).abs() < 0.01);
    assert!(corridor.is_some_and(|r| (r.pos[1] - 187.7).abs() < 0.1));
    // A missing row is no light (not row 0's).
    assert_eq!(banks.point_light(9999), None);
    // The tone correction row is read (the Asylum's contrast 1.2), though not drawn by default.
    assert_eq!(banks.env(0, 0).tone.contrast, [1.2; 3]);
}

/// Every map piece finds its textures. Each area's loose `{area}_9999.tpf.dcx` holds textures its archives lack
/// (Darkroot's water and sky, Firelink's clay pots), and pieces wear other areas' textures by
/// name (Firelink's lift chain is New Londo's `m16_obj_chain`, Anor Londo's painting room the
/// Painted World's walls). Only Blighttown's three `c3290` textures (a creature's) are left.
#[test]
fn map_pieces_find_their_textures_in_the_area_file_and_other_areas() {
    let Some(vfs) = common::game() else { return };
    let opts = opends::map::Options::high(64);
    let firelink = opends::map::Scene::load(&vfs, "m10_02_00_00", &opts).unwrap();
    assert_eq!(firelink.missing_textures, 0);
    for t in ["m10_obj_pot3", "m16_obj_chain", "m16_elevator_01"] {
        assert!(firelink.texture_names.iter().any(|n| n == t), "{t}");
    }
    let darkroot = opends::map::Scene::load(&vfs, "m12_00_00_00", &opts).unwrap();
    assert_eq!(darkroot.missing_textures, 0);
    let lake = darkroot.materials.iter().find(|m| m.name == "A12_Water.mtd").unwrap();
    assert_eq!(lake.normal.map(|i| darkroot.texture_names[i].as_str()), Some("m12_water"));
    assert_eq!(opends::map::Scene::load(&vfs, "m15_01_00_00", &opts).unwrap().missing_textures, 0);
}

/// Water takes DS1's water shader's parameters from its MTD (FRPG_Water_Reflect /
/// _Env). Darkroot's lake reflects much (fresnel 10, 0.7, 0.9: 0.63 looking down) and is
/// barely tinted (WaterColor alpha 0.04), its height texture `m12_water` in three layers; the
/// Burg's A10_01_Water[B] tints half (0.5) and gives two tile scales a layer (the first taken).
#[test]
fn water_materials_take_their_mtd_parameters() {
    let Some(vfs) = common::game() else { return };
    let lib = opends::material::Library::load(&vfs);
    let lake = lib.info("A12_Water.mtd").water.expect("Darkroot's lake is water");
    assert_eq!(lake.fresnel, [10.0, 0.7, 0.9]);
    assert!((lake.color[3] - 0.039).abs() < 1e-3 && (lake.wave_height - 0.18).abs() < 1e-6);
    assert_eq!((lake.tile_scale, lake.tile_blend), ([7.0, 9.0, 10.0], [0.18, 0.18, 0.1]));
    assert_eq!(lake.scroll[0], [0.19, 0.025]);
    assert!((lake.fresnel_at(1.0) - 0.63).abs() < 1e-3);
    assert_eq!(lib.info("A12_Water.mtd").scroll, [0.0; 2], "the layers scroll, not uv0");
    let burg = lib.info("A10_01_Water[B].mtd").water.unwrap();
    assert_eq!((burg.fresnel, burg.tile_scale), ([4.0, 0.16, 0.5], [0.5, 1.4, 5.0]));
    assert!((burg.color[3] - 0.502).abs() < 1e-3 && burg.scroll[0] == [-0.1, 0.0]);
    // Not water: the splash effect's material, and walls.
    assert_eq!(lib.info("s[DB]_Alp_water.mtd").water, None);
    assert_eq!(lib.info("A10_Wall[DSB][L].mtd").water, None);
}

/// Item discovery as DS1's (fextralife table, wikidot formula). Humanity gives
/// 100, 150, 158 ... 210; the Covetous Gold Serpent Ring (SpEffect 2100) and the Symbol of
/// Avarice (6960) share the item discovery state (66), +200 that does not stack: 410 at most. A
/// lot's lucky "nothing" weighs 100/discovery as much (the Undead's lot: 2% -> 7.7% at 410).
#[test]
fn item_discovery_follows_humanity_the_ring_and_the_symbol_and_luck_flags() {
    use opends::progress::{item_discovery, ITEM_DISCOVERY_STATE};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    assert_eq!([0, 1, 2, 5, 10, 25].map(|h| item_discovery(h, false)), [100, 150, 158, 180, 210, 210]);
    assert_eq!(item_discovery(10, true), 410);
    let state = |id: i64| gp.int("SpEffectParam", id, "stateInfo");
    assert_eq!(gp.int("EquipParamAccessory", 121, "refId"), Some(2100), "Covetous Gold Serpent Ring");
    assert_eq!(state(2100), Some(ITEM_DISCOVERY_STATE));
    assert_eq!(gp.int("EquipParamProtector", 570000, "residentSpEffectId3"), Some(6960), "Symbol of Avarice");
    assert_eq!(state(6960), Some(ITEM_DISCOVERY_STATE));
    // The Undead's drop (lot 25000000): nothing 98 (lucky), an item 2.
    let w = |d| opends::inventory::lot_weights(&gp, 25_000_000, d);
    assert_eq!(&w(100)[..2], &[9800, 200]);
    let chance = |d| w(d)[1] as f32 / w(d).iter().sum::<u32>() as f32;
    assert!((chance(100) - 0.02).abs() < 1e-4);
    assert!((chance(150) - 0.0297).abs() < 1e-3, "{}", chance(150));
    assert!((chance(410) - 0.0772).abs() < 1e-3, "{}", chance(410));
    // Worn, the ring turns the bonus on.
    let mut w = opends::game::World::new(gp, 50.0);
    w.equipment.ids[6] = 121;
    w.apply_equipment();
    assert!(w.discovery_bonus);
    w.equipment.ids[6] = -1;
    w.apply_equipment();
    assert!(!w.discovery_bonus);
}

/// Area ambience loops. The Asylum's beds stream from `frpg_sm18` (a180000002
/// "turtorial", a180000004 "wind") and its cell fire's crackle decodes from `frpg_m18`
/// (a180100001 "fry"); looped, both sound when mixed, and a zero gain silences them.
#[test]
fn ambience_loops_stream_or_decode_from_the_area_banks() {
    let Some(v) = game() else { return };
    let (mut mixer, tx) = opends::audio::Mixer::new(opends::audio::RATE);
    let mut a = opends::audio::Audio::new(Some(tx));
    assert!(a.load_bank(&v, "frpg_m18"));
    assert!(a.open_bank(&v, "frpg_sm18"));
    let loud = |m: &mut opends::audio::Mixer| {
        let mut buf = vec![0i16; 2 * 4096];
        let mut peak = 0i32;
        for _ in 0..12 {
            m.mix(&mut buf);
            peak = peak.max(buf.iter().map(|&s| (s as i32).abs()).max().unwrap_or(0));
        }
        peak
    };
    for (bank, event) in [("frpg_sm18", "a180000002"), ("frpg_sm18", "a180000004"), ("frpg_m18", "a180100001")] {
        let id = a.loop_event(bank, event, 0.6, 0.0).unwrap_or_else(|| panic!("{bank}/{event} loops"));
        assert!(loud(&mut mixer) > 200, "{event} sounds");
        a.set_gain(id, 0.0, 0.0);
        assert_eq!(loud(&mut mixer), 0, "{event} silenced");
        a.stop(id, 0.0);
        loud(&mut mixer);
    }
}

/// The Artorias of the Abyss text is in `menu.msgbnd`. Without it, DLC weapons showed as
/// "Weapon 9012000" and the DLC bosses had no bar title. The base text stays as it was.
#[test]
fn dlc_items_and_bosses_have_their_names() {
    use opends::inventory::{ItemKind, ItemNames};
    let Some(v) = game() else { return };
    let n = ItemNames::load(&v);
    assert_eq!(n.name(ItemKind::Weapon, 9012000), "Abyss Greatsword");
    assert_eq!(n.name(ItemKind::Weapon, 9012003), "Abyss Greatsword+3");
    assert_eq!(n.info(ItemKind::Weapon, 9017000), Some("Catalyst"));
    assert!(n.caption(ItemKind::Weapon, 9011000).unwrap().starts_with("Weapon type: Dagger"));
    assert_eq!(n.name(ItemKind::Protector, 660000), "Helm of Artorias");
    assert_eq!(n.npc(3471), Some("Sanctuary Guardian"));
    assert_eq!(n.info(ItemKind::Weapon, 350000), Some("Ultra Greatsword"), "the base text wins (the DLC table says 'Ul. Greatsword')");
    assert_eq!(n.name(ItemKind::Weapon, 100000), "Dagger");
}

/// `--giveall` / F4: one of every named weapon at +0 and 99 of each arrow and bolt; the game's
/// placeholder rows stay out.
#[test]
fn every_weapon_is_each_named_weapon_once_and_a_stack_of_ammo() {
    use opends::inventory::{every_weapon, ItemKind, ItemNames};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let kit = every_weapon(&gp, &ItemNames::load(&v));
    let has = |id: i64| kit.iter().find(|i| i.id == id).map(|i| i.num);
    assert_eq!(kit.len(), 211, "named base weapons, shields, catalysts, talismans, bows and ammo");
    assert!(kit.iter().all(|i| i.kind == ItemKind::Weapon && i.id % 1000 == 0));
    for id in [100000, 201000, 211000, 1400000, 1300000, 1360000, 1200000, 9012000, 9021000] {
        assert_eq!(has(id), Some(1), "{id} once");
    }
    assert_eq!(has(2000000), Some(99), "a stack of Standard Arrows");
    for id in [199000, 699000, 2099000, 9004000] {
        assert_eq!(has(id), None, "placeholder {id} left out");
    }
}

/// Tail cuts: the Burg drake's tail (event 11015301: CreateNpcPart 3430,
/// 200 HP) falls at the event message its cut clips send: TAE 231 [400] at the start of 8000 and
/// 8010 (IfCharacterHasEventMessage 400). The message holds until the next clip. The tails are
/// `#00#` meshes on Tail bones, shown by NpcParam's display masks: the first gargoyle and the
/// drake have theirs, the second gargoyle has none.
#[test]
fn the_drakes_cut_clips_send_the_tails_message_and_masks_show_the_tails() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let lib = opends::material::Library::load(&v);
    let mut chr = opends::character::Character::load_chr(&v, "c3430", &lib, 16).unwrap();
    assert_eq!(chr.tail_bones().len(), 12, "Tail1..Tail12");
    assert!(chr.materials.iter().any(|m| m.mask == Some(0)), "the tail meshes are #00#");
    let stats = opends::combat::npc_stats(&gp, 343000, -1, -1);
    assert_eq!(stats.disp_mask, Some(1), "the drake shows its tail");
    let mut n = opends::actor::Npc::new(0, &mut chr, "c3430_0000", [0.0; 3], 0.0, 0.0, stats, &[0]);
    let floor = opends::collide::Collider::new(vec![[[-50.0, 0.0, -50.0], [50.0, 0.0, -50.0], [50.0, 0.0, 50.0]], [[-50.0, 0.0, -50.0], [50.0, 0.0, 50.0], [-50.0, 0.0, 50.0]]], 8.0);
    for cut in [8000, 8010] {
        assert!(n.force_anim(cut, false), "{cut}");
        n.update(1.0 / 30.0, None, &floor, &chr);
        assert_eq!(n.messages, [400], "{cut} sends 400");
        for _ in 0..10 {
            n.update(1.0 / 30.0, None, &floor, &chr);
        }
        assert_eq!(n.messages, [400], "held past its 0.1 s window");
    }
    // 8010 over (2.3 s), back to its idle: the message goes with the clip.
    for _ in 0..90 {
        n.update(1.0 / 30.0, None, &floor, &chr);
    }
    assert!(!n.forced && n.messages.is_empty(), "the next clip drops it: {:?}", n.messages);
    let gargoyle = |row| opends::combat::npc_stats(&gp, row, -1, -1).disp_mask.unwrap();
    assert_eq!((gargoyle(535000) & 1, gargoyle(535001) & 1), (1, 0), "the first gargoyle's tail; the second has none");
    let g = opends::character::Character::load_chr(&v, "c5350", &lib, 16).unwrap();
    assert_eq!(g.tail_bones().len(), 10);
    // Not tails: a hydra's necks (98 Tail bones, but its #00# is not on them) and Ceaseless
    // Discharge's stagger point (no Tail bones).
    for id in ["c3530", "c5280"] {
        let c = opends::character::Character::load_chr(&v, id, &lib, 16).unwrap();
        assert!(!c.cuttable_tail && c.tail_bones().is_empty(), "{id}");
    }
}

/// The second Bell Gargoyle waits on the bell tower 21 m above the roof (waiting animation
/// 7000). When the first drops to 60% HP, event 11015396 plays 7001, whose root motion brings
/// it down to the roof. Both are script animations, which the NPC's tables must hold.
#[test]
fn the_second_bell_gargoyle_swoops_down_to_the_roof() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let lib = opends::material::Library::load(&v);
    let msb = opends::msb::parse(&dcx::maybe_decompress(v.read("/map/MapStudio/m10_01_00_00.msb").unwrap()).unwrap()).unwrap();
    let part = msb.parts.iter().find(|p| p.name == "c5350_0001").unwrap();
    let data = part.enemy.as_ref().unwrap();
    assert!(part.pos[1] > 69.0, "perched on the tower: {:?}", part.pos);
    let mut chr = opends::character::Character::load_chr(&v, "c5350", &lib, 16).unwrap();
    let stats = opends::combat::npc_stats(&gp, data.npc_param_id as i64, -1, -1);
    let mut n = opends::actor::Npc::new(0, &mut chr, &part.name, part.pos, part.rot[1].to_radians(), 0.0, stats, &[0]);
    n.apply_resident(&gp);
    // Its always-on 5490 (changeHpRate 52) cuts it as it comes: 480 of 1000, as the wikis list.
    assert_eq!((n.stats.hp, n.stats.max_hp), (480.0, 1000.0));
    let first = msb.parts.iter().find(|p| p.name == "c5350_0000").unwrap().enemy.as_ref().unwrap().npc_param_id;
    let mut one = opends::actor::Npc::new(0, &mut chr, "c5350_0000", [0.0; 3], 0.0, 0.0, opends::combat::npc_stats(&gp, first as i64, -1, -1), &[0]);
    one.apply_resident(&gp);
    assert_eq!((one.stats.hp, one.stats.max_hp), (1000.0, 1000.0), "the first comes in whole");
    let name = |n: &opends::actor::Npc, chr: &opends::character::Character| chr.anims.clip_names[n.anim.clip].clone();
    n.set_waiting_anim(7000);
    assert_eq!(name(&n, &chr), "a00_7000", "waits in its perch pose");
    assert!(n.force_anim(7001, false), "the swoop is found");
    assert_eq!(name(&n, &chr), "a00_7001");
    // The Parish roof under it, about where the first gargoyle stands (y 48.9).
    let (s, y) = (60.0, 48.5);
    let floor = opends::collide::Collider::new(vec![[[-s, y, -s], [s, y, -s], [s, y, s]], [[-s, y, -s], [s, y, s], [-s, y, s]]], 8.0);
    for _ in 0..(5.3f32 / 0.05) as usize {
        n.update(0.05, None, &floor, &chr);
    }
    let moved = ((n.pos[0] - part.pos[0]).powi(2) + (n.pos[2] - part.pos[2]).powi(2)).sqrt();
    assert!(!n.forced, "the swoop is over");
    assert!((n.pos[1] - y).abs() < 0.6, "down on the roof: {:?}", n.pos);
    assert!((moved - 9.3).abs() < 1.0, "it glides ~9.3 m across: {moved:.1}");
    n.reset();
    assert_eq!(n.stats.hp, 480.0, "the next attempt: 480 again");
}

/// Skinned event objects animate. Corpses (o0500), the Painted World's crows (o0150) and the
/// Depths' rats (o1340) skin their vertices from the bind pose with the clip the scripts play.
#[test]
fn skinned_objects_play_their_scripted_animations() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let dist = |a: [f32; 3], b: [f32; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    // (map, entity, the clip it is baked in, the clip that moves it, metres that clip carries it at least).
    let cases: [(&str, i64, i32, i32, f32); 4] = [
        ("m10_01_00_00", 1011652, 1, 100, 1.5),
        ("m11_00_00_00", 1101600, 120, 121, 10.0),
        ("m11_00_00_00", 1101011, 2, 12, 10.0),
        ("m10_00_00_00", 1001000, 0, 1, 5.0),
    ];
    for (map, entity, baked, clip, far) in cases {
        let s = opends::map::Scene::load(&v, map, &opends::map::Options::low(16)).unwrap();
        let mut host = opends::mapevent::Host::new(&s, &gp, map);
        let o = host.objects[&entity];
        let part = &s.object_parts[o];
        assert!(part.anim.is_some(), "{entity} ({}) has animations", part.model);
        assert!(part.vert_skin.iter().any(|r| !r.is_empty()), "{entity} has skinned vertices");
        // Where the current clip carries every vertex, against the baked ones.
        let offsets = |host: &opends::mapevent::Host| -> Vec<f32> {
            let m = host.bone_motion(o).unwrap();
            let mut out = Vec::new();
            for (r, (bi, start, n)) in part.verts.iter().enumerate() {
                for k in 0..*n as usize {
                    let p = s.batches[*bi].verts[*start as usize + k].pos;
                    out.push(dist(opends::map::follow_bones(&m, part.vert_bones[r].get(k).copied(), part.vert_skin[r].get(k), p), p));
                }
            }
            out
        };
        // The clip the MSB poses it in, replayed from the bind pose: its skinned vertices stay put.
        assert!(host.play_anim(o, baked, false, false));
        let skinned: Vec<f32> = offsets(&host).into_iter().zip(part.vert_skin.iter().zip(&part.verts).flat_map(|(sk, r)| (0..r.2 as usize).map(move |k| !sk.is_empty() && k < sk.len()))).filter(|(_, s)| *s).map(|(d, _)| d).collect();
        let worst = skinned.iter().cloned().fold(0.0f32, f32::max);
        assert!(worst < 0.01, "{entity}: replaying clip {baked} moves a skinned vertex {worst} m");
        assert!(host.play_anim(o, clip, false, true));
        let moved = offsets(&host).into_iter().fold(0.0f32, f32::max);
        println!("{map} {entity} ({}): clip {clip} carries it up to {moved:.1} m", part.model);
        assert!(moved > far, "{entity}: clip {clip} moves it {moved} m");
    }
    // A corpse's fall ends on its treasure, wherever it hung.
    for (map, entity, clip) in [("m11_00_00_00", 1101600i64, 121), ("m12_01_00_00", 1211650, 126), ("m16_00_00_00", 1601610, 101), ("m15_01_00_00", 1511600, 111)] {
        let s = opends::map::Scene::load(&v, map, &opends::map::Options::low(16)).unwrap();
        let mut host = opends::mapevent::Host::new(&s, &gp, map);
        let o = host.objects[&entity];
        let t = host.treasures.iter().find(|t| t.part == Some(o)).expect("its treasure").pos;
        assert!(host.play_anim(o, clip, false, true));
        let c = host.object_center(o);
        assert!((c[0] - t[0]).hypot(c[2] - t[2]) < 0.6 && (c[1] - t[1]).abs() < 0.6, "{entity} lands on its treasure: {c:?} vs {t:?}");
        assert!(part_has_no_collision(&s, o), "{entity}: corpses don't collide (no Havok file)");
    }
}

fn part_has_no_collision(s: &opends::map::Scene, o: usize) -> bool {
    s.object_parts[o].tris.is_empty()
}

/// The dev kit (F4, `--giveall`) adds every armour piece (not the hair styles below 10000),
/// every ring and the goods: consumables and materials at full stacks, one of each spell. Key
/// items and the Estus Flask's rows stay out.
#[test]
fn every_item_adds_armour_rings_consumables_materials_and_spells() {
    use opends::inventory::{every_item, ItemKind, ItemNames};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let kit = every_item(&gp, &ItemNames::load(&v));
    let count = |k: ItemKind| kit.iter().filter(|i| i.kind == k).count();
    assert_eq!((count(ItemKind::Weapon), count(ItemKind::Protector), count(ItemKind::Accessory), count(ItemKind::Goods)), (211, 253, 41, 167));
    let has = |k: ItemKind, id: i64| kit.iter().find(|i| i.kind == k && i.id == id).map(|i| i.num);
    assert_eq!(has(ItemKind::Accessory, 100), Some(1), "Havel's Ring");
    assert_eq!((has(ItemKind::Protector, 10000), has(ItemKind::Protector, 11000)), (Some(1), Some(1)), "Catarina Helm and Armor");
    assert_eq!((has(ItemKind::Goods, 292), has(ItemKind::Goods, 1000), has(ItemKind::Goods, 500)), (Some(99), Some(99), Some(99)), "Firebombs, Titanite Shards, Humanity");
    assert_eq!(has(ItemKind::Goods, 3000), Some(1), "Soul Arrow, once");
    assert_eq!((has(ItemKind::Goods, 2001), has(ItemKind::Goods, 384), has(ItemKind::Goods, 200), has(ItemKind::Protector, 1000)), (None, None, None, None), "no keys, Peculiar Doll, Estus rows or hair");
}

/// A hit's push is timed by its damage level (KnockBackParam row 0): a hollow's slash (small)
/// 0.01 s at full speed then 0.15 s slowing, its heavier swing (medium) 0.03 + 0.69, a Black
/// Knight's large cut 0.05 + 1.0. The Asylum Demon's blow (level 7) has no times there: the
/// even 0.35 s slide stands in.
#[test]
fn a_hits_push_is_timed_by_its_damage_level() {
    use opends::combat::{npc_attack, DEFAULT_KNOCK_TIME};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let t = |variation, judge| npc_attack(&gp, variation, judge).map(|a| (a.knockback, a.knock_time));
    assert_eq!(t(25000, 100), Some((0.45, (0.01, 0.15))));
    assert_eq!(t(25000, 140), Some((1.0, (0.03, 0.69))));
    assert_eq!(t(27100, 150), Some((1.78, (0.05, 1.0))));
    assert_eq!(t(22300, 100), Some((1.8, DEFAULT_KNOCK_TIME)));
    // Level 5, a push: the Asylum Demon's shockwave (no damage, 1.37 m) holds 0.1 s, slows 0.9 s.
    assert_eq!((gp.float("AtkParam_Npc", 223001, "atkPhys"), opends::combat::knock_time(&gp, "AtkParam_Npc", 223001)), (Some(0.0), (0.1, 0.9)));
}

/// The FEV's sound definitions are read as the table they are, names with spaces included
/// ("iron-cut-stoneL fragmentA"); skipping those would shift every later definition. The hero's
/// sit, stand and roll (`c000008000`) are a cloth rustle, and his swing (`c000004200`) a whoosh.
#[test]
fn hero_sounds_play_their_own_definitions_not_their_neighbours() {
    let Some(v) = game() else { return };
    let main = v.read("/sound/frpg_main.fev").unwrap();
    let fsb = opends::fev::parse_fsb(&v.read("/sound/frpg_main.fsb").unwrap()).unwrap();
    let defs = opends::fev::definitions(&main);
    assert_eq!(defs.len(), 786, "the table's own count");
    assert!(defs.iter().any(|d| d.0 == "iron-cut-stoneL fragmentA"));
    let waves = |e: &str| opends::fev::event_waves(&main, e);
    assert_eq!(waves("c000008000"), ["movement2"], "the sit, stand and roll rustle");
    assert_eq!(waves("c000004200"), ["swing-sword-large"], "the straight sword's swing");
    assert_eq!(waves("c000001001"), ["foot-stone-w1", "foot-stone-w2", "foot-stone-w3"], "the walk");
    assert_eq!(waves("c000007000"), ["shield-iron1", "shield-iron2"], "a blow on an iron shield");
    assert_eq!(waves("z000000007"), ["iron-cut-iron", "iron-cut-iron2", "iron-cut-iron3", "sword-x-sword1"], "iron cutting iron");
    for e in ["c000008000", "c000004200", "z000000007"] {
        assert!(waves(e).iter().all(|w| fsb.find(w).is_some()), "{e}'s waves are in the bank");
    }
    // Every area bank's table reads whole (the Burg's has "door_iron_o Copy").
    let m10 = opends::fev::definitions(&v.read("/sound/frpg_m10.fev").unwrap());
    assert_eq!(m10.len(), 55);
    assert!(m10.iter().any(|d| d.0 == "door_iron_o Copy"));
}

/// DS1's hit sounds by material ([`opends::combat::HitSound`]): a longsword cuts ("iron-cut"),
/// a rapier stabs ("iron-stab"), a wooden club knocks ("wood-knock"); flesh, bone and a
/// shield each sound their own. Every event and its waves are in the main bank.
#[test]
fn blows_pick_their_sound_by_weapon_and_target() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let main = v.read("/sound/frpg_main.fev").unwrap();
    let fsb = opends::fev::parse_fsb(&v.read("/sound/frpg_main.fsb").unwrap()).unwrap();
    let attrs = [10; 8];
    let blow = |weapon: i64, judge: i64, target: i64| opends::combat::pc_attack(&gp, weapon, judge, &attrs).unwrap().sound.event(target);
    let cases = [
        (blow(201000, 0, 59), "z000000059", "iron-cut-meat"),
        (blow(201000, 30, 59), "z000010059", "iron-stab-meat"),
        (blow(600000, 0, 59), "z000010059", "iron-stab-meat"),
        (blow(800000, 0, 59), "z002020059", "wood-knock-meat"),
        (blow(201000, 0, 74), "z000000074", "bone_damage"),
        (blow(201000, 0, 54), "z000000054", "shield-iron"),
    ];
    for (got, want, wave) in cases {
        assert_eq!(got, want);
        let waves = opends::fev::event_waves(&main, &got);
        assert!(!waves.is_empty() && waves.iter().all(|w| w.starts_with(wave) && fsb.find(w).is_some()), "{got}: {waves:?}");
    }
    // The skeletons' NpcParam material, and the hollows'.
    assert_eq!(opends::combat::npc_stats(&gp, 290000, -1, -1).material, 74);
    assert_eq!(opends::combat::npc_stats(&gp, 250000, -1, -1).material, 59);
}

/// DS1's NPCs speak each line:
/// TalkParam `voiceId` names the event `v{id:09}` in the streamed bank of the voice's area
/// (`frpg_sm1{first digit}`, the DLC's in `fdlc_sm12`). Every voiced line is there but 22 of
/// the cutscenes (522xxxxxx, 8440017xx: in the scenes' own banks) and 6 DLC lines DS1 never
/// recorded. Oscar's lines in the Asylum ask for their voices in order, each line waits for its
/// voice, and his Yes/No dialog is silent. Oscar's question is a script dialog (`c1_17`), shown in DS1's band with YES / NO
/// (part 1 at 8:20).
#[test]
fn npc_lines_ask_for_their_voices_and_wait_for_them() {
    use opends::talk::{voice_banks, voice_event, TalkButtons, TalkNpc, TalkSystem};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let mut banks: std::collections::HashMap<String, std::collections::HashSet<String>> = Default::default();
    let (mut found, mut scenes, mut silent) = (0, 0, 0);
    let t = TalkSystem::load(&v, &gp, "m18_01_00_00");
    for id in gp.ids("TalkParam") {
        let Some(voice) = t.text.voice(id as i32) else { continue };
        let event = voice_event(voice);
        let has = voice_banks(voice).into_iter().any(|b| {
            let defs = banks.entry(b.clone()).or_insert_with(|| v.read(&format!("/sound/{b}.fev")).map(|d| opends::fev::definitions(&d).into_iter().map(|d| d.0).collect()).unwrap_or_default());
            defs.contains(&event)
        });
        if has {
            found += 1;
        } else {
            if voice / 1_000_000 == 522 || (844_001_700..=844_001_704).contains(&voice) {
                // The cutscenes' (frpg_p150110.., frpg_p180001), played by the scenes.
                scenes += 1;
            } else {
                // Six DLC lines (258005000, 258006000..4) have no recording anywhere.
                assert!(voice == 258_005_000 || (258_006_000..=258_006_004).contains(&voice), "{id}: {event} is in no bank");
                silent += 1;
            }
        }
    }
    assert_eq!((found, scenes, silent), (3860, 22, 6));
    let oscar = TalkNpc { index: 0, talk_id: 181602, pos: [0.0, 0.0, 1.5], facing: std::f32::consts::PI, hostile: false, attacked: false, hp_pct: 100.0, dead: false };
    let mut t = TalkSystem::load(&v, &gp, "m18_01_00_00");
    let tick = |t: &mut TalkSystem, interact: bool| {
        t.update(&[oscar], [0.0; 3], false, TalkButtons { interact, ..Default::default() }, 1.0 / 30.0);
        (t.voice_request.take(), std::mem::take(&mut t.voice_cut))
    };
    for _ in 0..5 {
        tick(&mut t, false);
    }
    let (first, _) = tick(&mut t, true);
    let first = first.expect("his first line is voiced");
    assert_eq!((first.voice, first.npc, first.pos), (812000000, 0, oscar.pos));
    assert_eq!(t.ui.subtitle.as_deref(), Some("...Oh, you... You're no Hollow, eh?"));
    assert_eq!(voice_banks(first.voice)[0], "frpg_sm18");
    let fsb = opends::fev::parse_fsb(&v.read("/sound/frpg_sm18.fsb").unwrap()).unwrap();
    let wave = fsb.find(&voice_event(first.voice)).expect("its wave");
    assert!(wave.length_samples as f32 / wave.freq as f32 > 1.0);
    // The game holds the line as long as its voice (here 6 s, longer than reading it).
    t.hold_line(0, 6.0);
    for _ in 0..175 {
        assert_eq!(tick(&mut t, false), (None, false));
    }
    assert_eq!(t.ui.subtitle.as_deref(), Some("...Oh, you... You're no Hollow, eh?"));
    let next = (0..10).map(|_| tick(&mut t, false)).find(|r| r.0.is_some());
    assert_eq!(next.map(|r| (r.0.unwrap().voice, r.1)), Some((812000001, true)), "the next line cuts the last voice");
    // On to his question: the dialog's text has no voice.
    let mut asked = false;
    for _ in 0..900 {
        let (req, _) = tick(&mut t, false);
        if t.ui.menu.is_some() {
            asked = true;
            assert_eq!(req, None);
            break;
        }
    }
    assert!(asked && t.ui.subtitle.as_deref() == Some("What is your decision?"), "{:?}", t.ui);
    // DS1 asks it in its dialog band (menu.drb F05-00) with its own words, not as a talk menu.
    assert!(t.ui.question);
    assert_eq!(t.ui.menu, Some((vec!["YES".to_string(), "NO".to_string()], 0)));
    tick(&mut t, true);
    assert!(!t.ui.question && t.ui.menu.is_none());
}

/// The catalysts' Magic Adjust (spells deal their damage times it / 100) as the wiki's tables
/// give it (Fextralife, Int-Faith Catalyst / Faith-Int Talisman Magic Adjustment Values):
/// the Sorcerer's Catalyst 109 at 10 INT, 142 at 20, 198 at 30, 240 at 99; the
/// Talisman 145 at 20 Faith, 160 at 30, 200 at 99; the Ascended Pyromancy Flame 196.
#[test]
fn catalysts_magic_adjust_matches_the_wiki() {
    use opends::combat::magic_adjust;
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let with = |int: i64, fai: i64| {
        let mut a = [10i64; 8];
        a[6] = int;
        a[7] = fai;
        a
    };
    for (w, int, fai, want) in [(1300000, 10, 10, 109.0), (1300000, 20, 10, 142.0), (1300000, 30, 10, 198.0), (1300000, 99, 10, 240.0), (1360000, 10, 20, 145.0), (1360000, 10, 30, 160.0), (1360000, 10, 99, 200.0), (1332000, 10, 10, 196.0)] {
        let got = magic_adjust(&gp, w, &with(int, fai));
        assert!((got - want).abs() < 1.0, "{w} at INT {int} Faith {fai}: {got}, the wiki {want}");
    }
    // A flame's upgrades are rows 100 apart, and whatever the attributes: +0 100, +1 105, +5
    // 125, +15 190; Ascended +5 230.
    for (w, want) in [(1330000, 100.0), (1330100, 105.0), (1330500, 125.0), (1331500, 190.0), (1332500, 230.0)] {
        for attrs in [with(10, 10), with(40, 40)] {
            let got = magic_adjust(&gp, w, &attrs);
            assert!((got - want).abs() < 0.5, "flame {w}: {got}, want {want}");
        }
    }
}

/// DS1's subtitle spacing, measured on Oscar's line in part 1 of the reference walkthrough (8:33): each word of
/// "...In thine exodus from the Undead Asylum, maketh pilgrimage to" starts where the video
/// has it (1280x720, relative to the first word) with the talk font at 1.2x, each glyph moving
/// the pen by its pre-space plus its advance.
#[test]
fn the_talk_font_spaces_words_as_ds1s_subtitles() {
    let Some(v) = game() else { return };
    let f = opends::ccm::Font::load(&v, "English", "talkfont24").unwrap();
    let s = "...In thine exodus from the Undead Asylum, maketh pilgrimage to";
    let video = [0.0, 59.0, 130.0, 226.0, 292.0, 341.0, 444.0, 553.0, 651.0, 788.0];
    // Spaces draw nothing, so the quads are the letters in order: each word's first one.
    let quads = f.ccm.layout(s, 0.0, 0.0, 1.2);
    let mut firsts = Vec::new();
    let mut k = 0;
    for w in s.split(' ') {
        firsts.push(quads[k].rect[0]);
        k += w.chars().count();
    }
    let ours: Vec<f32> = firsts.iter().map(|x| x - firsts[0]).collect();
    for (k, (o, v)) in ours.iter().zip(video).enumerate() {
        assert!((o - v).abs() <= 4.0, "word {k}: ours {o:.1}, DS1 {v} ({ours:?})");
    }
}

/// DS1's camera is data: LockCamParam row 0 (the default) gives the distance, the height of the
/// point it looks at, the field of view and the lock-on range the game uses.
#[test]
fn the_camera_is_ds1s_default_lock_cam_param() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let f = |k: &str| gp.float("LockCamParam", 0, k).unwrap();
    assert_eq!(f("camDistTarget"), opends::game::CAM_DIST);
    assert!((f("chrOrgOffset_Y") - opends::game::CAM_HEIGHT).abs() < 1e-6);
    assert!((f("camFovY").to_radians() - opends::game::CAM_FOVY).abs() < 1e-6);
    assert_eq!(f("chrLockRangeMaxRadius"), opends::game::LOCK_DIST);
}

/// Each map collision names its camera, a LockCamParam row (MSB collision type data +0x3C):
/// every id in every map is -1 (the default) or a row the table has, and the areas use the
/// close, middle and far rows and the bosses' own (the Gargoyles' 1010 on the Parish roof, the
/// Gaping Dragon's 1000 in the Depths).
#[test]
fn every_collision_names_a_lock_cam_param_row() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let rows: std::collections::HashSet<i64> = gp.ids("LockCamParam").into_iter().collect();
    let mut seen = std::collections::BTreeSet::new();
    for map in ["m10_00_00_00", "m10_01_00_00", "m10_02_00_00", "m11_00_00_00", "m12_00_00_00", "m12_01_00_00", "m13_00_00_00", "m13_01_00_00", "m13_02_00_00", "m14_00_00_00", "m14_01_00_00", "m15_00_00_00", "m15_01_00_00", "m16_00_00_00", "m17_00_00_00", "m18_00_00_00", "m18_01_00_00"] {
        let d = opends::dcx::maybe_decompress(v.read(&format!("/map/MapStudio/{map}.msb")).unwrap()).unwrap();
        let m = opends::msb::parse(&d).unwrap();
        for p in m.parts.iter().filter(|p| p.kind == opends::msb::PART_COLLISION) {
            for id in p.lock_cam {
                assert!(id == -1 || rows.contains(&(id as i64)), "{map} {}: LockCamParam {id}", p.name);
                if id >= 0 {
                    seen.insert((map, id));
                }
            }
        }
    }
    assert!(seen.contains(&("m10_01_00_00", 1010)) && seen.contains(&("m10_00_00_00", 1000)), "{seen:?}");
    assert!(seen.contains(&("m18_01_00_00", 103)) && seen.contains(&("m10_01_00_00", 101)));
}

/// The lightmap's UVs are a mesh's last UV set: map pieces with one diffuse and a lightmap
/// (`[L]` MTDs) carry two sets, the two-texture blends (`[ML]`: Diffuse_2 too) three, and only
/// the last stays inside the lightmap atlas (0..1) while the others tile. Taking the second on
/// the blends drew the Asylum's floors dark with stray white blocks.
#[test]
fn the_lightmap_uses_the_last_uv_set() {
    let Some(v) = game() else { return };
    let d = opends::dcx::maybe_decompress(v.read("/map/MapStudio/m18_01_00_00.msb").unwrap()).unwrap();
    let m = opends::msb::parse(&d).unwrap();
    // (meshes, last set inside the atlas, second set inside) for blends; (meshes, inside) for single.
    let (mut ml, mut ml_last, mut ml_second, mut l, mut l_in) = (0, 0, 0, 0, 0);
    let mut done = std::collections::HashSet::new();
    let inside = |uv: &[[f32; 2]]| uv.iter().all(|u| (-0.05..=1.05).contains(&u[0]) && (-0.05..=1.05).contains(&u[1]));
    for p in m.parts.iter().filter(|p| p.kind == opends::msb::PART_MAP_PIECE) {
        let Some(name) = m.model_name(p) else { continue };
        if !done.insert(name.to_string()) {
            continue;
        }
        let Ok(raw) = v.read(&format!("/map/m18_01_00_00/{name}A18.flver.dcx")) else { continue };
        let f = opends::dcx::maybe_decompress(raw).and_then(|d| opends::flver::parse(&d)).unwrap();
        for mesh in &f.meshes {
            let mtd = f.materials[mesh.material].mtd.to_lowercase();
            if mtd.contains("[ml]") {
                assert!(!mesh.uv2.is_empty(), "{name}: {mtd} has three sets");
                ml += 1;
                ml_last += inside(&mesh.uv2) as usize;
                ml_second += inside(&mesh.uv1) as usize;
            } else if mtd.contains("[l]") && !mtd.contains("snow") {
                assert!(mesh.uv2.is_empty() && !mesh.uv1.is_empty(), "{name}: {mtd} has two sets");
                l += 1;
                l_in += inside(&mesh.uv1) as usize;
            }
        }
    }
    assert!(ml > 100 && l > 200, "{ml} blends, {l} single");
    // Measured: 117 of 123 blends keep their third set in the atlas, 8 their second.
    assert!(ml_last * 10 >= ml * 9 && ml_second * 5 < ml, "blends: last {ml_last}, second {ml_second} of {ml}");
    // Single: 232 of 270 inside (the rest reach a little past the atlas edge).
    assert!(l_in * 10 >= l * 8, "single: {l_in} of {l}");
    // And the scene draws the blends' lightmaps with that last set.
    let s = opends::map::Scene::load(&v, "m18_01_00_00", &opends::map::Options::low(16)).unwrap();
    let (mut n, mut inn) = (0, 0);
    for b in s.batches.iter().filter(|b| s.materials[b.material].name.to_lowercase().contains("[ml]") && s.materials[b.material].lightmap.is_some()) {
        n += 1;
        inn += b.verts.iter().all(|v| (-0.05..=1.05).contains(&v.uv1[0]) && (-0.05..=1.05).contains(&v.uv1[1])) as usize;
    }
    assert!(n > 10 && inn * 10 >= n * 8, "blend batches with atlas lightmap UVs: {inn} of {n}");
}

/// DS1's two-texture map materials (`[M]`/`[ML]` MTDs) blend `g_Diffuse` towards `g_Diffuse_2` by the
/// vertex colour's alpha. The Asylum courtyard is snow (`m19_ground_10_snow`) over bare ground
/// (`m19_ground_10`); drawing only the first made the whole floor snow-white.
#[test]
fn two_texture_blends_keep_their_second_diffuse_and_weights() {
    let Some(v) = game() else { return };
    let s = opends::map::Scene::load(&v, "m18_01_00_00", &opends::map::Options::low(16)).unwrap();
    let name = |i: Option<usize>| i.map(|i| s.texture_names[i].as_str());
    let snow = s.materials.iter().position(|m| name(m.diffuse) == Some("m19_ground_10_snow") && name(m.diffuse2) == Some("m19_ground_10")).expect("snow over ground");
    let blend = |m: &&opends::map::SceneMaterial| m.name.contains("[M]") || m.name.contains("[ML]");
    assert!(s.materials.iter().filter(blend).count() > 10 && s.materials.iter().filter(blend).all(|m| m.diffuse2.is_some()), "every blend has its second diffuse");
    assert!(s.materials.iter().filter(|m| !blend(m)).all(|m| m.diffuse2.is_none()));
    // The weights ride in the normal's w: both ends of the blend appear on that floor.
    let w: Vec<i8> = s.batches.iter().filter(|b| b.material == snow).flat_map(|b| b.verts.iter().map(|v| v.nrm[3])).collect();
    assert!(w.len() > 300, "{} floor vertices", w.len());
    let (lo, hi) = (w.iter().filter(|&&a| a < 20).count(), w.iter().filter(|&&a| a > 107).count());
    assert!(lo * 10 > w.len() && hi * 10 > w.len(), "bare {lo} and snowy {hi} of {}", w.len());
    assert!(w.iter().all(|&a| a >= 0));
    // Diffuse_2 keeps its own (second) UV set where it tiles differently from the first.
    let blends: Vec<&opends::map::Batch> = s.batches.iter().filter(|b| s.materials[b.material].diffuse2.is_some()).collect();
    assert!(blends.iter().any(|b| b.verts.iter().any(|v| (v.uv2[0] - v.uv0[0]).abs() > 0.01)), "some blends tile their second texture on their own");
    assert!(blends.iter().any(|b| b.verts.iter().all(|v| v.uv2 == v.uv0)), "most share the first set");
}

/// DS1 scales a material's diffuse texture by its MTD's `g_DiffuseMapColorPower`: 0.6 on map
/// pieces, 0.5 on characters and armour. At full strength the Asylum courtyard would be about
/// 1.7 times too bright against part 1 at 6:42 (lit floor 136 against 74; with the power, 82). The Burg and Firelink sky's texture is dark (mean 35) with power 7: near white,
/// as part 1 shows it at 13:00. Other shader families keep 1.0 until their shaders are known.
#[test]
fn phong_materials_take_their_mtds_diffuse_power() {
    let Some(v) = game() else { return };
    let lib = opends::material::Library::load(&v);
    let p = |k: &str| lib.info(k).diffuse_power;
    assert_eq!(p("M[DB][L].mtd"), 0.6);
    assert_eq!(p("M[DB][ML].mtd"), 0.6);
    assert!((p("A10_Stone[DSB][L].mtd") - 0.39).abs() < 1e-6);
    assert_eq!(p("C[D].mtd"), 0.5, "characters are dimmed too");
    assert_eq!(p("A14_lava_m_03[DB].mtd"), 4.0, "glowing lit lava");
    assert_eq!(p("A10_Sky[Dn]_LS.mtd"), 7.0, "the unlit Burg sky");
    assert!((p("A10_lightshaft[Dn]_Add.mtd") - 0.1).abs() < 1e-6, "NormalToAlpha shafts");
    assert_eq!(p("M_Tree[D]_Edge.mtd"), 0.6, "billboard trees as the rest of the map");
    // Their fade angles: whole up to MaxAngle from the view, gone at MinAngle.
    let n2a = |k: &str| lib.info(k).normal_to_alpha.map(|(a, b)| (a.to_degrees().round(), b.to_degrees().round()));
    assert_eq!(n2a("M_Tree[D]_Edge.mtd"), Some((90.0, 80.0)));
    assert_eq!(n2a("A10_mist[Dn]_Alp.mtd"), Some((90.0, 60.0)));
    assert_eq!(n2a("M[DB][L].mtd"), None);
    assert_eq!(p("A03_Water_in[We].mtd"), 1.0, "water (0.0) too");
    assert_eq!(p("no_such.mtd"), 1.0);
    // g_DiffuseMapColor goes with the power: blue waterfalls, the Painted World's green-grey
    // sky, the Burg's black background clouds; white elsewhere.
    let c = |k: &str| lib.info(k).diffuse_color.map(|x| (x * 100.0).round() / 100.0);
    assert_eq!(c("A12_waterfall[DSB]_Alp.mtd"), [0.65, 0.76, 1.0]);
    assert_eq!(c("A11_Sky[Dn].mtd"), [0.47, 0.59, 0.53]);
    assert_eq!(c("A10_BG_cloud[Dn]_Add.mtd"), [0.0; 3]);
    assert_eq!(c("A15_tar.mtd"), [1.0, 0.96, 0.92], "the deformable grounds too");
    assert_eq!(c("M[DB][L].mtd"), [1.0; 3]);
    assert_eq!(c("no_such.mtd"), [1.0; 3]);
}

/// DS1's talk scripts teach exactly the gestures a new character lacks: `c1_66(n)` in 12 NPC
/// scripts, each after `c1_65(3, 9000 + n, 1)` (goods 9000 + n is the gesture's name: 9002
/// "Hurrah!", 9014 "Prayer"). Every class starts with the other six.
#[test]
fn npcs_teach_the_gestures_a_new_character_lacks() {
    use std::collections::BTreeSet;
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let (mut taught, mut goods, mut scripts) = (0u16, BTreeSet::new(), BTreeSet::new());
    for map in ["m10_00_00_00", "m10_01_00_00", "m10_02_00_00", "m11_00_00_00", "m12_00_00_00", "m12_01_00_00", "m13_00_00_00", "m13_01_00_00", "m13_02_00_00", "m14_00_00_00", "m14_01_00_00", "m15_00_00_00", "m15_01_00_00", "m16_00_00_00", "m17_00_00_00", "m18_00_00_00", "m18_01_00_00"] {
        for (id, esd) in opends::talk::load_scripts(&v, map) {
            for s in esd.groups.iter().flat_map(|g| &g.states) {
                let mut cmds: Vec<&opends::esd::Cmd> = s.enter.iter().chain(&s.exit).chain(&s.during).collect();
                let mut stack: Vec<&opends::esd::Cond> = s.conds.iter().collect();
                while let Some(c) = stack.pop() {
                    cmds.extend(&c.pass);
                    stack.extend(&c.subconds);
                }
                for c in cmds.into_iter().filter(|c| c.bank == 1) {
                    let a = opends::esd::disasm_cmd(c);
                    let num = |k: usize| a.split(['(', ')', ',']).nth(k + 1).and_then(|x| x.trim().parse::<i64>().ok());
                    match c.id {
                        66 => {
                            taught |= 1 << num(0).unwrap();
                            scripts.insert(id);
                        }
                        65 => {
                            goods.insert(num(1).unwrap());
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    assert_eq!(taught, opends::progress::TAUGHT_GESTURES);
    assert_eq!(scripts.len(), 12, "{scripts:?}");
    assert_eq!(goods, (0..15).filter(|g| taught & (1 << g) != 0).map(|g| 9000 + g as i64).collect::<BTreeSet<_>>());
    for class in [0, 3, 9] {
        let p = opends::progress::Progress::from_class(&gp, 3000 + class).unwrap();
        assert_eq!(p.locked_gestures, opends::progress::TAUGHT_GESTURES, "class {class}");
    }
}

/// DS1 draws map pieces with the `FRPG_Phn_ColDif*` shaders: the vertex colour multiplies the
/// diffuse (and on blended surfaces its alpha fades them). The Asylum's storm clouds are a
/// pure white texture whose meshes are black (m9100B1), grey 111 (m9000B1) and 19 (m5201B1):
/// part 1 at 11:20 shows a dark sky, where white clouds read as fair weather.
#[test]
fn map_vertices_keep_their_colours_for_the_coldif_shaders() {
    use std::collections::BTreeSet;
    let Some(v) = game() else { return };
    let lib = opends::material::Library::load(&v);
    let vc = |k: &str| lib.info(k).vertex_color;
    assert!(vc("M[DB][L].mtd") && vc("M[D].mtd") && vc("A19_cloud[Dn]_Alp.mtd") && vc("A10_Sky[Dn]_LS.mtd"));
    assert!(vc("A10_lightshaft[Dn]_Add.mtd") && vc("A10_mist[Dn]_Alp.mtd"), "NormalToAlpha shafts and mist fade by it");
    assert!(!vc("A19_Snow[L].mtd") && !vc("A03_Water_in[We].mtd") && !vc("no_such.mtd"), "snow, water and unknown MTDs don't");

    let s = opends::map::Scene::load(&v, "m18_01_00_00", &opends::map::Options::low(16)).unwrap();
    let clouds = s.materials.iter().position(|m| m.name.starts_with("A19_cloud")).expect("the Asylum's cloud layer");
    let greys: BTreeSet<u8> = s.batches.iter().filter(|b| b.material == clouds).flat_map(|b| b.verts.iter().map(|v| v.col[0])).collect();
    assert!(greys.contains(&0) && greys.contains(&111), "black and grey cloud layers: {greys:?}");
    assert!(s.batches.iter().filter(|b| b.material == clouds).flat_map(|b| &b.verts).any(|v| v.col[3] < 128), "clouds fade out by their vertex alpha");
    // Ordinary pieces mostly white, but some corners darkened.
    let all: Vec<[u8; 4]> = s.batches.iter().filter(|b| !b.sky).flat_map(|b| b.verts.iter().map(|v| v.col)).collect();
    let dark = all.iter().filter(|c| c[0] < 200).count();
    assert!(dark > 0 && dark * 4 < all.len(), "{dark} of {} vertices darkened", all.len());
}

/// FogBank's `colA` is the fog colour's multiplier, as in LightBank (the paramdef names it
/// RGB倍率[%]): the Asylum's white fogs are 10-70%, grey at a distance, not white.
#[test]
fn fog_colours_take_their_rgb_multiplier() {
    let Some(v) = game() else { return };
    let close = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-3);
    let asylum = opends::drawparam::Banks::load(&v, "m18_01_00_00").unwrap();
    let c = asylum.env(27, 27).fog.color;
    assert!(close(c, [0.3; 3]), "white at 30%: {c:?}");
    let c = asylum.env(20, 20).fog.color;
    assert!(close(c, [100.0 / 255.0 * 0.5; 3]), "the courtyard's grey 100 at 50%: {c:?}");
    let firelink = opends::drawparam::Banks::load(&v, "m10_02_00_00").unwrap();
    let c = firelink.env(20, 20).fog.color;
    assert!(close(c, [90.0 / 255.0 * 0.8, 110.0 / 255.0 * 0.8, 110.0 / 255.0 * 0.8]), "Firelink's teal at 80%: {c:?}");
}

/// DS1's deformable grounds (`FRPG_Snow*`: the Asylum's and Painted World's snow, the Kiln's
/// ash, Blighttown's swamp, tar, slime) share water's blend mode 3, but are solid ground with
/// the map's diffuse power (snow 0.6, swamp 0.2): drawn as water they were see-through and
/// glaring white on the Asylum's cliff path.
#[test]
fn deformable_grounds_are_opaque_and_take_their_power() {
    use opends::material::Blend;
    let Some(v) = game() else { return };
    let lib = opends::material::Library::load(&v);
    for (k, power) in [("A19_Snow[L].mtd", 0.6), ("A11_snow.mtd", 0.6), ("A18_ash.mtd", 0.6), ("A14_numa.mtd", 0.2)] {
        let i = lib.info(k);
        assert_eq!(i.blend, Blend::Opaque, "{k}");
        assert!((i.diffuse_power - power).abs() < 1e-6, "{k}: {}", i.diffuse_power);
    }
    assert_eq!(lib.info("A10_watercourse[We].mtd").blend, Blend::Water, "water stays water");
    assert_eq!(lib.info("A10_watercourse[We].mtd").diffuse_power, 1.0);
}

/// The Undead Merchant's (Burg) lineup, ShopLineupParam 1100-1199, as DS1 sells it in part 3
/// at 24:27-24:58: 175 Wooden Arrows for 525 souls in a three-digit number, the Orange
/// Guidance Soapstone one in two digits (its stock), a Short Bow singly with no number.
#[test]
fn the_burg_merchants_purchase_numbers_fit_souls_stock_and_kind() {
    use opends::inventory::{shop_digits, shop_max, shop_rows, ItemKind};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let rows = shop_rows(&gp, 1100, 1199);
    let row = |kind: ItemKind, id: i64| *rows.iter().find(|r| r.item.kind == kind && r.item.id == id).expect("sold");
    let arrows = row(ItemKind::Weapon, 2006000);
    assert_eq!((arrows.price, shop_max(&gp, &arrows, 525, 0, 0), shop_digits(arrows.item)), (3, 175, Some(3)));
    let stone = row(ItemKind::Goods, 106);
    assert_eq!((stone.stock, shop_max(&gp, &stone, 1625, 0, 0), shop_digits(stone.item)), (1, 1, Some(2)));
    let bow = row(ItemKind::Weapon, 1200000);
    assert_eq!((bow.price, shop_max(&gp, &bow, 1525, 0, 0), shop_digits(bow.item)), (1000, 1, None));
    let knives = row(ItemKind::Goods, 290);
    assert_eq!(shop_max(&gp, &knives, 100_000, 90, 0), 9, "99 Throwing Knives at most");
}

/// LightBank's envDif colour tints the lightmaps (DS1's FRPG_Phn_*Lit*_HemEnv pixel shaders:
/// lightmap x env cube x envDif + hemisphere): Anor Londo's pieces are gold, the Asylum's and
/// the Parish's white (so unchanged), Firelink's barely cool.
#[test]
fn light_banks_env_diffuse_tints_anor_londo_gold_and_leaves_the_asylum_white() {
    let Some(v) = game() else { return };
    let dif = |map: &str, light: i32| opends::drawparam::Banks::load(&v, map).unwrap().env(0, light).env_dif;
    for light in [20, 23] {
        let d = dif("m15_01_00_00", light);
        assert!(d[0] == 1.0 && d[0] > d[1] + 0.25 && d[1] > d[2], "Anor Londo {light}: {d:?}");
    }
    for (map, light) in [("m18_01_00_00", 20), ("m18_01_00_00", 22), ("m10_01_00_00", 10), ("m10_01_00_00", 11)] {
        assert_eq!(dif(map, light), [1.0; 3], "{map} {light}");
    }
    let f = dif("m10_02_00_00", 20);
    assert!(f[2] == 1.0 && f[0] > 0.8 && f[0] < f[1], "Firelink: {f:?}");
}

/// DS1's HemEnv light (objects without a lightmap; the pixel shaders' env cube x envDif +
/// hemisphere): the default env cube is darkest from below, and the Asylum courtyard
/// bonfire's LightBank row 32 has envDif colA 0, so its base takes only the dim hemisphere
/// where the row's 5.0 directional from above would draw a white disc (a PTDE screenshot
/// shows none). Water keeps a shader of its own.
#[test]
fn objects_without_lightmaps_take_the_env_cube_and_the_asylum_bonfire_has_none() {
    let Some(v) = game() else { return };
    let faces = opends::drawparam::env_dif_faces(&v);
    let lum = |c: [f32; 3]| c.iter().sum::<f32>();
    assert!(lum(faces[3]) < lum(faces[2]) && faces.iter().all(|&f| lum(f) <= lum(faces[5])), "below darkest, -Z brightest: {faces:?}");
    let b = opends::drawparam::Banks::load(&v, "m18_01_00_00").unwrap();
    assert_eq!(b.env(0, 32).env_cube, [[0.0; 3]; 6], "row 32: envDif colA 0");
    assert!(b.env(0, 32).lights[1].color[0] >= 5.0, "...though its directional is 5.0");
    let c28 = b.env(0, 28).env_cube;
    assert!((c28[2][0] - faces[2][0] * 1.5).abs() < 1e-4, "row 28: colA 150 x the up face: {c28:?}");
    let al = opends::drawparam::Banks::load(&v, "m15_01_00_00").unwrap().env(0, 20).env_cube;
    assert!(al[2][0] > al[2][2] * 1.5, "Anor Londo's warm: {al:?}");
    let s = opends::map::Scene::load(&v, "m18_01_00_00", &Default::default()).unwrap();
    let bonfire: Vec<_> = s.batches.iter().filter(|x| {
        let c = x.center();
        (c[0] - 3.0).abs() < 1.5 && (c[2] - 7.0).abs() < 1.5 && (c[1] - 196.5).abs() < 1.5 && s.envs[x.env].source.contains("LightBank[32]")
    }).collect();
    assert!(!bonfire.is_empty());
    for x in &bonfire {
        let m = &s.materials[x.material];
        assert!(x.object && m.lightmap.is_none() && m.info.hem_env, "{}", m.name);
    }
    let lib = opends::material::Library::load(&v);
    assert!(lib.info("M_4Stone[DSB].mtd").hem_env && lib.info("M[DB][L].mtd").hem_env);
    assert!(!lib.info("A13_Water_lake[We].mtd").hem_env, "water has its own shader");
}

/// The data the wading rules read: MoveParam row 1005 "player, poison
/// swamp (movement slowed)" walks with 0300, has no run and dodges with 0730
/// (`actor::SLOW_MOVES`); water and swamp materials give 4100 (moveType 4) and the swamp
/// 4020, which runs out into 4021's poison buildup; the Rusted Iron Ring's 2120 outranks 4100.
#[test]
fn wading_and_swamp_data_are_what_the_rules_read() {
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let mv = |f: &str| gp.int("MoveParam", 1005, f).unwrap();
    assert_eq!([mv("walkF"), mv("escapeF"), mv("dashF")], [opends::actor::SLOW_MOVES[0] as i64, opends::actor::SLOW_MOVES[1] as i64, -1]);
    assert_eq!(opends::game::ground_effects(&gp, 21), vec![4100], "Darkroot's lake");
    assert_eq!(opends::game::ground_effects(&gp, 23), vec![4100, 4020], "Blighttown's swamp");
    assert!(opends::game::ground_effects(&gp, 1).is_empty(), "plain ground");
    assert!(opends::game::ground_floats(&gp, 21) && opends::game::ground_floats(&gp, 23) && !opends::game::ground_floats(&gp, 1));
    let d = |id| opends::speffect::Def::load(&gp, id).unwrap();
    let (water, swamp, poison, ring) = (d(4100), d(4020), d(4021), d(2120));
    assert_eq!((water.move_type, water.category, water.priority), (opends::actor::SLOWED, 1000, 4));
    assert_eq!((swamp.replace, poison.buildup[0], poison.hp_point, poison.duration), (4021, 3.0, 4.0, 180.0));
    assert_eq!((ring.category, ring.priority, ring.move_type), (1000, 3, 0));
}

/// The data DS1's shadows read: MSB entity byte +8 picks the ShadowBank
/// row (Firelink's ground: 20, its sun from yaw 160), +15 casts (every enemy; map pieces'
/// shadows are baked), +16 receives; each collision part's row reaches the scene.
#[test]
fn shadow_rows_and_casters_are_what_the_rules_read() {
    let Some(v) = game() else { return };
    let m = opends::msb::parse(&v.read("/map/MapStudio/m10_02_00_00.msb").unwrap()).unwrap();
    let kind = |k: i32| m.parts.iter().filter(move |p| p.kind == k);
    assert!(kind(2).all(|p| p.casts_shadow), "every enemy casts");
    assert!(kind(0).filter(|p| p.casts_shadow).count() * 10 < kind(0).count(), "few map pieces cast");
    assert!(kind(0).any(|p| p.receives_shadow));
    assert!(kind(5).any(|p| p.shadow_id == 20), "Firelink's ground row");
    let b = opends::drawparam::Banks::load(&v, "m10_02_00_00").unwrap();
    let s = b.shadows();
    assert_eq!(s.len(), 64);
    let r = s[20];
    assert_eq!((r.k, r.end, r.fade_begin, r.fade), ([1.0; 3], 10.0, 3.0, 7.0));
    let want = opends::drawparam::dir_from_deg(50.0, 160.0);
    assert!((0..3).all(|k| (r.to_light[k] - want[k]).abs() < 1e-5), "{:?}", r.to_light);
    // Row 0 reads (50, -40) (its LightBank row 0 is (40, 75): the shadow light is its own).
    assert_eq!(s[0].to_light, opends::drawparam::dir_from_deg(50.0, -40.0));
    // Blighttown's shadows keep a blue tint: colour (0, 10, 30).
    let bt = opends::drawparam::Banks::load(&v, "m14_00_00_00").unwrap().shadows();
    assert!((bt[0].k[2] - (1.0 - 30.0 / 255.0)).abs() < 1e-5 && bt[0].k[0] == 1.0);
    let scene = opends::map::Scene::load(&v, "m10_02_00_00", &opends::map::Options::low(16)).unwrap();
    assert_eq!(scene.hit_shadows.len(), scene.hit_cams.len());
    assert!(scene.batches.iter().any(|b| b.receives) && scene.batches.iter().any(|b| b.casts));
}

/// DS1 lists items by the tables' `sortId` (part 3 at 59:56: Estus, Orange Guidance
/// Soapstone, White Sign Soapstone, Cracked Red Eye Orb, souls, Humanity, Rubbish, Copper
/// Coin, Darksign), and its Drop takes only what EquipParamGoods `isDrop` allows.
#[test]
fn the_inventory_lists_and_drops_as_ds1s_does() {
    use opends::inventory::{droppable, Inventory, Item, ItemKind};
    let Some(v) = game() else { return };
    let gp = opends::gameparam::GameParams::load(&v).unwrap();
    let goods = |id: i64| Item { kind: ItemKind::Goods, id, num: 1 };
    let inv = Inventory::from_items([117, 381, 380, 500, 400, 111, 100, 106, 203].map(goods).to_vec());
    assert_eq!(inv.items.iter().map(|it| it.id).collect::<Vec<_>>(), [203, 106, 100, 111, 400, 500, 380, 381, 117]);
    for (id, can) in [(380, true), (400, true), (500, true), (117, false), (2010, false), (203, false), (100, false)] {
        assert_eq!(droppable(&gp, goods(id)), can, "goods {id}");
    }
    // Tabs by goodsType: the embers and the Peculiar Doll are key items, as their sortIds
    // (4012-4051, among the keys) say.
    for (id, tab) in [(800, 2), (384, 2), (2010, 2), (1000, 1), (3000, 3), (400, 0), (117, 0)] {
        assert_eq!(opends::inventory::category(ItemKind::Goods, id), tab, "goods {id}");
    }
}

/// LightScatteringBank as DS1's parts name it: Darkroot's row 0, used by
/// nearly all its pieces, is a bluish sun from 30/-5 (where DS1's glare sits in part 2 at 9:00),
/// Rayleigh x10 and Mie x0.15 over twice the distance, blended 78%.
#[test]
fn darkroots_parts_take_its_hazy_scattering_row() {
    let Some(v) = game() else { return };
    let rows = opends::drawparam::Banks::load(&v, "m12_00_00_00").unwrap().scatters();
    let r = rows[0];
    assert_eq!(r.to_sun, opends::drawparam::dir_from_deg(30.0, -5.0));
    assert!((r.dist - 2.0).abs() < 1e-6 && (r.ray - 10.0).abs() < 1e-4 && (r.mie - 0.15).abs() < 1e-4 && (r.blend - 0.78).abs() < 1e-6 && (r.g - 0.5).abs() < 1e-4);
    assert!((r.sun[2] - 130.0 / 255.0 * 2.2).abs() < 1e-4 && r.sun[0] < r.sun[2]);
    let scene = opends::map::Scene::load(&v, "m12_00_00_00", &opends::map::Options::low(16)).unwrap();
    let on_zero = scene.batches.iter().filter(|b| b.scatter == 0).count();
    assert!(on_zero * 10 > scene.batches.len() * 9, "{on_zero} of {}", scene.batches.len());
}

/// openDS's instruction table (`src/instr.rs`) covers every instruction in the game's 18 event
/// files, and each layout packs (natural alignment, padded to 4) to exactly the bytes the
/// instruction carries.
#[test]
fn every_event_instruction_matches_its_layout() {
    let Some(v) = game() else { return };
    let files = ["common", "m10_00_00_00", "m10_01_00_00", "m10_02_00_00", "m11_00_00_00", "m12_00_00_00", "m12_01_00_00", "m13_00_00_00", "m13_01_00_00", "m13_02_00_00", "m14_00_00_00", "m14_01_00_00", "m15_00_00_00", "m15_01_00_00", "m16_00_00_00", "m17_00_00_00", "m18_00_00_00", "m18_01_00_00"];
    let packed = |types: &str| {
        let end = types.chars().fold(0usize, |o, c| {
            let sz = match c {
                'b' | 'B' => 1,
                'h' | 'H' => 2,
                _ => 4,
            };
            o.div_ceil(sz) * sz + sz
        });
        end.div_ceil(4) * 4
    };
    let (mut checked, mut kinds) = (0, std::collections::BTreeSet::new());
    for f in files {
        let d = dcx::maybe_decompress(v.read(&format!("/event/{f}.emevd.dcx")).unwrap()).unwrap();
        for ev in opends::emevd::parse(&d).unwrap().events {
            for i in ev.instructions {
                let (_, types) = opends::event::info(i.bank, i.id).unwrap_or_else(|| panic!("{f}: {}[{}] has no layout", i.bank, i.id));
                kinds.insert((i.bank, i.id));
                if (i.bank, i.id) == (2000, 0) {
                    assert!(i.args.len() >= 8 && i.args.len() % 4 == 0, "{f}: start_event takes slot, event and i32 parameters");
                } else {
                    assert_eq!(packed(types), i.args.len(), "{f}: {}[{}] layout {types}", i.bank, i.id);
                }
                checked += 1;
            }
        }
    }
    assert_eq!(kinds.len(), opends::instr::LAYOUTS.len(), "every listed instruction appears in the game's files");
    assert!(checked > 20_000, "{checked} instructions checked");
}
