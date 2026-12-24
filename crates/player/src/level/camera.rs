use std::collections::BTreeMap;

use xo_protocol::{Easing, GameMode, GamePacket, ShakeKind};

use super::control::PlayerControl;
use super::{Level, LevelEvent, Member, PlayerId, push_packets};
use crate::camera::{Camera, CameraView, Fade, InputLock, Scene};
use crate::fact::{Fact, News};

const EYES_BELOW_TOP: f32 = 0.18;
const FARTHEST_SPECTATOR: f32 = 32.0;

impl Level {
    pub(super) fn tick_cameras(
        &mut self,
        views: &mut BTreeMap<PlayerId, Vec<GamePacket>>,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        let used = self.members.iter();
        let used = used.filter(|(_, member)| member.camera.is_used());
        let ids: Vec<PlayerId> = used.map(|(id, _)| *id).collect();
        for id in ids {
            let is_alive = self.player(id).is_some_and(|session| session.is_alive());
            let Some(member) = self.members.get_mut(&id) else {
                continue;
            };
            let mut camera = std::mem::take(&mut member.camera);
            let watched = camera.watched();
            let mut packets = Vec::new();
            let has_returned = if is_alive {
                camera.forget_shake(self.ticks);
                camera.advance(self.ticks, |other| self.eyes_of(other), &mut packets)
            } else {
                let was_playing = camera.is_playing();
                camera.release(&mut packets);
                was_playing
            };
            if has_returned {
                self.facts.push_back(News::Of(id, Fact::CameraReturned));
            }
            self.show_watched([watched, camera.watched()]);
            self.carry_spectator(id, &camera, out);
            if let Some(member) = self.members.get_mut(&id) {
                member.camera = camera;
            }
            if !packets.is_empty() {
                views.entry(id).or_default().extend(packets);
            }
        }
    }

    fn eyes_of(&self, id: PlayerId) -> Option<CameraView> {
        let session = self.player(id).filter(|session| session.is_alive())?;
        let [x, y, z] = session.position();
        let [pitch, _, yaw] = session.rotation();
        let eyes = [x, y + session.pose().height() - EYES_BELOW_TOP, z];
        Some(CameraView::at(eyes).turned(pitch, yaw))
    }

    fn show_watched(&mut self, [before, now]: [Option<PlayerId>; 2]) {
        if before == now {
            return;
        }
        for id in [before, now].into_iter().flatten() {
            if let Some(member) = self.members.get_mut(&id) {
                member.reappears = true;
                member.touched = true;
            }
        }
    }

    fn carry_spectator(
        &mut self,
        id: PlayerId,
        camera: &Camera,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        let target = camera.target().and_then(|target| self.player(target));
        let (Some(target), Some(session)) = (target, self.player(id)) else {
            return;
        };
        let (from, to) = (session.position(), target.position());
        let is_far = (0..3).any(|axis| (from[axis] - to[axis]).abs() > FARTHEST_SPECTATOR);
        if is_far && session.game_mode() == GameMode::Spectator {
            self.move_player(id, to, out);
        }
    }
}

impl PlayerControl<'_> {
    pub fn play_scene(&mut self, scene: Scene) -> bool {
        let now = self.level.ticks;
        let is_ready = scene.is_valid()
            && !Level::is_puppet(self.id)
            && self.session().is_some_and(|session| session.is_alive());
        if !is_ready {
            return false;
        }
        let watched = self.watched();
        self.film(|camera, _| camera.play(scene, now));
        self.level.show_watched([watched, None]);
        true
    }

    #[must_use]
    pub fn is_in_scene(&self) -> bool {
        let member = self.level.members.get(&self.id);
        member.is_some_and(|member| member.camera.is_playing())
    }

    pub fn release_camera(&mut self) -> &mut Self {
        let watched = self.watched();
        self.film(Camera::release);
        self.level.show_watched([watched, None]);
        self
    }

    pub fn fade(&mut self, fade: Fade) -> &mut Self {
        self.send(fade.packet())
    }

    pub fn zoom(&mut self, degrees: f32, ticks: u64, easing: Easing) -> &mut Self {
        self.film(|camera, out| camera.zoom(degrees, ticks, easing, out))
    }

    pub fn shake_camera(&mut self, kind: ShakeKind, intensity: f32, ticks: u64) -> &mut Self {
        let now = self.level.ticks;
        self.film(|camera, out| camera.shake(kind, intensity, ticks, now, out))
    }

    pub fn lock_input(&mut self, locks: &[InputLock]) -> &mut Self {
        self.film(|camera, out| camera.lock(locks, out))
    }

    pub fn unlock_input(&mut self) -> &mut Self {
        self.film(Camera::unlock)
    }

    fn watched(&self) -> Option<PlayerId> {
        self.level.members.get(&self.id)?.camera.watched()
    }

    fn film(&mut self, change: impl FnOnce(&mut Camera, &mut Vec<GamePacket>)) -> &mut Self {
        let member = self.level.members.get_mut(&self.id);
        if let Some(member) = member.filter(|member| Member::session(member).is_some()) {
            let mut packets = Vec::new();
            change(&mut member.camera, &mut packets);
            push_packets(self.id, packets, self.out);
        }
        self
    }
}
