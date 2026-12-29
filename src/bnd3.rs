//! BND3 container (DS1 .chrbnd/.anibnd/.parambnd/.msgbnd, ...).
//!
//! Record layout flags vary between files, so the layout is inferred by validating every
//! combination of optional fields against the actual file geometry.
use crate::{fmt_err, Rd, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub id: i32,
    pub name: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
struct Layout {
    ids: bool,
    names: bool,
    comp: bool,
    long: bool,
}

impl Layout {
    fn rec_size(&self) -> usize {
        8 + if self.long { 8 } else { 4 } + 4 * (self.ids as usize + self.names as usize + self.comp as usize)
    }
}

fn layouts(flags: u8) -> Vec<Layout> {
    let mut v: Vec<Layout> = (0..16u8)
        .map(|m| Layout { ids: m & 1 != 0, names: m & 2 != 0, comp: m & 4 != 0, long: m & 8 != 0 })
        .collect();
    // Prefer layouts whose features match set flag bits; avoid long offsets unless nothing else fits.
    let score = |l: &Layout| {
        (l.ids as i32 * (flags & 0x40 != 0) as i32)
            + (l.names as i32 * (flags & 0x0c != 0) as i32)
            + (l.comp as i32 * (flags & 0x20 != 0) as i32)
            - l.long as i32 * 2
    };
    v.sort_by_key(|l| -score(l));
    v
}

fn try_layout(d: &[u8], data: Option<&[u8]>, r: &Rd, count: usize, l: Layout) -> Result<Vec<File>> {
    let table_end = 0x20 + count * l.rec_size();
    if table_end > d.len() {
        return fmt_err("table past end");
    }
    let mut files = Vec::with_capacity(count);
    let payload = data.unwrap_or(d);
    let mut last_end = if data.is_some() { 0 } else { table_end };
    for i in 0..count {
        let mut p = 0x20 + i * l.rec_size();
        let size = r.u32(p + 4)? as usize;
        p += 8;
        let off = if l.long {
            let v = r.u64(p)? as usize;
            p += 8;
            v
        } else {
            let v = r.u32(p)? as usize;
            p += 4;
            v
        };
        let id = if l.ids {
            let v = r.i32(p)?;
            p += 4;
            v
        } else {
            i as i32
        };
        let name_off = if l.names {
            let v = r.u32(p)? as usize;
            p += 4;
            Some(v)
        } else {
            None
        };
        if l.comp && r.u32(p)? as usize != size {
            return fmt_err("compressed records unsupported");
        }
        if off < last_end || off.checked_add(size).map_or(true, |e| e > payload.len()) {
            return fmt_err("record out of range");
        }
        last_end = off + size;
        let name = match name_off {
            Some(n) => {
                if n < table_end || n >= d.len() {
                    return fmt_err("bad name offset");
                }
                let s = r.cstr(n, false)?;
                if s.is_empty() || s.chars().any(|c| c.is_control()) {
                    return fmt_err("implausible name");
                }
                s
            }
            None => String::new(),
        };
        files.push(File { id, name, data: payload[off..off + size].to_vec() });
    }
    Ok(files)
}

pub fn parse(d: &[u8]) -> Result<Vec<File>> {
    parse_inner(d, None, b"BND3")
}

/// BHF3 header (e.g. .tpfbhd) with its payload in a separate BDT file (.tpfbdt).
pub fn parse_split(header: &[u8], payload: &[u8]) -> Result<Vec<File>> {
    parse_inner(header, Some(payload), b"BHF3")
}

fn parse_inner(d: &[u8], data: Option<&[u8]>, magic: &[u8; 4]) -> Result<Vec<File>> {
    if d.len() < 0x20 || &d[0..4] != magic {
        return fmt_err("bad container magic");
    }
    let r = Rd::new(d, d[0x0d] != 0);
    let flags = d[0x0c];
    let count = r.u32(0x10)? as usize;
    if count > d.len() / 12 {
        return fmt_err("implausible file count");
    }
    for l in layouts(flags) {
        if let Ok(f) = try_layout(d, data, &r, count, l) {
            return Ok(f);
        }
    }
    fmt_err(format!("no valid record layout (flags {flags:#x})"))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Builds the layout seen in real DS1 files (flags 0x74: id, name, uncompressed size).
    pub fn build(files: &[(i32, &str, &[u8])]) -> Vec<u8> {
        let rec = 24;
        let table_end = 0x20 + files.len() * rec;
        let names_len: usize = files.iter().map(|f| f.1.len() + 1).sum();
        let mut data_off = (table_end + names_len + 15) & !15;
        let mut v = b"BND307D7R6\0\0".to_vec();
        v.extend_from_slice(&[0x74, 0, 0, 0]);
        v.extend_from_slice(&(files.len() as u32).to_le_bytes());
        v.extend_from_slice(&((table_end + names_len) as u32).to_le_bytes());
        v.extend_from_slice(&[0u8; 8]);
        let mut name_off = table_end;
        let mut names = Vec::new();
        for (id, n, d) in files {
            for x in [0x40u32, d.len() as u32, data_off as u32, *id as u32, name_off as u32, d.len() as u32] {
                v.extend_from_slice(&x.to_le_bytes());
            }
            names.extend_from_slice(n.as_bytes());
            names.push(0);
            name_off += n.len() + 1;
            data_off += (d.len() + 15) & !15;
        }
        v.extend_from_slice(&names);
        v.resize((table_end + names_len + 15) & !15, 0);
        for (_, _, d) in files {
            v.extend_from_slice(d);
            while v.len() % 16 != 0 {
                v.push(0);
            }
        }
        v
    }

    #[test]
    fn roundtrip() {
        let f = [(200, "a.flver", &b"hello world"[..]), (300, "b.tpf", &[1u8, 2, 3][..])];
        let parsed = parse(&build(&f)).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!((parsed[0].id, parsed[0].name.as_str(), parsed[0].data.as_slice()), (200, "a.flver", &b"hello world"[..]));
        assert_eq!(parsed[1].data, vec![1, 2, 3]);
    }

    #[test]
    fn rejects_bad() {
        assert!(parse(b"BND3").is_err());
        let mut b = build(&[(1, "x", b"abc")]);
        b.truncate(b.len() - 20);
        assert!(parse(&b).is_err());
    }
}
