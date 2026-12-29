//! Built-in 5x7 bitmap font (public-domain classic glyph shapes) drawn as HUD rectangles,
//! so dialogue and menus need no font files. Letters render in upper case.

/// Columns of each glyph, bit 0 = top row.
fn glyph(c: char) -> [u8; 5] {
    match c.to_ascii_uppercase() {
        'A' => [0x7C, 0x12, 0x11, 0x12, 0x7C],
        'B' => [0x7F, 0x49, 0x49, 0x49, 0x36],
        'C' => [0x3E, 0x41, 0x41, 0x41, 0x22],
        'D' => [0x7F, 0x41, 0x41, 0x22, 0x1C],
        'E' => [0x7F, 0x49, 0x49, 0x49, 0x41],
        'F' => [0x7F, 0x09, 0x09, 0x09, 0x01],
        'G' => [0x3E, 0x41, 0x49, 0x49, 0x7A],
        'H' => [0x7F, 0x08, 0x08, 0x08, 0x7F],
        'I' => [0x00, 0x41, 0x7F, 0x41, 0x00],
        'J' => [0x20, 0x40, 0x41, 0x3F, 0x01],
        'K' => [0x7F, 0x08, 0x14, 0x22, 0x41],
        'L' => [0x7F, 0x40, 0x40, 0x40, 0x40],
        'M' => [0x7F, 0x02, 0x0C, 0x02, 0x7F],
        'N' => [0x7F, 0x04, 0x08, 0x10, 0x7F],
        'O' => [0x3E, 0x41, 0x41, 0x41, 0x3E],
        'P' => [0x7F, 0x09, 0x09, 0x09, 0x06],
        'Q' => [0x3E, 0x41, 0x51, 0x21, 0x5E],
        'R' => [0x7F, 0x09, 0x19, 0x29, 0x46],
        'S' => [0x46, 0x49, 0x49, 0x49, 0x31],
        'T' => [0x01, 0x01, 0x7F, 0x01, 0x01],
        'U' => [0x3F, 0x40, 0x40, 0x40, 0x3F],
        'V' => [0x1F, 0x20, 0x40, 0x20, 0x1F],
        'W' => [0x3F, 0x40, 0x38, 0x40, 0x3F],
        'X' => [0x63, 0x14, 0x08, 0x14, 0x63],
        'Y' => [0x07, 0x08, 0x70, 0x08, 0x07],
        'Z' => [0x61, 0x51, 0x49, 0x45, 0x43],
        '0' => [0x3E, 0x51, 0x49, 0x45, 0x3E],
        '1' => [0x00, 0x42, 0x7F, 0x40, 0x00],
        '2' => [0x42, 0x61, 0x51, 0x49, 0x46],
        '3' => [0x21, 0x41, 0x45, 0x4B, 0x31],
        '4' => [0x18, 0x14, 0x12, 0x7F, 0x10],
        '5' => [0x27, 0x45, 0x45, 0x45, 0x39],
        '6' => [0x3C, 0x4A, 0x49, 0x49, 0x30],
        '7' => [0x01, 0x71, 0x09, 0x05, 0x03],
        '8' => [0x36, 0x49, 0x49, 0x49, 0x36],
        '9' => [0x06, 0x49, 0x49, 0x29, 0x1E],
        '!' => [0x00, 0x00, 0x5F, 0x00, 0x00],
        '"' => [0x00, 0x07, 0x00, 0x07, 0x00],
        '\'' | '\u{2019}' | '\u{2018}' => [0x00, 0x00, 0x07, 0x00, 0x00],
        ',' => [0x00, 0x50, 0x30, 0x00, 0x00],
        '-' | '\u{2014}' | '\u{2013}' => [0x08, 0x08, 0x08, 0x08, 0x08],
        '.' => [0x00, 0x60, 0x60, 0x00, 0x00],
        '?' => [0x02, 0x01, 0x51, 0x09, 0x06],
        ':' => [0x00, 0x36, 0x36, 0x00, 0x00],
        ';' => [0x00, 0x56, 0x36, 0x00, 0x00],
        '(' => [0x00, 0x1C, 0x22, 0x41, 0x00],
        ')' => [0x00, 0x41, 0x22, 0x1C, 0x00],
        '>' => [0x00, 0x41, 0x22, 0x14, 0x08],
        '/' => [0x20, 0x10, 0x08, 0x04, 0x02],
        '%' => [0x23, 0x13, 0x08, 0x64, 0x62],
        '+' => [0x08, 0x08, 0x3E, 0x08, 0x08],
        ' ' => [0; 5],
        _ => [0x7F, 0x41, 0x41, 0x41, 0x7F],
    }
}

/// Horizontal advance per character, in font pixels.
pub const ADVANCE: f32 = 6.0;
pub const HEIGHT: f32 = 7.0;

/// Rectangles `[x0, y0, x1, y1]` (pixels, y down) drawing `s` with its top-left at (x, y);
/// `px` is the size of one font pixel. Vertical runs merge into one rect.
pub fn rects(s: &str, x: f32, y: f32, px: f32) -> Vec<[f32; 4]> {
    let mut v = Vec::new();
    for (i, c) in s.chars().enumerate() {
        let gx = x + i as f32 * ADVANCE * px;
        for (col, bits) in glyph(c).into_iter().enumerate() {
            let mut row = 0;
            while row < 7 {
                if bits >> row & 1 == 0 {
                    row += 1;
                    continue;
                }
                let start = row;
                while row < 7 && bits >> row & 1 == 1 {
                    row += 1;
                }
                let cx = gx + col as f32 * px;
                v.push([cx, y + start as f32 * px, cx + px, y + row as f32 * px]);
            }
        }
    }
    v
}

/// Word-wraps to lines of at most `width` characters (explicit newlines kept).
pub fn wrap(s: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for para in s.lines() {
        let mut line = String::new();
        for w in para.split_whitespace() {
            let need = line.chars().count() + usize::from(!line.is_empty()) + w.chars().count();
            if need > width && !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(w);
        }
        out.push(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_runs_and_layout() {
        // 'I' = middle column full height plus top/bottom serifs: 1 + 1 + 2 + ... rects.
        let r = rects("I", 0.0, 0.0, 2.0);
        assert!(r.contains(&[4.0, 0.0, 6.0, 14.0]), "{r:?}");
        assert_eq!(r.len(), 5);
        let r = rects("a ", 10.0, 0.0, 1.0);
        assert!(r.iter().all(|q| q[0] >= 10.0 && q[2] <= 10.0 + ADVANCE && q[3] <= HEIGHT));
        assert!(rects(" ", 0.0, 0.0, 1.0).is_empty());
        // HUD symbols have real glyphs (not the unknown-character box).
        for c in ['%', '/', '>', ':', '+', '-'] {
            assert_ne!(glyph(c), glyph('\u{7f}'), "{c}");
        }
    }

    #[test]
    fn wraps_words() {
        assert_eq!(wrap("one two three four", 9), ["one two", "three", "four"]);
        assert_eq!(wrap("a\nb", 10), ["a", "b"]);
    }
}
