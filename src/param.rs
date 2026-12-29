//! PARAM tables (data) and PARAMDEF (schema) for DS1.
use crate::{fmt_err, Rd, Result};

/// Cheap structural check used by content sniffing.
pub fn looks_like(d: &[u8]) -> bool {
    let r = Rd::new(d, false);
    let (Ok(strings), Ok(rows), Ok(ty)) = (r.u32(0), r.u16(10), r.slice(0xC, 0x20)) else { return false };
    strings as usize <= d.len() && rows > 0 && ty.windows(3).any(|w| w == b"_ST") && ty[0].is_ascii_alphabetic()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f32),
}

impl Value {
    pub fn as_f32(self) -> f32 {
        match self {
            Value::Int(i) => i as f32,
            Value::Float(f) => f,
        }
    }
    pub fn as_i64(self) -> i64 {
        match self {
            Value::Int(i) => i,
            Value::Float(f) => f as i64,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ty {
    S8,
    U8,
    S16,
    U16,
    S32,
    U32,
    F32,
    Dummy,
}

impl Ty {
    fn parse(s: &str) -> Option<Ty> {
        Some(match s {
            "s8" => Ty::S8,
            "u8" => Ty::U8,
            "s16" => Ty::S16,
            "u16" => Ty::U16,
            "s32" | "b32" => Ty::S32,
            "u32" => Ty::U32,
            "f32" | "angle32" => Ty::F32,
            "dummy8" => Ty::Dummy,
            _ => return None,
        })
    }
    fn size(self) -> usize {
        match self {
            Ty::S8 | Ty::U8 | Ty::Dummy => 1,
            Ty::S16 | Ty::U16 => 2,
            _ => 4,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FieldDef {
    pub name: String,
    pub display: String,
    pub ty: Ty,
    pub offset: usize,
    /// (bit shift, width) for bit fields.
    pub bits: Option<(u32, u32)>,
    /// Array length (1 for scalars).
    pub count: usize,
    pub default: f32,
}

#[derive(Debug, Clone)]
pub struct ParamDef {
    pub param_type: String,
    pub fields: Vec<FieldDef>,
    pub row_size: usize,
}

fn fixstr(r: &Rd, o: usize, n: usize) -> Result<String> {
    let b = r.slice(o, n)?;
    let end = b.iter().position(|&c| c == 0).unwrap_or(n);
    Ok(String::from_utf8_lossy(&b[..end]).trim().to_string())
}

pub fn parse_def(d: &[u8]) -> Result<ParamDef> {
    let r = Rd::new(d, false);
    let header = r.u16(4)? as usize;
    let count = r.u16(8)? as usize;
    let fsize = r.u16(10)? as usize;
    if header != 0x30 || fsize < 0xB0 {
        return fmt_err(format!("unsupported paramdef (header {header:#x}, field size {fsize:#x})"));
    }
    let param_type = fixstr(&r, 0xC, 0x20)?;
    let mut fields = Vec::with_capacity(count);
    let (mut off, mut bit_ty, mut bit_pos) = (0usize, None::<Ty>, 0u32);
    for i in 0..count {
        let b = header + i * fsize;
        let display = fixstr(&r, b, 0x40)?;
        let default = r.f32(b + 0x50)?;
        let ty_s = fixstr(&r, b + 0x6C, 0x20)?;
        let ty_s = if Ty::parse(&ty_s).is_some() { ty_s } else { fixstr(&r, b + 0x40, 8)? };
        let name_raw = fixstr(&r, b + 0x8C, 0x20)?;
        let Some(ty) = Ty::parse(&ty_s) else { return fmt_err(format!("unknown field type '{ty_s}' in {param_type}")) };
        let (name, bits_w) = match name_raw.split_once(':') {
            Some((n, w)) => (n.trim().to_string(), w.trim().parse::<u32>().ok()),
            None => (name_raw.clone(), None),
        };
        let (name, count) = match name.split_once('[') {
            Some((n, rest)) => (n.to_string(), rest.trim_end_matches(']').parse::<usize>().unwrap_or(1)),
            None => (name, 1),
        };
        if let Some(w) = bits_w {
            let width = ty.size() as u32 * 8;
            let fits = bit_ty.is_some_and(|t| t.size() == ty.size()) && bit_pos + w <= width;
            if !fits {
                if let Some(t) = bit_ty {
                    off += t.size();
                }
                bit_ty = Some(ty);
                bit_pos = 0;
            }
            fields.push(FieldDef { name, display, ty, offset: off, bits: Some((bit_pos, w)), count: 1, default });
            bit_pos += w;
        } else {
            if let Some(t) = bit_ty.take() {
                off += t.size();
            }
            fields.push(FieldDef { name, display, ty, offset: off, bits: None, count, default });
            off += ty.size() * count;
        }
    }
    if let Some(t) = bit_ty {
        off += t.size();
    }
    Ok(ParamDef { param_type, fields, row_size: off })
}

impl ParamDef {
    pub fn field(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|f| f.name == name)
    }

    /// Reads element `idx` of a field from raw row bytes.
    pub fn read(&self, row: &[u8], field: usize, idx: usize) -> Option<Value> {
        let f = self.fields.get(field)?;
        if idx >= f.count {
            return None;
        }
        let o = f.offset + idx * f.ty.size();
        let b = row.get(o..o + f.ty.size())?;
        let raw: i64 = match f.ty {
            Ty::S8 => b[0] as i8 as i64,
            Ty::U8 | Ty::Dummy => b[0] as i64,
            Ty::S16 => i16::from_le_bytes(b.try_into().ok()?) as i64,
            Ty::U16 => u16::from_le_bytes(b.try_into().ok()?) as i64,
            Ty::S32 => i32::from_le_bytes(b.try_into().ok()?) as i64,
            Ty::U32 => u32::from_le_bytes(b.try_into().ok()?) as i64,
            Ty::F32 => return Some(Value::Float(f32::from_le_bytes(b.try_into().ok()?))),
        };
        Some(Value::Int(match f.bits {
            Some((shift, w)) => (raw >> shift) & ((1i64 << w) - 1),
            None => raw,
        }))
    }
}

#[derive(Debug, Clone)]
pub struct Row {
    pub id: i32,
    pub name: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub param_type: String,
    pub rows: Vec<Row>,
    pub row_size: usize,
}

impl Param {
    pub fn row(&self, id: i32) -> Option<&Row> {
        self.rows.iter().find(|r| r.id == id)
    }
}

pub fn parse(d: &[u8]) -> Result<Param> {
    let r = Rd::new(d, false);
    let strings = r.u32(0)? as usize;
    let count = r.u16(10)? as usize;
    let param_type = fixstr(&r, 0xC, 0x20)?;
    let mut ents = Vec::with_capacity(count);
    for i in 0..count {
        let b = 0x30 + i * 12;
        ents.push((r.i32(b)?, r.u32(b + 4)? as usize, r.u32(b + 8)? as usize));
    }
    // Row data is contiguous and ends where the string area starts.
    let row_size = match ents.as_slice() {
        [] => 0,
        [(_, o, _)] => strings.saturating_sub(*o),
        [(_, a, _), (_, b, _), ..] => b.saturating_sub(*a),
    };
    let mut rows = Vec::with_capacity(count);
    for (id, off, noff) in ents {
        let data = r.slice(off, row_size)?.to_vec();
        let name = if noff == 0 { String::new() } else { r.cstr(noff, false)? };
        rows.push(Row { id, name, data });
    }
    Ok(Param { param_type, rows, row_size })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def_bytes(fields: &[(&str, &str)]) -> Vec<u8> {
        let mut d = vec![0u8; 0x30];
        d[4..6].copy_from_slice(&0x30u16.to_le_bytes());
        d[8..10].copy_from_slice(&(fields.len() as u16).to_le_bytes());
        d[10..12].copy_from_slice(&0xB0u16.to_le_bytes());
        d[0xC..0xC + 7].copy_from_slice(b"TEST_ST");
        for (ty, name) in fields {
            let mut f = vec![0u8; 0xB0];
            f[0x6C..0x6C + ty.len()].copy_from_slice(ty.as_bytes());
            f[0x8C..0x8C + name.len()].copy_from_slice(name.as_bytes());
            d.extend(f);
        }
        d
    }

    #[test]
    fn bitfields_and_arrays_pack() {
        let d = parse_def(&def_bytes(&[("s32", "a"), ("u8", "b:1"), ("u8", "c:3"), ("u8", "d"), ("dummy8", "pad[2]"), ("f32", "e")])).unwrap();
        assert_eq!(d.fields[1].offset, 4);
        assert_eq!(d.fields[1].bits, Some((0, 1)));
        assert_eq!(d.fields[2].bits, Some((1, 3)));
        assert_eq!(d.fields[3].offset, 5);
        assert_eq!(d.fields[4].offset, 6);
        assert_eq!(d.fields[5].offset, 8);
        assert_eq!(d.row_size, 12);
        let row = [1, 0, 0, 0, 0b0101, 7, 0, 0, 0, 0, 0x80, 0x3f];
        assert_eq!(d.read(&row, 2, 0), Some(Value::Int(2)));
        assert_eq!(d.read(&row, 5, 0), Some(Value::Float(1.0)));
    }

    #[test]
    fn rejects_unknown_type() {
        assert!(parse_def(&def_bytes(&[("zzz", "a")])).is_err());
    }
}
