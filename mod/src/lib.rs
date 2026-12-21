//! Loaded by the game as XAPOFX1_5.dll. Forwards the one real export and hooks the engine tick.
#![cfg(windows)]
#![allow(non_snake_case)]
mod brother;
mod chase;
mod dev;
mod json;
mod menu;
mod minigame;
mod play;
mod puppet;
mod saves;
mod ue;
mod ui;
mod world;

use std::{ffi::c_void, fs::OpenOptions, io::Write, sync::atomic::{AtomicUsize, Ordering}};

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> usize;
    fn LoadLibraryW(name: *const u16) -> usize;
    fn GetProcAddress(m: usize, name: *const u8) -> usize;
    fn VirtualProtect(p: *mut c_void, n: usize, new: u32, old: *mut u32) -> i32;
    fn DisableThreadLibraryCalls(m: usize) -> i32;
}

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

/// Log file next to the game exe.
pub fn log(s: &str) {
    let Ok(exe) = std::env::current_exe() else { return };
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(exe.with_file_name("hns-mp.log")) {
        let _ = writeln!(f, "{s}");
    }
}

#[no_mangle]
pub unsafe extern "system" fn CreateFX(clsid: *const c_void, fx: *mut *mut c_void, data: *const c_void, n: u32) -> i32 {
    let m = LoadLibraryW(wide("C:\\windows\\system32\\XAPOFX1_5.dll").as_ptr());
    let p = if m == 0 { 0 } else { GetProcAddress(m, b"CreateFX\0".as_ptr()) };
    if p == 0 { return 0x80004005u32 as i32 } // E_FAIL
    // XAPOFX is cdecl, which is the same as "system" on x64.
    let f: unsafe extern "system" fn(*const c_void, *mut *mut c_void, *const c_void, u32) -> i32 = std::mem::transmute(p);
    f(clsid, fx, data, n)
}

struct App { play: Option<play::Play>, menu: menu::Menu, world: usize }
impl App {
    unsafe fn tick(&mut self) {
        let w = ue::world().map_or(0, |w| w.0);
        if w != self.world { log("world changed"); self.world = w; ue::forget(); self.menu.forget() }
        let had = self.play.is_some();
        // Until the menu is back, a stage left behind must not reach the single-player saves.
        match &self.play {
            Some(p) => saves::switch(if p.host { saves::Folder::Host } else { saves::Folder::Guest }),
            None => if ue::world().is_some_and(|w| w.name() == play::MENU) { saves::switch(saves::Folder::Single) },
        }
        dev::tick(&mut self.play, &mut self.menu);
        if self.play.as_mut().is_some_and(|p| !p.tick()) {
            if let Some(why) = self.play.take().and_then(|mut p| p.over.take()) { self.menu.ended(why) }
        }
        self.menu.tick(&mut self.play);
        // A stage without its lobby makes no sense: back to the menu, which says why.
        if had && self.play.is_none() && ue::world().is_some_and(|w| w.name() != play::MENU) { dev::exec(&format!("open {}", play::MENU)) }
    }
}

// Only touched on the game thread.
thread_local! { static APP: std::cell::RefCell<App> = std::cell::RefCell::new(App { play: None, menu: menu::Menu::new(), world: 0 }) }

type Tick = unsafe extern "system" fn(*mut c_void, f32, bool);
static REAL_TICK: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn tick(engine: *mut c_void, dt: f32, idle: bool) {
    let real: Tick = std::mem::transmute(REAL_TICK.load(Ordering::Acquire));
    real(engine, dt, idle);
    // A panic must not unwind into the engine.
    let t = std::time::Instant::now();
    let _ = std::panic::catch_unwind(|| APP.with_borrow_mut(|a| unsafe { a.tick() }));
    dev::frame(t.elapsed());
}

/// Replaces one entry of a function table.
pub unsafe fn patch(slot: *mut usize, new: usize) -> Option<()> {
    let mut old = 0;
    if VirtualProtect(slot.cast(), 8, 4, &mut old) == 0 { return None }
    slot.write_volatile(new);
    VirtualProtect(slot.cast(), 8, old, &mut old);
    Some(())
}

unsafe fn install() {
    let base = GetModuleHandleW(std::ptr::null());
    if !ue::init(base) { return log("unsupported game build, mod disabled") }
    let engine = loop {
        let e = *((base + ue::GENGINE) as *const usize);
        if e != 0 { break e }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let vt = *(engine as *const usize) as *mut usize;
    let Some(slot) = (0..200).map(|i| vt.add(i)).find(|s| **s == base + ue::ENGINE_TICK) else {
        return log("engine tick not found, mod disabled");
    };
    REAL_TICK.store(*slot, Ordering::Release);
    if saves::install().is_none() { log("cannot separate multiplayer saves, mod disabled"); return }
    if patch(slot, tick as *const () as usize).is_none() { return log("cannot patch engine tick") }
    log("engine tick hooked");
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(m: usize, reason: u32, _: *mut c_void) -> i32 {
    if reason == 1 {
        std::panic::set_hook(Box::new(|i| log(&format!("panic: {i}"))));
        DisableThreadLibraryCalls(m);
        std::thread::spawn(|| {
            log(concat!("--- hns-mp ", env!("CARGO_PKG_VERSION"), " loaded"));
            install();
        });
    }
    1
}
