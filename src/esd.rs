//! ESD ("fSSL") state-machine scripts, used by DS1 for NPC talk (`/script/talk/*.talkesdbnd`).
//!
//! Layout (32-bit, little endian; offsets relative to the data base 0x6C):
//! header counts at 0x28.., then state groups (id, states, count, states), states
//! (id, conditions, enter/exit/while commands), conditions (target state, pass commands,
//! subconditions, expression), command calls (bank, id, args) and args (expression).
//!
//! Expressions are stack bytecode: `0x00-0x7F` push `b - 64`, `0x80` f32, `0x81` f64,
//! `0x82` i32, `0x84+n` call function (id below its n args), `0x8C-0x9A` arithmetic,
//! comparison and logic, `0xA1` end, `0xA5` UTF-16 string, `0xA6`/`0xB7` short-circuit
//! markers (no-ops for evaluation), `0xA7-0xAE` store register 0-7 (keeps the value),
//! `0xAF-0xB6` load register 0-7. Functions and commands are game callbacks, see [`Env`].
use crate::{fmt_err, Rd, Result};
use std::collections::HashMap;

const BASE: usize = 0x6C;
const MAX_DEPTH: usize = 16;

#[derive(Debug, Clone, PartialEq)]
pub struct Cmd {
    pub bank: i32,
    pub id: i32,
    pub args: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cond {
    /// (group, state) index this condition transitions to, if any.
    pub target: Option<(usize, usize)>,
    pub pass: Vec<Cmd>,
    pub subconds: Vec<Cond>,
    pub expr: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub id: i64,
    pub conds: Vec<Cond>,
    pub enter: Vec<Cmd>,
    pub exit: Vec<Cmd>,
    pub during: Vec<Cmd>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub id: i64,
    pub states: Vec<State>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Esd {
    pub name: String,
    pub groups: Vec<Group>,
}

struct Reader<'a> {
    r: Rd<'a>,
    /// State record offset (relative) -> (group, state).
    states: HashMap<u32, (usize, usize)>,
}

impl Reader<'_> {
    fn i(&self, rel: usize) -> Result<i32> {
        self.r.i32(BASE + rel)
    }

    /// Record offsets [off, off + count * stride) relative to the base, bounds-checked.
    fn list(&self, off: i32, count: i32, stride: usize) -> Result<Vec<usize>> {
        if count <= 0 {
            return Ok(Vec::new());
        }
        let (off, count) = (off as usize, count as usize);
        if off.checked_add(count.saturating_mul(stride)).map_or(true, |e| BASE + e > self.r.b.len()) {
            return fmt_err("ESD list out of range");
        }
        Ok((0..count).map(|k| off + k * stride).collect())
    }

    fn bytes(&self, off: i32, size: i32) -> Result<Vec<u8>> {
        self.r.slice(BASE + off.max(0) as usize, size.max(0) as usize).map(<[u8]>::to_vec)
    }

    fn cmds(&self, off: i32, count: i32) -> Result<Vec<Cmd>> {
        self.list(off, count, 0x10)?
            .into_iter()
            .map(|c| {
                let args = self.list(self.i(c + 8)?, self.i(c + 12)?, 8)?.into_iter().map(|a| self.bytes(self.i(a)?, self.i(a + 4)?)).collect::<Result<_>>()?;
                Ok(Cmd { bank: self.i(c)?, id: self.i(c + 4)?, args })
            })
            .collect()
    }

    fn conds(&self, off: i32, count: i32, depth: usize) -> Result<Vec<Cond>> {
        if depth > MAX_DEPTH {
            return fmt_err("ESD conditions nested too deep");
        }
        self.list(off, count, 4)?
            .into_iter()
            .map(|p| {
                let c = self.i(p)? as usize;
                let t = self.i(c)?;
                let target = if t < 0 { None } else { Some(*self.states.get(&(t as u32)).ok_or_else(|| crate::Error::Format(format!("ESD target {t:#x} is not a state")))?) };
                Ok(Cond {
                    target,
                    pass: self.cmds(self.i(c + 4)?, self.i(c + 8)?)?,
                    subconds: self.conds(self.i(c + 12)?, self.i(c + 16)?, depth + 1)?,
                    expr: self.bytes(self.i(c + 20)?, self.i(c + 24)?)?,
                })
            })
            .collect()
    }
}

pub fn parse(d: &[u8]) -> Result<Esd> {
    if !d.starts_with(b"fSSL") {
        return fmt_err("not an ESD");
    }
    let r = Rd::new(d, false);
    if r.u32(0x18)? != 6 || r.u32(0x2C)? != 0x24 || r.u32(0x34)? != 0x1C {
        return fmt_err("unsupported ESD layout");
    }
    let mut rd = Reader { r, states: HashMap::new() };
    let groups = rd.list(rd.i(0x14)?, rd.i(0x18)?, 0x10)?;
    let mut raw = Vec::new();
    for (gi, &g) in groups.iter().enumerate() {
        let states = rd.list(rd.i(g + 4)?, rd.i(g + 8)?, 0x24)?;
        for (si, &s) in states.iter().enumerate() {
            rd.states.insert(s as u32, (gi, si));
        }
        raw.push((rd.i(g)? as i64, states));
    }
    let mut out = Vec::new();
    for (id, states) in raw {
        let states = states
            .into_iter()
            .map(|s| {
                Ok(State {
                    id: rd.i(s)? as i64,
                    conds: rd.conds(rd.i(s + 4)?, rd.i(s + 8)?, 0)?,
                    enter: rd.cmds(rd.i(s + 12)?, rd.i(s + 16)?)?,
                    exit: rd.cmds(rd.i(s + 20)?, rd.i(s + 24)?)?,
                    during: rd.cmds(rd.i(s + 28)?, rd.i(s + 32)?)?,
                })
            })
            .collect::<Result<_>>()?;
        out.push(Group { id, states });
    }
    let (no, nl) = (rd.i(0x1C)?, rd.i(0x20)?);
    let name = if nl > 0 { rd.r.cstr(BASE + no as usize, true).unwrap_or_default() } else { String::new() };
    Ok(Esd { name, groups: out })
}

/// Expression value.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Num(f64),
    Str(String),
}

impl Val {
    pub fn num(&self) -> f64 {
        match self {
            Val::Num(x) => *x,
            Val::Str(_) => 0.0,
        }
    }

    pub fn truthy(&self) -> bool {
        self.num() != 0.0
    }
}

/// Game side of a running script: query functions and commands.
pub trait Env {
    fn call(&mut self, id: i64, args: &[f64]) -> f64;
    fn command(&mut self, bank: i32, id: i32, args: &[Val]);
    /// True while a command started something modal (e.g. a menu); the machine pauses.
    fn waiting(&self) -> bool {
        false
    }
}

fn op_name(b: u8) -> &'static str {
    match b {
        0x8C => "+",
        0x8E => "-",
        0x8F => "*",
        0x90 => "/",
        0x91 => "<=",
        0x92 => ">=",
        0x93 => "<",
        0x94 => ">",
        0x95 => "==",
        0x96 => "!=",
        0x98 => "&&",
        0x99 => "||",
        _ => "?",
    }
}

/// Walks bytecode with literal, call and operator callbacks (shared by eval and disasm).
fn walk<T: Clone>(code: &[u8], regs: &mut [Option<T>; 8], lit: impl Fn(Val) -> T, mut call: impl FnMut(T, Vec<T>) -> T, mut op: impl FnMut(u8, Vec<T>) -> T, store: impl Fn(T, usize) -> (T, T)) -> Result<T> {
    let r = Rd::new(code, false);
    let mut st: Vec<T> = Vec::new();
    let mut i = 0;
    let under = || crate::Error::Format("ESD expression stack underflow".into());
    while i < code.len() {
        let b = code[i];
        i += 1;
        match b {
            0x00..=0x7F => st.push(lit(Val::Num(b as f64 - 64.0))),
            0x80 => {
                st.push(lit(Val::Num(r.f32(i)? as f64)));
                i += 4;
            }
            0x81 => {
                st.push(lit(Val::Num(f64::from_le_bytes(r.slice(i, 8)?.try_into().unwrap()))));
                i += 8;
            }
            0x82 => {
                st.push(lit(Val::Num(r.i32(i)? as f64)));
                i += 4;
            }
            0x84..=0x8A => {
                let n = (b - 0x84) as usize;
                if st.len() < n + 1 {
                    return Err(under());
                }
                let args = st.split_off(st.len() - n);
                let f = st.pop().unwrap();
                st.push(call(f, args));
            }
            0x8D | 0x9A => {
                let a = st.pop().ok_or_else(under)?;
                st.push(op(b, vec![a]));
            }
            0x8C | 0x8E..=0x96 | 0x98 | 0x99 => {
                let y = st.pop().ok_or_else(under)?;
                let x = st.pop().ok_or_else(under)?;
                st.push(op(b, vec![x, y]));
            }
            0xA1 => break,
            0xA5 => {
                let s = r.cstr(i, true)?;
                i += (s.encode_utf16().count() + 1) * 2;
                st.push(lit(Val::Str(s)));
            }
            0xA6 | 0xB7 => {}
            0xA7..=0xAE => {
                let (keep, reg) = store(st.pop().ok_or_else(under)?, (b - 0xA7) as usize);
                st.push(keep);
                regs[(b - 0xA7) as usize] = Some(reg);
            }
            0xAF..=0xB6 => st.push(regs[(b - 0xAF) as usize].clone().unwrap_or_else(|| lit(Val::Num(0.0)))),
            _ => return fmt_err(format!("unknown ESD opcode {b:#x}")),
        }
    }
    st.pop().ok_or_else(under)
}

/// Evaluates an expression against `env`; registers persist across expressions of a machine.
pub fn eval(code: &[u8], env: &mut dyn Env, regs: &mut [Option<Val>; 8]) -> Result<Val> {
    walk(
        code,
        regs,
        |v| v,
        |f, a| Val::Num(env.call(f.num() as i64, &a.iter().map(Val::num).collect::<Vec<_>>())),
        |b, a| {
            let x = a[0].num();
            let y = a.get(1).map_or(0.0, Val::num);
            let t = |c: bool| c as i32 as f64;
            Val::Num(match b {
                0x8C => x + y,
                0x8D => -x,
                0x8E => x - y,
                0x8F => x * y,
                0x90 if y != 0.0 => x / y,
                0x90 => 0.0,
                0x91 => t(x <= y),
                0x92 => t(x >= y),
                0x93 => t(x < y),
                0x94 => t(x > y),
                0x95 => t(x == y),
                0x96 => t(x != y),
                0x98 => t(x != 0.0 && y != 0.0),
                0x99 => t(x != 0.0 || y != 0.0),
                _ => t(x == 0.0),
            })
        },
        |v, _| (v.clone(), v),
    )
}

/// Human-readable infix form of an expression (`(f15(1115) == 0) && ...`).
pub fn disasm(code: &[u8]) -> String {
    let mut regs: [Option<String>; 8] = std::array::from_fn(|i| Some(format!("r{i}")));
    walk(
        code,
        &mut regs,
        |v| match v {
            Val::Num(x) => format!("{x}"),
            Val::Str(s) => format!("{s:?}"),
        },
        |f, a| format!("f{f}({})", a.join(", ")),
        |b, a| match b {
            0x8D => format!("-{}", a[0]),
            0x9A => format!("!{}", a[0]),
            _ => format!("({} {} {})", a[0], op_name(b), a[1]),
        },
        |v, i| (format!("{v}=>r{i}"), format!("r{i}")),
    )
    .unwrap_or_else(|e| format!("<{e}>"))
}

pub fn disasm_cmd(c: &Cmd) -> String {
    format!("c{}_{}({})", c.bank, c.id, c.args.iter().map(|a| disasm(a)).collect::<Vec<_>>().join(", "))
}

impl Esd {
    /// Readable listing of every state (for `opends <game> esd`).
    pub fn listing(&self) -> String {
        use std::fmt::Write;
        fn conds(s: &mut String, g: &[State], cs: &[Cond], ind: usize) {
            for c in cs {
                let to = c.target.map_or(String::new(), |(_, t)| format!(" -> {}", g[t].id));
                let _ = writeln!(s, "{:ind$}if {}{to}", "", disasm(&c.expr));
                for p in &c.pass {
                    let _ = writeln!(s, "{:ind$}  {}", "", disasm_cmd(p));
                }
                conds(s, g, &c.subconds, ind + 2);
            }
        }
        let mut s = format!("# {}\n", self.name);
        for g in &self.groups {
            let _ = writeln!(s, "group {}", g.id);
            for st in &g.states {
                let _ = writeln!(s, "  state {}", st.id);
                for (k, l) in [("enter", &st.enter), ("while", &st.during), ("exit", &st.exit)] {
                    for c in l {
                        let _ = writeln!(s, "    {k}: {}", disasm_cmd(c));
                    }
                }
                conds(&mut s, &g.states, &st.conds, 4);
            }
        }
        s
    }
}

/// A running state machine (one per talking NPC).
#[derive(Debug, Clone)]
pub struct Machine {
    pub group: usize,
    pub state: usize,
    entered: bool,
    regs: [Option<Val>; 8],
}

impl Machine {
    /// Starts at state id 0 of the first group (or its first state).
    pub fn new(esd: &Esd) -> Machine {
        let state = esd.groups.first().and_then(|g| g.states.iter().position(|s| s.id == 0)).unwrap_or(0);
        Machine { group: 0, state, entered: false, regs: Default::default() }
    }

    pub fn state_id(&self, esd: &Esd) -> Option<i64> {
        Some(esd.groups.get(self.group)?.states.get(self.state)?.id)
    }

    fn run(&mut self, cmds: &[Cmd], env: &mut dyn Env) -> Result<()> {
        for c in cmds {
            let args = c.args.iter().map(|a| eval(a, env, &mut self.regs)).collect::<Result<Vec<_>>>()?;
            env.command(c.bank, c.id, &args);
        }
        Ok(())
    }

    /// Target of the first true condition (running pass commands along the way).
    fn pick(&mut self, conds: &[Cond], env: &mut dyn Env) -> Result<Option<(usize, usize)>> {
        for c in conds {
            if eval(&c.expr, env, &mut self.regs)?.truthy() {
                self.run(&c.pass, env)?;
                return match c.target {
                    Some(t) => Ok(Some(t)),
                    None => self.pick(&c.subconds, env),
                };
            }
        }
        Ok(None)
    }

    /// One frame: enter commands on arrival, while commands, then at most one transition.
    /// Returns true if the state changed.
    pub fn step(&mut self, esd: &Esd, env: &mut dyn Env) -> Result<bool> {
        let Some(st) = esd.groups.get(self.group).and_then(|g| g.states.get(self.state)) else { return fmt_err("ESD machine in a missing state") };
        if !self.entered {
            self.entered = true;
            self.run(&st.enter, env)?;
            if env.waiting() {
                return Ok(false);
            }
        }
        self.run(&st.during, env)?;
        let Some((g, s)) = self.pick(&st.conds, env)? else { return Ok(false) };
        self.run(&st.exit, env)?;
        (self.group, self.state, self.entered) = (g, s, false);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Log {
        flags: HashMap<i64, f64>,
        cmds: Vec<(i32, i32, Vec<Val>)>,
    }

    impl Env for Log {
        fn call(&mut self, id: i64, args: &[f64]) -> f64 {
            match id {
                15 => self.flags.get(&(args[0] as i64)).copied().unwrap_or(0.0),
                2 => args[0] + args[1],
                _ => 0.0,
            }
        }
        fn command(&mut self, bank: i32, id: i32, args: &[Val]) {
            if (bank, id) == (1, 11) {
                self.flags.insert(args[0].num() as i64, args[1].num());
            }
            self.cmds.push((bank, id, args.to_vec()));
        }
    }

    #[test]
    fn expressions_evaluate_and_disassemble() {
        let mut env = Log::default();
        let mut regs = Default::default();
        env.flags.insert(1115, 1.0);
        // f15(1115) -> r0, == 1 && 3 * 2 > 5
        let code = [0x4F, 0x82, 0x5B, 0x04, 0, 0, 0x85, 0xA7, 0x41, 0x95, 0xA6, 0x43, 0x42, 0x8F, 0x45, 0x94, 0x98, 0xA1];
        assert_eq!(eval(&code, &mut env, &mut regs).unwrap(), Val::Num(1.0));
        assert_eq!(regs[0], Some(Val::Num(1.0)));
        assert_eq!(disasm(&code), "((f15(1115)=>r0 == 1) && ((3 * 2) > 5))");
        // "hi" (left below), f2(-1, 2.5) + r0
        let mut code = vec![0xA5, b'h', 0, b'i', 0, 0, 0, 0x42, 0x3F, 0x80];
        code.extend(2.5f32.to_le_bytes());
        code.extend([0x86, 0xAF, 0x8C, 0xA1]);
        assert_eq!(eval(&code, &mut env, &mut regs).unwrap(), Val::Num(2.5));
        assert!(eval(&[0x95], &mut env, &mut regs).is_err());
        assert!(eval(&[0x97], &mut env, &mut regs).is_err());
    }

    /// Two-state script: state 0 says c1_1(100) and moves to state 1 once flag 7 is set;
    /// state 1 runs c1_11(8, 1) (set flag 8) on entry.
    fn script() -> Vec<u8> {
        let mut d = vec![0u8; BASE];
        d[..4].copy_from_slice(b"fSSL");
        for (o, v) in [(0x18usize, 6u32), (0x2C, 0x24), (0x34, 0x1C)] {
            d[o..o + 4].copy_from_slice(&v.to_le_bytes());
        }
        let mut b = vec![0u8; 0x30];
        let put = |b: &mut Vec<u8>, at: i32, vals: &[i32]| {
            let at = at as usize;
            if b.len() < at + vals.len() * 4 {
                b.resize(at + vals.len() * 4, 0);
            }
            for (k, v) in vals.iter().enumerate() {
                b[at + k * 4..at + k * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
        };
        let (grp, s0, s1, cond, cofs, cmd, args, ex) = (0x30, 0x40, 0x64, 0x88, 0xA4, 0xA8, 0xC8, 0xE0);
        put(&mut b, 0x14, &[grp, 1, 0, 0]);
        put(&mut b, grp, &[1, s0, 2, s0]);
        put(&mut b, s0, &[0, cofs, 1, cmd, 1, -1, 0, -1, 0]);
        put(&mut b, s1, &[1, -1, 0, cmd + 0x10, 1, -1, 0, -1, 0]);
        put(&mut b, cond, &[s1, -1, 0, -1, 0, ex, 6]);
        put(&mut b, cofs, &[cond]);
        put(&mut b, cmd, &[1, 1, args, 1, 1, 11, args + 8, 2]);
        put(&mut b, args, &[ex + 6, 6, ex + 12, 2, ex + 14, 2]);
        b.resize(ex as usize, 0);
        b.extend([0x4F, 0x47, 0x85, 0x41, 0x95, 0xA1]); // f15(7) == 1
        b.extend([0x82, 100, 0, 0, 0, 0xA1, 0x48, 0xA1, 0x41, 0xA1]); // 100 | 8 | 1
        d.extend(b);
        d
    }

    #[test]
    fn machine_runs_enter_commands_and_transitions() {
        let e = parse(&script()).unwrap();
        assert_eq!(e.groups.len(), 1);
        assert_eq!(e.groups[0].states.len(), 2);
        assert_eq!(e.groups[0].states[0].conds[0].target, Some((0, 1)));
        let mut m = Machine::new(&e);
        let mut env = Log::default();
        assert!(!m.step(&e, &mut env).unwrap());
        assert_eq!(env.cmds, [(1, 1, vec![Val::Num(100.0)])]);
        assert!(!m.step(&e, &mut env).unwrap(), "enter commands run once");
        assert_eq!(env.cmds.len(), 1);
        env.flags.insert(7, 1.0);
        assert!(m.step(&e, &mut env).unwrap());
        assert_eq!(m.state_id(&e), Some(1));
        m.step(&e, &mut env).unwrap();
        assert_eq!(env.flags.get(&8), Some(&1.0));
        assert!(e.listing().contains("if (f15(7) == 1) -> 1"), "{}", e.listing());
    }

    #[test]
    fn rejects_garbage_and_bad_offsets() {
        assert!(parse(b"xxxx").is_err());
        let mut d = script();
        d[BASE + 0x30 + 8] = 50; // 50 states: past the end
        assert!(parse(&d).is_err());
        let mut d = script();
        d[BASE + 0x88] = 0x41; // condition target that is not a state
        assert!(parse(&d).is_err());
    }
}
