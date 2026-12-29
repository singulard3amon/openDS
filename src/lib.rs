//! openDS: an engine-side data layer for Dark Souls: Prepare To Die Edition.
//! It reads the user's own installation; no game data is shipped.

pub mod aigoal;
pub mod anim;
pub mod audio;
pub mod bullet;
pub mod bhd5;
pub mod bnd3;
pub mod ccm;
pub mod actor;
pub mod character;
pub mod collide;
pub mod combat;
pub mod dcx;
pub mod dds;
pub mod drawparam;
pub mod drb;
pub mod dynamic;
pub mod game;
pub mod guest;
pub mod gameparam;
pub mod map;
pub mod material;
pub mod math;
pub mod msb;
pub mod remo;
pub mod shadow;
pub mod jpeg;
pub mod movie;
pub mod mp3;
pub mod mp3_tables;
pub mod fev;
pub mod fx;
pub mod esd;
pub mod hkx;
pub mod icons;
pub mod inventory;
pub mod lua;
pub mod tae;
pub mod title;
pub mod talk;
pub mod travel;
pub mod mtd;
pub mod emevd;
pub mod instr;
pub mod equip;
pub mod event;
pub mod mapevent;
pub mod nav;
pub mod nvm;
pub mod flver;
pub mod fmg;
pub mod font;
pub mod param;
pub mod sniff;
pub mod names;
pub mod places;
pub mod player;
pub mod progress;
pub mod save;
pub mod speffect;
pub mod tpf;
pub mod ui;
pub mod vfs;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Format(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "io: {e}"),
            Error::Format(s) => write!(f, "format: {s}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn fmt_err<T>(s: impl Into<String>) -> Result<T> {
    Err(Error::Format(s.into()))
}

/// Bounds-checked little/big endian reader over a byte slice.
pub(crate) struct Rd<'a> {
    pub b: &'a [u8],
    pub be: bool,
}

impl<'a> Rd<'a> {
    pub fn new(b: &'a [u8], be: bool) -> Self {
        Rd { b, be }
    }
    fn arr<const N: usize>(&self, o: usize) -> Result<[u8; N]> {
        let end = o.checked_add(N).filter(|&e| e <= self.b.len());
        match end {
            Some(e) => Ok(self.b[o..e].try_into().unwrap()),
            None => fmt_err(format!("read out of bounds at {o:#x}")),
        }
    }
    pub fn u8(&self, o: usize) -> Result<u8> {
        Ok(self.arr::<1>(o)?[0])
    }
    pub fn u16(&self, o: usize) -> Result<u16> {
        let a = self.arr(o)?;
        Ok(if self.be { u16::from_be_bytes(a) } else { u16::from_le_bytes(a) })
    }
    pub fn u32(&self, o: usize) -> Result<u32> {
        let a = self.arr(o)?;
        Ok(if self.be { u32::from_be_bytes(a) } else { u32::from_le_bytes(a) })
    }
    pub fn i32(&self, o: usize) -> Result<i32> {
        Ok(self.u32(o)? as i32)
    }
    pub fn u64(&self, o: usize) -> Result<u64> {
        let a = self.arr(o)?;
        Ok(if self.be { u64::from_be_bytes(a) } else { u64::from_le_bytes(a) })
    }
    pub fn f32(&self, o: usize) -> Result<f32> {
        Ok(f32::from_bits(self.u32(o)?))
    }
    pub fn slice(&self, o: usize, n: usize) -> Result<&'a [u8]> {
        match o.checked_add(n).filter(|&e| e <= self.b.len()) {
            Some(e) => Ok(&self.b[o..e]),
            None => fmt_err(format!("slice out of bounds at {o:#x}+{n:#x}")),
        }
    }
    /// Null-terminated string; `wide` selects UTF-16LE (Shift-JIS names are treated as lossy ASCII).
    pub fn cstr(&self, o: usize, wide: bool) -> Result<String> {
        if o > self.b.len() {
            return fmt_err("string offset out of bounds");
        }
        if wide {
            let mut v = Vec::new();
            let mut i = o;
            while i + 1 < self.b.len() {
                let c = u16::from_le_bytes([self.b[i], self.b[i + 1]]);
                if c == 0 {
                    break;
                }
                v.push(c);
                i += 2;
            }
            Ok(String::from_utf16_lossy(&v))
        } else {
            let s = &self.b[o..];
            let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
            Ok(String::from_utf8_lossy(&s[..n]).into_owned())
        }
    }
}
