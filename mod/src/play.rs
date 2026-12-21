//! Runs a multiplayer session: sends our pose, shows everyone else.
use crate::{brother::{self, Brother}, log, ui, puppet::{self, Pose, Puppet, V3}, saves::{self, Record, Save}, ue::{self, raw}, world::{self, To}};
use hns_net::{Event, Member, Session};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, time::{Duration, Instant}};

#[derive(Serialize, Deserialize)]
enum Pkt { Pose { seq: u32, world: String, pose: Pose, brother: bool, look: u8 }, Settings(Settings),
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
    /// Brother vs Sister: the brother's game says he caught this player.
    Caught(u8),
    /// This player marked a spot with the middle mouse button.
    Mark(V3),
}

/// Chosen by the host. `playing` means everyone belongs in the stage, so a late or returning player catches up.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings { pub stage: u8, pub limit: u8, pub friendly: bool, pub playing: bool,
    /// When the save being loaded was made, as text, or None for a new game.
    pub save: Option<[u8; 24]>,
    /// Goes up each time the host sends everyone into a stage, so they go even if they are already in it.
    pub epoch: u8,
    /// Brother vs Sister: one player is the brother, the rest are sisters with `lives` each.
    pub versus: bool, pub lives: u8, pub hunter: u8, pub left: [u8; 4],
    /// How the last Brother vs Sister round ended.
    pub result: Outcome,
    /// After a while with no goal item found, everyone is briefly shown where the rest are.
    pub hints: bool }

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Outcome { None, Brother, Sisters }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State { Connecting, In, Lost }

/// ENeighborLevel values.
const NORMAL: u8 = 1;
const FRIENDLY: u8 = 0;
pub const LEFT: &str = "You left the lobby";
pub const MENU: &str = "Start_HS";

struct Remote { seq: u32, seen: Instant, world: String, pose: Pose, brother: bool, look: u8, label: String, puppet: Option<Puppet>, tried: Option<Instant> }

/// Brother vs Sister: how close counts as caught, and how long a caught sister is safe.
const REACH: f32 = 110.0;
const SAFE: Duration = Duration::from_secs(5);
/// Everyone starts in one place, so the sisters get a head start.
const HEAD_START: u64 = 10;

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
    /// A stage we asked the game to open: when, and the world we were in then.
    opening: Option<(Instant, usize)>, arrived: bool, normal_brother: Option<u8>, remotes: HashMap<u8, Remote>,
    world: (usize, String), seq: u32, sent: Instant, last: Instant,
    /// The `epoch` we last went into a stage for.
    entered: Option<u8>,
    /// Joiner: the game moved us on to the next stage, and the host has not said so yet.
    next: Option<Instant>,
    /// The character this player chose, and the one their own body last showed.
    pub look: u8, worn: (usize, u8),
    /// Brother vs Sister: where this player started the stage, lives last seen, recent catches.
    spawn: Option<Pose>, my_left: u8, caught: HashMap<u8, Instant>, benched: Instant,
    /// When this player was last caught, and, once out of lives, the spectating camera and whom it follows.
    hit: Option<Instant>, watch: Option<(ue::Obj, u8)>,
    /// For tests with two games, where the only sister going out ends the round: spectate anyway.
    pub test_watch: bool,
    /// For tests: hints after this many seconds, not two minutes.
    pub test_hint: Option<u64>,
    /// When this player's round began here.
    round: Option<Instant>,
    /// Each player's latest mark, and when it was made.
    marks: HashMap<u8, (V3, Instant)>,
    /// Goal items found so far and when that last went up; the hint on screen, with when it began.
    found: (usize, Instant), hint: Option<(Instant, Vec<V3>)>,
    /// This player's first-person body, for characters the game's own body cannot be.
    fp: Option<Puppet>, fp_tried: Option<Instant>,
    dog: crate::minigame::Dog,
}

impl Play {
    pub fn new(net: Session, host: bool, code: &str) -> Self {
        let now = Instant::now();
        Play { net, host, me: 0, roster: vec![], code: code.into(), state: State::Connecting, over: None,
            settings: Settings { stage: 1, limit: hns_net::MAX_PLAYERS as u8, friendly: false, playing: false, save: None,
                epoch: 0, versus: false, lives: 3, hunter: 0, left: [0; 4], result: Outcome::None, hints: false },
            load: None, known: vec![], ids: HashMap::new(), id: saves::my_id(), restore: None, told: false, place: None, owed: vec![], asked: None, stage: world::World::new(), brother: Brother::default(), brother_sent: now,
            opening: None, arrived: false, normal_brother: None, remotes: HashMap::new(), world: (0, String::new()), seq: 0, sent: now, last: now,
            entered: None, next: None, look: 0, worn: (0, 0), spawn: None, my_left: 0, caught: HashMap::new(), benched: now, hit: None, watch: None, test_watch: false, round: None,
            marks: HashMap::new(), found: (0, now), hint: None, fp: None, fp_tried: None, dog: Default::default(), test_hint: None }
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
    /// Host only: everyone into the chosen stage now, from the chosen save if any, even mid-game.
    pub fn start(&mut self) {
        if self.load.is_none() { self.known.clear() }
        let mut s = Settings { playing: true, epoch: self.settings.epoch.wrapping_add(1), result: Outcome::None, ..self.settings };
        if s.versus {
            let here: Vec<u8> = self.roster.iter().filter(|m| m.connected).map(|m| m.slot).collect();
            s.hunter = here.get((hns_net::random_id() % here.len().max(1) as u128) as usize).copied().unwrap_or(0);
            s.left = [s.lives; 4];
            log(&format!("brother vs sister: player {} is the brother", s.hunter));
        }
        // Before the settings, so each joiner knows whether to load their part when they see them.
        self.settings = s;
        for slot in self.ids.keys() { self.tell(*slot) }
        self.change(s);
    }
    /// Host only, mid-game: a different stage, from its start, for everyone.
    pub fn go(&mut self, stage: u8) {
        (self.load, self.known) = (None, vec![]);
        self.settings = Settings { stage, save: None, ..self.settings };
        self.start();
    }
    /// Host only: a Brother vs Sister round is over, so back to the lobby.
    fn finish(&mut self, how: Outcome) {
        log(&format!("brother vs sister: {how:?} won"));
        (self.load, self.known) = (None, vec![]);
        self.change(Settings { playing: false, save: None, result: how, ..self.settings });
    }
    /// Host only: the brother caught a sister.
    fn catch(&mut self, slot: u8) {
        let s = self.settings;
        if !s.versus || !s.playing || slot == s.hunter || slot as usize >= 4 || s.left[slot as usize] == 0 { return }
        if self.caught.get(&slot).is_some_and(|t| t.elapsed() < SAFE) { return }
        self.caught.insert(slot, Instant::now());
        let mut left = s.left;
        left[slot as usize] -= 1;
        log(&format!("brother vs sister: player {slot} caught, {} lives left", left[slot as usize]));
        let sisters: Vec<u8> = self.roster.iter().filter(|m| m.connected && m.slot != s.hunter).map(|m| m.slot).collect();
        if sisters.iter().all(|m| left[*m as usize] == 0) { return self.finish(Outcome::Brother) }
        self.change(Settings { left, ..s });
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
        let here = self.world.1.clone();
        let stage = format!("Set{}Main", self.settings.stage);
        if let Some((t, from)) = self.opening {
            if (here != stage || self.world.0 == from) && t.elapsed() < Duration::from_secs(30) { return }
            self.opening = None;
        }
        if !self.settings.playing {
            (self.entered, self.next) = (None, None);
            // Left behind in a stage: the host went back to the lobby, or a round ended.
            if here.starts_with("Set") && (self.host || self.state == State::In) { self.open(MENU) }
            return;
        }
        if self.entered == Some(self.settings.epoch) {
            if here == stage { self.next = None; return }
            if self.next.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) { return }
        } else if here == stage && self.next.take().is_some() {
            // We got there first: no need to open it again.
            self.entered = Some(self.settings.epoch);
            return;
        }
        // A joiner waits to hear whether there is a save to continue from.
        if !self.host && !self.told { return }
        (self.entered, self.round) = (Some(self.settings.epoch), None);
        self.opening = Some((Instant::now(), self.world.0));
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
            if !saves::fresh(self.settings.stage) { crate::dev::exec(&format!("open {stage}")) }
        }
    }
    unsafe fn open(&mut self, level: &str) {
        self.opening = Some((Instant::now(), self.world.0));
        crate::dev::exec(&format!("open {level}"));
    }

    /// The game itself took this player out of the stage: the menu, the next stage, or a pause menu row.
    fn moved_by_game(&mut self, name: &str) {
        let n = name.strip_prefix("Set").and_then(|r| r.strip_suffix("Main")).and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=5).contains(n));
        let s = self.settings;
        match (self.host, n) {
            (true, _) if name == MENU => { (self.load, self.known) = (None, vec![]); self.change(Settings { playing: false, save: None, ..s }) }
            (false, _) if name == MENU => self.over = Some(LEFT.into()),
            // Finishing the stage wins the round for the sisters.
            (true, Some(n)) if s.versus && n == s.stage + 1 => self.finish(Outcome::Sisters),
            // The same stage again is the game reloading a checkpoint, for example after a catch: only the host's business.
            (true, Some(n)) if n != s.stage => {
                // Everyone else goes where the host went. The host is there already.
                (self.load, self.known) = (None, vec![]);
                self.settings = Settings { stage: n, save: None, epoch: s.epoch.wrapping_add(1), ..s };
                self.entered = Some(self.settings.epoch);
                for slot in self.ids.keys() { self.tell(*slot) }
                self.change(self.settings);
            }
            (false, Some(n)) if n == s.stage + 1 => {
                self.next = Some(Instant::now());
                self.net.send_to(0, postcard::to_stdvec(&Pkt::Next(n)).unwrap());
            }
            _ => {}
        }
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
        if let Some(at) = me {
            let players: Vec<(u8, puppet::V3)> = std::iter::once((self.me, at)).chain(others.iter().map(|(s, p, _)| (*s, p.feet))).collect();
            self.dog.tick(self.me, &players);
        }
        for (to, m) in self.stage.tick(self.me, self.host, me, &others, dt) {
            let b = postcard::to_stdvec(&Pkt::World(m)).unwrap();
            match to { To::All => self.net.send(b), To::Host => self.net.send_to(0, b), To::One(s) => self.net.send_to(s, b), To::Fast => self.net.send_fast(b) }
        }

        // In Brother vs Sister the brother is a player, and the game's own one stays out of the way.
        if self.settings.versus { return }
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

    /// Brother vs Sister, every frame in the stage.
    unsafe fn versus(&mut self) {
        let s = self.settings;
        if self.benched.elapsed() > Duration::from_millis(500) { self.benched = Instant::now(); if let Some(b) = brother::find() { brother::bench(b) } }
        let Some(me) = puppet::local_pose() else { return };
        if self.spawn.is_none() && self.place.is_none() { self.spawn = Some(me) }
        // Caught: back to the start of the stage.
        let left = s.left[self.me as usize];
        if left < self.my_left { self.hit = Some(Instant::now()); if let (Some(p), true) = (self.spawn, left > 0) { puppet::restore(&p); } }
        self.my_left = left;
        let sisters = self.roster.iter().filter(|m| m.connected && m.slot != s.hunter && s.left[m.slot as usize] > 0).count();
        let hit = self.hit.is_some_and(|t| t.elapsed() < Duration::from_secs(2));
        if self.test_watch { return self.spectate() }
        let wait = HEAD_START.saturating_sub(self.round.map_or(HEAD_START, |r| r.elapsed().as_secs()));
        if wait > 0 && left > 0 {
            ui::hud(&if self.me == s.hunter { format!("YOU ARE THE BROTHER - CATCH THEM IN {wait}") } else { format!("RUN AND HIDE! THE BROTHER COMES IN {wait}") });
            return;
        }
        if self.me == s.hunter { ui::hud(&format!("YOU ARE THE BROTHER - SISTERS LEFT: {sisters}")) }
        else if left == 0 { return self.spectate() }
        else { ui::hud(&format!("{}LIVES: {left}", if hit { "CAUGHT! " } else { "" })) }
        ui::watch(false);
        if self.me != s.hunter { return }
        let near: Vec<u8> = self.remotes.iter().filter(|(slot, r)| {
            let Some(p) = r.puppet.as_ref().map(|p| p.shown()) else { return false };
            let flat = ((p.feet[0] - me.feet[0]).powi(2) + (p.feet[1] - me.feet[1]).powi(2)).sqrt();
            s.left.get(**slot as usize).is_some_and(|l| *l > 0) && flat < REACH && (p.feet[2] - me.feet[2]).abs() < 150.0
        }).map(|(slot, _)| *slot).collect();
        for slot in near {
            if self.host { self.catch(slot) }
            else if self.caught.get(&slot).is_none_or(|t| t.elapsed() > SAFE) {
                self.caught.insert(slot, Instant::now());
                self.net.send_to(0, postcard::to_stdvec(&Pkt::Caught(slot)).unwrap());
            }
        }
    }

    /// Out of lives: watch another player from behind them. Left and Right change whom.
    unsafe fn spectate(&mut self) {
        ui::watch(true);
        let step = ui::take_step();
        let mut who: Vec<(u8, Pose)> = self.remotes.iter().filter_map(|(slot, r)| Some((*slot, r.puppet.as_ref()?.shown()))).collect();
        who.sort_by_key(|w| w.0);
        if who.is_empty() { return ui::hud("OUT OF LIVES") }
        let cur = who.iter().position(|w| Some(w.0) == self.watch.as_ref().map(|w| w.1)).unwrap_or(0) as i32;
        let (slot, pose) = who[(cur + step).rem_euclid(who.len() as i32) as usize];
        let fresh = self.watch.is_none();
        let Some(cam) = puppet::follow_cam(self.watch.as_ref().map(|w| w.0), pose) else { return };
        self.watch = Some((cam, slot));
        if let (true, Some(c)) = (fresh, puppet::local_player().and_then(|p| p.get::<usize>("Controller")).filter(|c| *c != 0).map(ue::Obj)) {
            // Only the view moves: this player's own body stays put and out of the game.
            c.call("SetIgnoreMoveInput", &[("bNewMoveInput", &[1])]);
            c.call("SetIgnoreLookInput", &[("bNewLookInput", &[1])]);
            c.call("SetViewTargetWithBlend", &[("NewViewTarget", ue::raw(&cam.0)), ("BlendTime", ue::raw(&0.5f32))]);
        }
        let name = self.roster.iter().find(|m| m.slot == slot).map_or(String::new(), |m| m.name.to_uppercase());
        ui::hud(&format!("OUT - WATCHING {name}  (LEFT/RIGHT: SWITCH)"));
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
            self.world = (id, name.clone());
            (self.spawn, self.watch, self.fp, self.fp_tried, self.hint) = (None, None, None, None, None);
            self.marks.clear();
            self.dog = Default::default();
            self.found = (0, Instant::now());
            let was = std::mem::replace(&mut self.arrived, false);
            if was && self.opening.is_none() && self.settings.playing { self.moved_by_game(&name) }
        }
        // Pausing would freeze this player in place for everyone else. The pause menu still opens.
        puppet::keep_running();
        while let Some(e) = self.net.poll() {
            match e {
                Event::Data { from, bytes } => match postcard::from_bytes(&bytes) {
                    Ok(Pkt::Pose { seq, world, pose, brother, look }) => {
                        if !pose.feet.iter().chain(&pose.blend).chain([&pose.yaw]).all(|f| f.is_finite()) { continue }
                        let r = self.remotes.entry(from).or_insert_with(|| Remote { seq: 0, seen: Instant::now(), world: String::new(), pose, brother, look, label: String::new(), puppet: None, tried: None });
                        // A rejoined player starts counting from zero again.
                        if seq > r.seq || r.seen.elapsed() > Duration::from_secs(3) {
                            (r.seq, r.seen, r.world, r.pose, r.brother, r.look) = (seq, Instant::now(), world, pose, brother, look.min(puppet::CHOOSABLE - 1));
                        }
                    }
                    Ok(Pkt::Settings(s)) if from == 0 && !self.host && (1..=5).contains(&s.stage) && s.limit as usize <= hns_net::MAX_PLAYERS && s.hunter < 4 => {
                        if !s.playing { self.told = false }
                        self.settings = s
                    }
                    Ok(Pkt::World(m)) => if self.arrived { self.stage.hear(from, self.host, self.me, m) },
                    Ok(Pkt::Brother(l)) => self.brother.hear(from, l),
                    Ok(Pkt::Runs(slot)) if from == 0 && !self.host => self.brother.owner = slot,
                    Ok(Pkt::WantBrother) if self.host => self.give_brother(from),
                    // Only onwards, and only from the stage we are in: two players finishing together count once.
                    Ok(Pkt::Next(s)) if self.host && self.settings.playing && s <= 5 && s == self.settings.stage + 1 => if self.settings.versus { self.finish(Outcome::Sisters) } else { self.go(s) },
                    Ok(Pkt::Caught(slot)) if self.host && from == self.settings.hunter => self.catch(slot),
                    Ok(Pkt::Mark(at)) if at.iter().all(|f| f.is_finite()) && self.sees_marks_of(from) => { self.marks.insert(from, (at, Instant::now())); sound(PING); }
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
                    if self.host { for m in &self.roster { if !r.iter().any(|n| n.slot == m.slot && n.connected) { let at = self.remotes.get(&m.slot).map(|x| x.pose.feet); self.stage.left(m.slot, at) } } }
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
        if self.settings.playing && !self.arrived && self.opening.is_none() && self.entered == Some(self.settings.epoch) && self.world.1 == format!("Set{}Main", self.settings.stage) {
            self.arrived = true;
            let b = puppet::brother();
            self.normal_brother = self.normal_brother.or(b);
            puppet::set_brother(if self.settings.friendly { FRIENDLY } else { NORMAL });
            // A checkpoint reload is not a new round.
            if self.round.is_none() { self.round = Some(Instant::now()) }
        }
        if self.arrived && self.place.is_some_and(|p| puppet::restore(&p)) { log("back at the saved place"); self.place = None }
        self.saved();
        self.follow();
        if self.over.is_some() { return false }
        if self.sent.elapsed() >= Duration::from_millis(50) {
            if let Some(pose) = puppet::local_pose() {
                self.sent = Instant::now();
                self.seq += 1;
                self.net.send_fast(postcard::to_stdvec(&Pkt::Pose { seq: self.seq, world: self.world.1.clone(), pose, brother: self.arrived && brother::find().is_some(), look: self.look }).unwrap());
            }
        }
        let s = self.settings;
        let versus = s.versus && s.playing;
        for (slot, r) in &mut self.remotes {
            let m = self.roster.iter().find(|m| m.slot == *slot && m.connected);
            // A sister out of lives is spectating, and gone from the stage for everyone else.
            let out = versus && *slot != s.hunter && s.left.get(*slot as usize) == Some(&0);
            // Only in a stage: in the menu everyone's camera stands on the same spot, so a body there would be drawn around the viewer.
            let show = r.world == self.world.1 && self.world.1.starts_with("Set") && *slot != self.me && r.seen.elapsed() < Duration::from_secs(5) && !out;
            let look = if versus && *slot == s.hunter { puppet::BROTHER } else { r.look };
            // A new look needs a new body.
            if r.puppet.as_ref().is_some_and(|p| p.ch != look) { if let Some(p) = r.puppet.take() { p.destroy() } r.tried = None }
            match (m, show, &mut r.puppet) {
                (Some(m), true, Some(p)) => {
                    let label = match (versus, *slot == s.hunter, s.left.get(*slot as usize).copied().unwrap_or(0)) {
                        (false, _, _) => m.name.clone(),
                        (true, true, _) => format!("{} (BROTHER)", m.name),
                        (true, false, 0) => format!("{} (OUT)", m.name),
                        (true, false, 1) => format!("{} (1 LIFE)", m.name),
                        (true, false, n) => format!("{} ({n} LIVES)", m.name),
                    };
                    if label != r.label { p.rename(&label); r.label = label }
                    p.update(r.pose, dt)
                }
                (Some(m), true, None) => if r.tried.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
                    r.tried = Some(Instant::now());
                    r.puppet = Puppet::new(&m.name, r.pose, look);
                    r.label = m.name.clone();
                    log(&format!("player {slot} body: {}", r.puppet.is_some()));
                },
                _ => if let Some(p) = r.puppet.take() { p.destroy() },
            }
        }
        // This player's own body: the game's, wearing the chosen character, or one of ours for other skeletons.
        let own = if versus && self.me == s.hunter { puppet::BROTHER } else { self.look };
        if let Some(p) = puppet::local_player().filter(|p| (p.0, own) != self.worn) { self.worn = (p.0, own); puppet::wear(own) }
        if self.fp.as_ref().is_some_and(|p| p.ch != own) { if let Some(p) = self.fp.take() { p.destroy() } self.fp_tried = None }
        if puppet::walks(own) && self.world.1.starts_with("Set") && self.watch.is_none() {
            if self.fp.is_none() && self.fp_tried.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
                self.fp_tried = Some(Instant::now());
                self.fp = Puppet::first_person(own);
            }
            if let Some(p) = &mut self.fp { p.follow_me(dt) }
        } else if let Some(p) = self.fp.take() { p.destroy() }
        if self.arrived && versus { self.versus() } else { ui::hud(""); ui::watch(false) }
        if self.arrived && self.place.is_none() { self.share_stage(dt) }
        self.marks_and_hints();
        true
    }
}

/// How long a mark stays, and how long without finding anything before a hint, and how long a hint shows.
const MARK_FOR: Duration = Duration::from_secs(8);
const HINT_AFTER: Duration = Duration::from_secs(120);
const HINT_FOR: Duration = Duration::from_secs(3);
/// Each player's mark colour, by player number.
const COLORS: [[f32; 4]; 4] = [[0.3, 0.85, 1.0, 1.0], [1.0, 0.6, 0.2, 1.0], [0.45, 1.0, 0.35, 1.0], [1.0, 0.45, 0.85, 1.0]];
const HINT_COLOR: [f32; 4] = [1.0, 0.9, 0.25, 1.0];
/// Played for a mark or a hint.
const PING: &str = "/Game/Sounds/Maps/Supermarket/supermarket_notification_1_Cue.supermarket_notification_1_Cue";

unsafe fn sound(path: &str) {
    let (Some(g), Some(w)) = (ue::find("/Script/Engine.Default__GameplayStatics"), ue::world()) else { return };
    let Some(s) = ue::load("/Script/Engine.SoundBase", path) else { log("no ping sound"); return };
    g.call("PlaySound2D", &[("WorldContextObject", raw(&w.0)), ("Sound", raw(&s.0)), ("VolumeMultiplier", raw(&1f32)), ("PitchMultiplier", raw(&1f32))]);
}

/// The spot in the middle of the screen, where the camera looks, up to 50 metres away.
unsafe fn aim() -> Option<V3> {
    let (at, rot) = puppet::camera()?;
    let (p, y) = (rot[0].to_radians(), rot[1].to_radians());
    let end = [at[0] + 5000.0 * p.cos() * y.cos(), at[1] + 5000.0 * p.cos() * y.sin(), at[2] + 5000.0 * p.sin()];
    let me = puppet::local_player()?;
    let lib = ue::find("/Script/Engine.Default__KismetSystemLibrary")?;
    let mut r = lib.call("LineTraceSingle", &[("WorldContextObject", raw(&me.0)), ("Start", raw(&at)), ("End", raw(&end)),
        ("TraceChannel", &[0]), ("bTraceComplex", &[0]), ("bIgnoreSelf", &[1])])?;
    if r.out::<u8>("ReturnValue")? == 0 { return None }
    let hit: [u8; 0x88] = r.out("OutHit")?;
    let off = ue::find("/Script/Engine.HitResult")?.field("ImpactPoint")?;
    let v: V3 = *(hit[off..].as_ptr() as *const V3);
    v.iter().all(|f| f.is_finite()).then_some(v)
}

impl Play {
    /// Brother vs Sister: sisters see each other's marks; the brother's are his alone.
    fn sees_marks_of(&self, from: u8) -> bool {
        let s = self.settings;
        !(s.versus && s.playing) || (from != s.hunter && self.me != s.hunter) || from == self.me
    }

    unsafe fn marks_and_hints(&mut self) {
        if !self.arrived { return ui::marks(&[]) }
        if ui::take_ping() && self.watch.is_none() {
            if let Some(at) = aim() {
                self.marks.insert(self.me, (at, Instant::now()));
                sound(PING);
                let s = self.settings;
                if !(s.versus && s.playing && self.me == s.hunter) { self.net.send(postcard::to_stdvec(&Pkt::Mark(at)).unwrap()) }
            }
        }
        self.marks.retain(|_, (_, t)| t.elapsed() < MARK_FOR);
        // Hints: every goal item that turns up restarts the wait.
        if let Some((found, loose)) = self.settings.hints.then(|| self.stage.goals()).flatten() {
            if found != self.found.0 { self.found = (found, Instant::now()) }
            if self.found.1.elapsed() >= self.test_hint.map_or(HINT_AFTER, Duration::from_secs) && !loose.is_empty() {
                self.found.1 = Instant::now();
                self.hint = Some((Instant::now(), loose));
                sound(PING);
                log("hint shown");
            }
        }
        if self.hint.as_ref().is_some_and(|(t, _)| t.elapsed() >= HINT_FOR) { self.hint = None }
        let eye = puppet::camera().map_or([0.0; 3], |c| c.0);
        let metres = |at: V3| ((0..3).map(|i| (at[i] - eye[i]).powi(2)).sum::<f32>().sqrt() / 100.0).round();
        let mut list = vec![];
        for (slot, (at, _)) in &self.marks {
            let name = self.roster.iter().find(|m| m.slot == *slot).map_or("?", |m| m.name.as_str());
            list.push(ui::Mark { at: *at, text: format!("{name}  {}M", metres(*at)), color: COLORS[*slot as usize % 4] });
        }
        for at in self.hint.iter().flat_map(|h| &h.1) { list.push(ui::Mark { at: *at, text: format!("HINT  {}M", metres(*at)), color: HINT_COLOR }) }
        ui::marks(&list);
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
            ui::hud("");
            ui::watch(false);
            ui::marks(&[]);
            if ue::world().map_or(0, |w| w.0) == self.world.0 { if let Some(p) = self.fp.take() { p.destroy() } }
            puppet::wear(0);
        }
    }
}
