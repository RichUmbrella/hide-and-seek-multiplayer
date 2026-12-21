//! The prairie dog in stage 1, which runs from hole to hole until caught. Its game picks holes at random, so if
//! every player's game ran it, each would see it somewhere else and the shared position would jump between them.
//! Only the game of the player nearest the dog runs it; the others pause their copy and follow the shared position.
use crate::{log, puppet::V3, ue::{self, Obj}};
use std::time::{Duration, Instant};

/// A nearer player takes the dog over only when this much nearer, so two players at about the same distance do
/// not pass it back and forth.
const SWITCH: f32 = 300.0;

#[derive(Default)]
pub struct Dog { pub runner: Option<u8>, paused: bool,
    /// The dog, if this stage has one, and when it was last looked for: looking means going through every object.
    found: Option<ue::Handle>, looked: Option<Instant> }

impl Dog {
    /// `players`: everyone in this stage, this player included, by player number and where they stand.
    pub unsafe fn tick(&mut self, me: u8, players: &[(u8, V3)]) {
        if self.found.as_ref().is_some_and(|h| !h.alive()) { self.found = None }
        if self.found.is_none() && self.looked.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            self.looked = Some(Instant::now());
            self.found = ue::objects().find(|o| o.class().name() == "BP_BasketToyPrairieDog_C" && !o.name().starts_with("Default__")).and_then(|o| ue::Handle::new(o));
        }
        let dog = self.found.as_ref().map(|h| h.obj);
        // Running from hole to hole until caught; after that it is an ordinary toy.
        let running = dog.is_some_and(|d| d.get::<usize>("CurHoles").is_some_and(|h| h != 0));
        let (Some(dog), true) = (dog, running) else { if self.paused { self.set(None, false) } self.runner = None; return };
        let at: V3 = dog.call("K2_GetActorLocation", &[]).and_then(|mut r| r.out("ReturnValue")).unwrap_or_default();
        let far = |p: V3| ((p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2) + (p[2] - at[2]).powi(2)).sqrt();
        let near = players.iter().min_by(|a, b| far(a.1).total_cmp(&far(b.1)).then(a.0.cmp(&b.0))).copied();
        let now = players.iter().find(|p| Some(p.0) == self.runner).copied();
        self.runner = match (now, near) {
            (Some(n), Some(b)) if far(n.1) <= far(b.1) + SWITCH => Some(n.0),
            (_, b) => b.map(|b| b.0),
        };
        let pause = self.runner != Some(me);
        if pause != self.paused { log(&format!("prairie dog run by player {:?}", self.runner)); self.set(Some(dog), pause) }
    }

    /// Pauses or resumes this game's copy of the dog and its holes. Paused, they neither move nor notice the player.
    unsafe fn set(&mut self, dog: Option<Obj>, pause: bool) {
        self.paused = pause;
        let parts = ue::objects().filter(|o| !o.name().starts_with("Default__") && {
            let c = o.class().name();
            c == "BP_BasketToyPrairieDog_C" || c.starts_with("BP_Hole")
        });
        for a in dog.into_iter().chain(parts) {
            a.set("CustomTimeDilation", if pause { 0f32 } else { 1.0 });
            for c in ue::objects().filter(|c| c.outer() == Some(a) && c.is_a("PrimitiveComponent")) {
                // The dog itself must still be picked up, so only the holes stop noticing the player.
                if a.class().name() != "BP_BasketToyPrairieDog_C" { c.call("SetGenerateOverlapEvents", &[("bInGenerateOverlapEvents", &[!pause as u8])]); }
            }
        }
    }
}
