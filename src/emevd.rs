//! EMEVD (DS1 / EVD): map event scripts as events -> instructions with raw argument bytes.
//! Instruction semantics (bank/id tables) belong to the event interpreter, not the file format.
use crate::{fmt_err, Rd, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Instruction {
    pub bank: u32,
    pub id: u32,
    pub args: Vec<u8>,
}

/// Patches an event's instruction argument with the event's own call parameter at run time.
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub instruction: u32,
    /// Byte offset inside the instruction's argument block that is overwritten.
    pub dest: u32,
    /// Byte offset inside the event's parameter block that provides the value.
    pub src: u32,
    pub len: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub id: u32,
    pub restart: u32,
    pub instructions: Vec<Instruction>,
    pub params: Vec<Param>,
}

#[derive(Debug, Clone, Default)]
pub struct Emevd {
    pub events: Vec<Event>,
}

impl Emevd {
    pub fn event(&self, id: u32) -> Option<&Event> {
        self.events.iter().find(|e| e.id == id)
    }
}

const EVENT_SIZE: usize = 0x1C;
const INSTR_SIZE: usize = 0x18;
const PARAM_SIZE: usize = 0x14;

pub fn parse(d: &[u8]) -> Result<Emevd> {
    if !d.starts_with(b"EVD\0") {
        return fmt_err("not an EMEVD file");
    }
    let r = Rd::new(d, false);
    let event_count = r.u32(0x10)? as usize;
    let events_off = r.u32(0x14)? as usize;
    let instr_count = r.u32(0x18)? as usize;
    let instr_off = r.u32(0x1C)? as usize;
    let arg_off = r.u32(0x24)? as usize;
    let param_count = r.u32(0x30)? as usize;
    let param_off = r.u32(0x34)? as usize;
    if event_count > d.len() / EVENT_SIZE || instr_count > d.len() / INSTR_SIZE || param_count > d.len() / PARAM_SIZE {
        return fmt_err("EMEVD counts exceed file size");
    }
    let mut events = Vec::with_capacity(event_count);
    for i in 0..event_count {
        let b = events_off + i * EVENT_SIZE;
        let id = r.u32(b)?;
        let n = r.u32(b + 4)? as usize;
        let first = r.u32(b + 8)? as usize;
        let pn = r.u32(b + 12)? as usize;
        let poff = r.i32(b + 16)?;
        let restart = r.u32(b + 20)?;
        if first % INSTR_SIZE != 0 || first / INSTR_SIZE + n > instr_count {
            return fmt_err(format!("event {id}: instruction range out of bounds"));
        }
        let mut instructions = Vec::with_capacity(n);
        for k in 0..n {
            let ib = instr_off + first + k * INSTR_SIZE;
            let len = r.u32(ib + 8)? as usize;
            let ao = r.u32(ib + 12)? as usize;
            let args = if len == 0 { Vec::new() } else { r.slice(arg_off + ao, len)?.to_vec() };
            instructions.push(Instruction { bank: r.u32(ib)?, id: r.u32(ib + 4)?, args });
        }
        let mut params = Vec::with_capacity(pn);
        if pn > 0 && poff >= 0 {
            for k in 0..pn {
                let pb = param_off + poff as usize + k * PARAM_SIZE;
                if poff as usize / PARAM_SIZE + k >= param_count {
                    return fmt_err("event parameter out of range");
                }
                params.push(Param { instruction: r.u32(pb)?, dest: r.u32(pb + 4)?, src: r.u32(pb + 8)?, len: r.u32(pb + 12)? });
            }
        }
        events.push(Event { id, restart, instructions, params });
    }
    Ok(Emevd { events })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_garbage() {
        assert!(parse(b"nope").is_err());
        assert!(parse(&[0u8; 64]).is_err());
    }

    #[test]
    fn parses_minimal_event() {
        // header 0x54 bytes, one event, one instruction (bank 2000 id 0, 4 arg bytes).
        let mut d = vec![0u8; 0x54];
        d[..4].copy_from_slice(b"EVD\0");
        let put = |d: &mut Vec<u8>, o: usize, v: u32| d[o..o + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut d, 0x10, 1);
        put(&mut d, 0x14, 0x54);
        put(&mut d, 0x18, 1);
        put(&mut d, 0x1C, 0x54 + 0x1C);
        put(&mut d, 0x24, 0x54 + 0x1C + 0x18);
        put(&mut d, 0x30, 0);
        let mut ev = vec![0u8; 0x1C];
        ev[..4].copy_from_slice(&77u32.to_le_bytes());
        ev[4..8].copy_from_slice(&1u32.to_le_bytes());
        ev[16..20].copy_from_slice(&(-1i32).to_le_bytes());
        d.extend(ev);
        let mut ins = vec![0u8; 0x18];
        ins[..4].copy_from_slice(&2000u32.to_le_bytes());
        ins[8..12].copy_from_slice(&4u32.to_le_bytes());
        d.extend(ins);
        d.extend([1, 2, 3, 4]);
        let e = parse(&d).unwrap();
        assert_eq!(e.events.len(), 1);
        assert_eq!(e.event(77).unwrap().instructions[0], Instruction { bank: 2000, id: 0, args: vec![1, 2, 3, 4] });
    }
}
