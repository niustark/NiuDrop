// SPDX-License-Identifier: GPL-3.0-only
//! AES-256-CBC/PKCS7，供 SecureMessage 加解密使用。

use aes::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use aes::Aes256;
use block_padding::Pkcs7;
use cbc::{Decryptor, Encryptor};

pub struct Cipher {
    key: [u8; 32],
}

impl Cipher {
    pub fn new_256(key: &[u8; 32]) -> Self {
        Self { key: *key }
    }

    pub fn cbc_encrypt(&self, iv: &[u8], data: &[u8]) -> Vec<u8> {
        let iv: [u8; 16] = iv.try_into().expect("AES-CBC IV 必须为 16 字节");
        let cipher = Encryptor::<Aes256>::new(&self.key.into(), &iv.into());
        cipher.encrypt_padded_vec_mut::<Pkcs7>(data)
    }

    pub fn cbc_decrypt(&self, iv: &[u8], data: &[u8]) -> Result<Vec<u8>, anyhow::Error> {
        let iv: [u8; 16] = iv.try_into().map_err(|_| anyhow::anyhow!("AES-CBC IV 长度无效"))?;
        let cipher = Decryptor::<Aes256>::new(&self.key.into(), &iv.into());
        cipher
            .decrypt_padded_vec_mut::<Pkcs7>(data)
            .map_err(|_| anyhow::anyhow!("AES-CBC 解密失败"))
    }
}