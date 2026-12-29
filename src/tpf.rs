//! TPF texture pack (PC): each entry's payload is a complete DDS file.
use crate::{fmt_err, Rd, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Texture {
    pub name: String,
    pub format: u8,
    pub mipmaps: u8,
    pub dds: Vec<u8>,
}

pub fn parse(d: &[u8]) -> Result<Vec<Texture>> {
    if d.len() < 0x10 || &d[0..4] != b"TPF\0" {
        return fmt_err("not a TPF file");
    }
    let r = Rd::new(d, false);
    let count = r.u32(8)? as usize;
    if count > d.len() / 16 {
        return fmt_err("implausible texture count");
    }
    // Entries carry an extra i32 when the header's flag2 byte is set (PC DS1: stride 20).
    let stride = if d[0x0d] != 0 { 20 } else { 16 };
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let p = 0x10 + i * stride;
        let off = r.u32(p)? as usize;
        let size = r.u32(p + 4)? as usize;
        let (format, mipmaps) = (r.u8(p + 8)?, r.u8(p + 10)?);
        let name_off = r.u32(p + 12)? as usize;
        let dds = r.slice(off, size)?.to_vec();
        if !dds.starts_with(b"DDS ") {
            return fmt_err("texture payload is not DDS");
        }
        out.push(Texture { name: r.cstr(name_off, false)?, format, mipmaps, dds });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build() -> Vec<u8> {
        let mut v = b"TPF\0".to_vec();
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(&1u32.to_le_bytes());
        v.extend_from_slice(&[0, 2, 0, 0]);
        let name_off = 0x10 + 20;
        let data_off = name_off + 8;
        let dds = b"DDS \x7c\0\0\0abcd";
        for x in [data_off as u32, dds.len() as u32] {
            v.extend_from_slice(&x.to_le_bytes());
        }
        v.extend_from_slice(&[5, 0, 3, 0]);
        v.extend_from_slice(&(name_off as u32).to_le_bytes());
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(b"tex_d\0\0\0");
        v.extend_from_slice(dds);
        v
    }

    #[test]
    fn parses_texture() {
        let t = parse(&build()).unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].name, "tex_d");
        assert_eq!(t[0].mipmaps, 3);
        assert!(t[0].dds.starts_with(b"DDS "));
    }

    #[test]
    fn rejects_non_dds() {
        let mut b = build();
        let n = b.len();
        b[n - 12] = b'X';
        assert!(parse(&b).is_err());
        assert!(parse(b"TPF\0").is_err());
    }
}
