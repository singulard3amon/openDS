//! Content-based file type detection, so unnamed archive entries stay usable.
use crate::dcx;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Dcx,
    Bnd3,
    Bhf3,
    Tpf,
    Flver,
    Msb,
    Dds,
    Hkx,
    Fsb,
    Fev,
    Emevd,
    Fmg,
    Param,
    Mtd,
    Btl,
    Nvm,
    Esd,
    Lua,
    Ffx,
    Bhd5,
    Eld,
    Breakobj,
    Tae,
    Bdf3,
    Unknown,
}

fn le32(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
}

/// Identifies a (decompressed) file by magic bytes and light structural checks.
pub fn sniff(d: &[u8]) -> Kind {
    let m = |s: &[u8]| d.len() >= s.len() && &d[..s.len()] == s;
    if m(b"DCX\0") {
        return Kind::Dcx;
    }
    if m(b"BND3") {
        return Kind::Bnd3;
    }
    if m(b"BHF3") {
        return Kind::Bhf3;
    }
    if m(b"TPF\0") {
        return Kind::Tpf;
    }
    if m(b"FLVER\0") {
        return Kind::Flver;
    }
    if m(b"BHD5") {
        return Kind::Bhd5;
    }
    if m(b"DDS ") {
        return Kind::Dds;
    }
    if m(b"FSB3") || m(b"FSB4") || m(b"FSB5") {
        return Kind::Fsb;
    }
    if m(b"FEV1") {
        return Kind::Fev;
    }
    if m(b"MTD ") {
        return Kind::Mtd;
    }
    if m(b"\x1bLua") {
        return Kind::Lua;
    }
    if m(b"NVMA") || m(b"NVM\0") {
        return Kind::Nvm;
    }
    if m(b"BTL ") {
        return Kind::Btl;
    }
    if m(b"EVD\0") {
        return Kind::Emevd;
    }
    if m(b"ESD\0") || m(b"fSSL") {
        return Kind::Esd;
    }
    if m(b"FXR1") || m(b"FXR\0") {
        return Kind::Ffx;
    }
    if m(&[0x57, 0xE0, 0xE0, 0x57]) || d.get(4..8) == Some(&[0x57, 0xE0, 0xE0, 0x57]) {
        return Kind::Hkx;
    }
    if m(b"ELD\0") {
        return Kind::Eld;
    }
    if m(b"BJBO") {
        return Kind::Breakobj;
    }
    if m(b"TAE ") {
        return Kind::Tae;
    }
    if m(b"BDF3") {
        return Kind::Bdf3;
    }
    // MSB1 starts with a version word and an offset to the first section name.
    if let Some(off) = le32(d, 4) {
        if d.get(off as usize..off as usize + 14) == Some(b"MODEL_PARAM_ST") {
            return Kind::Msb;
        }
    }
    if crate::fmg::looks_like(d) {
        return Kind::Fmg;
    }
    if crate::param::looks_like(d) {
        return Kind::Param;
    }
    Kind::Unknown
}

/// Decompresses DCX if needed and sniffs the inner type.
pub fn sniff_any(d: &[u8]) -> (Kind, bool) {
    if d.starts_with(b"DCX\0") {
        if let Ok(inner) = dcx::decompress(d) {
            return (sniff(&inner), true);
        }
        return (Kind::Dcx, true);
    }
    (sniff(d), false)
}
