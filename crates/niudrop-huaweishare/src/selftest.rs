// SPDX-License-Identifier: GPL-3.0-only
// Huawei Share worker for NiuDrop.
// Loopback self-test rewritten for NiuDrop on 2026-12-23, based on the same
// public share flow described by anDrop (https://github.com/TakeruF/androp).
//! End-to-end loopback validation without any LAN discovery.

use crate::{files, identity::Identity, receive, send};
use std::{
    future::pending,
    io,
    net::{Ipv4Addr, SocketAddrV4},
    path::Path,
    time::Duration,
};
use tokio::{net::TcpListener, time::timeout};

const SAMPLE_LEN: usize = 100_000;

fn prepare_fixture(root: &Path) -> io::Result<(Vec<std::path::PathBuf>, Vec<std::path::PathBuf>)> {
    let outbox = root.join("outbox");
    let inbox = root.join("inbox");
    std::fs::create_dir(&outbox)?;
    std::fs::create_dir(&inbox)?;
    let first = outbox.join("sample-photo.jpg");
    let second = outbox.join("notes.bin");
    let patterned: Vec<u8> = (0..SAMPLE_LEN).map(|index| (index % 251) as u8).collect();
    std::fs::write(&first, patterned)?;
    std::fs::write(&second, b"attachment")?;
    Ok((vec![first, second], vec![inbox]))
}

async fn one_round(accept: bool) -> io::Result<()> {
    let workspace = tempfile::tempdir()?;
    let (sources, inboxes) = prepare_fixture(workspace.path())?;
    let inbox = &inboxes[0];
    let staged = files::outgoing(&sources)?;
    let sender_identity = Identity::generate()?;
    let receiver_identity = Identity::generate()?;
    let loopback = Ipv4Addr::LOCALHOST;

    let listener = TcpListener::bind((loopback, 0)).await?;
    let destination = SocketAddrV4::new(loopback, listener.local_addr()?.port());
    let outbound = send::Job {
        me: &sender_identity,
        name: "Loopback sender",
        local: loopback,
        to: destination,
        files: &staged,
    };
    let inbound = receive::Job {
        me: &receiver_identity,
        name: "Loopback receiver",
        local: loopback,
        phone: loopback,
        folder: inbox,
    };

    let receiving = async {
        let (connection, _) = listener.accept().await?;
        receive::receive(
            &inbound,
            connection,
            pending(),
            |count, bytes| async move {
                assert_eq!((count, bytes), (2, SAMPLE_LEN as u64 + 10));
                accept
            },
            |_, _| {},
        )
        .await
    };

    let both = async { tokio::join!(send::send(&outbound, pending(), |_| {}), receiving) };
    let (delivery, reception) = timeout(Duration::from_secs(45), both)
        .await
        .map_err(|_| io::Error::other("Huawei loopback self-test timed out"))?;
    let delivery = delivery?;
    let stored = reception?;

    if accept {
        if delivery != send::Sent::Delivered {
            return Err(io::Error::other("sender did not report Delivered"));
        }
        let written = match stored {
            receive::Outcome::Received(paths) => paths,
            other => {
                return Err(io::Error::other(format!(
                    "receiver stored nothing: {other:?}"
                )));
            }
        };
        if written.len() != sources.len() {
            return Err(io::Error::other("receiver stored wrong file count"));
        }
        for original in &sources {
            let name = original.file_name().unwrap();
            let arrived = inbox.join(name);
            if std::fs::read(original)? != std::fs::read(&arrived)? {
                return Err(io::Error::other("received bytes differ from source"));
            }
        }
    } else {
        if delivery != send::Sent::Declined {
            return Err(io::Error::other("sender did not report Declined"));
        }
        if !matches!(stored, receive::Outcome::Cancelled)
            || std::fs::read_dir(inbox)?.next().is_some()
        {
            return Err(io::Error::other("declined transfer wrote files"));
        }
    }
    Ok(())
}

pub async fn run() -> io::Result<()> {
    one_round(false).await?;
    one_round(true).await
}

#[tokio::test]
async fn loopback_decline_then_deliver() {
    run().await.unwrap();
}