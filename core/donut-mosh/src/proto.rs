//! Just enough protobuf (varint + length-delimited) for mosh's three message families.

#[derive(Debug, thiserror::Error, PartialEq)]
#[error("malformed protobuf")]
pub struct DecodeError;

pub fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

pub fn put_uint(out: &mut Vec<u8>, field: u32, v: u64) {
    put_varint(out, (field as u64) << 3);
    put_varint(out, v);
}

pub fn put_bytes(out: &mut Vec<u8>, field: u32, b: &[u8]) {
    put_varint(out, ((field as u64) << 3) | 2);
    put_varint(out, b.len() as u64);
    out.extend_from_slice(b);
}

#[derive(Debug, PartialEq)]
pub enum Value<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
}

/// Iterate (field, value) pairs; fixed32/64 are skipped (mosh never uses them).
pub fn fields(mut buf: &[u8]) -> Result<Vec<(u32, Value<'_>)>, DecodeError> {
    fn varint(buf: &mut &[u8]) -> Result<u64, DecodeError> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let (&b, rest) = buf.split_first().ok_or(DecodeError)?;
            *buf = rest;
            v |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(DecodeError)
    }
    let mut out = Vec::new();
    while !buf.is_empty() {
        let key = varint(&mut buf)?;
        let field = (key >> 3) as u32;
        match key & 7 {
            0 => out.push((field, Value::Varint(varint(&mut buf)?))),
            2 => {
                let len = varint(&mut buf)? as usize;
                if len > buf.len() {
                    return Err(DecodeError);
                }
                let (b, rest) = buf.split_at(len);
                buf = rest;
                out.push((field, Value::Bytes(b)));
            }
            1 => buf = buf.get(8..).ok_or(DecodeError)?,
            5 => buf = buf.get(4..).ok_or(DecodeError)?,
            _ => return Err(DecodeError),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut b = Vec::new();
        put_uint(&mut b, 3, 300);
        put_bytes(&mut b, 6, b"hi");
        assert_eq!(fields(&b).unwrap(), vec![(3, Value::Varint(300)), (6, Value::Bytes(b"hi"))]);
        assert!(fields(&[0x32, 0x05, 1]).is_err());
    }
}
