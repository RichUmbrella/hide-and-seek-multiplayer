//! Lobbies of up to 4 players over the internet, peer to peer, with no server of our own.
//!
//! The host's network identity is derived from the lobby code, so a joiner who knows the code can
//! look the host up through iroh's public discovery. iroh punches through NAT and falls back to
//! its public relays. Everyone connects to the host, who forwards traffic.
//!
//! shortcut: the code is the only secret, so anyone who has or guesses it (1 in 33 million) can join
//! or pose as that host. Move to a lobby service with random keys if lobbies ever need privacy.
use iroh::{endpoint::{presets, Connection, QuicTransportConfig, RecvStream, SendStream}, Endpoint, SecretKey};
use serde::{Deserialize, Serialize};
use std::{sync::{atomic::{AtomicUsize, Ordering::Relaxed}, mpsc as std_mpsc, Arc, Mutex}, time::{Duration, Instant}};
use tokio::{sync::mpsc, time::timeout};

pub const MAX_PLAYERS: usize = 4;
/// How long a dropped player's slot is kept, and how long that player keeps retrying.
pub const REJOIN: Duration = Duration::from_secs(60);
const ALPN: &[u8] = b"hns-mp/2";
const MAX_FRAME: usize = 8 << 20; // room for a player's save
const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789"; // no 0/O or 1/I

type Error = Box<dyn std::error::Error + Send + Sync>;
type Token = [u8; 16];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Member { pub slot: u8, pub name: String, pub connected: bool }

#[derive(Debug, PartialEq)]
pub enum Event {
    /// The lobby can be joined now.
    Hosting { code: String },
    /// We are in, or back in after a drop.
    Joined { slot: u8 },
    Roster(Vec<Member>),
    Data { from: u8, bytes: Vec<u8> },
    /// Connection lost, retrying.
    Reconnecting,
    /// The session is over.
    Closed(String),
}

#[derive(Serialize, Deserialize)]
enum Msg {
    Hello { token: Token, name: String },
    Welcome { slot: u8 },
    Reject(String),
    Roster(Vec<Member>),
    Data { from: u8, bytes: Vec<u8> },
    /// Joiner to host, not passed on.
    Private(Vec<u8>),
}

enum Cmd { Reliable(Vec<u8>), To(u8, Vec<u8>), Fast(Vec<u8>), Limit(usize) }

/// A running session. Dropping it leaves the lobby.
pub struct Session { cmd: mpsc::UnboundedSender<Cmd>, events: std_mpsc::Receiver<Event> }

impl Session {
    pub fn host(name: &str) -> Self {
        let (code, name) = (new_code(), clean_name(name));
        Self::run(move |cmd, ev| host(code, name, cmd, ev))
    }
    /// Fails only if `code` cannot be a lobby code.
    pub fn join(code: &str, name: &str) -> Result<Self, &'static str> {
        let code = normalize(code).ok_or("Codes are 5 letters or numbers")?;
        let name = clean_name(name);
        Ok(Self::run(move |cmd, ev| join(code, name, cmd, ev)))
    }
    /// Ordered and guaranteed. The host reaches everyone, a joiner reaches everyone else.
    pub fn send(&self, bytes: Vec<u8>) { let _ = self.cmd.send(Cmd::Reliable(bytes)); }
    /// Like `send`, to one player. A joiner can only reach the host, slot 0.
    pub fn send_to(&self, slot: u8, bytes: Vec<u8>) { let _ = self.cmd.send(Cmd::To(slot, bytes)); }
    /// May be lost or reordered. Keep under about 1 KB. For positions.
    pub fn send_fast(&self, bytes: Vec<u8>) { let _ = self.cmd.send(Cmd::Fast(bytes)); }
    /// Host only: how many players may be in the lobby, the host included. Nobody is removed.
    pub fn set_limit(&self, n: u8) { let _ = self.cmd.send(Cmd::Limit(n as usize)); }
    /// Never blocks.
    pub fn poll(&self) -> Option<Event> { self.events.try_recv().ok() }

    fn run<F>(f: impl FnOnce(mpsc::UnboundedReceiver<Cmd>, Events) -> F + Send + 'static) -> Self
    where F: std::future::Future<Output = Result<(), Error>> {
        let (cmd, crx) = mpsc::unbounded_channel();
        let (etx, events) = std_mpsc::channel();
        std::thread::spawn(move || {
            let r = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()
                .map_err(Error::from).and_then(|rt| rt.block_on(f(crx, etx.clone())));
            let _ = etx.send(Event::Closed(r.err().map_or("Left the lobby".into(), |e| e.to_string())));
        });
        Session { cmd, events }
    }
}

type Events = std_mpsc::Sender<Event>;

pub fn random_id() -> u128 { u128::from_le_bytes(SecretKey::generate().to_bytes()[..16].try_into().expect("16 bytes")) }

fn new_code() -> String {
    SecretKey::generate().to_bytes()[..5].iter().map(|b| ALPHABET[*b as usize % 32] as char).collect()
}

/// Accepts lower case and stray spaces.
pub fn normalize(code: &str) -> Option<String> {
    let c: String = code.trim().to_ascii_uppercase();
    (c.len() == 5 && c.bytes().all(|b| ALPHABET.contains(&b))).then_some(c)
}

pub fn clean_name(n: &str) -> String {
    let n: String = n.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(16).collect();
    if n.is_empty() { "Player".into() } else { n }
}

fn key(code: &str) -> SecretKey {
    SecretKey::from_bytes(&blake3::derive_key("hide-and-seek-multiplayer lobby v1", code.as_bytes()))
}

/// Notices a dead connection in 8 seconds instead of 30.
fn transport() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .max_idle_timeout(Some(Duration::from_secs(8).try_into().expect("small duration")))
        .keep_alive_interval(Duration::from_secs(2))
        .build()
}

async fn write(s: &mut SendStream, m: &Msg) -> Result<(), Error> {
    let b = postcard::to_stdvec(m)?;
    s.write_all(&(b.len() as u32).to_le_bytes()).await?;
    Ok(s.write_all(&b).await?)
}

async fn read(r: &mut RecvStream) -> Result<Msg, Error> {
    let mut n = [0; 4];
    r.read_exact(&mut n).await?;
    let n = u32::from_le_bytes(n) as usize;
    if n > MAX_FRAME { return Err("message too large".into()) }
    let mut b = vec![0; n];
    r.read_exact(&mut b).await?;
    Ok(postcard::from_bytes(&b)?)
}

struct Slot { token: Token, name: String, link: Option<(Connection, mpsc::Sender<Arc<Msg>>)>, gone: Instant }

#[derive(Clone)]
struct Lobby { limit: Arc<AtomicUsize>, name: String, slots: Arc<Mutex<[Option<Slot>; MAX_PLAYERS - 1]>>, ev: Events }

impl Lobby {
    /// Sends to every joiner except `skip`. A joiner too slow to keep up is dropped and can rejoin.
    fn reliable(&self, m: Msg, skip: u8) {
        let m = Arc::new(m);
        for (i, s) in self.slots.lock().unwrap().iter().enumerate() {
            if let Some(Slot { link: Some((c, tx)), .. }) = s {
                if i as u8 + 1 != skip && tx.try_send(m.clone()).is_err() { c.close(1u32.into(), b"too slow") }
            }
        }
    }
    fn to(&self, slot: u8, bytes: Vec<u8>) {
        if let Some(Some(Slot { link: Some((c, tx)), .. })) = self.slots.lock().unwrap().get((slot as usize).wrapping_sub(1)) {
            if tx.try_send(Arc::new(Msg::Data { from: 0, bytes })).is_err() { c.close(1u32.into(), b"too slow") }
        }
    }
    fn fast(&self, from: u8, bytes: &[u8]) {
        let d: Vec<u8> = [&[from], bytes].concat();
        for (i, s) in self.slots.lock().unwrap().iter().enumerate() {
            if let Some(Slot { link: Some((c, _)), .. }) = s {
                if i as u8 + 1 != from { let _ = c.send_datagram(d.clone().into()); }
            }
        }
    }
    fn roster(&self) {
        let mut r = vec![Member { slot: 0, name: self.name.clone(), connected: true }];
        r.extend(self.slots.lock().unwrap().iter().enumerate().filter_map(|(i, s)| s.as_ref().map(|s|
            Member { slot: i as u8 + 1, name: s.name.clone(), connected: s.link.is_some() })));
        let _ = self.ev.send(Event::Roster(r.clone()));
        self.reliable(Msg::Roster(r), 0);
    }
    /// The same token gets its old slot back.
    fn admit(&self, token: Token, name: String, c: &Connection, tx: mpsc::Sender<Arc<Msg>>) -> Option<u8> {
        let mut s = self.slots.lock().unwrap();
        let i = s.iter().position(|s| s.as_ref().is_some_and(|s| s.token == token))
            .or_else(|| s.iter().position(Option::is_none).filter(|_| s.iter().flatten().count() + 1 < self.limit.load(Relaxed)))?;
        // Queued under the lock, so nothing can be sent to this joiner before its welcome.
        let _ = tx.try_send(Arc::new(Msg::Welcome { slot: i as u8 + 1 }));
        let old = s[i].replace(Slot { token, name, link: Some((c.clone(), tx)), gone: Instant::now() });
        if let Some((c, _)) = old.and_then(|o| o.link) { c.close(2u32.into(), b"replaced") }
        Some(i as u8 + 1)
    }
    fn dropped(&self, slot: u8, c: &Connection) {
        if let Some(s) = &mut self.slots.lock().unwrap()[slot as usize - 1] {
            // A rejoin may already have replaced this connection.
            if s.link.as_ref().is_some_and(|l| l.0.stable_id() == c.stable_id()) { s.link = None; s.gone = Instant::now() }
        }
    }
    fn expire(&self) -> bool {
        let mut any = false;
        for s in self.slots.lock().unwrap().iter_mut() {
            if s.as_ref().is_some_and(|s| s.link.is_none() && s.gone.elapsed() > REJOIN) { *s = None; any = true }
        }
        any
    }
    async fn serve(self, c: Connection) -> Result<(), Error> {
        let (mut tx, mut rx) = timeout(Duration::from_secs(10), c.accept_bi()).await??;
        let Msg::Hello { token, name } = timeout(Duration::from_secs(10), read(&mut rx)).await?? else { return Err("bad hello".into()) };
        let (q, mut qr) = mpsc::channel::<Arc<Msg>>(1024);
        let Some(slot) = self.admit(token, clean_name(&name), &c, q) else {
            write(&mut tx, &Msg::Reject("This lobby is full".into())).await?;
            tx.finish()?;
            let _ = timeout(Duration::from_secs(5), c.closed()).await;
            return Ok(());
        };
        self.roster();
        let out = async { while let Some(m) = qr.recv().await { write(&mut tx, &m).await? } Ok::<_, Error>(()) };
        let reliable = async {
            loop {
                match read(&mut rx).await? {
                    Msg::Data { bytes, .. } => {
                        let _ = self.ev.send(Event::Data { from: slot, bytes: bytes.clone() });
                        self.reliable(Msg::Data { from: slot, bytes }, slot);
                    }
                    Msg::Private(bytes) => { let _ = self.ev.send(Event::Data { from: slot, bytes }); }
                    _ => {}
                }
            }
            #[allow(unreachable_code)] Ok::<(), Error>(())
        };
        let fast = async {
            loop {
                let d = c.read_datagram().await?;
                if d.len() < 2 { continue }
                let _ = self.ev.send(Event::Data { from: slot, bytes: d[1..].to_vec() });
                self.fast(slot, &d[1..]); // never trust the sender's own slot byte
            }
            #[allow(unreachable_code)] Ok::<(), Error>(())
        };
        let r = tokio::select! { r = out => r, r = reliable => r, r = fast => r };
        c.close(0u32.into(), b"");
        self.dropped(slot, &c);
        self.roster();
        r
    }
}

async fn host(code: String, name: String, mut cmd: mpsc::UnboundedReceiver<Cmd>, ev: Events) -> Result<(), Error> {
    let ep = Endpoint::builder(presets::N0).secret_key(key(&code)).alpns(vec![ALPN.to_vec()]).transport_config(transport()).bind().await?;
    timeout(Duration::from_secs(30), ep.online()).await.map_err(|_| "No internet connection")?;
    let _ = ev.send(Event::Hosting { code });
    let l = Lobby { limit: Arc::new(AtomicUsize::new(MAX_PLAYERS)), name, slots: Default::default(), ev };
    l.roster();
    let mut sweep = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            c = cmd.recv() => match c {
                Some(Cmd::Reliable(bytes)) => l.reliable(Msg::Data { from: 0, bytes }, 0),
                Some(Cmd::To(slot, bytes)) => l.to(slot, bytes),
                Some(Cmd::Fast(b)) => l.fast(0, &b),
                Some(Cmd::Limit(n)) => l.limit.store(n, Relaxed),
                None => break,
            },
            i = ep.accept() => {
                let Some(i) = i else { break };
                let l = l.clone();
                tokio::spawn(async move { if let Ok(c) = i.await { let _ = l.serve(c).await; } });
            }
            _ = sweep.tick() => if l.expire() { l.roster() },
        }
    }
    for s in l.slots.lock().unwrap().iter().flatten() {
        if let Some((c, _)) = &s.link { c.close(3u32.into(), b"host left") }
    }
    ep.close().await;
    Ok(())
}

enum End { Left, Final(String), Lost }

async fn join(code: String, name: String, mut cmd: mpsc::UnboundedReceiver<Cmd>, ev: Events) -> Result<(), Error> {
    let ep = Endpoint::builder(presets::N0).transport_config(transport()).bind().await?;
    let token: Token = SecretKey::generate().to_bytes()[..16].try_into()?;
    let host = key(&code).public();
    let (mut was_in, mut lost) = (false, Instant::now());
    let r = loop {
        let conn = tokio::select! {
            c = timeout(Duration::from_secs(15), ep.connect(host, ALPN)) => c,
            _ = async { while cmd.recv().await.is_some() {} } => break Ok(()), // left while connecting
        };
        if let Ok(Ok(c)) = conn {
            let before = was_in;
            match client(&c, token, &name, &mut cmd, &ev, &mut was_in).await {
                Ok(End::Left) => { c.close(0u32.into(), b"left"); break Ok(()) }
                Ok(End::Final(why)) => break Err(why.into()),
                _ => c.close(0u32.into(), b""),
            }
            if was_in { lost = Instant::now(); let _ = ev.send(Event::Reconnecting); }
            else if !before { break Err("Could not join that lobby".into()) }
        } else if !was_in { break Err("No lobby found with that code".into()) }
        if lost.elapsed() > REJOIN { break Err("Lost connection to the host".into()) }
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    ep.close().await;
    r
}

async fn client(c: &Connection, token: Token, name: &str, cmd: &mut mpsc::UnboundedReceiver<Cmd>, ev: &Events, was_in: &mut bool) -> Result<End, Error> {
    let (mut tx, mut rx) = c.open_bi().await?;
    write(&mut tx, &Msg::Hello { token, name: name.into() }).await?;
    match timeout(Duration::from_secs(10), read(&mut rx)).await?? {
        Msg::Welcome { slot } => { *was_in = true; let _ = ev.send(Event::Joined { slot }); }
        Msg::Reject(why) => return Ok(End::Final(why)),
        _ => return Err("bad welcome".into()),
    }
    // `read` is not cancel safe, so it gets its own future that lives across loop turns.
    let incoming = async {
        loop {
            let e = match read(&mut rx).await {
                Ok(Msg::Data { from, bytes }) => Event::Data { from, bytes },
                Ok(Msg::Roster(r)) => Event::Roster(r),
                Ok(_) => continue,
                Err(_) => break,
            };
            let _ = ev.send(e);
        }
    };
    let fast = async {
        while let Ok(d) = c.read_datagram().await {
            if d.len() > 1 { let _ = ev.send(Event::Data { from: d[0], bytes: d[1..].to_vec() }); }
        }
    };
    let out = async {
        loop {
            match cmd.recv().await {
                Some(Cmd::Reliable(bytes)) => if write(&mut tx, &Msg::Data { from: 0, bytes }).await.is_err() { break End::Lost },
                Some(Cmd::Fast(b)) => { let _ = c.send_datagram([&[0], &b[..]].concat().into()); }
                Some(Cmd::To(_, b)) => if write(&mut tx, &Msg::Private(b)).await.is_err() { break End::Lost },
                Some(Cmd::Limit(_)) => {}
                None => break End::Left,
            }
        }
    };
    let end = tokio::select! { _ = incoming => End::Lost, _ = fast => End::Lost, e = out => e };
    if let Some(iroh::endpoint::ConnectionError::ApplicationClosed(a)) = c.close_reason() {
        if a.error_code == 3u32.into() { return Ok(End::Final("The host closed the lobby".into())) }
    }
    Ok(end)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codes_and_names() {
        let c = new_code();
        assert_eq!(normalize(&format!(" {} ", c.to_lowercase())), Some(c.clone()));
        assert_eq!(key(&c).public(), key(&c).public());
        assert_ne!(key("ABCDE").public(), key("ABCDF").public());
        for bad in ["", "ABCD", "ABCDEF", "ABCD0", "ABCD!"] { assert_eq!(normalize(bad), None) }
        assert_eq!(clean_name(" \n "), "Player");
        assert_eq!(clean_name(&"x".repeat(40)).len(), 16);
    }
}
