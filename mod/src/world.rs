//! Keeps the stage the same for everyone. Each game runs its own copy of the stage. The game's objects can
//! write down and load their own state for saves, so whoever changes an object sends that state to the others.
use crate::{json::{Fields, Json, Val}, log, puppet::{self, Pose, V3}, ue::{self, raw, Obj}};
use serde::{Deserialize, Serialize};
use std::{collections::{HashMap, HashSet}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

/// One object's state.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Thing { id: u32, pos: V3, rot: V3, mode: u8, fields: Fields,
    /// The player who carries it.
    holder: Option<u8>,
    /// Set for objects that were not in the stage from the start.
    class: Option<String> }

#[derive(Serialize, Deserialize)]
pub enum Msg {
    /// Joiner to host: I am in the stage, what does it look like?
    Here,
    /// Host: everything. Whatever is not listed is gone.
    All(Vec<Thing>),
    State { at: u64, thing: Thing },
    /// Objects in motion, many times a second. May be lost.
    Move { at: u64, things: Vec<(u32, V3, V3)> },
    Gone(u32),
}
pub enum To { All, Host, One(u8), Fast }

// EFlatMode
const FREE: u8 = 0;
const HAND: u8 = 4;
const INVENTORY: u8 = 7;
const NO_COLLISION: u8 = 8;
const HOLD_NO_COLLISION: u8 = 9;
const HOLD: u8 = 11;
/// In a player's hands or pockets, including on the way there.
fn carried(m: u8) -> bool { matches!(m, HAND | INVENTORY | HOLD_NO_COLLISION | HOLD) }
// AFlatActor's function table
const LOAD: usize = 0x610;
const LOAD_POST: usize = 0x618;
const SAVE: usize = 0x628;
const NEEDS_SAVE: usize = 0x341;
const ON_SPAWN_PLAYER: usize = 0x0049e220;
const ON_SPAWN_NEIGHBOR: usize = 0x0049e200;
const TO_ROTATOR: usize = 0x00600740;

struct Ent {
    obj: Obj, name: u64, door: bool, new: Option<Instant>,
    /// As everyone last agreed, in this game's own words.
    base: Thing, quat: [f32; 4],
    prev: V3, still: Instant, mode: u8,
    /// We are sending its motion.
    mine: bool,
    /// Someone else is moving it: since when we last heard, and where to.
    driven: Option<(Instant, V3, V3)>,
    /// Ignore our own changes until then: they are echoes of what we were sent.
    quiet: Instant,
    heard: u64, held: Option<u8>,
    /// When this player last changed it, for example by picking it up. Others' older news must not undo that.
    touched: Option<Instant>,
}

pub struct World { ents: HashMap<u32, Ent>, ptrs: HashMap<usize, u32>, pub ready: bool, since: Instant, asked: Option<Instant>, turn: usize, sent: Instant, born: u32, out: Vec<(To, Msg)>,
    /// The toy basket: when last checked, and a count that disagreed with the toys in it.
    counted: Instant, wrong: Option<i32> }

unsafe fn rd<T: Copy>(p: usize) -> T { (p as *const T).read_unaligned() }
fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64) }
fn dist(a: V3, b: V3) -> f32 { (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt() }
fn hash(s: &str) -> u32 { s.bytes().fold(0x811c9dc5, |h, b| (h ^ b as u32).wrapping_mul(0x01000193)) }
/// The angle between two rotations, in degrees.
fn angle(a: [f32; 4], b: [f32; 4]) -> f32 { (0..4).map(|i| a[i] * b[i]).sum::<f32>().abs().min(1.0).acos().to_degrees() * 2.0 }
fn same(a: &Fields, b: &Fields) -> bool { a.len() == b.len() && a.iter().all(|(k, v)| b.iter().any(|(l, w)| k == l && v.near(w))) }

unsafe fn place(o: Obj) -> Option<(V3, [f32; 4])> {
    let root: usize = rd(o.0 + 0x158);
    (root != 0).then(|| (rd(root + 0x190), rd(root + 0x180)))
}
unsafe fn rotator(q: [f32; 4]) -> V3 {
    let f: unsafe extern "system" fn(*const [f32; 4], *mut V3) -> usize = std::mem::transmute(ue::at(TO_ROTATOR));
    #[repr(align(16))] struct Q([f32; 4]);
    let (q, mut r) = (Q(q), [0.0; 3]);
    f(&q.0, &mut r);
    r
}
unsafe fn mode(o: Obj) -> u8 { let c: usize = rd(o.0 + 0x328); if c == 0 { 10 } else { rd(c + 0xf0) } }
unsafe fn vcall(o: Obj, slot: usize, arg: usize) { let f: unsafe extern "system" fn(usize, usize) = std::mem::transmute(rd::<usize>(rd::<usize>(o.0) + slot)); f(o.0, arg) }
pub unsafe fn put(o: Obj, pos: V3, rot: V3) { o.call("K2_SetActorLocationAndRotation", &[("NewLocation", raw(&pos)), ("NewRotation", raw(&rot)), ("bTeleport", &[1])]); }

/// Asks an object for its state, as the game does when it saves.
unsafe fn look(id: u32, o: Obj) -> Option<(Thing, [f32; 4])> {
    let (pos, quat) = place(o)?;
    let j = Json::new();
    vcall(o, SAVE, j.obj);
    let mut fields = j.read();
    let mut class = None;
    fields.retain(|(k, v)| match (k.as_str(), v) {
        ("ClassGeneratedBy", Val::Text(s)) => { class = Some(s.clone()); false }
        ("Position" | "Rotation" | "Mode", _) => false,
        _ => true,
    });
    Some((Thing { id, pos, rot: rotator(quat), mode: mode(o), fields, holder: None, class }, quat))
}

unsafe fn list() -> Vec<Obj> {
    let all = || {
        let (g, w, c) = (ue::find("/Script/Engine.Default__GameplayStatics")?, ue::world()?, ue::find("/Script/HelloNeighbor.FlatActor")?);
        g.call("GetAllActorsOfClass", &[("WorldContextObject", raw(&w.0)), ("ActorClass", raw(&c.0))])?.out::<(usize, i32, i32)>("OutActors")
    };
    let Some((p, n, _)) = all() else { return vec![] };
    let v: Vec<Obj> = (0..n.max(0) as usize).map(|i| Obj(rd(p + i * 8))).collect();
    ue::free_mem(p);
    v.into_iter().filter(|o| rd::<u8>(o.0 + NEEDS_SAVE) != 0 && place(*o).is_some()).collect()
}

/// The stage's own script decides which part of the story this player is in, so it is not shared.
unsafe fn private(o: Obj) -> bool { let n = o.class().name(); n.strip_prefix("BP_Set").is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())) }

impl World {
    pub fn new() -> World { let t = Instant::now(); World { ents: HashMap::new(), ptrs: HashMap::new(), ready: false, since: t, asked: None, turn: 0, sent: t, born: 0, out: vec![], counted: t, wrong: None } }

    unsafe fn add(&mut self, id: u32, o: Obj, new: bool) -> Option<()> {
        let (base, quat) = look(id, o)?;
        let t = Instant::now();
        self.ptrs.insert(o.0, id);
        self.ents.insert(id, Ent { obj: o, name: o.name_id(), door: o.is_a("Door"), new: new.then_some(t), prev: base.pos, mode: base.mode, base, quat,
            still: t, mine: false, driven: None, quiet: t, heard: 0, held: None, touched: None });
        Some(())
    }

    /// Runs every frame while in the stage. `others` are the other players here, with where their hand is.
    pub unsafe fn tick(&mut self, me: u8, host: bool, at: Option<V3>, others: &[(u8, Pose, Option<V3>)], dt: f32) -> Vec<(To, Msg)> {
        let t = Instant::now();
        let all = list();
        let here: HashSet<usize> = all.iter().map(|o| o.0).collect();

        // Objects that are gone. A reused address has another name.
        let gone: Vec<u32> = self.ents.iter().filter(|(_, e)| !here.contains(&e.obj.0) || e.obj.name_id() != e.name).map(|(i, _)| *i).collect();
        for id in gone {
            if let Some(e) = self.ents.remove(&id) { self.ptrs.remove(&e.obj.0); if self.ready && e.held.is_none() { self.out.push((To::All, Msg::Gone(id))) } }
        }
        for o in all {
            if self.ptrs.contains_key(&o.0) || private(o) { continue }
            if !self.ready {
                // The same stage gives the same names in every game.
                let level = o.outer().and_then(|l| l.outer()).map_or(String::new(), |w| w.name());
                self.add(hash(&format!("{level}/{}", o.name())), o, false);
            } else {
                self.born += 1;
                let id = hash(&format!("{me}/{}/{}", self.born, now()));
                if self.add(id, o, true).is_some() { let e = &self.ents[&id]; let thing = e.carried(me); self.out.push((To::All, Msg::State { at: now(), thing })) }
            }
        }

        if !self.ready {
            // The host's stage is the one that counts, once it has settled.
            if host { if self.since.elapsed() > Duration::from_secs(2) { self.ready = true; let all = self.all(me); self.out.push((To::All, all)) } }
            else if self.asked.is_none_or(|a| a.elapsed() > Duration::from_secs(5)) { self.asked = Some(t); self.out.push((To::Host, Msg::Here)) }
            return std::mem::take(&mut self.out);
        }

        let send = self.sent.elapsed() > Duration::from_millis(50);
        if send { self.sent = t }
        // Every object is asked for its full state four times a second, in turns, as that costs more than reading its place.
        self.turn = (self.turn + 1) % 15;
        let mut moves = vec![];
        for (n, (id, e)) in self.ents.iter_mut().enumerate() {
            let Some((pos, quat)) = place(e.obj) else { continue };
            let m = mode(e.obj);
            if let Some(h) = e.held {
                // In another player's hand.
                if let (true, Some((_, p, hand))) = (e.base.mode != INVENTORY, others.iter().find(|o| o.0 == h)) {
                    let (s, c) = p.yaw.to_radians().sin_cos();
                    let at = hand.unwrap_or([p.feet[0] + c * 45.0 - s * 22.0, p.feet[1] + s * 45.0 + c * 22.0, p.feet[2] + if p.crouch { 70.0 } else { 115.0 }]);
                    put(e.obj, at, [0.0, p.yaw, 0.0]);
                }
                continue;
            }
            // Picked up here while someone else was moving it: ours now.
            if carried(m) && !carried(e.mode) { e.driven = None }
            if let Some((seen, to, rot)) = e.driven {
                if seen.elapsed() > Duration::from_secs(1) { e.driven = None; e.settle(); continue }
                let k = 1.0 - (-dt * 18.0).exp();
                let p = if dist(pos, to) > 400.0 { to } else { std::array::from_fn(|i| pos[i] + (to[i] - pos[i]) * k) };
                put(e.obj, p, rot);
                continue;
            }
            if dist(pos, e.prev) > 0.1 { e.still = t; e.prev = pos }
            if e.quiet > t { continue }
            if m != e.mode && (carried(m) || carried(e.mode)) { e.touched = Some(t) }
            let carried = carried(m);
            let near = at.is_some_and(|a| dist(a, pos) < 400.0);
            if m != e.mode || n % 15 == self.turn || (near && n % 3 == self.turn % 3) {
                let Some((s, q)) = look(*id, e.obj) else { continue };
                if m != e.base.mode || !same(&s.fields, &e.base.fields) {
                    (e.base, e.quat, e.mode) = (s, q, m);
                    self.out.push((To::All, Msg::State { at: now(), thing: e.carried(me) }));
                }
                e.mode = m;
            }
            if carried { e.mine = false; continue }
            let moved = dist(pos, e.base.pos) > 3.0 || angle(quat, e.quat) > 3.0;
            let rested = e.still.elapsed() > Duration::from_millis(300);
            if moved && !e.mine {
                // Whoever is nearest speaks for a moving object. Anything else waits until it has stopped by itself.
                let d = at.map_or(f32::MAX, |a| dist(a, pos));
                let nearest = others.iter().all(|(s, p, _)| { let o = dist(p.feet, pos); d < o || (d == o && me < *s) });
                e.mine = nearest || e.still.elapsed() > Duration::from_millis(1500);
            }
            if e.mine && rested {
                e.mine = false;
                e.settle();
                self.out.push((To::All, Msg::State { at: now(), thing: e.carried(me) }));
            } else if e.mine && send { moves.push((*id, pos, rotator(quat))) }
        }
        if self.counted.elapsed() > Duration::from_secs(2) { self.counted = t; self.check_basket() }
        // Few enough for one datagram.
        for m in moves.chunks(30) { self.out.push((To::Fast, Msg::Move { at: now(), things: m.to_vec() })) }
        std::mem::take(&mut self.out)
    }

    /// The basket counts toys as they go in, so a toy that arrived the wrong way can be missed in one game and
    /// not another. Each game counts the toys that sit in it, and fixes the number if it stays wrong, so the
    /// last toy ends the stage everywhere.
    unsafe fn check_basket(&mut self) {
        let Some(b) = self.ents.values().find(|e| e.obj.is_a("BP_LaundryBasket_C")) else { return };
        let (o, at) = (b.obj, b.base.pos);
        let Some(count) = o.get::<i32>("CountObjects") else { return };
        let inside = self.ents.values().filter(|e| e.held.is_none() && dist(e.base.pos, at) < 300.0
            && e.base.fields.iter().any(|(k, v)| k == "InSocket" && matches!(v, Val::Bool(true)))).count() as i32;
        if inside == count { self.wrong = None; return }
        if self.wrong == Some(inside) {
            log(&format!("basket: count {count} but {inside} toys inside, fixed"));
            o.set("CountObjects", inside);
            self.wrong = None;
        } else { self.wrong = Some(inside) }
    }

    /// The goal items (the toys that go in the basket): how many are found, in the basket or carried, and where the rest are.
    /// Every stage names its toys differently (BasketToy, CashToy, BasketHumanToy, BrainToy); some stages have two baskets.
    pub unsafe fn goals(&self) -> Option<(usize, Vec<V3>)> {
        let toys: Vec<&Ent> = self.ents.values().filter(|e| { let c = e.obj.class().name(); c.contains("Toy") && c.starts_with("BP_") } || e.base.fields.iter().any(|(k, _)| k == "InSocket")).collect();
        if toys.is_empty() { return None }
        let baskets: Vec<V3> = self.ents.values().filter(|e| e.obj.is_a("BP_LaundryBasket_C")).map(|b| b.base.pos).collect();
        let at = |e: &Ent| e.obj.call("K2_GetActorLocation", &[]).and_then(|mut r| r.out::<V3>("ReturnValue")).unwrap_or(e.base.pos);
        let found = |e: &Ent| e.held.is_some() || carried(e.mode) || e.obj.get::<u8>("InSocket").unwrap_or(0) != 0 || baskets.iter().any(|b| dist(at(e), *b) < 300.0);
        let loose = toys.iter().filter(|e| !found(e)).map(|e| at(e)).collect();
        Some((toys.iter().filter(|e| found(e)).count(), loose))
    }

    unsafe fn all(&self, me: u8) -> Msg { Msg::All(self.ents.values().map(|e| e.carried(me)).collect()) }

    pub unsafe fn hear(&mut self, from: u8, host: bool, me: u8, m: Msg) {
        match m {
            Msg::Here if host && self.ready => { let all = self.all(me); self.out.push((To::One(from), all)) }
            Msg::All(things) if from == 0 && !host => {
                let first = !std::mem::replace(&mut self.ready, true);
                let keep: HashSet<u32> = things.iter().map(|t| t.id).collect();
                let extra: Vec<u32> = self.ents.iter().filter(|(i, e)| !keep.contains(i) && !carried(e.mode)).map(|(i, _)| *i).collect();
                log(&format!("world from host: {} objects, {} extra here", things.len(), extra.len()));
                for id in extra { self.remove(id) }
                let mut fixed = 0;
                for t in things {
                    // What we carry is ours, unless somebody already has it.
                    if let Some(e) = self.ents.get(&t.id) {
                        if carried(e.mode) && t.holder.is_none_or(|h| h == me) { continue }
                        if t.holder.is_none() && e.held.is_none() && e.mode == t.mode && same(&e.base.fields, &t.fields) && dist(e.base.pos, t.pos) < 3.0 { continue }
                    }
                    fixed += 1;
                    self.apply(0, me, 0, t, true);
                }
                log(&format!("world: {fixed} objects changed to match"));
                if first {
                    for e in self.ents.values().filter(|e| carried(e.mode)) { self.out.push((To::All, Msg::State { at: now(), thing: e.carried(me) })) }
                }
            }
            Msg::State { at, thing } if self.ready => self.apply(from, me, at, thing, false),
            Msg::Move { at, things } if self.ready => for (id, pos, rot) in things {
                let Some(e) = self.ents.get_mut(&id) else { continue };
                if at <= e.heard || e.held.is_some() || carried(e.mode) || e.recent() || !pos.iter().chain(&rot).all(|f| f.is_finite()) { continue }
                // Two games moving the same thing: the lower player number wins.
                if e.mine { if from > me { continue } e.mine = false }
                e.driven = Some((Instant::now(), pos, rot));
            },
            Msg::Gone(id) if self.ready => self.remove(id),
            _ => {}
        }
    }

    unsafe fn remove(&mut self, id: u32) {
        let Some(e) = self.ents.remove(&id) else { return };
        self.ptrs.remove(&e.obj.0);
        if carried(e.mode) { drop_item(e.obj) }
        e.obj.call("K2_DestroyActor", &[]);
    }

    unsafe fn apply(&mut self, from: u8, me: u8, at: u64, t: Thing, all: bool) {
        if !t.pos.iter().chain(&t.rot).all(|f| f.is_finite()) || !t.fields.iter().all(|f| f.1.finite()) || t.fields.len() > 64 { return }
        // Only the one who carries something says so, except when the host lists everything.
        let holder = if all { t.holder } else { t.holder.map(|_| from) };
        if holder == Some(me) { return }
        if !self.ents.contains_key(&t.id) {
            let Some(class) = &t.class else { return };
            // The same event in both games made one of these in each: they are one object.
            let twin = self.ents.iter().find(|(_, e)| e.new.is_some_and(|n| n.elapsed() < Duration::from_secs(10)) && e.base.class.as_ref() == Some(class) && dist(e.base.pos, t.pos) < 300.0).map(|(i, _)| *i);
            if let (Some(id), true) = (twin, from < me) {
                let mut e = self.ents.remove(&id).unwrap();
                (e.new, e.base.id) = (None, t.id);
                self.ptrs.insert(e.obj.0, t.id);
                self.ents.insert(t.id, e);
                self.out.push((To::All, Msg::Gone(id)));
            } else {
                let Some(o) = spawn(class, t.pos) else { return log(&format!("could not make {class}")) };
                if self.add(t.id, o, false).is_none() { return }
            }
        }
        let e = self.ents.get_mut(&t.id).unwrap();
        if e.held.is_some_and(|h| h != from && from != 0) && !all { return }
        // We are in the middle of changing it, so this is older than what we are about to send.
        if holder.is_none() && !all && e.recent() { return }
        if carried(e.mode) {
            // Two players took it at the same moment: the lower number keeps it.
            if holder.is_none_or(|h| h > me) { return }
            drop_item(e.obj);
        }
        (e.heard, e.mine, e.driven) = (at, false, None);
        if let Some(h) = holder {
            if e.held.is_none() { e.obj.call("SetActorEnableCollision", &[("bNewActorEnableCollision", &[0])]); set_mode(e.obj, NO_COLLISION); }
            e.obj.call("SetActorHiddenInGame", &[("bNewHidden", &[(t.mode == INVENTORY) as u8])]);
            (e.held, e.base.mode, e.mode) = (Some(h), t.mode, NO_COLLISION);
            return;
        }
        if e.held.take().is_some() {
            e.obj.call("SetActorHiddenInGame", &[("bNewHidden", &[0])]);
            e.obj.call("SetActorEnableCollision", &[("bNewActorEnableCollision", &[1])]);
        }
        e.quiet = Instant::now() + Duration::from_millis(if e.door { 1200 } else { 400 });
        let swing = t.fields.iter().find_map(|(k, v)| match v { Val::Num(n) if k == "DoorState" => Some(*n as u8), _ => None }).filter(|s| e.door && !all && matches!(s, 1 | 3));
        if let Some(s) = swing {
            // Let it swing here too. Its exact place follows when it stops.
            let force: f32 = e.obj.get("m_fDefaultForce").unwrap_or(0.0);
            e.obj.call("SetDoorState", &[("State", &[s]), ("Force", raw(&if s == 3 { force } else { 0.0 }))]);
            e.base.fields = t.fields;
            return;
        }
        let j = Json::new();
        let v = |n: [&str; 3], v: V3| Val::Group(n.iter().zip(v).map(|(n, v)| (n.to_string(), v as f64)).collect());
        j.set("Position", &v(["X", "Y", "Z"], t.pos));
        j.set("Rotation", &v(["Pitch", "Yaw", "Roll"], t.rot));
        j.set("Mode", &Val::Num(t.mode as f64));
        for (k, f) in &t.fields { j.set(k, f) }
        vcall(e.obj, LOAD, j.obj);
        vcall(e.obj, LOAD_POST, 0);
        // Some objects' own scripts send them back to where they started when they load.
        if place(e.obj).is_some_and(|(p, _)| dist(p, t.pos) > 3.0) { put(e.obj, t.pos, t.rot) }
        e.settle();
    }

    /// Host: somebody left, so what they carried drops where they stood, if we know.
    pub unsafe fn left(&mut self, slot: u8, at: Option<V3>) {
        let ids: Vec<u32> = self.ents.iter().filter(|(_, e)| e.held == Some(slot)).map(|(i, _)| *i).collect();
        for (k, id) in ids.into_iter().enumerate() {
            let Some((mut t, _)) = look(id, self.ents[&id].obj) else { continue };
            t.mode = FREE;
            // Pocketed things are still where they were picked up. A little apart, so they do not land in each other.
            if let Some(a) = at { t.pos = [a[0] + 25.0 * (k % 3) as f32, a[1] + 25.0 * (k / 3) as f32, a[2] + 60.0] }
            self.apply(0, u8::MAX, now(), t.clone(), false);
            self.out.push((To::All, Msg::State { at: now(), thing: t }));
        }
    }

    /// For the `world` developer command: one line per object whose name contains `s`.
    pub unsafe fn describe(&self, s: &str) {
        log(&format!("  ready {} objects {} moving here {} elsewhere {} held {}", self.ready, self.ents.len(), self.ents.values().filter(|e| e.mine).count(),
            self.ents.values().filter(|e| e.driven.is_some()).count(), self.ents.values().filter(|e| e.held.is_some()).count()));
        let mut v: Vec<_> = self.ents.iter().map(|(i, e)| (e.obj.name(), i, e)).filter(|e| !s.is_empty() && e.0.contains(s)).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        for (n, i, e) in v {
            if let Some((t, _)) = look(*i, e.obj) { log(&format!("  {n} {i:08x} {:.0?} {:.0?} mode {} {:?} held {:?}", t.pos, t.rot, t.mode, t.fields, e.held)) }
        }
    }
}

impl Ent {
    fn recent(&self) -> bool { self.touched.is_some_and(|t| t.elapsed() < Duration::from_millis(1500)) }
    /// What this object is like right now is what everyone agrees on.
    unsafe fn settle(&mut self) {
        if let Some((b, q)) = look(self.base.id, self.obj) { (self.prev, self.mode, self.base, self.quat) = (b.pos, b.mode, b, q) }
        self.still = Instant::now();
    }
    fn carried(&self, me: u8) -> Thing {
        let mut t = self.base.clone();
        t.holder = self.held.or(carried(t.mode).then_some(me));
        t
    }
}

unsafe fn set_mode(o: Obj, m: u8) { let c: usize = rd(o.0 + 0x328); if c != 0 { Obj(c).call("SetMode", &[("NewMode", &[m])]); } }

unsafe fn drop_item(o: Obj) {
    let i = puppet::local_player().and_then(|p| p.call("GetInventory", &[])).and_then(|mut r| r.out::<usize>("ReturnValue")).filter(|i| *i != 0);
    if let Some(i) = i { Obj(i).call("RemoveObject", &[("Object", raw(&o.0))]); }
}

/// Makes an object that appeared in another player's game.
unsafe fn spawn(class: &str, at: V3) -> Option<Obj> {
    // Only the game's own objects.
    if !class.starts_with("/Game/") { return None }
    let c = ue::load("/Script/CoreUObject.Class", class)?;
    let base = ue::find("/Script/HelloNeighbor.FlatActor")?;
    if !c.child_of(base) { return None }
    let o = puppet::spawn_class(c, at)?;
    for (f, who) in [(ON_SPAWN_PLAYER, puppet::local_player()), (ON_SPAWN_NEIGHBOR, crate::brother::find())] {
        let f: unsafe extern "system" fn(usize, usize) = std::mem::transmute(ue::at(f));
        if let Some(w) = who { f(o.0, w.0) }
    }
    Some(o)
}
