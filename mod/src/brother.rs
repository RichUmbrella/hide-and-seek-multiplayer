//! One brother for everyone. The game's brother only knows one player, the local one. So he is run by the game
//! of whoever is nearest to him, where he can see, chase and catch them as usual. Everyone else sees a copy.
use crate::{log, puppet::V3, ue::{self, raw, Obj}, world::put};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Clone, Serialize, Deserialize)]
pub struct Look { pos: V3, yaw: f32, pub state: u8, asleep: bool, hidden: bool,
    /// The plain variables that drive his animation, as they are in memory.
    vars: Vec<u8>, montage: Option<(String, String, f32)> }

const SET_SLEEP: usize = 0x00520e90;
const FLAGS: usize = 0x9a9; // bit 1: asleep
const DEMO: u8 = 3; // this and TUTORIAL are scripted scenes

#[derive(Default)]
pub struct Brother {
    /// The player whose game runs him.
    pub owner: u8,
    copy: Option<Copy>, pub last: Option<Look>, heard: Option<Instant>, pub moved: Option<Instant>,
}
struct Copy { of: usize, state: u8, at: V3, yaw: f32, montage: Option<(String, String)>, script: Option<(usize, i32)>, checked: Instant }

unsafe fn rd<T: std::marker::Copy>(p: usize) -> T { (p as *const T).read_unaligned() }

pub unsafe fn find() -> Option<Obj> {
    let s: usize = ue::find("/Script/HelloNeighbor.Default__Sosed")?.call("FindSosed", &[])?.out("ReturnValue")?;
    (s != 0).then_some(Obj(s))
}
unsafe fn anim(s: Obj) -> Option<Obj> { Some(Obj(Obj(s.get::<usize>("Mesh").filter(|m| *m != 0)?).get::<usize>("AnimScriptInstance").filter(|a| *a != 0)?)) }
unsafe fn state(s: Obj) -> u8 { s.call("GetState", &[]).and_then(|mut r| r.out("ReturnValue")).unwrap_or(0) }
unsafe fn sleep(s: Obj, on: bool) { let f: unsafe extern "system" fn(usize, bool) = std::mem::transmute(ue::at(SET_SLEEP)); f(s.0, on) }

/// Where the animation's plain variables are: the same list in every game, as it is the same class.
unsafe fn vars(a: Obj) -> Vec<(usize, usize)> {
    a.class().children().filter(|p| match p.class().name().as_str() {
        "FloatProperty" | "BoolProperty" | "ByteProperty" | "IntProperty" | "EnumProperty" => true,
        "StructProperty" => { let n = p.name(); !n.starts_with("AnimGraphNode") && n != "UberGraphFrame" && rd::<i32>(p.0 + 0x34) == 12 }
        _ => false,
    }).map(|p| (a.0 + rd::<i32>(p.0 + 0x44) as usize, rd::<i32>(p.0 + 0x34).clamp(0, 12) as usize)).collect()
}

unsafe fn path(o: Obj) -> String { o.outer().map_or(String::new(), |p| format!("{}.{}", p.name(), o.name())) }

/// The one-off animation he is playing: asset, slot if it was started from a plain sequence, and time.
unsafe fn montage(a: Obj) -> Option<(String, String, f32)> {
    let m: usize = a.call("GetCurrentActiveMontage", &[])?.out("ReturnValue")?;
    if m == 0 { return None }
    let t: f32 = a.call("Montage_GetPosition", &[("Montage", raw(&m))])?.out("ReturnValue")?;
    let p = path(Obj(m));
    if p.starts_with("/Game/") { return Some((p, String::new(), t)) }
    let (tracks, n): (usize, i32) = Obj(m).get("SlotAnimTracks")?;
    if n < 1 { return None }
    let (segments, n): (usize, i32) = rd(tracks + 8);
    if n < 1 { return None }
    let seq: usize = rd(segments);
    (seq != 0).then(|| (path(Obj(seq)), Obj(tracks - 0x18).name(), t))
}

unsafe fn play(a: Obj, m: &(String, String, f32)) {
    if !m.0.starts_with("/Game/") { return }
    let Some(asset) = ue::load("/Script/Engine.AnimSequenceBase", &m.0) else { return };
    if m.1.is_empty() {
        a.call("Montage_Play", &[("MontageToPlay", raw(&asset.0)), ("InPlayRate", raw(&1f32)), ("InTimeToStartMontageAt", raw(&m.2)), ("bStopAllMontages", &[1])]);
    } else {
        let s = crate::wide(&m.1);
        let name = ue::find("/Script/Engine.Default__KismetStringLibrary").and_then(|l| l.call("Conv_StringToName", &[("InString", raw(&ue::FStr::new(&s)))])).and_then(|mut r| r.out::<u64>("ReturnValue"));
        let Some(name) = name else { return };
        a.call("PlaySlotAnimationAsDynamicMontage", &[("Asset", raw(&asset.0)), ("SlotNodeName", raw(&name)), ("BlendInTime", raw(&0.2f32)), ("BlendOutTime", raw(&0.2f32)),
            ("InPlayRate", raw(&1f32)), ("LoopCount", raw(&1i32)), ("BlendOutTriggerTime", raw(&-1f32)), ("InTimeToStartMontageAt", raw(&m.2))]);
    }
}

impl Brother {
    /// The stage was reloaded, and he with it.
    pub fn forget(&mut self) { (self.copy, self.last, self.heard) = (None, None, None) }

    pub fn hear(&mut self, from: u8, l: Look) {
        if from == self.owner && l.pos.iter().chain([&l.yaw]).all(|f| f.is_finite()) { self.last = Some(l); self.heard = Some(Instant::now()) }
    }
    pub fn place(&self) -> Option<V3> { self.last.as_ref().map(|l| l.pos) }
    pub fn busy(&self) -> bool { self.last.as_ref().is_some_and(|l| l.state >= DEMO) }

    /// Returns what to send if he runs here, or true if our own story needs him here.
    pub unsafe fn tick(&mut self, me: u8, dt: f32) -> (Option<Look>, bool) {
        let Some(s) = find() else { self.copy = None; return (None, false) };
        if self.copy.as_ref().is_some_and(|c| c.of != s.0) { self.copy = None }
        if self.owner == me { self.wake(s); let l = look(s); self.last = l.clone(); return (l, false) }
        // Until we have heard from his owner he stays as he is.
        let (Some(l), true) = (&self.last, self.heard.is_some_and(|h| h.elapsed() < Duration::from_secs(5))) else { return (None, false) };
        let a = anim(s);
        if self.copy.is_none() {
            log("brother: copy");
            s.call("SetActorTickEnabled", &[("bEnabled", &[0])]);
            sleep(s, true);
            // An empty event leaves the animation's variables to us. The engine skips functions without code.
            let script = a.and_then(|a| a.class().children().find(|f| f.name() == "BlueprintUpdateAnimation")).map(|f| { let n = (f.0 + 0x50) as *mut i32; let old = *n; *n = 0; (n as usize, old) });
            self.copy = Some(Copy { of: s.0, state: state(s), at: l.pos, yaw: l.yaw, montage: None, script, checked: Instant::now() });
        }
        let c = self.copy.as_mut().unwrap();
        if c.checked.elapsed() > Duration::from_secs(1) { c.checked = Instant::now(); if rd::<u8>(s.0 + FLAGS) & 2 == 0 { sleep(s, true) } }
        let k = if (0..3).any(|i| (l.pos[i] - c.at[i]).abs() > 500.0) { 1.0 } else { 1.0 - (-dt * 15.0).exp() };
        for i in 0..3 { c.at[i] += (l.pos[i] - c.at[i]) * k }
        c.yaw += ((l.yaw - c.yaw + 180.0).rem_euclid(360.0) - 180.0) * k;
        put(s, c.at, [0.0, c.yaw, 0.0]);
        s.call("SetActorHiddenInGame", &[("bNewHidden", &[l.hidden as u8])]);
        if let Some(a) = a {
            let v = vars(a);
            if v.iter().map(|v| v.1).sum::<usize>() == l.vars.len() {
                let mut i = 0;
                for (p, n) in v { std::ptr::copy_nonoverlapping(l.vars[i..].as_ptr(), p as *mut u8, n); i += n }
            }
            let want = l.montage.as_ref().map(|m| (m.0.clone(), m.1.clone()));
            if want != c.montage {
                match &l.montage { Some(m) => play(a, m), None => { a.call("Montage_Stop", &[("InBlendOutTime", raw(&0.2f32))]); } }
                c.montage = want;
            }
        }
        // Our own story has started a scene with him.
        let st = state(s);
        let wanted = st != c.state && st >= DEMO;
        c.state = st;
        (None, wanted)
    }

    /// Gives him back to this game.
    pub unsafe fn wake(&mut self, s: Obj) {
        let Some(c) = self.copy.take() else { return };
        log("brother: runs here");
        if let Some((n, old)) = c.script { *(n as *mut i32) = old }
        let l = self.last.as_ref();
        sleep(s, l.is_some_and(|l| l.asleep));
        s.call("SetActorTickEnabled", &[("bEnabled", &[1])]);
        // He keeps chasing, now after this player. A scene of somebody else's story stays theirs.
        if let Some(st) = l.map(|l| l.state).filter(|st| *st < DEMO && state(s) < DEMO) { s.call("SetState", &[("State", &[st])]); }
    }
}

/// Brother vs Sister: keeps the game's own brother asleep, still and out of sight.
pub unsafe fn bench(s: Obj) {
    s.call("SetActorTickEnabled", &[("bEnabled", &[0])]);
    if rd::<u8>(s.0 + FLAGS) & 2 == 0 { sleep(s, true) }
    s.call("SetActorHiddenInGame", &[("bNewHidden", &[1])]);
    s.call("SetActorEnableCollision", &[("bNewActorEnableCollision", &[0])]);
}

unsafe fn look(s: Obj) -> Option<Look> {
    let pos = s.call("K2_GetActorLocation", &[])?.out("ReturnValue")?;
    let rot: V3 = s.call("K2_GetActorRotation", &[])?.out("ReturnValue")?;
    let a = anim(s);
    let mut v = vec![];
    if let Some(a) = a { for (p, n) in vars(a) { v.extend_from_slice(std::slice::from_raw_parts(p as *const u8, n)) } }
    Some(Look { pos, yaw: rot[1], state: state(s), asleep: rd::<u8>(s.0 + FLAGS) & 2 != 0, hidden: s.flag("bHidden").unwrap_or(false),
        vars: v, montage: a.and_then(|a| montage(a)) })
}
