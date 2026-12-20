//! The game's JSON objects (FJsonObject), which every object in a stage can write itself to and read itself from.
use crate::{ue::{self, FStr}, wide};
use serde::{Deserialize, Serialize};

const MALLOC: usize = 0x005974d0;
const NEW_REFS: usize = 0x004f3460; // NewDefaultReferenceController<FJsonObject>
const SET_STRING: usize = 0x00664d30;
const SET_NUMBER: usize = 0x00664a40;
const SET_BOOL: usize = 0x00664910;
const SET_OBJECT: usize = 0x00664b40;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Val { Num(f64), Text(String), Bool(bool),
    /// Vectors and rotators. One level deep, so nothing from the network can nest forever.
    Group(Vec<(String, f64)>) }
impl Val {
    pub fn near(&self, o: &Val) -> bool {
        match (self, o) {
            (Val::Num(a), Val::Num(b)) => (a - b).abs() < 0.01,
            (Val::Text(a), Val::Text(b)) => a == b,
            (Val::Bool(a), Val::Bool(b)) => a == b,
            (Val::Group(a), Val::Group(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1.5),
            _ => false,
        }
    }
    pub fn finite(&self) -> bool {
        match self { Val::Num(n) => n.is_finite(), Val::Group(g) => g.iter().all(|g| g.1.is_finite()), _ => true }
    }
}
pub type Fields = Vec<(String, Val)>;

/// TSharedPtr<FJsonObject>.
#[repr(C)]
pub struct Json { pub obj: usize, refs: usize }

unsafe fn rd<T: Copy>(p: usize) -> T { (p as *const T).read_unaligned() }

impl Json {
    pub unsafe fn new() -> Json {
        let malloc: unsafe extern "system" fn(usize, u32) -> usize = std::mem::transmute(ue::at(MALLOC));
        let refs: unsafe extern "system" fn(usize) -> usize = std::mem::transmute(ue::at(NEW_REFS));
        let obj = malloc(0x50, 0);
        std::ptr::write_bytes(obj as *mut u8, 0, 0x50);
        *((obj + 0x30) as *mut i32) = -1; // first free index of the empty map
        Json { obj, refs: refs(obj) }
    }
    pub unsafe fn set(&self, name: &str, v: &Val) {
        let key = wide(name);
        let key = FStr::new(&key);
        match v {
            Val::Num(n) => { let f: unsafe extern "system" fn(usize, *const FStr, f64) = std::mem::transmute(ue::at(SET_NUMBER)); f(self.obj, &key, *n) }
            Val::Bool(b) => { let f: unsafe extern "system" fn(usize, *const FStr, bool) = std::mem::transmute(ue::at(SET_BOOL)); f(self.obj, &key, *b) }
            Val::Text(s) => {
                let s = wide(s);
                let f: unsafe extern "system" fn(usize, *const FStr, *const FStr) = std::mem::transmute(ue::at(SET_STRING));
                f(self.obj, &key, &FStr::new(&s))
            }
            Val::Group(g) => {
                let j = Json::new();
                for (n, v) in g { j.set(n, &Val::Num(*v)) }
                let f: unsafe extern "system" fn(usize, *const FStr, *const Json) = std::mem::transmute(ue::at(SET_OBJECT));
                f(self.obj, &key, &j)
            }
        }
    }
    pub unsafe fn read(&self) -> Fields { read(self.obj) }
}
impl Drop for Json {
    fn drop(&mut self) {
        unsafe {
            let vt: usize = rd(self.refs);
            let count = |o: usize| { let p = (self.refs + o) as *mut i32; *p -= 1; *p == 0 };
            if count(8) {
                let f: unsafe extern "system" fn(usize) = std::mem::transmute(rd::<usize>(vt));
                f(self.refs);
                if count(12) { let f: unsafe extern "system" fn(usize, u32) -> usize = std::mem::transmute(rd::<usize>(vt + 8)); f(self.refs, 1); }
            }
        }
    }
}

/// Walks a map that has only been added to. Lists are left out: no object in the game's saves has one.
unsafe fn read(obj: usize) -> Fields {
    let (data, n) = (rd::<usize>(obj), rd::<i32>(obj + 8).max(0) as usize);
    (0..n).filter_map(|i| {
        let e = data + i * 40;
        let v: usize = rd(e + 16);
        if v == 0 { return None }
        let val = match rd::<i32>(v + 8) {
            2 => Val::Text(rd::<FStr>(v + 16).read()),
            3 => Val::Num(rd(v + 16)),
            4 => Val::Bool(rd::<u8>(v + 16) != 0),
            6 => Val::Group(read(rd(v + 16)).into_iter().filter_map(|(k, v)| if let Val::Num(n) = v { Some((k, n)) } else { None }).collect()),
            _ => return None,
        };
        Some((rd::<FStr>(e).read(), val))
    }).collect()
}
