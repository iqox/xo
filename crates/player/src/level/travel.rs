use xo_config::WorldName;
use xo_protocol::{DISCONNECT_NOT_ALLOWED, Disconnect, GamePacket, PlayerList, Text};

use super::atlas::{Order, Report, Stage, Traveller};
use super::compass_packet;
use super::copies::Asker;
use super::orders::Events;
use super::speech::JournalEntry;
use super::{Level, LevelEvent, Member, MemberState, PlayerId, push_packets, remove_actor};
use crate::fact::{Fact, News};
use crate::hunger::FULL_FOOD;
use crate::module::Decision;
use crate::record::PlayerRecord;
use crate::session::{PlaySession, PlaySettings, Pose};

impl Level {
    pub fn follow(&mut self, order: Order, out: &mut Events) {
        self.settle(out, |level, out| match order {
            Order::Arrive(traveller) => level.arrive(*traveller, out),
            Order::Deliver(id, event) => {
                let is_last = matches!(event, LevelEvent::Kick(_));
                if level.members.contains_key(&id) {
                    out.push((id, event));
                    if is_last {
                        level.remove(id, out);
                    }
                }
            }
            Order::Leave(id) => {
                level.remove(id, out);
            }
            Order::Send(id, world) => level.depart(id, world, out),
            Order::Run(line) => {
                let replies = level.run(super::Caller::Console, &line, out);
                level.journal.push(JournalEntry::Answered(replies));
            }
            Order::SetOperators(operators) => level.set_operators(operators, out),
            Order::SetWorlds(worlds) => {
                level.atlas.open = worlds;
                level.send_waiting();
            }
            Order::LoseCopy(copy, reason) => level.lose_copy(&copy, reason),
            Order::Hear(notes) => level.receive_notes(notes),
            Order::Close(reason) => level.shut(reason.as_ref(), out),
        });
    }

    pub fn hear_from(&mut self, world: &WorldName, report: Report, out: &mut Events) {
        self.settle(out, |level, out| match report {
            Report::Returned(traveller) => level.pass_on(*traveller, out),
            Report::Left(id) => level.finish_leaving(id, out),
            Report::Kept(id, record) => level.store_record(id, *record),
            Report::Asked(id, request) => {
                let replies = level.run(super::Caller::Player(id), &request.line, out);
                level.answer_command(id, *request, replies, out);
            }
            Report::OpenCopy(copy) => level.order_copy(copy, Asker::World(world.clone())),
            Report::CloseCopy(copy) => level.end_copy(&copy),
            Report::Notified(world, notes) => level.pass_notes(world.as_ref(), notes),
            Report::Arrived(id) => level.hear_of_arrival(id, world),
            Report::Failed => level.close_world(world),
            Report::Stopped => level.stop_requested = true,
        });
    }

    pub(super) fn send_to(&mut self, id: PlayerId, world: &WorldName) -> bool {
        let is_asked = self.copies.is_asked(world);
        let is_known = is_asked || world.is_main() || self.atlas.open.contains(world);
        let Some(member) = self.members.get(&id).filter(|_| is_known) else {
            return false;
        };
        if Self::is_puppet(id) || member.leaves_at.is_some() {
            return false;
        }
        match &member.state {
            MemberState::Playing(_) if *world != self.atlas.name => {
                self.atlas.departures.retain(|(leaving, _)| *leaving != id);
                self.copies.stop_waiting(id);
                if is_asked {
                    self.copies.wait(id, world);
                } else {
                    self.atlas.departures.push((id, world.clone()));
                }
                true
            }
            MemberState::Away {
                world: from,
                is_leaving: false,
            } if from != world => {
                let from = from.clone();
                self.copies.stop_waiting(id);
                if is_asked {
                    self.copies.wait(id, world);
                    return true;
                }
                self.dispatch(from, Order::Send(id, world.clone()));
                true
            }
            _ => false,
        }
    }

    pub(super) fn send_departures(&mut self, out: &mut Events) {
        let departures = std::mem::take(&mut self.atlas.departures);
        if departures.is_empty() {
            return;
        }
        for (id, world) in departures {
            self.depart(id, world, out);
        }
        self.report(out);
    }

    pub(super) fn depart(&mut self, id: PlayerId, destination: WorldName, out: &mut Events) {
        let is_known = !self.is_main() || self.atlas.open.contains(&destination);
        if Self::is_puppet(id) || destination == self.atlas.name {
            return;
        }
        if !is_known {
            return self.fail_errand(id);
        }
        let member = self.members.get(&id);
        if member.is_some_and(|member| matches!(member.state, MemberState::Spawning { .. })) {
            self.atlas.departures.retain(|(leaving, _)| *leaving != id);
            self.atlas.departures.push((id, destination));
            return;
        }
        self.revive(id, out);
        let mut packets = Vec::new();
        let playing = self
            .members
            .values()
            .filter(|member| member.session().is_some());
        let listed = playing.map(|member| member.profile.uuid).collect();
        let Some(Member {
            state: MemberState::Playing(session),
            forms,
            kept,
            visible,
            visible_things,
            profile,
            latency,
            camera,
            ..
        }) = self.members.get_mut(&id)
        else {
            return;
        };
        forms.close(&mut packets);
        camera.release(&mut packets);
        session.close_menu(&self.world, &mut packets);
        session.close_container(
            &mut self.world,
            &mut self.containers,
            &mut self.dropped,
            None,
            &mut packets,
        );
        kept.get_or_insert_with(|| session.record());
        session.clear_effects(&mut packets);
        session.clear_cooldowns(&mut packets);
        if session.food() < FULL_FOOD {
            session.set_food(FULL_FOOD, &mut packets);
        }
        if session.has_experience() {
            session.show_experience(0, 0.0, &mut packets);
        }
        session.set_burning(false, &mut packets);
        session.extinguish(&mut packets);
        session.get_up(&self.world, &mut packets);
        session.show_hud(&mut packets);
        session.show_sidebar(None, &mut packets);
        session.show_boss_bar(None, &mut packets);
        let seen = visible.iter().chain(visible_things.iter());
        packets.extend(seen.map(|id| GamePacket::RemoveActor(remove_actor(*id))));
        packets.push(GamePacket::PlayerList(PlayerList::Remove(listed)));
        session.settle_radius(&mut packets);
        let stage = Stage::Playing {
            chunk_radius: session.chunks().radius(),
            sees_death_screen: session.sees_death_screen(),
            pose: session.pose(),
        };
        let (profile, latency) = (profile.clone(), *latency);
        self.scores.hide_from(id, &mut packets);
        push_packets(id, packets, out);
        let Some(record) = self.vacate(id, false, out) else {
            return;
        };
        self.request_save();
        self.forward(Traveller {
            id,
            profile,
            record,
            latency,
            stage,
            destination,
            is_return: false,
        });
    }

    fn forward(&mut self, traveller: Traveller) {
        if !self.is_main() {
            self.atlas
                .reports
                .push(Report::Returned(Box::new(traveller)));
            return;
        }
        self.start_errand(traveller.id);
        let mut member = self.member(traveller.profile.clone(), Some(traveller.record.clone()));
        let world = traveller.destination.clone();
        member.state = MemberState::Away {
            world: world.clone(),
            is_leaving: false,
        };
        self.members.insert(traveller.id, member);
        self.dispatch(world, Order::Arrive(Box::new(traveller)));
    }

    fn pass_on(&mut self, mut traveller: Traveller, out: &mut Events) {
        let id = traveller.id;
        self.store_record(id, traveller.record.clone());
        let is_staying = |member: &Member| member.away_in().is_some() && !member.is_leaving();
        if !self.members.get(&id).is_some_and(is_staying) {
            return self.finish_leaving(id, out);
        }
        self.start_errand(id);
        if self.atlas.open.contains(&traveller.destination) {
            return self.forward(traveller);
        }
        self.members.remove(&id);
        traveller.destination = self.atlas.name.clone();
        self.arrive(traveller, out);
    }

    fn arrive(&mut self, traveller: Traveller, out: &mut Events) {
        let is_back = traveller.stage != Stage::Connecting && self.is_home(&traveller.record);
        if !traveller.is_return && !is_back {
            let decision = self.modules.admit(&traveller.profile);
            self.note_failures();
            if let Decision::Refuse(reason) = decision {
                return self.turn_back(traveller, reason, out);
            }
        }
        let mut member = self.member(traveller.profile, Some(traveller.record));
        member.latency = traveller.latency;
        match traveller.stage {
            Stage::Connecting => self.start_spawn(traveller.id, member, out),
            Stage::Playing {
                chunk_radius,
                sees_death_screen,
                pose,
            } => {
                self.settle_in(traveller.id, member, chunk_radius, pose, out);
                if let Some(session) = self.session_mut(traveller.id).filter(|_| sees_death_screen)
                {
                    session.open_death_screen();
                }
            }
        }
    }

    fn turn_back(&mut self, mut traveller: Traveller, reason: String, out: &mut Events) {
        let id = traveller.id;
        let origin = traveller
            .record
            .world
            .clone()
            .unwrap_or_else(WorldName::main);
        let is_here = origin == self.atlas.name;
        if self.is_main() && !self.atlas.open.contains(&origin) {
            let reason = Disconnect::new(DISCONNECT_NOT_ALLOWED, &reason);
            out.push((id, LevelEvent::Kick(reason)));
            return;
        }
        if !reason.is_empty() && traveller.stage != Stage::Connecting {
            self.tell(id, Text::System(reason), out);
        }
        traveller.is_return = true;
        traveller.destination = if is_here { WorldName::main() } else { origin };
        self.forward(traveller);
    }

    fn settle_in(
        &mut self,
        id: PlayerId,
        mut member: Member,
        chunk_radius: i32,
        pose: Pose,
        out: &mut Events,
    ) {
        let settings = PlaySettings {
            runtime_id: id,
            game_mode: self.settings.game_mode,
            position: self.settings.position,
            chunk_radius,
            max_chunk_radius: self.settings.max_chunk_radius,
        };
        let record = self.starting_record(&member);
        let mut session = PlaySession::with_record(settings, &self.catalog, record);
        let is_operator = self.is_operator(&member);
        session.set_operator(is_operator);
        session.keep_pose(pose);
        let mut packets = Vec::new();
        session.enter(&mut packets);
        packets.push(GamePacket::AvailableCommands(
            self.command_list(is_operator),
        ));
        packets.push(self.shown_time());
        packets.push(compass_packet(self.settings.position));
        packets.extend(self.weather.packets());
        push_packets(id, packets, out);
        member.state = MemberState::Playing(Box::new(session));
        member.touched = true;
        self.members.insert(id, member);
        self.announce(id, false, out);
        self.facts.push_back(News::Of(id, Fact::Joined));
        self.note_arrival(id);
    }

    pub(super) fn let_in(&mut self, id: PlayerId, member: Member, out: &mut Events) {
        let world = member
            .record
            .as_ref()
            .and_then(|record| record.world.clone());
        match (world, member.record.clone()) {
            (Some(destination), Some(record)) if self.atlas.open.contains(&destination) => {
                self.forward(Traveller {
                    id,
                    profile: member.profile,
                    record,
                    latency: member.latency,
                    stage: Stage::Connecting,
                    destination,
                    is_return: false,
                });
            }
            _ => self.start_spawn(id, member, out),
        }
    }

    pub(super) fn seat(&mut self, id: PlayerId, out: &mut Events) {
        let Some(mut member) = self.members.remove(&id) else {
            return;
        };
        let mut others = self.members.values().filter(|other| other.is_leaving());
        if others.any(|other| other.profile.same_account(&member.profile)) {
            self.members.insert(id, member);
            self.atlas.held.push(id);
            return;
        }
        let unsaved = self.unsaved.get(&member.profile.account());
        member.record = unsaved.map(|(_, record)| record.clone());
        if member.record.is_some() {
            self.let_in(id, member, out);
        } else {
            self.members.insert(id, member);
            self.waiting.push_back(id);
        }
    }

    pub(super) fn finish_leaving(&mut self, id: PlayerId, out: &mut Events) {
        if self
            .members
            .get(&id)
            .is_some_and(|member| member.away_in().is_some())
        {
            self.members.remove(&id);
        }
        for id in std::mem::take(&mut self.atlas.held) {
            self.seat(id, out);
        }
    }

    fn store_record(&mut self, id: PlayerId, record: PlayerRecord) {
        let member = self.members.get_mut(&id);
        let Some(member) = member.filter(|member| member.away_in().is_some()) else {
            return;
        };
        member.record = Some(record.clone());
        self.revision += 1;
        let account = member.profile.account();
        self.unsaved.insert(account, (self.revision, record));
        self.request_save();
    }

    pub(super) fn is_main(&self) -> bool {
        self.atlas.name.is_main()
    }

    pub(super) fn is_home(&self, record: &PlayerRecord) -> bool {
        match &record.world {
            Some(world) => *world == self.atlas.name,
            None => self.is_main(),
        }
    }
}
