// SPDX-License-Identifier: GPL-3.0-only
// Huawei Share worker for NiuDrop.
// Loopback peer example rewritten for NiuDrop on 2026-12-23.
//! Loopback test peer driven from the console: `interop tx|rx <identity> <accept|reject> ...`.
//! No LAN discovery is performed.

use niudrop_huaweishare::{files, identity::Identity, receive, send};
use std::{
    env,
    future::pending,
    io::{self, Write},
    net::{Ipv4Addr, SocketAddrV4},
    path::PathBuf,
};
use tokio::net::TcpListener;

const PEER_NAME: &str = "NiuDrop loopback";

fn usage() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "usage: interop tx <identity.pem> <accept|reject> <port> <files...> | rx <identity.pem> <accept|reject> <folder>",
    )
}

fn wants_accept(text: &str) -> io::Result<bool> {
    match text {
        "accept" => Ok(true),
        "reject" | "decline" => Ok(false),
        other => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("expected accept or reject, got {other}"),
        )),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let argv: Vec<String> = env::args().collect();
    if argv.len() < 4 {
        return Err(usage().into());
    }
    let role = argv[1].as_str();
    let identity = Identity::load(&PathBuf::from(&argv[2]))?;
    let accept = wants_accept(&argv[3])?;
    let local = Ipv4Addr::new(127, 0, 0, 2);
    let phone = Ipv4Addr::LOCALHOST;

    match role {
        "rx" => {
            let folder = PathBuf::from(argv.get(4).ok_or_else(usage)?);
            let listener = TcpListener::bind((local, 0)).await?;
            println!("{}", listener.local_addr()?.port());
            io::stdout().flush()?;
            let (stream, source) = listener.accept().await?;
            if source.ip() != phone {
                return Err(format!("unexpected peer address {}", source.ip()).into());
            }
            let processor = receive::Job {
                me: &identity,
                name: PEER_NAME,
                local,
                phone,
                folder: &folder,
            };
            let mut prompt_seen = false;
            let outcome = receive::receive(
                &processor,
                stream,
                pending(),
                |count, size| {
                    eprintln!("incoming batch: {count} file(s), {size} bytes");
                    prompt_seen = true;
                    async move { accept }
                },
                |_, _| {},
            )
            .await?;
            if !prompt_seen {
                return Err("receiver never asked for confirmation".into());
            }
            if matches!(outcome, receive::Outcome::Received(_)) != accept {
                return Err("receiver result does not match decision".into());
            }
        }
        "tx" => {
            if argv.len() < 6 {
                return Err(usage().into());
            }
            let target_port: u16 = argv[4].parse()?;
            let sources: Vec<PathBuf> = argv[5..].iter().map(PathBuf::from).collect();
            let staged = files::outgoing(&sources)?;
            let processor = send::Job {
                me: &identity,
                name: PEER_NAME,
                local,
                to: SocketAddrV4::new(phone, target_port),
                files: &staged,
            };
            let sent = send::send(&processor, pending(), |_| {}).await?;
            let expected = if accept {
                send::Sent::Delivered
            } else {
                send::Sent::Declined
            };
            if sent != expected {
                return Err(format!("unexpected send result: {sent:?}").into());
            }
        }
        _ => return Err(usage().into()),
    }
    Ok(())
}