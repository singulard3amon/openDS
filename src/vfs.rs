//! Virtual file system over the dvdbnd0..3 BHD5/BDT archive set.
use crate::{bhd5, names, Error, Result};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub struct Vfs {
    root: PathBuf,
    /// hash -> (archive index, entry)
    index: HashMap<u32, (usize, bhd5::Entry)>,
    pub known: HashMap<u32, String>,
}

impl Vfs {
    pub fn open(root: impl AsRef<Path>) -> Result<Vfs> {
        let mut root = root.as_ref().to_path_buf();
        // Accept the Steam install folder as well as its DATA folder (any case).
        if !root.join("dvdbnd0.bhd5").exists() {
            if let Some(d) = ["DATA", "Data", "data"].iter().map(|d| root.join(d)).find(|d| d.join("dvdbnd0.bhd5").exists()) {
                root = d;
            }
        }
        let mut index = HashMap::new();
        for n in 0..4 {
            let p = root.join(format!("dvdbnd{n}.bhd5"));
            if !p.exists() {
                continue;
            }
            for e in bhd5::parse(&std::fs::read(&p)?)? {
                index.entry(e.hash).or_insert((n, e));
            }
        }
        if index.is_empty() {
            return Err(Error::Format(format!("no dvdbnd archives found in {}", root.display())));
        }
        let mut known = HashMap::new();
        for c in names::candidates() {
            let h = names::hash(&c);
            if index.contains_key(&h) {
                known.insert(h, names::normalize(&c));
            }
        }
        let mut vfs = Vfs { root, index, known };
        vfs.load_dictionary();
        Ok(vfs)
    }

    /// Optional `opends_names.txt` (one path per line) next to the executable's cwd.
    fn load_dictionary(&mut self) {
        let local = std::fs::read_to_string("opends_names.txt").ok();
        let beside = std::fs::read_to_string(self.root.join("opends_names.txt")).ok();
        for t in local.into_iter().chain(beside) {
            for l in t.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let h = names::hash(l);
                if self.index.contains_key(&h) {
                    self.known.insert(h, names::normalize(l));
                }
            }
        }
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub fn exists(&self, path: &str) -> bool {
        self.index.contains_key(&names::hash(path))
    }

    pub fn hashes(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.index.keys().copied().collect();
        v.sort_unstable();
        v
    }

    pub fn read_hash(&self, h: u32) -> Result<Vec<u8>> {
        let (n, e) = self.index.get(&h).ok_or_else(|| Error::Format(format!("hash {h:#x} not found")))?;
        let mut f = File::open(self.root.join(format!("dvdbnd{n}.bdt")))?;
        f.seek(SeekFrom::Start(e.offset))?;
        let mut buf = vec![0u8; e.size as usize];
        f.read_exact(&mut buf)?;
        Ok(buf)
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        self.read_hash(names::hash(path))
    }

    /// Where a file's bytes are: (archive, offset, size). Lets big files (the 126 MB `sm` sound
    /// banks) be read a piece at a time.
    pub fn locate(&self, path: &str) -> Option<FileSpan> {
        let (n, e) = self.index.get(&names::hash(path))?;
        Some(FileSpan { archive: self.root.join(format!("dvdbnd{n}.bdt")), offset: e.offset, size: e.size as u64 })
    }
}

/// A file inside a BDT archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSpan {
    pub archive: PathBuf,
    pub offset: u64,
    pub size: u64,
}

impl FileSpan {
    /// `len` bytes from `at` (relative to the file), clipped to the file.
    pub fn read(&self, at: u64, len: usize) -> Result<Vec<u8>> {
        let len = (len as u64).min(self.size.saturating_sub(at)) as usize;
        let mut f = File::open(&self.archive)?;
        f.seek(SeekFrom::Start(self.offset + at))?;
        let mut buf = vec![0u8; len];
        f.read_exact(&mut buf)?;
        Ok(buf)
    }
}
