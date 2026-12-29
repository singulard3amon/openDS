//! DS1 AI goal system on top of the Lua VM.
//!
//! Every enemy's NpcThinkParam names a battle goal (`battleGoalID`); the map's
//! `*.luainfo` maps that id to a Lua function prefix (`Husi250000Battle` ->
//! `Husi250000Battle_Activate/_Update/_Terminate`). A goal pushes sub goals with
//! `goal:AddSubGoal(GOAL_x, life, params...)`; sub goals run in order, first one first.
//! Common goals live in `aiCommon.luabnd` (prefix = the name after `GOAL_COMMON_`) and
//! bottom out in engine primitives (attack with an EzState id, move, wait, turn,
//! strafe, back off, guard) which are run natively here and turned into [`AiCmd`]s
//! for [`crate::actor::Npc`].

use std::collections::{HashMap, HashSet, VecDeque};

use crate::lua::{tostring, Host, Lua, Value};
use crate::vfs::Vfs;
use crate::Result;

pub const RESULT_FAILED: i32 = -1;
pub const RESULT_CONTINUE: i32 = 0;
pub const RESULT_SUCCESS: i32 = 1;

/// What the goal system asks the NPC body to do this frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum AiCmd {
    #[default]
    Idle,
    /// Play EzState/animation id once (attacks 3000+, steps 6000+, ...).
    Act { anim: i32 },
    /// Walk/run towards a point.
    Move { to: [f32; 3], walk: bool },
    /// Turn on the spot to face a point.
    Face { to: [f32; 3] },
    /// Circle `around` sideways (right: clockwise seen from above).
    Strafe { around: [f32; 3], right: bool, walk: bool },
    /// Walk backwards away from `from` while facing it.
    Back { from: [f32; 3], walk: bool },
    /// Hold the guard up facing a point.
    Guard { to: [f32; 3] },
}

/// What a brain knows about its body and target each frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sense {
    pub pos: [f32; 3],
    pub facing: f32,
    pub home: [f32; 3],
    pub hp_rate: f32,
    /// Hero: position, facing, HP rate.
    pub target: Option<([f32; 3], f32, f32)>,
    /// The body is busy playing an action (attack/step/stagger).
    pub busy: bool,
    /// Actions started by the body so far (detects that an `Act` began and ended).
    pub acts: u32,
    /// The last requested action had no animation.
    pub act_missing: bool,
    /// Damage taken since the previous tick.
    pub damaged: bool,
    /// NpcThinkParam near/middle/far/out distances.
    pub dists: [f32; 4],
    /// EMEVD RequestCharacterAiCommand per slot (`ai:GetEventRequest(slot)`), 0 = none.
    pub event_request: [i32; 4],
    /// Its own active SpEffects (`ai:HasSpecialEffectId(TARGET_SELF, id)`), the first 16, 0 = none.
    pub effects: [i64; 16],
    /// A human NPC's weapon slot in hand per arm (`ai:GetEquipWeaponIndex(ARM_L 0 / ARM_R 1)`:
    /// WEP_Primary 0, WEP_Secondary 1) and their categories (`ai:GetWepCateLeft/Right()`,
    /// [`crate::actor::ai_weapon_category`]).
    pub weapon_index: [i32; 2],
    pub weapon_cate: [i32; 2],
}

#[derive(Debug, Clone)]
struct Goal {
    id: i32,
    life: f32,
    params: Vec<Value>,
    subs: VecDeque<usize>,
    had_subs: bool,
    activated: bool,
    /// Lua prefix (None: engine primitive).
    lua: Option<String>,
    /// Primitive progress: acts counter at start, elapsed time.
    started: Option<u32>,
    time: f32,
    numbers: [f64; 16],
    timers: [f32; 16],
    life_success: bool,
}

/// One NPC's goal tree.
#[derive(Debug, Clone, Default)]
pub struct Brain {
    pub battle: i32,
    goals: Vec<Option<Goal>>,
    top: Option<usize>,
    numbers: [f64; 32],
    timers: [f32; 32],
    pub cmd: AiCmd,
    sense: Sense,
    /// Arena slot being run (the `goal` argument of the current callback).
    pub trace: bool,
}

impl Brain {
    /// Drops the goal tree without Terminate callbacks (NPC reset / left battle).
    pub fn clear(&mut self) {
        self.goals.clear();
        self.top = None;
        self.cmd = AiCmd::Idle;
    }

    pub fn active(&self) -> bool {
        self.top.is_some()
    }
}

/// The loaded AI scripts shared by all NPCs of a map.
pub struct AiScripts {
    pub lua: Lua,
    /// Battle goal id -> Lua prefix (from luainfo).
    pub battle: HashMap<i32, String>,
    /// Goal id -> Lua prefix for common goals (GOAL_COMMON_x -> x) and battle goals.
    prefix: HashMap<i32, String>,
    dist_ids: [f64; 5],
    target_ids: HashMap<i64, &'static str>,
    /// Unknown API names reported once.
    unknown: HashSet<String>,
    pub errors: usize,
    /// MSB regions by entity id (arena checks such as IsInsideTargetRegion).
    pub regions: HashMap<i32, crate::msb::Region>,
}

fn read_bnd(vfs: &Vfs, p: &str) -> Result<Vec<crate::bnd3::File>> {
    crate::character::read_bnd(vfs, p)
}

/// Parses `*.luainfo`: (goal id, function prefix, is logic).
pub fn parse_luainfo(d: &[u8]) -> Vec<(i32, String, bool)> {
    let rd = |o: usize| d.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
    if d.len() < 16 || &d[..4] != b"LUAI" {
        return vec![];
    }
    let n = rd(8) as usize;
    let s = |o: usize| d.get(o..).and_then(|t| t.split(|&c| c == 0).next()).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
    (0..n)
        .filter_map(|k| {
            let e = 16 + k * 16;
            (e + 16 <= d.len()).then(|| (rd(e) as i32, s(rd(e + 4) as usize), d[e + 13] != 0))
        })
        .collect()
}

impl AiScripts {
    /// Loads `aiCommon.luabnd` and the map's `{map}.luabnd`.
    pub fn load(vfs: &Vfs, map: &str) -> Result<AiScripts> {
        let mut s = AiScripts { lua: Lua::new(), battle: HashMap::new(), prefix: HashMap::new(), dist_ids: [0.0; 5], target_ids: HashMap::new(), unknown: HashSet::new(), errors: 0, regions: HashMap::new() };
        let mut files = read_bnd(vfs, "/script/aiCommon.luabnd.dcx")?;
        files.extend(read_bnd(vfs, &format!("/script/{map}.luabnd.dcx")).unwrap_or_default());
        for n in ["REGISTER_GOAL_NO_INTERUPT", "REGISTER_DBG_GOAL_PARAM", "REGISTER_GOAL_UPDATE_TIME", "REGISTER_GOAL_NO_UPDATE", "REGISTER_GOAL_NO_SUB_GOAL", "ENABLE_COMBO_ATK_CANCEL"] {
            s.lua.native(n);
        }
        let mut brain = Brain::default();
        for f in &files {
            if f.name.ends_with(".lua") {
                let mut ctx = Ctx { brain: &mut brain, unknown: &mut s.unknown, prefix: &s.prefix, dist_ids: s.dist_ids, target_ids: &s.target_ids, regions: &s.regions };
                if let Err(e) = s.lua.load(&f.data, &mut ctx) {
                    s.errors += 1;
                    crate::logln!("ai: {}: {e}", f.name);
                }
            } else if f.name.ends_with(".luainfo") {
                for (id, name, logic) in parse_luainfo(&f.data) {
                    if !logic && name.ends_with("Battle") {
                        s.battle.insert(id, name.clone());
                        s.prefix.insert(id, name);
                    }
                }
            }
        }
        // Common goals: GOAL_COMMON_Attack = id -> prefix "Attack".
        let g = s.lua.globals.clone();
        let mut k = Value::Nil;
        while let Some((key, v)) = g.borrow().next(&k) {
            if let (Value::Str(name), Some(id)) = (&key, v.num()) {
                if let Some(p) = name.strip_prefix("GOAL_COMMON_") {
                    s.prefix.entry(id as i32).or_insert_with(|| p.to_string());
                }
            }
            k = key;
        }
        let num = |n: &str| s.lua.global(n).num().unwrap_or(f64::NAN);
        s.dist_ids = [num("DIST_Near"), num("DIST_Middle"), num("DIST_Far"), num("DIST_Out"), num("DIST_None")];
        for t in ["TARGET_NONE", "TARGET_SELF", "TARGET_ENE_0", "TARGET_LOCALPLAYER", "POINT_INITIAL", "TARGET_EVENT", "POINT_EVENT", "TARGET_FRI_0"] {
            if let Some(v) = s.lua.global(t).num() {
                s.target_ids.insert(v as i64, t);
            }
        }
        crate::logln!("ai: {} chunks, {} battle goals, {} goal prefixes, {} load errors", files.len(), s.battle.len(), s.prefix.len(), s.errors);
        Ok(s)
    }

    /// A brain for an NPC with this battle goal (None: the map has no script for it).
    pub fn brain(&self, battle: i32) -> Option<Brain> {
        let p = self.battle.get(&battle)?;
        if matches!(self.lua.global(&format!("{p}_Activate")), Value::Nil) {
            return None;
        }
        Some(Brain { battle, ..Default::default() })
    }

    /// Runs one think step; returns the body command.
    pub fn tick(&mut self, b: &mut Brain, sense: Sense, dt: f32) -> AiCmd {
        b.sense = sense;
        for t in b.timers.iter_mut() {
            *t -= dt;
        }
        let top = match b.top {
            Some(t) if b.goals.get(t).is_some_and(|g| g.is_some()) => t,
            _ => {
                b.goals.clear();
                let g = new_goal(b.battle, -1.0, vec![], self.prefix.get(&b.battle).cloned());
                b.goals.push(Some(g));
                b.top = Some(0);
                0
            }
        };
        b.cmd = AiCmd::Idle;
        let r = self.update(b, top, dt);
        if r != RESULT_CONTINUE {
            self.terminate(b, top);
            b.top = None;
        }
        b.cmd
    }

    /// Clears the goal tree (the NPC left battle or was reset).
    pub fn reset(&mut self, b: &mut Brain) {
        if let Some(t) = b.top.take() {
            self.terminate(b, t);
        }
        b.goals.clear();
        b.cmd = AiCmd::Idle;
    }

    fn call(&mut self, b: &mut Brain, goal: usize, f: &str) -> Option<Value> {
        let name = format!("{}_{f}", b.goals[goal].as_ref()?.lua.as_ref()?);
        let mut ctx = Ctx { brain: b, unknown: &mut self.unknown, prefix: &self.prefix, dist_ids: self.dist_ids, target_ids: &self.target_ids, regions: &self.regions };
        match self.lua.call_global(&name, &[Value::Obj(0), Value::Obj(goal as u32 + 1)], &mut ctx) {
            Ok(r) => r.map(|v| v.into_iter().next().unwrap_or_default()),
            Err(e) => {
                self.errors += 1;
                if self.errors < 50 {
                    crate::logln!("ai: {name}: {e}");
                }
                None
            }
        }
    }

    fn update(&mut self, b: &mut Brain, gi: usize, dt: f32) -> i32 {
        let Some(g) = b.goals[gi].as_mut() else { return RESULT_FAILED };
        g.time += dt;
        if g.life >= 0.0 {
            g.life -= dt;
        }
        if !g.activated {
            g.activated = true;
            if g.lua.is_some() {
                if b.trace {
                    crate::logln!("ai: activate {} {:?}", g.lua.as_deref().unwrap_or("?"), g.params);
                }
                // Lua goals without Activate (missing function) fail.
                if self.call(b, gi, "Activate").is_none() && matches!(self.lua.global(&format!("{}_Activate", b.goals[gi].as_ref().unwrap().lua.as_deref().unwrap_or(""))), Value::Nil) {
                    return RESULT_FAILED;
                }
            }
        }
        // Run the front sub goal.
        if let Some(&c) = b.goals[gi].as_ref().and_then(|g| g.subs.front()) {
            let r = self.update(b, c, dt);
            if r != RESULT_CONTINUE {
                self.terminate(b, c);
                let g = b.goals[gi].as_mut().unwrap();
                g.subs.pop_front();
                if r == RESULT_FAILED {
                    // A failed step abandons the rest of the plan.
                    let rest: Vec<usize> = g.subs.drain(..).collect();
                    for s in rest {
                        self.terminate(b, s);
                    }
                }
            }
        }
        let g = b.goals[gi].as_ref().unwrap();
        let mut r = if g.lua.is_some() {
            let r = self.call(b, gi, "Update").and_then(|v| v.num()).map_or(RESULT_CONTINUE, |n| n as i32);
            // Lua stubs (empty Activate, Update returns Continue) are engine goals with script hooks.
            let g = b.goals[gi].as_ref().unwrap();
            if r == RESULT_CONTINUE && !g.had_subs && is_engine_goal(&self.lua_goal_name(g.id)) {
                self.primitive(b, gi)
            } else {
                r
            }
        } else {
            self.primitive(b, gi)
        };
        let g = b.goals[gi].as_ref().unwrap();
        if r == RESULT_CONTINUE {
            if g.had_subs && g.subs.is_empty() && g.lua.is_some() {
                r = RESULT_SUCCESS;
            } else if g.life < 0.0 && g.life > -1e9 && g.life_limited() {
                r = if g.lua.is_none() || g.life_success { RESULT_SUCCESS } else { RESULT_FAILED };
            }
        }
        r
    }

    fn terminate(&mut self, b: &mut Brain, gi: usize) {
        let Some(g) = b.goals.get(gi).and_then(|g| g.as_ref()) else { return };
        let subs: Vec<usize> = g.subs.iter().copied().collect();
        for s in subs {
            self.terminate(b, s);
        }
        if b.goals[gi].as_ref().is_some_and(|g| g.lua.is_some() && g.activated) {
            self.call(b, gi, "Terminate");
        }
        b.goals[gi] = None;
    }

    /// Engine goals. Returns the goal result and sets `b.cmd`.
    fn primitive(&mut self, b: &mut Brain, gi: usize) -> i32 {
        let s = b.sense;
        let g = b.goals[gi].as_ref().unwrap();
        let id = g.id;
        let name = self.lua_goal_name(id);
        let p = |i: usize| g.params.get(i).cloned().unwrap_or_default();
        let pn = |i: usize| p(i).num().unwrap_or(0.0) as f32;
        let pb = |i: usize| match p(i) {
            Value::Bool(b) => b,
            Value::Num(n) => n != 0.0,
            _ => false,
        };
        let point = |v: &Value| target_point(&s, &self.target_ids, v);
        let dist_of = |v: &Value| resolve_dist(&s, self.dist_ids, v);
        let hdist = |t: [f32; 3]| ((t[0] - s.pos[0]).powi(2) + (t[2] - s.pos[2]).powi(2)).sqrt();
        let (started, time) = (g.started, g.time);
        let mut start = None;
        let r = match name.as_str() {
            // (EzStateID, target, successDist, turnTime, frontAngle, ...)
            "CommonAttack" | "NonspinningAttack" | "AttackTunableSpin" | "ComboAttack" | "ComboRepeat" | "ComboFinal" | "GuardBreakAttack" | "DashAttack_Attack" | "SpinStep" | "StepSafety" | "ApproachStep" | "Attack" => {
                let (anim, tgt) = if matches!(name.as_str(), "StepSafety") { (step_anim(pn(0) as i32, pn(1) as i32), p(2)) } else { (pn(0) as i32, p(1)) };
                match started {
                    None => {
                        // Face the target before swinging (turnTime budget). One with none
                        // (TARGET_NONE: a human NPC's change of weapon) acts at once: it used to
                        // face its own spot, which keeps the facing, for the whole turnTime.
                        let to = point(&tgt).unwrap_or(s.pos);
                        let ang = (to[0] - s.pos[0]).atan2(to[2] - s.pos[2]);
                        let off = if hdist(to) < 0.01 { 0.0 } else { crate::actor::wrap_angle(ang - s.facing).abs() };
                        if s.busy {
                            b.cmd = AiCmd::Idle;
                        } else if off > 0.5 && time < pn(3).max(1.0) && name != "StepSafety" {
                            b.cmd = AiCmd::Face { to };
                        } else {
                            b.cmd = AiCmd::Act { anim };
                            start = Some(s.acts);
                        }
                        RESULT_CONTINUE
                    }
                    Some(n) if s.act_missing => {
                        let _ = n;
                        RESULT_FAILED
                    }
                    Some(n) if s.acts > n && !s.busy => RESULT_SUCCESS,
                    Some(_) if time > 8.0 => RESULT_FAILED,
                    Some(_) => RESULT_CONTINUE,
                }
            }
            // (target, dirType, dist, ?, walk)
            "MoveToSomewhere" | "ApproachTarget" | "ApproachSettingDirection" | "MoveToSomewhere_SpeedChange" => {
                let (to, stop, walk) = (point(&p(0)), dist_of(&p(2)).max(0.3), pb(4));
                match to {
                    Some(t) if hdist(t) > stop => {
                        b.cmd = AiCmd::Move { to: t, walk };
                        RESULT_CONTINUE
                    }
                    Some(_) => RESULT_SUCCESS,
                    None => RESULT_FAILED,
                }
            }
            // (target, dist, lookTarget, walk)
            "LeaveTarget" | "BackToHome" | "KeepDist" => {
                let Some(t) = point(&p(0)) else { return RESULT_FAILED };
                if name == "BackToHome" {
                    if hdist(s.home) < 0.5 {
                        return RESULT_SUCCESS;
                    }
                    b.cmd = AiCmd::Move { to: s.home, walk: true };
                    return RESULT_CONTINUE;
                }
                let far = dist_of(&p(1));
                if hdist(t) >= far {
                    return RESULT_SUCCESS;
                }
                b.cmd = AiCmd::Back { from: t, walk: pb(3) };
                RESULT_CONTINUE
            }
            // (target, right, angle, lookTarget, walk)
            "SidewayMove" => {
                let Some(t) = point(&p(0)) else { return RESULT_FAILED };
                b.cmd = AiCmd::Strafe { around: t, right: pn(1) != 0.0, walk: pb(4) };
                // Ends when the swept angle is reached (approximated by time at walking pace).
                if time * 40.0 >= pn(2).max(15.0) {
                    RESULT_SUCCESS
                } else {
                    RESULT_CONTINUE
                }
            }
            "Turn" | "TurnAround" | "SpecialTurn" => {
                let Some(t) = point(&p(0)) else { return RESULT_FAILED };
                let ang = (t[0] - s.pos[0]).atan2(t[2] - s.pos[2]);
                if crate::actor::wrap_angle(ang - s.facing).abs() < 0.2 {
                    return RESULT_SUCCESS;
                }
                b.cmd = AiCmd::Face { to: t };
                RESULT_CONTINUE
            }
            // (ezstate, target, ...)
            "Guard" => {
                b.cmd = AiCmd::Guard { to: point(&p(1)).unwrap_or(s.pos) };
                RESULT_CONTINUE
            }
            // Wait/Stay and anything unknown: stand still facing the target until life ends.
            _ => {
                if !matches!(name.as_str(), "Wait" | "Stay" | "NonBattleAct" | "Normal" | "NonspinningComboAttack") && self.unknown.insert(format!("goal {name}")) {
                    crate::logln!("ai: primitive goal {name} ({id}) unsupported; waiting");
                }
                if let Some(t) = point(&p(0)).filter(|_| matches!(name.as_str(), "Wait" | "Stay")) {
                    let ang = (t[0] - s.pos[0]).atan2(t[2] - s.pos[2]);
                    if crate::actor::wrap_angle(ang - s.facing).abs() > 0.6 {
                        b.cmd = AiCmd::Face { to: t };
                    }
                }
                if b.goals[gi].as_ref().unwrap().life < 0.0 && !b.goals[gi].as_ref().unwrap().life_limited() {
                    RESULT_SUCCESS
                } else {
                    RESULT_CONTINUE
                }
            }
        };
        if let Some(n) = start {
            b.goals[gi].as_mut().unwrap().started = Some(n);
        }
        r
    }

    fn lua_goal_name(&self, id: i32) -> String {
        self.prefix.get(&id).cloned().unwrap_or_else(|| format!("goal{id}"))
    }
}

impl Goal {
    fn life_limited(&self) -> bool {
        self.life > -1e8
    }
}

fn new_goal(id: i32, life: f32, params: Vec<Value>, lua: Option<String>) -> Goal {
    Goal {
        id,
        // Negative life: unlimited.
        life: if life < 0.0 { -1e9 } else { life },
        params,
        subs: VecDeque::new(),
        had_subs: false,
        activated: false,
        lua,
        started: None,
        time: 0.0,
        numbers: [0.0; 16],
        timers: [0.0; 16],
        life_success: true,
    }
}

fn is_engine_goal(name: &str) -> bool {
    matches!(
        name,
        "CommonAttack" | "NonspinningAttack" | "AttackTunableSpin" | "ComboAttack" | "ComboRepeat" | "ComboFinal" | "GuardBreakAttack" | "DashAttack_Attack" | "SpinStep" | "StepSafety" | "ApproachStep" | "Attack"
            | "MoveToSomewhere" | "ApproachTarget" | "ApproachSettingDirection" | "MoveToSomewhere_SpeedChange" | "LeaveTarget" | "BackToHome" | "KeepDist" | "SidewayMove" | "Turn" | "TurnAround" | "SpecialTurn" | "Guard" | "Wait" | "Stay"
    )
}

/// Step EzState ids: 6000 front, 6001 back, 6002 left, 6003 right (DS1 enemy steps).
fn step_anim(_ezs: i32, dir: i32) -> i32 {
    6000 + dir.clamp(0, 3)
}

fn target_point(s: &Sense, ids: &HashMap<i64, &'static str>, v: &Value) -> Option<[f32; 3]> {
    match ids.get(&(v.num()? as i64)).copied() {
        Some("TARGET_SELF") => Some(s.pos),
        Some("POINT_INITIAL") => Some(s.home),
        Some("TARGET_NONE") => None,
        _ => s.target.map(|t| t.0),
    }
}

fn resolve_dist(s: &Sense, ids: [f64; 5], v: &Value) -> f32 {
    let Some(n) = v.num() else { return 0.0 };
    match ids.iter().position(|&i| i == n) {
        Some(4) => 0.0,
        Some(k) => s.dists[k],
        None => n as f32,
    }
}

/// Host context of one Lua callback.
struct Ctx<'a> {
    brain: &'a mut Brain,
    unknown: &'a mut HashSet<String>,
    prefix: &'a HashMap<i32, String>,
    dist_ids: [f64; 5],
    target_ids: &'a HashMap<i64, &'static str>,
    regions: &'a HashMap<i32, crate::msb::Region>,
}

impl Ctx<'_> {
    fn unknown(&mut self, what: String) {
        if self.unknown.insert(what.clone()) {
            crate::logln!("ai: unsupported {what}");
        }
    }

    fn add_sub(&mut self, lua: &Lua, parent: usize, args: &[Value], front: bool) -> Value {
        let id = args.first().and_then(Value::num).unwrap_or(0.0) as i32;
        let life = args.get(1).and_then(Value::num).unwrap_or(-1.0) as f32;
        let prefix = self.prefix.get(&id).cloned();
        let mut g = new_goal(id, life, args.get(2..).unwrap_or(&[]).to_vec(), prefix);
        // Only goals with a Lua Activate are scripted; the rest are engine primitives.
        if g.lua.as_ref().is_some_and(|p| matches!(lua.global(&format!("{p}_Activate")), Value::Nil)) {
            g.lua = None;
        }
        let b = &mut *self.brain;
        let gi = b.goals.len();
        if b.trace {
            crate::logln!("ai:   + {}({}) life {life} {:?}{}", self.prefix.get(&id).map_or("?", |s| s.as_str()), id, g.params, if g.lua.is_some() { " [lua]" } else { "" });
        }
        b.goals.push(Some(g));
        if let Some(pg) = b.goals.get_mut(parent).and_then(|g| g.as_mut()) {
            pg.had_subs = true;
            if front {
                pg.subs.push_front(gi);
            } else {
                pg.subs.push_back(gi);
            }
        }
        Value::Obj(gi as u32 + 1)
    }
}

fn num(v: f64) -> Vec<Value> {
    vec![Value::Num(v)]
}
fn boolean(v: bool) -> Vec<Value> {
    vec![Value::Bool(v)]
}

impl Host for Ctx<'_> {
    fn native(&mut self, _lua: &mut Lua, name: &str, args: &[Value]) -> Result<Vec<Value>> {
        let _ = args;
        if name.starts_with("REGISTER_") || name == "ENABLE_COMBO_ATK_CANCEL" {
            return Ok(vec![]);
        }
        self.unknown(format!("function {name}"));
        Ok(vec![])
    }

    fn method(&mut self, lua: &mut Lua, obj: u32, name: &str, args: &[Value]) -> Result<Vec<Value>> {
        let a = |i: usize| args.get(i).cloned().unwrap_or_default();
        let an = |i: usize| a(i).num().unwrap_or(0.0);
        let s = self.brain.sense;
        if obj > 0 {
            // Goal methods.
            let gi = obj as usize - 1;
            if !self.brain.goals.get(gi).is_some_and(|g| g.is_some()) {
                return Ok(vec![]);
            }
            return Ok(match name {
                "AddSubGoal" => vec![self.add_sub(lua, gi, args, false)],
                "AddSubGoal_Front" => vec![self.add_sub(lua, gi, args, true)],
                "ClearSubGoal" => {
                    let g = self.brain.goals[gi].as_mut().unwrap();
                    let subs: Vec<usize> = g.subs.drain(..).collect();
                    for s in subs {
                        // Terminate callbacks are skipped for cleared goals (state is dropped).
                        self.brain.goals[s] = None;
                    }
                    vec![]
                }
                "GetParam" => vec![self.brain.goals[gi].as_ref().unwrap().params.get(an(0) as usize).cloned().unwrap_or_default()],
                "GetLife" => {
                    let l = self.brain.goals[gi].as_ref().unwrap().life;
                    num(if l < -1e8 { -1.0 } else { l.max(0.0) as f64 })
                }
                "GetSubGoalNum" => num(self.brain.goals[gi].as_ref().unwrap().subs.len() as f64),
                "SetNumber" => {
                    if let Some(n) = self.brain.goals[gi].as_mut().unwrap().numbers.get_mut(an(0) as usize) {
                        *n = an(1);
                    }
                    vec![]
                }
                "GetNumber" => num(self.brain.goals[gi].as_ref().unwrap().numbers.get(an(0) as usize).copied().unwrap_or(0.0)),
                "SetTimer" => {
                    if let Some(t) = self.brain.goals[gi].as_mut().unwrap().timers.get_mut(an(0) as usize) {
                        *t = an(1) as f32;
                    }
                    vec![]
                }
                "IsFinishTimer" => boolean(self.brain.goals[gi].as_ref().unwrap().timers.get(an(0) as usize).is_none_or(|t| *t <= 0.0)),
                "SetLifeEndSuccess" => {
                    self.brain.goals[gi].as_mut().unwrap().life_success = a(0).truthy();
                    vec![]
                }
                "GetId" => num(self.brain.goals[gi].as_ref().unwrap().id as f64),
                "GetBattleGoalId" => num(self.brain.battle as f64),
                // Tuning hooks with no effect on this engine's movement model.
                "SetTargetRange" | "SetFailedEndOption" | "SetLifeEndFailed" | "SetNoUpdateInterupt" | "SetTimerSkip" | "TimingSetTimer" | "TimingSetNumber" | "SetManagementGoal" => vec![],
                _ => {
                    self.unknown(format!("goal:{name}"));
                    vec![]
                }
            });
        }
        let target = |v: &Value| target_point(&s, self.target_ids, v);
        let hd = |t: [f32; 3]| ((t[0] - s.pos[0]).powi(2) + (t[2] - s.pos[2]).powi(2)).sqrt();
        let rel_angle = |t: [f32; 3]| crate::actor::wrap_angle((t[0] - s.pos[0]).atan2(t[2] - s.pos[2]) - s.facing).to_degrees();
        let _ = &self.dist_ids;
        Ok(match name {
            "GetDist" | "GetDistXZ" => num(target(&a(0)).map_or(1e4, hd) as f64),
            "GetDistYSigned" => num(target(&a(0)).map_or(0.0, |t| t[1] - s.pos[1]) as f64),
            "GetTimer" => num(self.brain.timers.get(an(0) as usize).copied().unwrap_or(0.0).max(0.0) as f64),
            "GetNpcThinkParamID" | "DbgGetForceActIdx" => num(0.0),
            "GetEquipWeaponIndex" => num(s.weapon_index.get(an(0) as usize).copied().unwrap_or(0) as f64),
            "GetDistY" => num(target(&a(0)).map_or(0.0, |t| t[1] - s.pos[1]) as f64),
            "GetRandam_Int" => {
                let (lo, hi) = (an(0), an(1));
                num(lo + (rand(lua) * (hi - lo + 1.0)).floor().min(hi - lo))
            }
            "GetRandam_Float" => num(an(0) + rand(lua) * (an(1) - an(0))),
            "GetEventRequest" => num(s.event_request.get(an(0).max(0.0) as usize).copied().unwrap_or(0) as f64),
            "GetHpRate" => num(match target(&a(0)) {
                Some(_) if self.target_ids.get(&(an(0) as i64)) == Some(&"TARGET_SELF") => s.hp_rate as f64,
                Some(_) => s.target.map_or(1.0, |t| t.2) as f64,
                None => 1.0,
            }),
            "GetHp" => num((s.hp_rate * 100.0) as f64),
            "GetSpRate" => num(1.0),
            // IsInsideTarget(target, dirType, angle): the target is inside a cone around
            // our front/back/left/right.
            "IsInsideTarget" => {
                let Some(t) = target(&a(0)) else { return Ok(boolean(false)) };
                let dir = an(1) as i32;
                let centre = lua_dir_angle(lua, dir);
                boolean(crate::actor::wrap_angle((rel_angle(t) - centre).to_radians()).to_degrees().abs() <= an(2) as f32 * 0.5)
            }
            "IsInsideTargetEx" => {
                let Some(t) = target(&a(0)) else { return Ok(boolean(false)) };
                let centre = lua_dir_angle(lua, an(2) as i32);
                let inside = crate::actor::wrap_angle((rel_angle(t) - centre).to_radians()).to_degrees().abs() <= an(3) as f32 * 0.5;
                boolean(inside && hd(t) <= an(4) as f32)
            }
            "GetTargetAngle" | "GetToTargetAngle" => num(target(&a(0)).map_or(0.0, rel_angle) as f64),
            "IsSearchTarget" | "IsFindTarget" => boolean(s.target.is_some()),
            // (target, region entity): unknown regions count as inside (the fight stays put).
            "IsInsideTargetRegion" | "IsInsideMsbRegion" => {
                let Some(t) = target(&a(0)) else { return Ok(boolean(false)) };
                boolean(self.regions.get(&(an(1) as i32)).is_none_or(|r| r.contains(t)))
            }
            "GetDistAtoB" => num(match (target(&a(0)), target(&a(1))) {
                (Some(p), Some(q)) => ((p[0] - q[0]).powi(2) + (p[2] - q[2]).powi(2)).sqrt() as f64,
                _ => 1e4,
            }),
            "TurnTo" => {
                if let Some(t) = target(&a(0)) {
                    if matches!(self.brain.cmd, AiCmd::Idle) {
                        self.brain.cmd = AiCmd::Face { to: t };
                    }
                }
                vec![]
            }
            // Direct EzState request (anim id is the largest numeric argument).
            "DoEzAction" => {
                let anim = args.iter().filter_map(Value::num).fold(0.0f64, f64::max) as i32;
                if anim >= 100 && !s.busy {
                    self.brain.cmd = AiCmd::Act { anim };
                }
                vec![]
            }
            "GetWepCateRight" => num(s.weapon_cate[1] as f64),
            "GetWepCateLeft" => num(s.weapon_cate[0] as f64),
            "HasSpecialEffectId" => boolean(self.target_ids.get(&(an(0) as i64)) == Some(&"TARGET_SELF") && s.effects.contains(&(an(1) as i64))),
            "IsTargetGuard" | "IsSearchHighTarget" | "IsSearchLowTarget" | "IsLadderAct" | "IsActiveGoal" | "HasSpecialEffectAttribute" | "IsTargetOutOfRangeInterruptSlot" | "IsTouchBreakableObject" | "IsVisibleTarget" | "IsLookToTarget" | "IsOnNearMesh" | "IsChangeState" | "IsEnableTeamAttackTicket" => {
                boolean(matches!(name, "IsVisibleTarget" | "IsLookToTarget") && s.target.is_some())
            }
            "IsInterupt" => {
                let damaged = lua.global("INTERUPT_Damaged").num();
                boolean(s.damaged && damaged == Some(an(0)))
            }
            "GetTeamRecordCount" | "GetTeamOrder" | "GetMovePointNumber" | "GetCurrTargetType" | "GetTargetType" | "GetPartsDmg" | "GetAttackPassedTime" | "GetMapHitRadius" | "GetLatestSoundTargetRank" | "GetIdTimer" => num(0.0),
            "GetExcelParam" => num(0.0),
            "SetNumber" => {
                if let Some(n) = self.brain.numbers.get_mut(an(0) as usize) {
                    *n = an(1);
                }
                vec![]
            }
            "GetNumber" => num(self.brain.numbers.get(an(0) as usize).copied().unwrap_or(0.0)),
            "SetTimer" | "StartIdTimer" => {
                if let Some(t) = self.brain.timers.get_mut(an(0) as usize) {
                    *t = an(1) as f32;
                }
                vec![]
            }
            "IsFinishTimer" => boolean(self.brain.timers.get(an(0) as usize).is_none_or(|t| *t <= 0.0)),
            // Requests that only matter for engine features not modelled yet.
            "SetEventMoveTarget" | "ChangeNoMoveEvent" | "SetEnableMoveTargetFlag" | "TeamHelp_ReplyHelp" | "TeamHelp_ValidateHelp" | "SetStringIndexedNumber" | "SetNoUpdateInterupt" | "ClearSubGoal" | "DeleteTeamRecord" | "Replanning" | "SetTeamRecord" | "ChangeBattleTarget" | "AddObserveSpecialEffectAttribute" | "AddObserveArea" | "SetLatestSoundTargetRank" => vec![],
            _ => {
                self.unknown(format!("ai:{name}"));
                // Unknown queries answer "no" / 0 so script comparisons keep working.
                if ["Is", "Has", "Chk", "Can"].iter().any(|p| name.starts_with(p)) {
                    boolean(false)
                } else {
                    num(0.0)
                }
            }
        })
    }
}

fn rand(lua: &mut Lua) -> f64 {
    lua.rng ^= lua.rng << 13;
    lua.rng ^= lua.rng >> 7;
    lua.rng ^= lua.rng << 17;
    (lua.rng >> 11) as f64 / (1u64 << 53) as f64
}

/// Centre angle (degrees, relative to facing) of an AI_DIR_TYPE value.
fn lua_dir_angle(lua: &Lua, dir: i32) -> f32 {
    for (n, a) in [("AI_DIR_TYPE_F", 0.0), ("AI_DIR_TYPE_B", 180.0), ("AI_DIR_TYPE_L", -90.0), ("AI_DIR_TYPE_R", 90.0)] {
        if lua.global(n).num() == Some(dir as f64) {
            return a;
        }
    }
    0.0
}

/// Offline run of a battle goal against a scripted body and a target circling at
/// varying distance; returns the issued commands (for the CLI and tests).
pub fn simulate(ai: &mut AiScripts, battle: i32, secs: f32) -> Vec<(f32, AiCmd)> {
    if let Ok(names) = std::env::var("OPENDS_LUA_DUMP") {
        for n in names.split(',') {
            if let Some(pre) = n.strip_suffix('*') {
                let g = ai.lua.globals.clone();
                let mut k = Value::Nil;
                let mut found = Vec::new();
                while let Some((key, _)) = g.borrow().next(&k) {
                    if let Value::Str(s) = &key {
                        if s.starts_with(pre) {
                            found.push(s.to_string());
                        }
                    }
                    k = key;
                }
                let vals: Vec<String> = found.iter().map(|f| format!("{f}={:?}", ai.lua.global(f))).collect();
                crate::logln!("globals {pre}*: {vals:?}");
                continue;
            }
            if let Value::Func(c) = ai.lua.global(n) {
                crate::logln!("dump {n}: {:?}", c.proto.consts);
                if std::env::var("OPENDS_LUA_DIS").is_ok() {
                    for (pc, i) in c.proto.code.iter().enumerate() {
                        let (op, a, b, cc, bx) = (i & 63, i >> 24, (i >> 15) & 511, (i >> 6) & 511, i >> 6);
                        crate::logln!("  {pc:4} op{op:2} A{a} B{b} C{cc} Bx{bx} sBx{}", bx as i32 - 131071);
                    }
                }
                for (i, q) in c.proto.protos.iter().enumerate() {
                    crate::logln!("  sub{i}: line {} params {} nups {} {:?}", q.line, q.params, q.nups, q.consts);
                    if std::env::var("OPENDS_LUA_DIS").is_ok() {
                        for (pc, i) in q.code.iter().enumerate() {
                            crate::logln!("    {pc:4} op{:2} A{} B{} C{}", i & 63, i >> 24, (i >> 15) & 511, (i >> 6) & 511);
                        }
                    }
                }
            }
        }
    }
    let Some(mut b) = ai.brain(battle) else { return vec![] };
    b.trace = std::env::var("OPENDS_AI_TRACE").is_ok();
    let mut s = Sense { hp_rate: 1.0, dists: [1.5, 3.5, 10.0, 20.0], ..Default::default() };
    let (mut busy, mut out, dt) = (0.0f32, Vec::new(), 1.0 / 30.0);
    let mut last = None;
    for k in 0..(secs / dt) as usize {
        let t = k as f32 * dt;
        let r = 2.0 + 4.0 * (0.5 + 0.5 * (t * 0.3).sin());
        s.target = Some(([s.pos[0] + r * (t * 0.2).sin(), 0.0, s.pos[2] + r * (t * 0.2).cos()], 0.0, 1.0));
        s.busy = busy > 0.0;
        busy -= dt;
        let c = ai.tick(&mut b, s, dt);
        match c {
            AiCmd::Act { .. } if !s.busy => {
                s.acts += 1;
                busy = 1.2;
            }
            AiCmd::Move { to, walk } => {
                let d = [to[0] - s.pos[0], to[2] - s.pos[2]];
                let l = (d[0] * d[0] + d[1] * d[1]).sqrt().max(1e-3);
                let v = if walk { 1.5 } else { 4.0 } * dt;
                s.pos[0] += d[0] / l * v;
                s.pos[2] += d[1] / l * v;
                s.facing = d[0].atan2(d[1]);
            }
            AiCmd::Face { to } | AiCmd::Guard { to } => s.facing = (to[0] - s.pos[0]).atan2(to[2] - s.pos[2]),
            _ => {}
        }
        let kind = std::mem::discriminant(&c);
        if last != Some(kind) || matches!(c, AiCmd::Act { .. }) && !s.busy {
            out.push((t, c));
        }
        last = Some(kind);
    }
    out
}

/// Debug: summary of a call into the scripts (for the CLI).
pub fn describe(v: &[Value]) -> String {
    v.iter().map(tostring).collect::<Vec<_>>().join(", ")
}
