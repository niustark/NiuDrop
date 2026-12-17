// SPDX-License-Identifier: GPL-2.0-only
use super::*;
use std::io::{self, Write};
struct Output(std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>);
impl Write for Output {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().push(b.to_vec());
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub struct Link {
    pub port: u16,
    sender: mpsc::Sender<Vec<u8>>,
    reader: mpsc::Receiver<Vec<u8>>,
}
impl Link {
    pub async fn connect(ip: Ipv4Addr, peer: SocketAddrV4) -> Result<Self> {
        let s = UdpSocket::bind((ip, 0)).await?;
        s.connect(peer).await?;
        Self::start(s, None)
    }
    pub async fn accept(s: UdpSocket, peer: Ipv4Addr) -> Result<Self> {
        let mut buf = vec![0u8; 65536];
        loop {
            let (n, a) = s.recv_from(&mut buf).await?;
            if a.ip() != peer || n < 24 || buf[..4] != 0x12345678u32.to_le_bytes() {
                continue;
            }
            s.connect(a).await?;
            buf.truncate(n);
            return Self::start(s, Some(buf));
        }
    }
    fn start(s: UdpSocket, first: Option<Vec<u8>>) -> Result<Self> {
        let port = s.local_addr()?.port();
        let (sender, tx) = mpsc::channel(128);
        let (rx, reader) = mpsc::channel(128);
        tokio::spawn(async move {
            if let Err(e) = pump(s, first, tx, rx).await {
                eprintln!("Lyra KCP: {e}")
            }
        });
        Ok(Self {
            port,
            sender,
            reader,
        })
    }
    pub async fn send(&self, b: Vec<u8>) -> Result<()> {
        self.sender.send(b).await.map_err(|_| "link stopped")?;
        Ok(())
    }
    pub async fn recv(&mut self) -> Result<Vec<u8>> {
        Ok(self.reader.recv().await.ok_or("Lyra connection closed")?)
    }
}
async fn pump(
    socket: UdpSocket,
    first: Option<Vec<u8>>,
    mut tx: mpsc::Receiver<Vec<u8>>,
    rx: mpsc::Sender<Vec<u8>>,
) -> Result<()> {
    let output = Arc::default();
    let mut k = kcp::Kcp::new(0x12345678, Output(Arc::clone(&output)));
    k.set_nodelay(true, 10, 2, true);
    k.set_wndsize(4096, 4096);
    let start = Instant::now();
    k.update(0)?;
    let mut tick = tokio::time::interval(Duration::from_millis(10));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut buf = vec![0; 65536];
    let mut closed = None;
    if let Some(packet) = first {
        k.input(&packet)?;
    }
    loop {
        k.update(start.elapsed().as_millis() as u32)?;
        while let Ok(n) = k.peeksize() {
            ensure(n <= 256 * 1024, "oversize KCP packet")?;
            let mut data = vec![0; n];
            k.recv(&mut data)?;
            if !rx.is_closed() {
                rx.try_send(data).map_err(|_| "KCP consumer stalled")?
            }
        }
        let packets = std::mem::take(&mut *output.lock().unwrap());
        for b in packets {
            socket.send(&b).await?;
        }
        if k.is_dead_link() || closed.is_some_and(|d| Instant::now() > d || k.wait_snd() == 0) {
            return Ok(());
        }
        tokio::select! {
        m=tx.recv(),if closed.is_none()&&k.wait_snd()<256=>match m{
        Some(data)=>{k.send(&data)?;k.flush()?;},
        None=>closed=Some(Instant::now()+Duration::from_secs(1))
        },
        n=socket.recv(&mut buf)=>{let n=n?;k.input(&buf[..n])?;},
        _=tick.tick()=>{}
        }
    }
}
#[cfg(test)]
#[tokio::test]
async fn segmented_messages() -> Result<()> {
    let ip = Ipv4Addr::LOCALHOST;
    let s = UdpSocket::bind((ip, 0)).await?;
    let mut a = Link::connect(ip, SocketAddrV4::new(ip, s.local_addr()?.port())).await?;
    a.send(vec![17; 62000]).await?;
    let mut b = timeout(Duration::from_secs(3), Link::accept(s, ip)).await??;
    assert_eq!(
        timeout(Duration::from_secs(5), b.recv()).await??,
        vec![17; 62000]
    );
    b.send(vec![1, 2, 3]).await?;
    assert_eq!(
        timeout(Duration::from_secs(5), a.recv()).await??,
        vec![1, 2, 3]
    );
    Ok(())
}
