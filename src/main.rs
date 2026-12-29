use opends::{dcx, names, vfs::Vfs};
use std::path::PathBuf;

fn usage() -> ! {
    eprintln!("usage: opends <game_dir> <info|list|extract <path> <out>|param [Table [id]]>");
    std::process::exit(2);
}

fn read_arg(vfs: &Vfs, s: &str) -> opends::Result<Vec<u8>> {
    match u32::from_str_radix(s, 16) {
        Ok(h) if s.len() == 8 => vfs.read_hash(h),
        _ => vfs.read(s),
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 2 {
        usage();
    }
    let vfs = match Vfs::open(&a[0]) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    match a[1].as_str() {
        "info" => println!("{} files, {} named", vfs.len(), vfs.known.len()),
        "list" => {
            for h in vfs.hashes() {
                match vfs.known.get(&h) {
                    Some(n) => println!("{h:08x} {n}"),
                    None => println!("{h:08x}"),
                }
            }
        }
        "extract" if a.len() == 4 => {
            let data = vfs.read(&a[2]).and_then(dcx::maybe_decompress);
            match data {
                Ok(d) => std::fs::write(PathBuf::from(&a[3]), d).expect("write"),
                Err(e) => {
                    eprintln!("error: {e} (hash {:#x})", names::hash(&a[2]));
                    std::process::exit(1);
                }
            }
        }
        "anims" if a.len() >= 3 => {
            // anims <chr e.g. c0000> [ids...] -> duration and root motion (dx dy dz yaw) per clip
            let mut lib = opends::character::AnimLib::default();
            let mut bnds = vec![format!("/chr/{}.anibnd.dcx", a[2])];
            if a[2] == "c0000" {
                bnds.extend(["a00_lo", "a00_md", "a00_hi"].iter().map(|s| format!("/chr/c0000_{s}.anibnd.dcx")));
                bnds.extend((0..10).map(|g| format!("/chr/c0000_a{g}x.anibnd.dcx")));
            }
            for b in bnds {
                if let Ok(f) = opends::character::read_bnd(&vfs, &b) {
                    lib.add_bnd(f);
                }
            }
            let ids: Vec<u32> = a[3..].iter().filter_map(|s| s.parse().ok()).collect();
            // Optional group filter: "aGG" arguments (e.g. a48).
            let groups: Vec<&str> = a[3..].iter().filter(|s| s.starts_with('a')).map(|s| s.as_str()).collect();
            let mut names: Vec<String> = lib
                .names()
                .filter(|n| ids.is_empty() || ids.iter().any(|i| n.ends_with(&format!("_{i:04}"))))
                .filter(|n| groups.is_empty() || groups.iter().any(|g| n.starts_with(&format!("{g}_"))))
                .cloned()
                .collect();
            names.sort();
            for n in names {
                if let Some(i) = lib.get(&n) {
                    let c = &lib.clips[i];
                    let r = c.root_at(c.duration);
                    println!("{n}: {:.3}s root [{:.2} {:.2} {:.2}] yaw {:.0}deg tracks {}", c.duration, r[0], r[1], r[2], r[3].to_degrees(), c.tracks);
                }
            }
        }
        "tae" if a.len() >= 3 => {
            // tae <anibnd path> [animation id] -> events (start, end, type, args as i32)
            let files = opends::character::read_bnd(&vfs, &a[2]).unwrap_or_else(|e| {
                eprintln!("error: {}: {e}", a[2]);
                std::process::exit(1);
            });
            let want = a.get(3).and_then(|s| s.parse::<u32>().ok());
            for f in files.iter().filter(|f| f.name.to_lowercase().ends_with(".tae")) {
                let Ok(t) = opends::tae::parse(&f.data) else { continue };
                for an in t.animations.iter().filter(|an| want.map_or(true, |w| an.id == w || an.id % 10000 == w)) {
                    println!("{} anim {}", f.name.rsplit('\\').next().unwrap_or(&f.name), an.id);
                    for e in &an.events {
                        let args: Vec<i32> = (0..(e.args.len() / 4).min(6)).map(|k| e.arg_i32(k)).collect();
                        println!("  {:6.3}-{:6.3} type {:3} {:?}", e.start, e.end, e.kind, args);
                    }
                }
            }
        }
        "esd" if a.len() >= 3 => {
            // esd <talkesdbnd path> [script name filter] -> disassembled state machines
            let files = opends::character::read_bnd(&vfs, &a[2]).unwrap_or_else(|e| {
                eprintln!("error: {e}");
                std::process::exit(1);
            });
            let gp = opends::gameparam::GameParams::load(&vfs).unwrap_or_default();
            let text = opends::talk::TalkText::load(&vfs, &gp);
            for f in files.iter().filter(|f| a.get(3).map_or(true, |n| f.name.contains(n.as_str()))) {
                match opends::esd::parse(&f.data) {
                    // Annotate spoken lines / prompts with their English text.
                    Ok(e) => {
                        for l in e.listing().lines() {
                            let arg = |k: usize| l.split(['(', ',', ')']).nth(k).and_then(|s| s.trim().parse::<i32>().ok());
                            let t = if l.contains("c1_1(") || l.contains("c1_6(") {
                                arg(1).and_then(|i| text.line(i))
                            } else if l.contains("c1_19(") {
                                arg(2).and_then(|i| text.menu(i))
                            } else {
                                None
                            };
                            match t {
                                Some(t) => println!("{l}    // {:?}", t.replace('\n', " ")),
                                None => println!("{l}"),
                            }
                        }
                    }
                    Err(e) => eprintln!("{}: {e}", f.name),
                }
            }
        }
        "msb" if a.len() >= 3 => {
            // msb <map> -> parts with entity ids, ObjActs and regions (event debugging)
            let path = format!("/map/MapStudio/{}.msb", a[2]);
            let m = vfs.read(&path).and_then(dcx::maybe_decompress).and_then(|d| opends::msb::parse(&d)).unwrap_or_else(|e| {
                eprintln!("error: {path}: {e}");
                std::process::exit(1);
            });
            for (i, p) in m.parts.iter().enumerate() {
                println!("part {i:4} kind {} {:24} model {:12} entity {:9} pos {:?}{}", p.kind, p.name, m.model_name(p).unwrap_or("?"), p.entity_id, p.pos, p.connect_map().map(|m| format!(" -> {m}")).unwrap_or_default());
            }
            for o in &m.objacts {
                println!("objact {:9} part {:4} param {:6} state {} flag {}", o.entity_id, o.part, o.param_id, o.state, o.flag);
            }
            for t in &m.treasures {
                println!("treasure {:24} part {:4} lots {:?}", t.name, t.part, t.item_lots);
            }
            for r in &m.regions {
                println!("region {:9} {:24} {:?} pos {:?} rot {:?}", r.entity_id, r.name, r.shape, r.pos, r.rot);
            }
        }
        "emevd" if a.len() >= 3 => {
            // emevd <map e.g. m10_01_00_00> [event id] -> disassembly; `emevd <map> run` -> headless VM stats
            let path = format!("/event/{}.emevd.dcx", a[2]);
            let e = vfs.read(&path).and_then(dcx::maybe_decompress).and_then(|d| opends::emevd::parse(&d)).unwrap_or_else(|e| {
                eprintln!("error: {path}: {e}");
                std::process::exit(1);
            });
            if a.get(3).map(String::as_str) == Some("run") {
                let mut vm = opends::event::Events::new(vec![e]);
                let mut flags = opends::talk::Flags::new();
                for _ in 0..300 {
                    vm.update(1.0 / 30.0, &mut flags, &mut opends::event::NullWorld);
                }
                println!("{} instances, {} running, {} instructions executed, {} flags set", vm.instances.len(), vm.running(), vm.executed, flags.values().filter(|v| **v).count());
            } else {
                let id = a.get(3).and_then(|s| s.parse::<u32>().ok());
                let e = opends::emevd::Emevd { events: e.events.into_iter().filter(|ev| id.map_or(true, |i| ev.id == i)).collect() };
                print!("{}", opends::event::listing(&e));
            }
        }
        "param" => {
            // param                -> tables with row counts
            // param <Table>        -> row ids (and names)
            // param <Table> <id>   -> every field of that row
            // param <Table> <field> -> one field of every row
            let gp = opends::gameparam::GameParams::load(&vfs).unwrap_or_else(|e| {
                eprintln!("error: {e}");
                std::process::exit(1);
            });
            match (a.get(2), a.get(3).and_then(|s| s.parse::<i64>().ok())) {
                (None, _) => {
                    for t in gp.table_names() {
                        println!("{t:32} {:6} rows {:4} fields", gp.ids(t).len(), gp.fields(t).len());
                    }
                }
                (Some(t), None) if a.len() > 3 => {
                    // param <Table> <field> -> that field for every row
                    for id in gp.ids(t) {
                        let v = gp.int(t, id, &a[3]).map(|i| i.to_string()).or_else(|| gp.float(t, id, &a[3]).map(|x| x.to_string()));
                        println!("{id:10} {}", v.unwrap_or_default());
                    }
                }
                (Some(t), None) => {
                    for id in gp.ids(t) {
                        println!("{id:10} {}", gp.row_name(t, id).unwrap_or(""));
                    }
                }
                (Some(t), Some(id)) => {
                    for (f, v) in gp.row(t, id) {
                        match v {
                            opends::param::Value::Int(i) => println!("{f:32} {i}"),
                            opends::param::Value::Float(x) => println!("{f:32} {x}"),
                        }
                    }
                }
            }
        }
        "scan" => {
            // Histogram of content types; prints first bytes of unknown files.
            let mut hist: std::collections::BTreeMap<String, (usize, u32)> = Default::default();
            for h in vfs.hashes() {
                let Ok(d) = vfs.read_hash(h) else { continue };
                let (k, dcx) = opends::sniff::sniff_any(&d);
                let e = hist.entry(format!("{k:?}{}", if dcx { " (dcx)" } else { "" })).or_insert((0, h));
                e.0 += 1;
            }
            for (k, (n, ex)) in hist {
                println!("{n:5} {k:16} e.g. {ex:08x}");
            }
        }
        "unknowns" => {
            let mut g: std::collections::BTreeMap<String, (usize, u32, usize)> = Default::default();
            for h in vfs.hashes() {
                let Ok(raw) = vfs.read_hash(h) else { continue };
                let Ok(d) = dcx::maybe_decompress(raw) else { continue };
                if opends::sniff::sniff(&d) == opends::sniff::Kind::Unknown {
                    let k: String = d.iter().take(4).map(|b| format!("{b:02x}")).collect();
                    let e = g.entry(k).or_insert((0, h, d.len()));
                    e.0 += 1;
                }
            }
            for (k, (n, h, l)) in g {
                println!("{n:5} {k} e.g. {h:08x} len {l}");
            }
        }
        "ai" if a.len() >= 3 => {
            // ai <map> [battleGoalId] -> load AI scripts, simulate battle goals for 20 s
            let mut ai = opends::aigoal::AiScripts::load(&vfs, &a[2]).unwrap();
            let mut ids: Vec<i32> = ai.battle.keys().copied().collect();
            ids.sort();
            if let Some(id) = a.get(3).and_then(|s| s.parse().ok()) {
                ids = vec![id];
            }
            for id in ids {
                let cmds = opends::aigoal::simulate(&mut ai, id, 20.0);
                let acts: Vec<String> = cmds.iter().filter_map(|c| match c.1 { opends::aigoal::AiCmd::Act { anim } => Some(anim.to_string()), _ => None }).collect();
                println!("{id} {}: {} commands, acts [{}]", ai.battle[&id], cmds.len(), acts.join(" "));
                if a.len() > 3 {
                    for (t, c) in &cmds {
                        println!("  {t:6.2} {c:?}");
                    }
                }
            }
            println!("errors: {}", ai.errors);
        }
        "connects" if a.len() >= 3 => {
            // connects <map> -> ConnectCollision areas and the neighbour collision near them
            let t = std::time::Instant::now();
            let (c, con) = opends::map::load_collision_parts(&vfs, &a[2], false).unwrap();
            println!("{} collision tris in {:.2}s", c.tris.len(), t.elapsed().as_secs_f32());
            for k in &con {
                println!("-> {} lo {:?} hi {:?}", k.map, k.lo.map(|x| x.round()), k.hi.map(|x| x.round()));
            }
            let t = std::time::Instant::now();
            for (m, tris) in opends::map::neighbor_collision(&vfs, &con, 30.0) {
                println!("neighbour {m}: {} tris", tris.len());
            }
            println!("neighbours loaded in {:.2}s", t.elapsed().as_secs_f32());
        }
        "fmg" if a.len() >= 3 => {
            // fmg <msgbnd path> [file id [entry id]]
            let files = match opends::character::read_bnd(&vfs, &a[2]) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("error: {e}");
                    std::process::exit(1);
                }
            };
            let id: Option<i32> = a.get(3).and_then(|s| s.parse().ok());
            let entry: Option<i32> = a.get(4).and_then(|s| s.parse().ok());
            for f in files.iter().filter(|f| id.is_none_or(|i| f.id == i)) {
                let Ok(m) = opends::fmg::parse(&f.data) else { continue };
                println!("{:>4} {} ({} entries)", f.id, f.name, m.entries.len());
                if id.is_some() {
                    for (k, v) in m.entries.iter().filter(|(k, _)| entry.is_none_or(|e| *k == e)).take(40) {
                        println!("  {k:>9} {}", v.replace('\n', " / "));
                    }
                }
            }
        }
        "bnds" => {
            // Group BND3 archives by the multiset of inner extensions.
            let mut g: std::collections::BTreeMap<String, (usize, u32, String)> = Default::default();
            for h in vfs.hashes() {
                let Ok(raw) = vfs.read_hash(h) else { continue };
                let Ok(d) = dcx::maybe_decompress(raw) else { continue };
                if let Ok(files) = opends::bnd3::parse(&d) {
                    let mut exts: Vec<String> = files.iter().map(|f| f.name.rsplit('.').next().unwrap_or("").to_lowercase()).collect();
                    exts.sort();
                    exts.dedup();
                    let k = exts.join(",");
                    let e = g.entry(k).or_insert((0, h, files.first().map(|f| f.name.clone()).unwrap_or_default()));
                    e.0 += 1;
                }
            }
            for (k, (n, h, s)) in g {
                println!("{n:5} [{k}] e.g. {h:08x} first={s}");
            }
        }
        "names" => {
            // Scan every container, derive candidate paths from inner names, write opends_names.txt.
            let mut found: std::collections::BTreeSet<String> = vfs.known.values().cloned().collect();
            let mut cands: std::collections::HashSet<String> = Default::default();
            for h in vfs.hashes() {
                let Ok(raw) = vfs.read_hash(h) else { continue };
                // FMOD project name -> /sound/<name>.fev|fsb
                if raw.starts_with(b"FEV1") {
                    if let Some(n) = opends::fev::project_name(&raw) {
                        for ext in ["fev", "fsb"] {
                            cands.insert(format!("/sound/{n}.{ext}"));
                        }
                    }
                    continue;
                }
                if raw.starts_with(b"FSB") {
                    continue;
                }
                let Ok(d) = dcx::maybe_decompress(raw) else { continue };
                if opends::sniff::sniff(&d) == opends::sniff::Kind::Msb {
                    if let Ok(m) = opends::msb::parse(&d) {
                        let map = vfs.known.get(&h).and_then(|n| n.rsplit('/').next()).map(|n| n.trim_end_matches(".msb").to_string());
                        if let Some(map) = map {
                            let area: u32 = map[1..3].parse().unwrap_or(0);
                            for md in &m.models {
                                if md.kind == 0 {
                                    cands.insert(format!("/map/{map}/{}A{area:02}.flver.dcx", md.name));
                                }
                            }
                            cands.insert(format!("/event/{map}.emevd.dcx"));
                        }
                    }
                    continue;
                }
                if let Ok(files) = opends::bnd3::parse(&d) {
                    for f in files.iter().take(3) {
                        cands.extend(names::from_inner(&f.name));
                    }
                }
            }
            for c in cands {
                if vfs.exists(&c) {
                    found.insert(names::normalize(&c));
                }
            }
            // Split archives come as .xxxbhd + .xxxbdt pairs.
            for n in found.clone() {
                if let Some(stem) = n.strip_suffix("bhd") {
                    let pair = format!("{stem}bdt");
                    if vfs.exists(&pair) {
                        found.insert(pair);
                    }
                }
            }
            let out = std::path::Path::new(&a[0]).join("opends_names.txt");
            std::fs::write(&out, found.iter().cloned().collect::<Vec<_>>().join("\n")).expect("write names");
            println!("{} names written to {}", found.len(), out.display());
        }
        "unnamed" => {
            let mut g: std::collections::BTreeMap<String, (usize, u32)> = Default::default();
            for h in vfs.hashes() {
                if vfs.known.contains_key(&h) {
                    continue;
                }
                let Ok(d) = vfs.read_hash(h) else { continue };
                let (k, dcx) = opends::sniff::sniff_any(&d);
                let mut key = format!("{k:?}{}", if dcx { " dcx" } else { "" });
                if matches!(k, opends::sniff::Kind::Bnd3) {
                    if let Ok(inner) = dcx::maybe_decompress(d).and_then(|x| opends::bnd3::parse(&x)) {
                        key += &format!(" first={}", inner.first().map(|f| f.name.rsplit('\\').take(2).collect::<Vec<_>>().join("<")).unwrap_or_default());
                        key.truncate(90);
                    }
                }
                let e = g.entry(key).or_insert((0, h));
                e.0 += 1;
            }
            for (k, (n, h)) in g {
                println!("{n:5} {k} e.g. {h:08x}");
            }
        }
        "dump" if a.len() >= 3 => {
            // dump <hash-hex|path> [n]: hexdump first n bytes after DCX decompression
            let n: usize = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(128);
            let d = read_arg(&vfs, &a[2]);
            let d = d.and_then(dcx::maybe_decompress).expect("read");
            println!("len {}", d.len());
            for (i, c) in d.iter().take(n).collect::<Vec<_>>().chunks(16).enumerate() {
                let hx: Vec<String> = c.iter().map(|b| format!("{b:02x}")).collect();
                let tx: String = c.iter().map(|&&b| if (32..127).contains(&b) { b as char } else { '.' }).collect();
                println!("{:06x}  {:48} {tx}", i * 16, hx.join(" "));
            }
        }
        "unpack" if a.len() == 4 => {
            let r = read_arg(&vfs, &a[2]).and_then(dcx::maybe_decompress).and_then(|d| opends::bnd3::parse(&d));
            match r {
                Ok(files) => {
                    std::fs::create_dir_all(&a[3]).expect("mkdir");
                    for f in files {
                        let n = f.name.rsplit(['\\', '/']).next().unwrap_or("file").to_string();
                        std::fs::write(PathBuf::from(&a[3]).join(n), f.data).expect("write");
                    }
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    std::process::exit(1);
                }
            }
        }
        _ => usage(),
    }
}
