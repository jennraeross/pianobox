//! Blowfish ECB helpers, ported from `libpiano/crypt.c` (pianobar, MIT).
//!
//! The Pandora API uses Blowfish in ECB mode. Text is zero-padded to a
//! multiple of 8 bytes, encrypted, and written as lowercase hex. Decryption
//! reads hex back to bytes. There is no IV and no placement chain.

use blowfish::Blowfish;
use blowfish::cipher::{Block, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};

/// A Blowfish ECB cipher with a fixed key.
pub struct BlowfishEcb {
    cipher: Blowfish,
}

impl BlowfishEcb {
    /// Create a cipher from a key string (4 to 56 bytes).
    pub fn new(key: &str) -> Result<Self, CryptoError> {
        let cipher = Blowfish::new_from_slice(key.as_bytes()).map_err(|_| CryptoError::BadKey)?;
        Ok(Self { cipher })
    }

    /// Encrypt `plaintext` with zero padding, then return lowercase hex.
    ///
    /// An empty string gives an empty string, like `PianoEncryptString`.
    pub fn encrypt_hex(&self, plaintext: &str) -> String {
        let bytes = plaintext.as_bytes();
        if bytes.is_empty() {
            return String::new();
        }
        let padded_len = bytes.len().div_ceil(8) * 8;
        let mut buf = vec![0u8; padded_len];
        buf[..bytes.len()].copy_from_slice(bytes);
        for chunk in buf.chunks_exact_mut(8) {
            let mut block = Block::<Blowfish>::default();
            block.copy_from_slice(chunk);
            self.cipher.encrypt_block(&mut block);
            chunk.copy_from_slice(&block);
        }
        hex::encode(buf)
    }

    /// Decrypt a hex string. Returns the raw bytes, including zero padding.
    pub fn decrypt_hex(&self, hex_text: &str) -> Result<Vec<u8>, CryptoError> {
        let mut buf = hex::decode(hex_text).map_err(|_| CryptoError::BadHex)?;
        if buf.len() % 8 != 0 {
            return Err(CryptoError::BadLength);
        }
        for chunk in buf.chunks_exact_mut(8) {
            let mut block = Block::<Blowfish>::default();
            block.copy_from_slice(chunk);
            self.cipher.decrypt_block(&mut block);
            chunk.copy_from_slice(&block);
        }
        Ok(buf)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CryptoError {
    /// The key is not a valid Blowfish key length.
    BadKey,
    /// The input is not valid hex text.
    BadHex,
    /// The decoded input is not a whole number of 8-byte blocks.
    BadLength,
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values come from the C original: PianoEncryptString in
    // libpiano/crypt.c, built with libgcrypt (Blowfish ECB).

    #[test]
    fn encrypt_matches_c() {
        let inkey = BlowfishEcb::new("R=U!LH$O2B#").unwrap();
        assert_eq!(inkey.encrypt_hex("abc"), "3b21b83d54aabd05");
        assert_eq!(inkey.encrypt_hex("01234567"), "2404b900a8982b54");
        assert_eq!(
            inkey.encrypt_hex("hello pandora world"),
            "8a7d4e5203d673ab46ed2ad2c93cfde2aaf4d7425ff3249d"
        );

        let outkey = BlowfishEcb::new("6#26FRL$ZWD").unwrap();
        assert_eq!(
            outkey.encrypt_hex("partner auth token 1234567890"),
            "bd8d4ba52f40db19d9a82e57f74b26160ffe24d28fa29ea6c4547c00847832cb"
        );
        assert_eq!(outkey.encrypt_hex("x"), "4ab85ffcd2cbbe10");
        assert_eq!(outkey.encrypt_hex(""), "");
    }

    #[test]
    fn decrypt_matches_c() {
        let inkey = BlowfishEcb::new("R=U!LH$O2B#").unwrap();
        assert_eq!(
            inkey.decrypt_hex("3b21b83d54aabd05").unwrap(),
            b"abc\0\0\0\0\0"
        );
        assert_eq!(
            inkey.decrypt_hex("2404b900a8982b54").unwrap(),
            b"01234567"
        );
        assert_eq!(
            inkey.decrypt_hex("8a7d4e5203d673ab46ed2ad2c93cfde2aaf4d7425ff3249d")
                .unwrap(),
            b"hello pandora world\0\0\0\0\0"
        );
    }

    #[test]
    fn round_trip() {
        let cipher = BlowfishEcb::new("6#26FRL$ZWD").unwrap();
        for text in ["", "a", "12345678", "some longer text with spaces"] {
            let hex_text = cipher.encrypt_hex(text);
            let back = cipher.decrypt_hex(&hex_text).unwrap();
            assert!(back.starts_with(text.as_bytes()));
            assert!(back[text.len()..].iter().all(|&b| b == 0));
        }
    }

    #[test]
    fn bad_inputs() {
        let cipher = BlowfishEcb::new("6#26FRL$ZWD").unwrap();
        assert_eq!(cipher.decrypt_hex("zz"), Err(CryptoError::BadHex));
        assert_eq!(cipher.decrypt_hex("aabb"), Err(CryptoError::BadLength));
        assert_eq!(BlowfishEcb::new("key").err(), Some(CryptoError::BadKey));
    }
}
