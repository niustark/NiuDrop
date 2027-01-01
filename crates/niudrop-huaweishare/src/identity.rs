// SPDX-License-Identifier: GPL-3.0-only
// Huawei Share worker for NiuDrop.
// Identity derivation rules (RSA-OAEP/HMAC identifiers) reimplemented from anDrop
// (https://github.com/TakeruF/androp, GPL-3.0-only) runtime scripts.
// Rewritten for NiuDrop on 2026-12-23.
//! Local RSA-2048 identity used by the Huawei Share worker.

use crate::wire::bad;
use hmac::{Hmac, Mac};
use rsa::{
    pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey, LineEnding},
    traits::PublicKeyParts,
    Oaep, PrivateKey, PublicKey,
};
use sha1::Sha1;
use sha2::Sha256;
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

pub struct Identity {
    private: PrivateKey,
    /// DER SubjectPublicKeyInfo.
    pub public: Vec<u8>,
}

fn sha256_hmac(key: &[u8], input: &[u8]) -> [u8; 32] {
    let mut state = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    state.update(input);
    state.finalize().into_bytes().into()
}

fn writable_directory(dir: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_ADD_FILE: u32 = 0x0002;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    std::fs::OpenOptions::new()
        .access_mode(FILE_ADD_FILE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(dir)
        .is_ok()
}

fn state_root() -> PathBuf {
    let beside_exe = std::env::current_exe().ok().map(|exe| {
        let candidate = exe.parent().map(|parent| parent.join("data"));
        candidate.filter(|path| {
            std::fs::create_dir_all(path).is_ok() && writable_directory(path)
        })
    });
    if let Some(Some(path)) = beside_exe {
        return path;
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("NiuDrop")
}

pub fn key_hash(public: &[u8]) -> [u8; 32] {
    let prefix_len = public.len().min(16);
    sha256_hmac(&public[..prefix_len], public)
}

impl Identity {
    pub fn new(private: PrivateKey) -> io::Result<Self> {
        let der = private
            .to_public_key()
            .to_public_key_der()
            .map_err(io::Error::other)?;
        Ok(Self {
            private,
            public: der.into_vec(),
        })
    }

    pub fn generate() -> io::Result<Self> {
        let key = PrivateKey::new(&mut rsa_rand::rng(), 2048).map_err(io::Error::other)?;
        Self::new(key)
    }

    pub fn default_path() -> PathBuf {
        state_root().join("huawei").join("identity.pem")
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        if !path.exists() {
            let fresh = Self::generate()?;
            if fresh.store_exclusively(path)? {
                return Ok(fresh);
            }
        }
        let meta = path.metadata()?;
        if meta.len() > 8192 {
            return Err(bad("identity PEM is unexpectedly large"));
        }
        let text = std::fs::read_to_string(path)?;
        let key = PrivateKey::from_pkcs8_pem(&text)
            .map_err(|_| bad("identity PEM is not a PKCS#8 private key"))?;
        if key.size() != 256 {
            return Err(bad("identity key is not RSA-2048"));
        }
        Self::new(key)
    }

    fn store_exclusively(&self, destination: &Path) -> io::Result<bool> {
        let pem = self
            .private
            .to_pkcs8_pem(LineEnding::LF)
            .map_err(io::Error::other)?;
        let parent = destination
            .parent()
            .ok_or_else(|| bad("identity path has no parent directory"))?;
        std::fs::create_dir_all(parent)?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        staged.write_all(pem.as_bytes())?;
        match staged.persist_noclobber(destination) {
            Ok(_) => Ok(true),
            Err(_) if destination.is_file() => Ok(false),
            Err(err) => Err(err.error),
        }
    }

    fn fingerprint(&self) -> [u8; 32] {
        key_hash(&self.public)
    }

    pub fn device_hash(&self) -> [u8; 16] {
        let uppercase = hex::encode_upper(&self.fingerprint()[..8]);
        let mut out = [0u8; 16];
        out.copy_from_slice(uppercase.as_bytes());
        out
    }

    pub fn udid(&self) -> String {
        hex::encode_upper(&self.fingerprint()[..6])
    }

    pub fn sender_id(&self) -> String {
        let raw = self.fingerprint();
        let mut text = String::with_capacity(12);
        for pair in raw[..6].as_chunks::<2>().0 {
            text.push_str(&format!("{:02X}{:02X}", pair[1], pair[0]));
        }
        text
    }

    pub fn node_id(&self) -> String {
        const PREFIX: &[u8] = b"anDrop META_NODE_ID\0";
        let mut message = Vec::with_capacity(PREFIX.len() + self.public.len());
        message.extend_from_slice(PREFIX);
        message.extend_from_slice(&self.public);
        let key = &self.public[..self.public.len().min(16)];
        hex::encode_upper(sha256_hmac(key, &message))
    }

    pub fn decrypt(&self, ciphertext: &[u8], legacy_mgf1_sha1: bool) -> io::Result<Vec<u8>> {
        let mut rng = rsa_rand::rng();
        let result = if legacy_mgf1_sha1 {
            self.private.decrypt_blinded(
                &mut rng,
                Oaep::<rsa_sha2::Sha256, Sha1>::new_with_mgf_hash(),
                ciphertext,
            )
        } else {
            self.private.decrypt_blinded(
                &mut rng,
                Oaep::<rsa_sha2::Sha256>::new(),
                ciphertext,
            )
        };
        result.map_err(|_| bad("RSA-OAEP decryption failed"))
    }
}

pub fn peer_key(spki_der: &[u8]) -> io::Result<PublicKey> {
    let key = PublicKey::from_public_key_der(spki_der)
        .map_err(|_| bad("peer key is not an X.509 public key"))?;
    if key.size() != 256 {
        return Err(bad("peer key is not RSA-2048"));
    }
    Ok(key)
}

pub fn encrypt(key: &PublicKey, plaintext: &[u8], legacy_mgf1_sha1: bool) -> io::Result<Vec<u8>> {
    let mut rng = rsa_rand::rng();
    let result = if legacy_mgf1_sha1 {
        key.encrypt(
            &mut rng,
            Oaep::<rsa_sha2::Sha256, Sha1>::new_with_mgf_hash(),
            plaintext,
        )
    } else {
        key.encrypt(&mut rng, Oaep::<rsa_sha2::Sha256>::new(), plaintext)
    };
    result.map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reload_keeps_identity_and_rsa_roundtrips() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("huawei").join("identity.pem");
        let original = Identity::load(&file).unwrap();
        let reloaded = Identity::load(&file).unwrap();
        assert_eq!(original.public, reloaded.public);

        let hash = original.device_hash();
        let udid = original.udid();
        assert_eq!(hash[..12], udid.as_bytes()[..12]);
        let sender = original.sender_id();
        assert_eq!(sender[..2], udid[2..4]);
        assert_eq!(sender[2..4], udid[0..2]);
        assert_eq!(original.node_id().len(), 64);

        let public = peer_key(&original.public).unwrap();
        for flag in [false, true] {
            let encrypted = encrypt(&public, b"session material", flag).unwrap();
            assert_eq!(original.decrypt(&encrypted, flag).unwrap(), b"session material");
            assert!(original.decrypt(&encrypted, !flag).is_err());
        }
    }
}