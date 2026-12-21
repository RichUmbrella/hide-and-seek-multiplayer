//! Minimal Unreal 4.20.3 reflection. Addresses come from the game's own PDB (tools/pdbsyms.py).
use crate::wide;
use std::{cell::RefCell, collections::HashMap, ffi::c_void, sync::atomic::{AtomicUsize, Ordering::Relaxed}};

pub const GENGINE: usize = 0x031e8d68;
pub const ENGINE_TICK: usize = 0x01348dc0;
const GWORLD: usize = 0x031eb3e0;
const STATIC_FIND_OBJECT: usize = 0x007f6860;
const STATIC_LOAD_OBJECT: usize = 0x007f7ad0;
const PROCESS_EVENT: usize = 0x007d0230;
const FMEMORY_MALLOC: usize = 0x005974d0;
const GUOBJECT_ARRAY: usize = 0x030ed0f8;
const FNAME_TO_STRING: usize = 0x0065ce60;
const FMEMORY_FREE: usize = 0x0058cb20;
const PDB_GUID: [u8; 16] = [0x56,0xfb,0xcb,0x63,0xd2,0x69,0x63,0x4e,0x9f,0xfa,0xfd,0xc3,0x05,0x4b,0x5c,0x01];

thread_local! { static MEMBERS: RefCell<HashMap<(usize, &'static str), Obj>> = RefCell::default() }
/// Must be called when the world changes, because classes can be unloaded then.
pub fn forget() { MEMBERS.with_borrow_mut(HashMap::clear) }

static BASE: AtomicUsize = AtomicUsize::new(0);
pub fn at(rva: usize) -> usize { BASE.load(Relaxed) + rva }
unsafe fn rd<T: Copy>(p: usize) -> T { (p as *const T).read_unaligned() }

/// True only if the running exe is the exact build the addresses were taken from.
pub unsafe fn init(base: usize) -> bool {
    BASE.store(base, Relaxed);
    let nt = base + rd::<u32>(base + 0x3c) as usize;
    let (dir, size) = (rd::<u32>(nt + 24 + 112 + 48) as usize, rd::<u32>(nt + 24 + 116 + 48) as usize);
    (0..size / 28).map(|i| base + dir + i * 28).any(|d| {
        rd::<u32>(d + 12) == 2 && rd::<[u8; 16]>(base + rd::<u32>(d + 20) as usize + 4) == PDB_GUID
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Obj(pub usize);
impl Obj {
    pub unsafe fn class(self) -> Obj { Obj(rd(self.0 + 0x10)) }
    /// The class itself, then its parents. `self` must be a class, struct or function.
    unsafe fn supers(self) -> impl Iterator<Item = Obj> {
        std::iter::successors(Some(self), |s| { let p = rd::<usize>(s.0 + 0x30); (p != 0).then_some(Obj(p)) })
    }
    /// Properties and functions declared directly on this class or function.
    pub unsafe fn children(self) -> impl Iterator<Item = Obj> {
        let some = |p: usize| (p != 0).then_some(Obj(p));
        std::iter::successors(some(rd(self.0 + 0x38)), move |f| some(rd(f.0 + 0x28)))
    }
    /// A property or function by name, here or in a parent. Cached, as this runs many times a frame.
    unsafe fn member(self, name: &'static str) -> Option<Obj> {
        if let Some(m) = MEMBERS.with_borrow(|c| c.get(&(self.0, name)).copied()) { return Some(m) }
        let m = self.supers().flat_map(|s| s.children()).find(|c| c.name().eq_ignore_ascii_case(name))?;
        MEMBERS.with_borrow_mut(|c| c.insert((self.0, name), m));
        Some(m)
    }
    pub unsafe fn outer(self) -> Option<Obj> { let o = rd::<usize>(self.0 + 0x20); (o != 0).then_some(Obj(o)) }
    pub unsafe fn is_a(self, class: &str) -> bool { self.class().supers().any(|s| s.name() == class) }
    /// When `self` is a class.
    pub unsafe fn child_of(self, class: Obj) -> bool { self.supers().any(|s| s == class) }
    /// Reads a one-bit property.
    pub unsafe fn flag(self, name: &'static str) -> Option<bool> {
        let p = self.class().member(name)?;
        Some(rd::<u8>(self.0 + offset(p) + rd::<u8>(p.0 + 0x71) as usize) & rd::<u8>(p.0 + 0x72) != 0)
    }
    /// The offset of a field, when `self` is a class or struct.
    pub unsafe fn field(self, name: &'static str) -> Option<usize> { Some(offset(self.member(name)?)) }
    /// Reads a property by name. `T` must match its type.
    pub unsafe fn get<T: Copy>(self, name: &'static str) -> Option<T> {
        Some(rd(self.0 + offset(self.class().member(name)?)))
    }
    /// Writes a plain property by name. Runs no engine code.
    pub unsafe fn set<T: Copy>(self, name: &'static str, v: T) -> Option<()> {
        let o = offset(self.class().member(name)?);
        ((self.0 + o) as *mut T).write_unaligned(v);
        Some(())
    }
    /// Calls a Blueprint-visible function by name and returns its parameters, for reading results.
    pub unsafe fn call(self, func: &'static str, args: &[(&'static str, &[u8])]) -> Option<Params> {
        let Some(f) = self.class().member(func) else { crate::log(&format!("no function {func}")); return None };
        let mut p = Params { f, buf: vec![0; (rd::<i32>(f.0 + 0x40).max(0) as usize).div_ceil(16)] };
        for (n, v) in args {
            let Some(prop) = f.member(n) else { crate::log(&format!("no parameter {func}.{n}")); return None };
            let o = offset(prop);
            p.bytes()[o..o + v.len()].copy_from_slice(v);
        }
        let pe: unsafe extern "system" fn(usize, usize, *mut u128) = std::mem::transmute(at(PROCESS_EVENT));
        pe(self.0, f.0, p.buf.as_mut_ptr());
        Some(p)
    }
    /// Equal for objects with equal names, and much cheaper than comparing the text.
    pub unsafe fn name_id(self) -> u64 { rd(self.0 + 0x18) }
    pub unsafe fn name(self) -> String {
        let mut s = (std::ptr::null_mut::<u16>(), 0i32, 0i32);
        let f: unsafe extern "system" fn(usize, *mut (*mut u16, i32, i32)) = std::mem::transmute(at(FNAME_TO_STRING));
        f(self.0 + 0x18, &mut s);
        if s.0.is_null() { return String::new() }
        let r = String::from_utf16_lossy(std::slice::from_raw_parts(s.0, (s.1 - 1).max(0) as usize));
        let free: unsafe extern "system" fn(*mut c_void) = std::mem::transmute(at(FMEMORY_FREE));
        free(s.0.cast());
        r
    }
}

/// The text of a name.
pub unsafe fn name_text(n: u64) -> String { Obj((&n as *const u64 as usize) - 0x18).name() }

/// An object that may be garbage collected while we hold it.
pub struct Handle { pub obj: Obj, index: usize }
impl Handle {
    pub unsafe fn new(obj: Obj) -> Option<Self> {
        let index = (0..object_count()).find(|i| object_at(*i) == Some(obj))?;
        Some(Handle { obj, index })
    }
    /// Safe to ask at any time: reads the engine's object table, not the object.
    pub unsafe fn alive(&self) -> bool { object_at(self.index) == Some(self.obj) }
}

const CHUNK: usize = 0x10400; // 65 * 1024, not 64: read from AllocateUObjectIndex
unsafe fn object_count() -> usize { rd::<i32>(at(GUOBJECT_ARRAY) + 0x24).max(0) as usize }
unsafe fn object_at(i: usize) -> Option<Obj> {
    let a = at(GUOBJECT_ARRAY) + 0x10;
    if i >= object_count() { return None }
    let c = rd::<usize>(rd::<usize>(a) + i / CHUNK * 8);
    let o = if c == 0 { 0 } else { rd::<usize>(c + i % CHUNK * 24) };
    (o != 0).then_some(Obj(o))
}

pub unsafe fn enum_names(e: Obj) -> Vec<(String, i64)> {
    let a: Array = rd(e.0 + 0x40);
    (0..a.1.max(0) as usize).map(|i| a.0 + i * 16).map(|p| (Obj(p.wrapping_sub(0x18)).name(), rd(p + 8))).collect()
}

/// Reads an array of object pointers.
pub unsafe fn array(o: Obj, name: &'static str) -> Vec<usize> {
    let Some((p, n, _)) = o.get::<Array>(name).map(|a| (a.0, a.1, a.2)) else { return vec![] };
    (0..n.max(0) as usize).map(|i| rd(p + i * 8)).collect()
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Array(usize, i32, i32);

/// Inserts `new` before `mark` in an array of object pointers.
pub unsafe fn array_insert_before(o: Obj, name: &'static str, mark: Obj, new: Obj) -> Option<()> {
    let mut v = array(o, name);
    v.insert(v.iter().position(|p| *p == mark.0)?, new.0);
    array_set(o, name, &v)
}

/// Replaces an array of object pointers, using the engine's allocator.
pub unsafe fn array_set(o: Obj, name: &'static str, v: &[usize]) -> Option<()> {
    let old: Array = o.get(name)?;
    let malloc: unsafe extern "system" fn(usize, u32) -> *mut usize = std::mem::transmute(at(FMEMORY_MALLOC));
    let free: unsafe extern "system" fn(usize) = std::mem::transmute(at(FMEMORY_FREE));
    let p = malloc(v.len().max(1) * 8, 0);
    if p.is_null() { return None }
    p.copy_from_nonoverlapping(v.as_ptr(), v.len());
    o.set(name, Array(p as usize, v.len() as i32, v.len() as i32))?;
    free(old.0);
    Some(())
}

unsafe fn offset(prop: Obj) -> usize { rd::<i32>(prop.0 + 0x44) as usize }

/// A function's parameter block, 16-byte aligned as engine math types need.
pub struct Params { f: Obj, buf: Vec<u128> }
impl Params {
    fn bytes(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.buf.as_mut_ptr().cast(), self.buf.len() * 16) }
    }
    pub unsafe fn out<T: Copy>(&mut self, name: &'static str) -> Option<T> {
        let o = offset(self.f.member(name)?);
        self.bytes().get(o..o + size_of::<T>()).map(|b| rd(b.as_ptr() as usize))
    }
}

/// The raw bytes of a plain value, for `call`.
pub fn raw<T: Copy>(v: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts((v as *const T).cast(), size_of::<T>()) }
}

/// An object already in memory, by full path.
pub unsafe fn find(path: &str) -> Option<Obj> {
    let f: unsafe extern "system" fn(usize, usize, *const u16, bool) -> usize = std::mem::transmute(at(STATIC_FIND_OBJECT));
    let o = f(0, 0, wide(path).as_ptr(), false);
    (o != 0).then_some(Obj(o))
}

/// An asset by path, loaded from the pak if needed.
pub unsafe fn load(class: &str, path: &str) -> Option<Obj> {
    let c = find(class)?;
    let f: unsafe extern "system" fn(usize, usize, *const u16, *const u16, u32, usize, bool) -> usize = std::mem::transmute(at(STATIC_LOAD_OBJECT));
    let o = f(c.0, 0, wide(path).as_ptr(), std::ptr::null(), 0, 0, true);
    (o != 0).then_some(Obj(o))
}

pub unsafe fn world() -> Option<Obj> { let w = rd::<usize>(at(GWORLD)); (w != 0).then_some(Obj(w)) }

/// All live objects. FUObjectArray.ObjObjects is a chunked array of 24-byte items, 64K per chunk.
pub unsafe fn objects() -> impl Iterator<Item = Obj> {
    (0..object_count()).filter_map(|i| object_at(i))
}

/// An engine string borrowing `s`, for passing to `call`. The callee only reads it.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FStr { p: *const u16, n: i32, max: i32 }
impl FStr { pub fn new(s: &[u16]) -> Self { FStr { p: s.as_ptr(), n: s.len() as i32, max: s.len() as i32 } } }
impl FStr {
    /// Copies an engine-owned string.
    pub unsafe fn read(self) -> String {
        if self.p.is_null() || self.n == 0 { return String::new() }
        String::from_utf16_lossy(std::slice::from_raw_parts(self.p, (self.n - 1).max(0) as usize))
    }
}

/// Frees a string the engine gave us.
pub unsafe fn free(s: FStr) { free_mem(s.p as usize) }
/// Frees any memory the engine gave us.
pub unsafe fn free_mem(p: usize) {
    let free: unsafe extern "system" fn(usize) = std::mem::transmute(at(FMEMORY_FREE));
    free(p)
}

pub type Text = [u8; 24];
pub unsafe fn text(s: &str) -> Option<Text> {
    let s = wide(s);
    find("/Script/Engine.Default__KismetTextLibrary")?.call("Conv_StringToText", &[("InString", raw(&FStr::new(&s)))])?.out("ReturnValue")
}
pub unsafe fn text_to_string(t: Text) -> String {
    let r = find("/Script/Engine.Default__KismetTextLibrary").and_then(|l| l.call("Conv_TextToString", &[("InText", &t)]));
    r.and_then(|mut r| r.out::<FStr>("ReturnValue")).map_or(String::new(), |s| s.read())
}
