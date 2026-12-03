//! Datagram sealing: AES-128-OCB3 (RFC 7253), 96-bit nonce, 128-bit tag.
//!
//! Wire datagram = 8-byte nonce tail (direction bit + 63-bit sequence, big-endian) followed by
//! ciphertext‖tag. The full nonce is four zero bytes then that tail.

use aes::Aes128;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ocb3::aead::{Aead, KeyInit};
use ocb3::consts::U12;
use ocb3::Ocb3;

type Cipher = Ocb3<Aes128, U12>;

pub const DIRECTION_TO_CLIENT: u64 = 1 << 63;
const SEQ_MASK: u64 = DIRECTION_TO_CLIENT - 1;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum CryptoError {
    #[error("bad session key")]
    BadKey,
    #[error("datagram too short")]
    Short,
    #[error("authentication failed")]
    Auth,
}

pub struct Session {
    cipher: Cipher,
}

impl Session {
    /// The key as `mosh-server` prints it: 22 base64 characters (128 bits, padding dropped).
    pub fn from_printable_key(key: &str) -> Result<Session, CryptoError> {
        let key = key.trim();
        if key.len() != 22 {
            return Err(CryptoError::BadKey);
        }
        let raw = STANDARD.decode(format!("{key}==")).map_err(|_| CryptoError::BadKey)?;
        if raw.len() != 16 {
            return Err(CryptoError::BadKey);
        }
        Ok(Session { cipher: Cipher::new_from_slice(&raw).map_err(|_| CryptoError::BadKey)? })
    }

    fn nonce(tail: u64) -> [u8; 12] {
        let mut n = [0u8; 12];
        n[4..].copy_from_slice(&tail.to_be_bytes());
        n
    }

    /// Seal `plaintext` as datagram `seq` in the client→server direction.
    pub fn seal(&self, seq: u64, plaintext: &[u8]) -> Vec<u8> {
        let tail = seq & SEQ_MASK;
        let ct = self.cipher.encrypt(&Self::nonce(tail).into(), plaintext).expect("ocb encrypt");
        let mut out = Vec::with_capacity(8 + ct.len());
        out.extend_from_slice(&tail.to_be_bytes());
        out.extend_from_slice(&ct);
        out
    }

    /// Open a server→client datagram; returns (seq, plaintext). Wrong direction fails auth.
    pub fn open(&self, datagram: &[u8]) -> Result<(u64, Vec<u8>), CryptoError> {
        if datagram.len() < 8 + 16 {
            return Err(CryptoError::Short);
        }
        let tail = u64::from_be_bytes(datagram[..8].try_into().unwrap());
        if tail & DIRECTION_TO_CLIENT == 0 {
            return Err(CryptoError::Auth);
        }
        let pt = self
            .cipher
            .decrypt(&Self::nonce(tail).into(), &datagram[8..])
            .map_err(|_| CryptoError::Auth)?;
        Ok((tail & SEQ_MASK, pt))
    }

    /// Test helper: seal in the server→client direction (also for fuzz seeds: `test-util`).
    #[cfg(any(test, feature = "test-util"))]
    pub fn seal_to_client(&self, seq: u64, plaintext: &[u8]) -> Vec<u8> {
        let tail = (seq & SEQ_MASK) | DIRECTION_TO_CLIENT;
        let ct = self.cipher.encrypt(&Self::nonce(tail).into(), plaintext).unwrap();
        let mut out = tail.to_be_bytes().to_vec();
        out.extend_from_slice(&ct);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc7253_vector() {
        // RFC 7253 Appendix A, first vector: K=000102..0F, N=BBAA99887766554433221100, A=P=empty.
        let key: Vec<u8> = (0u8..16).collect();
        let c = Cipher::new_from_slice(&key).unwrap();
        let nonce: [u8; 12] = [0xBB, 0xAA, 0x99, 0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0x00];
        let out = c.encrypt(&nonce.into(), &b""[..]).unwrap();
        assert_eq!(out, [0x78, 0x54, 0x07, 0xBF, 0xFF, 0xC8, 0xAD, 0x9E, 0xDC, 0xC5, 0x52, 0x0A, 0xC9, 0x11, 0x1E, 0xE6]);
    }

    #[test]
    fn round_trip_and_direction() {
        let s = Session::from_printable_key("AAECAwQFBgcICQoLDA0ODw").unwrap();
        let d = s.seal_to_client(7, b"hello");
        assert_eq!(s.open(&d).unwrap(), (7, b"hello".to_vec()));
        // Our own outbound packets must not be accepted as inbound.
        assert_eq!(s.open(&s.seal(7, b"hello")), Err(CryptoError::Auth));
        let mut bad = d.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(s.open(&bad), Err(CryptoError::Auth));
        assert!(Session::from_printable_key("short").is_err());
    }
}
