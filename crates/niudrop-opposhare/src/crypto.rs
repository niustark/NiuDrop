// SPDX-License-Identifier: GPL-3.0-only
//! 互传联盟会话密钥：P-256 ECDH + AES-128-CBC/PKCS7（IV 固定）。
use aes::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use aes::Aes128;
use base64::Engine as _;
use block_padding::Pkcs7;
use cbc::{Decryptor, Encryptor};
use p256::ecdh::diffie_hellman;
use p256::elliptic_curve::Generate;
use p256::pkcs8::{DecodePublicKey, EncodePublicKey};
use p256::SecretKey;

const IV: [u8; 16] = *b"0102030405060708";

pub struct Keys {
    secret: SecretKey,
    key: Option<[u8; 16]>,
}

impl Keys {
    pub fn new() -> Self {
        Self {
            secret: SecretKey::generate(),
            key: None,
        }
    }

    /// 与对端相同的 SPKI DER 公钥（base64）。
    pub fn public_b64(&self) -> String {
        let der = self.secret.public_key().to_public_key_der().expect("P-256 公钥 DER 编码失败");
        base64::engine::general_purpose::STANDARD.encode(der.as_bytes())
    }

    /// 由对端公钥派生 AES key：base64(共享密钥 X 坐标) 的前 16 个 ASCII 字节。
    pub fn derive(&mut self, peer_b64: &str) -> Result<(), String> {
        if peer_b64.len() > 1024 {
            return Err("对端公钥过长".into());
        }
        let raw = base64::engine::general_purpose::STANDARD
            .decode(peer_b64.trim())
            .map_err(|_| "对端公钥不是合法 base64".to_string())?;
        let public = p256::PublicKey::from_public_key_der(&raw)
            .map_err(|_| "不支持的对端公钥".to_string())?;
        let shared = diffie_hellman(self.secret.to_nonzero_scalar(), public.as_affine());
        let encoded = base64::engine::general_purpose::STANDARD.encode(shared.raw_secret_bytes());
        if encoded.len() < 16 {
            return Err("ECDH 共享密钥过短".into());
        }
        let mut key = [0u8; 16];
        key.copy_from_slice(&encoded.as_bytes()[..16]);
        self.key = Some(key);
        Ok(())
    }

    fn key(&self) -> Result<[u8; 16], String> {
        self.key.ok_or_else(|| "会话密钥尚未派生".to_string())
    }

    pub fn encrypt(&self, text: &str) -> Result<String, String> {
        let key = self.key()?;
        let cipher = Encryptor::<Aes128>::new(&key.into(), &IV.into());
        let out = cipher.encrypt_padded_vec_mut::<Pkcs7>(text.as_bytes());
        Ok(base64::engine::general_purpose::STANDARD.encode(out))
    }

    pub fn decrypt(&self, value: &str) -> Result<String, String> {
        if value.len() > 65536 {
            return Err("加密字段过长".into());
        }
        let key = self.key()?;
        let raw = base64::engine::general_purpose::STANDARD
            .decode(value)
            .map_err(|_| "加密字段不是合法 base64".to_string())?;
        let cipher = Decryptor::<Aes128>::new(&key.into(), &IV.into());
        let out = cipher
            .decrypt_padded_vec_mut::<Pkcs7>(&raw)
            .map_err(|_| "解密失败".to_string())?;
        String::from_utf8(out).map_err(|_| "解密内容不是 UTF-8".to_string())
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecdh_and_aes_roundtrip() {
        let mut a = Keys::new();
        let mut b = Keys::new();
        a.derive(&b.public_b64()).unwrap();
        b.derive(&a.public_b64()).unwrap();
        let enc = a.encrypt("你好 NiuDrop").unwrap();
        assert_eq!(b.decrypt(&enc).unwrap(), "你好 NiuDrop");
        assert_ne!(a.public_b64(), b.public_b64());
    }
}