//! Another player's body: a plain mesh actor using the game's own model and animations, with a name tag.
//! A second BP_Human is not used because the game keeps the player in a global and assumes there is one.
use crate::{log, ue::{self, raw, Obj}};
use serde::{Deserialize, Serialize};

pub type V3 = [f32; 3];

/// What one player looks like right now.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Pose { pub feet: V3, pub yaw: f32, pub blend: [f32; 2], pub crouch: bool, pub jump: bool }

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct Transform { rot: [f32; 4], pos: [f32; 4], scale: [f32; 4] }

pub struct Puppet { body: Obj, mesh: Obj, tag: Obj, pose: Pose, anim: &'static str, pub ch: u8, speed: f32,
    /// Where the name tag goes, above the feet: just over the top of this model.
    head: f32 }

/// A body to show a player as. Without `walk` it shares the player's skeleton, so it uses the player's own
/// movement animations and can also be this player's first-person body. `size` is relative to the player,
/// whom the game draws at 0.7; `tag` is the model's height before scaling.
pub struct Char { pub name: &'static str, mesh: &'static str, size: f32, tag: f32, walk: Option<[&'static str; 3]> }
pub const CHARS: [Char; 5] = [
    Char { name: "GIRL", mesh: "", size: 1.0, tag: 225.0, walk: None },
    Char { name: "NICKY", mesh: "/Game/Player/PlayerChild/SkeletalMesh/player_kid.player_kid", size: 1.0, tag: 225.0, walk: None },
    Char { name: "TEEN NICKY", mesh: "/Game/Player/PlayerChild/child_marginal/player_teen_marginal.player_teen_marginal", size: 1.1, tag: 225.0, walk: None },
    Char { name: "NEIGHBOR", mesh: "/Game/Sosed/Animations/neighbour_lowpoly.neighbour_lowpoly", size: 1.43, tag: 205.0, walk: Some([
        "/Game/Sosed/Animations/neighbour_lowpoly_Anim_rig_Idle.neighbour_lowpoly_Anim_rig_Idle",
        "/Game/Sosed/Animations/neighbour_lowpoly_Anim_rig_Walking.neighbour_lowpoly_Anim_rig_Walking",
        "/Game/Sosed/Animations/neighbour_lowpoly_Anim_rig_training_run.neighbour_lowpoly_Anim_rig_training_run"]) },
    // Not for choosing: the brother in Brother vs Sister.
    Char { name: "BROTHER", mesh: "/Game/Animations/HS/gameplay/set1/son/SonTiger_rig.SonTiger_rig", size: 1.43, tag: 130.0, walk: Some([
        "/Game/Animations/HS/gameplay/set1/son/boy_tiger_idle_Anim.boy_tiger_idle_Anim",
        "/Game/Animations/HS/gameplay/set1/son/boy_tiger_walk_Anim.boy_tiger_walk_Anim",
        "/Game/Animations/HS/gameplay/set1/son/boy_tiger_run_Anim.boy_tiger_run_Anim"]) },
];
/// How many of CHARS players can choose.
pub const CHOOSABLE: u8 = 4;
pub const BROTHER: u8 = 4;

/// Whether this character has its own animations, so cannot be the player's own body.
pub fn walks(ch: u8) -> bool { CHARS.get(ch as usize).is_some_and(|c| c.walk.is_some()) }

fn mesh_of(ch: u8, world: &str) -> &'static str {
    match CHARS.get(ch as usize).map(|c| c.mesh) { Some("") | None => model(world), Some(m) => m }
}

/// The game draws the player at this scale, to make the world look big. Not read from the player: just after a
/// stage loads the player is still at 1.
const PLAYER_SCALE: f32 = 0.7;

thread_local! { static OWN: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) } }

/// Shows this player's own first-person body as a character, if it shares the player's skeleton. Only the
/// model changes: the capsule, camera and speed are the game's.
pub unsafe fn wear(ch: u8) {
    let Some(p) = local_player() else { return };
    let Some(m) = p.get::<usize>("Mesh").filter(|m| *m != 0).map(Obj) else { return };
    let (who, orig) = OWN.get();
    let orig = if who == p.0 { orig } else { m.get::<usize>("SkeletalMesh").unwrap_or(0) };
    OWN.set((p.0, orig));
    let want = match CHARS.get(ch as usize) {
        Some(c) if c.walk.is_none() && !c.mesh.is_empty() => ue::load("/Script/Engine.SkeletalMesh", c.mesh).map_or(orig, |o| o.0),
        _ => orig,
    };
    // Characters on another skeleton get a body of their own (`Puppet::first_person`), so the game's is hidden from this player's camera.
    m.call("SetOwnerNoSee", &[("bNewOwnerNoSee", &[walks(ch) as u8])]);
    if want == 0 || m.get::<usize>("SkeletalMesh") == Some(want) { return }
    m.call("SetSkeletalMesh", &[("NewMesh", raw(&want)), ("bReinitPose", &[0])]);
    log(&format!("own body: {}", Obj(want).name()));
}

unsafe fn statics() -> Option<Obj> { ue::find("/Script/Engine.Default__GameplayStatics") }

pub unsafe fn local_player() -> Option<Obj> {
    let p: usize = statics()?.call("GetPlayerPawn", &[("WorldContextObject", raw(&ue::world()?.0))])?.out("ReturnValue")?;
    (p != 0 && Obj(p).is_a("Human")).then_some(Obj(p))
}

pub unsafe fn keep_running() {
    let (Some(g), Some(w)) = (statics(), ue::world()) else { return };
    let w = raw(&w.0);
    if g.call("IsGamePaused", &[("WorldContextObject", w)]).and_then(|mut r| r.out("ReturnValue")) == Some(1u8) {
        g.call("SetGamePaused", &[("WorldContextObject", w), ("bPaused", &[0])]);
        log("unpaused");
    }
}

/// Walks, crouches or jumps the local player, for tests.
pub unsafe fn drive(dir: V3, crouch: bool, jump: bool) {
    let Some(p) = local_player() else { return };
    p.call("AddMovementInput", &[("WorldDirection", raw(&dir)), ("ScaleValue", raw(&1f32)), ("bForce", &[1])]);
    if crouch { p.call("Crouch", &[]); }
    if jump { p.call("Jump", &[]); }
}

/// The local player's pose, read from the values that drive its own animation.
pub unsafe fn local_pose() -> Option<Pose> {
    let p = local_player()?;
    let pos: V3 = p.call("K2_GetActorLocation", &[])?.out("ReturnValue")?;
    let rot: V3 = p.call("K2_GetActorRotation", &[])?.out("ReturnValue")?;
    let half: f32 = Obj(p.get("CapsuleComponent")?).call("GetScaledCapsuleHalfHeight", &[])?.out("ReturnValue")?;
    let mut s = Pose { feet: [pos[0], pos[1], pos[2] - half], yaw: rot[1], ..Default::default() };
    let anim = Obj(Obj(p.get::<usize>("Mesh")?).get::<usize>("AnimScriptInstance")?);
    if anim.0 != 0 && anim.is_a("BP_HumanAnim_C") {
        s.blend = anim.get("ForwardRight")?;
        s.crouch = anim.get::<u8>("IsCrouch")? != 0;
        s.jump = anim.get::<u8>("IsJump")? != 0;
    }
    Some(s)
}

unsafe fn spawn(class: &str, root: &'static str, at: V3) -> Option<Obj> { spawn_with(ue::find(class)?, Some(root), at) }
pub unsafe fn spawn_class(class: Obj, at: V3) -> Option<Obj> { spawn_with(class, None, at) }
unsafe fn spawn_with(class: Obj, root: Option<&'static str>, at: V3) -> Option<Obj> {
    let g = statics()?;
    let t = Transform { rot: [0., 0., 0., 1.], pos: [at[0], at[1], at[2], 0.], scale: [1., 1., 1., 0.] };
    let a: usize = g.call("BeginDeferredActorSpawnFromClass", &[
        ("WorldContextObject", raw(&ue::world()?.0)), ("ActorClass", raw(&class.0)),
        ("SpawnTransform", raw(&t)), ("CollisionHandlingOverride", &[1]), // always spawn
    ])?.out("ReturnValue")?;
    if a == 0 { return None }
    if let Some(root) = root { Obj(Obj(a).get(root)?).set("Mobility", 2u8); } // movable
    g.call("FinishSpawningActor", &[("Actor", raw(&a)), ("SpawnTransform", raw(&t))])?;
    Some(Obj(a))
}

fn model(world: &str) -> &'static str {
    match world.as_bytes().get(3) {
        Some(b'2') => "/Game/Animations/HS/gameplay/set2/daughter/girl_gameplay_set_2.girl_gameplay_set_2",
        Some(b'3') => "/Game/Animations/HS/gameplay/set3/daughter/girl_firefighter_gameplay.girl_firefighter_gameplay",
        Some(b'4') => "/Game/Animations/HS/gameplay/set4/daughter/girl_set_4_gameplay.girl_set_4_gameplay",
        Some(b'5') => "/Game/Player/PlayerChild/SkeletalMesh/player_kid.player_kid",
        _ => "/Game/Animations/HS/gameplay/set1/daughter/girl_set1.girl_set1",
    }
}

impl Puppet {
    pub unsafe fn new(name: &str, pose: Pose, ch: u8) -> Option<Puppet> {
        let ch = if (ch as usize) < CHARS.len() { ch } else { 0 };
        let mesh = ue::load("/Script/Engine.SkeletalMesh", mesh_of(ch, &ue::world()?.name())).or_else(|| { log("no player model"); None })?;
        let name = crate::wide(name);
        let text: [u8; 24] = ue::find("/Script/Engine.Default__KismetTextLibrary")?
            .call("Conv_StringToText", &[("InString", raw(&ue::FStr::new(&name)))])?.out("ReturnValue")?;
        let body = spawn("/Script/Engine.SkeletalMeshActor", "SkeletalMeshComponent", pose.feet)?;
        let c = Obj(body.get("SkeletalMeshComponent")?);
        c.call("SetSkeletalMesh", &[("NewMesh", raw(&mesh.0)), ("bReinitPose", &[1])])?;
        body.call("SetActorEnableCollision", &[("bNewActorEnableCollision", &[0])]);
        // The game draws the player smaller than the models are made, so others must be too.
        let size = PLAYER_SCALE * CHARS[ch as usize].size;
        body.call("SetActorScale3D", &[("NewScale3D", raw(&[size; 3]))]);

        let tag = spawn("/Script/Engine.TextRenderActor", "TextRender", pose.feet)?;
        let t = Obj(tag.get("TextRender")?);
        t.call("K2_SetText", &[("Value", &text)]);
        t.call("SetHorizontalAlignment", &[("Value", &[1])]); // centre
        t.call("SetWorldSize", &[("Value", raw(&18f32))]);
        t.call("SetVerticalAlignment", &[("Value", &[2])]); // the bottom of the text on the point
        // Every model is shaped differently, so measure it: its highest bone, standing, plus room for the top of the head, hair or hood above that bone.
        let top = (0..c.call("GetNumBones", &[]).and_then(|mut r| r.out::<i32>("ReturnValue")).unwrap_or(0)).filter_map(|i| {
            let n: u64 = c.call("GetBoneName", &[("BoneIndex", raw(&i))])?.out("ReturnValue")?;
            // In the model's own space, which does not wait for the new scale to arrive.
            c.call("GetSocketTransform", &[("InSocketName", raw(&n)), ("TransformSpace", &[2])])?.out::<[f32; 12]>("ReturnValue").map(|t| t[6] * size)
        }).fold(0f32, f32::max);
        let head = if top > 20.0 { top + 75.0 * size } else { CHARS[ch as usize].tag * size };
        log(&format!("body {}: top bone {top:.0}, tag at {head:.0}", CHARS[ch as usize].name));
        let mut p = Puppet { body, mesh: c, tag, pose, anim: "", ch, speed: 0.0, head };
        p.update(pose, 1.0);
        Some(p)
    }

    /// This player's own body as a character the game's body cannot be: no name tag, no head in the camera's way,
    /// and sized so its neck is at the camera.
    pub unsafe fn first_person(ch: u8) -> Option<Puppet> {
        let pose = local_pose()?;
        let (eye, _) = camera()?;
        let p = Puppet::new("", pose, ch)?;
        p.tag.call("SetActorHiddenInGame", &[("bNewHidden", &[1])]);
        // The game's own body already casts this player's shadow.
        p.mesh.call("SetCastShadow", &[("NewCastShadow", &[0])]);
        let n: i32 = p.mesh.call("GetNumBones", &[]).and_then(|mut r| r.out("ReturnValue")).unwrap_or(0);
        let neck = (0..n).filter_map(|i| {
            let b: u64 = p.mesh.call("GetBoneName", &[("BoneIndex", raw(&i))])?.out("ReturnValue")?;
            let name = ue::name_text(b).to_ascii_lowercase();
            (name.contains("head") || name.contains("neck")).then_some((b, name))
        }).collect::<Vec<_>>();
        // Models name their bones differently, and a head is not always below the neck, so every such bone goes.
        let mut z = f32::MAX;
        for (b, _) in &neck {
            let h = p.mesh.call("GetSocketTransform", &[("InSocketName", raw(b)), ("TransformSpace", &[2])]).and_then(|mut r| r.out::<[f32; 12]>("ReturnValue")).map_or(f32::MAX, |t| t[6]);
            z = z.min(h);
            p.mesh.call("HideBoneByName", &[("BoneName", raw(b)), ("PhysBodyOption", &[0])]);
        }
        log(&format!("own body {}: hid {} bones, lowest at {z:.0}", CHARS[ch as usize].name, neck.len()));
        if z > 10.0 && z < f32::MAX {
            // The collar stands above the neck, so the neck goes well below the camera.
            let scale = (eye[2] - pose.feet[2] - 28.0).max(30.0) / z;
            p.body.call("SetActorScale3D", &[("NewScale3D", raw(&[scale; 3]))]);
        }
        Some(p)
    }

    /// Keeps this player's own body under the camera. Call every frame.
    pub unsafe fn follow_me(&mut self, dt: f32) {
        let Some(mut pose) = local_pose() else { return };
        // A little behind the camera, as the game's own body is, so looking down shows the body rather than its inside.
        let y = pose.yaw.to_radians();
        pose.feet[0] -= 20.0 * y.cos();
        pose.feet[1] -= 20.0 * y.sin();
        self.update(pose, dt);
    }

    /// Changes the name tag.
    pub unsafe fn rename(&self, name: &str) {
        let name = crate::wide(name);
        let Some(text) = ue::find("/Script/Engine.Default__KismetTextLibrary").and_then(|l| l.call("Conv_StringToText", &[("InString", raw(&ue::FStr::new(&name)))])).and_then(|mut r| r.out::<[u8; 24]>("ReturnValue")) else { return };
        if let Some(t) = self.tag.get::<usize>("TextRender").filter(|t| *t != 0) { Obj(t).call("K2_SetText", &[("Value", &text)]); }
    }

    /// Glides towards `to`. Call every frame.
    pub unsafe fn update(&mut self, to: Pose, dt: f32) {
        let k = 1.0 - (-dt * 15.0).exp();
        let far = (0..3).any(|i| (to.feet[i] - self.pose.feet[i]).abs() > 500.0);
        let mix = |a: f32, b: f32| if far { b } else { a + (b - a) * k };
        let was = self.pose.feet;
        for i in 0..3 { self.pose.feet[i] = mix(self.pose.feet[i], to.feet[i]) }
        for i in 0..2 { self.pose.blend[i] = mix(self.pose.blend[i], to.blend[i]) }
        let turn = (to.yaw - self.pose.yaw + 180.0).rem_euclid(360.0) - 180.0; // the short way round
        self.pose.yaw += turn * if far { 1.0 } else { k };
        if !far && dt > 0.0 {
            let v = ((self.pose.feet[0] - was[0]).powi(2) + (self.pose.feet[1] - was[1]).powi(2)).sqrt() / dt;
            self.speed += (v - self.speed) * (1.0 - (-dt * 5.0).exp());
        }

        (self.pose.crouch, self.pose.jump) = (to.crouch, to.jump);

        let c = &CHARS[self.ch as usize];
        let want = match (c.walk, to.jump, to.crouch) {
            (Some(w), _, _) => w[if self.speed < 30.0 { 0 } else if self.speed < 280.0 { 1 } else { 2 }],
            (None, true, _) => "/Game/Player/hands/player_body_Anim_rig_jump_cycle.player_body_Anim_rig_jump_cycle",
            (None, _, true) => "/Game/Player/CrouchBlendSpace.CrouchBlendSpace",
            _ => "/Game/Player/MovementBlendSpace.MovementBlendSpace",
        };
        if want != self.anim {
            self.anim = want;
            if let Some(a) = ue::load("/Script/Engine.AnimationAsset", want) {
                self.mesh.call("PlayAnimation", &[("NewAnimToPlay", raw(&a.0)), ("bLooping", &[1])]);
            } else { log(&format!("missing animation {want}")) }
        }
        if !to.jump && c.walk.is_none() {
            if let Some(a) = self.mesh.get::<usize>("AnimScriptInstance").filter(|a| *a != 0) {
                Obj(a).call("SetBlendSpaceInput", &[("InBlendInput", raw(&[self.pose.blend[0], self.pose.blend[1], 0.0]))]);
            }
        }
        // Character meshes face 90 degrees off their actor.
        place(self.body, self.pose.feet, [0.0, self.pose.yaw - 90.0, 0.0]);
        let f = self.pose.feet;
        let h = self.head;
        let head = [f[0], f[1], f[2] + if to.crouch { h * 0.7 } else { h }];
        place(self.tag, head, [0.0, yaw_to_camera(head).unwrap_or(0.0), 0.0]);
    }

    /// The right hand. Older body models name the bone differently, so without it the caller must guess.
    pub unsafe fn hand(&self) -> Option<V3> {
        let bone = crate::wide("DEF-hand_R");
        let name: u64 = ue::find("/Script/Engine.Default__KismetStringLibrary")?.call("Conv_StringToName", &[("InString", raw(&ue::FStr::new(&bone)))])?.out("ReturnValue")?;
        let there: u8 = self.mesh.call("DoesSocketExist", &[("InSocketName", raw(&name))])?.out("ReturnValue")?;
        if there == 0 { return None }
        self.mesh.call("GetSocketLocation", &[("InSocketName", raw(&name))])?.out("ReturnValue")
    }

    /// As shown right now, between the updates.
    pub fn shown(&self) -> Pose { self.pose }

    /// For the `bodies` developer command.
    pub unsafe fn describe(&self) -> String {
        let i = self.mesh.get::<usize>("AnimScriptInstance").unwrap_or(0);
        let (class, asset) = if i == 0 { (String::new(), 0) } else { (Obj(i).class().name(), Obj(i).get::<usize>("CurrentAsset").unwrap_or(0)) };
        format!("{:?} want {} instance {class} asset {}", self.pose, self.anim, if asset == 0 { "none".into() } else { Obj(asset).name() })
    }

    /// Only valid while the world it was made in is still loaded.
    pub unsafe fn destroy(self) {
        self.body.call("K2_DestroyActor", &[]);
        self.tag.call("K2_DestroyActor", &[]);
    }
}

unsafe fn place(a: Obj, pos: V3, rot: V3) {
    a.call("K2_SetActorLocationAndRotation", &[("NewLocation", raw(&pos)), ("NewRotation", raw(&rot)), ("bTeleport", &[1])]);
}

/// A camera that follows behind a body, for spectating.
pub unsafe fn follow_cam(cam: Option<Obj>, target: Pose) -> Option<Obj> {
    let c = match cam { Some(c) => c, None => spawn_class(ue::find("/Script/Engine.CameraActor")?, target.feet)? };
    let (s, co) = target.yaw.to_radians().sin_cos();
    place(c, [target.feet[0] - co * 260.0, target.feet[1] - s * 260.0, target.feet[2] + 200.0], [-22.0, target.yaw, 0.0]);
    Some(c)
}

/// Where the camera is and which way it looks.
pub unsafe fn camera() -> Option<(V3, V3)> {
    let m: usize = statics()?.call("GetPlayerCameraManager", &[("WorldContextObject", raw(&ue::world()?.0))])?.out("ReturnValue")?;
    if m == 0 { return None }
    Some((Obj(m).call("GetCameraLocation", &[])?.out("ReturnValue")?, Obj(m).call("GetCameraRotation", &[])?.out("ReturnValue")?))
}

unsafe fn yaw_to_camera(from: V3) -> Option<f32> {
    let m: usize = statics()?.call("GetPlayerCameraManager", &[("WorldContextObject", raw(&ue::world()?.0))])?.out("ReturnValue")?;
    if m == 0 { return None }
    let c: V3 = Obj(m).call("GetCameraLocation", &[])?.out("ReturnValue")?;
    Some((c[1] - from[1]).atan2(c[0] - from[0]).to_degrees())
}

pub unsafe fn game() -> Option<Obj> {
    let g: usize = statics()?.call("GetGameInstance", &[("WorldContextObject", raw(&ue::world()?.0))])?.out("ReturnValue")?;
    (g != 0).then_some(Obj(g))
}
/// The brother's difficulty (ENeighborLevel), the fourteenth byte of the game's settings.
pub unsafe fn brother() -> Option<u8> { Some(game()?.call("GetGameParams", &[])?.out::<[u8; 15]>("ReturnValue")?[0xd]) }
pub unsafe fn set_brother(level: u8) { if let Some(g) = game() { g.call("SetNeighborLevel", &[("Level", &[level])]); } }

/// Puts the local player where a save left them. False until there is a player to move.
pub unsafe fn restore(to: &Pose) -> bool {
    let Some(p) = local_player() else { return false };
    let go = || {
        if to.crouch { p.call("Crouch", &[("bClientSimulation", &[0])]); } // they may be somewhere low
        let half: f32 = Obj(p.get("CapsuleComponent")?).call("GetScaledCapsuleHalfHeight", &[])?.out("ReturnValue")?;
        let at = [to.feet[0], to.feet[1], to.feet[2] + half + 1.0];
        p.call("K2_SetActorLocation", &[("NewLocation", raw(&at)), ("bSweep", &[0]), ("bTeleport", &[1])])?;
        let c: usize = p.get("Controller")?;
        if c != 0 { Obj(c).call("SetControlRotation", &[("NewRotation", raw(&[0.0, to.yaw, 0.0f32]))]); }
        Some(())
    };
    go().is_some()
}
