//! Pure-Rust AccountPair and cached-certificate AuthHandshake over P-256 ECDH + AES-256-GCM.
use crate::protocol::messages::auth::{AuthFrame, Credential, EncryptionSuite, make_suite};
use crate::{
    Result,
    common::{aes_decrypt, aes_encrypt},
    identity::{Account, account::extract_verifying_key},
};
use anyhow::{Context, ensure};
use der::Encode;
use ecdsa::signature::{Signer, Verifier};
use p256::{
    PublicKey,
    ecdh::EphemeralSecret,
    ecdsa::{DerSignature, VerifyingKey},
    elliptic_curve::{Generate, sec1::ToSec1Point},
};
use prost::Message as _;
use rand::RngCore;
use sha2::Sha256;
use subtle::ConstantTimeEq;
use x509_cert::{Certificate, der::Decode};
use zeroize::Zeroizing;

const PAIR_SALT: &str = "329bfc53393655d75ab08398ca9191effaa337f2e0beb573b1f9a3d015576480";
const AUTH_SALT: &str = "5ed5a3f836f6b54f7b1efad02714d5177b8a1f0f19e369cc0be8d98ba6297317";
const PAIR_CAPABILITY: u64 = 16;
const PAIR_CIPHER: u64 = 8;
const CERTIFICATE_CAPABILITY: u64 = 64;
const CERTIFICATE_CIPHER: u64 = 2;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    PairClient,
    PairServer,
    CertificateServer,
}

pub struct Auth {
    account: Account,
    mode: Mode,
    state: u8,
    ephemeral: Option<EphemeralSecret>,
    point: Vec<u8>,
    nonce: Vec<u8>,
    peer_point: Vec<u8>,
    peer_nonce: Vec<u8>,
    shared: Zeroizing<Vec<u8>>,
    pending: Zeroizing<Vec<u8>>,
    private_data: Option<Zeroizing<Vec<u8>>>,
    pub key: Option<Zeroizing<Vec<u8>>>,
    pub peer_key: Option<VerifyingKey>,
    pub peer_short_id: String,
    expected_short: Option<String>,
    peer_type: u32,
}

impl Auth {
    fn new(
        account: &Account,
        mode: Mode,
        peer_type: u32,
        expected_short: Option<String>,
    ) -> Result<Self> {
        let ephemeral = EphemeralSecret::generate();
        let point = PublicKey::from(&ephemeral)
            .to_sec1_point(false)
            .as_bytes()
            .to_vec();
        let mut nonce = vec![0; 32];
        rand::thread_rng().fill_bytes(&mut nonce);
        Ok(Self {
            account: account.clone(),
            mode,
            state: 0,
            ephemeral: Some(ephemeral),
            point,
            nonce,
            peer_point: Vec::new(),
            peer_nonce: Vec::new(),
            shared: Zeroizing::new(Vec::new()),
            pending: Zeroizing::new(Vec::new()),
            private_data: None,
            key: None,
            peer_key: None,
            peer_short_id: String::new(),
            expected_short,
            peer_type,
        })
    }

    pub fn client_with_expected(
        account: &Account,
        peer_type: u32,
        expected_short: Option<String>,
    ) -> Result<Self> {
        let expected = expected_short.filter(|s| !s.is_empty());
        Self::new(account, Mode::PairClient, peer_type, expected)
    }

    pub fn client(account: &Account, peer_type: u32) -> Result<Self> {
        Self::new(account, Mode::PairClient, peer_type, None)
    }

    pub fn server(account: &Account, peer_type: u32, expected_short: String) -> Result<Self> {
        Self::new(account, Mode::PairServer, peer_type, Some(expected_short))
    }

    pub fn certificate_server(
        account: &Account,
        peer_type: u32,
        short: String,
        peer_key: VerifyingKey,
    ) -> Result<Self> {
        let mut a = Self::new(
            account,
            Mode::CertificateServer,
            peer_type,
            Some(short.clone()),
        )?;
        a.peer_key = Some(peer_key);
        a.peer_short_id = short;
        Ok(a)
    }

    pub fn complete(&self) -> bool {
        self.key.is_some()
    }

    pub fn has_private_data(&self) -> bool {
        self.private_data.is_some()
    }

    pub fn take_private_data(&mut self) -> Option<Vec<u8>> {
        self.private_data
            .take()
            .map(|mut v| std::mem::take(&mut *v))
    }

    pub fn encrypt(&self, data: &[u8]) -> Result<Vec<u8>> {
        aes_encrypt(
            self.key
                .as_ref()
                .context("account authentication not completed")?,
            data,
        )
    }

    pub fn decrypt(&self, data: &[u8]) -> Result<Vec<u8>> {
        aes_decrypt(
            self.key
                .as_ref()
                .context("account authentication not completed")?,
            data,
        )
    }

    fn suite(&self, capability: u64, cipher: u64) -> EncryptionSuite {
        make_suite(self.nonce.clone(), capability, cipher, self.point.clone())
    }

    pub fn client_notify(&self) -> Vec<u8> {
        AuthFrame::PairClientNotify {
            suite: self.suite(PAIR_CAPABILITY, PAIR_CIPHER),
        }
        .encode()
    }

    fn exchange(&mut self, suite: EncryptionSuite, capability: u64, cipher: u64) -> Result<()> {
        let point = suite.point.clone().unwrap_or_default();
        ensure!(
            suite.id() == 1
                && suite.capability() & capability == capability
                && suite.cipher() & cipher == cipher
                && point.kind() == 1,
            "phone returned an unsupported account cipher suite"
        );
        self.peer_nonce = suite.nonce.unwrap_or_default();
        ensure!(
            self.peer_nonce.len() == 32,
            "invalid authentication nonce length"
        );
        self.peer_point = point.data.unwrap_or_default();
        let peer = PublicKey::from_sec1_bytes(&self.peer_point)
            .map_err(|e| anyhow::anyhow!("invalid peer P-256 ECDH point: {e}"))?;
        let ephemeral = self
            .ephemeral
            .take()
            .context("ECDH ephemeral key already consumed")?;
        self.shared = Zeroizing::new(ephemeral.diffie_hellman(&peer).raw_secret_bytes().to_vec());
        Ok(())
    }

    fn signature(&self, data: &[u8]) -> Result<Vec<u8>> {
        let sig: DerSignature = self.account.pkey.sign(data);
        Ok(sig.to_bytes().to_vec())
    }

    fn own_credential(&self) -> Result<Vec<u8>> {
        Ok(Credential {
            certificate: Some(self.account.cert3.to_der()?),
            signature: Some(self.signature(&joined(&[&self.point, &self.peer_point]))?),
        }
        .encode_to_vec())
    }

    fn verify_credential(&mut self, data: &[u8]) -> Result<()> {
        let cred = Credential::decode(data)?;
        let leaf = Certificate::from_der(cred.certificate())?;
        let short = self.account.validate_peer_certificate(
            &leaf,
            self.peer_type,
            self.expected_short.as_deref(),
        )?;
        let public = extract_verifying_key(&leaf)?;
        verify(
            &public,
            cred.signature(),
            &joined(&[&self.peer_point, &self.point]),
        )?;
        self.account
            .cache_peer_certificate(&leaf, &short, self.peer_type)?;
        tracing::info!(
            "[auth] verified peer certificate cached: peer_type={}",
            self.peer_type
        );
        self.peer_short_id = short;
        self.peer_key = Some(public);
        Ok(())
    }

    pub fn handle(&mut self, data: &[u8]) -> Result<Option<Vec<u8>>> {
        let frame = AuthFrame::decode(data)?;
        tracing::info!(
            target: "auth",
            "[auth] mode={} state={} frame={}",
            match self.mode {
                Mode::PairClient => "PairClient",
                Mode::PairServer => "PairServer",
                Mode::CertificateServer => "CertificateServer",
            },
            self.state,
            match &frame {
                AuthFrame::PairClientNotify { .. } => "PairClientNotify",
                AuthFrame::PairServerNotify { .. } => "PairServerNotify",
                AuthFrame::PairClientFinished { .. } => "PairClientFinished",
                AuthFrame::PairServerFinished { .. } => "PairServerFinished",
                AuthFrame::CertificateNotify { .. } => "CertificateNotify",
                AuthFrame::CertificateReply { .. } => "CertificateReply",
                AuthFrame::CertificateFinished { .. } => "CertificateFinished",
                AuthFrame::CertificateProof { .. } => "CertificateProof",
            }
        );
        if self.mode == Mode::CertificateServer {
            self.handle_certificate(frame)
        } else {
            self.handle_pair(frame)
        }
    }

    fn handle_pair(&mut self, frame: AuthFrame) -> Result<Option<Vec<u8>>> {
        match (self.mode, self.state, frame) {
            (
                Mode::PairClient,
                0,
                AuthFrame::PairServerNotify {
                    suite,
                    encrypted_credential,
                },
            ) => {
                self.exchange(suite, PAIR_CAPABILITY, PAIR_CIPHER)?;
                let credential = aes_decrypt(&self.shared, &encrypted_credential)?;
                self.verify_credential(&credential)?;
                self.pending = Zeroizing::new(derive(
                    &self.shared,
                    &joined(&[&self.nonce, &self.peer_nonce]),
                    PAIR_SALT,
                )?);
                self.state = 1;
                Ok(Some(
                    AuthFrame::PairClientFinished {
                        encrypted_credential: aes_encrypt(&self.shared, &self.own_credential()?)?,
                        encrypted_private_data: None,
                    }
                    .encode(),
                ))
            }
            (Mode::PairClient, 1, AuthFrame::PairServerFinished { encrypted_proof }) => {
                let proof = aes_decrypt(&self.pending, &encrypted_proof)?;
                let expected = joined(&[&self.shared, &self.peer_point]);
                ensure!(
                    bool::from(proof.as_slice().ct_eq(expected.as_slice())),
                    "account authentication completion proof mismatch"
                );
                self.key = Some(self.pending.clone());
                self.state = 2;
                Ok(None)
            }
            (Mode::PairServer, 0, AuthFrame::PairClientNotify { suite }) => {
                self.exchange(suite, PAIR_CAPABILITY, PAIR_CIPHER)?;
                self.pending = Zeroizing::new(derive(
                    &self.shared,
                    &joined(&[&self.peer_nonce, &self.nonce]),
                    PAIR_SALT,
                )?);
                self.state = 1;
                Ok(Some(
                    AuthFrame::PairServerNotify {
                        suite: self.suite(PAIR_CAPABILITY, PAIR_CIPHER),
                        encrypted_credential: aes_encrypt(&self.shared, &self.own_credential()?)?,
                    }
                    .encode(),
                ))
            }
            (
                Mode::PairServer,
                1,
                AuthFrame::PairClientFinished {
                    encrypted_credential,
                    encrypted_private_data,
                },
            ) => {
                let credential = aes_decrypt(&self.shared, &encrypted_credential)?;
                self.verify_credential(&credential)?;
                if let Some(private_data) = encrypted_private_data {
                    self.private_data =
                        Some(Zeroizing::new(aes_decrypt(&self.pending, &private_data)?));
                }
                self.key = Some(self.pending.clone());
                self.state = 2;
                Ok(Some(
                    AuthFrame::PairServerFinished {
                        encrypted_proof: aes_encrypt(
                            &self.pending,
                            &joined(&[&self.shared, &self.point]),
                        )?,
                    }
                    .encode(),
                ))
            }
            (_, _, _) => anyhow::bail!(
                "unexpected message in account authentication state {}",
                self.state
            ),
        }
    }

    fn handle_certificate(&mut self, frame: AuthFrame) -> Result<Option<Vec<u8>>> {
        match (self.state, frame) {
            (0, AuthFrame::CertificateNotify { suite, marker }) => {
                ensure!(
                    marker == 4,
                    "invalid cached certificate authentication type"
                );
                self.exchange(suite, CERTIFICATE_CAPABILITY, CERTIFICATE_CIPHER)?;
                let signature = self.signature(&joined(&[&self.point, &self.peer_point]))?;
                self.state = 1;
                Ok(Some(
                    AuthFrame::CertificateReply {
                        suite: self.suite(CERTIFICATE_CAPABILITY, CERTIFICATE_CIPHER),
                        encrypted_signature: aes_encrypt(&self.shared, &signature)?,
                    }
                    .encode(),
                ))
            }
            (
                1,
                AuthFrame::CertificateFinished {
                    encrypted_signature,
                    private_data,
                },
            ) => {
                let signature = aes_decrypt(&self.shared, &encrypted_signature)?;
                verify(
                    self.peer_key
                        .as_ref()
                        .context("missing paired peer public key")?,
                    &signature,
                    &joined(&[&self.peer_point, &self.point]),
                )?;
                self.pending = Zeroizing::new(derive(
                    &self.shared,
                    &joined(&[&self.peer_nonce, &self.nonce]),
                    AUTH_SALT,
                )?);
                if let Some(private_data) = private_data {
                    self.private_data =
                        Some(Zeroizing::new(aes_decrypt(&self.pending, &private_data)?));
                }
                self.key = Some(self.pending.clone());
                self.state = 2;
                Ok(Some(
                    AuthFrame::CertificateProof {
                        encrypted_proof: aes_encrypt(
                            &self.pending,
                            &joined(&[&self.shared, &self.point]),
                        )?,
                    }
                    .encode(),
                ))
            }
            (_, _) => anyhow::bail!(
                "unexpected message in cached certificate authentication state {}",
                self.state
            ),
        }
    }
}

fn derive(shared: &[u8], info: &[u8], salt: &str) -> Result<Vec<u8>> {
    let salt = hex::decode(salt)?;
    let mut key = vec![0; 32];
    hkdf::Hkdf::<Sha256>::new(Some(&salt), shared)
        .expand(info, &mut key)
        .map_err(|_| anyhow::anyhow!("HKDF derivation failed"))?;
    Ok(key)
}

fn verify(public: &VerifyingKey, signature: &[u8], data: &[u8]) -> Result<()> {
    let sig = DerSignature::from_bytes(signature)
        .map_err(|e| anyhow::anyhow!("invalid DER signature: {e}"))?;
    public
        .verify(data, &sig)
        .map_err(|e| anyhow::anyhow!("invalid account authentication signature: {e}"))?;
    Ok(())
}

fn joined(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(parts.iter().map(|part| part.len()).sum());
    for part in parts {
        out.extend_from_slice(part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p256_ecdh_and_aes_gcm_roundtrip() {
        let a = EphemeralSecret::generate();
        let b = EphemeralSecret::generate();
        let pa = PublicKey::from(&a).to_sec1_point(false).as_bytes().to_vec();
        let pb = PublicKey::from(&b).to_sec1_point(false).as_bytes().to_vec();
        let sa = a
            .diffie_hellman(&PublicKey::from_sec1_bytes(&pb).unwrap())
            .raw_secret_bytes()
            .to_vec();
        let sb = b
            .diffie_hellman(&PublicKey::from_sec1_bytes(&pa).unwrap())
            .raw_secret_bytes()
            .to_vec();
        assert_eq!(sa, sb);
        let key = derive(&sa, b"info", PAIR_SALT).unwrap();
        let enc = aes_encrypt(&key, b"hello-hyperconnect").unwrap();
        assert_eq!(aes_decrypt(&key, &enc).unwrap(), b"hello-hyperconnect");
    }
}
