//! Wire encodings: OpenSSH fingerprints and DER → SSH ECDSA signature blobs.

use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine;
use russh::keys::PublicKey;
use sha2::{Digest, Sha256};

/// OpenSSH `SHA256:<base64-nopad>` fingerprint of a public key.
pub fn fingerprint(key: &PublicKey) -> String {
    let blob = key.to_bytes().unwrap_or_default();
    format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(&blob)))
}

fn put_string(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

/// SSH mpint from an unsigned big-endian integer.
fn put_mpint(out: &mut Vec<u8>, mut n: &[u8]) {
    while n.first() == Some(&0) {
        n = &n[1..];
    }
    if n.first().is_some_and(|b| b & 0x80 != 0) {
        out.extend_from_slice(&((n.len() + 1) as u32).to_be_bytes());
        out.push(0);
        out.extend_from_slice(n);
    } else {
        put_string(out, n);
    }
}

fn der_len(d: &[u8], i: &mut usize) -> Result<usize, String> {
    let b = *d.get(*i).ok_or("truncated")?;
    *i += 1;
    if b < 0x80 {
        return Ok(b as usize);
    }
    let n = (b & 0x7f) as usize;
    if n == 0 || n > 2 {
        return Err("bad DER length".into());
    }
    let mut len = 0usize;
    for _ in 0..n {
        len = (len << 8) | *d.get(*i).ok_or("truncated")? as usize;
        *i += 1;
    }
    Ok(len)
}

fn der_int<'a>(d: &'a [u8], i: &mut usize) -> Result<&'a [u8], String> {
    if d.get(*i) != Some(&0x02) {
        return Err("expected INTEGER".into());
    }
    *i += 1;
    let len = der_len(d, i)?;
    let v = d.get(*i..*i + len).ok_or("truncated")?;
    *i += len;
    Ok(v)
}

/// DER `SEQUENCE { INTEGER r, INTEGER s }` → SSH `mpint r || mpint s`.
pub fn der_to_ssh_ecdsa(der: &[u8]) -> Result<Vec<u8>, String> {
    let mut i = 0;
    if der.first() != Some(&0x30) {
        return Err("expected SEQUENCE".into());
    }
    i += 1;
    let len = der_len(der, &mut i)?;
    if i + len != der.len() {
        return Err("trailing bytes".into());
    }
    let r = der_int(der, &mut i)?;
    let s = der_int(der, &mut i)?;
    let mut out = Vec::new();
    put_mpint(&mut out, r);
    put_mpint(&mut out, s);
    Ok(out)
}

/// Append the userauth signature field (`string(string alg, string blob)`) to the signed data,
/// which is what russh's `Signer` contract expects back.
pub(crate) fn append_signature(data: &mut Vec<u8>, alg: &str, blob: &[u8]) {
    let mut inner = Vec::new();
    put_string(&mut inner, alg.as_bytes());
    put_string(&mut inner, blob);
    put_string(data, &inner);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn der_conversion_pads_high_bit() {
        // r = 0x80 (needs a pad byte in mpint), s = 0x01
        let der = [0x30, 0x07, 0x02, 0x02, 0x00, 0x80, 0x02, 0x01, 0x01];
        let blob = der_to_ssh_ecdsa(&der).unwrap();
        assert_eq!(blob, vec![0, 0, 0, 2, 0, 0x80, 0, 0, 0, 1, 1]);
    }

    #[test]
    fn der_rejects_garbage() {
        assert!(der_to_ssh_ecdsa(&[0x31, 0]).is_err());
        assert!(der_to_ssh_ecdsa(&[0x30, 0x05, 0x02, 0x01]).is_err());
    }
}
