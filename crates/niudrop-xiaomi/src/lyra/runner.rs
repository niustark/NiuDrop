// SPDX-License-Identifier: GPL-2.0-only
use super::*;
use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent};
use crate::launch::LaunchOptions;
use session::Session;
use std::{collections::HashMap, net::IpAddr};
use tokio::task::JoinSet;
use transfer::Job;

fn app_data(s: &str) -> Option<(String, u16)> {
    let data = B64.decode(s.trim()).ok()?;
    if data.len() < 7 || matches!(data[2], 4 | 14 | 21) {
        return None;
    }
    let mut start = 7;
    if data.len() >= 9 && data[1] == 0x41 {
        start = 9
    } else {
        for (i, width) in [2, 2, 3].iter().enumerate() {
            if data[1] & (1 << i) != 0 {
                start += width
            }
        }
    }
    let mut b = data.get(start..)?;
    let mut name = String::new();
    let mut port = 0;
    while b.len() >= 2 {
        let k = b[0];
        let n = b[1] as usize;
        let val = b.get(2..n + 2)?;
        match k {
            2 => name = String::from_utf8_lossy(val).to_string(),
            10 if n >= 3 && val[0] & 1 != 0 => port = u16::from_be_bytes([val[1], val[2]]),
            _ => {}
        }
        b = &b[n + 2..]
    }
    (port != 0).then_some((name, port))
}
type Seen = (SocketAddrV4, String);
fn scan(local: Ipv4Addr, prefix: u8, seen: mpsc::Sender<Seen>) -> Result<()> {
    let mask = u32::MAX
        .checked_shl(32 - prefix.min(32) as u32)
        .unwrap_or(0);
    let mdns = ServiceDaemon::new()?;
    mdns.disable_interface(IfKind::All)?;
    mdns.enable_interface(IpAddr::V4(local))?;
    let kinds = ["_lyra-mdns._udp.local.", "_mi-connect._udp.local."];
    while !seen.is_closed() {
        let streams = [mdns.browse(kinds[0])?, mdns.browse(kinds[1])?];
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) && !seen.is_closed() {
            for rx in &streams {
                let Ok(ServiceEvent::ServiceResolved(info)) =
                    rx.recv_timeout(Duration::from_millis(200))
                else {
                    continue;
                };
                let Some((name, port)) = info.get_property_val_str("AppData").and_then(app_data)
                else {
                    continue;
                };
                for ip in info.get_addresses_v4() {
                    if ip == local
                        || ip.is_loopback()
                        || ip.is_unspecified()
                        || ip.is_multicast()
                        || ip.is_broadcast()
                        || (u32::from(ip) ^ u32::from(local)) & mask != 0
                    {
                        continue;
                    }
                    let _ = seen.try_send((
                        SocketAddrV4::new(ip, port),
                        if name.is_empty() {
                            ip.to_string()
                        } else {
                            name.clone()
                        },
                    ));
                }
            }
        }
        for k in kinds {
            mdns.stop_browse(k)?
        }
    }
    mdns.shutdown()?;
    Ok(())
}
/// 账号数据目录：与主程序一致，优先用安装目录下的 `data`，不可写时退回 `%LOCALAPPDATA%\NiuDrop`
fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    {
        let data = dir.join("data");
        if std::fs::create_dir_all(&data).is_ok() {
            let probe = data.join(".write-test");
            if std::fs::write(&probe, b"1").is_ok() {
                let _ = std::fs::remove_file(&probe);
                return Ok(data);
            }
        }
    }
    Ok(PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA missing")?).join("NiuDrop"))
}

fn load(rx: bool) -> Result<Account> {
    let root = data_dir()?;
    if rx && root.join("xiaomi-account-receive/device.json").is_file() {
        let a = Account::load(root.join("xiaomi-account-receive"))?;
        ensure(a.kind == 21, "invalid receiver identity")?;
        return Ok(a);
    }
    let a = Account::load(root.join("xiaomi-account"))?;
    ensure(!rx || a.kind == 21, "register receive identity first")?;
    Ok(a)
}
const SETUP: Duration = Duration::from_secs(55);
async fn transmit(job: Job, endpoint: SocketAddrV4, paths: Vec<PathBuf>) -> Result<&'static str> {
    let mut s = timeout(
        SETUP,
        Session::connect(load(false)?, job.local, endpoint, &job.name, false),
    )
    .await??;
    let media = timeout(SETUP, s.outbound()).await??;
    tokio::select! {r=job.send(media,paths)=>r,r=s.maintain()=>{r?;Err("Lyra ended".into())}}
}
async fn listen(
    job: &Job,
    ep: SocketAddrV4,
    account: Account,
    name: String,
    answer: watch::Receiver<Option<bool>>,
) -> Result<()> {
    let mut s = timeout(SETUP, Session::connect(account, job.local, ep, &name, true)).await??;
    let media = s.inbound().await?;
    emit(json!({"event":"busy","id":job.id,"on":true}));
    let result = tokio::select! {r=job.receive(media,answer)=>r,r=s.maintain()=>r.and_then(|_|Err("Lyra closed".into()))};
    match result {
        Ok(names) => emit(json!({"event":"stored","id":job.id,"folder":job.folder,"names":names})),
        Err(e) => emit(json!({"event":"lost","id":job.id,"reason":e.to_string()})),
    }
    Ok(())
}
struct Peer {
    ep: SocketAddrV4,
    name: String,
    seen: Option<Instant>,
    retry: Instant,
    began: Instant,
    waiting: bool,
}
impl Peer {
    // Expire the radar entry once, not the live receiver. A later mDNS
    // announcement must reuse that receiver rather than starting a second one.
    fn expire(&mut self, now: Instant) -> bool {
        if self.seen.is_some_and(|t| now.duration_since(t) > Duration::from_secs(65)) {
            self.seen = None;
            return true;
        }
        false
    }
}
struct Pending {
    answer: watch::Sender<Option<bool>>,
    cancel: watch::Sender<bool>,
}
pub async fn run(opts: LaunchOptions) -> Result<()> {
    let local: Ipv4Addr = opts.address.parse()?;
    let (seen, mut updates) = mpsc::channel(64);
    let prefix = opts.prefix;
    std::thread::spawn(move || {
        if let Err(e) = scan(local, prefix, seen) {
            eprintln!("Lyra mDNS: {e}")
        }
    });
    let (input, mut commands) = mpsc::channel(32);
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::stdin()
            .lock()
            .lines()
            .map_while(std::result::Result::ok)
        {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if input.blocking_send(v).is_err() {
                    break;
                }
            }
        }
    });
    let mut peers = HashMap::<String, Peer>::new();
    let mut jobs = HashMap::<String, Pending>::new();
    let mut tasks = JoinSet::<(String, String)>::new();
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    loop {
        tokio::select! {
           Some((ep,name))=updates.recv()=>{
               let id=format!("mlx:{ep}");
               if peers.len()>=64&&!peers.contains_key(&id){continue}
               emit(json!({"event":"peer","protocol":"xiaomi-lyra","id":id,"name":name,"model":"Xiaomi HyperOS","address":ep.ip()}));
               let p=peers.entry(id).or_insert_with(||Peer{ep,name:name.clone(),seen:None,retry:Instant::now(),began:Instant::now(),waiting:false});
               p.seen=Some(Instant::now());p.name=name;
           },
           Some(task)=tasks.join_next()=>{
               let (id,peer)=task?;jobs.remove(&id);
               if let Some(p)=peers.get_mut(&peer){
                   // A phone that let us in can send again at once; one that refused gets a pause.
                   let pause=if p.began.elapsed()>Duration::from_secs(10){0}else{15};
                   p.waiting=false;p.retry=Instant::now()+Duration::from_secs(pause)
               }
           },
           _=tick.tick()=>{
               peers.retain(|id,p|{
                   if p.expire(Instant::now()) { emit(json!({"event":"peer_gone","id":id})); }
                   p.seen.is_some() || p.waiting
               });
               for (peer,p) in &mut peers{
                   if p.waiting||p.retry>Instant::now()||tasks.len()>=12{continue}
                   let Ok(account)=load(true) else{break};
                   p.waiting=true;p.began=Instant::now();
                   let id=format!("xlyra:{}",uuid::Uuid::new_v4());
                   let job=Job{id:id.clone(),local,peer:*p.ep.ip(),name:p.name.clone(),folder:opts.save_folder.clone().into()};
                   let (answer,decision)=watch::channel(None);let (cancel,mut stop)=watch::channel(false);
                   jobs.insert(id.clone(),Pending{answer,cancel});
                   let ep=p.ep;let name=opts.device_name.clone();let peer=peer.clone();
                   tasks.spawn(async move{
                       tokio::select!{
                           r=listen(&job,ep,account,name,decision)=>if let Err(e)=r{eprintln!("Lyra receiver {ep}: {e}")},
                           _=stop.changed()=>emit(json!({"event":"lost","id":id,"reason":"cancelled"}))
                       }
                       emit(json!({"event":"busy","id":id,"on":false}));
                       (id,peer)
                   });
               }
           },
           command=commands.recv()=>{
               let Some(v)=command else{break};
               let id=v["id"].as_str().unwrap_or_default().to_owned();
               match v["do"].as_str().unwrap_or_default(){
                   "quit"=>break,
                   "answer"=>if let Some(job)=jobs.get(&id){job.answer.send_if_modified(|state|{if state.is_some(){false}else{*state=Some(v["accept"]==true);true}});},
                   "cancel"=>if let Some(job)=jobs.get(&id){let _=job.cancel.send(true);},
                   "send"=>{
                       let paths=serde_json::from_value::<Vec<PathBuf>>(v["files"].clone()).unwrap_or_default();
                       let peer=peers.get(v["peer"].as_str().unwrap_or_default());
                       let Some(p)=peer.filter(|p|p.seen.is_some()&&!paths.is_empty()&&!jobs.contains_key(&id)&&tasks.len()<24) else{
                           emit(json!({"event":"send","id":id,"state":"failed","reason":"Lyra peer or files unavailable"}));continue
                       };
                       let ep=p.ep;let job=Job{id:id.clone(),local,peer:*ep.ip(),name:opts.device_name.clone(),folder:PathBuf::new()};
                       let (cancel,mut stop)=watch::channel(false);
                       jobs.insert(id.clone(),Pending{cancel,answer:watch::channel(None).0});
                       tasks.spawn(async move{
                           emit(json!({"event":"send","id":id,"state":"asking"}));
                           let result=tokio::select!{r=transmit(job,ep,paths)=>r,_=stop.changed()=>Ok("cancelled")};
                           match result{
                               Ok(state)=>emit(json!({"event":"send","id":id,"state":state})),
                               Err(e)=>emit(json!({"event":"send","id":id,"state":"failed","reason":e.to_string()}))
                           }
                           (id,String::new())
                       });
                   },
                   _=>{}
               }
           }
        }
    }
    tasks.shutdown().await;
    Ok(())
}
#[test]
fn a_missed_advertisement_keeps_the_receiver() {
    let now = Instant::now();
    let mut peer = Peer {
        ep: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 1234),
        name: String::new(),
        seen: Some(now),
        retry: now,
        began: now,
        waiting: true,
    };
    assert!(!peer.expire(now + Duration::from_secs(65)));
    let later = now + Duration::from_secs(66);
    assert!(peer.expire(later));
    assert!(peer.waiting && peer.seen.is_none());
    assert!(!peer.expire(later));
    peer.seen = Some(later);
    assert!(peer.waiting && !peer.expire(later));
}

#[test]
fn advertisement() {
    let data="AkEBU4pAH7A2AAnZP7cFBwEHFiAKAwGl5gECASAjACMCu/8CHnVzZXItMDAwNDLnmoRYaWFvbWkgMTcgUHJvIE1heCYAJgUEIOC5XA==";
    assert_eq!(
        app_data(data),
        Some(("user-00042的Xiaomi 17 Pro Max".into(), 42470))
    );
    assert!(app_data(&data[..42]).is_none())
}
