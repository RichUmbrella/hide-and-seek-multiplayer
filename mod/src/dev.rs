//! Developer commands, read from hns-mp.cmd next to the exe. Only active when HNS_MP_DEV is set.
use crate::{log, ue::{self, raw, Obj}};
use hns_net::Session;
use crate::{play::Play, puppet};
use std::{cell::Cell, time::{Duration, Instant}};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

thread_local! { static DRIVE: Cell<Option<(Instant, puppet::V3, bool, bool)>> = const { Cell::new(None) } }
thread_local! { static PERF: Cell<(Option<Instant>, u32, Duration, Duration, Duration)> = const { Cell::new((None, 0, Duration::ZERO, Duration::ZERO, Duration::ZERO)) } }

/// Counts frames and the mod's own share of them, for the `perf` command.
pub fn frame(ours: Duration) {
    PERF.with(|p| {
        let (start, n, sum, max, _) = p.get();
        let s = start.unwrap_or_else(Instant::now);
        p.set((Some(s), n + 1, sum + ours, max.max(ours), s.elapsed()));
    })
}

static FRAME: AtomicU32 = AtomicU32::new(0);

pub unsafe fn tick(play: &mut Option<Play>, menu: &mut crate::menu::Menu) {
    if let Some((until, dir, crouch, jump)) = DRIVE.get() {
        if Instant::now() < until { puppet::drive(dir, crouch, jump) } else { DRIVE.set(None) }
    }
    if FRAME.fetch_add(1, Relaxed) % 30 != 0 || std::env::var_os("HNS_MP_DEV").is_none() { return }
    let Ok(exe) = std::env::current_exe() else { return };
    let path = exe.with_file_name("hns-mp.cmd");
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let _ = std::fs::remove_file(&path);
    for l in text.lines() {
        log(&format!("> {l}"));
        let (c, a) = l.split_once(' ').unwrap_or((l, ""));
        match c {
            "exec" => exec(a),
            "dump" => dump(a),
            "list" => for o in ue::objects().filter(|o| o.is_a(a)) { log(&format!("  {} {}", o.class().name(), o.name())) },
            "host" => *play = Some(Play::new(Session::host(a), true, "")),
            "join" => if let Some((code, name)) = a.split_once(' ') {
                match Session::join(code, name) { Ok(s) => *play = Some(Play::new(s, false, code)), Err(e) => log(e) }
            },
            "start" => if let Some(p) = play { p.settings.stage = a.parse().unwrap_or(1); p.start() },
            "pose" => log(&format!("{:?}", puppet::local_pose())),
            "perf" => PERF.with(|p| {
                let (_, n, sum, max, t) = p.take();
                log(&format!("  {:.1} fps, mod {:.0} us/frame, worst {} us", n as f32 / t.as_secs_f32(), sum.as_micros() as f32 / n as f32, max.as_micros()));
            }),
            // drive SECONDS X Y [crouch|jump]
            "drive" => {
                let w: Vec<&str> = a.split(' ').collect();
                let n = |i: usize| w.get(i).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
                DRIVE.set(Some((Instant::now() + Duration::from_secs_f32(n(0).max(0.0)), [n(1), n(2), 0.0], a.ends_with("crouch"), a.ends_with("jump"))));
            }
            "bodies" => if let Some(p) = play { p.describe() },
            "tree" => for o in ue::objects().filter(|o| o.class().name() == a && !o.name().starts_with("Default__") && o.name() != "WidgetArchetype") {
                log(&format!("  {} in viewport: {:?}", o.name(), o.call("IsInViewport", &[]).and_then(|mut r| r.out::<u8>("ReturnValue"))));
                if let Some(r) = o.get::<usize>("WidgetTree").filter(|t| *t != 0).and_then(|t| Obj(t).get::<usize>("RootWidget")).filter(|r| *r != 0) { tree(Obj(r), 2) }
            },
            // Every top-level widget on screen.
            "screens" => for o in ue::objects().filter(|o| o.is_a("UserWidget") && !o.name().starts_with("Default__") && o.name() != "WidgetArchetype") {
                if o.call("IsInViewport", &[]).and_then(|mut r| r.out::<u8>("ReturnValue")) == Some(1) { log(&format!("  {} {}", o.class().name(), o.name())) }
            },
            "key" => if let Ok(vk) = a.parse() { key(vk) },
            "type" => for c in a.chars() { if let Some(w) = crate::ui::window() { PostMessageW(w, 0x102, c as usize, 1); } },
            // Names and values of an enum, given its path.
            "enum" => if let Some(e) = ue::find(a) { log(&format!("  {:?} brother now {:?}", ue::enum_names(e), puppet::brother())) },
            "code" => if let Some(p) = play { log(&p.code) },
            // Objects with this name, each with everything that contains it.
            "where" => for o in ue::objects().filter(|o| o.name() == a) {
                let (mut s, mut at) = (String::new(), Some(o));
                while let Some(x) = at { s += &format!(" < {} ({})", x.name(), x.class().name()); at = x.outer(); }
                log(&s);
            },
            "saves" => for s in crate::saves::list() { log(&format!("  {s:?}")) },
            "save" => crate::saves::save_now(),
            "goto" => {
                let v: Vec<f32> = a.split(' ').filter_map(|v| v.parse().ok()).collect();
                if let [x, y, z, yaw] = v[..] { puppet::restore(&puppet::Pose { feet: [x, y, z], yaw, ..Default::default() }); }
            }
            // Inventory: what is in it, and putting an object of a class into it.
            "items" | "take" => if let Some(i) = puppet::local_player().and_then(|p| p.call("GetInventory", &[])).and_then(|mut r| r.out::<usize>("ReturnValue")).filter(|i| *i != 0).map(Obj) {
                if c == "take" {
                    let item = ue::objects().find(|o| o.is_a("FlatActor") && o.name() == a);
                    let ok = item.map(|o| (0u8..4).any(|slot| i.call("PutActor", &[("InsertSlot", &[slot]), ("Actor", raw(&o.0))]).and_then(|mut r| r.out::<u8>("ReturnValue")) == Some(1)));
                    log(&format!("  took {a}: {ok:?}"));
                }
                let held: Vec<_> = ue::array(i, "m_ActorSlots").into_iter().map(|o| if o == 0 { "-".into() } else { Obj(o).name() }).collect();
                log(&format!("  items {held:?}"));
            },
            // The shared stage, and objects whose name contains the argument.
            "world" => if let Some(p) = play { p.describe_stage(a) },
            // Moves an object: put NAME X Y Z
            "put" => if let [n, x, y, z] = a.split(' ').collect::<Vec<_>>()[..] {
                let at = [x, y, z].map(|v| v.parse().unwrap_or(0.0));
                if let Some(o) = ue::objects().find(|o| o.is_a("Actor") && o.name() == n) { crate::world::put(o, at, [0.0; 3]) }
            },
            // Throws a loose object: kick NAME X Y Z
            "kick" => if let [n, x, y, z] = a.split(' ').collect::<Vec<_>>()[..] {
                let v = [x, y, z].map(|v| v.parse().unwrap_or(0f32));
                if let Some(o) = ue::objects().find(|o| o.is_a("FlatActor") && o.name() == n) {
                    if let Some(c) = o.get::<usize>("FlatComponent").filter(|c| *c != 0) { Obj(c).call("SetMode", &[("NewMode", &[0])]); }
                    if let Some(c) = o.get::<usize>("RootComponent").filter(|c| *c != 0) { Obj(c).call("SetPhysicsLinearVelocity", &[("NewVel", raw(&v))]); }
                }
            },
            "hold" => if let Some(p) = puppet::local_player() { p.call("SelectInventoryObject", &[("NumSlot", &[a.parse().unwrap_or(0)])]); },
            // Every plain field of an object: fields NAME
            "fields" => if let Some(o) = ue::objects().find(|o| o.is_a("Actor") && o.name() == a) {
                for c in std::iter::once(o.class()) { for p in c.children() {
                    let (at, size) = (o.0 + *((p.0 + 0x44) as *const i32) as usize, *((p.0 + 0x34) as *const i32));
                    let v = match p.class().name().as_str() {
                        "BoolProperty" | "ByteProperty" | "EnumProperty" => format!("{}", *(at as *const u8)),
                        "IntProperty" => format!("{}", *(at as *const i32)), "FloatProperty" => format!("{}", *(at as *const f32)),
                        "ObjectProperty" => { let x = *(at as *const usize); if x == 0 { "none".into() } else { Obj(x).name() } }
                        "ArrayProperty" => format!("{} entries", *((at + 8) as *const i32)),
                        "Function" => continue, _ => format!("{size} bytes"),
                    };
                    log(&format!("  {} {} = {v}", p.class().name(), p.name()));
                } }
            },
            "bones" => for m in ue::objects().filter(|o| o.is_a("SkeletalMeshComponent") && o.outer().is_some_and(|x| x.class().name() == "SkeletalMeshActor" && !x.name().starts_with("Default__"))) {
                let n: i32 = m.call("GetNumBones", &[]).and_then(|mut r| r.out("ReturnValue")).unwrap_or(0);
                let v: Vec<String> = (0..n).filter_map(|i| m.call("GetBoneName", &[("BoneIndex", raw(&i))])?.out::<u64>("ReturnValue")).map(|n| ue::name_text(n)).collect();
                if n > 0 { log(&format!("  {v:?}")) }
            },
            "drop" => if let Some(p) = puppet::local_player() {
                let i = p.call("GetInventory", &[]).and_then(|mut r| r.out::<usize>("ReturnValue")).unwrap_or(0);
                let o = ue::objects().find(|o| o.is_a("FlatActor") && o.name() == a);
                if let (true, Some(o)) = (i != 0, o) { Obj(i).call("RemoveObject", &[("Object", raw(&o.0))]); }
            },
            "door" => if let Some((n, s)) = a.split_once(' ') {
                if let Some(o) = ue::objects().find(|o| o.is_a("Door") && o.name() == n) { o.call("SetDoorState", &[("State", &[s.parse().unwrap_or(3)]), ("Force", raw(&o.get::<f32>("m_fDefaultForce").unwrap_or(0.0)))]); }
            },
            "leave" => *play = None,
            // Character, as chosen in the lobby: look N
            "look" => menu.look = a.parse().unwrap_or(0).min(puppet::CHOOSABLE - 1),
            // Host, mid-game: everyone to another stage: go N. Brother vs Sister on: versus LIVES
            "go" => if let Some(p) = play { p.go(a.parse().unwrap_or(1).clamp(1, 5)) },
            "hud" => crate::ui::hud(a),
            "watch" => if let Some(p) = play { p.test_watch = a == "1" },
            "versus" => if let Some(p) = play { let l = a.parse().unwrap_or(0); p.change(crate::play::Settings { versus: l > 0, lives: l.max(1), ..p.settings }) },
            // Sizes of the local player and camera; a mesh's skeleton and bounds: mesh PATH
            "size" => if let Some(p) = puppet::local_player() {
                let cap = Obj(p.get::<usize>("CapsuleComponent").unwrap_or(0));
                let half: f32 = cap.call("GetScaledCapsuleHalfHeight", &[]).and_then(|mut r| r.out("ReturnValue")).unwrap_or(0.0);
                let sc: [f32; 3] = p.call("GetActorScale3D", &[]).and_then(|mut r| r.out("ReturnValue")).unwrap_or_default();
                let m = Obj(p.get::<usize>("Mesh").unwrap_or(0));
                let ms: [f32; 3] = m.call("K2_GetComponentScale", &[]).and_then(|mut r| r.out("ReturnValue")).unwrap_or_default();
                let mesh = m.get::<usize>("SkeletalMesh").filter(|x| *x != 0).map_or("none".into(), |x| Obj(x).name());
                let cam: usize = ue::find("/Script/Engine.Default__GameplayStatics").and_then(|g| g.call("GetPlayerCameraManager", &[("WorldContextObject", raw(&ue::world().unwrap().0)), ("PlayerIndex", raw(&0i32))])).and_then(|mut r| r.out("ReturnValue")).unwrap_or(0);
                let c: [f32; 3] = if cam == 0 { [0.0; 3] } else { Obj(cam).call("GetCameraLocation", &[]).and_then(|mut r| r.out("ReturnValue")).unwrap_or_default() };
                log(&format!("  half {half} scale {sc:?} mesh {mesh} meshscale {ms:?} pose {:?} camera {c:?}", puppet::local_pose().map(|p| p.feet)));
            },
            "mesh" => match ue::load("/Script/Engine.SkeletalMesh", a) {
                Some(m) => {
                    let sk = m.get::<usize>("Skeleton").filter(|x| *x != 0).map_or("none".into(), |x| Obj(x).name());
                    let b: [f32; 7] = m.call("GetBounds", &[]).and_then(|mut r| r.out("ReturnValue")).unwrap_or_default();
                    let ib: [f32; 7] = m.call("GetImportedBounds", &[]).and_then(|mut r| r.out("ReturnValue")).unwrap_or_default();
                    log(&format!("  {a}: skeleton {sk} bounds {b:?} imported {ib:?}"));
                }
                None => log(&format!("  {a}: not found")),
            },
            _ => log("unknown command"),
        }
    }
}

/// Runs a console command.
pub unsafe fn exec(cmd: &str) {
    let Some(lib) = ue::find("/Script/Engine.Default__KismetSystemLibrary") else { return log("no KismetSystemLibrary") };
    let Some(w) = ue::world() else { return };
    let s = crate::wide(cmd);
    lib.call("ExecuteConsoleCommand", &[("WorldContextObject", raw(&w.0)), ("Command", raw(&ue::FStr::new(&s)))]);
}

/// Logs every property and function of a class, given its path.
unsafe fn dump(path: &str) {
    let Some(c) = ue::find(path) else { return log("  not found") };
    for m in c.children() {
        let kind = m.class().name();
        if kind == "Function" {
            let p: Vec<String> = m.children().map(|p| format!("{} {}", p.class().name(), p.name())).collect();
            log(&format!("  fn {}({})", m.name(), p.join(", ")));
        } else {
            log(&format!("  {} {} @{:#x}", kind, m.name(), *((m.0 + 0x44) as *const i32)));
        }
    }
}

/// Logs a widget and everything under it, with its text and layout.
unsafe fn tree(w: Obj, depth: usize) {
    let mut extra = String::new();
    if let Some(mut t) = w.is_a("TextBlock").then(|| w.call("GetText", &[])).flatten() {
        if let Some(t) = t.out::<[u8; 24]>("ReturnValue") { extra = format!(" {:?}", ue::text_to_string(t)); }
    }
    let slot = w.get::<usize>("Slot").unwrap_or(0);
    if slot != 0 && Obj(slot).is_a("CanvasPanelSlot") {
        let d: [f32; 10] = Obj(slot).get("LayoutData").unwrap_or_default();
        extra += &format!(" offsets {:?} anchors {:?} align {:?}", &d[..4], &d[4..8], &d[8..]);
    }
    if w.is_a("Image") {
        let b: [u8; 0x88] = w.get("Brush").unwrap_or([0; 0x88]);
        let r = usize::from_le_bytes(b[0x48..0x50].try_into().unwrap());
        let f = |i: usize| f32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        extra += &format!(" brush {} size {}x{} drawas {} tint {:?}", if r == 0 { "none".into() } else { Obj(r).name() }, f(8), f(12), b[0x6c], w.get::<[f32; 4]>("ColorAndOpacity"));
    }
    if w.is_a("TextBlock") { let f: [u8; 0x50] = w.get("Font").unwrap_or([0; 0x50]); extra += &format!(" size {}", i32::from_le_bytes(f[0x48..0x4c].try_into().unwrap())); }
    if slot != 0 && !Obj(slot).is_a("CanvasPanelSlot") { extra += &format!(" pad {:?} align {:?},{:?}", Obj(slot).get::<[f32; 4]>("Padding"), Obj(slot).get::<u8>("HorizontalAlignment"), Obj(slot).get::<u8>("VerticalAlignment")); }
    let d: [f32; 2] = w.call("GetDesiredSize", &[]).and_then(|mut r| r.out("ReturnValue")).unwrap_or_default();
    extra += &format!(" wants {}x{}", d[0], d[1]);
    log(&format!("{}{} {} vis {:?}{extra}", "  ".repeat(depth), w.class().name(), w.name(), w.get::<u8>("Visibility")));
    let n: i32 = w.is_a("PanelWidget").then(|| w.call("GetChildrenCount", &[])).flatten().and_then(|mut r| r.out("ReturnValue")).unwrap_or(0);
    for i in 0..n {
        let c: usize = w.call("GetChildAt", &[("Index", raw(&i))]).and_then(|mut r| r.out("ReturnValue")).unwrap_or(0);
        if c != 0 { tree(Obj(c), depth + 1) }
    }
}

#[link(name = "user32")]
extern "system" { fn PostMessageW(w: usize, msg: u32, wp: usize, lp: isize) -> i32; }

unsafe fn key(vk: usize) {
    let Some(w) = crate::ui::window() else { return log("no window") };
    PostMessageW(w, 0x100, vk, 1);
    PostMessageW(w, 0x101, vk, 0xC000_0001);
}
