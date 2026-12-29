//! DCX (DFLT/zlib) wrapper used by most compressed DS1 files.
use crate::{fmt_err, Rd, Result};
use std::io::Read;

pub fn is_dcx(d: &[u8]) -> bool {
    d.len() >= 4 && &d[0..4] == b"DCX\0"
}

pub fn decompress(d: &[u8]) -> Result<Vec<u8>> {
    if !is_dcx(d) {
        return fmt_err("not a DCX file");
    }
    let r = Rd::new(d, true);
    if r.slice(0x28, 4)? != b"DFLT" {
        return fmt_err("unsupported DCX compression");
    }
    let usize_ = r.u32(0x1c)? as usize;
    let csize = r.u32(0x20)? as usize;
    let body = r.slice(0x4c, csize.min(d.len().saturating_sub(0x4c)))?;
    let mut out = Vec::with_capacity(usize_.min(1 << 28));
    flate2::read::ZlibDecoder::new(body)
        .take(usize_ as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| crate::Error::Format(format!("zlib: {e}")))?;
    if out.len() != usize_ {
        return fmt_err("DCX size mismatch");
    }
    Ok(out)
}

/// Decompresses if the data is DCX-wrapped, otherwise returns it unchanged.
pub fn maybe_decompress(d: Vec<u8>) -> Result<Vec<u8>> {
    if is_dcx(&d) { decompress(&d) } else { Ok(d) }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;

    pub fn wrap(payload: &[u8]) -> Vec<u8> {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(payload).unwrap();
        let z = z.finish().unwrap();
        let mut v = b"DCX\0".to_vec();
        for x in [0x10000u32, 0x18, 0x24, 0x24, 0x2c] {
            v.extend_from_slice(&x.to_be_bytes());
        }
        v.extend_from_slice(b"DCS\0");
        v.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        v.extend_from_slice(&(z.len() as u32).to_be_bytes());
        v.extend_from_slice(b"DCP\0DFLT");
        for x in [0x20u32, 0x9000000, 0, 0, 0, 0x10100] {
            v.extend_from_slice(&x.to_be_bytes());
        }
        v.extend_from_slice(b"DCA\0");
        v.extend_from_slice(&8u32.to_be_bytes());
        v.extend_from_slice(&z);
        v
    }

    #[test]
    fn roundtrip() {
        let p: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(decompress(&wrap(&p)).unwrap(), p);
    }

    #[test]
    fn errors() {
        assert!(decompress(b"xxxx").is_err());
        let mut w = wrap(b"hello");
        w[0x1c..0x20].copy_from_slice(&99u32.to_be_bytes());
        assert!(decompress(&w).is_err());
        assert!(decompress(&w[..0x30]).is_err());
    }
}
