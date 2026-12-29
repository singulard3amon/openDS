//! Movies: DS1's `movWW/*.wmv` (WMV3 with WMA Pro sound) converted once by
//! `tools/convert_movies.sh` into Motion-JPEG frames ([`crate::jpeg`]) and an MP3 track
//! ([`crate::mp3`]) in `movWW/opends/`, so every platform (macOS, Windows, Linux, ArkOS) plays them
//! with openDS's own decoders. This module finds the files, keeps the frame clock and knows the
//! opening's subtitles; the player draws the frames.
//!
//! DS1 plays `frpg_title` (the logo forming) before the title page, `frpg_opening` (the Age of
//! Fire) after the character is made and before the Asylum, and `frpg_goodending` (the
//! credits) after either ending scene (180000 linking the fire, 180001 the Dark Lord).
use crate::jpeg::{self, MjpegReader, Planes};
use crate::Result;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

pub const TITLE: &str = "frpg_title";
pub const OPENING: &str = "frpg_opening";
pub const ENDING: &str = "frpg_goodending";
/// The movies' frame rate (NTSC 29.97, as the WMVs).
pub const FPS: f64 = 30000.0 / 1001.0;
/// The ending scenes after which the credits roll (m18_00 events 20 and 21).
pub const ENDING_SCENES: [i64; 2] = [180000, 180001];

/// The narration's lines in the movie subtitle table (`menu.msgbnd` FMG 3) and when they show
/// (seconds into `frpg_opening`). The WMV holds no timing (no ASF script or marker objects);
/// these were measured on part 1 of the reference walkthrough (the movie starts at 53.0 s there): the
/// text's pixels against the clean movie at 10 frames a second, so about +-0.1 s.
pub const OPENING_SUBTITLES: [(i32, f32, f32); 25] = [
    (100, 3.9, 6.7),
    (101, 7.5, 12.8),
    (102, 14.7, 22.2),
    (120, 27.3, 29.8),
    (121, 30.2, 35.2),
    (122, 37.5, 40.6),
    (123, 41.3, 44.2),
    (124, 45.0, 50.9),
    (140, 57.1, 60.8),
    (141, 62.5, 67.1),
    (160, 75.4, 79.3),
    (161, 85.7, 90.9),
    (162, 92.4, 98.9),
    (163, 101.9, 106.8),
    (180, 113.4, 119.7),
    (200, 122.4, 128.7),
    (201, 129.9, 133.8),
    (202, 137.4, 143.4),
    (220, 145.4, 149.0),
    (221, 149.7, 152.9),
    (222, 165.1, 170.7),
    (300, 174.6, 182.2),
    (320, 187.9, 192.4),
    (321, 192.9, 199.2),
    (322, 201.2, 211.1),
];

/// The subtitle lines of movie `name` (only the opening has narration).
pub fn subtitles(name: &str) -> &'static [(i32, f32, f32)] {
    if name == OPENING {
        &OPENING_SUBTITLES
    } else {
        &[]
    }
}

/// The subtitle line (FMG 3 id) showing `t` seconds into movie `name`.
pub fn subtitle_at(name: &str, t: f32) -> Option<i32> {
    subtitles(name).iter().find(|s| s.1 <= t && t < s.2).map(|s| s.0)
}

/// A converted movie's files.
#[derive(Debug, Clone, PartialEq)]
pub struct Files {
    pub video: PathBuf,
    pub audio: Option<PathBuf>,
}

/// The converted files of movie `name` in the game folder: the 640x360 frames for `--low`
/// (handhelds), the 1280x720 ones otherwise, either when only one was made. None when the
/// movie wasn't converted.
pub fn files(game: &Path, name: &str, low: bool) -> Option<Files> {
    let dir = game.join("movWW").join("opends");
    let (first, second) = if low { ("sd", "hd") } else { ("hd", "sd") };
    let video = [first, second].iter().map(|q| dir.join(format!("{name}.{q}.mjpeg"))).find(|p| p.is_file())?;
    let audio = Some(dir.join(format!("{name}.mp3"))).filter(|p| p.is_file());
    Some(Files { video, audio })
}

/// A movie's frames, decoded as the clock reaches them (frames passed over are skipped
/// without decoding, so a slow machine drops frames and keeps time with the sound).
pub struct Movie {
    reader: MjpegReader<BufReader<File>>,
    /// Frames read so far.
    read: usize,
    /// The frame on screen and its index.
    pub frame: Option<Planes>,
    pub shown: Option<usize>,
    /// The last frame has been read.
    pub done: bool,
}

impl Movie {
    pub fn open(path: &Path) -> Result<Movie> {
        Ok(Movie { reader: MjpegReader::new(BufReader::with_capacity(1 << 20, File::open(path)?)), read: 0, frame: None, shown: None, done: false })
    }

    /// The frame index showing at `t` seconds.
    pub fn index_at(t: f64) -> usize {
        (t.max(0.0) * FPS).floor() as usize
    }

    /// Brings the frame for `t` seconds on screen; true when a new one was decoded. A frame
    /// that fails to decode keeps the one before.
    pub fn seek(&mut self, t: f64) -> bool {
        let want = Movie::index_at(t);
        if self.shown.is_some_and(|s| s >= want) || self.done {
            return false;
        }
        let mut last = None;
        while self.read <= want {
            match self.reader.next_frame() {
                Some(b) => {
                    last = Some(b);
                    self.read += 1;
                }
                None => {
                    self.done = true;
                    break;
                }
            }
        }
        let Some(bytes) = last else { return false };
        match jpeg::decode(&bytes) {
            Ok(p) => {
                self.frame = Some(p);
                self.shown = Some(self.read - 1);
                true
            }
            Err(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_subtitles_are_in_order_and_inside_the_movie() {
        let s = &OPENING_SUBTITLES;
        assert!(s.windows(2).all(|w| w[0].2 <= w[1].1 && w[0].0 < w[1].0));
        assert!(s.iter().all(|l| l.1 < l.2 && l.2 < 224.0));
        assert_eq!(subtitle_at(OPENING, 5.0), Some(100));
        assert_eq!(subtitle_at(OPENING, 7.0), None, "a gap between lines");
        assert_eq!(subtitle_at(OPENING, 168.0), Some(222));
        assert_eq!(subtitle_at(TITLE, 5.0), None);
    }

    #[test]
    fn frames_follow_the_clock_and_skip_what_they_pass() {
        let dir = std::env::temp_dir().join(format!("opends_movie_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("movWW/opends")).unwrap();
        let one: Vec<u8> = include_str!("../tests/data/jpeg16.hex").split_whitespace().collect::<String>().as_bytes().chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap()).collect();
        let stream: Vec<u8> = (0..10).flat_map(|_| one.clone()).collect();
        assert_eq!(files(&dir, "m", false), None);
        std::fs::write(dir.join("movWW/opends/m.sd.mjpeg"), &stream).unwrap();
        // Only the small frames: both modes play them; no sound file.
        let f = files(&dir, "m", false).unwrap();
        assert!(f.video.ends_with("m.sd.mjpeg") && f.audio.is_none());
        let mut m = Movie::open(&f.video).unwrap();
        assert!(m.seek(0.0) && m.shown == Some(0));
        assert!(!m.seek(0.02), "still frame 0");
        assert!(m.seek(5.0 / FPS + 0.001) && m.shown == Some(5), "frames 1-4 skipped");
        assert!(m.seek(100.0) && m.shown == Some(9) && m.done, "the last frame stays");
        assert!(!m.seek(200.0));
        std::fs::write(dir.join("movWW/opends/m.hd.mjpeg"), &stream).unwrap();
        assert!(files(&dir, "m", false).unwrap().video.ends_with("m.hd.mjpeg"));
        assert!(files(&dir, "m", true).unwrap().video.ends_with("m.sd.mjpeg"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
