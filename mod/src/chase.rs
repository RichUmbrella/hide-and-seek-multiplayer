//! CHASE MUSIC in the game's own Settings > GAME: how loud the music is while the brother chases you.
//! The row is another of the game's slider rows; Left and Right on it change the value, which is kept in a file.
use crate::{log, ue::{self, raw, Obj}, ui};
use std::{path::PathBuf, time::{Duration, Instant}};

const CUE: &str = "/Game/Sounds/Music/HS/ChaseThemeHS_Cue.ChaseThemeHS_Cue";

fn file() -> Option<PathBuf> { Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("HelloNeighbor/hns-mp-chase-music.txt")) }

/// Our row: the row itself, its button (which the game highlights), slider, value text and label.
struct Row { row: ue::Handle, btn: Obj, slider: Obj, value: Obj, name: Obj, menu: usize,
    /// The slider position we last set, so a different one means the mouse moved it.
    set: Option<f32> }

pub struct Chase { row: Option<Row>, tried: usize,
    /// Percent of the game's own volume, in steps of 10.
    pub volume: u8,
    /// The music as loaded, and its own volume before ours.
    cue: (usize, f32), applied: Option<Instant> }

impl Chase {
    pub fn new() -> Self {
        let volume = file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| s.trim().parse::<u8>().ok()).map_or(100, |v| v.min(100) / 10 * 10);
        Chase { row: None, tried: 0, volume, cue: (0, 1.0), applied: None }
    }

    /// `menu`: the game's pause or start menu while it is attached to.
    pub unsafe fn tick(&mut self, menu: Option<Obj>) {
        if self.applied.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) { self.apply() }
        if self.row.as_ref().is_some_and(|r| !r.row.alive() || Some(r.menu) != menu.map(|m| m.0)) { self.row = None }
        let Some(menu) = menu else { ui::slide(false); return };
        if self.row.is_none() && self.tried != menu.0 { self.tried = menu.0; self.row = make(menu); if self.row.is_some() { log("chase music row added") } }
        let Some((btn, slider, row)) = self.row.as_ref().map(|r| (r.btn, r.slider, r.row.obj)) else { ui::slide(false); return };
        // In the game's list for Up and Down, at the end.
        let list = ue::array(menu, "ButtonsSubMenuNeighbor");
        if !list.contains(&btn.0) { ue::array_set(menu, "ButtonsSubMenuNeighbor", &[list.as_slice(), &[btn.0]].concat()); }
        let at = ue::array(menu, "ButtonsSubMenuNeighbor").iter().position(|b| *b == btn.0);
        let open = |n: &'static str| menu.get::<usize>(n).filter(|w| *w != 0).is_some_and(|w| Obj(w).call("IsVisible", &[]).and_then(|mut x| x.out::<u8>("ReturnValue")) == Some(1));
        let on = at.is_some() && menu.get::<i32>("SelectorSubMenuNeighbor").map(|i| i as usize) == at && open("ScreenSettings") && shown(row);
        ui::slide(on);
        let mut v = self.volume as i32 + ui::take_slide() * 10;
        // Dragged with the mouse.
        let set = self.row.as_ref().and_then(|r| r.set);
        let s: Option<f32> = slider.call("GetValue", &[]).and_then(|mut x| x.out("ReturnValue"));
        if let (Some(s), Some(set)) = (s, set) { if (s - set).abs() > 0.04 { v = (s * 10.0).round() as i32 * 10 } }
        let v = v.clamp(0, 100) as u8;
        if v != self.volume {
            self.volume = v;
            if let Some(f) = file() { if let Err(e) = std::fs::write(f, v.to_string()) { log(&format!("could not save the chase music volume: {e}")) } }
            self.apply();
        }
        let v = self.volume as f32 / 100.0;
        if let Some(r) = &mut self.row { r.set = Some(v); r.slider.call("SetValue", &[("InValue", raw(&v))]); }
        if let Some(r) = &self.row { self.show(r) }
        // The game's box above the rows describes the highlighted one.
        if on { if let Some(d) = menu.get::<usize>("BPT_BrotherDesc").filter(|d| *d != 0) { set_text(Obj(d), "HOW LOUD THE MUSIC IS WHILE THE BROTHER IS CHASING YOU. 0% TURNS IT OFF.") } }
    }

    unsafe fn show(&self, r: &Row) {
        set_text(r.value, &format!("{}%", self.volume));
        // The game names its rows from its own word list, which has no word for ours, so the label is set again.
        set_text(r.name, "CHASE MUSIC");
    }

    unsafe fn apply(&mut self) {
        self.applied = Some(Instant::now());
        let Some(cue) = ue::load("/Script/Engine.SoundCue", CUE) else { return };
        if self.cue.0 != cue.0 { self.cue = (cue.0, cue.get::<f32>("VolumeMultiplier").unwrap_or(1.0)) }
        cue.set("VolumeMultiplier", self.cue.1 * self.volume as f32 / 100.0);
    }
}

/// Whether a widget and every widget around it are visible.
unsafe fn shown(w: Obj) -> bool {
    let mut w = Some(w);
    while let Some(x) = w {
        if x.call("IsVisible", &[]).and_then(|mut r| r.out::<u8>("ReturnValue")) != Some(1) { return false }
        // A switcher shows only one of its children.
        let p = x.call("GetParent", &[]).and_then(|mut r| r.out::<usize>("ReturnValue")).filter(|p| *p != 0).map(Obj);
        if let Some(s) = p.filter(|p| p.is_a("WidgetSwitcher")) {
            if s.call("GetActiveWidget", &[]).and_then(|mut r| r.out::<usize>("ReturnValue")) != Some(x.0) { return false }
        }
        w = p;
    }
    true
}

unsafe fn set_text(t: Obj, s: &str) {
    let now = t.call("GetText", &[]).and_then(|mut r| r.out::<ue::Text>("ReturnValue")).map(|x| ue::text_to_string(x));
    if now.as_deref() != Some(s) { if let Some(x) = ue::text(s) { t.call("SetText", &[("InText", &x)]); } }
}

/// A new slider row under the game's HINTS row, made from the same widget.
unsafe fn make(menu: Obj) -> Option<Row> {
    let hints = menu.get::<usize>("BPW_HintsActive").filter(|w| *w != 0).map(Obj).filter(|w| w.class().name() == "BPW_BtnSlider_C")?;
    let parent = hints.call("GetParent", &[])?.out::<usize>("ReturnValue").filter(|p| *p != 0).map(Obj)?;
    let world = ue::world()?;
    let pc: usize = ue::find("/Script/Engine.Default__GameplayStatics")?.call("GetPlayerController", &[("WorldContextObject", raw(&world.0)), ("PlayerIndex", raw(&0i32))])?.out("ReturnValue")?;
    let row: usize = ue::find("/Script/UMG.Default__WidgetBlueprintLibrary")?
        .call("Create", &[("WorldContextObject", raw(&world.0)), ("WidgetType", raw(&hints.class().0)), ("OwningPlayer", raw(&pc))])?.out("ReturnValue")?;
    if row == 0 { return None }
    let row = Obj(row);
    let slot: usize = parent.call("AddChildToVerticalBox", &[("Content", raw(&row.0))])?.out("ReturnValue")?;
    let from = hints.get::<usize>("Slot").filter(|s| *s != 0).map(Obj)?;
    if slot != 0 { Obj(slot).call("SetPadding", &[("InPadding", raw(&from.get::<[f32; 4]>("Padding").unwrap_or_default()))]); }
    let part = |n: &'static str| row.get::<usize>(n).filter(|w| *w != 0).map(Obj);
    let (btn, slider, value, name) = (part("Btn")?, part("Slider")?, part("SliderValue")?, part("Name")?);
    if let Some(s) = Obj(hints.get::<usize>("Btn")?).get::<[u8; 0x278]>("WidgetStyle") { btn.call("SetStyle", &[("InStyle", &s)]); }
    Some(Row { row: ue::Handle::new(row)?, btn, slider, value, name, menu: menu.0, set: None })
}
