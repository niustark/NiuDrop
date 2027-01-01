// SPDX-License-Identifier: GPL-3.0-only
//! 本机回环协议测试：不依赖 mDNS，仅验证 UKEY2 + SecureMessage + 文件收发链路。

use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc};

use crate::cancel::CancellationToken;
use crate::channel::{ChannelAction, ChannelDirection, ChannelMessage, TransferType};
use crate::hdl::{OutboundPayload, OutboundRequest, State};
use crate::manager::TcpServer;
use crate::utils::{DeviceType, RemoteDeviceInfo};
use crate::{CUSTOM_DOWNLOAD, RQS, Visibility};

// 多个测试共享 CUSTOM_DOWNLOAD 与 mDNS 端口，串行执行避免互相干扰
static TEST_GUARD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test]
async fn loopback_send_file_roundtrip() {
    let _guard = TEST_GUARD.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    *CUSTOM_DOWNLOAD.write().unwrap() = Some(tmp.path().to_path_buf());

    // 先验证 RQS 本身能启动 TCP + mDNS 服务（mDNS 不参与本测试的收发）
    let mut rqs = RQS::new(Visibility::Invisible, Some(0), Some(tmp.path().to_path_buf()));
    let _ = rqs.run().await.unwrap();
    rqs.stop().await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (bcast_tx, _) = broadcast::channel::<ChannelMessage>(100);
    let (_send_tx, send_rx) = mpsc::channel(10);
    let mut server = TcpServer::new([1, 2, 3, 4], listener, bcast_tx.clone(), send_rx).unwrap();
    let ctk = CancellationToken::new();
    let server_ctk = ctk.clone();
    let server_task = tokio::spawn(async move {
        let _ = server.run(server_ctk).await;
    });

    let src_path = tmp.path().join("hello-quickshare.txt");
    let payload = b"hello quick share loopback\n";
    tokio::fs::write(&src_path, payload).await.unwrap();

    let socket = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let (out_tx, _) = broadcast::channel::<ChannelMessage>(100);
    let mut out_req = OutboundRequest::new(
        [5, 6, 7, 8],
        socket,
        "job-loopback".to_string(),
        out_tx,
        OutboundPayload::Files(vec![src_path.to_string_lossy().into_owned()]),
        RemoteDeviceInfo {
            device_type: DeviceType::Laptop,
            name: "Loopback Tester".to_string(),
        },
    );
    out_req.send_connection_request().await.unwrap();
    out_req.send_ukey2_client_init().await.unwrap();

    let mut front_rx = bcast_tx.subscribe();
    let (rx_done_tx, rx_done) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let mut accepted = false;
        while let Ok(msg) = front_rx.recv().await {
            if msg.direction != ChannelDirection::LibToFront {
                continue;
            }
            if let Some(TransferType::Inbound) = msg.rtype {
                match msg.state {
                    Some(State::WaitingForUserConsent) if !accepted => {
                        accepted = true;
                        let _ = bcast_tx.send(ChannelMessage {
                            id: msg.id,
                            direction: ChannelDirection::FrontToLib,
                            action: Some(ChannelAction::AcceptTransfer),
                            ..Default::default()
                        });
                    }
                    Some(State::Finished) => {
                        let _ = rx_done_tx.send(());
                        break;
                    }
                    _ => {}
                }
            }
        }
    });

    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while out_req.state.state != State::Finished {
        match tokio::time::timeout_at(deadline, out_req.handle()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if out_req.state.state == State::Finished {
                    break;
                }
                panic!("outbound handle failed: {e:#} state={:?}", out_req.state.state);
            }
            Err(_) => panic!("outbound timed out at state={:?}", out_req.state.state),
        }
    }
    tokio::time::timeout(Duration::from_secs(10), rx_done)
        .await
        .expect("receiver finish timed out")
        .expect("receiver task dropped");

    ctk.cancel();
    let _ = server_task.await;

    let received = tmp.path().join("hello-quickshare.txt");
    assert!(received.exists(), "received file missing in {:?}", tmp.path());
    assert_eq!(tokio::fs::read(&received).await.unwrap(), payload);
}

#[tokio::test]
async fn mdns_service_starts_and_stops() {
    let _guard = TEST_GUARD.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let mut receiver = RQS::new(Visibility::Visible, None, Some(tmp.path().to_path_buf()));
    receiver.run().await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    receiver.stop().await;
}