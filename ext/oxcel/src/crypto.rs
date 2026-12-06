use std::io::{Cursor, Read};

use aes::{Aes128, Aes192, Aes256};
use cbc::cipher::{block_padding::NoPadding, BlockModeDecrypt, KeyInit, KeyIvInit};
use cfb::CompoundFile;
use quick_xml::events::Event;
use quick_xml::Reader as XmlReader;
use sha1::{Digest as Sha1Digest, Sha1};
use sha2::{Sha256, Sha384, Sha512};
use zeroize::Zeroize;

const OLE2_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const MAX_SPIN_COUNT: u32 = 10_000_000;
const MAX_ENCRYPTION_INFO_BYTES: u64 = 1_048_576;
const SEGMENT_SIZE: usize = 4096;

const BLK_VERIFIER_HASH_INPUT: [u8; 8] = [0xFE, 0xA7, 0xD2, 0x76, 0x3B, 0x4B, 0x9E, 0x79];
const BLK_VERIFIER_HASH_VALUE: [u8; 8] = [0xD7, 0xAA, 0x0F, 0x6D, 0x30, 0x61, 0x34, 0x4E];
const BLK_ENCRYPTED_KEY_VALUE: [u8; 8] = [0x14, 0x6E, 0x0B, 0xE7, 0xAB, 0xAC, 0xD0, 0xD6];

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

    fn hash_one(self, data: &[u8]) -> Vec<u8> {
        self.hash_pair(data, &[])
    }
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

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = [0u8; 4];
    let mut count = 0usize;
    let mut pad = 0usize;

    for byte in input.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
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

struct AgileParams {
    data_salt: Vec<u8>,
    data_block_size: usize,
    data_key_bits: usize,
    data_hash_alg: HashAlg,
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

fn parse_agile_xml(xml: &str) -> Result<AgileParams, String> {
    let mut reader = XmlReader::from_str(xml);
    let mut buf = Vec::new();

    let mut data_salt = None;
    let mut data_block_size = None;
    let mut data_key_bits = None;
    let mut data_hash_alg = None;

    let mut key_salt = None;
    let mut key_block_size = None;
    let mut key_bits = None;
    let mut key_hash_size = None;
    let mut key_hash_alg = None;
    let mut spin_count = None;
    let mut enc_verifier_input = None;
    let mut enc_verifier_hash = None;
    let mut enc_key_value = None;
    let mut in_password_encryptor = true;

    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = e.local_name();
                match tag.as_ref() {
                    "keyEncryptor" => {
                        in_password_encryptor = true;
                        for attr in e.attributes().flatten() {
                            if attr.key.local_name().as_ref() == "uri" {
                                in_password_encryptor = attr.value.ends_with("/password");
                            }
                        }
                    }
                    "keyData" => {
                        for attr in e.attributes().flatten() {
                            let val = attr.value.as_ref();
                            match attr.key.local_name().as_ref() {
                                "saltValue" => data_salt = Some(decode_base64(val)?),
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
                                "hashAlgorithm" => data_hash_alg = Some(HashAlg::parse(val)?),
                                "cipherAlgorithm" if val != "AES" => {
                                    return Err(format!("Unsupported cipherAlgorithm: {val:?}"));
                                }
                                "cipherChaining" if val != "ChainingModeCBC" => {
                                    return Err(format!("Unsupported cipherChaining: {val:?}"));
                                }
                                _ => {}
                            }
                        }
                    }
                    "encryptedKey" if in_password_encryptor => {
                        for attr in e.attributes().flatten() {
                            let val = attr.value.as_ref();
                            match attr.key.local_name().as_ref() {
                                "saltValue" => key_salt = Some(decode_base64(val)?),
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
                                "hashAlgorithm" => key_hash_alg = Some(HashAlg::parse(val)?),
                                "spinCount" => {
                                    spin_count = Some(
                                        val.parse::<u32>()
                                            .map_err(|_| "Invalid encryptedKey spinCount")?,
                                    );
                                }
                                "encryptedVerifierHashInput" => {
                                    enc_verifier_input = Some(decode_base64(val)?);
                                }
                                "encryptedVerifierHashValue" => {
                                    enc_verifier_hash = Some(decode_base64(val)?);
                                }
                                "encryptedKeyValue" => {
                                    enc_key_value = Some(decode_base64(val)?);
                                }
                                "cipherAlgorithm" if val != "AES" => {
                                    return Err(format!("Unsupported cipherAlgorithm: {val:?}"));
                                }
                                "cipherChaining" if val != "ChainingModeCBC" => {
                                    return Err(format!("Unsupported cipherChaining: {val:?}"));
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let tag = e.local_name();
                match tag.as_ref() {
                    "keyData" => {
                        for attr in e.attributes().flatten() {
                            let val = attr.value.as_ref();
                            match attr.key.local_name().as_ref() {
                                "saltValue" => data_salt = Some(decode_base64(val)?),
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
                                "hashAlgorithm" => data_hash_alg = Some(HashAlg::parse(val)?),
                                "cipherAlgorithm" if val != "AES" => {
                                    return Err(format!("Unsupported cipherAlgorithm: {val:?}"));
                                }
                                "cipherChaining" if val != "ChainingModeCBC" => {
                                    return Err(format!("Unsupported cipherChaining: {val:?}"));
                                }
                                _ => {}
                            }
                        }
                    }
                    "encryptedKey" if in_password_encryptor => {
                        for attr in e.attributes().flatten() {
                            let val = attr.value.as_ref();
                            match attr.key.local_name().as_ref() {
                                "saltValue" => key_salt = Some(decode_base64(val)?),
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
                                "hashAlgorithm" => key_hash_alg = Some(HashAlg::parse(val)?),
                                "spinCount" => {
                                    spin_count = Some(
                                        val.parse::<u32>()
                                            .map_err(|_| "Invalid encryptedKey spinCount")?,
                                    );
                                }
                                "encryptedVerifierHashInput" => {
                                    enc_verifier_input = Some(decode_base64(val)?);
                                }
                                "encryptedVerifierHashValue" => {
                                    enc_verifier_hash = Some(decode_base64(val)?);
                                }
                                "encryptedKeyValue" => {
                                    enc_key_value = Some(decode_base64(val)?);
                                }
                                "cipherAlgorithm" if val != "AES" => {
                                    return Err(format!("Unsupported cipherAlgorithm: {val:?}"));
                                }
                                "cipherChaining" if val != "ChainingModeCBC" => {
                                    return Err(format!("Unsupported cipherChaining: {val:?}"));
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                if e.local_name().as_ref() == "keyEncryptor" {
                    in_password_encryptor = true;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("Invalid EncryptionInfo XML: {e}")),
            _ => {}
        }
    }

    let spin = spin_count.ok_or_else(|| "Missing spinCount in EncryptionInfo".to_string())?;
    if spin > MAX_SPIN_COUNT {
        return Err(format!(
            "Encryption spinCount ({spin}) exceeds safety limit"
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

    Ok(AgileParams {
        data_salt: data_salt.ok_or_else(|| "Missing keyData saltValue".to_string())?,
        data_block_size: data_block_size.ok_or_else(|| "Missing keyData blockSize".to_string())?,
        data_key_bits: resolved_data_key_bits,
        data_hash_alg: data_hash_alg.ok_or_else(|| "Missing keyData hashAlgorithm".to_string())?,
        key_salt: key_salt.ok_or_else(|| "Missing encryptedKey saltValue".to_string())?,
        key_block_size: key_block_size
            .ok_or_else(|| "Missing encryptedKey blockSize".to_string())?,
        key_bits: resolved_key_bits,
        key_hash_size: key_hash_size.ok_or_else(|| "Missing encryptedKey hashSize".to_string())?,
        key_hash_alg: key_hash_alg
            .ok_or_else(|| "Missing encryptedKey hashAlgorithm".to_string())?,
        spin_count: spin,
        enc_verifier_input: enc_verifier_input
            .ok_or_else(|| "Missing encryptedVerifierHashInput".to_string())?,
        enc_verifier_hash: enc_verifier_hash
            .ok_or_else(|| "Missing encryptedVerifierHashValue".to_string())?,
        enc_key_value: enc_key_value.ok_or_else(|| "Missing encryptedKeyValue".to_string())?,
    })
}

fn password_to_utf16le(password: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(password.len() * 2);
    for unit in password.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

fn decrypt_agile(
    info_xml: &str,
    encrypted_package: &[u8],
    password: &str,
) -> Result<Vec<u8>, String> {
    let params = parse_agile_xml(info_xml)?;
    if encrypted_package.len() < 8 {
        return Err("Truncated EncryptedPackage stream".to_string());
    }
    let orig_size_u64 = u64::from_le_bytes(
        encrypted_package[..8]
            .try_into()
            .map_err(|_| "Truncated EncryptedPackage size header")?,
    );
    let payload = &encrypted_package[8..];
    if orig_size_u64 > payload.len() as u64 {
        return Err("EncryptedPackage size header exceeds available payload".to_string());
    }
    let orig_size = usize::try_from(orig_size_u64)
        .map_err(|_| "EncryptedPackage exceeds addressable size".to_string())?;

    let mut pw_bytes = password_to_utf16le(password);
    let mut h = params.key_hash_alg.hash_pair(&params.key_salt, &pw_bytes);
    pw_bytes.zeroize();

    for iter in 0..params.spin_count {
        h = params.key_hash_alg.hash_pair(&iter.to_le_bytes(), &h);
    }

    let key_len = params.key_bits / 8;
    let iv = pad_or_truncate(&params.key_salt, params.key_block_size, 0x36);

    let mut k_input = pad_or_truncate(
        &params.key_hash_alg.hash_pair(&h, &BLK_VERIFIER_HASH_INPUT),
        key_len,
        0x36,
    );
    let mut verifier_input = params.enc_verifier_input.clone();
    aes_cbc_decrypt_in_place(&k_input, &iv, &mut verifier_input)?;
    k_input.zeroize();
    if verifier_input.len() < params.key_salt.len() {
        return Err("Invalid encryptedVerifierHashInput length".to_string());
    }
    verifier_input.truncate(params.key_salt.len());

    let mut k_hash = pad_or_truncate(
        &params.key_hash_alg.hash_pair(&h, &BLK_VERIFIER_HASH_VALUE),
        key_len,
        0x36,
    );
    let mut expected_hash = params.enc_verifier_hash.clone();
    aes_cbc_decrypt_in_place(&k_hash, &iv, &mut expected_hash)?;
    k_hash.zeroize();
    if expected_hash.len() < params.key_hash_size {
        return Err("Invalid encryptedVerifierHashValue length".to_string());
    }
    expected_hash.truncate(params.key_hash_size);

    let actual_hash = params.key_hash_alg.hash_one(&verifier_input);
    verifier_input.zeroize();
    if !ct_eq(&actual_hash, &expected_hash) {
        h.zeroize();
        return Err("Invalid password for encrypted workbook".to_string());
    }

    let mut k_wrap = pad_or_truncate(
        &params.key_hash_alg.hash_pair(&h, &BLK_ENCRYPTED_KEY_VALUE),
        key_len,
        0x36,
    );
    h.zeroize();
    let mut secret_key = params.enc_key_value.clone();
    aes_cbc_decrypt_in_place(&k_wrap, &iv, &mut secret_key)?;
    k_wrap.zeroize();
    let data_key_len = params.data_key_bits / 8;
    if secret_key.len() < data_key_len {
        secret_key.zeroize();
        return Err("Invalid encryptedKeyValue length".to_string());
    }
    secret_key.truncate(data_key_len);

    let mut out = payload.to_vec();
    for (seg_idx, chunk) in out.chunks_mut(SEGMENT_SIZE).enumerate() {
        let seg_u32 = u32::try_from(seg_idx)
            .map_err(|_| "EncryptedPackage exceeds maximum segment count".to_string())?;
        let seg_hash = params
            .data_hash_alg
            .hash_pair(&params.data_salt, &seg_u32.to_le_bytes());
        let seg_iv = pad_or_truncate(&seg_hash, params.data_block_size, 0x36);
        aes_cbc_decrypt_in_place(&secret_key, &seg_iv, chunk)?;
    }
    secret_key.zeroize();
    out.truncate(orig_size);
    Ok(out)
}

fn read_le_u32(slice: &[u8], offset: usize) -> Result<u32, String> {
    let bytes: [u8; 4] = slice
        .get(offset..offset + 4)
        .ok_or_else(|| "Truncated Standard EncryptionInfo stream".to_string())?
        .try_into()
        .map_err(|_| "Truncated Standard EncryptionInfo stream".to_string())?;
    Ok(u32::from_le_bytes(bytes))
}

fn decrypt_standard(
    info_bytes: &[u8],
    encrypted_package: &[u8],
    password: &str,
) -> Result<Vec<u8>, String> {
    if encrypted_package.len() < 8 {
        return Err("Truncated EncryptedPackage stream".to_string());
    }
    let orig_size_u64 = u64::from_le_bytes(
        encrypted_package[..8]
            .try_into()
            .map_err(|_| "Truncated EncryptedPackage size header")?,
    );
    let payload = &encrypted_package[8..];
    if orig_size_u64 > payload.len() as u64 {
        return Err("EncryptedPackage size header exceeds available payload".to_string());
    }
    let orig_size = usize::try_from(orig_size_u64)
        .map_err(|_| "EncryptedPackage exceeds addressable size".to_string())?;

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

    let alg_id = read_le_u32(info_bytes, header_start + 8)?;
    let alg_id_hash = read_le_u32(info_bytes, header_start + 12)?;
    let raw_key_bits = read_le_u32(info_bytes, header_start + 16)?;
    if !matches!(
        alg_id,
        0x0000_0000 | 0x0000_660E | 0x0000_660F | 0x0000_6610
    ) {
        return Err(format!(
            "Unsupported Standard encryption algorithm: 0x{alg_id:08X}"
        ));
    }
    if !matches!(alg_id_hash, 0x0000_0000 | 0x0000_8004) {
        return Err(format!(
            "Unsupported Standard hash algorithm: 0x{alg_id_hash:08X}"
        ));
    }
    let key_bits = if raw_key_bits > 0 {
        raw_key_bits
    } else {
        match alg_id {
            0x0000_0000 | 0x0000_660E => 128,
            0x0000_660F => 192,
            0x0000_6610 => 256,
            other => {
                return Err(format!(
                    "Unsupported Standard encryption algorithm: 0x{other:08X}"
                ));
            }
        }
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

    let mut pw_bytes = password_to_utf16le(password);
    let mut h = HashAlg::Sha1.hash_pair(salt, &pw_bytes);
    pw_bytes.zeroize();
    for iter in 0u32..50_000 {
        h = HashAlg::Sha1.hash_pair(&iter.to_le_bytes(), &h);
    }
    let h_final = HashAlg::Sha1.hash_pair(&h, &0u32.to_le_bytes());
    h.zeroize();

    let mut buf1 = [0x36u8; 64];
    let mut buf2 = [0x5Cu8; 64];
    for (idx, &byte) in h_final.iter().take(64).enumerate() {
        buf1[idx] ^= byte;
        buf2[idx] ^= byte;
    }
    let x1 = HashAlg::Sha1.hash_one(&buf1);
    let x2 = HashAlg::Sha1.hash_one(&buf2);
    buf1.zeroize();
    buf2.zeroize();

    let mut derived = Vec::with_capacity(x1.len() + x2.len());
    derived.extend_from_slice(&x1);
    derived.extend_from_slice(&x2);
    let mut secret_key = derived[..key_len].to_vec();
    derived.zeroize();

    let mut verifier = enc_verifier.to_vec();
    aes_ecb_decrypt_in_place(&secret_key, &mut verifier)?;
    let mut expected_hash = enc_verifier_hash.to_vec();
    aes_ecb_decrypt_in_place(&secret_key, &mut expected_hash)?;
    expected_hash.truncate(verifier_hash_size);

    let actual_hash = HashAlg::Sha1.hash_one(&verifier);
    if !ct_eq(&actual_hash, &expected_hash) {
        secret_key.zeroize();
        return Err("Invalid password for encrypted workbook".to_string());
    }

    let mut out = payload.to_vec();
    aes_ecb_decrypt_in_place(&secret_key, &mut out)?;
    secret_key.zeroize();
    out.truncate(orig_size);
    Ok(out)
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
    if !comp.exists("EncryptionInfo") || !comp.exists("EncryptedPackage") {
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

    let mut pkg_bytes = Vec::new();
    comp.open_stream("EncryptedPackage")
        .map_err(|e| format!("Failed reading EncryptedPackage stream: {e}"))?
        .read_to_end(&mut pkg_bytes)
        .map_err(|e| format!("Failed reading EncryptedPackage stream: {e}"))?;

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
            decrypt_agile(xml, &pkg_bytes, pw)?
        }
        (3 | 4, 2) => decrypt_standard(&info_bytes, &pkg_bytes, pw)?,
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
}
