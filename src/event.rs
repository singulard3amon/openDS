//! EMEVD event interpreter (DS1).
//!
//! Event instances are spawned by `InitializeEvent` (2000[0]) from the constructor event 0 (and 50).
//! Each instance has its own parameter block, program counter, condition groups (MAIN = 0,
//! AND 1..8, OR -1..-7) and compiled group results. The VM owns control flow, timers and event
//! flags; everything that touches the world (characters, objects, areas, messages, ...) goes
//! through the [`World`] trait so the interpreter stays testable without a renderer.
//!
//! Semantics (instruction layouts in [`crate::instr`]):
//! * `IF*` conditions register into a group; a condition on MAIN blocks the event until MAIN
//!   (all MAIN conditions, which usually include `IfConditionGroup` on AND/OR groups) passes.
//!   On pass every group's result is "compiled" (stored for `SKIP/END IF ... (Compiled)`) and
//!   the uncompiled conditions are cleared.
//! * Event flag type 1 = "event id" (set ON when the event ends), type 2 = "event id + slot".
//! * `END` with type 1 restarts the event from the top; type 0 ends it. Both set the event's
//!   flag (boss intros wait on fog events that restart).
use crate::emevd::{Emevd, Event};
use crate::talk::Flags;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Arg {
    I(i64),
    F(f32),
}

impl Arg {
    pub fn i(self) -> i64 {
        match self {
            Arg::I(v) => v,
            Arg::F(f) => f as i64,
        }
    }
    pub fn f(self) -> f32 {
        match self {
            Arg::I(v) => v as f32,
            Arg::F(f) => f,
        }
    }
}

/// (label, layout codes) of a DS1 instruction ([`crate::instr::LAYOUTS`]).
pub fn info(bank: u32, id: u32) -> Option<(&'static str, &'static str)> {
    crate::instr::LAYOUTS.iter().find(|e| e.0 == bank && e.1 == id).map(|e| (e.2, e.3))
}

/// Decodes packed arguments (natural alignment). Unknown instructions decode as i32 words.
/// `InitializeEvent` (2000[0]) is variadic: slot, event id, then i32 parameters.
pub fn decode(bank: u32, id: u32, b: &[u8]) -> Vec<Arg> {
    let types = match (bank, id) {
        (2000, 0) => "iI".to_string() + &"i".repeat(b.len().saturating_sub(8) / 4),
        _ => match info(bank, id) {
            Some((_, t)) => t.to_string(),
            None => "i".repeat(b.len() / 4),
        },
    };
    let mut out = Vec::with_capacity(types.len());
    let mut o = 0usize;
    for c in types.chars() {
        let sz = match c {
            'B' | 'b' => 1,
            'H' | 'h' => 2,
            _ => 4,
        };
        o = o.div_ceil(sz) * sz;
        let g = |n: usize| -> [u8; 4] {
            let mut x = [0u8; 4];
            for (k, v) in x.iter_mut().enumerate().take(n) {
                *v = b.get(o + k).copied().unwrap_or(0);
            }
            x
        };
        let v = g(sz);
        out.push(match c {
            'B' => Arg::I(v[0] as i64),
            'b' => Arg::I(v[0] as i8 as i64),
            'H' => Arg::I(u16::from_le_bytes([v[0], v[1]]) as i64),
            'h' => Arg::I(i16::from_le_bytes([v[0], v[1]]) as i64),
            'I' => Arg::I(u32::from_le_bytes(v) as i64),
            'f' => Arg::F(f32::from_le_bytes(v)),
            _ => Arg::I(i32::from_le_bytes(v) as i64),
        });
        o += sz;
    }
    out
}

fn fmt_arg(a: Arg) -> String {
    match a {
        Arg::I(v) => v.to_string(),
        Arg::F(f) => format!("{f:?}"),
    }
}

/// Human-readable disassembly of every event (parameter substitutions shown as `X<src>_<len>`).
pub fn listing(e: &Emevd) -> String {
    let mut s = String::new();
    for ev in &e.events {
        s += &format!("event {} (rest behaviour {}, {} params):\n", ev.id, ev.restart, ev.params.len());
        for (k, ins) in ev.instructions.iter().enumerate() {
            let name = info(ins.bank, ins.id).map_or("?", |i| i.0);
            let args = decode(ins.bank, ins.id, &ins.args);
            // Map arg index -> byte offset to show parameter substitutions.
            let offs = arg_offsets(ins.bank, ins.id, ins.args.len());
            let parts: Vec<String> = args
                .iter()
                .enumerate()
                .map(|(i, a)| {
                    let p = ev.params.iter().find(|p| p.instruction as usize == k && Some(&(p.dest as usize)) == offs.get(i));
                    match p {
                        Some(p) => format!("X{}_{}", p.src, p.len),
                        None => fmt_arg(*a),
                    }
                })
                .collect();
            s += &format!("  {k:3} {}[{:02}] {name}({})\n", ins.bank, ins.id, parts.join(", "));
        }
    }
    s
}

fn arg_offsets(bank: u32, id: u32, len: usize) -> Vec<usize> {
    let types = match (bank, id) {
        (2000, 0) => "iI".to_string() + &"i".repeat(len.saturating_sub(8) / 4),
        _ => info(bank, id).map(|i| i.1.to_string()).unwrap_or_else(|| "i".repeat(len / 4)),
    };
    let mut o = 0usize;
    types
        .chars()
        .map(|c| {
            let sz = match c {
                'B' | 'b' => 1,
                'H' | 'h' => 2,
                _ => 4,
            };
            o = o.div_ceil(sz) * sz;
            let r = o;
            o += sz;
            r
        })
        .collect()
}

pub fn compare(kind: i64, l: f64, r: f64) -> bool {
    match kind {
        0 => l == r,
        1 => l != r,
        2 => l > r,
        3 => l < r,
        4 => l >= r,
        5 => l <= r,
        _ => false,
    }
}

/// DS1's temporary event flags: the 5xxx block of each map's flags (`1AAB5xxx`).
/// - Examples: Solaire's summon 11015102, his walk into the Gargoyles' room 11015101, the boss
///   room entered 11015393.
/// - They hold only until the map reloads (death, rest, loading a save).
/// - The scripts show it. Each summonable NPC's walk through the boss fog (12 of them) and each
///   re-arming ambush is a 5xxx event that ends at once when its own flag is set. They run again
///   on every attempt.
/// - The one-time events (boss kills, gifts, the Asylum's first cutscene) are in the persistent
///   0xxx block.
pub fn temporary_flag(id: i64) -> bool {
    (10_000_000..20_000_000).contains(&id) && (id / 1000) % 10 == 5
}

pub fn flag(flags: &Flags, id: i64) -> bool {
    flags.get(&id).copied().unwrap_or(false)
}

/// Reads an "event value": `bits` consecutive flags starting at `base`, most significant first.
pub fn event_value(flags: &Flags, base: i64, bits: i64) -> i64 {
    (0..bits.clamp(0, 32)).fold(0, |v, k| (v << 1) | flag(flags, base + k) as i64)
}

pub fn set_event_value(flags: &mut Flags, base: i64, bits: i64, value: i64) {
    let bits = bits.clamp(0, 32);
    for k in 0..bits {
        flags.insert(base + k, (value >> (bits - 1 - k)) & 1 != 0);
    }
}

/// World side of the interpreter. Conditions return `None` when unsupported (treated as false and
/// logged once); commands return `false` when unsupported (logged once).
pub trait World {
    fn condition(&mut self, bank: u32, id: u32, a: &[Arg], flags: &Flags) -> Option<bool>;
    fn command(&mut self, bank: u32, id: u32, a: &[Arg], flags: &mut Flags) -> bool;
    /// True while entity `e` plays an animation the event waits for
    /// (ForceAnimationPlayback with shouldWaitForCompletion).
    fn anim_playing(&mut self, _e: i64) -> bool {
        false
    }
}

/// A world that supports nothing (unit tests, headless runs).
pub struct NullWorld;
impl World for NullWorld {
    fn condition(&mut self, _: u32, _: u32, _: &[Arg], _: &Flags) -> Option<bool> {
        None
    }
    fn command(&mut self, _: u32, _: u32, _: &[Arg], _: &mut Flags) -> bool {
        false
    }
}

#[derive(Debug, Clone)]
struct Cond {
    group: i8,
    ins: usize,
    /// Registration time (timer conditions) and resolved random target.
    t0: f32,
    target: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Block {
    None,
    /// Waiting for a group to reach a state (MAIN after an IF, or WAIT For Condition Group).
    Group(i8, bool),
    Until(f32),
    Flag(i64, i64),
    /// WAIT For Object Destroyed (state, entity).
    Object(i64, i64),
    /// ForceAnimationPlayback(.., shouldWaitForCompletion = 1): until the entity's animation ends.
    Anim(i64),
}

#[derive(Debug, Clone)]
pub struct Instance {
    pub event: u32,
    pub slot: i64,
    ev: usize,
    params: Vec<u8>,
    pc: usize,
    conds: Vec<Cond>,
    compiled: [Option<bool>; 16],
    block: Block,
    pub ended: bool,
    pub disabled: bool,
}

fn gi(g: i8) -> usize {
    (g as i32 + 7).clamp(0, 15) as usize
}

/// The EMEVD runtime for one loaded map (plus optional common events).
pub struct Events {
    pub scripts: Vec<Emevd>,
    index: HashMap<u32, (usize, usize)>,
    pub instances: Vec<Instance>,
    pub time: f32,
    rng: u32,
    logged: HashSet<(u32, u32)>,
    /// Count of executed instructions (diagnostics).
    pub executed: u64,
}

const STEP_LIMIT: usize = 2000;

impl Events {
    /// `scripts` are searched in order for event ids; the first script's constructor events
    /// (0 then 50) start immediately, as do those of every other script.
    pub fn new(scripts: Vec<Emevd>) -> Self {
        let mut index = HashMap::new();
        for (s, e) in scripts.iter().enumerate() {
            for (k, ev) in e.events.iter().enumerate() {
                index.entry(ev.id).or_insert((s, k));
            }
        }
        let mut me = Events { scripts, index, instances: Vec::new(), time: 0.0, rng: 0x1234_5678, logged: HashSet::new(), executed: 0 };
        me.start_constructors();
        me
    }

    /// Map reload after a death or a rest. The temporary flags are cleared (`temporary_flag`).
    /// Every instance is dropped and the constructors run again. The other flags persist, so
    /// finished one-time events end themselves at once.
    pub fn reload(&mut self, flags: &mut Flags) {
        flags.retain(|&id, _| !temporary_flag(id));
        self.start_constructors();
    }

    fn start_constructors(&mut self) {
        self.instances.clear();
        for s in 0..self.scripts.len() {
            for id in [50u32, 0] {
                if let Some(k) = self.scripts[s].events.iter().position(|e| e.id == id) {
                    self.spawn_at(id, 0, (s, k), Vec::new());
                }
            }
        }
    }

    fn event(&self, i: &Instance) -> &Event {
        let (s, k) = (i.ev >> 16, i.ev & 0xFFFF);
        &self.scripts[s].events[k]
    }

    fn spawn_at(&mut self, id: u32, slot: i64, (s, k): (usize, usize), params: Vec<u8>) {
        // One instance per event, slot and script: the map's and common's constructors are both
        // event 0 slot 0 and must both run (common's starts shared events such as NPC gifts).
        // A running one is left alone; one that ended runs again with the new parameters: the
        // Burg's gate lever by the church is armed again this way after every pull (11010611).
        if let Some(i) = self.instances.iter_mut().find(|i| i.event == id && i.slot == slot && i.ev == (s << 16) | k) {
            if i.ended && !i.disabled {
                crate::logln!("event {id} slot {slot}: initialized again");
                (i.params, i.pc, i.ended, i.block) = (params, 0, false, Block::None);
                i.conds.clear();
                i.compiled = [None; 16];
            }
            return;
        }
        self.instances.push(Instance {
            event: id,
            slot,
            ev: (s << 16) | k,
            params,
            pc: 0,
            conds: Vec::new(),
            compiled: [None; 16],
            block: Block::None,
            ended: false,
            disabled: false,
        });
    }

    /// Starts an event instance (InitializeEvent). Returns false if the event id is unknown.
    pub fn spawn(&mut self, id: u32, slot: i64, params: Vec<u8>) -> bool {
        match self.index.get(&id).copied() {
            Some(sk) => {
                self.spawn_at(id, slot, sk, params);
                true
            }
            None => false,
        }
    }

    pub fn running(&self) -> usize {
        self.instances.iter().filter(|i| !i.ended && !i.disabled).count()
    }

    /// Whether event `id` has an instance still running (not ended, not disabled).
    pub fn live(&self, id: u32) -> bool {
        self.instances.iter().any(|i| i.event == id && !i.ended && !i.disabled)
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / (1u32 << 24) as f32
    }

    fn log_once(&mut self, bank: u32, id: u32, what: &str) {
        if self.logged.insert((bank, id)) {
            let name = info(bank, id).map_or("?", |i| i.0);
            crate::logln!("emevd: {what} {bank}[{id:02}] {name}");
        }
    }

    /// Arguments of instruction `k` of instance `i` with the instance parameters patched in.
    fn args(&self, i: usize, k: usize) -> (u32, u32, Vec<Arg>) {
        let inst = &self.instances[i];
        let ev = self.event(inst);
        let ins = &ev.instructions[k];
        let mut b = ins.args.clone();
        for p in ev.params.iter().filter(|p| p.instruction as usize == k) {
            let (d, s, n) = (p.dest as usize, p.src as usize, p.len as usize);
            if d + n <= b.len() && s + n <= inst.params.len() {
                b[d..d + n].copy_from_slice(&inst.params[s..s + n]);
            }
        }
        (ins.bank, ins.id, decode(ins.bank, ins.id, &b))
    }

    /// Flag addressed by (type, id): 0 the id itself, 1 the current event's id, 2 event id + slot.
    fn flag_of(ev: (i64, i64), ty: i64, id: i64) -> i64 {
        match ty {
            1 => ev.0,
            2 => ev.0 + ev.1,
            _ => id,
        }
    }

    fn batch(flags: &Flags, op: i64, a: i64, b: i64) -> bool {
        let (lo, hi) = (a.min(b), a.max(b));
        let mut on = 0;
        let n = hi - lo + 1;
        for f in lo..=hi {
            on += flag(flags, f) as i64;
        }
        match op {
            0 => on == n,
            1 => on == 0,
            2 => on != 0,
            3 => on != n,
            _ => false,
        }
    }

    /// Evaluates a registered condition (instruction `c.ins` of instance `i`).
    fn eval_cond(&mut self, i: usize, c: &Cond, flags: &Flags, w: &mut dyn World) -> bool {
        let (bank, id, a) = self.args(i, c.ins);
        let slot = (self.instances[i].event as i64, self.instances[i].slot);
        let ai = |k: usize| a.get(k).map_or(0, |x| x.i());
        match (bank, id) {
            (0, 0) => self.eval_group(i, ai(2) as i8, flags, w) == (ai(1) != 0),
            (0, 1) => compare(ai(1), ai(2) as f64, ai(3) as f64),
            (1, 0..=3) => self.time - c.t0 >= c.target,
            (3, 0) => flag(flags, Self::flag_of(slot, ai(2), ai(3))) == (ai(1) != 0),
            (3, 1) => Self::batch(flags, ai(1), Self::flag_of(slot, ai(2), ai(3)), Self::flag_of(slot, ai(2), ai(4))),
            (3, 6) => matches!(ai(1), 0 | 3),
            (3, 10) => {
                let (lo, hi) = (ai(2).min(ai(3)), ai(2).max(ai(3)));
                let n = (lo..=hi).filter(|f| flag(flags, *f)).count();
                compare(ai(4), n as f64, ai(5) as f64)
            }
            (3, 12) => compare(ai(3), event_value(flags, ai(1), ai(2)) as f64, ai(4) as f64),
            (3, 17) => compare(ai(1), 0.0, ai(2) as f64),
            (3, 20) => compare(ai(3), event_value(flags, ai(1), ai(2)) as f64, event_value(flags, ai(4), ai(5)) as f64),
            (3, 21) => ai(1) != 0,
            (3, 22) => ai(1) == 0,
            _ => match w.condition(bank, id, &a, flags) {
                Some(b) => b,
                None => {
                    self.log_once(bank, id, "unsupported condition");
                    false
                }
            },
        }
    }

    fn eval_group(&mut self, i: usize, g: i8, flags: &Flags, w: &mut dyn World) -> bool {
        let conds: Vec<Cond> = self.instances[i].conds.iter().filter(|c| c.group == g).cloned().collect();
        if conds.is_empty() {
            return false;
        }
        let trace = std::env::var("OPENDS_EVENT_TRACE").ok().and_then(|s| s.parse::<u32>().ok()) == Some(self.instances[i].event);
        let mut ev = |s: &mut Self, c: &Cond| {
            let r = s.eval_cond(i, c, flags, w);
            if trace {
                let (bank, id, a) = s.args(i, c.ins);
                eprintln!("event {} slot {} group {g}: {bank}[{id:02}] {} {a:?} -> {r}", s.instances[i].event, s.instances[i].slot, info(bank, id).map_or("?", |x| x.0));
            }
            r
        };
        if g < 0 {
            conds.iter().any(|c| ev(self, c))
        } else {
            conds.iter().all(|c| ev(self, c))
        }
    }

    fn compile(&mut self, i: usize, flags: &Flags, w: &mut dyn World) {
        let groups: HashSet<i8> = self.instances[i].conds.iter().map(|c| c.group).collect();
        for g in groups {
            let r = self.eval_group(i, g, flags, w);
            self.instances[i].compiled[gi(g)] = Some(r);
        }
        self.instances[i].conds.clear();
    }

    /// Ends or restarts instance `i`. Either way its flag (event id + slot) goes ON, as in DS1:
    /// boss intros wait on the fog event that restarts after every pass (Bell Gargoyles'
    /// 11010000 on 11015390), and summon-sign events skip their area check once they have run
    /// (m10_00 11005039).
    fn end(&mut self, i: usize, restart: bool, flags: &mut Flags) {
        let inst = &mut self.instances[i];
        inst.conds.clear();
        inst.compiled = [None; 16];
        inst.block = Block::None;
        inst.pc = 0;
        inst.ended = !restart;
        flags.insert(inst.event as i64 + inst.slot, true);
    }

    /// Advances every instance by `dt` seconds.
    pub fn update(&mut self, dt: f32, flags: &mut Flags, w: &mut dyn World) {
        self.time += dt;
        let mut i = 0;
        while i < self.instances.len() {
            if !self.instances[i].ended && !self.instances[i].disabled {
                self.run(i, flags, w);
            }
            i += 1;
        }
    }

    fn unblocked(&mut self, i: usize, flags: &mut Flags, w: &mut dyn World) -> bool {
        match self.instances[i].block {
            Block::None => true,
            Block::Group(g, st) => {
                if self.eval_group(i, g, flags, w) == st {
                    self.compile(i, flags, w);
                    true
                } else {
                    false
                }
            }
            Block::Until(t) => self.time >= t,
            Block::Flag(f, st) => {
                if st == 2 {
                    true
                } else {
                    flag(flags, f) == (st != 0)
                }
            }
            Block::Object(st, ent) => w.condition(5, 0, &[Arg::I(0), Arg::I(st), Arg::I(ent)], flags).unwrap_or(false),
            Block::Anim(e) => !w.anim_playing(e),
        }
    }

    fn run(&mut self, i: usize, flags: &mut Flags, w: &mut dyn World) {
        for _ in 0..STEP_LIMIT {
            if !self.unblocked(i, flags, w) {
                return;
            }
            self.instances[i].block = Block::None;
            let n = self.event(&self.instances[i]).instructions.len();
            let pc = self.instances[i].pc;
            if pc >= n {
                self.end(i, false, flags);
                return;
            }
            self.executed += 1;
            self.instances[i].pc += 1;
            let (bank, id, a) = self.args(i, pc);
            let ai = |k: usize| a.get(k).map_or(0, |x| x.i());
            let slot = (self.instances[i].event as i64, self.instances[i].slot);
            // Condition instructions: banks below 1000 register into their result group.
            if bank < 1000 {
                let group = ai(0) as i8;
                let target = match (bank, id) {
                    (1, 0) => a[1].f(),
                    (1, 1) => ai(1) as f32 / 30.0,
                    (1, 2) => {
                        let r = self.rand();
                        a[1].f() + (a[2].f() - a[1].f()) * r
                    }
                    (1, 3) => {
                        let r = self.rand();
                        (ai(1) as f32 + (ai(2) - ai(1)) as f32 * r) / 30.0
                    }
                    _ => 0.0,
                };
                let c = Cond { group, ins: pc, t0: self.time, target };
                self.instances[i].conds.push(c);
                if group == 0 {
                    self.instances[i].block = Block::Group(0, true);
                }
                continue;
            }
            let skip = |s: &mut Self, lines: i64| s.instances[i].pc += lines.max(0) as usize;
            match (bank, id) {
                (1000, 0) => self.instances[i].block = Block::Group(ai(1) as i8, ai(0) != 0),
                (1000, 1) | (1000, 2) => {
                    let hit = self.eval_group(i, ai(2) as i8, flags, w) == (ai(1) != 0);
                    if hit {
                        if id == 1 {
                            skip(self, ai(0));
                        } else {
                            self.end(i, ai(0) == 1, flags);
                            return;
                        }
                    }
                }
                (1000, 3) => skip(self, ai(0)),
                (1000, 4) => {
                    self.end(i, ai(0) == 1, flags);
                    return;
                }
                (1000, 5) | (1000, 6) => {
                    if compare(ai(1), ai(2) as f64, ai(3) as f64) {
                        if id == 5 {
                            skip(self, ai(0));
                        } else {
                            self.end(i, ai(0) == 1, flags);
                            return;
                        }
                    }
                }
                (1000, 7) | (1000, 8) => {
                    let hit = self.instances[i].compiled[gi(ai(2) as i8)].unwrap_or(false) == (ai(1) != 0);
                    if hit {
                        if id == 7 {
                            skip(self, ai(0));
                        } else {
                            self.end(i, ai(0) == 1, flags);
                            return;
                        }
                    }
                }
                (1000, 9) => {}
                (1001, 0) => self.instances[i].block = Block::Until(self.time + a[0].f()),
                (1001, 1) => self.instances[i].block = Block::Until(self.time + ai(0) as f32 / 30.0),
                (1001, 2) => {
                    let r = self.rand();
                    self.instances[i].block = Block::Until(self.time + a[0].f() + (a[1].f() - a[0].f()) * r);
                }
                (1001, 3) => {
                    let r = self.rand();
                    self.instances[i].block = Block::Until(self.time + (ai(0) as f32 + (ai(1) - ai(0)) as f32 * r) / 30.0);
                }
                (1003, 0) => self.instances[i].block = Block::Flag(Self::flag_of(slot, ai(1), ai(2)), ai(0)),
                (1003, 1) | (1003, 2) => {
                    if flag(flags, Self::flag_of(slot, ai(2), ai(3))) == (ai(1) != 0) {
                        if id == 1 {
                            skip(self, ai(0));
                        } else {
                            self.end(i, ai(0) == 1, flags);
                            return;
                        }
                    }
                }
                (1003, 3) | (1003, 4) => {
                    if Self::batch(flags, ai(1), Self::flag_of(slot, ai(2), ai(3)), Self::flag_of(slot, ai(2), ai(4))) {
                        if id == 3 {
                            skip(self, ai(0));
                        } else {
                            self.end(i, ai(0) == 1, flags);
                            return;
                        }
                    }
                }
                (1003, 5) | (1003, 6) | (1003, 7) | (1003, 8) | (1005, 1) | (1005, 2) => {
                    let hit = match (bank, id) {
                        (1003, 5) | (1003, 6) => matches!(ai(1), 0 | 3),
                        (1003, _) => w.condition(3, 8, &[Arg::I(0), a[1], a[2], a[3]], flags).unwrap_or(false),
                        _ => w.condition(5, 0, &[Arg::I(0), a[1], a[2]], flags).unwrap_or(false),
                    };
                    if hit {
                        if matches!((bank, id), (1003, 5) | (1003, 7) | (1005, 1)) {
                            skip(self, ai(0));
                        } else {
                            self.end(i, ai(0) == 1, flags);
                            return;
                        }
                    }
                }
                (1005, 0) => self.instances[i].block = Block::Object(ai(0), ai(1)),
                (2000, 0) => {
                    let inst = &self.instances[i];
                    let ev = self.event(inst);
                    let ins = &ev.instructions[pc];
                    let mut raw = ins.args.clone();
                    for p in ev.params.iter().filter(|p| p.instruction as usize == pc) {
                        let (d, s, n) = (p.dest as usize, p.src as usize, p.len as usize);
                        if d + n <= raw.len() && s + n <= inst.params.len() {
                            raw[d..d + n].copy_from_slice(&inst.params[s..s + n]);
                        }
                    }
                    let params = raw.get(8..).unwrap_or(&[]).to_vec();
                    if !self.spawn(ai(1) as u32, ai(0), params) {
                        crate::logln!("emevd: InitializeEvent of unknown event {}", ai(1));
                    }
                }
                (2000, 1) => {
                    for x in self.instances.iter_mut().filter(|x| x.event as i64 == ai(1) && x.slot == ai(0)) {
                        x.ended = true;
                    }
                }
                (2000, 3) => self.instances[i].compiled = [None; 16],
                (2000, 2) | (2000, 4) | (2000, 5) => {}
                (2003, 2) => {
                    let v = match ai(1) {
                        2 => !flag(flags, ai(0)),
                        s => s != 0,
                    };
                    flags.insert(ai(0), v);
                }
                (2003, 8) => {
                    for x in self.instances.iter_mut().filter(|x| x.event as i64 == ai(0) && x.slot == ai(1)) {
                        x.disabled = ai(2) == 0;
                    }
                }
                (2003, 9) => {
                    let v = !flag(flags, ai(0));
                    flags.insert(ai(0), v);
                }
                (2003, 17) => {
                    let (lo, hi) = (ai(0).min(ai(1)), ai(0).max(ai(1)));
                    let f = lo + ((self.rand() * (hi - lo + 1) as f32) as i64).min(hi - lo);
                    flags.insert(f, ai(2) != 0);
                }
                (2003, 22) => {
                    let (lo, hi) = (ai(0).min(ai(1)), ai(0).max(ai(1)));
                    for f in lo..=hi {
                        let v = if ai(2) == 2 { !flag(flags, f) } else { ai(2) != 0 };
                        flags.insert(f, v);
                    }
                }
                (2003, 31) => {
                    let v = (event_value(flags, ai(0), ai(1)) + 1).min(ai(2));
                    set_event_value(flags, ai(0), ai(1), v);
                }
                (2003, 32) => set_event_value(flags, ai(0), ai(1), 0),
                (2003, 42) => {
                    let v = event_value(flags, ai(0), ai(2));
                    set_event_value(flags, ai(1), ai(2), v);
                }
                _ => {
                    if !w.command(bank, id, &a, flags) {
                        self.log_once(bank, id, "unsupported command");
                    } else if (bank, id) == (2003, 18) && ai(3) == 1 {
                        self.instances[i].block = Block::Anim(ai(0));
                    }
                }
            }
        }
    }

    /// Resting at a bonfire: events with rest behaviour 1 restart, 2 end.
    pub fn on_rest(&mut self) {
        for k in 0..self.instances.len() {
            let r = self.event(&self.instances[k]).restart;
            let inst = &mut self.instances[k];
            match r {
                1 => {
                    inst.pc = 0;
                    inst.conds.clear();
                    inst.compiled = [None; 16];
                    inst.block = Block::None;
                    inst.ended = false;
                }
                2 => inst.ended = true,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emevd::{Instruction, Param};

    #[test]
    fn temporary_flags_clear_on_reload_and_the_rest_persist() {
        assert!(temporary_flag(11015102) && temporary_flag(11815200) && temporary_flag(11015999));
        assert!(!temporary_flag(11010000) && !temporary_flag(11016000) && !temporary_flag(11014999));
        // Item (5xxxxxxx), global and talk flags are not map flags, whatever their digits.
        assert!(!temporary_flag(51015030) && !temporary_flag(1004) && !temporary_flag(5100));
        let mut vm = Events::new(Vec::new());
        let mut flags: Flags = [(11015102, true), (11010000, true), (51015030, true), (1004, true)].into_iter().collect();
        vm.reload(&mut flags);
        assert!(!flag(&flags, 11015102));
        assert!(flag(&flags, 11010000) && flag(&flags, 51015030) && flag(&flags, 1004));
    }

    fn ins(bank: u32, id: u32, types: &str, vals: &[f64]) -> Instruction {
        let mut b = Vec::new();
        for (c, v) in types.chars().zip(vals) {
            let sz = match c {
                'B' | 'b' => 1,
                'H' | 'h' => 2,
                _ => 4,
            };
            while b.len() % sz != 0 {
                b.push(0);
            }
            match c {
                'B' | 'b' => b.push(*v as i64 as u8),
                'H' | 'h' => b.extend((*v as i64 as u16).to_le_bytes()),
                'f' => b.extend((*v as f32).to_le_bytes()),
                _ => b.extend((*v as i64 as u32).to_le_bytes()),
            }
        }
        while b.len() % 4 != 0 {
            b.push(0);
        }
        Instruction { bank, id, args: b }
    }

    fn ev(id: u32, instructions: Vec<Instruction>, params: Vec<Param>) -> Event {
        Event { id, restart: 0, instructions, params }
    }

    struct TestWorld {
        inside: bool,
        enabled: Vec<(i64, i64)>,
    }
    impl World for TestWorld {
        fn condition(&mut self, bank: u32, id: u32, _: &[Arg], _: &Flags) -> Option<bool> {
            ((bank, id) == (3, 2)).then_some(self.inside)
        }
        fn command(&mut self, bank: u32, id: u32, a: &[Arg], _: &mut Flags) -> bool {
            if (bank, id) == (2004, 5) {
                self.enabled.push((a[0].i(), a[1].i()));
                return true;
            }
            false
        }
    }

    #[test]
    fn decodes_aligned_args() {
        let i = ins(3, 0, "bBBi", &[-1.0, 1.0, 0.0, 11010100.0]);
        assert_eq!(i.args.len(), 8);
        assert_eq!(decode(3, 0, &i.args), vec![Arg::I(-1), Arg::I(1), Arg::I(0), Arg::I(11010100)]);
        let i = ins(2003, 11, "bihh", &[1.0, 1500.0, 0.0, 5250.0]);
        assert_eq!(decode(2003, 11, &i.args), vec![Arg::I(1), Arg::I(1500), Arg::I(0), Arg::I(5250)]);
        assert_eq!(info(2009, 3), Some(("bonfire", "iiffi")));
    }

    #[test]
    fn constructor_spawns_parameterised_events_and_waits_on_area() {
        // event 0: InitializeEvent(slot 0, 100, entity 1234)
        // event 100: EndIfThisEventOn; IfInsideArea(MAIN, inside, 10000, X0_4); SetFlag(500, ON); Enable(X0_4)
        let e0 = ev(0, vec![ins(2000, 0, "iIi", &[0.0, 100.0, 1234.0])], vec![]);
        let e100 = ev(
            100,
            vec![
                ins(1003, 2, "BBBi", &[0.0, 1.0, 1.0, 100.0]),
                ins(3, 2, "bBii", &[0.0, 1.0, 10000.0, 0.0]),
                ins(2003, 2, "iB", &[500.0, 1.0]),
                ins(2004, 5, "iB", &[0.0, 1.0]),
            ],
            vec![Param { instruction: 1, dest: 8, src: 0, len: 4 }, Param { instruction: 3, dest: 0, src: 0, len: 4 }],
        );
        let mut vm = Events::new(vec![Emevd { events: vec![e0, e100] }]);
        let mut flags = Flags::new();
        let mut w = TestWorld { inside: false, enabled: vec![] };
        vm.update(0.1, &mut flags, &mut w);
        assert_eq!(vm.instances.len(), 2);
        assert!(!flag(&flags, 500));
        w.inside = true;
        vm.update(0.1, &mut flags, &mut w);
        assert!(flag(&flags, 500));
        assert_eq!(w.enabled, vec![(1234, 1)]);
        // Ended events set their own flag, so a respawned instance ends at once.
        assert!(flag(&flags, 100));
        assert_eq!(vm.running(), 0);
    }

    #[test]
    fn events_wait_for_object_animations() {
        // ForceAnimationPlayback(1811215, 0, loop 0, wait 1) then SetEventFlag(5): the boulder
        // rolls before it is swapped for its broken pieces.
        struct Anim(bool);
        impl World for Anim {
            fn condition(&mut self, _: u32, _: u32, _: &[Arg], _: &Flags) -> Option<bool> {
                None
            }
            fn command(&mut self, bank: u32, id: u32, _: &[Arg], _: &mut Flags) -> bool {
                (bank, id) == (2003, 18)
            }
            fn anim_playing(&mut self, e: i64) -> bool {
                e == 1811215 && self.0
            }
        }
        let play = |wait: f64| ins(2003, 18, "iiBBB", &[1811215.0, 0.0, 0.0, wait, 0.0]);
        let mut vm = Events::new(vec![Emevd { events: vec![ev(0, vec![play(1.0), ins(2003, 2, "iB", &[5.0, 1.0])], vec![])] }]);
        let (mut flags, mut w) = (Flags::new(), Anim(true));
        vm.update(0.1, &mut flags, &mut w);
        vm.update(0.1, &mut flags, &mut w);
        assert!(!flag(&flags, 5), "waits while the animation plays");
        w.0 = false;
        vm.update(0.1, &mut flags, &mut w);
        assert!(flag(&flags, 5));
        // Without the wait flag the event goes straight on.
        let mut vm = Events::new(vec![Emevd { events: vec![ev(0, vec![play(0.0), ins(2003, 2, "iB", &[5.0, 1.0])], vec![])] }]);
        let (mut flags, mut w) = (Flags::new(), Anim(true));
        vm.update(0.1, &mut flags, &mut w);
        assert!(flag(&flags, 5));
    }

    #[test]
    fn map_and_common_constructors_both_run() {
        // Map event 0 sets flag 1; common event 0 starts event 911 (Oscar's gift), which sets 2.
        let map = Emevd { events: vec![ev(0, vec![ins(2003, 2, "iB", &[1.0, 1.0])], vec![])] };
        let common = Emevd { events: vec![ev(0, vec![ins(2000, 0, "iI", &[8.0, 911.0])], vec![]), ev(911, vec![ins(2003, 2, "iB", &[2.0, 1.0])], vec![])] };
        let mut vm = Events::new(vec![map, common]);
        let mut flags = Flags::new();
        vm.update(0.1, &mut flags, &mut NullWorld);
        assert!(flag(&flags, 1) && flag(&flags, 2), "{flags:?}");
        // Spawning the same event and slot twice keeps one instance.
        assert!(vm.spawn(911, 8, Vec::new()));
        assert_eq!(vm.instances.iter().filter(|i| i.event == 911).count(), 1);
    }

    /// The Burg's gate lever by the church: 11010600 initializes 11010611 again after every pull
    /// to arm the lever once more. An ended event runs again; a running one is left alone.
    #[test]
    fn an_ended_event_runs_again_when_initialized_again() {
        let bump = |base: f64| ins(2003, 31, "iII", &[base, 3.0, 7.0]);
        let e0 = ev(0, vec![ins(2000, 0, "iI", &[0.0, 7.0]), ins(3, 0, "bBBi", &[0.0, 1.0, 0.0, 1.0]), ins(2000, 0, "iI", &[0.0, 7.0])], vec![]);
        let e7 = ev(7, vec![bump(1000.0)], vec![]);
        let e8 = ev(8, vec![ins(1001, 0, "f", &[1.0]), bump(1010.0)], vec![]);
        let mut vm = Events::new(vec![Emevd { events: vec![e0, e7, e8] }]);
        let mut flags = Flags::new();
        vm.update(0.1, &mut flags, &mut NullWorld);
        vm.update(0.1, &mut flags, &mut NullWorld);
        assert_eq!(event_value(&flags, 1000, 3), 1, "ran once");
        flags.insert(1, true);
        vm.update(0.1, &mut flags, &mut NullWorld);
        assert_eq!(event_value(&flags, 1000, 3), 2, "ran again");
        // Event 8 waits a second; initializing it again meanwhile doesn't restart the wait.
        assert!(vm.spawn(8, 0, Vec::new()));
        vm.update(0.6, &mut flags, &mut NullWorld);
        assert!(vm.spawn(8, 0, Vec::new()));
        vm.update(0.6, &mut flags, &mut NullWorld);
        vm.update(0.6, &mut flags, &mut NullWorld);
        assert_eq!(event_value(&flags, 1010, 3), 1, "1.2 s after it started (a restart would wait till 1.8)");
    }

    #[test]
    fn flag_types_address_this_event_and_slot() {
        // event 0 spawns event 200 in slot 3; event 200: EndIf(flag type 2 ON) ; SetFlag(700)
        let e0 = ev(0, vec![ins(2000, 0, "iI", &[3.0, 200.0])], vec![]);
        let e200 = ev(200, vec![ins(1003, 2, "BBBi", &[0.0, 1.0, 2.0, 0.0]), ins(2003, 2, "iB", &[700.0, 1.0])], vec![]);
        let mut vm = Events::new(vec![Emevd { events: vec![e0, e200] }]);
        let mut flags = Flags::new();
        flags.insert(203, true);
        vm.update(0.1, &mut flags, &mut NullWorld);
        assert!(!flag(&flags, 700), "slot flag 203 should end the event");
        let mut vm = Events::new(vec![Emevd { events: vec![ev(0, vec![ins(2000, 0, "iI", &[3.0, 200.0])], vec![]), ev(200, vec![ins(1003, 2, "BBBi", &[0.0, 1.0, 2.0, 0.0]), ins(2003, 2, "iB", &[700.0, 1.0])], vec![])] }]);
        let mut flags = Flags::new();
        vm.update(0.1, &mut flags, &mut NullWorld);
        assert!(flag(&flags, 700));
        assert!(flag(&flags, 203), "ending sets event id + slot");
    }

    #[test]
    fn or_groups_compiled_skips_and_timers() {
        // IfEventFlag(OR1, ON, 1); IfElapsedSeconds(OR1, 2.0); IfConditionGroup(MAIN, PASS, OR1)
        // SkipIfCompiled(1, PASS, ... AND? no: skip 1 if OR1 passed via flag) -> SetFlag(10) / SetFlag(11)
        let e0 = ev(
            0,
            vec![
                ins(3, 0, "bBBi", &[-1.0, 1.0, 0.0, 1.0]),
                ins(1, 0, "bf", &[-1.0, 2.0]),
                ins(0, 0, "bBb", &[0.0, 1.0, -1.0]),
                ins(1003, 1, "BBBi", &[1.0, 1.0, 0.0, 1.0]),
                ins(2003, 2, "iB", &[10.0, 1.0]),
                ins(2003, 2, "iB", &[11.0, 1.0]),
            ],
            vec![],
        );
        let mut vm = Events::new(vec![Emevd { events: vec![e0.clone()] }]);
        let mut flags = Flags::new();
        vm.update(1.0, &mut flags, &mut NullWorld);
        assert!(!flag(&flags, 11));
        vm.update(2.5, &mut flags, &mut NullWorld);
        assert!(flag(&flags, 10) && flag(&flags, 11));
        // Flag path: flag 1 ON passes at once and skips SetFlag(10).
        let mut vm = Events::new(vec![Emevd { events: vec![e0] }]);
        let mut flags = Flags::from([(1, true)]);
        vm.update(0.01, &mut flags, &mut NullWorld);
        assert!(!flag(&flags, 10) && flag(&flags, 11));
    }

    #[test]
    fn restart_waits_and_event_values() {
        // Increment value(1000, 3 bits, max 5); wait 1 s; END restart.
        let e0 = ev(0, vec![ins(2003, 31, "iII", &[1000.0, 3.0, 5.0]), ins(1001, 0, "f", &[1.0]), ins(1000, 4, "B", &[1.0])], vec![]);
        let mut vm = Events::new(vec![Emevd { events: vec![e0] }]);
        let mut flags = Flags::new();
        for _ in 0..10 {
            vm.update(1.0, &mut flags, &mut NullWorld);
        }
        assert_eq!(event_value(&flags, 1000, 3), 5);
        assert_eq!(vm.running(), 1);
    }

    #[test]
    fn a_restarting_event_sets_its_flag() {
        // Event 5 restarts at once (a fog wall's pass); event 6 waits on flag 5, then sets 20.
        let e0 = ev(0, vec![ins(2000, 0, "iI", &[0.0, 5.0]), ins(2000, 0, "iI", &[0.0, 6.0])], vec![]);
        let e5 = ev(5, vec![ins(1001, 0, "f", &[1.0]), ins(1000, 4, "B", &[1.0])], vec![]);
        let e6 = ev(6, vec![ins(3, 0, "bBBi", &[0.0, 1.0, 0.0, 5.0]), ins(2003, 2, "iB", &[20.0, 1.0])], vec![]);
        let mut vm = Events::new(vec![Emevd { events: vec![e0, e5, e6] }]);
        let mut flags = Flags::new();
        vm.update(0.5, &mut flags, &mut NullWorld);
        assert!(!flag(&flags, 5) && !flag(&flags, 20));
        for _ in 0..4 {
            vm.update(0.5, &mut flags, &mut NullWorld);
        }
        assert!(flag(&flags, 5) && flag(&flags, 20));
    }

    #[test]
    fn listing_shows_labels_and_params() {
        let e = Emevd {
            events: vec![ev(7, vec![ins(2004, 5, "iB", &[0.0, 1.0])], vec![Param { instruction: 0, dest: 0, src: 4, len: 4 }])],
        };
        let l = listing(&e);
        assert!(l.contains("2004[05] chr_enabled(X4_4, 1)"), "{l}");
    }
}
