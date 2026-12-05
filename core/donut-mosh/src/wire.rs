//! SSP framing above the crypto layer: packet timestamps, fragments, the zlib-compressed
//! transport instruction, and the client/host diff payloads.

use std::collections::HashMap;
use std::io::{Read, Write};

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::proto::{fields, put_bytes, put_uint, DecodeError, Value};

pub const PROTOCOL_VERSION: u64 = 2;
/// "No timestamp" marker for timestamp_reply.
pub const NO_TIMESTAMP: u16 = u16::MAX;
/// Payload bytes per fragment; keeps sealed datagrams under ~1300 bytes (safe on cellular/VPN).
pub const FRAGMENT_PAYLOAD: usize = 1200;
/// Bounds on what a server may send (screen size, one instruction's reassembled bytes).
pub const MAX_COLS: u16 = 1000;
pub const MAX_ROWS: u16 = 500;
pub const MAX_FRAGMENTS: u16 = 1024;
pub const MAX_INSTRUCTION_BYTES: usize = 4 << 20;
const FINAL_BIT: u16 = 0x8000;

/// Decrypted datagram body: two 16-bit millisecond timestamps then one fragment.
pub fn encode_packet(timestamp: u16, timestamp_reply: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&timestamp.to_be_bytes());
    out.extend_from_slice(&timestamp_reply.to_be_bytes());
    out.extend_from_slice(payload);
    out
}

pub fn decode_packet(b: &[u8]) -> Result<(u16, u16, &[u8]), DecodeError> {
    if b.len() < 4 {
        return Err(DecodeError);
    }
    Ok((u16::from_be_bytes([b[0], b[1]]), u16::from_be_bytes([b[2], b[3]]), &b[4..]))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Instruction {
    pub old_num: u64,
    pub new_num: u64,
    pub ack_num: u64,
    pub throwaway_num: u64,
    pub diff: Vec<u8>,
}

impl Instruction {
    pub fn encode(&self) -> Vec<u8> {
        let mut pb = Vec::new();
        put_uint(&mut pb, 1, PROTOCOL_VERSION);
        put_uint(&mut pb, 2, self.old_num);
        put_uint(&mut pb, 3, self.new_num);
        put_uint(&mut pb, 4, self.ack_num);
        put_uint(&mut pb, 5, self.throwaway_num);
        if !self.diff.is_empty() {
            put_bytes(&mut pb, 6, &self.diff);
        }
        let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
        z.write_all(&pb).unwrap();
        z.finish().unwrap()
    }

    pub fn decode(compressed: &[u8]) -> Result<Instruction, DecodeError> {
        let mut pb = Vec::new();
        ZlibDecoder::new(compressed).take(MAX_INSTRUCTION_BYTES as u64 * 4).read_to_end(&mut pb).map_err(|_| DecodeError)?;
        let mut i = Instruction::default();
        for (f, v) in fields(&pb)? {
            match (f, v) {
                (1, Value::Varint(v)) if v != PROTOCOL_VERSION => return Err(DecodeError),
                (2, Value::Varint(v)) => i.old_num = v,
                (3, Value::Varint(v)) => i.new_num = v,
                (4, Value::Varint(v)) => i.ack_num = v,
                (5, Value::Varint(v)) => i.throwaway_num = v,
                (6, Value::Bytes(b)) => i.diff = b.to_vec(),
                _ => {}
            }
        }
        Ok(i)
    }
}

/// Split one compressed instruction into fragment payloads (id, num|final, bytes).
pub fn fragment(id: u64, data: &[u8]) -> Vec<Vec<u8>> {
    let chunks: Vec<&[u8]> = if data.is_empty() { vec![&[]] } else { data.chunks(FRAGMENT_PAYLOAD).collect() };
    let last = chunks.len() - 1;
    chunks
        .into_iter()
        .enumerate()
        .map(|(n, c)| {
            let mut out = Vec::with_capacity(10 + c.len());
            out.extend_from_slice(&id.to_be_bytes());
            let num = n as u16 | if n == last { FINAL_BIT } else { 0 };
            out.extend_from_slice(&num.to_be_bytes());
            out.extend_from_slice(c);
            out
        })
        .collect()
}

/// Reassembles fragments; only the newest instruction id is kept (older ones are superseded).
#[derive(Default)]
pub struct Assembler {
    id: Option<u64>,
    parts: HashMap<u16, Vec<u8>>,
    total: Option<u16>,
    bytes: usize,
}

impl Assembler {
    pub fn add(&mut self, payload: &[u8]) -> Result<Option<Vec<u8>>, DecodeError> {
        if payload.len() < 10 {
            return Err(DecodeError);
        }
        let id = u64::from_be_bytes(payload[..8].try_into().unwrap());
        let raw = u16::from_be_bytes([payload[8], payload[9]]);
        let (num, is_final) = (raw & !FINAL_BIT, raw & FINAL_BIT != 0);
        if self.id != Some(id) {
            if self.id.is_some_and(|cur| id < cur) {
                return Ok(None);
            }
            self.id = Some(id);
            self.parts.clear();
            self.total = None;
            self.bytes = 0;
        }
        if num >= MAX_FRAGMENTS || self.total.is_some_and(|t| num >= t) {
            return Err(DecodeError);
        }
        let body = &payload[10..];
        if self.parts.contains_key(&num) {
            // A retransmit of a fragment we hold: keep the first copy (no re-sizing past the cap).
            return Ok(None);
        }
        self.bytes += body.len();
        if self.bytes > MAX_INSTRUCTION_BYTES {
            self.parts.clear();
            self.total = None;
            self.bytes = 0;
            return Err(DecodeError);
        }
        self.parts.insert(num, body.to_vec());
        if is_final {
            self.total = Some(num + 1);
        }
        match self.total {
            Some(t) if self.parts.len() == t as usize => {
                let mut out = Vec::new();
                for n in 0..t {
                    out.extend_from_slice(self.parts.get(&n).ok_or(DecodeError)?);
                }
                self.parts.clear();
                self.total = None;
                self.bytes = 0;
                Ok(Some(out))
            }
            _ => Ok(None),
        }
    }
}

/// One user event in the client→server state.
#[derive(Debug, Clone, PartialEq)]
pub enum UserEvent {
    Keys(Vec<u8>),
    Resize { cols: u16, rows: u16 },
}

/// `ClientBuffers.UserMessage`: repeated Instruction(1) with extension keystroke(2){keys=4} or
/// resize(3){width=5,height=6}.
pub fn encode_user_message(events: &[UserEvent]) -> Vec<u8> {
    let mut msg = Vec::new();
    for e in events {
        let mut inst = Vec::new();
        match e {
            UserEvent::Keys(k) => {
                let mut ks = Vec::new();
                put_bytes(&mut ks, 4, k);
                put_bytes(&mut inst, 2, &ks);
            }
            UserEvent::Resize { cols, rows } => {
                let mut r = Vec::new();
                put_uint(&mut r, 5, *cols as u64);
                put_uint(&mut r, 6, *rows as u64);
                put_bytes(&mut inst, 3, &r);
            }
        }
        put_bytes(&mut msg, 1, &inst);
    }
    msg
}

#[derive(Debug, Clone, PartialEq)]
pub enum HostEvent {
    /// Terminal bytes that move the screen from the diff's old state to its new state.
    Bytes(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    /// The server's emulator has processed user input up to this client state number.
    EchoAck(u64),
}

/// `HostBuffers.HostMessage`: repeated Instruction(1) with hostbytes(2){hoststring=4},
/// resize(3){width=5,height=6}, echoack(7){echo_ack_num=8}.
pub fn decode_host_message(b: &[u8]) -> Result<Vec<HostEvent>, DecodeError> {
    let mut out = Vec::new();
    for (f, v) in fields(b)? {
        let (1, Value::Bytes(inst)) = (f, v) else { continue };
        for (ext, v) in fields(inst)? {
            let Value::Bytes(body) = v else { continue };
            let inner = fields(body)?;
            match ext {
                2 => {
                    for (f, v) in inner {
                        if let (4, Value::Bytes(s)) = (f, v) {
                            out.push(HostEvent::Bytes(s.to_vec()));
                        }
                    }
                }
                3 => {
                    let (mut cols, mut rows) = (80u16, 24u16);
                    for (f, v) in inner {
                        match (f, v) {
                            (5, Value::Varint(w)) => cols = u16::try_from(w).map_err(|_| DecodeError)?,
                            (6, Value::Varint(h)) => rows = u16::try_from(h).map_err(|_| DecodeError)?,
                            _ => {}
                        }
                    }
                    // A server never needs more; anything else is hostile or broken.
                    if cols == 0 || rows == 0 || cols > MAX_COLS || rows > MAX_ROWS {
                        return Err(DecodeError);
                    }
                    out.push(HostEvent::Resize { cols, rows });
                }
                7 => {
                    for (f, v) in inner {
                        if let (8, Value::Varint(n)) = (f, v) {
                            out.push(HostEvent::EchoAck(n));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
pub fn encode_host_message(events: &[HostEvent]) -> Vec<u8> {
    let mut msg = Vec::new();
    for e in events {
        let mut inst = Vec::new();
        match e {
            HostEvent::Bytes(b) => {
                let mut h = Vec::new();
                put_bytes(&mut h, 4, b);
                put_bytes(&mut inst, 2, &h);
            }
            HostEvent::Resize { cols, rows } => {
                let mut r = Vec::new();
                put_uint(&mut r, 5, *cols as u64);
                put_uint(&mut r, 6, *rows as u64);
                put_bytes(&mut inst, 3, &r);
            }
            HostEvent::EchoAck(n) => {
                let mut a = Vec::new();
                put_uint(&mut a, 8, *n);
                put_bytes(&mut inst, 7, &a);
            }
        }
        put_bytes(&mut msg, 1, &inst);
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instruction_round_trip() {
        let i = Instruction { old_num: 1, new_num: 4, ack_num: 9, throwaway_num: 1, diff: b"abc".to_vec() };
        assert_eq!(Instruction::decode(&i.encode()).unwrap(), i);
    }

    #[test]
    fn fragments_reassemble_out_of_order() {
        let data: Vec<u8> = (0..3000u32).map(|i| i as u8).collect();
        let mut frags = fragment(5, &data);
        assert_eq!(frags.len(), 3);
        frags.reverse();
        let mut a = Assembler::default();
        assert_eq!(a.add(&frags[0]).unwrap(), None);
        assert_eq!(a.add(&frags[1]).unwrap(), None);
        assert_eq!(a.add(&frags[2]).unwrap(), Some(data));
        // A stale id is ignored once a newer one started.
        let _ = a.add(&fragment(6, b"x")[0]);
        assert_eq!(a.add(&fragment(5, b"y")[0]).unwrap(), None);
    }

    #[test]
    fn hostile_sizes_and_floods_are_refused() {
        let huge = encode_host_message(&[HostEvent::Resize { cols: u16::MAX, rows: 10 }]);
        assert!(decode_host_message(&huge).is_err());
        let zero = encode_host_message(&[HostEvent::Resize { cols: 0, rows: 10 }]);
        assert!(decode_host_message(&zero).is_err());
        let mut a = Assembler::default();
        let mut frag = 9u64.to_be_bytes().to_vec();
        frag.extend_from_slice(&5000u16.to_be_bytes());
        assert!(a.add(&frag).is_err(), "fragment numbers past the cap are refused");
        let big = vec![0u8; 1200];
        let mut err = false;
        for n in 0..MAX_FRAGMENTS {
            let mut f = 7u64.to_be_bytes().to_vec();
            f.extend_from_slice(&n.to_be_bytes());
            f.extend_from_slice(&big);
            if a.add(&f).is_err() { err = true; break; }
        }
        assert!(!err, "1024 x 1200 bytes fits under the 4 MiB cap");
        // Re-sending a held fragment number with a bigger body can't grow memory past the cap.
        let mut b = Assembler::default();
        let mut small = 3u64.to_be_bytes().to_vec();
        small.extend_from_slice(&0u16.to_be_bytes());
        b.add(&small).unwrap();
        let mut bigger = small.clone();
        bigger.extend_from_slice(&vec![1u8; 60_000]);
        assert_eq!(b.add(&bigger).unwrap(), None);
        assert_eq!(b.bytes, 0, "duplicate ignored, not re-counted or stored");
    }

    #[test]
    fn host_message_round_trip() {
        let ev = vec![HostEvent::Resize { cols: 100, rows: 30 }, HostEvent::Bytes(b"\x1b[H".to_vec()), HostEvent::EchoAck(3)];
        assert_eq!(decode_host_message(&encode_host_message(&ev)).unwrap(), ev);
    }
}
