//! Runs a multiplayer session: sends our pose, shows everyone else.
use crate::{brother::{self, Brother}, log, puppet::{self, Pose, Puppet}, saves::{self, Record, Save}, ue, world::{self, To}};
use hns_net::{Event, Member, Session};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, time::{Duration, Instant}};

#[derive(Serialize, Deserialize)]
enum Pkt { Pose { seq: u32, world: String, pose: Pose, brother: bool }, Settings(Settings),
    World(world::Msg),
    /// Sent by the game that runs the brother.
    Brother(brother::Look),
    /// Host: this player's game runs the brother.
    Runs(u8),
    /// Joiner to host: my story has a scene with the brother.
    WantBrother,
    /// Joiner to host: I finished the stage and the game moved me on to this one.
    Next(u8),
    /// Joiner to host, on every (re)connection.
    Hello { id: u128 },
    /// Host to one joiner, before they enter the stage: their part of the save, if they have one.
    Restore(Option<Record>),
    /// The host has just written this save: everyone else, save yourselves.
    SaveNow(String),
    /// A joiner's answer to that.
    Saved(String, Record),
    /// A joiner chose SAVE.
    AskSave,
}

/// Chosen by the host. `playing` means everyone belongs in the stage, so a late or returning player catches up.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings { pub stage: u8, pub limit: u8, pub friendly: bool, pub playing: bool,
    /// When the save being loaded was made, as text, or None for a new game.
    pub save: Option<[u8; 24]> }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State { Connecting, In, Lost }

/// ENeighborLevel values.
const NORMAL: u8 = 1;
const FRIENDLY: u8 = 0;
pub const LEFT: &str = "You left the lobby";
pub const MENU: &str = "Start_HS";

struct Remote { seq: u32, seen: Instant, world: String, pose: Pose, brother: bool, puppet: Option<Puppet>, tried: Option<Instant> }

pub struct Play {
    net: Session, pub host: bool, pub me: u8, pub roster: Vec<Member>, pub code: String, pub state: State, pub settings: Settings,
    /// Set when the session ends by itself.
    pub over: Option<String>,
    /// Host: the chosen save, and everyone in it or saved since, present or not.
    load: Option<String>, known: Vec<Record>, ids: HashMap<u8, u128>,
    id: u128,
    /// Joiner: our part of the save, and whether the host has told us if there is one.
    restore: Option<Record>, told: bool,
    /// Where to put this player once they exist.
    place: Option<Pose>,
    /// Joiner: host saves that still need our part.
    owed: Vec<String>,
    asked: Option<Instant>,
    stage: world::World, brother: Brother, brother_sent: Instant,
    opening: Option<Instant>, arrived: bool, normal_brother: Option<u8>, remotes: HashMap<u8, Remote>,
    world: (usize, String), seq: u32, sent: Instant, last: Instant,
}

impl Play {
    pub fn new(net: Session, host: bool, code: &str) -> Self {
        let now = Instant::now();
        Play { net, host, me: 0, roster: vec![], code: code.into(), state: State::Connecting, over: None,
            settings: Settings { stage: 1, limit: hns_net::MAX_PLAYERS as u8, friendly: false, playing: false, save: None },
            load: None, known: vec![], ids: HashMap::new(), id: saves::my_id(), restore: None, told: false, place: None, owed: vec![], asked: None, stage: world::World::new(), brother: Brother::default(), brother_sent: now,
            opening: None, arrived: false, normal_brother: None, remotes: HashMap::new(), world: (0, String::new()), seq: 0, sent: now, last: now }
    }

    /// Host only: applies new settings and tells everyone.
    pub fn change(&mut self, s: Settings) {
        self.settings = s;
        self.net.set_limit(s.limit);
        self.share();
    }
    fn share(&self) { self.net.send(postcard::to_stdvec(&Pkt::Settings(self.settings)).unwrap()) }

    /// Host only: the next start continues from this save, or is a new game.
    pub unsafe fn choose(&mut self, s: Option<&Save>) {
        self.load = s.map(|s| s.file.clone());
        self.known = s.map(|s| saves::players(&s.file)).unwrap_or_default();
        let mut label = [b' '; 24];
        if let Some(s) = s { for (l, c) in label.iter_mut().zip(s.when.bytes()) { *l = c } }
        let stage = s.map_or(self.settings.stage, |s| s.stage);
        self.change(Settings { stage, save: s.map(|_| label), ..self.settings });
    }
    /// Host only: everyone into the stage.
    pub fn start(&mut self) {
        if self.load.is_none() { self.known.clear() }
        for slot in self.ids.keys() { self.tell(*slot) }
        self.change(Settings { playing: true, ..self.settings });
    }
    fn tell(&self, slot: u8) {
        let r = self.ids.get(&slot).and_then(|id| self.known.iter().find(|r| r.id == *id && r.stage == self.settings.stage)).cloned();
        self.net.send_to(slot, postcard::to_stdvec(&Pkt::Restore(r)).unwrap());
    }
    /// Remembers a player's latest state and writes it beside the save.
    unsafe fn keep(&mut self, save: &str, r: Record) {
        match self.known.iter_mut().find(|k| k.id == r.id) { Some(k) => *k = r, None => self.known.push(r) }
        saves::write_players(save, &self.known);
    }
    unsafe fn me(&self, doc: Vec<u8>) -> Record {
        let name = self.roster.iter().find(|m| m.slot == self.me).map_or(String::new(), |m| m.name.clone());
        // Not moved to the saved place yet means still belonging there.
        Record { id: self.id, name, stage: self.settings.stage, pose: self.place.or_else(|| puppet::local_pose()), doc }
    }
    /// Handles saves the game has just written.
    unsafe fn saved(&mut self) {
        for (save, doc) in saves::take() {
            if !self.arrived { continue }
            if self.host {
                let me = self.me(vec![]);
                self.keep(&save, me);
                self.net.send(postcard::to_stdvec(&Pkt::SaveNow(save)).unwrap());
            } else if !self.owed.is_empty() {
                let me = self.me(doc);
                for s in self.owed.drain(..) { self.net.send_to(0, postcard::to_stdvec(&Pkt::Saved(s, me.clone())).unwrap()) }
            } else if save.starts_with("exp_sf_") { self.net.send_to(0, postcard::to_stdvec(&Pkt::AskSave).unwrap()) }
        }
    }

    /// Puts this player where the lobby is: in the stage once the host has started.
    unsafe fn follow(&mut self) {
        let here = self.world.1.as_str();
        let stage = format!("Set{}Main", self.settings.stage);
        if self.opening.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) && here != stage { return }
        let was_opening = self.opening.take().is_some();
        if !self.settings.playing {
            // Only a joiner is left behind in a stage: the host went back to the menu.
            if !self.host && self.state == State::In && here.starts_with("Set") { self.open(MENU) }
            return;
        }
        if here == stage { return }
        if self.host && !was_opening && here == MENU && self.arrived {
            self.arrived = false;
            (self.load, self.known) = (None, vec![]);
            return self.change(Settings { playing: false, save: None, ..self.settings });
        }
        // A joiner who quits to the menu has left.
        if !self.host && !was_opening && here == MENU && self.arrived { self.over = Some(LEFT.into()); return }
        // The host finished a stage and the game moved on.
        let next = here.strip_prefix("Set").and_then(|r| r.strip_suffix("Main")).and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=5).contains(n));
        if let (true, true, Some(stage)) = (self.host, self.arrived, next) { return self.change(Settings { stage, ..self.settings }) }
        if let (false, false, true, Some(next)) = (self.host, was_opening, self.arrived, next) {
            self.arrived = false; // ask once
            self.net.send_to(0, postcard::to_stdvec(&Pkt::Next(next)).unwrap());
            return;
        }
        // A joiner waits to hear whether there is a save to continue from.
        if !self.host && !self.told { return }
        (self.opening, self.arrived) = (Some(Instant::now()), false);
        let mine = self.restore.take().filter(|r| r.stage == self.settings.stage);
        let loaded = match (&self.load, &mine) {
            (Some(f), _) if self.host => {
                self.place = self.known.iter().find(|r| r.id == self.id).and_then(|r| r.pose);
                saves::load(f)
            }
            (_, Some(r)) => { self.place = r.pose; saves::load_doc(&r.doc) }
            _ => false,
        };
        self.load = None;
        if !loaded {
            self.place = None;
            if !saves::fresh(self.settings.stage) { self.open(&stage) }
        }
    }
    unsafe fn open(&mut self, level: &str) {
        self.opening = Some(Instant::now());
        self.arrived = false;
        crate::dev::exec(&format!("open {level}"));
    }

    /// Host only.
    fn give_brother(&mut self, slot: u8) {
        if self.brother.owner == slot { return }
        log(&format!("brother: player {slot} runs him"));
        (self.brother.owner, self.brother.moved) = (slot, Some(Instant::now()));
        self.net.send(postcard::to_stdvec(&Pkt::Runs(slot)).unwrap());
    }

    /// Keeps the objects and the brother the same for everyone in this stage.
    unsafe fn share_stage(&mut self, dt: f32) {
        let here = |r: &&Remote| r.world == self.world.1 && r.seen.elapsed() < Duration::from_secs(5);
        let others: Vec<(u8, Pose, Option<puppet::V3>)> = self.remotes.iter().filter(|(_, r)| here(r)).map(|(s, r)| (*s, r.puppet.as_ref().map_or(r.pose, |p| p.shown()), r.puppet.as_ref().and_then(|p| p.hand()))).collect();
        let me = puppet::local_pose().map(|p| p.feet);
        for (to, m) in self.stage.tick(self.me, self.host, me, &others, dt) {
            let b = postcard::to_stdvec(&Pkt::World(m)).unwrap();
            match to { To::All => self.net.send(b), To::Host => self.net.send_to(0, b), To::One(s) => self.net.send_to(s, b), To::Fast => self.net.send_fast(b) }
        }

        if self.host {
            // He belongs to whoever is nearest, once that is clear, and never changes hands during a scene.
            let dist = |a: puppet::V3, b: puppet::V3| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
            let mut who: Vec<(u8, puppet::V3)> = self.remotes.iter().filter(|(_, r)| here(r) && r.brother).map(|(s, r)| (*s, r.pose.feet)).collect();
            if let (Some(p), Some(_)) = (me, brother::find()) { who.push((0, p)) }
            let owner = who.iter().find(|w| w.0 == self.brother.owner).copied();
            let him = self.brother.place();
            let best = him.and_then(|h| who.iter().map(|w| (w.0, dist(w.1, h))).min_by(|a, b| a.1.total_cmp(&b.1)));
            let lately = self.brother.moved.is_some_and(|t| t.elapsed() < Duration::from_secs(4));
            match (owner, best, him) {
                (None, best, _) if !who.is_empty() => self.give_brother(best.map_or(who[0].0, |b| b.0)),
                (Some(o), Some(b), Some(h)) if !lately && !self.brother.busy() && b.1 < dist(o.1, h) * 0.7 => self.give_brother(b.0),
                _ => {}
            }
            // For anyone who has just arrived.
            if self.seq % 40 == 0 && self.sent.elapsed() < Duration::from_millis(1) { self.net.send(postcard::to_stdvec(&Pkt::Runs(self.brother.owner)).unwrap()) }
        }
        let (look, wanted) = self.brother.tick(self.me, dt);
        if wanted { if self.host { self.give_brother(0) } else { self.net.send_to(0, postcard::to_stdvec(&Pkt::WantBrother).unwrap()) } }
        if let (Some(l), true) = (look, self.brother_sent.elapsed() >= Duration::from_millis(50)) {
            self.brother_sent = Instant::now();
            self.net.send_fast(postcard::to_stdvec(&Pkt::Brother(l)).unwrap());
        }
    }

    /// For the `world` developer command.
    pub unsafe fn describe_stage(&self, s: &str) {
        self.stage.describe(s);
        log(&format!("  brother run by {} at {:.0?} state {:?}", self.brother.owner, self.brother.place(), self.brother.last.as_ref().map(|l| l.state)));
    }

    pub unsafe fn describe(&self) {
        for (i, r) in &self.remotes {
            log(&format!("  {i} in {}: {}", r.world, r.puppet.as_ref().map_or("no body".into(), |p| p.describe())));
        }
    }

    /// Returns false once the session is over.
    pub unsafe fn tick(&mut self) -> bool {
        let dt = self.last.elapsed().as_secs_f32();
        self.last = Instant::now();
        let w = ue::world();
        let id = w.map_or(0, |w| w.0);
        let name = w.map_or(String::new(), |w| w.name());
        if self.world != (id, name.clone()) {
            // The old world took its actors with it.
            for r in self.remotes.values_mut() { (r.puppet, r.tried) = (None, None) }
            self.stage = world::World::new();
            self.brother.forget();
            self.world = (id, name);
        }
        // Pausing would freeze this player in place for everyone else. The pause menu still opens.
        puppet::keep_running();
        while let Some(e) = self.net.poll() {
            match e {
                Event::Data { from, bytes } => match postcard::from_bytes(&bytes) {
                    Ok(Pkt::Pose { seq, world, pose, brother }) => {
                        if !pose.feet.iter().chain(&pose.blend).chain([&pose.yaw]).all(|f| f.is_finite()) { continue }
                        let r = self.remotes.entry(from).or_insert_with(|| Remote { seq: 0, seen: Instant::now(), world: String::new(), pose, brother, puppet: None, tried: None });
                        // A rejoined player starts counting from zero again.
                        if seq > r.seq || r.seen.elapsed() > Duration::from_secs(3) {
                            (r.seq, r.seen, r.world, r.pose, r.brother) = (seq, Instant::now(), world, pose, brother);
                        }
                    }
                    Ok(Pkt::Settings(s)) if from == 0 && !self.host && (1..=5).contains(&s.stage) && s.limit as usize <= hns_net::MAX_PLAYERS => {
                        if !s.playing { self.told = false }
                        self.settings = s
                    }
                    Ok(Pkt::World(m)) => if self.arrived { self.stage.hear(from, self.host, self.me, m) },
                    Ok(Pkt::Brother(l)) => self.brother.hear(from, l),
                    Ok(Pkt::Runs(slot)) if from == 0 && !self.host => self.brother.owner = slot,
                    Ok(Pkt::WantBrother) if self.host => self.give_brother(from),
                    // Only onwards, and only from the stage we are in: two players finishing together count once.
                    Ok(Pkt::Next(s)) if self.host && self.settings.playing && s <= 5 && s == self.settings.stage + 1 => self.change(Settings { stage: s, save: None, ..self.settings }),
                    Ok(Pkt::Restore(r)) if from == 0 && !self.host => (self.restore, self.told) = (r, true),
                    Ok(Pkt::SaveNow(s)) if from == 0 && !self.host => if self.arrived && self.owed.len() < 8 { self.owed.push(s); saves::autosave() },
                    Ok(Pkt::Hello { id }) if self.host => { self.ids.insert(from, id); if self.settings.playing { self.tell(from) } }
                    Ok(Pkt::Saved(save, mut r)) if self.host && self.ids.contains_key(&from) => {
                        // The file name must be one of ours, and nobody can save as somebody else.
                        r.id = self.ids[&from];
                        r.name = self.roster.iter().find(|m| m.slot == from).map_or(r.name, |m| m.name.clone());
                        if saves::exists(&save) { self.keep(&save, r) }
                    }
                    Ok(Pkt::AskSave) if self.host && self.arrived => if self.asked.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
                        self.asked = Some(Instant::now());
                        saves::save_now();
                    },
                    _ => {}
                },
                Event::Roster(r) => {
                    log(&format!("{r:?}"));
                    if self.host { for m in &self.roster { if !r.iter().any(|n| n.slot == m.slot && n.connected) { self.stage.left(m.slot) } } }
                    self.roster = r; if self.host { self.share() } }
                Event::Joined { slot } => { log(&format!("joined as {slot}")); self.me = slot; self.state = State::In; self.net.send_to(0, postcard::to_stdvec(&Pkt::Hello { id: self.id }).unwrap()) }
                Event::Hosting { code } => { log("hosting"); self.code = code; self.state = State::In }
                Event::Reconnecting => { log("reconnecting"); self.state = State::Lost }
                Event::Closed(why) => {
                    log(&format!("closed: {why}"));
                    self.over = Some(why);
                    return false;
                }
            }
        }
        if self.settings.playing && self.world.1 == format!("Set{}Main", self.settings.stage) && !self.arrived {
            self.arrived = true;
            let b = puppet::brother();
            self.normal_brother = self.normal_brother.or(b);
            puppet::set_brother(if self.settings.friendly { FRIENDLY } else { NORMAL });
        }
        if self.arrived && self.place.is_some_and(|p| puppet::restore(&p)) { log("back at the saved place"); self.place = None }
        self.saved();
        self.follow();
        if self.over.is_some() { return false }
        if self.sent.elapsed() >= Duration::from_millis(50) {
            if let Some(pose) = puppet::local_pose() {
                self.sent = Instant::now();
                self.seq += 1;
                self.net.send_fast(postcard::to_stdvec(&Pkt::Pose { seq: self.seq, world: self.world.1.clone(), pose, brother: self.arrived && brother::find().is_some() }).unwrap());
            }
        }
        for (slot, r) in &mut self.remotes {
            let m = self.roster.iter().find(|m| m.slot == *slot && m.connected);
            let show = r.world == self.world.1 && *slot != self.me && r.seen.elapsed() < Duration::from_secs(5);
            match (m, show, &mut r.puppet) {
                (Some(_), true, Some(p)) => p.update(r.pose, dt),
                (Some(m), true, None) => if r.tried.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
                    r.tried = Some(Instant::now());
                    r.puppet = Puppet::new(&m.name, r.pose);
                    log(&format!("player {slot} body: {}", r.puppet.is_some()));
                },
                _ => if let Some(p) = r.puppet.take() { p.destroy() },
            }
        }
        if self.arrived && self.place.is_none() { self.share_stage(dt) }
        true
    }
}

impl Drop for Play {
    /// Leaving, for any reason: removes the other bodies and puts the player's own difficulty back.
    fn drop(&mut self) {
        unsafe {
            if ue::world().map_or(0, |w| w.0) == self.world.0 {
                for (_, r) in self.remotes.drain() { if let Some(p) = r.puppet { p.destroy() } }
            }
            if let Some(s) = brother::find() { if ue::world().map_or(0, |w| w.0) == self.world.0 { self.brother.wake(s) } }
            if let Some(b) = self.normal_brother { puppet::set_brother(b) }
        }
    }
}
