//! The multiplayer screens, opened from a MULTIPLAYER entry in the game's own menus.
use crate::{log, play::{Outcome, Play, State}, puppet::{self, Puppet, CHARS, CHOOSABLE}, saves::{self, Save}, ue::{self, raw, Obj}, ui::{self, *}};
use hns_net::{clean_name, normalize, Session, MAX_PLAYERS};
use std::{path::PathBuf, time::{Duration, Instant}};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Screen { Closed, Name, Home, Join, Lobby, Stage, Load, Char }

#[derive(Clone, Copy, PartialEq, Debug)]
enum Do { SaveName, EditName, Host, OpenJoin, Join, Close, Home, PickStage, Stage(u8), PickSave, Save(u16), Limit, Brother, Start, Leave, Lobby, PickChar, Char(u8), Mode, Lives, Hints }

/// `w` is missing for rows scrolled out of view.
struct Button { w: Option<Obj>, act: Do, on: bool }

/// The game menu we are attached to.
struct Attached { menu: ue::Handle, main: Obj, entry: Obj, entries: Vec<usize>, look: Look, canvas: Canvas,
    /// The main menu rather than the pause menu; every row of the game's list, ours included; which rows are hidden for.
    start: bool, all: Vec<usize>, rows: Option<Option<(bool, bool)>>,
    /// The colour the game draws its menu panel with, which makes it see-through.
    panel: [f32; 4] }

pub struct Menu {
    at: Option<Attached>, looked: Instant, screen: Screen, drawn: String, buttons: Vec<Button>, sel: usize,
    name: String, typed: String, note: (String, bool), joined: Option<Instant>, saves: Vec<Save>,
    /// The chosen character, and the one shown on the character screen.
    pub look: u8, preview: Option<Puppet>, spin: f32,
    chase: crate::chase::Chase,
}

fn name_file() -> Option<PathBuf> { Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("HelloNeighbor/hns-mp-name.txt")) }
fn look_file() -> Option<PathBuf> { Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("HelloNeighbor/hns-mp-character.txt")) }

/// The game's own rows that would change the stage or load for this player alone.
/// The game's rows that change the stage. Their names are not their labels: BT_RestartAct says SELECT STAGE, and
/// BT_Restart, which says I AM STUCK, is not one of them.
const STAGE_ROWS: [&str; 5] = ["BT_NewGame", "BT_RestartAct", "BT_SelectStage", "BT_SelectLevel", "BT_Stages"];

/// The game's own row spacing and text size.
const ROW: f32 = 120.0;
const TEXT: i32 = 50;
const SMALL: i32 = 36;

impl Menu {
    pub fn new() -> Self {
        let name = name_file().and_then(|f| std::fs::read_to_string(f).ok()).map(|n| clean_name(&n)).unwrap_or_default();
        let look = look_file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| s.trim().parse::<u8>().ok()).filter(|c| *c < CHOOSABLE).unwrap_or(0);
        Menu { at: None, looked: Instant::now(), screen: Screen::Closed, drawn: String::new(), buttons: vec![], sel: 0,
            name, typed: String::new(), note: Default::default(), joined: None, saves: vec![], look, preview: None, spin: 0.0, chase: crate::chase::Chase::new() }
    }

    /// The world is going away, and every widget with it.
    pub fn forget(&mut self) { self.at = None; self.screen = Screen::Closed; self.drawn.clear(); self.buttons.clear(); self.preview = None }

    pub unsafe fn tick(&mut self, play: &mut Option<Play>) {
        if self.at.as_ref().is_some_and(|a| !a.menu.alive()) { log("menu gone"); self.forget() }
        if self.at.is_none() && self.looked.elapsed() > Duration::from_millis(250) {
            self.looked = Instant::now();
            self.at = attach();
            if self.at.is_some() {
                if let Some(p) = play.as_ref() { if !p.settings.playing { self.screen = Screen::Lobby } } else if self.name.is_empty() { self.open_name() } else if !self.note.0.is_empty() { self.screen = Screen::Home }
            }
        }
        if let Some(p) = play.as_mut() { p.look = self.look }
        self.chase.tick(self.at.as_ref().filter(|a| on_screen(a.menu.obj)).map(|a| a.menu.obj));
        if let Some(a) = self.at.as_mut() {
            let key = play.as_ref().map(|p| (p.host, p.settings.versus));
            // The game refills its list of rows now and then, which would bring hidden rows back into the keyboard's path.
            if a.rows != Some(key) || entries(a.menu.obj) != a.entries { a.rows = Some(key); rows(a, key) }
            // The game allows I AM STUCK only at times; every player may use it whenever the menu is open.
            if let Some(r) = a.menu.obj.get::<usize>("RestartObject").filter(|r| *r != 0).map(Obj) {
                if r.get::<u8>("bCanRestart") == Some(0) {
                    r.set("bCanRestart", 1u8);
                    if let Some(t) = a.menu.obj.get::<usize>("TB_Restart").filter(|t| *t != 0) { ui::tint(Obj(t), "InColorAndOpacity", WHITE) }
                }
            }
        }
        let shown = self.at.as_ref().is_some_and(|a| on_screen(a.menu.obj));
        ui::menu_shown(shown);
        let Some(a) = self.at.as_ref().filter(|_| shown) else {
            // Next time the menu opens it starts at the top.
            if self.screen != Screen::Closed && self.at.is_some() { self.show(Screen::Closed); self.draw(None) }
            self.show_preview(None);
            if ui::hooked() { ui::take_input(); ui::route(Keys::Game) }
            return;
        };

        // Our row in the game's own list: the game moves the highlight, we act on it.
        let i = a.menu.obj.get::<i32>("SelectorMenuPause").unwrap_or(-1);
        let on_entry = entries(a.menu.obj).get(i as usize) == Some(&a.entry.0);
        ui::route(if self.screen != Screen::Closed { Keys::Ours } else if on_entry { Keys::EnterOnly } else { Keys::Game });

        for e in ui::take_input() {
            if self.screen == Screen::Closed {
                if e == Input::Enter && on_entry {
                    if play.is_some() { self.show(Screen::Lobby) } else if self.name.is_empty() { self.open_name() } else { self.show(Screen::Home) }
                }
            } else { self.input(e, play) }
        }
        if let Some(p) = play {
            if p.state == State::In && self.joined.is_none() { self.joined = Some(Instant::now()); self.sel = 0 }
            if matches!(self.screen, Screen::Join | Screen::Home) && p.state == State::In { self.show(Screen::Lobby) }
        } else {
            self.joined = None;
            if matches!(self.screen, Screen::Lobby | Screen::Stage | Screen::Load) { self.show(Screen::Home) }
        }
        self.draw(play.as_ref());
        let pick = (self.screen == Screen::Char).then(|| match self.buttons.get(self.sel).map(|b| b.act) { Some(Do::Char(c)) => c, _ => self.look });
        self.show_preview(pick);
    }

    /// The character screen shows the highlighted character, turning, beside the menu.
    unsafe fn show_preview(&mut self, ch: Option<u8>) {
        if self.preview.as_ref().map(|p| p.ch) != ch { if let Some(p) = self.preview.take() { p.destroy() } }
        let (Some(ch), Some((cam, rot))) = (ch, puppet::camera()) else { return };
        let (s, c) = rot[1].to_radians().sin_cos();
        let feet = [cam[0] + c * 400.0 - s * 130.0, cam[1] + s * 400.0 + c * 130.0, cam[2] - 140.0];
        self.spin = (self.spin + 0.6) % 360.0;
        let pose = puppet::Pose { feet, yaw: rot[1] + 180.0 + self.spin, ..Default::default() };
        match &mut self.preview {
            Some(p) => p.update(pose, 1.0),
            None => self.preview = Puppet::new("", pose, ch),
        }
    }

    /// The session ended by itself, for this reason.
    pub fn ended(&mut self, why: String) { let ok = why == crate::play::LEFT; self.note = (why, ok); }

    fn show(&mut self, s: Screen) { self.screen = s; self.sel = 0; self.typed.clear(); self.drawn.clear(); }
    fn open_name(&mut self) { self.show(Screen::Name); self.typed = self.name.clone(); }

    unsafe fn input(&mut self, e: Input, play: &mut Option<Play>) {
        let n = self.buttons.len();
        // Typing puts the highlight back on the confirming row.
        if matches!(e, Input::Char(_) | Input::Erase) && matches!(self.screen, Screen::Name | Screen::Join) { self.sel = 0 }
        match e {
            Input::Up | Input::Down if n > 0 => {
                let step = if e == Input::Up { n - 1 } else { 1 };
                self.sel = (1..=n).map(|k| (self.sel + k * step) % n).find(|i| self.buttons[*i].on).unwrap_or(self.sel);
            }
            Input::Enter => if let Some(b) = self.buttons.get(self.sel).filter(|b| b.on) { let a = b.act; self.act(a, play) },
            Input::Back => {
                let a = match self.screen { Screen::Name | Screen::Join => Do::Home, Screen::Stage | Screen::Load | Screen::Char => Do::Lobby, _ => Do::Close };
                self.act(a, play)
            }
            Input::Erase => { self.typed.pop(); }
            Input::Char(c) => match self.screen {
                Screen::Name if self.typed.chars().count() < 16 => self.typed.push(c),
                Screen::Join if self.typed.len() < 5 && c.is_ascii_alphanumeric() => { self.typed.push(c.to_ascii_uppercase()); self.note.0.clear() }
                _ => {}
            },
            _ => {}
        }
    }

    unsafe fn act(&mut self, a: Do, play: &mut Option<Play>) {
        match a {
            Do::SaveName if !self.typed.trim().is_empty() => {
                self.name = clean_name(&self.typed);
                if let Some(f) = name_file() {
                    if let Err(e) = std::fs::write(f, &self.name) { log(&format!("could not save the name: {e}")) }
                }
                self.show(Screen::Home)
            }
            Do::EditName => self.open_name(),
            Do::Host => { self.note.0.clear(); *play = Some(Play::new(Session::host(&self.name), true, "")); self.show(Screen::Lobby) }
            Do::OpenJoin => { self.note.0.clear(); self.show(Screen::Join) }
            Do::Join if play.is_none() => match normalize(&self.typed).ok_or("Codes are 5 letters or numbers").and_then(|c| Session::join(&c, &self.name)) {
                Ok(s) => { self.note = ("Joining...".into(), true); *play = Some(Play::new(s, false, &self.typed)) }
                Err(e) => self.note = (e.into(), false),
            },
            Do::Close => { self.note.0.clear(); self.show(Screen::Closed) },
            // Backing out of a join that is still connecting cancels it.
            Do::Home => { *play = None; self.note.0.clear(); self.show(if self.name.is_empty() { Screen::Closed } else { Screen::Home }) }
            Do::Leave => { *play = None; self.note = (crate::play::LEFT.into(), true); self.show(Screen::Home) }
            Do::PickStage => { self.show(Screen::Stage); self.sel = play.as_ref().map_or(0, |p| p.settings.stage as usize - 1) }
            Do::PickSave => { self.saves = saves::list(); self.show(Screen::Load) }
            Do::Lobby => self.show(Screen::Lobby),
            Do::PickChar => { self.show(Screen::Char); self.sel = self.look as usize }
            Do::Char(c) => {
                self.look = c;
                if let Some(f) = look_file() { if let Err(e) = std::fs::write(f, c.to_string()) { log(&format!("could not save the character: {e}")) } }
                self.show(Screen::Lobby)
            }
            _ => if let Some(p) = play.as_mut().filter(|p| p.host) {
                let mut s = p.settings;
                match a {
                    // Mid-game these take everyone there at once.
                    Do::Stage(n) => {
                        if p.settings.playing { p.go(n); return self.show(Screen::Closed) }
                        p.choose(None); p.change(crate::play::Settings { stage: n, ..p.settings }); return self.show(Screen::Lobby)
                    }
                    Do::Save(i) => {
                        let Some(s) = self.saves.get(i as usize) else { return self.show(Screen::Lobby) };
                        p.choose(Some(s));
                        if p.settings.playing { p.start(); return self.show(Screen::Closed) }
                        return self.show(Screen::Lobby)
                    }
                    Do::Start => { p.start(); return self.show(Screen::Closed) }
                    _ => {}
                }
                match a {
                    // Never below the number of people already here.
                    Do::Limit => s.limit = if s.limit as usize >= MAX_PLAYERS { (p.roster.len() as u8).max(2) } else { s.limit + 1 },
                    Do::Brother => s.friendly = !s.friendly,
                    Do::Mode if !s.playing => s.versus = !s.versus,
                    Do::Lives if !s.playing => s.lives = s.lives % 9 + 1,
                    Do::Hints => s.hints = !s.hints,
                    _ => {}
                }
                p.change(s);
            }
        }
    }

    /// Rebuilds the screen, but only when what it shows has changed.
    unsafe fn draw(&mut self, play: Option<&Play>) {
        let fresh = self.joined.is_some_and(|t| t.elapsed() < Duration::from_secs(6));
        let now = format!("{:?}{:?}{}{:?}{}{:?}", self.screen, matches!(self.screen, Screen::Stage | Screen::Load | Screen::Char).then_some(self.sel), self.typed, self.note, fresh,
            play.map(|p| (&p.code, &p.roster, p.settings, p.state, p.me))) + &screen_width().to_string() + &self.look.to_string();
        let Some(at) = &self.at else { return };
        if now != self.drawn {
            self.drawn = now;
            at.canvas.clear();
            self.buttons.clear();
            at.main.call("SetVisibility", &[("Invisibility", &[if self.screen == Screen::Closed { 4 } else { 1 }])]);
            if self.screen != Screen::Closed { self.build(play, fresh); }
            self.sel = self.sel.min(self.buttons.len().saturating_sub(1));
            if !self.buttons.get(self.sel).is_none_or(|b| b.on) { self.sel = self.buttons.iter().position(|b| b.on).unwrap_or(0) }
        }
        let Some(at) = &self.at else { return };
        for (i, b) in self.buttons.iter().enumerate() { if let Some(w) = b.w { at.look.style(w, i == self.sel) } }
    }

    unsafe fn build(&mut self, play: Option<&Play>, fresh: bool) -> Option<()> {
        let at = self.at.as_ref()?;
        let c = &at.canvas;
        // The game's own submenu frame: a slanted dark panel with a white title bar across it.
        let frame = |y: f32, h: f32, title: &str| {
            c.picture([250.0, y - 70.0, 1290.0, h + 70.0], "/Game/UMG/Images/Back1.Back1", at.panel);
            c.picture([0.0, y, 1504.0, 104.0], "/Game/UMG/Images/BackText_1.BackText_1", WHITE);
            c.text(300.0, y + 12.0, title, TEXT, BLACK, 1100.0);
        };
        let (mut buttons, mut list) = (vec![], vec![]);
        let mut rows = |y: f32, list: &[(String, Do, bool)]| for (i, (s, act, on)) in list.iter().enumerate() {
            if let Some(w) = c.button([548.0, y + i as f32 * ROW, 860.0, 84.0], s, TEXT, *on) { buttons.push(Button { w: Some(w), act: *act, on: *on }) }
        };
        // Typed text sits in the game's black highlight bar.
        let field = |y: f32, s: &str, size: i32| if let Some(w) = c.button([548.0, y, 860.0, 130.0], s, size, true) { at.look.style(w, true) };
        let b = |s: &str, a: Do| (s.to_string(), a, true);
        let note = |y: f32| if !self.note.0.is_empty() {
            c.text(618.0, y, &self.note.0.to_uppercase(), SMALL, if self.note.1 { WHITE } else { RED }, 780.0);
        };
        const TOP: f32 = 1340.0;
        match self.screen {
            Screen::Closed => {}
            Screen::Name => {
                frame(TOP, 680.0, "CHOOSE YOUR NAME");
                c.text(618.0, TOP + 150.0, "OTHER PLAYERS SEE THIS NAME", SMALL, WHITE, 780.0);
                field(TOP + 225.0, &format!("{}_", self.typed), TEXT);
                rows(TOP + 400.0, &[("CONFIRM".into(), Do::SaveName, !self.typed.trim().is_empty()), b("BACK", Do::Home)]);
            }
            Screen::Home => {
                frame(TOP, 760.0, "MULTIPLAYER");
                rows(TOP + 150.0, &[b("HOST LOBBY", Do::Host), b("JOIN LOBBY", Do::OpenJoin), b(&format!("NAME: {}", self.name), Do::EditName), b("BACK", Do::Close)]);
                note(TOP + 640.0);
            }
            Screen::Join => {
                frame(TOP, 780.0, "JOIN LOBBY");
                c.text(618.0, TOP + 150.0, "TYPE THE 5-CHARACTER CODE", SMALL, WHITE, 780.0);
                let code: Vec<String> = (0..5).map(|i| self.typed.get(i..=i).unwrap_or("_").into()).collect();
                field(TOP + 225.0, &code.join(" "), 70);
                let busy = play.is_some();
                rows(TOP + 400.0, &[("JOIN".into(), Do::Join, self.typed.len() == 5 && !busy), b(if busy { "CANCEL" } else { "BACK" }, Do::Home)]);
                note(TOP + 660.0);
            }
            Screen::Stage => {
                frame(TOP, 800.0, "SELECT STAGE");
                let list: Vec<_> = (1..=5).map(|n| b(&format!("STAGE {n}"), Do::Stage(n))).collect();
                rows(TOP + 150.0, &list);
                c.picture([right(), 660.0, 1852.0, 1174.0], &picture(self.sel as u8 + 1), WHITE);
            }
            Screen::Char => {
                frame(TOP, 120.0 * CHOOSABLE as f32 + 400.0, "CHARACTER");
                c.text(618.0, TOP + 150.0, "HOW YOU LOOK IN THE GAME", SMALL, WHITE, 780.0);
                let list: Vec<_> = (0..CHOOSABLE).map(|i| {
                    let n = CHARS[i as usize].name;
                    b(&if i == self.look { format!("{n} (NOW)") } else { n.into() }, Do::Char(i))
                }).collect();
                rows(TOP + 230.0, &list);
            }
            Screen::Load => {
                const SHOWN: usize = 8;
                frame(560.0, 1200.0, "LOAD SAVE");
                if self.saves.is_empty() {
                    c.text(618.0, 710.0, "NO MULTIPLAYER SAVES YET", SMALL, WHITE, 780.0);
                    rows(800.0, &[b("BACK", Do::Lobby)]);
                } else {
                    // Scrolls to keep the highlight in view.
                    let first = (self.sel + 1).saturating_sub(SHOWN);
                    for (i, s) in self.saves.iter().enumerate() {
                        let w = if (first..first + SHOWN).contains(&i) {
                            c.button([548.0, 710.0 + (i - first) as f32 * ROW, 860.0, 84.0], &s.when.to_uppercase(), TEXT, true)
                        } else { None };
                        list.push(Button { w, act: Do::Save(i as u16), on: true });
                    }
                    let s = self.saves.get(self.sel)?;
                    let x = right();
                    c.picture([x + 126.0, 400.0, 1600.0, 1014.0], &picture(s.stage), WHITE);
                    c.picture([x, 1450.0, 1852.0, 800.0], "/Game/UMG/Images/Back2.Back2", [1.0, 1.0, 1.0, 0.85]);
                    c.text(x + 150.0, 1540.0, &format!("STAGE {}", s.stage), TEXT, WHITE, 650.0);
                    c.text(x + 150.0, 1672.0, if s.auto { "AUTOMATIC SAVE" } else { "MANUAL SAVE" }, SMALL, WHITE, 650.0);
                    c.text(x + 1000.0, 1540.0, "PLAYERS", TEXT, WHITE, 650.0);
                    for (i, n) in s.players.iter().take(4).enumerate() { c.text(x + 1000.0, 1670.0 + i as f32 * ROW, n, TEXT, WHITE, 650.0); }
                }
            }
            Screen::Lobby => {
                let p = play?;
                let s = p.settings;
                frame(560.0, if p.host { 1540.0 } else { 800.0 }, if p.host { "YOUR LOBBY" } else { "LOBBY" });
                c.text(618.0, 700.0, "LOBBY CODE", SMALL, WHITE, 780.0);
                c.text(618.0, 745.0, if p.code.is_empty() { "....." } else { &p.code }, 100, WHITE, 780.0);
                let (status, color) = match p.state {
                    State::Connecting => ("OPENING LOBBY...", WHITE),
                    State::Lost => ("CONNECTION LOST, RECONNECTING...", RED),
                    State::In if p.host => ("SHARE THIS CODE WITH FRIENDS", WHITE),
                    State::In if fresh => ("JOINED SUCCESSFULLY!", GREEN),
                    State::In if !s.playing && s.result == Outcome::Brother => ("THE BROTHER WON THE ROUND!", GREEN),
                    State::In if !s.playing && s.result == Outcome::Sisters => ("THE SISTERS WON THE ROUND!", GREEN),
                    State::In if s.playing => ("THE GAME HAS STARTED", WHITE),
                    State::In => ("WAITING FOR THE HOST TO START", WHITE),
                };
                c.text(618.0, 925.0, status, SMALL, color, 780.0);
                let save = s.save.map_or("NEW GAME".into(), |l| short_date(String::from_utf8_lossy(&l).trim()));
                let brother = if s.friendly { "FRIENDLY" } else { "NORMAL" };
                let mode = if s.versus { "BROTHER VS SISTER" } else { "CO-OP" };
                let look = format!("CHARACTER: {}", CHARS[self.look as usize].name);
                if p.host {
                    let enough = !s.versus || p.roster.iter().filter(|m| m.connected).count() >= 2;
                    rows(1030.0, &[
                        ("START GAME".into(), Do::Start, p.state == State::In && !s.playing && enough), b("SELECT STAGE", Do::PickStage), b("LOAD SAVE", Do::PickSave),
                        b(&look, Do::PickChar),
                        (format!("MODE: {mode}"), Do::Mode, !s.playing),
                        if s.versus { (format!("SISTER LIVES: {}", s.lives), Do::Lives, !s.playing) } else { b(&format!("BROTHER: {brother}"), Do::Brother) },
                        b(&format!("HINTS: {}", if s.hints { "ON" } else { "OFF" }), Do::Hints),
                        b(&format!("MAX PLAYERS: {}", s.limit), Do::Limit), b("LEAVE LOBBY", Do::Leave),
                    ]);
                } else { rows(1030.0, &[b(&look, Do::PickChar), b("LEAVE LOBBY", Do::Leave)]) }

                let x = right();
                c.picture([x + 126.0, 400.0, 1600.0, 1014.0], &picture(s.stage), WHITE);
                // Darker than the menu panel: it lies over the brightest part of the room.
                c.picture([x, 1450.0, 1852.0, 800.0], "/Game/UMG/Images/Back2.Back2", [1.0, 1.0, 1.0, 0.85]);
                c.text(x + 150.0, 1540.0, &format!("PLAYERS {}/{}", p.roster.len(), s.limit), TEXT, WHITE, 800.0);
                for i in 0..s.limit as usize {
                    let y = 1670.0 + i as f32 * ROW;
                    let Some(m) = p.roster.get(i) else { c.text(x + 150.0, y, "EMPTY", TEXT, GREY, 800.0); continue };
                    let left = s.left.get(m.slot as usize).copied().unwrap_or(0);
                    let role = (s.versus && s.playing).then(|| if m.slot == s.hunter { "BROTHER".to_string() } else if left == 0 { "OUT".into() } else { format!("{left} LIVES") });
                    let tag = if !m.connected { "LOST".into() } else if let Some(r) = role { r } else if m.slot == 0 { "HOST".into() } else if m.slot == p.me { "YOU".into() } else { String::new() };
                    let tag = tag.as_str();
                    c.text(x + 150.0, y, &m.name, TEXT, if m.connected { WHITE } else { GREY }, 480.0);
                    if !tag.is_empty() { c.text(x + 660.0, y + 12.0, tag, SMALL, WHITE, 180.0); }
                }
                c.text(x + 1000.0, 1540.0, "SETTINGS", TEXT, WHITE, 650.0);
                let last = if s.versus { ("LIVES", s.lives.to_string()) } else { ("BROTHER", brother.into()) };
                let mode = if s.versus { "VERSUS" } else { "CO-OP" };
                for (i, (k, v)) in [("SAVE", save), ("STAGE", s.stage.to_string()), ("MODE", mode.into()), last, ("HINTS", if s.hints { "ON" } else { "OFF" }.into())].iter().enumerate() {
                    let y = 1670.0 + i as f32 * ROW;
                    c.text(x + 1000.0, y + 12.0, k, SMALL, WHITE, 380.0);
                    c.text(x + 1420.0, y, v, TEXT, WHITE, 320.0);
                }
            }
        }
        self.buttons = if list.is_empty() { buttons } else { list };
        Some(())
    }
}

/// Left edge of the right-hand column: where the game puts it at 16:9, closer in on narrower screens.
unsafe fn right() -> f32 { (screen_width() - 1852.0 - 120.0).min(2500.0) }

fn picture(stage: u8) -> String { format!("/Game/UMG/Images/ScreenSets/Set{stage}.Set{stage}") }

/// "Dec 20, 2026 00:18:35" as "DEC 20 00:18", to fit beside the other settings. Other formats stay whole.
fn short_date(s: &str) -> String {
    match s.split_whitespace().collect::<Vec<_>>()[..] {
        [month, day, _, time] => format!("{month} {} {}", day.trim_end_matches(','), time.rsplit_once(':').map_or(time, |t| t.0)),
        _ => s.to_string(),
    }.to_uppercase()
}

unsafe fn on_screen(w: Obj) -> bool { w.call("IsInViewport", &[]).and_then(|mut r| r.out::<u8>("ReturnValue")) == Some(1) }

/// Finds the menu on screen, if any, and adds our entry above SETTINGS.
/// Says which step failed, since a missing menu entry is otherwise silent.
fn step<T>(v: Option<T>, line: u32) -> Option<T> { if v.is_none() { log(&format!("menu: step at line {line} failed")) } v }

unsafe fn attach() -> Option<Attached> {
    // By name: the game can have the same menu class loaded twice, and either copy may be the one shown.
    let classes: Vec<u64> = ["/Game/UMG/Start/BPW_HS_StartGame.BPW_HS_StartGame_C", "/Game/UMG/Menus/BPW_HS_MenuPause.BPW_HS_MenuPause_C"]
        .iter().filter_map(|p| ue::find(p)).map(|c| c.name_id()).collect();
    let menu = ue::objects().find(|o| classes.contains(&o.class().name_id()) && !o.name().starts_with("Default__") && o.name() != "WidgetArchetype" && on_screen(*o))?;
    let child = |n| menu.get::<usize>(n).filter(|o| *o != 0).map(Obj);
    let look = step(Look::of(menu), line!())?;
    let (list, settings, main) = (step(child("StartMenu"), line!())?, step(child("BT_Settings"), line!())?, step(child("ScreenMenuPause"), line!())?);
    let canvas = step(Canvas::new(look, Obj(main.call("GetParent", &[])?.out("ReturnValue")?)), line!())?;

    let kids = |p: Obj| (0..p.call("GetChildrenCount", &[]).and_then(|mut r| r.out::<i32>("ReturnValue")).unwrap_or(0))
        .filter_map(move |i| p.call("GetChildAt", &[("Index", raw(&i))])?.out::<usize>("ReturnValue")).map(Obj).collect::<Vec<_>>();
    let all = kids(list);
    let panel = kids(main).into_iter().filter_map(|w| w.get::<[u8; 0x88]>("Brush")).find_map(|b| {
        let art = usize::from_le_bytes(b[0x48..0x50].try_into().unwrap());
        (art != 0 && Obj(art).name() == "Back1").then(|| std::array::from_fn(|i| f32::from_le_bytes(b[0x20 + i * 4..0x24 + i * 4].try_into().unwrap())))
    }).unwrap_or(WHITE);
    log(&format!("menu panel colour {panel:?}"));
    let from = all.iter().position(|w| *w == settings)?;
    let entry = look.make("/Script/UMG.Button")?;
    let text = look.text("MULTIPLAYER", TEXT, WHITE)?;
    let inner: usize = entry.call("AddChild", &[("Content", raw(&text.0))])?.out("ReturnValue")?;
    // Same text placement as the SETTINGS row.
    let first = kids(settings).first().and_then(|t| t.get::<usize>("Slot")).filter(|s| *s != 0).map(Obj)?;
    copy_slot(first, Obj(inner));
    entry.call("SetVisibility", &[("InVisibility", &[3])]);
    entry.call("SetStyle", &[("InStyle", &settings.get::<[u8; 0x278]>("WidgetStyle")?)]);
    let gap = look.make("/Script/UMG.Spacer")?;

    // Rows can only be added at the end, so take SETTINGS and everything after it out and put them back.
    let layout = |w: Obj| w.get::<usize>("Slot").filter(|s| *s != 0).map(|s| slot_values(Obj(s)));
    let tail: Vec<_> = all[from..].iter().map(|w| (*w, layout(*w))).collect();
    let spacer = tail.iter().find(|(w, _)| w.is_a("Spacer"))?;
    gap.call("SetSize", &[("InSize", &spacer.0.get::<[u8; 8]>("Size")?)]);
    let mine = [(entry, layout(settings)), (gap, spacer.1)];
    for (w, _) in &tail { list.call("RemoveChild", &[("Content", raw(&w.0))]); }
    for (w, l) in mine.iter().chain(&tail) {
        let s: usize = list.call("AddChild", &[("Content", raw(&w.0))])?.out("ReturnValue")?;
        if let (Some(l), true) = (l, s != 0) { apply_slot(Obj(s), l) }
    }
    ue::array_insert_before(menu, "ButtonsMenuPause", settings, entry);
    log("menu entry added");
    let start = menu.class().name_id() == classes.first().copied().unwrap_or(0);
    let all = entries(menu);
    Some(Attached { menu: ue::Handle::new(menu)?, main, entry, entries: all.clone(), look, canvas, panel, start, all, rows: None })
}

unsafe fn entries(menu: Obj) -> Vec<usize> { ue::array(menu, "ButtonsMenuPause") }

/// During a session the game's own rows that would load or change the stage for one player only are hidden.
/// The host keeps the stage rows in the pause menu, as everyone follows the host; in Brother vs Sister
/// finishing the stage must mean winning, so they go too. `key` is (host, versus) in a session.
unsafe fn rows(a: &mut Attached, key: Option<(bool, bool)>) {
    let mut hide: Vec<&'static str> = vec![];
    if key.is_some() { hide.push("BT_Load") }
    if key.is_some() && a.start { hide.push("BT_Continue") }
    if key.is_some_and(|(host, versus)| a.start || !host || versus) { hide.extend(STAGE_ROWS) }
    let mut gone = vec![];
    for n in ["BT_Load", "BT_Continue", "BT_Restart"].into_iter().chain(STAGE_ROWS) {
        let Some(w) = a.menu.obj.get::<usize>(n).filter(|w| *w != 0).map(Obj) else { continue };
        let hidden = hide.contains(&n);
        // Collapsed or visible.
        w.call("SetVisibility", &[("InVisibility", &[if hidden { 1 } else { 0 }])]);
        // Each row has a gap after it, which must go with it.
        if let Some(list) = w.call("GetParent", &[]).and_then(|mut r| r.out::<usize>("ReturnValue")).filter(|p| *p != 0).map(Obj) {
            let i: i32 = list.call("GetChildIndex", &[("Content", raw(&w.0))]).and_then(|mut r| r.out("ReturnValue")).unwrap_or(-1);
            let next = list.call("GetChildAt", &[("Index", raw(&(i + 1)))]).and_then(|mut r| r.out::<usize>("ReturnValue")).filter(|g| i >= 0 && *g != 0).map(Obj);
            if let Some(g) = next.filter(|g| g.is_a("Spacer")) { g.call("SetVisibility", &[("InVisibility", &[if hidden { 1 } else { 4 }])]); }
        }
        if hidden { gone.push(w.0) }
    }
    let keep: Vec<usize> = a.all.iter().copied().filter(|w| !gone.contains(w)).collect();
    if ue::array_set(a.menu.obj, "ButtonsMenuPause", &keep).is_some() { a.entries = keep }
}

type SlotValues = ([f32; 4], [u8; 8], u8, u8);
unsafe fn slot_values(s: Obj) -> SlotValues {
    (s.get("Padding").unwrap_or_default(), s.get("Size").unwrap_or_default(), s.get("HorizontalAlignment").unwrap_or(0), s.get("VerticalAlignment").unwrap_or(0))
}
unsafe fn apply_slot(s: Obj, v: &SlotValues) {
    s.call("SetPadding", &[("InPadding", raw(&v.0))]);
    s.call("SetSize", &[("InSize", &v.1)]);
    s.call("SetHorizontalAlignment", &[("InHorizontalAlignment", &[v.2])]);
    s.call("SetVerticalAlignment", &[("InVerticalAlignment", &[v.3])]);
}
unsafe fn copy_slot(from: Obj, to: Obj) {
    if to.0 == 0 { return }
    to.call("SetPadding", &[("InPadding", raw(&from.get::<[f32; 4]>("Padding").unwrap_or_default()))]);
    to.call("SetHorizontalAlignment", &[("InHorizontalAlignment", &[from.get("HorizontalAlignment").unwrap_or(0)])]);
    to.call("SetVerticalAlignment", &[("InVerticalAlignment", &[from.get("VerticalAlignment").unwrap_or(0)])]);
}


#[cfg(test)]
mod tests {
    #[test]
    fn dates_fit() {
        assert_eq!(super::short_date("Dec 20, 2026 00:18:35"), "DEC 20 00:18");
        assert_eq!(super::short_date("20.12.2026 00:18"), "20.12.2026 00:18");
    }
}
