//! BHD5 archive index (dvdbndN.bhd5) paired with a BDT data file.
use crate::{fmt_err, Rd, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub hash: u32,
    pub size: u32,
    pub offset: u64,
}

/// Parses a BHD5 index (DS1 layout: 16-byte file headers).
pub fn parse(data: &[u8]) -> Result<Vec<Entry>> {
    if data.len() < 0x18 || &data[0..4] != b"BHD5" {
        return fmt_err("not a BHD5 file");
    }
    let r = Rd::new(data, data[4] == 0);
    let buckets = r.u32(0x10)? as usize;
    let boff = r.u32(0x14)? as usize;
    if buckets > data.len() / 8 {
        return fmt_err("implausible bucket count");
    }
    let mut out = Vec::new();
    for b in 0..buckets {
        let n = r.u32(boff + b * 8)? as usize;
        let foff = r.u32(boff + b * 8 + 4)? as usize;
        if n > data.len() / 16 {
            return fmt_err("implausible file count");
        }
        for i in 0..n {
            let p = foff + i * 16;
            out.push(Entry { hash: r.u32(p)?, size: r.u32(p + 4)?, offset: r.u64(p + 8)? });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn build(entries: &[Entry]) -> Vec<u8> {
        let mut v = b"BHD5".to_vec();
        for x in [0xffu32, 1, 0, 1, 0x18] {
            v.extend_from_slice(&x.to_le_bytes());
        }
        v.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        v.extend_from_slice(&0x20u32.to_le_bytes());
        for e in entries {
            v.extend_from_slice(&e.hash.to_le_bytes());
            v.extend_from_slice(&e.size.to_le_bytes());
            v.extend_from_slice(&e.offset.to_le_bytes());
        }
        v
    }

    #[test]
    fn roundtrip() {
        let e = vec![Entry { hash: 7, size: 9, offset: 1 << 33 }, Entry { hash: 8, size: 1, offset: 4 }];
        assert_eq!(parse(&build(&e)).unwrap(), e);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse(b"nope").is_err());
        let mut bad = build(&[]);
        bad[0x10..0x14].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse(&bad).is_err());
    }
}
