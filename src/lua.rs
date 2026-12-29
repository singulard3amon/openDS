//! Minimal Lua 5.0 bytecode VM for DS1's precompiled AI scripts (`*.luabnd`, header
//! `ESC "LuaP"`): undump, the 35 opcodes, closures/upvalues and a small base library.
//! Engine functions are delegated to a [`Host`]: global natives by name and methods on
//! opaque objects (`ai:GetDist(...)`, `goal:AddSubGoal(...)`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::{Error, Result};

macro_rules! lerr {
    ($($t:tt)*) => { Error::Format(format!($($t)*)) };
}
macro_rules! bail {
    ($($t:tt)*) => { return Err(lerr!($($t)*)) };
}

pub type TableRef = Rc<RefCell<Table>>;

#[derive(Clone, Default)]
pub enum Value {
    #[default]
    Nil,
    Bool(bool),
    Num(f64),
    Str(Rc<str>),
    Table(TableRef),
    Func(Rc<Closure>),
    /// Host global function.
    Native(Rc<str>),
    /// Host object (AI, goal handles).
    Obj(u32),
    /// Method of a host object, produced by `obj.name` / `obj:name`.
    Method(u32, Rc<str>),
}

impl std::fmt::Debug for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Value::Nil => write!(f, "nil"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Num(n) => write!(f, "{}", fmt_num(*n)),
            Value::Str(s) => write!(f, "{s:?}"),
            Value::Table(_) => write!(f, "table"),
            Value::Func(c) => write!(f, "function<{}:{}>", c.proto.source, c.proto.line),
            Value::Native(n) => write!(f, "native<{n}>"),
            Value::Obj(o) => write!(f, "obj<{o}>"),
            Value::Method(o, n) => write!(f, "method<{o}:{n}>"),
        }
    }
}

impl PartialEq for Value {
    fn eq(&self, o: &Value) -> bool {
        match (self, o) {
            (Value::Nil, Value::Nil) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Num(a), Value::Num(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Table(a), Value::Table(b)) => Rc::ptr_eq(a, b),
            (Value::Func(a), Value::Func(b)) => Rc::ptr_eq(a, b),
            (Value::Native(a), Value::Native(b)) => a == b,
            (Value::Obj(a), Value::Obj(b)) => a == b,
            (Value::Method(a, x), Value::Method(b, y)) => a == b && x == y,
            _ => false,
        }
    }
}

impl Value {
    pub fn truthy(&self) -> bool {
        !matches!(self, Value::Nil | Value::Bool(false))
    }
    pub fn num(&self) -> Option<f64> {
        match self {
            Value::Num(n) => Some(*n),
            Value::Str(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
    pub fn str(s: &str) -> Value {
        Value::Str(s.into())
    }
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "boolean",
            Value::Num(_) => "number",
            Value::Str(_) => "string",
            Value::Table(_) => "table",
            Value::Func(_) | Value::Native(_) | Value::Method(..) => "function",
            Value::Obj(_) => "userdata",
        }
    }
    fn key(&self) -> Option<Key> {
        Some(match self {
            Value::Nil => return None,
            Value::Bool(b) => Key::Bool(*b),
            Value::Num(n) if n.is_nan() => return None,
            Value::Num(n) => Key::Num((*n + 0.0).to_bits()),
            Value::Str(s) => Key::Str(s.clone()),
            Value::Table(t) => Key::Ptr(Rc::as_ptr(t) as *const u8 as usize),
            Value::Func(c) => Key::Ptr(Rc::as_ptr(c) as *const u8 as usize),
            Value::Native(n) => Key::Str(format!("\0native:{n}").into()),
            Value::Obj(o) => Key::Obj(*o),
            Value::Method(o, n) => Key::Str(format!("\0method:{o}:{n}").into()),
        })
    }
}

fn fmt_num(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

pub fn tostring(v: &Value) -> String {
    match v {
        Value::Str(s) => s.to_string(),
        Value::Num(n) => fmt_num(*n),
        v => format!("{v:?}"),
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Key {
    Bool(bool),
    Num(u64),
    Str(Rc<str>),
    Ptr(usize),
    Obj(u32),
}

impl Key {
    fn value(&self) -> Value {
        match self {
            Key::Bool(b) => Value::Bool(*b),
            Key::Num(n) => Value::Num(f64::from_bits(*n)),
            Key::Str(s) => Value::Str(s.clone()),
            // Reference keys are not iterated back as values (scripts never do this).
            Key::Ptr(_) => Value::Nil,
            Key::Obj(o) => Value::Obj(*o),
        }
    }
}

/// Insertion-ordered hash table (stable `next` iteration; removed slots keep a nil).
#[derive(Default, Debug)]
pub struct Table {
    slots: Vec<(Key, Value)>,
    index: HashMap<Key, usize>,
}

impl Table {
    pub fn get(&self, k: &Value) -> Value {
        k.key().and_then(|k| self.index.get(&k)).map(|&i| self.slots[i].1.clone()).unwrap_or_default()
    }
    pub fn get_str(&self, k: &str) -> Value {
        self.get(&Value::str(k))
    }
    pub fn set(&mut self, k: Value, v: Value) {
        let Some(k) = k.key() else { return };
        match self.index.get(&k) {
            Some(&i) => self.slots[i].1 = v,
            None if matches!(v, Value::Nil) => {}
            None => {
                self.index.insert(k.clone(), self.slots.len());
                self.slots.push((k, v));
            }
        }
    }
    pub fn len(&self) -> usize {
        let mut n = 0;
        while !matches!(self.get(&Value::Num((n + 1) as f64)), Value::Nil) {
            n += 1;
        }
        n
    }
    pub fn is_empty(&self) -> bool {
        self.slots.iter().all(|s| matches!(s.1, Value::Nil))
    }
    /// Lua `next`: the entry after `k` (nil: first).
    pub fn next(&self, k: &Value) -> Option<(Value, Value)> {
        let start = match k.key() {
            None => 0,
            Some(k) => self.index.get(&k)? + 1,
        };
        self.slots[start..].iter().find(|s| !matches!(s.1, Value::Nil)).map(|(k, v)| (k.value(), v.clone()))
    }
}

/// A compiled function prototype.
#[derive(Debug, Default)]
pub struct Proto {
    pub source: String,
    pub line: i32,
    pub nups: u8,
    pub params: u8,
    pub vararg: bool,
    pub stack: u8,
    pub consts: Vec<Value>,
    pub protos: Vec<Rc<Proto>>,
    pub code: Vec<u32>,
}

pub struct Closure {
    pub proto: Rc<Proto>,
    upvals: Vec<Rc<RefCell<Value>>>,
}

/// Loads a Lua 5.0 chunk (`ESC "Lua" 0x50`, little endian, 4-byte ints/size_t, 8-byte numbers).
pub fn undump(d: &[u8]) -> Result<Rc<Proto>> {
    if d.len() < 22 || &d[..4] != b"\x1bLua" || d[4] != 0x50 {
        bail!("not a Lua 5.0 chunk");
    }
    if d[5] != 1 || d[6] != 4 || d[7] != 4 || d[8] != 4 || d[9..13] != [6, 8, 9, 9] || d[13] != 8 {
        bail!("unsupported Lua chunk layout {:02x?}", &d[5..14]);
    }
    let mut r = Reader { d, p: 22 };
    Ok(Rc::new(r.proto("")?))
}

struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

impl Reader<'_> {
    fn bytes(&mut self, n: usize) -> Result<&[u8]> {
        let Some(b) = self.d.get(self.p..self.p + n) else { bail!("truncated Lua chunk at {}", self.p) };
        self.p += n;
        Ok(b)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }
    fn int(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn len(&mut self) -> Result<usize> {
        let n = self.int()?;
        if n < 0 || n as usize > self.d.len() {
            bail!("bad Lua length {n}");
        }
        Ok(n as usize)
    }
    fn string(&mut self) -> Result<Option<String>> {
        let n = self.len()?;
        if n == 0 {
            return Ok(None);
        }
        let b = self.bytes(n)?;
        Ok(Some(String::from_utf8_lossy(&b[..n - 1]).into_owned()))
    }
    fn proto(&mut self, parent: &str) -> Result<Proto> {
        let source = self.string()?.unwrap_or_else(|| parent.to_string());
        let line = self.int()?;
        let (nups, params, vararg, stack) = (self.u8()?, self.u8()?, self.u8()? != 0, self.u8()?);
        let n = self.len()?;
        self.bytes(n * 4)?; // line info
        for _ in 0..self.len()? {
            self.string()?;
            self.int()?;
            self.int()?;
        }
        for _ in 0..self.len()? {
            self.string()?;
        }
        let mut consts = Vec::new();
        for _ in 0..self.len()? {
            consts.push(match self.u8()? {
                0 => Value::Nil,
                3 => Value::Num(f64::from_le_bytes(self.bytes(8)?.try_into().unwrap())),
                4 => Value::Str(self.string()?.unwrap_or_default().into()),
                t => bail!("bad Lua constant type {t}"),
            });
        }
        let mut protos = Vec::new();
        for _ in 0..self.len()? {
            protos.push(Rc::new(self.proto(&source)?));
        }
        let n = self.len()?;
        let code = self.bytes(n * 4)?.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        Ok(Proto { source, line, nups, params, vararg, stack, consts, protos, code })
    }
}

/// Engine side of the VM.
pub trait Host {
    /// A global native function (registered with [`Lua::native`]).
    fn native(&mut self, lua: &mut Lua, name: &str, args: &[Value]) -> Result<Vec<Value>>;
    /// `obj:name(args)` (args exclude the object).
    fn method(&mut self, lua: &mut Lua, obj: u32, name: &str, args: &[Value]) -> Result<Vec<Value>>;
}

pub struct Lua {
    pub globals: TableRef,
    /// Instructions left before a call is aborted (runaway-loop guard).
    pub budget: u64,
    /// Deterministic RNG state for `math.random`.
    pub rng: u64,
}

impl Default for Lua {
    fn default() -> Self {
        Self::new()
    }
}

const MAXSTACK: u32 = 250;
const FIELDS_PER_FLUSH: usize = 32;

fn op(i: u32) -> u32 {
    i & 0x3f
}
fn a(i: u32) -> usize {
    (i >> 24) as usize
}
fn b(i: u32) -> u32 {
    (i >> 15) & 0x1ff
}
fn c(i: u32) -> u32 {
    (i >> 6) & 0x1ff
}
fn bx(i: u32) -> usize {
    ((i >> 6) & 0x3ffff) as usize
}
fn sbx(i: u32) -> isize {
    bx(i) as isize - 131071
}

const BUILTINS: &[&str] = &[
    "print", "loadstring", "type", "tostring", "tonumber", "next", "pairs", "ipairs", "assert", "error", "unpack", "getn",
    "math.random", "math.abs", "math.floor", "math.ceil", "math.min", "math.max", "math.mod", "math.sqrt", "math.sin", "math.cos", "math.rad", "math.deg", "math.atan2", "math.pow",
    "table.getn", "table.insert", "table.remove", "string.format", "string.len", "string.sub",
];

impl Lua {
    pub fn new() -> Lua {
        let lua = Lua { globals: Rc::new(RefCell::new(Table::default())), budget: 0, rng: 0x2545_f491_4f6c_dd1d };
        for name in BUILTINS {
            lua.native(name);
        }
        lua.set_global("math.pi", Value::Num(std::f64::consts::PI));
        lua
    }

    /// Registers a native under a global name (`lib.fn` creates the table `lib`).
    pub fn native(&self, name: &str) {
        self.set_global(name, Value::Native(name.into()));
    }

    pub fn set_global(&self, name: &str, v: Value) {
        let mut g = self.globals.borrow_mut();
        match name.split_once('.') {
            Some((lib, f)) => {
                let t = match g.get_str(lib) {
                    Value::Table(t) => t,
                    _ => {
                        let t = Rc::new(RefCell::new(Table::default()));
                        g.set(Value::str(lib), Value::Table(t.clone()));
                        t
                    }
                };
                t.borrow_mut().set(Value::str(f), v);
            }
            None => g.set(Value::str(name), v),
        }
    }

    pub fn global(&self, name: &str) -> Value {
        self.globals.borrow().get_str(name)
    }

    /// Runs a chunk's main function (defines its globals).
    pub fn load(&mut self, chunk: &[u8], host: &mut dyn Host) -> Result<()> {
        let p = undump(chunk)?;
        let f = Value::Func(Rc::new(Closure { proto: p, upvals: Vec::new() }));
        self.budget = 10_000_000;
        self.call(&f, &[], host)?;
        Ok(())
    }

    /// Calls the global function `name` (Ok(None) when it does not exist).
    pub fn call_global(&mut self, name: &str, args: &[Value], host: &mut dyn Host) -> Result<Option<Vec<Value>>> {
        let f = self.global(name);
        if matches!(f, Value::Nil) {
            return Ok(None);
        }
        self.budget = 1_000_000;
        self.call(&f, args, host).map(Some)
    }

    pub fn call(&mut self, f: &Value, args: &[Value], host: &mut dyn Host) -> Result<Vec<Value>> {
        match f {
            Value::Func(cl) => self.exec(cl.clone(), args, host),
            Value::Native(n) => {
                let n = n.clone();
                match self.builtin(&n, args, host)? {
                    Some(r) => Ok(r),
                    None => host.native(self, &n, args),
                }
            }
            Value::Method(o, n) => host.method(self, *o, n, args.get(1..).unwrap_or(&[])),
            v => bail!("attempt to call a {} value", v.type_name()),
        }
    }

    fn random(&mut self) -> f64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 11) as f64 / (1u64 << 53) as f64
    }

    fn builtin(&mut self, name: &str, args: &[Value], host: &mut dyn Host) -> Result<Option<Vec<Value>>> {
        let arg = |i: usize| args.get(i).cloned().unwrap_or_default();
        let n = |i: usize| arg(i).num().unwrap_or(0.0);
        let one = |v: Value| Ok(Some(vec![v]));
        match name {
            "print" => {
                crate::logln!("lua: {}", args.iter().map(tostring).collect::<Vec<_>>().join("\t"));
                Ok(Some(vec![]))
            }
            // No compiler: only the dispatch idiom `return function (arg) F(arg.a, arg.b) end`
            // (used by the AI scripts) is supported, as a synthetic native.
            "loadstring" => {
                let src = match arg(0) {
                    Value::Str(s) => s.to_string(),
                    _ => bail!("loadstring: string expected"),
                };
                let body = src.trim().strip_prefix("return function").map(str::trim).and_then(|s| s.strip_suffix("end")).map(str::trim);
                let parsed = body.and_then(|b| {
                    let (params, call) = b.strip_prefix('(')?.split_once(')')?;
                    let (f, rest) = call.trim().split_once('(')?;
                    let fields: Vec<&str> = rest.trim_end().strip_suffix(')')?.split(',').map(|a| a.trim().strip_prefix(params.trim()).and_then(|x| x.strip_prefix('.')).unwrap_or("")).collect();
                    Some(format!("\u{1}ls:{}:{}", f.trim(), fields.join(",")))
                });
                match parsed {
                    Some(n) => one(Value::Native(n.as_str().into())),
                    None => Ok(Some(vec![Value::Nil, Value::str("loadstring: unsupported chunk")])),
                }
            }
            n if n.starts_with("\u{1}ls:") => {
                // Running the chunk returns the inner function, which calls F with fields of arg.
                one(Value::Native(format!("\u{2}{}", &n[1..]).as_str().into()))
            }
            n if n.starts_with("\u{2}ls:") => {
                let (f, fields) = n[4..].split_once(':').unwrap_or(("", ""));
                let t = arg(0);
                let call_args: Vec<Value> = fields
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(|k| match &t {
                        Value::Table(t) => t.borrow().get(&Value::str(k)),
                        _ => Value::Nil,
                    })
                    .collect();
                let fv = self.global(f);
                if matches!(fv, Value::Nil) {
                    bail!("attempt to call nil (global '{f}')");
                }
                Ok(Some(self.call(&fv, &call_args, host)?))
            }
            "type" => one(Value::str(arg(0).type_name())),
            "tostring" => one(Value::str(&tostring(&arg(0)))),
            "tonumber" => one(arg(0).num().map_or(Value::Nil, Value::Num)),
            "assert" => {
                if !arg(0).truthy() {
                    bail!("assertion failed: {}", tostring(&arg(1)));
                }
                Ok(Some(args.to_vec()))
            }
            "error" => bail!("lua error: {}", tostring(&arg(0))),
            "next" => {
                let Value::Table(t) = arg(0) else { bail!("next: table expected") };
                let r = t.borrow().next(&arg(1));
                Ok(Some(r.map_or(vec![Value::Nil], |(k, v)| vec![k, v])))
            }
            "pairs" => Ok(Some(vec![self.global("next"), arg(0), Value::Nil])),
            "ipairs" => {
                // Materialised iterator over the array part.
                let Value::Table(t) = arg(0) else { bail!("ipairs: table expected") };
                let it = Rc::new(RefCell::new(Table::default()));
                let mut i = 1;
                loop {
                    let v = t.borrow().get(&Value::Num(i as f64));
                    if matches!(v, Value::Nil) {
                        break;
                    }
                    it.borrow_mut().set(Value::Num(i as f64), v);
                    i += 1;
                }
                Ok(Some(vec![self.global("next"), Value::Table(it), Value::Nil]))
            }
            "unpack" => {
                let Value::Table(t) = arg(0) else { bail!("unpack: table expected") };
                let t = t.borrow();
                Ok(Some((1..=t.len()).map(|i| t.get(&Value::Num(i as f64))).collect()))
            }
            "getn" | "table.getn" | "string.len" => match arg(0) {
                Value::Table(t) => one(Value::Num(t.borrow().len() as f64)),
                Value::Str(s) => one(Value::Num(s.len() as f64)),
                _ => one(Value::Num(0.0)),
            },
            "table.insert" => {
                let Value::Table(t) = arg(0) else { bail!("table.insert: table expected") };
                let len = t.borrow().len();
                let mut t = t.borrow_mut();
                if args.len() >= 3 {
                    let pos = n(1) as usize;
                    for i in (pos..=len).rev() {
                        let v = t.get(&Value::Num(i as f64));
                        t.set(Value::Num((i + 1) as f64), v);
                    }
                    t.set(Value::Num(pos as f64), arg(2));
                } else {
                    t.set(Value::Num((len + 1) as f64), arg(1));
                }
                Ok(Some(vec![]))
            }
            "table.remove" => {
                let Value::Table(t) = arg(0) else { bail!("table.remove: table expected") };
                let len = t.borrow().len();
                if len == 0 {
                    return one(Value::Nil);
                }
                let pos = if args.len() >= 2 { n(1) as usize } else { len };
                let mut t = t.borrow_mut();
                let v = t.get(&Value::Num(pos as f64));
                for i in pos..len {
                    let nx = t.get(&Value::Num((i + 1) as f64));
                    t.set(Value::Num(i as f64), nx);
                }
                t.set(Value::Num(len as f64), Value::Nil);
                one(v)
            }
            "math.random" => {
                let r = self.random();
                one(Value::Num(match args.len() {
                    0 => r,
                    1 => (r * n(0)).floor() + 1.0,
                    _ => n(0) + (r * (n(1) - n(0) + 1.0)).floor(),
                }))
            }
            "math.abs" => one(Value::Num(n(0).abs())),
            "math.floor" => one(Value::Num(n(0).floor())),
            "math.ceil" => one(Value::Num(n(0).ceil())),
            "math.min" => one(Value::Num(args.iter().filter_map(Value::num).fold(f64::INFINITY, f64::min))),
            "math.max" => one(Value::Num(args.iter().filter_map(Value::num).fold(f64::NEG_INFINITY, f64::max))),
            "math.mod" => one(Value::Num(n(0) % n(1))),
            "math.sqrt" => one(Value::Num(n(0).sqrt())),
            "math.sin" => one(Value::Num(n(0).to_radians().sin())),
            "math.cos" => one(Value::Num(n(0).to_radians().cos())),
            "math.rad" => one(Value::Num(n(0).to_radians())),
            "math.deg" => one(Value::Num(n(0).to_degrees())),
            "math.atan2" => one(Value::Num(n(0).atan2(n(1)).to_degrees())),
            "math.pow" => one(Value::Num(n(0).powf(n(1)))),
            "string.sub" => {
                let s = tostring(&arg(0));
                let len = s.len() as i64;
                let fix = |i: i64| if i < 0 { (len + i + 1).max(1) } else { i.max(1) };
                let (i, j) = (fix(n(1) as i64), if args.len() > 2 { fix(n(2) as i64).min(len) } else { len });
                one(Value::str(if i <= j { &s[(i - 1) as usize..j as usize] } else { "" }))
            }
            "string.format" => {
                // Enough for debug strings: substitute each %x with the next argument.
                let f = tostring(&arg(0));
                let (mut out, mut k, mut it) = (String::new(), 1, f.chars().peekable());
                while let Some(ch) = it.next() {
                    if ch != '%' {
                        out.push(ch);
                        continue;
                    }
                    let mut spec = String::new();
                    while let Some(&p) = it.peek() {
                        it.next();
                        if p.is_ascii_alphabetic() || p == '%' {
                            spec.push(p);
                            break;
                        }
                    }
                    if spec == "%" {
                        out.push('%');
                    } else {
                        out += &tostring(&arg(k));
                        k += 1;
                    }
                }
                let _ = host;
                one(Value::str(&out))
            }
            _ => Ok(None),
        }
    }

    fn index(&mut self, t: &Value, k: &Value) -> Result<Value> {
        Ok(match t {
            Value::Table(t) => t.borrow().get(k),
            Value::Obj(o) => match k {
                Value::Str(s) => Value::Method(*o, s.clone()),
                _ => Value::Nil,
            },
            Value::Str(_) => match k {
                Value::Str(s) => self.global("string").clone().as_table().map_or(Value::Nil, |t| t.borrow().get_str(s)),
                _ => Value::Nil,
            },
            v => bail!("attempt to index a {} value ({:?})", v.type_name(), k),
        })
    }

    fn exec(&mut self, cl: Rc<Closure>, args: &[Value], host: &mut dyn Host) -> Result<Vec<Value>> {
        let p = cl.proto.clone();
        let mut r: Vec<Value> = vec![Value::Nil; p.stack as usize + 2];
        let np = p.params as usize;
        for (i, v) in args.iter().take(np).enumerate() {
            r[i] = v.clone();
        }
        if p.vararg {
            let t = Rc::new(RefCell::new(Table::default()));
            let extra = args.get(np..).unwrap_or(&[]);
            for (i, v) in extra.iter().enumerate() {
                t.borrow_mut().set(Value::Num((i + 1) as f64), v.clone());
            }
            t.borrow_mut().set(Value::str("n"), Value::Num(extra.len() as f64));
            r[np] = Value::Table(t);
        }
        // Registers captured by inner closures (open upvalues).
        let mut open: Vec<(usize, Rc<RefCell<Value>>)> = Vec::new();
        let mut top = 0usize;
        let mut pc = 0usize;
        // Global name last loaded into each register (error messages).
        let mut names: Vec<Option<Value>> = vec![None; r.len()];
        macro_rules! get {
            ($i:expr) => {{
                let i: usize = $i;
                match open.iter().find(|o| o.0 == i) {
                    Some(o) => o.1.borrow().clone(),
                    None => r[i].clone(),
                }
            }};
        }
        macro_rules! set {
            ($i:expr, $v:expr) => {{
                let (i, v): (usize, Value) = ($i, $v);
                if i >= r.len() {
                    r.resize(i + 1, Value::Nil);
                }
                if let Some(o) = open.iter().find(|o| o.0 == i) {
                    *o.1.borrow_mut() = v.clone();
                }
                r[i] = v;
            }};
        }
        macro_rules! rk {
            ($x:expr) => {{
                let x: u32 = $x;
                if x < MAXSTACK { get!(x as usize) } else { p.consts[(x - MAXSTACK) as usize].clone() }
            }};
        }
        let err = |pc: usize, e: Error| lerr!("{e} ({}:{} pc {pc})", p.source, p.line);
        loop {
            if self.budget == 0 {
                bail!("instruction budget exhausted in {}:{}", p.source, p.line);
            }
            self.budget -= 1;
            let Some(&i) = p.code.get(pc) else { return Ok(vec![]) };
            pc += 1;
            let ra = a(i);
            match op(i) {
                0 => set!(ra, get!(b(i) as usize)),
                1 => set!(ra, p.consts[bx(i)].clone()),
                2 => {
                    set!(ra, Value::Bool(b(i) != 0));
                    if c(i) != 0 {
                        pc += 1;
                    }
                }
                3 => {
                    for k in ra..=b(i) as usize {
                        set!(k, Value::Nil);
                    }
                }
                4 => set!(ra, cl.upvals[b(i) as usize].borrow().clone()),
                5 => {
                    let v = self.globals.borrow().get(&p.consts[bx(i)]);
                    set!(ra, v);
                    if ra < names.len() {
                        names[ra] = Some(p.consts[bx(i)].clone());
                    }
                }
                6 => {
                    let (t, k) = (get!(b(i) as usize), rk!(c(i)));
                    let v = self.index(&t, &k).map_err(|e| err(pc, e))?;
                    set!(ra, v);
                }
                7 => self.globals.borrow_mut().set(p.consts[bx(i)].clone(), get!(ra)),
                8 => *cl.upvals[b(i) as usize].borrow_mut() = get!(ra),
                9 => {
                    let (t, k, v) = (get!(ra), rk!(b(i)), rk!(c(i)));
                    match t {
                        Value::Table(t) => t.borrow_mut().set(k, v),
                        t => return Err(err(pc, lerr!("attempt to index a {} value", t.type_name()))),
                    }
                }
                10 => set!(ra, Value::Table(Rc::new(RefCell::new(Table::default())))),
                11 => {
                    let (o, k) = (get!(b(i) as usize), rk!(c(i)));
                    let f = self.index(&o, &k).map_err(|e| err(pc, e))?;
                    set!(ra + 1, o);
                    set!(ra, f);
                }
                12..=16 => {
                    let (x, y) = (rk!(b(i)), rk!(c(i)));
                    let (Some(x), Some(y)) = (x.num(), y.num()) else {
                        return Err(err(pc, lerr!("attempt to perform arithmetic on {:?} and {:?}", x, y)));
                    };
                    let v = match op(i) {
                        12 => x + y,
                        13 => x - y,
                        14 => x * y,
                        15 => x / y,
                        _ => x.powf(y),
                    };
                    set!(ra, Value::Num(v));
                }
                17 => {
                    let x = get!(b(i) as usize);
                    let Some(x) = x.num() else { return Err(err(pc, lerr!("attempt to negate {:?}", x))) };
                    set!(ra, Value::Num(-x));
                }
                18 => {
                    let x = get!(b(i) as usize);
                    set!(ra, Value::Bool(!x.truthy()));
                }
                19 => {
                    let mut s = String::new();
                    for k in b(i)..=c(i) {
                        let v = get!(k as usize);
                        match v {
                            Value::Str(_) | Value::Num(_) => s += &tostring(&v),
                            v => return Err(err(pc, lerr!("attempt to concatenate a {} value", v.type_name()))),
                        }
                    }
                    set!(ra, Value::str(&s));
                }
                20 => pc = (pc as isize + sbx(i)) as usize,
                21..=23 => {
                    let (x, y) = (rk!(b(i)), rk!(c(i)));
                    let cond = match op(i) {
                        21 => x == y,
                        o => match (&x, &y) {
                            (Value::Num(x), Value::Num(y)) => if o == 22 { x < y } else { x <= y },
                            (Value::Str(x), Value::Str(y)) => if o == 22 { x < y } else { x <= y },
                            _ => return Err(err(pc, lerr!("attempt to compare {:?} with {:?}", x, y))),
                        },
                    };
                    if cond != (ra != 0) {
                        pc += 1;
                    } else {
                        pc = (pc as isize + 1 + sbx(p.code[pc])) as usize;
                    }
                }
                24 => {
                    let v = get!(b(i) as usize);
                    if !v.truthy() == (c(i) != 0) {
                        pc += 1;
                    } else {
                        set!(ra, v);
                        pc = (pc as isize + 1 + sbx(p.code[pc])) as usize;
                    }
                }
                25 | 26 => {
                    let f = get!(ra);
                    let nargs = if b(i) == 0 { top - ra - 1 } else { b(i) as usize - 1 };
                    let argv: Vec<Value> = (0..nargs).map(|k| get!(ra + 1 + k)).collect();
                    if matches!(f, Value::Nil) {
                        let n = names.get(ra).cloned().flatten().map_or("?".to_string(), |v| tostring(&v));
                        return Err(err(pc, lerr!("attempt to call nil (global '{n}')")));
                    }
                    let res = self.call(&f, &argv, host).map_err(|e| err(pc, e))?;
                    let want = if op(i) == 26 { 0 } else { c(i) };
                    if want == 0 {
                        for (k, v) in res.iter().enumerate() {
                            set!(ra + k, v.clone());
                        }
                        top = ra + res.len();
                    } else {
                        for k in 0..want as usize - 1 {
                            set!(ra + k, res.get(k).cloned().unwrap_or_default());
                        }
                    }
                }
                27 => {
                    let n = if b(i) == 0 { top.saturating_sub(ra) } else { b(i) as usize - 1 };
                    return Ok((0..n).map(|k| get!(ra + k)).collect());
                }
                28 => {
                    let (Some(idx), Some(lim), Some(step)) = (get!(ra).num(), get!(ra + 1).num(), get!(ra + 2).num()) else {
                        return Err(err(pc, lerr!("'for' values must be numbers")));
                    };
                    let idx = idx + step;
                    if if step > 0.0 { idx <= lim } else { idx >= lim } {
                        pc = (pc as isize + sbx(i)) as usize;
                        set!(ra, Value::Num(idx));
                    }
                }
                29 => {
                    let nvar = c(i) as usize + 1;
                    let (f, s, ctl) = (get!(ra), get!(ra + 1), get!(ra + 2));
                    let res = self.call(&f, &[s, ctl], host).map_err(|e| err(pc, e))?;
                    for k in 0..nvar {
                        set!(ra + 2 + k, res.get(k).cloned().unwrap_or_default());
                    }
                    if matches!(get!(ra + 2), Value::Nil) {
                        pc += 1;
                    } else {
                        pc = (pc as isize + 1 + sbx(p.code[pc])) as usize;
                    }
                }
                30 => {
                    if let Value::Table(_) = get!(ra) {
                        let t = get!(ra);
                        set!(ra + 1, t);
                        let nx = self.global("next");
                        set!(ra, nx);
                    }
                    pc = (pc as isize + sbx(i)) as usize;
                }
                31 | 32 => {
                    let Value::Table(t) = get!(ra) else { return Err(err(pc, lerr!("SETLIST on non-table"))) };
                    let bc = bx(i);
                    let n = if op(i) == 32 { top - ra - 1 } else { bc % FIELDS_PER_FLUSH + 1 };
                    let base = bc - bc % FIELDS_PER_FLUSH;
                    for k in 1..=n {
                        let v = get!(ra + k);
                        t.borrow_mut().set(Value::Num((base + k) as f64), v);
                    }
                }
                33 => close(&mut open, &mut r, ra),
                34 => {
                    let np = p.protos[bx(i)].clone();
                    let mut ups = Vec::new();
                    for _ in 0..np.nups {
                        let pi = p.code[pc];
                        pc += 1;
                        let reg = b(pi) as usize;
                        if op(pi) == 4 {
                            ups.push(cl.upvals[reg].clone());
                        } else {
                            let cell = match open.iter().find(|o| o.0 == reg) {
                                Some(o) => o.1.clone(),
                                None => {
                                    let cell = Rc::new(RefCell::new(r[reg].clone()));
                                    open.push((reg, cell.clone()));
                                    cell
                                }
                            };
                            ups.push(cell);
                        }
                    }
                    set!(ra, Value::Func(Rc::new(Closure { proto: np, upvals: ups })));
                }
                o => return Err(err(pc, lerr!("bad opcode {o}"))),
            }
        }
    }
}

/// Closes the open upvalues at or above register `from`: registers take the cells' values.
fn close(open: &mut Vec<(usize, Rc<RefCell<Value>>)>, r: &mut [Value], from: usize) {
    open.retain(|(i, cell)| {
        if *i >= from {
            r[*i] = cell.borrow().clone();
        }
        *i < from
    });
}

impl Value {
    pub fn as_table(&self) -> Option<TableRef> {
        match self {
            Value::Table(t) => Some(t.clone()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Assembles a chunk from a main proto (for opcode tests without luac).
    fn chunk(p: &Proto) -> Vec<u8> {
        let mut d = b"\x1bLuaP\x01\x04\x04\x04\x06\x08\x09\x09\x08".to_vec();
        d.extend(3.14159265358979323846e7f64.to_le_bytes());
        fn s(d: &mut Vec<u8>, v: &str) {
            d.extend(((v.len() + 1) as i32).to_le_bytes());
            d.extend(v.as_bytes());
            d.push(0);
        }
        fn f(d: &mut Vec<u8>, p: &Proto) {
            s(d, &p.source);
            d.extend(p.line.to_le_bytes());
            d.extend([p.nups, p.params, p.vararg as u8, p.stack]);
            d.extend([0u8; 12]); // lines, locals, upvalue names
            d.extend((p.consts.len() as i32).to_le_bytes());
            for c in &p.consts {
                match c {
                    Value::Num(n) => {
                        d.push(3);
                        d.extend(n.to_le_bytes());
                    }
                    Value::Str(v) => {
                        d.push(4);
                        s(d, v);
                    }
                    _ => d.push(0),
                }
            }
            d.extend((p.protos.len() as i32).to_le_bytes());
            for q in &p.protos {
                f(d, q);
            }
            d.extend((p.code.len() as i32).to_le_bytes());
            for i in &p.code {
                d.extend(i.to_le_bytes());
            }
        }
        f(&mut d, p);
        d
    }
    fn abc(o: u32, a: u32, b: u32, c: u32) -> u32 {
        o | (c << 6) | (b << 15) | (a << 24)
    }
    fn abx(o: u32, a: u32, bx: i32) -> u32 {
        o | (((bx + 131071) as u32 & 0x3ffff) << 6) | (a << 24)
    }
    fn kbx(o: u32, a: u32, bx: u32) -> u32 {
        o | (bx << 6) | (a << 24)
    }

    struct H(Vec<String>);
    impl Host for H {
        fn native(&mut self, _: &mut Lua, name: &str, args: &[Value]) -> Result<Vec<Value>> {
            self.0.push(format!("{name}{args:?}"));
            Ok(vec![Value::Num(7.0)])
        }
        fn method(&mut self, _: &mut Lua, o: u32, name: &str, args: &[Value]) -> Result<Vec<Value>> {
            self.0.push(format!("{o}:{name}{args:?}"));
            Ok(vec![Value::Num(args.len() as f64)])
        }
    }

    #[test]
    fn loop_closure_method_and_global_function() {
        // function Sum(o) local s = 0; for i = 1, 4 do s = s + i end
        //   local f = function() s = s * 2 end; f(); return s + o:Count(1, 2) end
        let inner = Proto { source: "t".into(), nups: 1, stack: 2, consts: vec![Value::Num(2.0)], code: vec![abc(4, 0, 0, 0), abc(14, 0, 0, 250), abc(8, 0, 0, 0), abc(27, 0, 1, 0)], ..Default::default() };
        let sum = Proto {
            source: "t".into(),
            params: 1,
            stack: 10,
            consts: vec![Value::Num(0.0), Value::Num(1.0), Value::Num(4.0), Value::str("Count"), Value::Num(2.0)],
            protos: vec![Rc::new(inner)],
            code: vec![
                kbx(1, 1, 0),
                kbx(1, 2, 1),
                kbx(1, 3, 2),
                kbx(1, 4, 1),
                abc(13, 2, 2, 4),
                abx(20, 0, 1),
                abc(12, 1, 1, 2),
                abx(28, 2, -2),
                kbx(34, 5, 0),
                abc(0, 0, 1, 0),
                abc(25, 5, 1, 1),
                abc(33, 1, 0, 0),
                abc(11, 6, 0, 253), // r6 = o.Count, r7 = o
                kbx(1, 8, 1),
                kbx(1, 9, 4),
                abc(25, 6, 4, 2), // r6 = r6(r7, r8, r9)
                abc(12, 1, 1, 6),
                abc(27, 1, 2, 0),
            ],
            ..Default::default()
        };
        let main = Proto { source: "t".into(), stack: 2, consts: vec![Value::str("Sum")], protos: vec![Rc::new(sum)], code: vec![kbx(34, 0, 0), kbx(7, 0, 0), abc(27, 0, 1, 0)], ..Default::default() };
        let mut lua = Lua::new();
        let mut h = H(vec![]);
        lua.load(&chunk(&main), &mut h).unwrap();
        // s = (1+2+3+4)*2 = 20, + Count(1, 2) -> 2 args = 22
        let r = lua.call_global("Sum", &[Value::Obj(3)], &mut h).unwrap().unwrap();
        assert_eq!(r, vec![Value::Num(22.0)]);
        assert_eq!(h.0, vec!["3:Count[1, 2]".to_string()]);
        assert!(lua.call_global("Missing", &[], &mut h).unwrap().is_none());
    }

    #[test]
    fn compare_test_and_tables() {
        // function F(x) local t = {}; t[1] = 5; if x < 3 then return t[1] end; return x and 9 end
        let f = Proto {
            source: "t".into(),
            params: 1,
            stack: 4,
            consts: vec![Value::Num(1.0), Value::Num(5.0), Value::Num(3.0), Value::Num(9.0)],
            code: vec![
                abc(10, 1, 0, 0),
                abc(9, 1, 250, 251),   // t[1] = 5
                abc(22, 0, 0, 252),    // if x < 3 (false: take the jump past the body)
                abx(20, 0, 2),
                abc(6, 2, 1, 250),     // r2 = t[1]
                abc(27, 2, 2, 0),
                abc(24, 2, 0, 0),      // r2 = x if truthy... TEST A B C=0: if !x then skip jmp
                abx(20, 0, 1),
                kbx(1, 2, 3),
                abc(27, 2, 2, 0),
            ],
            ..Default::default()
        };
        let main = Proto { source: "t".into(), stack: 2, consts: vec![Value::str("F")], protos: vec![Rc::new(f)], code: vec![kbx(34, 0, 0), kbx(7, 0, 0), abc(27, 0, 1, 0)], ..Default::default() };
        let mut lua = Lua::new();
        let mut h = H(vec![]);
        lua.load(&chunk(&main), &mut h).unwrap();
        assert_eq!(lua.call_global("F", &[Value::Num(1.0)], &mut h).unwrap().unwrap(), vec![Value::Num(5.0)]);
        assert_eq!(lua.call_global("F", &[Value::Num(4.0)], &mut h).unwrap().unwrap(), vec![Value::Num(9.0)]);
    }
}
