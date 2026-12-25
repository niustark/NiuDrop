//! Typed Lyra physical/logical envelopes.
mod logical;
mod physical;

pub use logical::{
    AuthExchange, LogicalBody, LogicalClose, LogicalEnvelope, LogicalFrame, LogicalSync,
    ServiceRequest, ServiceResponse, decode_quick_peer_port, encode_user_info,
    make_service_request, make_service_response,
};
pub use physical::{PhysicalBody, PhysicalFrame, PhysicalHeartbeatAck, PhysicalSyncReply};

use crate::wire::lyra as pb;
use prost::Message as _;
use rand::RngCore;
use sha2::{Digest, Sha256};

pub fn uid_feature(uid: &str) -> Vec<u8> {
    let mut nonce = vec![0; 8];
    rand::thread_rng().fill_bytes(&mut nonce);
    let digest = Sha256::digest([nonce.clone(), Sha256::digest(uid.as_bytes()).to_vec()].concat());
    pb::UidFeature {
        nonce: Some(nonce),
        digest: Some(digest.to_vec()),
    }
    .encode_to_vec()
}
