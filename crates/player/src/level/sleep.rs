use xo_protocol::{GameMode, GamePacket, Text};

use super::{Level, LevelEvent, MemberState, PlayerId, chunk_of, push_packets};
use crate::bed::{Bed, Bedroom, lying_on};
use crate::record::Home;
use crate::session::PlaySession;

const HOME_MISSING: &str = "%tile.bed.notValid";
const HOME_DISTANCE: f32 = 3.0;

type Events = Vec<(PlayerId, LevelEvent)>;

impl Level {
    #[must_use]
    pub fn bed(&self, position: [i32; 3]) -> Option<Bed> {
        let bed = self.bedroom().bed(position)?;
        let mut members = self.members.iter();
        let sleeper = members.find_map(|(id, member)| {
            let session = member.session()?;
            (session.bed() == Some(bed.head)).then_some(*id)
        });
        Some(Bed { sleeper, ..bed })
    }

    fn bedroom(&self) -> Bedroom<'_> {
        Bedroom {
            world: &self.world,
            palette: &self.catalog.blocks,
            shapes: &self.catalog.collision,
        }
    }

    pub(super) fn lay_down(&mut self, id: PlayerId, position: [i32; 3], out: &mut Events) -> bool {
        let Some(bed) = self.bed(position).filter(|bed| bed.sleeper.is_none()) else {
            return false;
        };
        let can_sleep = |session: &PlaySession| {
            session.is_alive()
                && session.bed().is_none()
                && !session.is_frozen()
                && session.game_mode() != GameMode::Spectator
        };
        let Some(member) = self.members.get_mut(&id) else {
            return false;
        };
        let MemberState::Playing(session) = &mut member.state else {
            return false;
        };
        if !can_sleep(session) {
            return false;
        }
        let mut packets = Vec::new();
        session.lie_down(bed.head, &mut packets);
        member.touched = true;
        push_packets(id, packets, out);
        true
    }

    pub(super) fn wake(&mut self, id: PlayerId, out: &mut Events) {
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        let MemberState::Playing(session) = &mut member.state else {
            return;
        };
        if session.bed().is_none() {
            return;
        }
        let mut packets = Vec::new();
        session.get_up(&self.world, &mut packets);
        member.touched = true;
        push_packets(id, packets, out);
    }

    pub(super) fn settle_at_bed(&mut self, id: PlayerId, position: [i32; 3]) -> bool {
        let Some(bed) = self.bed(position) else {
            return false;
        };
        let place = self.bedroom().place_beside(bed);
        let home = Home {
            world: self.atlas.name.clone(),
            position: place.unwrap_or(lying_on(bed.head)),
            bed: Some(bed.head),
        };
        let Some(session) = self.session_mut(id) else {
            return false;
        };
        let is_known = session
            .home_in(&home.world)
            .is_some_and(|known| known.bed == home.bed);
        session.settle_at(home);
        !is_known
    }

    pub(super) fn respawn_of(&self, session: &PlaySession) -> [f32; 3] {
        let home = || {
            let home = session.home_in(&self.atlas.name)?;
            match home.bed {
                Some(bed) if self.world.is_loaded(chunk_of(lying_on(bed))) => {
                    self.place_at_bed(bed)
                }
                _ => Some(home.position),
            }
        };
        session
            .respawn_point()
            .or_else(home)
            .unwrap_or(self.settings.position)
    }

    pub(super) fn sleeps_at_home(&self, id: PlayerId) -> bool {
        self.player(id).is_some_and(|session| {
            let home = session.home_in(&self.atlas.name);
            session.respawn_point().is_none() && home.is_some_and(|home| home.bed.is_some())
        })
    }

    pub(super) fn tend_beds(&mut self, out: &mut Events) {
        let mut gone = Vec::new();
        let mut returning = Vec::new();
        for (&id, member) in &self.members {
            let Some(session) = member.session() else {
                continue;
            };
            if session
                .bed()
                .is_some_and(|bed| self.bedroom().bed(bed).is_none())
            {
                gone.push(id);
            }
            if session.returns_to_bed() && session.is_alive() {
                returning.push(id);
            }
        }
        for id in gone {
            self.wake(id, out);
        }
        for id in returning {
            self.check_home(id, out);
        }
    }

    pub(super) fn check_home(&mut self, id: PlayerId, out: &mut Events) {
        let Some(session) = self.player(id).filter(|session| session.returns_to_bed()) else {
            return;
        };
        let Some((home, bed)) = session
            .home_in(&self.atlas.name)
            .and_then(|home| Some((home.position, home.bed?)))
        else {
            return;
        };
        if !self.world.is_loaded(chunk_of(lying_on(bed))) {
            return;
        }
        let position = session.position();
        let place = self.place_at_bed(bed);
        let spawn = self.settings.position;
        let is_waiting = is_near(position, home) || position == spawn;
        if let Some(session) = self.session_mut(id) {
            session.return_to_bed(false);
            if place.is_none() {
                session.settle_at(None);
            }
        }
        if place.is_none() {
            let missing = Text::Translation {
                key: HOME_MISSING,
                parameters: Vec::new(),
            };
            push_packets(id, vec![GamePacket::Text(missing)], out);
        }
        let place = place.unwrap_or(spawn);
        if is_waiting && place != position {
            self.move_player(id, place, out);
        }
    }

    fn place_at_bed(&self, bed: [i32; 3]) -> Option<[f32; 3]> {
        let bedroom = self.bedroom();
        let bed = bedroom.bed(bed)?;
        bedroom.place_beside(bed)
    }
}

fn is_near(position: [f32; 3], place: [f32; 3]) -> bool {
    let mut axes = position.iter().zip(place);
    axes.all(|(axis, other)| (axis - other).abs() <= HOME_DISTANCE)
}
