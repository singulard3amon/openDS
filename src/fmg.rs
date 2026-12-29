//! FMG text tables (menu text, item names, dialogue). Strings are UTF-16LE.
use crate::{fmt_err, Rd, Result};

pub fn looks_like(d: &[u8]) -> bool {
    let r = Rd::new(d, false);
    matches!((r.u16(0), r.u8(2), r.u32(4), r.u32(0x10)), (Ok(0), Ok(v), Ok(sz), Ok(n)) if v <= 2 && sz as usize == d.len() && n < 0x10000 && n > 0)
}

#[derive(Debug, Clone)]
pub struct Fmg {
    /// (id, text); entries without text are omitted.
    pub entries: Vec<(i32, String)>,
}

impl Fmg {
    pub fn get(&self, id: i32) -> Option<&str> {
        self.entries.iter().find(|e| e.0 == id).map(|e| e.1.as_str())
    }
}

pub fn parse(d: &[u8]) -> Result<Fmg> {
    let r = Rd::new(d, d.get(1) == Some(&1));
    let version = r.u8(2)?;
    if version > 2 {
        return fmt_err(format!("unsupported FMG version {version}"));
    }
    let groups = r.u32(0xC)? as usize;
    let strings = r.u32(0x10)? as usize;
    let table = r.u32(0x14)? as usize;
    let mut out = Vec::with_capacity(strings);
    for g in 0..groups {
        let b = 0x1C + g * 12;
        let (first_index, first_id, last_id) = (r.u32(b)? as usize, r.i32(b + 4)?, r.i32(b + 8)?);
        if last_id < first_id || (last_id - first_id) as usize > 1 << 20 {
            return fmt_err("bad FMG group");
        }
        for i in 0..=(last_id - first_id) as usize {
            let off = r.u32(table + (first_index + i) * 4)? as usize;
            if off != 0 {
                out.push((first_id + i as i32, r.cstr(off, true)?));
            }
        }
    }
    Ok(Fmg { entries: out })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic() {
        let mut d = vec![0u8; 0x1C];
        d[2] = 1;
        d[8] = 1;
        d[0xC] = 1; // one group
        d[0x10] = 2; // two strings
        let table = 0x1C + 12;
        d[0x14] = table as u8;
        d.extend([0, 0, 0, 0, 100, 0, 0, 0, 101, 0, 0, 0]); // group: index 0, ids 100..101
        let s0 = d.len() + 8;
        d.extend((s0 as u32).to_le_bytes());
        d.extend(0u32.to_le_bytes());
        d.extend([b'H', 0, b'i', 0, 0, 0]);
        let n = d.len() as u32;
        d[4..8].copy_from_slice(&n.to_le_bytes());
        assert!(looks_like(&d));
        let f = parse(&d).unwrap();
        assert_eq!(f.get(100), Some("Hi"));
        assert_eq!(f.get(101), None);
    }
}
