//! MTD material definitions (shader path, typed parameters, texture slots).
//!
//! DS1 MTDs are tagged block streams. Strings are `A3 <pad> <len u32> <bytes>` records;
//! parameter values follow their type string as `<marker> <pad> <count u32> <values>` with
//! marker C0 = bool (1 byte each), C5 = int, CA = float. Pads (arbitrary bytes) 4-align the u32.
use crate::{fmt_err, Result};

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(Vec<i32>),
    Float(Vec<f32>),
}

#[derive(Debug, Clone, Default)]
pub struct Mtd {
    /// Shader spec path, e.g. `...\spx\FRPG_Phn_ColDif.spx`.
    pub shader: String,
    /// Human-readable description (Shift-JIS decoded lossily).
    pub description: String,
    /// Parameters: (name, type such as `int`/`float3`, value if decoded).
    pub params: Vec<(String, String, Option<Value>)>,
    /// Texture slot names (e.g. `g_Diffuse`, `g_Bumpmap`).
    pub textures: Vec<String>,
}

impl Mtd {
    pub fn value(&self, name: &str) -> Option<&Value> {
        self.params.iter().find(|p| p.0 == name).and_then(|p| p.2.as_ref())
    }
    pub fn int(&self, name: &str) -> Option<i32> {
        match self.value(name)? {
            Value::Int(v) => v.first().copied(),
            Value::Bool(b) => Some(*b as i32),
            Value::Float(v) => v.first().map(|f| *f as i32),
        }
    }
    pub fn floats(&self, name: &str) -> Option<&[f32]> {
        match self.value(name)? {
            Value::Float(v) => Some(v),
            _ => None,
        }
    }
}

const TYPES: [&str; 8] = ["int", "int2", "float", "float2", "float3", "float4", "bool", "int4"];

fn align4(x: usize) -> usize {
    (x + 3) & !3
}

/// (string bytes, offset just past the record). The length field sits at the next 4-aligned
/// offset after the 0xA3 marker; the padding bytes in between are arbitrary.
fn strings(d: &[u8]) -> Vec<(Vec<u8>, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 5 <= d.len() {
        if d[i] == 0xA3 {
            let lo = align4(i + 1);
            if let Some(b) = d.get(lo..lo + 4) {
                let n = u32::from_le_bytes(b.try_into().unwrap()) as usize;
                let start = lo + 4;
                if n > 0 && n < 512 && start + n <= d.len() && d[start..start + n].iter().all(|&c| c >= 0x20) {
                    out.push((d[start..start + n].to_vec(), start + n));
                    i = start + n;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// Finds the value block within a short window after a type string.
fn read_value(d: &[u8], from: usize, ty: &str) -> Option<Value> {
    let marker = match ty {
        "bool" => 0xC0,
        t if t.starts_with("int") => 0xC5,
        _ => 0xCA,
    };
    let end = (from + 64).min(d.len());
    let mut i = from;
    while i + 8 <= end {
        let c = align4(i + 1);
        if d[i] == marker && c + 4 <= d.len() {
            let n = u32::from_le_bytes(d[c..c + 4].try_into().unwrap()) as usize;
            if (1..=4).contains(&n) {
                let v = c + 4;
                return match marker {
                    0xC0 => d.get(v).map(|&b| Value::Bool(b != 0)),
                    0xC5 => (0..n)
                        .map(|k| d.get(v + k * 4..v + k * 4 + 4).map(|b| i32::from_le_bytes(b.try_into().unwrap())))
                        .collect::<Option<Vec<_>>>()
                        .map(Value::Int),
                    _ => (0..n)
                        .map(|k| d.get(v + k * 4..v + k * 4 + 4).map(|b| f32::from_le_bytes(b.try_into().unwrap())))
                        .collect::<Option<Vec<_>>>()
                        .map(Value::Float),
                };
            }
        }
        i += 1;
    }
    None
}

pub fn parse(d: &[u8]) -> Result<Mtd> {
    if !d.windows(4).take(0x40).any(|w| w == b"MTD ") {
        return fmt_err("not an MTD");
    }
    let strs = strings(d);
    let mut m = Mtd::default();
    let mut i = 0;
    while i < strs.len() {
        let s = String::from_utf8_lossy(&strs[i].0).to_string();
        if m.shader.is_empty() && s.to_ascii_lowercase().ends_with(".spx") {
            m.shader = s;
        } else if s.starts_with("g_") {
            match strs.get(i + 1).map(|t| (String::from_utf8_lossy(&t.0).to_string(), t.1)) {
                Some((t, end)) if TYPES.contains(&t.as_str()) => {
                    let v = read_value(d, end, &t);
                    m.params.push((s, t, v));
                    i += 1;
                }
                _ => m.textures.push(s),
            }
        } else if m.description.is_empty() && !s.contains('\\') {
            m.description = s;
        }
        i += 1;
    }
    if m.shader.is_empty() {
        return fmt_err("MTD has no shader path");
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(out: &mut Vec<u8>, s: &[u8]) {
        out.push(0xA3);
        while out.len() % 4 != 0 {
            out.push(0x2E);
        }
        out.extend((s.len() as u32).to_le_bytes());
        out.extend_from_slice(s);
    }

    fn val(d: &mut Vec<u8>, marker: u8, count: u32, bytes: &[u8]) {
        d.extend([4, 1, 0, 0, 0x14, 0, 0, 0]);
        d.push(marker);
        while d.len() % 4 != 0 {
            d.push(0xFF);
        }
        d.extend(count.to_le_bytes());
        d.extend_from_slice(bytes);
    }

    fn sample() -> Vec<u8> {
        let mut d = vec![0u8; 0x2C];
        d.extend_from_slice(b"MTD ");
        rec(&mut d, b"N:\\x\\spx\\FRPG_Phn_ColDif.spx");
        rec(&mut d, b"g_BlendMode");
        rec(&mut d, b"int");
        val(&mut d, 0xC5, 1, &2i32.to_le_bytes());
        rec(&mut d, b"g_TexScroll_0");
        rec(&mut d, b"float2");
        let f: Vec<u8> = [0.5f32, -1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        val(&mut d, 0xCA, 2, &f);
        rec(&mut d, b"g_IsNew");
        rec(&mut d, b"bool");
        val(&mut d, 0xC0, 1, &[1]);
        rec(&mut d, b"g_Diffuse");
        d
    }

    #[test]
    fn parses_values_and_textures() {
        let m = parse(&sample()).map_err(|e| e.to_string()).unwrap();
        assert!(m.shader.ends_with("ColDif.spx"));
        assert_eq!(m.int("g_BlendMode"), Some(2));
        assert_eq!(m.floats("g_TexScroll_0"), Some(&[0.5, -1.0][..]));
        assert_eq!(m.value("g_IsNew"), Some(&Value::Bool(true)));
        assert_eq!(m.textures, vec!["g_Diffuse".to_string()]);
    }

    #[test]
    fn rejects_non_mtd() {
        assert!(parse(&[0u8; 64]).is_err());
    }
}
