//! Business service → physical link requirements.
//!
//! A missing required link fails immediately with a protocol-specific reason
//! instead of silently falling back to another medium.
use crate::{Result, protocol::service, transport::link::LinkKind};

/// MiShare error code used for a missing file-transfer link.
const MISHARE_P2P_CONFLICT: i32 = 36018;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkRequirement {
    Any,
    LanOrDirect,
}
impl LinkRequirement {
    fn accepts(self, kind: LinkKind) -> bool {
        match self {
            Self::Any => true,
            Self::LanOrDirect => matches!(kind, LinkKind::Lan | LinkKind::Direct),
        }
    }
    fn describe(self) -> &'static str {
        match self {
            Self::Any => "any link",
            Self::LanOrDirect => "LAN or Wi-Fi Direct link",
        }
    }
}

/// Selection order plus an optional hard requirement.
#[derive(Clone, Debug, Default)]
pub(crate) struct LinkPolicy {
    preferred: Vec<LinkKind>,
    required: Option<LinkRequirement>,
}
impl LinkPolicy {
    fn any() -> Self {
        Self::default()
    }
    pub(crate) fn accepts(&self, kind: LinkKind) -> bool {
        match self.required {
            Some(LinkRequirement::Any) | None => {
                self.preferred.is_empty() || self.preferred.contains(&kind)
            }
            Some(required) => required.accepts(kind),
        }
    }
    fn missing(&self) -> anyhow::Error {
        let requirement = self.required.unwrap_or(LinkRequirement::Any);
        match requirement {
            LinkRequirement::Any => anyhow::anyhow!("missing {}", requirement.describe()),
            LinkRequirement::LanOrDirect => {
                anyhow::anyhow!(
                    "missing {} ({MISHARE_P2P_CONFLICT})",
                    requirement.describe()
                )
            }
        }
    }
}

fn requirement(service: &str) -> LinkRequirement {
    if matches!(
        service,
        service::MISHARE_BASIC
            | service::MISHARE_TRANSFER
            | service::PC_MISHARE_BASIC
            | service::PC_MISHARE_TRANSFER
    ) {
        LinkRequirement::LanOrDirect
    } else {
        LinkRequirement::Any
    }
}

pub(crate) fn policy_for(service: &str) -> LinkPolicy {
    match requirement(service) {
        LinkRequirement::Any => LinkPolicy::any(),
        LinkRequirement::LanOrDirect => LinkPolicy {
            preferred: vec![LinkKind::Lan, LinkKind::Direct],
            required: Some(LinkRequirement::LanOrDirect),
        },
    }
}

/// Refuse a business operation whose required medium is absent.
pub(crate) fn check(service: &str, kind: LinkKind) -> Result<()> {
    let policy = policy_for(service);
    if policy.accepts(kind) {
        return Ok(());
    }
    Err(policy.missing())
}
