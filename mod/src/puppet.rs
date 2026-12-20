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

pub struct Puppet { body: Obj, mesh: Obj, tag: Obj, pose: Pose, anim: &'static str }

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
    pub unsafe fn new(name: &str, pose: Pose) -> Option<Puppet> {
        let mesh = ue::load("/Script/Engine.SkeletalMesh", model(&ue::world()?.name())).or_else(|| { log("no player model"); None })?;
        let name = crate::wide(name);
        let text: [u8; 24] = ue::find("/Script/Engine.Default__KismetTextLibrary")?
            .call("Conv_StringToText", &[("InString", raw(&ue::FStr::new(&name)))])?.out("ReturnValue")?;
        let body = spawn("/Script/Engine.SkeletalMeshActor", "SkeletalMeshComponent", pose.feet)?;
        let c = Obj(body.get("SkeletalMeshComponent")?);
        c.call("SetSkeletalMesh", &[("NewMesh", raw(&mesh.0)), ("bReinitPose", &[1])])?;
        body.call("SetActorEnableCollision", &[("bNewActorEnableCollision", &[0])]);

        let tag = spawn("/Script/Engine.TextRenderActor", "TextRender", pose.feet)?;
        let t = Obj(tag.get("TextRender")?);
        t.call("K2_SetText", &[("Value", &text)]);
        t.call("SetHorizontalAlignment", &[("Value", &[1])]); // centre
        t.call("SetWorldSize", &[("Value", raw(&18f32))]);
        let mut p = Puppet { body, mesh: c, tag, pose, anim: "" };
        p.update(pose, 1.0);
        Some(p)
    }

    /// Glides towards `to`. Call every frame.
    pub unsafe fn update(&mut self, to: Pose, dt: f32) {
        let k = 1.0 - (-dt * 15.0).exp();
        let far = (0..3).any(|i| (to.feet[i] - self.pose.feet[i]).abs() > 500.0);
        let mix = |a: f32, b: f32| if far { b } else { a + (b - a) * k };
        for i in 0..3 { self.pose.feet[i] = mix(self.pose.feet[i], to.feet[i]) }
        for i in 0..2 { self.pose.blend[i] = mix(self.pose.blend[i], to.blend[i]) }
        let turn = (to.yaw - self.pose.yaw + 180.0).rem_euclid(360.0) - 180.0; // the short way round
        self.pose.yaw += turn * if far { 1.0 } else { k };

        (self.pose.crouch, self.pose.jump) = (to.crouch, to.jump);

        let want = match (to.jump, to.crouch) {
            (true, _) => "/Game/Player/hands/player_body_Anim_rig_jump_cycle.player_body_Anim_rig_jump_cycle",
            (_, true) => "/Game/Player/CrouchBlendSpace.CrouchBlendSpace",
            _ => "/Game/Player/MovementBlendSpace.MovementBlendSpace",
        };
        if want != self.anim {
            self.anim = want;
            if let Some(a) = ue::load("/Script/Engine.AnimationAsset", want) {
                self.mesh.call("PlayAnimation", &[("NewAnimToPlay", raw(&a.0)), ("bLooping", &[1])]);
            } else { log(&format!("missing animation {want}")) }
        }
        if !to.jump {
            if let Some(a) = self.mesh.get::<usize>("AnimScriptInstance").filter(|a| *a != 0) {
                Obj(a).call("SetBlendSpaceInput", &[("InBlendInput", raw(&[self.pose.blend[0], self.pose.blend[1], 0.0]))]);
            }
        }
        // Character meshes face 90 degrees off their actor.
        place(self.body, self.pose.feet, [0.0, self.pose.yaw - 90.0, 0.0]);
        let f = self.pose.feet;
        let head = [f[0], f[1], f[2] + if to.crouch { 150.0 } else { 215.0 }];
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
