use std::io::{Cursor, Read};

use aes::{Aes128, Aes192, Aes256};
use cbc::cipher::{block_padding::NoPadding, BlockModeDecrypt, KeyInit, KeyIvInit};
use cfb::CompoundFile;
use quick_xml::events::Event;
use quick_xml::Reader as XmlReader;
use sha1::{Digest as Sha1Digest, Sha1};
use sha2::{Sha256, Sha384, Sha512};
use zeroize::Zeroizing;

const OLE2_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const MAX_SPIN_COUNT: u32 = 2_000_000;
const MAX_SALT_SIZE: usize = 64;
const MAX_ENCRYPTION_INFO_BYTES: u64 = 1_048_576;
const MAX_ENCRYPTED_PACKAGE_BYTES: u64 = 512 * 1024 * 1024;
const SEGMENT_SIZE: usize = 4096;
const PASSWORD_KEY_ENCRYPTOR_URI: &str =
    "http://schemas.microsoft.com/office/2006/keyEncryptor/password";

const BLK_VERIFIER_HASH_INPUT: [u8; 8] = [0xFE, 0xA7, 0xD2, 0x76, 0x3B, 0x4B, 0x9E, 0x79];
const BLK_VERIFIER_HASH_VALUE: [u8; 8] = [0xD7, 0xAA, 0x0F, 0x6D, 0x30, 0x61, 0x34, 0x4E];
const BLK_ENCRYPTED_KEY_VALUE: [u8; 8] = [0x14, 0x6E, 0x0B, 0xE7, 0xAB, 0xAC, 0xD0, 0xD6];
const BLK_HMAC_KEY: [u8; 8] = [0x5F, 0xB2, 0xAD, 0x01, 0x0C, 0xB9, 0xE1, 0xF6];
const BLK_HMAC_VALUE: [u8; 8] = [0xA0, 0x67, 0x7F, 0x02, 0xB2, 0x2C, 0x84, 0x33];

pub enum DecryptOutcome {
    NotEncrypted,
    Decrypted(Vec<u8>),
}

#[derive(Clone, Copy)]
enum HashAlg {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl HashAlg {
    fn parse(name: &str) -> Result<Self, String> {
        match name.to_ascii_uppercase().as_str() {
            "SHA1" | "SHA-1" => Ok(Self::Sha1),
            "SHA256" | "SHA-256" => Ok(Self::Sha256),
            "SHA384" | "SHA-384" => Ok(Self::Sha384),
            "SHA512" | "SHA-512" => Ok(Self::Sha512),
            other => Err(format!("Unsupported encryption hash algorithm: {other:?}")),
        }
    }

    fn hash_pair(self, first: &[u8], second: &[u8]) -> Vec<u8> {
        match self {
            Self::Sha1 => {
                let mut h = Sha1::new();
                h.update(first);
                h.update(second);
                h.finalize().to_vec()
            }
            Self::Sha256 => {
                let mut h = Sha256::new();
                h.update(first);
                h.update(second);
                h.finalize().to_vec()
            }
            Self::Sha384 => {
                let mut h = Sha384::new();
                h.update(first);
                h.update(second);
                h.finalize().to_vec()
            }
            Self::Sha512 => {
                let mut h = Sha512::new();
                h.update(first);
                h.update(second);
                h.finalize().to_vec()
            }
        }
    }

    fn digest_len(self) -> usize {
        match self {
            Self::Sha1 => 20,
            Self::Sha256 => 32,
            Self::Sha384 => 48,
            Self::Sha512 => 64,
        }
    }

    fn block_len(self) -> usize {
        match self {
            Self::Sha1 | Self::Sha256 => 64,
            Self::Sha384 | Self::Sha512 => 128,
        }
    }

    fn hash_one(self, data: &[u8]) -> Vec<u8> {
        self.hash_pair(data, &[])
    }

    fn hmac(self, key: &[u8], msg: &[u8]) -> Vec<u8> {
        let blk = self.block_len();
        let mut key_block = Zeroizing::new(vec![0u8; blk]);
        if key.len() > blk {
            let hashed = Zeroizing::new(self.hash_one(key));
            key_block[..hashed.len()].copy_from_slice(&hashed);
        } else {
            key_block[..key.len()].copy_from_slice(key);
        }
        let mut ipad = Zeroizing::new(vec![0x36u8; blk]);
        let mut opad = Zeroizing::new(vec![0x5Cu8; blk]);
        for i in 0..blk {
            ipad[i] ^= key_block[i];
            opad[i] ^= key_block[i];
        }
        let inner = self.hash_pair(&ipad, msg);
        self.hash_pair(&opad, &inner)
    }
}

fn unescape_xml_attr(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let entity = &after[..semi];
            let decoded = match entity {
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "amp" => Some('&'),
                _ => {
                    if let Some(hex) = entity
                        .strip_prefix("#x")
                        .or_else(|| entity.strip_prefix("#X"))
                    {
                        u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                    } else if let Some(dec) = entity.strip_prefix('#') {
                        dec.parse::<u32>().ok().and_then(char::from_u32)
                    } else {
                        None
                    }
                }
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn pad_or_truncate(src: &[u8], target_len: usize, fill: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(target_len);
    if src.len() >= target_len {
        out.extend_from_slice(&src[..target_len]);
    } else {
        out.extend_from_slice(src);
        out.resize(target_len, fill);
    }
    out
}

pub(crate) fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = [0u8; 4];
    let mut count = 0usize;
    let mut pad = 0usize;
    let mut finished = false;

    for byte in input.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if finished {
            return Err("Invalid trailing data after base64 padding in EncryptionInfo".to_string());
        }
        if byte == b'=' {
            if count < 2 {
                return Err("Invalid base64 padding position in EncryptionInfo".to_string());
            }
            buf[count] = 0;
            count += 1;
            pad += 1;
        } else {
            if pad > 0 {
                return Err("Invalid base64 padding in EncryptionInfo".to_string());
            }
            let val = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return Err("Invalid base64 character in EncryptionInfo".to_string()),
            };
            buf[count] = val;
            count += 1;
        }
        if count == 4 {
            if pad > 2 {
                return Err("Invalid base64 padding length in EncryptionInfo".to_string());
            }
            if (pad == 2 && (buf[1] & 0x0F) != 0) || (pad == 1 && (buf[2] & 0x03) != 0) {
                return Err("Non-canonical base64 padding bits in EncryptionInfo".to_string());
            }
            let b0 = (buf[0] << 2) | (buf[1] >> 4);
            let b1 = (buf[1] << 4) | (buf[2] >> 2);
            let b2 = (buf[2] << 6) | buf[3];
            out.push(b0);
            if pad < 2 {
                out.push(b1);
            }
            if pad < 1 {
                out.push(b2);
            }
            if pad > 0 {
                finished = true;
            }
            count = 0;
            pad = 0;
        }
    }
    if count != 0 {
        return Err("Truncated base64 in EncryptionInfo".to_string());
    }
    Ok(out)
}

fn aes_cbc_decrypt_in_place(key: &[u8], iv: &[u8], data: &mut [u8]) -> Result<(), String> {
    if iv.len() != 16 {
        return Err(format!("Unsupported AES-CBC IV size: {}", iv.len()));
    }
    if !data.len().is_multiple_of(16) {
        return Err("Encrypted payload is not aligned to AES block size".to_string());
    }
    match key.len() {
        16 => {
            let dec = cbc::Decryptor::<Aes128>::new_from_slices(key, iv)
                .map_err(|e| format!("AES-128-CBC init error: {e}"))?;
            dec.decrypt_padded::<NoPadding>(data)
                .map_err(|e| format!("AES-128-CBC decrypt error: {e}"))?;
        }
        24 => {
            let dec = cbc::Decryptor::<Aes192>::new_from_slices(key, iv)
                .map_err(|e| format!("AES-192-CBC init error: {e}"))?;
            dec.decrypt_padded::<NoPadding>(data)
                .map_err(|e| format!("AES-192-CBC decrypt error: {e}"))?;
        }
        32 => {
            let dec = cbc::Decryptor::<Aes256>::new_from_slices(key, iv)
                .map_err(|e| format!("AES-256-CBC init error: {e}"))?;
            dec.decrypt_padded::<NoPadding>(data)
                .map_err(|e| format!("AES-256-CBC decrypt error: {e}"))?;
        }
        other => return Err(format!("Unsupported AES key size: {} bits", other * 8)),
    }
    Ok(())
}

fn aes_ecb_decrypt_in_place(key: &[u8], data: &mut [u8]) -> Result<(), String> {
    if !data.len().is_multiple_of(16) {
        return Err("Encrypted payload is not aligned to AES block size".to_string());
    }
    match key.len() {
        16 => {
            let dec = ecb::Decryptor::<Aes128>::new_from_slice(key)
                .map_err(|e| format!("AES-128-ECB init error: {e}"))?;
            dec.decrypt_padded::<NoPadding>(data)
                .map_err(|e| format!("AES-128-ECB decrypt error: {e}"))?;
        }
        24 => {
            let dec = ecb::Decryptor::<Aes192>::new_from_slice(key)
                .map_err(|e| format!("AES-192-ECB init error: {e}"))?;
            dec.decrypt_padded::<NoPadding>(data)
                .map_err(|e| format!("AES-192-ECB decrypt error: {e}"))?;
        }
        32 => {
            let dec = ecb::Decryptor::<Aes256>::new_from_slice(key)
                .map_err(|e| format!("AES-256-ECB init error: {e}"))?;
            dec.decrypt_padded::<NoPadding>(data)
                .map_err(|e| format!("AES-256-ECB decrypt error: {e}"))?;
        }
        other => return Err(format!("Unsupported AES key size: {} bits", other * 8)),
    }
    Ok(())
}

pub(crate) struct AgileParams {
    data_salt: Vec<u8>,
    data_block_size: usize,
    data_key_bits: usize,
    data_hash_size: usize,
    data_hash_alg: HashAlg,
    data_integrity: Option<(Vec<u8>, Vec<u8>)>,
    key_salt: Vec<u8>,
    key_block_size: usize,
    key_bits: usize,
    key_hash_size: usize,
    key_hash_alg: HashAlg,
    spin_count: u32,
    enc_verifier_input: Vec<u8>,
    enc_verifier_hash: Vec<u8>,
    enc_key_value: Vec<u8>,
}

pub(crate) fn parse_agile_xml(xml: &str) -> Result<AgileParams, String> {
    let mut reader = XmlReader::from_str(xml);
    let mut buf = Vec::new();

    let mut data_salt = None;
    let mut data_salt_size = None;
    let mut data_block_size = None;
    let mut data_key_bits = None;
    let mut data_hash_size = None;
    let mut data_hash_alg = None;
    let mut data_cipher_alg = None;
    let mut data_cipher_chaining = None;
    let mut captured_key_data = false;
    let mut captured_data_integrity = false;

    let mut hmac_key_enc = None;
    let mut hmac_val_enc = None;

    let mut key_salt = None;
    let mut key_salt_size = None;
    let mut key_block_size = None;
    let mut key_bits = None;
    let mut key_hash_size = None;
    let mut key_hash_alg = None;
    let mut key_cipher_alg = None;
    let mut key_cipher_chaining = None;
    let mut spin_count = None;
    let mut enc_verifier_input = None;
    let mut enc_verifier_hash = None;
    let mut enc_key_value = None;
    let mut key_encryptor_depth = 0usize;
    let mut password_encryptor_depth: Option<usize> = None;
    let mut captured_password_key = false;

    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(ref ev @ (Event::Start(ref e) | Event::Empty(ref e))) => {
                let is_start = matches!(ev, Event::Start(_));
                let tag_name = e.local_name();
                let tag = tag_name.as_ref();
                match tag {
                    "keyEncryptor" if is_start => {
                        key_encryptor_depth += 1;
                        let mut is_pw = false;
                        for attr_res in e.attributes() {
                            let attr = attr_res.map_err(|err| {
                                format!("Invalid EncryptionInfo XML attribute: {err}")
                            })?;
                            if attr.key.local_name().as_ref() == "uri" {
                                let uri = unescape_xml_attr(attr.value.as_ref());
                                is_pw = uri == PASSWORD_KEY_ENCRYPTOR_URI;
                            }
                        }
                        if is_pw && password_encryptor_depth.is_none() {
                            password_encryptor_depth = Some(key_encryptor_depth);
                        }
                    }
                    "keyData" => {
                        if captured_key_data {
                            return Err("Duplicate keyData element in EncryptionInfo".to_string());
                        }
                        captured_key_data = true;
                        for attr_res in e.attributes() {
                            let attr = attr_res.map_err(|err| {
                                format!("Invalid EncryptionInfo XML attribute: {err}")
                            })?;
                            let val = unescape_xml_attr(attr.value.as_ref());
                            match attr.key.local_name().as_ref() {
                                "saltValue" => data_salt = Some(decode_base64(&val)?),
                                "saltSize" => {
                                    data_salt_size = Some(
                                        val.parse::<usize>()
                                            .map_err(|_| "Invalid keyData saltSize")?,
                                    );
                                }
                                "blockSize" => {
                                    data_block_size = Some(
                                        val.parse::<usize>()
                                            .map_err(|_| "Invalid keyData blockSize")?,
                                    );
                                }
                                "keyBits" => {
                                    data_key_bits = Some(
                                        val.parse::<usize>()
                                            .map_err(|_| "Invalid keyData keyBits")?,
                                    );
                                }
                                "hashSize" => {
                                    data_hash_size = Some(
                                        val.parse::<usize>()
                                            .map_err(|_| "Invalid keyData hashSize")?,
                                    );
                                }
                                "hashAlgorithm" => data_hash_alg = Some(HashAlg::parse(&val)?),
                                "cipherAlgorithm" => data_cipher_alg = Some(val),
                                "cipherChaining" => data_cipher_chaining = Some(val),
                                _ => {}
                            }
                        }
                    }
                    "dataIntegrity" => {
                        if captured_data_integrity {
                            return Err(
                                "Duplicate dataIntegrity element in EncryptionInfo".to_string()
                            );
                        }
                        captured_data_integrity = true;
                        for attr_res in e.attributes() {
                            let attr = attr_res.map_err(|err| {
                                format!("Invalid EncryptionInfo XML attribute: {err}")
                            })?;
                            let val = unescape_xml_attr(attr.value.as_ref());
                            match attr.key.local_name().as_ref() {
                                "encryptedHmacKey" => hmac_key_enc = Some(decode_base64(&val)?),
                                "encryptedHmacValue" => hmac_val_enc = Some(decode_base64(&val)?),
                                _ => {}
                            }
                        }
                    }
                    "encryptedKey"
                        if password_encryptor_depth.is_some() && !captured_password_key =>
                    {
                        captured_password_key = true;
                        for attr_res in e.attributes() {
                            let attr = attr_res.map_err(|err| {
                                format!("Invalid EncryptionInfo XML attribute: {err}")
                            })?;
                            let val = unescape_xml_attr(attr.value.as_ref());
                            match attr.key.local_name().as_ref() {
                                "saltValue" => key_salt = Some(decode_base64(&val)?),
                                "saltSize" => {
                                    key_salt_size = Some(
                                        val.parse::<usize>()
                                            .map_err(|_| "Invalid encryptedKey saltSize")?,
                                    );
                                }
                                "blockSize" => {
                                    key_block_size = Some(
                                        val.parse::<usize>()
                                            .map_err(|_| "Invalid encryptedKey blockSize")?,
                                    );
                                }
                                "keyBits" => {
                                    key_bits = Some(
                                        val.parse::<usize>()
                                            .map_err(|_| "Invalid encryptedKey keyBits")?,
                                    );
                                }
                                "hashSize" => {
                                    key_hash_size = Some(
                                        val.parse::<usize>()
                                            .map_err(|_| "Invalid encryptedKey hashSize")?,
                                    );
                                }
                                "hashAlgorithm" => key_hash_alg = Some(HashAlg::parse(&val)?),
                                "spinCount" => {
                                    spin_count = Some(
                                        val.parse::<u32>()
                                            .map_err(|_| "Invalid encryptedKey spinCount")?,
                                    );
                                }
                                "encryptedVerifierHashInput" => {
                                    enc_verifier_input = Some(decode_base64(&val)?);
                                }
                                "encryptedVerifierHashValue" => {
                                    enc_verifier_hash = Some(decode_base64(&val)?);
                                }
                                "encryptedKeyValue" => {
                                    enc_key_value = Some(decode_base64(&val)?);
                                }
                                "cipherAlgorithm" => key_cipher_alg = Some(val),
                                "cipherChaining" => key_cipher_chaining = Some(val),
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                if e.local_name().as_ref() == "keyEncryptor" {
                    if password_encryptor_depth == Some(key_encryptor_depth) {
                        password_encryptor_depth = None;
                    }
                    key_encryptor_depth = key_encryptor_depth.saturating_sub(1);
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("Invalid EncryptionInfo XML: {e}")),
            _ => {}
        }
    }

    match data_cipher_alg.as_deref() {
        Some("AES") => {}
        Some(other) => return Err(format!("Unsupported cipherAlgorithm: {other:?}")),
        None => return Err("Missing keyData cipherAlgorithm".to_string()),
    }
    match data_cipher_chaining.as_deref() {
        Some("ChainingModeCBC") => {}
        Some(other) => return Err(format!("Unsupported cipherChaining: {other:?}")),
        None => return Err("Missing keyData cipherChaining".to_string()),
    }
    match key_cipher_alg.as_deref() {
        Some("AES") => {}
        Some(other) => return Err(format!("Unsupported cipherAlgorithm: {other:?}")),
        None => return Err("Missing encryptedKey cipherAlgorithm".to_string()),
    }
    match key_cipher_chaining.as_deref() {
        Some("ChainingModeCBC") => {}
        Some(other) => return Err(format!("Unsupported cipherChaining: {other:?}")),
        None => return Err("Missing encryptedKey cipherChaining".to_string()),
    }

    let spin = spin_count.ok_or_else(|| "Missing spinCount in EncryptionInfo".to_string())?;
    if spin > MAX_SPIN_COUNT {
        return Err(format!(
            "Encryption spinCount ({spin}) exceeds safety limit"
        ));
    }
    let resolved_data_block_size =
        data_block_size.ok_or_else(|| "Missing keyData blockSize".to_string())?;
    if resolved_data_block_size != 16 {
        return Err(format!(
            "Unsupported keyData blockSize: {resolved_data_block_size}"
        ));
    }
    let resolved_key_block_size =
        key_block_size.ok_or_else(|| "Missing encryptedKey blockSize".to_string())?;
    if resolved_key_block_size != 16 {
        return Err(format!(
            "Unsupported encryptedKey blockSize: {resolved_key_block_size}"
        ));
    }
    let resolved_data_key_bits =
        data_key_bits.ok_or_else(|| "Missing keyData keyBits".to_string())?;
    let resolved_key_bits = key_bits.ok_or_else(|| "Missing encryptedKey keyBits".to_string())?;
    if !matches!(resolved_data_key_bits, 128 | 192 | 256) {
        return Err(format!(
            "Unsupported keyData keyBits: {resolved_data_key_bits}"
        ));
    }
    if !matches!(resolved_key_bits, 128 | 192 | 256) {
        return Err(format!(
            "Unsupported encryptedKey keyBits: {resolved_key_bits}"
        ));
    }

    let resolved_data_hash_alg =
        data_hash_alg.ok_or_else(|| "Missing keyData hashAlgorithm".to_string())?;
    let resolved_key_hash_alg =
        key_hash_alg.ok_or_else(|| "Missing encryptedKey hashAlgorithm".to_string())?;
    let resolved_key_hash_size =
        key_hash_size.ok_or_else(|| "Missing encryptedKey hashSize".to_string())?;
    if resolved_key_hash_size != resolved_key_hash_alg.digest_len() {
        return Err(format!(
            "encryptedKey hashSize ({resolved_key_hash_size}) does not match hashAlgorithm digest length"
        ));
    }
    let resolved_data_hash_size =
        data_hash_size.unwrap_or_else(|| resolved_data_hash_alg.digest_len());
    if resolved_data_hash_size != resolved_data_hash_alg.digest_len() {
        return Err(format!(
            "keyData hashSize ({resolved_data_hash_size}) does not match hashAlgorithm digest length"
        ));
    }

    let resolved_data_salt = data_salt.ok_or_else(|| "Missing keyData saltValue".to_string())?;
    if resolved_data_salt.is_empty() || resolved_data_salt.len() > MAX_SALT_SIZE {
        return Err("Invalid keyData saltValue length".to_string());
    }
    if let Some(ss) = data_salt_size {
        if ss == 0 || ss > MAX_SALT_SIZE || ss != resolved_data_salt.len() {
            return Err("keyData saltSize does not match saltValue length".to_string());
        }
    }

    let resolved_key_salt = key_salt.ok_or_else(|| "Missing encryptedKey saltValue".to_string())?;
    if resolved_key_salt.is_empty() || resolved_key_salt.len() > MAX_SALT_SIZE {
        return Err("Invalid encryptedKey saltValue length".to_string());
    }
    if let Some(ss) = key_salt_size {
        if ss == 0 || ss > MAX_SALT_SIZE || ss != resolved_key_salt.len() {
            return Err("encryptedKey saltSize does not match saltValue length".to_string());
        }
    }

    let resolved_enc_verifier_input =
        enc_verifier_input.ok_or_else(|| "Missing encryptedVerifierHashInput".to_string())?;
    let resolved_enc_verifier_hash =
        enc_verifier_hash.ok_or_else(|| "Missing encryptedVerifierHashValue".to_string())?;
    let resolved_enc_key_value =
        enc_key_value.ok_or_else(|| "Missing encryptedKeyValue".to_string())?;
    if resolved_enc_verifier_input.is_empty()
        || resolved_enc_verifier_hash.is_empty()
        || resolved_enc_key_value.is_empty()
    {
        return Err("Encrypted verifier or key value cannot be empty".to_string());
    }

    let data_integrity = match (hmac_key_enc, hmac_val_enc) {
        (Some(k), Some(v)) => {
            if k.is_empty() || v.is_empty() {
                return Err("Invalid empty dataIntegrity HMAC fields".to_string());
            }
            Some((k, v))
        }
        (None, None) => None,
        _ => return Err("Incomplete dataIntegrity element in EncryptionInfo".to_string()),
    };

    Ok(AgileParams {
        data_salt: resolved_data_salt,
        data_block_size: resolved_data_block_size,
        data_key_bits: resolved_data_key_bits,
        data_hash_size: resolved_data_hash_size,
        data_hash_alg: resolved_data_hash_alg,
        data_integrity,
        key_salt: resolved_key_salt,
        key_block_size: resolved_key_block_size,
        key_bits: resolved_key_bits,
        key_hash_size: resolved_key_hash_size,
        key_hash_alg: resolved_key_hash_alg,
        spin_count: spin,
        enc_verifier_input: resolved_enc_verifier_input,
        enc_verifier_hash: resolved_enc_verifier_hash,
        enc_key_value: resolved_enc_key_value,
    })
}

fn password_to_utf16le(password: &str) -> Zeroizing<Vec<u8>> {
    let mut out = Vec::with_capacity(password.len() * 2);
    for unit in password.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    Zeroizing::new(out)
}

fn derive_agile_secret_key(
    params: &AgileParams,
    password: &str,
) -> Result<Zeroizing<Vec<u8>>, String> {
    let pw_bytes = password_to_utf16le(password);
    let mut h = Zeroizing::new(params.key_hash_alg.hash_pair(&params.key_salt, &pw_bytes));
    drop(pw_bytes);

    for iter in 0..params.spin_count {
        h = Zeroizing::new(params.key_hash_alg.hash_pair(&iter.to_le_bytes(), &h));
    }

    let key_len = params.key_bits / 8;
    let iv = pad_or_truncate(&params.key_salt, params.key_block_size, 0x36);

    let k_input = Zeroizing::new(pad_or_truncate(
        &params.key_hash_alg.hash_pair(&h, &BLK_VERIFIER_HASH_INPUT),
        key_len,
        0x36,
    ));
    let mut verifier_input = Zeroizing::new(params.enc_verifier_input.clone());
    aes_cbc_decrypt_in_place(&k_input, &iv, &mut verifier_input)?;
    drop(k_input);
    if verifier_input.len() < params.key_salt.len() {
        return Err("Invalid encryptedVerifierHashInput length".to_string());
    }
    verifier_input.truncate(params.key_salt.len());

    let k_hash = Zeroizing::new(pad_or_truncate(
        &params.key_hash_alg.hash_pair(&h, &BLK_VERIFIER_HASH_VALUE),
        key_len,
        0x36,
    ));
    let mut expected_hash = Zeroizing::new(params.enc_verifier_hash.clone());
    aes_cbc_decrypt_in_place(&k_hash, &iv, &mut expected_hash)?;
    drop(k_hash);
    if expected_hash.len() < params.key_hash_size {
        return Err("Invalid encryptedVerifierHashValue length".to_string());
    }
    expected_hash.truncate(params.key_hash_size);

    let actual_hash = Zeroizing::new(params.key_hash_alg.hash_one(&verifier_input));
    drop(verifier_input);
    if !ct_eq(&actual_hash, &expected_hash) {
        return Err("Invalid password for encrypted workbook".to_string());
    }

    let k_wrap = Zeroizing::new(pad_or_truncate(
        &params.key_hash_alg.hash_pair(&h, &BLK_ENCRYPTED_KEY_VALUE),
        key_len,
        0x36,
    ));
    drop(h);
    let mut secret_key = Zeroizing::new(params.enc_key_value.clone());
    aes_cbc_decrypt_in_place(&k_wrap, &iv, &mut secret_key)?;
    drop(k_wrap);
    let data_key_len = params.data_key_bits / 8;
    if secret_key.len() < data_key_len {
        return Err("Invalid encryptedKeyValue length".to_string());
    }
    secret_key.truncate(data_key_len);
    Ok(secret_key)
}

fn decrypt_agile_package(
    params: &AgileParams,
    secret_key: &[u8],
    mut pkg_bytes: Vec<u8>,
) -> Result<Vec<u8>, String> {
    if pkg_bytes.len() < 8 {
        return Err("Truncated EncryptedPackage stream".to_string());
    }

    if let Some((ref enc_hmac_key, ref enc_hmac_val)) = params.data_integrity {
        let hmac_key_hash = Zeroizing::new(
            params
                .data_hash_alg
                .hash_pair(&params.data_salt, &BLK_HMAC_KEY),
        );
        let hmac_key_iv = Zeroizing::new(pad_or_truncate(
            &hmac_key_hash,
            params.data_block_size,
            0x36,
        ));
        let mut hmac_key = Zeroizing::new(enc_hmac_key.clone());
        aes_cbc_decrypt_in_place(secret_key, &hmac_key_iv, &mut hmac_key)?;
        if hmac_key.len() < params.data_hash_size {
            return Err("Invalid encryptedHmacKey length".to_string());
        }
        hmac_key.truncate(params.data_hash_size);

        let hmac_val_hash = Zeroizing::new(
            params
                .data_hash_alg
                .hash_pair(&params.data_salt, &BLK_HMAC_VALUE),
        );
        let hmac_val_iv = Zeroizing::new(pad_or_truncate(
            &hmac_val_hash,
            params.data_block_size,
            0x36,
        ));
        let mut expected_hmac = Zeroizing::new(enc_hmac_val.clone());
        aes_cbc_decrypt_in_place(secret_key, &hmac_val_iv, &mut expected_hmac)?;
        if expected_hmac.len() < params.data_hash_size {
            return Err("Invalid encryptedHmacValue length".to_string());
        }
        expected_hmac.truncate(params.data_hash_size);

        let actual_hmac = Zeroizing::new(params.data_hash_alg.hmac(&hmac_key, &pkg_bytes));
        if !ct_eq(&actual_hmac, &expected_hmac) {
            return Err("EncryptedPackage HMAC integrity verification failed".to_string());
        }
    }

    let orig_size_u64 = u64::from_le_bytes(
        pkg_bytes[..8]
            .try_into()
            .map_err(|_| "Truncated EncryptedPackage size header")?,
    );
    let orig_size = usize::try_from(orig_size_u64)
        .map_err(|_| "EncryptedPackage exceeds addressable size".to_string())?;
    let padded_len = orig_size
        .checked_next_multiple_of(16)
        .ok_or_else(|| "EncryptedPackage exceeds addressable size".to_string())?;
    if padded_len > pkg_bytes.len() - 8 {
        return Err("EncryptedPackage size header exceeds available payload".to_string());
    }

    pkg_bytes.copy_within(8..8 + padded_len, 0);
    pkg_bytes.truncate(padded_len);

    for (seg_idx, chunk) in pkg_bytes.chunks_mut(SEGMENT_SIZE).enumerate() {
        let seg_u32 = u32::try_from(seg_idx)
            .map_err(|_| "EncryptedPackage exceeds maximum segment count".to_string())?;
        let seg_hash = Zeroizing::new(
            params
                .data_hash_alg
                .hash_pair(&params.data_salt, &seg_u32.to_le_bytes()),
        );
        let seg_iv = Zeroizing::new(pad_or_truncate(&seg_hash, params.data_block_size, 0x36));
        aes_cbc_decrypt_in_place(secret_key, &seg_iv, chunk)?;
    }
    pkg_bytes.truncate(orig_size);
    Ok(pkg_bytes)
}

fn read_le_u32(slice: &[u8], offset: usize) -> Result<u32, String> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| "Truncated Standard EncryptionInfo stream".to_string())?;
    let bytes: [u8; 4] = slice
        .get(offset..end)
        .ok_or_else(|| "Truncated Standard EncryptionInfo stream".to_string())?
        .try_into()
        .map_err(|_| "Truncated Standard EncryptionInfo stream".to_string())?;
    Ok(u32::from_le_bytes(bytes))
}

fn derive_standard_secret_key(
    info_bytes: &[u8],
    password: &str,
) -> Result<Zeroizing<Vec<u8>>, String> {
    let info_flags = read_le_u32(info_bytes, 4)?;
    if (info_flags & 0x0000_0010) != 0 {
        return Err("External Standard encryption providers are not supported".to_string());
    }
    if (info_flags & 0x0000_0024) != 0x0000_0024 {
        return Err("Unsupported Standard encryption cipher (requires CryptoAPI AES)".to_string());
    }

    let header_size = read_le_u32(info_bytes, 8)? as usize;
    if header_size < 32 {
        return Err(format!(
            "Invalid Standard EncryptionHeader size: {header_size}"
        ));
    }
    let header_start = 12usize;
    let verifier_start = header_start
        .checked_add(header_size)
        .ok_or_else(|| "Invalid Standard EncryptionHeader size".to_string())?;
    let verifier_end = verifier_start
        .checked_add(72)
        .ok_or_else(|| "Invalid Standard EncryptionVerifier offset".to_string())?;
    if info_bytes.len() < verifier_end {
        return Err("Truncated Standard EncryptionVerifier".to_string());
    }

    let header_flags = read_le_u32(info_bytes, header_start)?;
    if (header_flags & 0x0000_0010) != 0 || (header_flags & 0x0000_0024) != 0x0000_0024 {
        return Err("Unsupported Standard EncryptionHeader flags".to_string());
    }

    let alg_id = read_le_u32(info_bytes, header_start + 8)?;
    let alg_id_hash = read_le_u32(info_bytes, header_start + 12)?;
    let raw_key_bits = read_le_u32(info_bytes, header_start + 16)?;
    let expected_bits_for_alg: Option<u32> = match alg_id {
        0x0000_0000 => None,
        0x0000_660E => Some(128),
        0x0000_660F => Some(192),
        0x0000_6610 => Some(256),
        other => {
            return Err(format!(
                "Unsupported Standard encryption algorithm: 0x{other:08X}"
            ));
        }
    };
    if !matches!(alg_id_hash, 0x0000_0000 | 0x0000_8004) {
        return Err(format!(
            "Unsupported Standard hash algorithm: 0x{alg_id_hash:08X}"
        ));
    }
    let key_bits = match (expected_bits_for_alg, raw_key_bits) {
        (Some(exp), raw) if raw > 0 && raw != exp => {
            return Err(format!(
                "Standard encryption AlgID (0x{alg_id:08X}) conflicts with KeySize ({raw})"
            ));
        }
        (Some(exp), _) => exp,
        (None, 0) => 128,
        (None, raw) => raw,
    };
    if !matches!(key_bits, 128 | 192 | 256) {
        return Err(format!(
            "Unsupported Standard AES key size: {key_bits} bits"
        ));
    }
    let key_len = (key_bits / 8) as usize;

    let salt_size = read_le_u32(info_bytes, verifier_start)? as usize;
    if salt_size != 16 {
        return Err(format!("Unsupported Standard salt size: {salt_size}"));
    }
    let salt = &info_bytes[verifier_start + 4..verifier_start + 20];
    let enc_verifier = &info_bytes[verifier_start + 20..verifier_start + 36];
    let verifier_hash_size = read_le_u32(info_bytes, verifier_start + 36)? as usize;
    if verifier_hash_size != 20 {
        return Err(format!(
            "Unsupported Standard verifier hash size: {verifier_hash_size}"
        ));
    }
    let enc_verifier_hash = &info_bytes[verifier_start + 40..verifier_start + 72];

    let pw_bytes = password_to_utf16le(password);
    let mut h = Zeroizing::new(HashAlg::Sha1.hash_pair(salt, &pw_bytes));
    drop(pw_bytes);
    for iter in 0u32..50_000 {
        h = Zeroizing::new(HashAlg::Sha1.hash_pair(&iter.to_le_bytes(), &h));
    }
    let h_final = Zeroizing::new(HashAlg::Sha1.hash_pair(&h, &0u32.to_le_bytes()));
    drop(h);

    let mut buf1 = Zeroizing::new([0x36u8; 64]);
    let mut buf2 = Zeroizing::new([0x5Cu8; 64]);
    for (idx, &byte) in h_final.iter().take(64).enumerate() {
        buf1[idx] ^= byte;
        buf2[idx] ^= byte;
    }
    let x1 = Zeroizing::new(HashAlg::Sha1.hash_one(&buf1[..]));
    let x2 = Zeroizing::new(HashAlg::Sha1.hash_one(&buf2[..]));
    drop(buf1);
    drop(buf2);

    let mut derived = Zeroizing::new(Vec::with_capacity(x1.len() + x2.len()));
    derived.extend_from_slice(&x1);
    derived.extend_from_slice(&x2);
    let secret_key = Zeroizing::new(derived[..key_len].to_vec());
    drop(derived);

    let mut verifier = Zeroizing::new(enc_verifier.to_vec());
    aes_ecb_decrypt_in_place(&secret_key, &mut verifier)?;
    let mut expected_hash = Zeroizing::new(enc_verifier_hash.to_vec());
    aes_ecb_decrypt_in_place(&secret_key, &mut expected_hash)?;
    expected_hash.truncate(verifier_hash_size);

    let actual_hash = Zeroizing::new(HashAlg::Sha1.hash_one(&verifier));
    if !ct_eq(&actual_hash, &expected_hash) {
        return Err("Invalid password for encrypted workbook".to_string());
    }

    Ok(secret_key)
}

fn decrypt_standard_package(secret_key: &[u8], mut pkg_bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    if pkg_bytes.len() < 8 {
        return Err("Truncated EncryptedPackage stream".to_string());
    }
    let orig_size_u64 = u64::from_le_bytes(
        pkg_bytes[..8]
            .try_into()
            .map_err(|_| "Truncated EncryptedPackage size header")?,
    );
    let orig_size = usize::try_from(orig_size_u64)
        .map_err(|_| "EncryptedPackage exceeds addressable size".to_string())?;
    let padded_len = orig_size
        .checked_next_multiple_of(16)
        .ok_or_else(|| "EncryptedPackage exceeds addressable size".to_string())?;
    if padded_len > pkg_bytes.len() - 8 {
        return Err("EncryptedPackage size header exceeds available payload".to_string());
    }

    pkg_bytes.copy_within(8..8 + padded_len, 0);
    pkg_bytes.truncate(padded_len);
    aes_ecb_decrypt_in_place(secret_key, &mut pkg_bytes)?;
    pkg_bytes.truncate(orig_size);
    Ok(pkg_bytes)
}

fn read_encrypted_package_limited<R: Read + std::io::Seek>(
    comp: &mut CompoundFile<R>,
) -> Result<Vec<u8>, String> {
    let mut pkg_bytes = Vec::new();
    comp.open_stream("EncryptedPackage")
        .map_err(|e| format!("Failed reading EncryptedPackage stream: {e}"))?
        .take(MAX_ENCRYPTED_PACKAGE_BYTES + 1)
        .read_to_end(&mut pkg_bytes)
        .map_err(|e| format!("Failed reading EncryptedPackage stream: {e}"))?;
    if pkg_bytes.len() as u64 > MAX_ENCRYPTED_PACKAGE_BYTES {
        return Err("EncryptedPackage stream exceeds safety size limit".to_string());
    }
    Ok(pkg_bytes)
}

/// Inspects `data` for an ECMA-376 MS-OFFCRYPTO encrypted OLE2 wrapper (`EncryptionInfo` +
/// `EncryptedPackage`). Returns `NotEncrypted` for plain workbooks (including standard `.xls`),
/// `Decrypted(bytes)` when `password` is valid, or an error if encrypted without a valid password.
pub fn maybe_decrypt(data: &[u8], password: Option<&str>) -> Result<DecryptOutcome, String> {
    if !data.starts_with(&OLE2_MAGIC) {
        return Ok(DecryptOutcome::NotEncrypted);
    }

    let Ok(mut comp) = CompoundFile::open(Cursor::new(data)) else {
        return Ok(DecryptOutcome::NotEncrypted);
    };
    if !comp.is_stream("EncryptionInfo") || !comp.is_stream("EncryptedPackage") {
        return Ok(DecryptOutcome::NotEncrypted);
    }

    let Some(pw) = password else {
        return Err("Workbook is password-protected; pass password: to open it".to_string());
    };

    let mut info_bytes = Vec::new();
    comp.open_stream("EncryptionInfo")
        .map_err(|e| format!("Failed reading EncryptionInfo stream: {e}"))?
        .take(MAX_ENCRYPTION_INFO_BYTES + 1)
        .read_to_end(&mut info_bytes)
        .map_err(|e| format!("Failed reading EncryptionInfo stream: {e}"))?;
    if info_bytes.len() as u64 > MAX_ENCRYPTION_INFO_BYTES {
        return Err("EncryptionInfo stream exceeds safety size limit".to_string());
    }

    if info_bytes.len() < 8 {
        return Err("Truncated EncryptionInfo header".to_string());
    }
    let version_major = u16::from_le_bytes([info_bytes[0], info_bytes[1]]);
    let version_minor = u16::from_le_bytes([info_bytes[2], info_bytes[3]]);

    let decrypted = match (version_major, version_minor) {
        (4, 4) => {
            let mut raw_xml = &info_bytes[8..];
            while raw_xml.last() == Some(&0) {
                raw_xml = &raw_xml[..raw_xml.len() - 1];
            }
            let xml = std::str::from_utf8(raw_xml)
                .map_err(|_| "EncryptionInfo XML is not valid UTF-8".to_string())?
                .trim_start_matches('\u{FEFF}');
            let params = parse_agile_xml(xml)?;
            let secret_key = derive_agile_secret_key(&params, pw)?;
            let pkg_bytes = read_encrypted_package_limited(&mut comp)?;
            decrypt_agile_package(&params, &secret_key, pkg_bytes)?
        }
        (2..=4, 2) => {
            let secret_key = derive_standard_secret_key(&info_bytes, pw)?;
            let pkg_bytes = read_encrypted_package_limited(&mut comp)?;
            decrypt_standard_package(&secret_key, pkg_bytes)?
        }
        _ => {
            return Err(format!(
                "Unsupported MS-OFFCRYPTO version {version_major}.{version_minor}"
            ));
        }
    };

    Ok(DecryptOutcome::Decrypted(decrypted))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use aes::Aes128;
    use cbc::cipher::{block_padding::NoPadding, BlockModeEncrypt, KeyInit};

    use super::*;

    fn build_standard_cfb(plaintext: &[u8], password: &str) -> Vec<u8> {
        let salt: [u8; 16] = [
            0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE,
            0xFF, 0x01,
        ];
        let verifier_plain: [u8; 16] = *b"0123456789ABCDEF";
        let pw_bytes = password_to_utf16le(password);
        let mut h = HashAlg::Sha1.hash_pair(&salt, &pw_bytes);
        for iter in 0u32..50_000 {
            h = HashAlg::Sha1.hash_pair(&iter.to_le_bytes(), &h);
        }
        let h_final = HashAlg::Sha1.hash_pair(&h, &0u32.to_le_bytes());
        let mut buf1 = [0x36u8; 64];
        let mut buf2 = [0x5Cu8; 64];
        for (idx, &byte) in h_final.iter().take(64).enumerate() {
            buf1[idx] ^= byte;
            buf2[idx] ^= byte;
        }
        let x1 = HashAlg::Sha1.hash_one(&buf1);
        let x2 = HashAlg::Sha1.hash_one(&buf2);
        let mut derived = Vec::new();
        derived.extend_from_slice(&x1);
        derived.extend_from_slice(&x2);
        let key = &derived[..16];

        let mut enc_verifier = verifier_plain.to_vec();
        let enc = ecb::Encryptor::<Aes128>::new_from_slice(key).ok();
        if let Some(e) = enc {
            let _ = e.encrypt_padded::<NoPadding>(&mut enc_verifier, 16);
        }

        let mut verifier_hash = HashAlg::Sha1.hash_one(&verifier_plain);
        verifier_hash.resize(32, 0);
        if let Ok(e) = ecb::Encryptor::<Aes128>::new_from_slice(key) {
            let _ = e.encrypt_padded::<NoPadding>(&mut verifier_hash, 32);
        }

        let mut info = Vec::new();
        info.extend_from_slice(&3u16.to_le_bytes());
        info.extend_from_slice(&2u16.to_le_bytes());
        info.extend_from_slice(&0x0000_0024u32.to_le_bytes());
        info.extend_from_slice(&32u32.to_le_bytes());
        info.extend_from_slice(&0x0000_0024u32.to_le_bytes());
        info.extend_from_slice(&0u32.to_le_bytes());
        info.extend_from_slice(&0x0000_660Eu32.to_le_bytes());
        info.extend_from_slice(&0x0000_8004u32.to_le_bytes());
        info.extend_from_slice(&128u32.to_le_bytes());
        info.extend_from_slice(&24u32.to_le_bytes());
        info.extend_from_slice(&0u32.to_le_bytes());
        info.extend_from_slice(&0u32.to_le_bytes());
        info.extend_from_slice(&16u32.to_le_bytes());
        info.extend_from_slice(&salt);
        info.extend_from_slice(&enc_verifier);
        info.extend_from_slice(&20u32.to_le_bytes());
        info.extend_from_slice(&verifier_hash);

        let padded_len = plaintext.len().div_ceil(16) * 16;
        let mut enc_payload = vec![0u8; padded_len];
        enc_payload[..plaintext.len()].copy_from_slice(plaintext);
        if let Ok(e) = ecb::Encryptor::<Aes128>::new_from_slice(key) {
            let _ = e.encrypt_padded::<NoPadding>(&mut enc_payload, padded_len);
        }

        let mut pkg = Vec::with_capacity(8 + enc_payload.len());
        pkg.extend_from_slice(&(plaintext.len() as u64).to_le_bytes());
        pkg.extend_from_slice(&enc_payload);

        let cursor = Cursor::new(Vec::new());
        if let Ok(mut comp) = CompoundFile::create(cursor) {
            if let Ok(mut s) = comp.create_stream("EncryptionInfo") {
                let _ = s.write_all(&info);
            }
            if let Ok(mut s) = comp.create_stream("EncryptedPackage") {
                let _ = s.write_all(&pkg);
            }
            return comp.into_inner().into_inner();
        }
        Vec::new()
    }

    #[test]
    fn decrypts_standard_aes128_ecb_workbook_and_rejects_wrong_password() {
        let payload = b"PK\x03\x04standard-encrypted-test-payload-1234567890";
        let cfb_bytes = build_standard_cfb(payload, "std-secret-pw");

        match maybe_decrypt(&cfb_bytes, Some("std-secret-pw")) {
            Ok(DecryptOutcome::Decrypted(plain)) => assert_eq!(plain, payload),
            other => assert!(
                matches!(other, Ok(DecryptOutcome::Decrypted(_))),
                "expected Decrypted outcome"
            ),
        }

        let err = maybe_decrypt(&cfb_bytes, Some("wrong-pw"));
        assert!(err.is_err());

        let missing = maybe_decrypt(&cfb_bytes, None);
        assert!(missing.is_err());
    }

    #[test]
    fn decode_base64_rejects_non_canonical_and_malformed_padding() {
        assert_eq!(decode_base64("AQID"), Ok(vec![1, 2, 3]));
        assert_eq!(decode_base64("YQ=="), Ok(b"a".to_vec()));
        assert_eq!(decode_base64("YWI="), Ok(b"ab".to_vec()));
        assert!(decode_base64("YR==").is_err());
        assert!(decode_base64("YWJ=").is_err());
        assert!(decode_base64("Y=AA").is_err());
        assert!(decode_base64("A===").is_err());
    }

    #[test]
    fn parse_agile_xml_rejects_huge_block_size_and_unsupported_cipher() {
        let huge_block = r#"<encryption xmlns="http://schemas.microsoft.com/office/2006/encryption" xmlns:p="http://schemas.microsoft.com/office/2006/keyEncryptor/password">
            <keyData saltSize="16" blockSize="1000000000000" keyBits="128" hashSize="20" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA1" saltValue="AAAAAAAAAAAAAAAAAAAAAA=="/>
            <keyEncryptors><keyEncryptor uri="http://schemas.microsoft.com/office/2006/keyEncryptor/password"><p:encryptedKey spinCount="10" saltSize="16" blockSize="16" keyBits="128" hashSize="20" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA1" saltValue="AAAAAAAAAAAAAAAAAAAAAA==" encryptedVerifierHashInput="AAAAAAAAAAAAAAAAAAAAAA==" encryptedVerifierHashValue="AAAAAAAAAAAAAAAAAAAAAAAAAAA=" encryptedKeyValue="AAAAAAAAAAAAAAAAAAAAAA=="/></keyEncryptor></keyEncryptors>
        </encryption>"#;
        assert!(parse_agile_xml(huge_block).is_err());

        let bad_cipher = huge_block
            .replace("blockSize=\"1000000000000\"", "blockSize=\"16\"")
            .replace("cipherAlgorithm=\"AES\"", "cipherAlgorithm=\"RC2\"");
        assert!(parse_agile_xml(&bad_cipher).is_err());

        let dup_keydata = r#"<encryption xmlns="http://schemas.microsoft.com/office/2006/encryption" xmlns:p="http://schemas.microsoft.com/office/2006/keyEncryptor/password">
            <keyData saltSize="16" blockSize="16" keyBits="128" hashSize="20" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA1" saltValue="AAAAAAAAAAAAAAAAAAAAAA=="/>
            <keyData saltSize="16" blockSize="16" keyBits="128" hashSize="20" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA1" saltValue="AAAAAAAAAAAAAAAAAAAAAA=="/>
            <keyEncryptors><keyEncryptor uri="http://schemas.microsoft.com/office/2006/keyEncryptor/password"><p:encryptedKey spinCount="10" saltSize="16" blockSize="16" keyBits="128" hashSize="20" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA1" saltValue="AAAAAAAAAAAAAAAAAAAAAA==" encryptedVerifierHashInput="AAAAAAAAAAAAAAAAAAAAAA==" encryptedVerifierHashValue="AAAAAAAAAAAAAAAAAAAAAAAAAAA=" encryptedKeyValue="AAAAAAAAAAAAAAAAAAAAAA=="/></keyEncryptor></keyEncryptors>
        </encryption>"#;
        assert!(parse_agile_xml(dup_keydata).is_err());
    }

    fn encode_base64(input: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        let mut i = 0;
        while i < input.len() {
            let b0 = input[i];
            let b1 = if i + 1 < input.len() { input[i + 1] } else { 0 };
            let b2 = if i + 2 < input.len() { input[i + 2] } else { 0 };
            let triple = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
            out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
            out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
            if i + 1 < input.len() {
                out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
            } else {
                out.push('=');
            }
            if i + 2 < input.len() {
                out.push(TABLE[(triple & 0x3F) as usize] as char);
            } else {
                out.push('=');
            }
            i += 3;
        }
        out
    }

    fn aes128_cbc_encrypt_raw(key: &[u8], iv: &[u8], plain: &[u8]) -> Vec<u8> {
        let mut buf = plain.to_vec();
        if let Ok(enc) = cbc::Encryptor::<Aes128>::new_from_slices(key, iv) {
            let _ = enc.encrypt_padded::<NoPadding>(&mut buf, plain.len());
        }
        buf
    }

    fn build_agile_cfb_with_hmac(plaintext: &[u8], password: &str, tamper_pkg: bool) -> Vec<u8> {
        let key_salt: [u8; 16] = [0x01; 16];
        let data_salt: [u8; 16] = [0x02; 16];
        let secret_key: [u8; 16] = [0x33; 16];
        let verifier_input: [u8; 16] = [0x44; 16];
        let hmac_key: [u8; 32] = [0x55; 32];
        let spin_count = 10u32;

        let pw_bytes = password_to_utf16le(password);
        let mut h = HashAlg::Sha256.hash_pair(&key_salt, &pw_bytes);
        for iter in 0..spin_count {
            h = HashAlg::Sha256.hash_pair(&iter.to_le_bytes(), &h);
        }

        let k_vi = pad_or_truncate(
            &HashAlg::Sha256.hash_pair(&h, &BLK_VERIFIER_HASH_INPUT),
            16,
            0x36,
        );
        let k_vh = pad_or_truncate(
            &HashAlg::Sha256.hash_pair(&h, &BLK_VERIFIER_HASH_VALUE),
            16,
            0x36,
        );
        let k_kv = pad_or_truncate(
            &HashAlg::Sha256.hash_pair(&h, &BLK_ENCRYPTED_KEY_VALUE),
            16,
            0x36,
        );

        let enc_vi = aes128_cbc_encrypt_raw(&k_vi, &key_salt, &verifier_input);
        let vh_plain = HashAlg::Sha256.hash_one(&verifier_input);
        let enc_vh = aes128_cbc_encrypt_raw(&k_vh, &key_salt, &vh_plain);
        let enc_kv = aes128_cbc_encrypt_raw(&k_kv, &key_salt, &secret_key);

        let padded_len = plaintext.len().div_ceil(16) * 16;
        let mut padded = vec![0u8; padded_len];
        padded[..plaintext.len()].copy_from_slice(plaintext);
        let seg_iv = pad_or_truncate(
            &HashAlg::Sha256.hash_pair(&data_salt, &0u32.to_le_bytes()),
            16,
            0x36,
        );
        let enc_seg = aes128_cbc_encrypt_raw(&secret_key, &seg_iv, &padded);

        let mut pkg = Vec::with_capacity(8 + enc_seg.len());
        pkg.extend_from_slice(&(plaintext.len() as u64).to_le_bytes());
        pkg.extend_from_slice(&enc_seg);

        let hmac_val = HashAlg::Sha256.hmac(&hmac_key, &pkg);
        let iv_hk = pad_or_truncate(
            &HashAlg::Sha256.hash_pair(&data_salt, &BLK_HMAC_KEY),
            16,
            0x36,
        );
        let iv_hv = pad_or_truncate(
            &HashAlg::Sha256.hash_pair(&data_salt, &BLK_HMAC_VALUE),
            16,
            0x36,
        );
        let enc_hk = aes128_cbc_encrypt_raw(&secret_key, &iv_hk, &hmac_key);
        let enc_hv = aes128_cbc_encrypt_raw(&secret_key, &iv_hv, &hmac_val);

        if tamper_pkg {
            if let Some(last) = pkg.last_mut() {
                *last ^= 0xFF;
            }
        }

        let xml = format!(
            concat!(
                r#"<encryption xmlns="http://schemas.microsoft.com/office/2006/encryption" xmlns:p="http://schemas.microsoft.com/office/2006/keyEncryptor/password">"#,
                r#"<keyData saltSize="16" blockSize="16" keyBits="128" hashSize="32" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA256" saltValue="{}"/>"#,
                r#"<dataIntegrity encryptedHmacKey="{}" encryptedHmacValue="{}"/>"#,
                r#"<keyEncryptors><keyEncryptor uri="http://schemas.microsoft.com/office/2006/keyEncryptor/password">"#,
                r#"<p:encryptedKey spinCount="{}" saltSize="16" blockSize="16" keyBits="128" hashSize="32" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA256" saltValue="{}" encryptedVerifierHashInput="{}" encryptedVerifierHashValue="{}" encryptedKeyValue="{}"/>"#,
                r#"</keyEncryptor></keyEncryptors></encryption>"#
            ),
            encode_base64(&data_salt),
            encode_base64(&enc_hk),
            encode_base64(&enc_hv),
            spin_count,
            encode_base64(&key_salt),
            encode_base64(&enc_vi),
            encode_base64(&enc_vh),
            encode_base64(&enc_kv),
        );

        let mut info = Vec::new();
        info.extend_from_slice(&4u16.to_le_bytes());
        info.extend_from_slice(&4u16.to_le_bytes());
        info.extend_from_slice(&0x0000_0040u32.to_le_bytes());
        info.extend_from_slice(xml.as_bytes());

        let cursor = Cursor::new(Vec::new());
        if let Ok(mut comp) = CompoundFile::create(cursor) {
            if let Ok(mut s) = comp.create_stream("EncryptionInfo") {
                let _ = s.write_all(&info);
            }
            if let Ok(mut s) = comp.create_stream("EncryptedPackage") {
                let _ = s.write_all(&pkg);
            }
            return comp.into_inner().into_inner();
        }
        Vec::new()
    }

    #[test]
    fn agile_data_integrity_hmac_verifies_and_detects_tampering() {
        let payload = b"PK\x03\x04agile-hmac-verified-payload-1234567890";
        let valid_cfb = build_agile_cfb_with_hmac(payload, "agile-pw", false);
        match maybe_decrypt(&valid_cfb, Some("agile-pw")) {
            Ok(DecryptOutcome::Decrypted(plain)) => assert_eq!(plain, payload),
            other => assert!(
                matches!(other, Ok(DecryptOutcome::Decrypted(_))),
                "expected Decrypted outcome"
            ),
        }

        let tampered_cfb = build_agile_cfb_with_hmac(payload, "agile-pw", true);
        let err = maybe_decrypt(&tampered_cfb, Some("agile-pw"));
        assert!(err.is_err());
    }

    #[test]
    fn standard_crypto_validates_flags_and_key_size_conflicts() {
        let mut info = vec![0u8; 112];
        info[0..2].copy_from_slice(&3u16.to_le_bytes());
        info[2..4].copy_from_slice(&2u16.to_le_bytes());
        info[4..8].copy_from_slice(&0x0000_0004u32.to_le_bytes());
        info[8..12].copy_from_slice(&32u32.to_le_bytes());
        assert!(derive_standard_secret_key(&info, "pw").is_err());

        info[4..8].copy_from_slice(&0x0000_0024u32.to_le_bytes());
        info[12..16].copy_from_slice(&0x0000_0024u32.to_le_bytes());
        info[20..24].copy_from_slice(&0x0000_660Eu32.to_le_bytes());
        info[24..28].copy_from_slice(&0x0000_8004u32.to_le_bytes());
        info[28..32].copy_from_slice(&256u32.to_le_bytes());
        assert!(derive_standard_secret_key(&info, "pw").is_err());
    }

    #[test]
    fn agile_xml_rejects_excessive_spin_salt_duplicate_integrity_and_offset_overflow() {
        let high_spin_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <encryption xmlns="http://schemas.microsoft.com/office/2006/encryption" xmlns:p="http://schemas.microsoft.com/office/2006/keyEncryptor/password">
            <keyData saltSize="16" blockSize="16" keyBits="128" hashSize="20" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA1" saltValue="AAAAAAAAAAAAAAAAAAAAAA=="/>
            <keyEncryptors><keyEncryptor uri="http://schemas.microsoft.com/office/2006/keyEncryptor/password"><p:encryptedKey spinCount="2000001" saltSize="16" blockSize="16" keyBits="128" hashSize="20" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA1" saltValue="AAAAAAAAAAAAAAAAAAAAAA==" encryptedVerifierHashInput="AAAAAAAAAAAAAAAAAAAAAA==" encryptedVerifierHashValue="AAAAAAAAAAAAAAAAAAAAAAAAAAA=" encryptedKeyValue="AAAAAAAAAAAAAAAAAAAAAA=="/></keyEncryptor></keyEncryptors>
        </encryption>"#;
        assert!(parse_agile_xml(high_spin_xml).is_err());

        let dup_integrity_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <encryption xmlns="http://schemas.microsoft.com/office/2006/encryption" xmlns:p="http://schemas.microsoft.com/office/2006/keyEncryptor/password">
            <keyData saltSize="16" blockSize="16" keyBits="128" hashSize="20" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA1" saltValue="AAAAAAAAAAAAAAAAAAAAAA=="/>
            <dataIntegrity encryptedHmacKey="AAAAAAAAAAAAAAAAAAAAAA==" encryptedHmacValue="AAAAAAAAAAAAAAAAAAAAAA=="/>
            <dataIntegrity encryptedHmacKey="AAAAAAAAAAAAAAAAAAAAAA==" encryptedHmacValue="AAAAAAAAAAAAAAAAAAAAAA=="/>
            <keyEncryptors><keyEncryptor uri="http://schemas.microsoft.com/office/2006/keyEncryptor/password"><p:encryptedKey spinCount="10" saltSize="16" blockSize="16" keyBits="128" hashSize="20" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA1" saltValue="AAAAAAAAAAAAAAAAAAAAAA==" encryptedVerifierHashInput="AAAAAAAAAAAAAAAAAAAAAA==" encryptedVerifierHashValue="AAAAAAAAAAAAAAAAAAAAAAAAAAA=" encryptedKeyValue="AAAAAAAAAAAAAAAAAAAAAA=="/></keyEncryptor></keyEncryptors>
        </encryption>"#;
        assert!(parse_agile_xml(dup_integrity_xml).is_err());

        let huge_salt_b64 = "A".repeat(120);
        let huge_salt_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <encryption xmlns="http://schemas.microsoft.com/office/2006/encryption" xmlns:p="http://schemas.microsoft.com/office/2006/keyEncryptor/password">
                <keyData saltSize="90" blockSize="16" keyBits="128" hashSize="20" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA1" saltValue="{huge_salt_b64}"/>
                <keyEncryptors><keyEncryptor uri="http://schemas.microsoft.com/office/2006/keyEncryptor/password"><p:encryptedKey spinCount="10" saltSize="16" blockSize="16" keyBits="128" hashSize="20" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA1" saltValue="AAAAAAAAAAAAAAAAAAAAAA==" encryptedVerifierHashInput="AAAAAAAAAAAAAAAAAAAAAA==" encryptedVerifierHashValue="AAAAAAAAAAAAAAAAAAAAAAAAAAA=" encryptedKeyValue="AAAAAAAAAAAAAAAAAAAAAA=="/></keyEncryptor></keyEncryptors>
            </encryption>"#
        );
        assert!(parse_agile_xml(&huge_salt_xml).is_err());

        assert!(read_le_u32(&[0u8; 8], usize::MAX).is_err());
    }
}
