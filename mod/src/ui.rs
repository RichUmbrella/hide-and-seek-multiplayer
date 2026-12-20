//! Builds screens from the game's own widgets and reads the keyboard for them.
use crate::{log, ue::{self, raw, Obj}};
use std::{cell::{Cell, RefCell}, sync::atomic::{AtomicUsize, Ordering::Relaxed}};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input { Up, Down, Enter, Back, Erase, Char(char) }

/// Who gets key presses: the game, our screen, or the game except Enter (our entry is selected in its menu).
#[derive(Clone, Copy, PartialEq)]
pub enum Keys { Game, Ours, EnterOnly }

thread_local! {
    static QUEUE: RefCell<Vec<Input>> = const { RefCell::new(Vec::new()) };
    static KEYS: Cell<Keys> = const { Cell::new(Keys::Game) };
}
static OLD_PROC: AtomicUsize = AtomicUsize::new(0);

#[link(name = "user32")]
extern "system" {
    fn FindWindowExW(parent: usize, after: usize, class: *const u16, title: *const u16) -> usize;
    fn GetWindowThreadProcessId(w: usize, pid: *mut u32) -> u32;
    fn SetWindowLongPtrW(w: usize, index: i32, v: usize) -> usize;
    fn CallWindowProcW(f: usize, w: usize, msg: u32, wp: usize, lp: isize) -> isize;
}

/// This game's own window.
pub unsafe fn window() -> Option<usize> {
    let class = crate::wide("UnrealWindow");
    let mut w = 0;
    loop {
        w = FindWindowExW(0, w, class.as_ptr(), std::ptr::null());
        if w == 0 { return None }
        let mut pid = 0;
        GetWindowThreadProcessId(w, &mut pid);
        if pid == std::process::id() { return Some(w) }
    }
}

unsafe extern "system" fn window_proc(w: usize, msg: u32, wp: usize, lp: isize) -> isize {
    let push = |i| QUEUE.with_borrow_mut(|q| q.push(i));
    let keys = KEYS.get();
    let ours = match (msg, wp) {
        (0x100, 0x0D) if keys != Keys::Game => { push(Input::Enter); true }
        (0x101 | 0x102, 0x0D) if keys != Keys::Game => true,
        (0x100, k) if keys == Keys::Ours => {
            match k { 0x26 => push(Input::Up), 0x28 => push(Input::Down), 0x1B => push(Input::Back), _ => {} }
            true
        }
        (0x101, _) if keys == Keys::Ours => true,
        (0x102, 8) if keys == Keys::Ours => { push(Input::Erase); true }
        (0x102, c) if keys == Keys::Ours => {
            if let Some(c) = char::from_u32(c as u32).filter(|c| !c.is_control()) { push(Input::Char(c)) }
            true
        }
        _ => false,
    };
    if ours { 0 } else { CallWindowProcW(OLD_PROC.load(Relaxed), w, msg, wp, lp) }
}

/// Sets who gets keys from now on. The window is hooked on first use.
pub unsafe fn route(keys: Keys) {
    if OLD_PROC.load(Relaxed) == 0 {
        let Some(w) = window() else { return };
        // Same thread as the message loop, so no message can arrive before OLD_PROC is stored.
        OLD_PROC.store(SetWindowLongPtrW(w, -4, window_proc as *const () as usize), Relaxed);
    }
    KEYS.set(keys);
}
pub fn hooked() -> bool { OLD_PROC.load(Relaxed) != 0 }
pub fn take_input() -> Vec<Input> { QUEUE.take() }

pub const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
pub const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
pub const GREY: [f32; 4] = [1.0, 1.0, 1.0, 0.35];
pub const GREEN: [f32; 4] = [0.35, 1.0, 0.3, 1.0];
pub const RED: [f32; 4] = [1.0, 0.25, 0.15, 1.0];

type Style = [u8; 0x278];
type Font = [u8; 0x50];

/// Parts copied from the live menu so our screens match it. Only valid while that menu exists.
#[derive(Clone, Copy)]
pub struct Look { tree: Obj, pub font: Font, size_at: usize, selected: Style, normal: Style }

impl Look {
    pub unsafe fn of(menu: Obj) -> Option<Look> {
        let child = |n| menu.get::<usize>(n).filter(|o| *o != 0).map(Obj);
        let plain: Style = child("BT_Settings")?.get("WidgetStyle")?;
        let size_at = ue::find("/Script/SlateCore.SlateFontInfo")?.field("Size")?;
        Some(Look {
            tree: child("WidgetTree")?, font: child("TB_Settings")?.get("Font")?, size_at,
            selected: menu.get("SelectStyleShort").unwrap_or(plain), normal: menu.get("UnSelectStyleShort").unwrap_or(plain),
        })
    }
    pub unsafe fn make(&self, class: &str) -> Option<Obj> {
        let o: usize = ue::find("/Script/Engine.Default__GameplayStatics")?
            .call("SpawnObject", &[("ObjectClass", raw(&ue::find(class)?.0)), ("Outer", raw(&self.tree.0))])?.out("ReturnValue")?;
        (o != 0).then_some(Obj(o))
    }
    unsafe fn size(&self, t: Obj, size: i32) {
        let mut font = self.font;
        font[self.size_at..self.size_at + 4].copy_from_slice(&size.to_le_bytes());
        t.call("SetFont", &[("InFontInfo", &font)]);
    }
    /// Shrinks a text already on screen until it is at most `width` wide.
    unsafe fn fit(&self, t: Obj, size: i32, width: f32) {
        t.call("ForceLayoutPrepass", &[]);
        let w = t.call("GetDesiredSize", &[]).and_then(|mut r| r.out::<[f32; 2]>("ReturnValue")).map_or(0.0, |s| s[0]);
        if w > width { self.size(t, (size as f32 * width / w) as i32) }
    }
    /// A text widget in the menu's font.
    pub unsafe fn text(&self, s: &str, size: i32, color: [f32; 4]) -> Option<Obj> {
        let t = self.make("/Script/UMG.TextBlock")?;
        self.size(t, size);
        tint(t, "InColorAndOpacity", color);
        t.call("SetText", &[("InText", &ue::text(s)?)]);
        Some(t)
    }
    pub unsafe fn style(&self, button: Obj, selected: bool) {
        button.call("SetStyle", &[("InStyle", if selected { &self.selected } else { &self.normal })]);
    }
}

unsafe fn tint(t: Obj, param: &'static str, color: [f32; 4]) {
    let mut c = [0u8; 0x28]; // FSlateColor: the colour, then a rule where 0 means "use this colour"
    c[..16].copy_from_slice(raw(&color));
    t.call("SetColorAndOpacity", &[(param, &c)]);
}

/// A full-screen layer over the menu, in the menu's own units: 2880 high, 5120 wide at 16:9.
pub struct Canvas { pub panel: Obj, look: Look }

impl Canvas {
    pub unsafe fn new(look: Look, base: Obj) -> Option<Canvas> {
        let panel = look.make("/Script/UMG.CanvasPanel")?;
        let slot: usize = base.call("AddChildToCanvas", &[("Content", raw(&panel.0))])?.out("ReturnValue")?;
        if slot == 0 { log("no canvas slot"); return None }
        Obj(slot).call("SetAnchors", &[("InAnchors", raw(&[0f32, 0.0, 1.0, 1.0]))]);
        Obj(slot).call("SetOffsets", &[("InOffset", raw(&[0f32; 4]))]);
        Obj(slot).call("SetZOrder", &[("InZOrder", raw(&50i32))]);
        // The game's menu has no mouse cursor, so a stray click must not take keyboard focus.
        panel.call("SetVisibility", &[("InVisibility", &[3])]);
        Some(Canvas { panel, look })
    }
    pub unsafe fn clear(&self) { self.panel.call("ClearChildren", &[]); }
    unsafe fn add(&self, w: Obj, x: f32, y: f32, size: Option<[f32; 2]>) -> Option<()> {
        let s: usize = self.panel.call("AddChildToCanvas", &[("Content", raw(&w.0))])?.out("ReturnValue")?;
        if s == 0 { return None }
        Obj(s).call("SetPosition", &[("InPosition", raw(&[x, y]))]);
        match size {
            Some(z) => Obj(s).call("SetSize", &[("InSize", raw(&z))]),
            None => Obj(s).call("SetAutoSize", &[("InbAutoSize", &[1])]),
        };
        Some(())
    }
    pub unsafe fn picture(&self, at: [f32; 4], texture: &str, tint: [f32; 4]) -> Option<()> {
        let i = self.look.make("/Script/UMG.Image")?;
        i.call("SetBrushFromTexture", &[("Texture", raw(&ue::load("/Script/Engine.Texture2D", texture)?.0)), ("bMatchSize", &[0])]);
        i.call("SetColorAndOpacity", &[("InColorAndOpacity", raw(&tint))]);
        self.add(i, at[0], at[1], Some([at[2], at[3]]))
    }
    pub unsafe fn text(&self, x: f32, y: f32, s: &str, size: i32, color: [f32; 4], width: f32) -> Option<()> {
        let t = self.look.text(s, size, color)?;
        self.add(t, x, y, None)?;
        self.look.fit(t, size, width);
        Some(())
    }
    /// A menu row. Same height and text inset as the game's own rows.
    pub unsafe fn button(&self, at: [f32; 4], s: &str, size: i32, enabled: bool) -> Option<Obj> {
        let b = self.look.make("/Script/UMG.Button")?;
        let t = self.look.text(s, size, if enabled { WHITE } else { GREY })?;
        let slot: usize = b.call("AddChild", &[("Content", raw(&t.0))])?.out("ReturnValue")?;
        if slot != 0 {
            Obj(slot).call("SetHorizontalAlignment", &[("InHorizontalAlignment", &[1])]); // left
            Obj(slot).call("SetVerticalAlignment", &[("InVerticalAlignment", &[2])]); // centre
            Obj(slot).call("SetPadding", &[("InPadding", raw(&[70f32, 0.0, 0.0, 0.0]))]);
        }
        self.look.style(b, false);
        self.add(b, at[0], at[1], Some([at[2], at[3]]))?;
        self.look.fit(t, size, at[2] - 130.0);
        Some(b)
    }
}

/// Width of the screen in menu units.
pub unsafe fn screen_width() -> f32 {
    let size = || ue::find("/Script/UMG.Default__WidgetLayoutLibrary")?
        .call("GetViewportSize", &[("WorldContextObject", raw(&ue::world()?.0))])?.out::<[f32; 2]>("ReturnValue");
    size().filter(|s| s[1] > 0.0).map_or(5120.0, |s| 2880.0 * s[0] / s[1])
}
