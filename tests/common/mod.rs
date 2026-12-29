//! Shared helpers for the real-data tests: the game install, and `Play`, a headless
//! `opends-play`: a real map, its EMEVD scripts, the warrior hero driven through
//! `World::tick` at 30 fps, and the collision events change.
#![allow(dead_code)]

use opends::actor::{Clips, Controls, Hero};
use opends::character::{Character, resolve_loadout_gp};
use opends::collide::Collider;
use opends::game::World;
use opends::mapevent::{Bind, EventCollision, Host};
use opends::vfs::Vfs;

pub const DT: f32 = 1.0 / 30.0;

/// The PTDE install (`OPENDS_GAME_DIR`). Without it the real-data tests skip, loudly; with
/// `OPENDS_REQUIRE_GAME=1` a missing install fails them instead.
pub fn game() -> Option<Vfs> {
    let Ok(p) = std::env::var("OPENDS_GAME_DIR") else {
        assert!(std::env::var("OPENDS_REQUIRE_GAME").is_err(), "OPENDS_REQUIRE_GAME is set but OPENDS_GAME_DIR is not");
        eprintln!("SKIPPED: no Dark Souls install (set OPENDS_GAME_DIR to the folder with dvdbnd0.bhd5)");
        return None;
    };
    match Vfs::open(&p) {
        Ok(v) => Some(v),
        Err(e) => {
            assert!(std::env::var("OPENDS_REQUIRE_GAME").is_err(), "OPENDS_REQUIRE_GAME is set but the install at {p:?} won't open: {e}");
            eprintln!("SKIPPED: no Dark Souls install at {p:?} (set OPENDS_GAME_DIR)");
            None
        }
    }
}

pub struct Play {
    pub map: String,
    pub s: opends::map::Scene,
    pub host: Host,
    pub vm: opends::event::Events,
    pub w: World,
    pub flags: opends::talk::Flags,
    pub chars: Vec<Character>,
    pub collider: Collider,
    pub ec: EventCollision,
    /// Own triangles come first in `collider`; then each neighbour map's border triangles.
    pub own_tris: usize,
    pub neighbors: Vec<(String, std::ops::Range<usize>)>,
    deaths: u32,
}

impl Play {
    /// `map` set up as `opends-play` sets it up: neighbour border collision, validated ladders,
    /// breakables, the warrior (class 3000) at the map's spawn, events constructed.
    pub fn new(v: &Vfs, map: &str) -> Play {
        Play::with_flags(v, map, &[])
    }

    /// Like [`Play::new`], with event `flags` set before the map's events first run (as a
    /// save or an earlier map leaves them).
    pub fn with_flags(v: &Vfs, map: &str, flags: &[(i64, bool)]) -> Play {
        Play::build(v, map, flags, 3000, false, &[])
    }

    /// Like [`Play::new`], with the map's enemies `names` placed before its events first run
    /// (see [`Play::add_enemies`]).
    pub fn with_enemies(v: &Vfs, map: &str, names: &[&str]) -> Play {
        Play::build(v, map, &[], 3000, false, names)
    }

    /// [`Play::with_flags`] and [`Play::with_enemies`] at once.
    pub fn with_flags_and_enemies(v: &Vfs, map: &str, flags: &[(i64, bool)], names: &[&str]) -> Play {
        Play::build(v, map, flags, 3000, false, names)
    }

    /// A new game's first frames as `opends-play` starts one in the Asylum: class `class`
    /// (CharaInitParam 3000..3009) with its start kit (row 2000 + class: armour and the
    /// Straight Sword Hilt) and no Estus Flask yet.
    pub fn new_game(v: &Vfs, class: i32) -> Play {
        Play::build(v, opends::title::NEW_GAME_MAP, &[], class, true, &[])
    }

    fn build(v: &Vfs, map: &str, flags: &[(i64, bool)], class: i32, start: bool, enemies: &[&str]) -> Play {
        let gp = opends::gameparam::GameParams::load(v).unwrap();
        let mut s = opends::map::Scene::load(v, map, &opends::map::Options::low(16)).unwrap();
        let border = opends::map::neighbor_collision(v, &s.connects, 30.0);
        let seam = opends::map::seam_floor(v, map, &s.tris, &s.connects, &border);
        s.tris.extend(seam);
        let own_tris = s.tris.len();
        let mut neighbors = Vec::new();
        for (m, t) in border {
            let start = s.tris.len();
            s.tris.extend(t);
            neighbors.push((m, start..s.tris.len()));
        }
        let collider = Collider::new(s.tris.clone(), 8.0);
        opends::map::validate_ladders(&mut s.ladders, &collider);
        let host = Host::new(&s, &gp, map);
        let ec = EventCollision::new(&s, &host);
        let scripts = [format!("/event/{map}.emevd.dcx"), "/event/common.emevd.dcx".to_string()]
            .iter()
            .map(|p| opends::emevd::parse(&opends::dcx::maybe_decompress(v.read(p).unwrap()).unwrap()).unwrap())
            .chain(s.guest_events.iter().cloned())
            .collect();
        // The hero, as `opends-play` loads it.
        let lib = opends::material::Library::load(v);
        let l = resolve_loadout_gp(v, &gp, class).unwrap();
        let mut c = Character::load_player(v, &l, &lib, 16).unwrap();
        let (clips, two) = Clips::grips(&mut c, &l);
        let facing = s.spawn_yaw + std::f32::consts::PI;
        let mut hero = Hero::new(s.spawn, facing, clips);
        hero.female = l.female;
        hero.other_grip = two.map(Box::new);
        hero.ladders = s.ladders.clone();
        if let Some(heal) = gp.estus_heal(0) {
            hero.estus.heal = heal;
        }
        let progress = opends::progress::Progress::from_class(&gp, class as i64).unwrap();
        if start {
            hero.estus.max = 0;
            hero.estus.charges = 0;
        }
        hero.max_hp = progress.max_hp();
        hero.hp = hero.max_hp;
        hero.max_stamina = progress.max_stamina();
        hero.stamina = hero.max_stamina;
        let kit = if start { class as i64 - 1000 } else { class as i64 };
        let equipment = opends::equip::Equipment::from_class(&gp, kit);
        let mut w = World::new(gp, 30.0);
        w.hit_materials = s.hit_materials.clone();
        w.class = class;
        w.spawn = (s.spawn, facing);
        w.cam_yaw = facing;
        w.progress = progress;
        w.equipment = equipment;
        for it in w.equipment.items() {
            w.inventory.add(it);
        }
        // Attack stamina rows from the swings' judges, as `opends-play` sets them.
        w.attack_judge = opends::game::attack_judge(&hero.clips, &c);
        w.heavy_judge = opends::game::heavy_judge(&hero.clips, &c);
        w.hero = Some((0, hero));
        w.names = opends::inventory::ItemNames::load(v);
        w.apply_equipment();
        w.breakables = opends::dynamic::Breakable::from_scene(&s.object_parts, &w.params);
        let mut p = Play { map: map.to_string(), s, host, vm: opends::event::Events::new(scripts), w, flags: flags.iter().copied().collect(), chars: vec![c], collider, ec, own_tris, neighbors, deaths: 0 };
        p.add_enemies(v, enemies);
        p.step(1);
        p
    }

    /// One frame, in `opends-play`'s order: events (with the interact press), their collision,
    /// then the world with the press the events left over (ladders).
    pub fn frame(&mut self, c: Controls) {
        let hero = self.hero();
        self.host.standing = self.collider.surfaces(hero[0], hero[2], hero[1] + 0.3, 0.6).into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).map(|s| s.1);
        self.w.rest_frame(self.host.rested);
        if self.w.deaths != self.deaths || self.host.rested {
            self.deaths = self.w.deaths;
            self.host.rested = false;
            self.host.reload(&mut self.w);
            self.vm.reload(&mut self.flags);
        }
        self.host.begin_frame(c.interact);
        self.vm.update(DT, &mut self.flags, &mut Bind { host: &mut self.host, world: &mut self.w });
        self.host.end_frame(&mut self.w, &mut self.flags, DT);
        let left = self.host.interact;
        let objs: Vec<usize> = std::mem::take(&mut self.host.dirty).into_iter().collect();
        self.ec.sync(&mut self.host, &objs, &mut self.collider);
        let refs: Vec<&Character> = self.chars.iter().collect();
        self.w.tick(Controls { interact: left && c.interact, ..c }, DT, &refs, &self.collider);
    }

    /// `n` frames standing still.
    pub fn step(&mut self, n: usize) {
        for _ in 0..n {
            self.frame(Controls::default());
        }
    }

    /// `secs` seconds standing still.
    pub fn wait(&mut self, secs: f32) {
        self.step((secs * 30.0).round() as usize);
    }

    /// Presses the action button (one frame).
    pub fn press(&mut self) {
        self.frame(Controls { interact: true, ..Default::default() });
    }

    pub fn hero(&self) -> [f32; 3] {
        self.w.hero.as_ref().unwrap().1.body.pos
    }

    pub fn hero_mut(&mut self) -> &mut Hero {
        &mut self.w.hero.as_mut().unwrap().1
    }

    /// Places the hero (on the ground below `p`) facing `deg` (0 = +Z, 90 = +X).
    pub fn put(&mut self, p: [f32; 3], deg: f32) {
        let g = self.collider.ground(p[0], p[2], p[1] + 1.0, 3.0).unwrap_or(p[1]);
        let yaw = deg.to_radians();
        let h = self.hero_mut();
        h.body = opends::player::Player::new([p[0], g + 0.05, p[2]]);
        h.facing = yaw;
        self.w.cam_yaw = yaw;
        self.step(2);
    }

    /// Runs (camera-relative forward, steering every frame) towards `to` for at most `secs`;
    /// stops within 0.4 m. Returns where the hero ended.
    pub fn run_to(&mut self, to: [f32; 3], secs: f32) -> [f32; 3] {
        for _ in 0..(secs * 30.0) as usize {
            let p = self.hero();
            let (dx, dz) = (to[0] - p[0], to[2] - p[2]);
            if dx.hypot(dz) < 0.4 {
                break;
            }
            self.w.cam_yaw = dx.atan2(dz);
            self.frame(Controls { mv: [0.0, 1.0], ..Default::default() });
        }
        self.hero()
    }

    /// Runs through `points` in turn (`secs` each at most).
    pub fn run_path(&mut self, points: &[[f32; 3]], secs: f32) -> [f32; 3] {
        for &p in points {
            self.run_to(p, secs);
        }
        self.hero()
    }

    /// Kills the hero and waits out the respawn (the map's events reload, as on a death).
    pub fn die(&mut self) {
        let deaths = self.w.deaths;
        self.hero_mut().hurt(1.0e6);
        for _ in 0..30 * 15 {
            if self.w.deaths != deaths {
                break;
            }
            self.step(1);
        }
        assert_ne!(self.w.deaths, deaths, "respawned");
        self.step(2);
    }

    pub fn flag(&self, id: i64) -> bool {
        opends::event::flag(&self.flags, id)
    }

    /// Places the map's enemies `names` (MSB parts) as `opends-play` does: their model, NpcParam
    /// and NpcThinkParam, entity id, always-on effects and start pose.
    pub fn add_enemies(&mut self, v: &Vfs, names: &[&str]) {
        let lib = opends::material::Library::load(v);
        for name in names {
            let s = self.s.enemies.iter().find(|e| e.name == *name).unwrap_or_else(|| panic!("no enemy {name}")).clone();
            // Human NPCs (c0000) as `opends-play` builds them: their CharaInitParam loadout with
            // the player's motions, and their kit.
            let human = s.model == "c0000";
            let (mut chr, mut groups) = if human {
                let l = opends::character::npc_loadout(v, &self.w.params, s.data.chara_init_id).unwrap();
                (Character::load_player(v, &l, &lib, 16).unwrap(), l.motion_groups)
            } else {
                (Character::load_chr(v, &s.model, &lib, 16).unwrap(), Vec::new())
            };
            let mut stats = opends::combat::npc_stats(&self.w.params, s.data.npc_param_id as i64, s.data.talk_id as i64, s.data.chara_init_id as i64);
            opends::combat::apply_think(&self.w.params, s.data.think_id as i64, &mut stats);
            if groups.is_empty() {
                if stats.anim_offset >= 10000 {
                    groups.push((stats.anim_offset / 10000) as u32);
                }
                groups.push(0);
            }
            let mut npc = opends::actor::Npc::new(self.chars.len(), &mut chr, &s.name, s.pos, s.yaw, 0.0, stats, &groups);
            npc.entity = s.entity_id;
            if human {
                npc.make_human(&mut chr, &groups, opends::actor::human_kit(&self.w.params, s.data.chara_init_id as i64), &self.w.params);
            }
            npc.apply_resident(&self.w.params);
            if s.data.init_anim > 0 {
                if let Some(c) = chr.anims.find(&groups, s.data.init_anim as u32) {
                    npc.set_start_pose(c);
                }
            }
            self.w.add_npc(npc, &chr);
            self.chars.push(chr);
        }
    }

    /// DS1's Lua battle brains for the map's NPCs, as `opends-play` gives them.
    pub fn lua_ai(&mut self, v: &Vfs) {
        let mut ai = opends::aigoal::AiScripts::load(v, &self.map).unwrap();
        ai.regions = self.s.regions.iter().filter(|r| r.entity_id > 0).map(|r| (r.entity_id, r.clone())).collect();
        for n in &mut self.w.npcs {
            n.brain = ai.brain(n.stats.battle_goal);
        }
        self.w.ai = Some(ai);
    }

    pub fn obj(&self, entity: i64) -> usize {
        *self.host.objects.get(&entity).unwrap_or_else(|| panic!("object {entity} loaded"))
    }

    /// The neighbouring map the hero stands in, if any.
    pub fn standing_in(&self) -> Option<&str> {
        opends::map::standing_in(&self.collider, self.own_tris, &self.neighbors, self.hero())
    }
}
