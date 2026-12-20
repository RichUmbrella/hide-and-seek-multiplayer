//! Multiplayer saves, made by the game's own save system. While in a lobby its files go to a separate
//! folder, so single-player saves are never touched. The game saves one player, so every player's game
//! saves itself and the host keeps the results next to its own save, in `<save>.players`.
use crate::{log, puppet::{self, Pose}, ue::{self, raw, FStr, Obj}, wide};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::{atomic::{AtomicU8, AtomicUsize, Ordering::Relaxed}, Mutex}};

/// One player in a save. `id` is a random number kept on that player's PC, so a new name or a second
/// player with the same name cannot mix people up.
#[derive(Clone, Serialize, Deserialize)]
pub struct Record {
    pub id: u128, pub name: String, pub stage: u8,
    /// The game only remembers a checkpoint, so the exact place is ours.
    pub pose: Option<Pose>,
    /// That player's save file: items, powers and the world as they left it. Empty for the host, whose file is the save itself.
    pub doc: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Save { pub file: String, pub stage: u8, pub when: String, pub auto: bool, pub players: Vec<String> }

#[derive(Clone, Copy, PartialEq)]
#[repr(u8)]
pub enum Folder { Single, Host, Guest }

const SAVE_VTABLE: usize = 0x0256e7b0; // FGenericSaveGameSystem
const LOAD_OTHER_SETTINGS: usize = 0x0050c150; // reads the list of manual saves
const LOAD_DATA: usize = 0x00508ed0; // reads each save's stage and time
const SLOTS: usize = 0x58; // USaveSystem: three automatic FSlotData, then an array of manual ones
const MANUAL: usize = 0x130;
const SLOT: usize = 0x48;
const FIRST_STAGE: u8 = 13; // EStartMap::Set1
const MAX_DOC: usize = 4 << 20;

static FOLDER: AtomicU8 = AtomicU8::new(0);
static REAL_PATH: AtomicUsize = AtomicUsize::new(0);
static REAL_SAVE: AtomicUsize = AtomicUsize::new(0);
static SAVED: Mutex<Vec<(String, Vec<u8>)>> = Mutex::new(Vec::new());

type PathFn = unsafe extern "system" fn(usize, *mut FStr, *const u16) -> *mut FStr;
type SaveFn = unsafe extern "system" fn(usize, bool, *const u16, i32, *const (*const u8, i32, i32)) -> bool;

unsafe fn read(p: *const u16) -> String { String::from_utf16_lossy(std::slice::from_raw_parts(p, (0..).take_while(|i| *p.add(*i) != 0).count())) }
fn is_save(name: &str) -> bool { name.starts_with("exp_slot") || name.starts_with("exp_sf_") }

unsafe extern "system" fn path(this: usize, out: *mut FStr, name: *const u16) -> *mut FStr {
    let real: PathFn = std::mem::transmute(REAL_PATH.load(Relaxed));
    let n = read(name);
    let sub = match FOLDER.load(Relaxed) { 1 => "multiplayer", 2 => "multiplayer-guest", _ => return real(this, out, name) };
    if !is_save(&n) && n != "exp_os" { return real(this, out, name) }
    real(this, out, wide(&format!("{sub}/{n}")).as_ptr())
}

unsafe extern "system" fn save(this: usize, ui: bool, name: *const u16, user: i32, data: *const (*const u8, i32, i32)) -> bool {
    let real: SaveFn = std::mem::transmute(REAL_SAVE.load(Relaxed));
    let ok = real(this, ui, name, user, data);
    let n = read(name);
    if ok && FOLDER.load(Relaxed) != 0 && is_save(&n) {
        let (p, len, _) = *data;
        if let Ok(mut q) = SAVED.lock() { q.push((n, std::slice::from_raw_parts(p, len.max(0) as usize).to_vec())) }
    }
    ok
}

pub unsafe fn install() -> Option<()> {
    let vt = ue::at(SAVE_VTABLE) as *mut usize;
    REAL_SAVE.store(*vt.add(3), Relaxed);
    REAL_PATH.store(*vt.add(6), Relaxed);
    crate::patch(vt.add(3), save as *const () as usize)?;
    crate::patch(vt.add(6), path as *const () as usize)
}

/// Saves written since the last call, with their contents.
pub fn take() -> Vec<(String, Vec<u8>)> { SAVED.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default() }

/// Where the game keeps a save file right now.
unsafe fn file(name: &str) -> Option<PathBuf> {
    if REAL_PATH.load(Relaxed) == 0 { return None }
    let mut s = FStr::new(&[]);
    path(0, &mut s, wide(name).as_ptr());
    let p = PathBuf::from(s.read());
    ue::free(s);
    Some(if p.is_absolute() { p } else { std::env::current_exe().ok()?.parent()?.join(p) })
}

/// Whether a name from the network is a save we have.
pub unsafe fn exists(save: &str) -> bool {
    is_save(save) && save.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') && file(save).is_some_and(|f| f.exists())
}

unsafe fn system() -> Option<Obj> { puppet::game()?.get::<usize>("m_pSaveSystem").filter(|s| *s != 0).map(Obj) }
unsafe fn mode() -> Option<Obj> {
    let m: usize = ue::find("/Script/Engine.Default__GameplayStatics")?.call("GetGameMode", &[("WorldContextObject", raw(&ue::world()?.0))])?.out("ReturnValue")?;
    let m = (m != 0).then_some(Obj(m)).filter(|m| m.is_a("HelloNeighborRebornGameMode"))?;
    (m.get::<usize>("m_pRecoveryData")? != 0).then_some(m) // the game's save functions need it and do not check
}

/// Points the game at another set of saves.
pub unsafe fn switch(f: Folder) {
    if REAL_PATH.load(Relaxed) == 0 || FOLDER.load(Relaxed) == f as u8 || system().is_none() { return }
    FOLDER.store(f as u8, Relaxed);
    if f == Folder::Guest {
        // Only what an earlier host sent us.
        if let Some(d) = file("exp_os").and_then(|p| p.parent().map(PathBuf::from)) {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() { let _ = std::fs::remove_file(e.path()); }
        }
    }
    reload();
    log(&format!("saves: folder {}", f as u8));
}

/// Makes the game read its save list again.
unsafe fn reload() -> Option<()> {
    let (g, s) = (puppet::game()?, system()?);
    for i in 0..3 {
        let slot = s.0 + SLOTS + i * SLOT;
        *((slot + 0x10) as *mut u8) = FIRST_STAGE;
        *((slot + 0x40) as *mut u64) = 0; // no date means no save
    }
    *((s.0 + MANUAL + 8) as *mut i32) = 0;
    for (f, o) in [(LOAD_OTHER_SETTINGS, g), (LOAD_DATA, s)] {
        let f: unsafe extern "system" fn(usize) = std::mem::transmute(ue::at(f));
        f(o.0);
    }
    Some(())
}

/// Multiplayer saves, newest first.
pub unsafe fn list() -> Vec<Save> {
    let all = || system()?.call("GetAllSaves", &[("bIncludeAutoSave", &[1]), ("bSort", &[1]), ("bCheckExists", &[1])])?.out::<(usize, i32, i32)>("ReturnValue");
    let Some((p, n, _)) = all() else { return vec![] };
    let text = |p: usize| (p as *const FStr).read_unaligned().read();
    (0..n.max(0) as usize).map(|i| p + i * SLOT).filter_map(|p| {
        let (stage, file) = (*((p + 0x10) as *const u8), text(p));
        if *((p + 0x40) as *const u64) == 0 || !(FIRST_STAGE..FIRST_STAGE + 5).contains(&stage) { return None }
        Some(Save { stage: stage - FIRST_STAGE + 1, when: format!("{} {}", text(p + 0x18), text(p + 0x28)), auto: *((p + 0x38) as *const u8) != 0,
            players: players(&file).into_iter().map(|r| r.name).collect(), file })
    }).collect()
}

unsafe fn players_file(save: &str) -> Option<PathBuf> { file(save).map(|f| f.with_extension("players")) }

pub unsafe fn players(save: &str) -> Vec<Record> {
    players_file(save).and_then(|f| std::fs::read(f).ok()).and_then(|b| postcard::from_bytes(&b).ok()).unwrap_or_default()
}
pub unsafe fn write_players(save: &str, r: &[Record]) {
    let Some(f) = players_file(save) else { return };
    // Through a second file, so a crash cannot leave half a save.
    let tmp = f.with_extension("players-new");
    let done = std::fs::write(&tmp, postcard::to_stdvec(r).unwrap()).and_then(|_| std::fs::rename(&tmp, &f));
    log(&match done { Ok(()) => format!("saved {} players in {save}", r.len()), Err(e) => format!("could not save the players in {save}: {e}") });
}

/// Opens a save, as LOAD in the game's menu does.
pub unsafe fn load(save: &str) -> bool {
    let w = wide(save);
    log(&format!("loading {save}"));
    system().and_then(|s| s.call("LoadSlotFile", &[("File", raw(&FStr::new(&w)))])).is_some()
}
/// Opens a save that the host sent us.
pub unsafe fn load_doc(doc: &[u8]) -> bool {
    if doc.is_empty() || doc.len() > MAX_DOC { return false }
    let Some(f) = file("exp_slot1") else { return false };
    if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); }
    if let Err(e) = std::fs::write(f, doc) { log(&format!("could not store the save: {e}")); return false }
    reload();
    load("exp_slot1")
}
/// Starts a stage from the beginning, as SELECT STAGE does.
pub unsafe fn fresh(stage: u8) -> bool {
    log(&format!("starting stage {stage}"));
    mode().and_then(|m| m.call("RestartStage", &[("Stage", &[stage - 1])])).is_some()
}

/// A new manual save, as SAVE in the pause menu makes.
pub unsafe fn save_now() { if let Some(m) = mode() { m.call("SaveGame", &[("Slot", raw(&-1i32))]); } }
/// An automatic save, for when the host saves.
pub unsafe fn autosave() { if let Some(m) = mode() { m.call("SaveLevel", &[("Param", &[1, 1, 1])]); } }

/// This PC's player number, made on first use.
pub fn my_id() -> u128 {
    let f = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("HelloNeighbor/hns-mp-id.txt"));
    if let Some(id) = f.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| u128::from_str_radix(s.trim(), 16).ok()) { return id }
    let id = hns_net::random_id();
    if let Some(Err(e)) = f.map(|f| std::fs::write(f, format!("{id:032x}"))) { log(&format!("could not keep the player number: {e}")) }
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_saves_move() {
        assert!(is_save("exp_slot1") && is_save("exp_sf_12"));
        assert!(!is_save("exp_ws") && !is_save("exp_os"));
    }
}
