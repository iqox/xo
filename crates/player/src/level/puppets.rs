use std::time::Duration;

use xo_protocol::{
    GameMode, GamePacket, INPUT_MISSED_SWING, INPUT_START_JUMPING, INPUT_START_SNEAKING,
    INPUT_START_SPRINTING, INPUT_STOP_SNEAKING, INPUT_STOP_SPRINTING, InventoryTransaction,
    PlayerAuthInput,
};

use super::attack::reach_of;
use super::control::is_inside;
use super::{
    Level, LevelEvent, Member, MemberState, PlayerId, PlayerProfile, TICKS_PER_SECOND, chunk_of,
    eyes,
};
use crate::dropped_item::Terrain;
use crate::effect::Effect;
use crate::fact::{Fact, News};
use crate::puppet::{
    FIRST_PUPPET_ID, Gait, MAX_PUPPETS, Puppet, PuppetError, Sight, Steering, Strings,
};
use crate::record::PlayerRecord;
use crate::session::{PLAYER_HEIGHT, PlaySession, PlaySettings};

const PUPPET_CHUNK_RADIUS: i32 = 2;
const PUPPET_UUID: [u8; 8] = *b"xo\0\0\0\0\x80\0";

type Events = Vec<(PlayerId, LevelEvent)>;

impl Level {
    #[must_use]
    pub const fn is_puppet(id: PlayerId) -> bool {
        id >= FIRST_PUPPET_ID
    }

    pub(super) fn add_puppet(
        &mut self,
        puppet: Puppet,
        out: &mut Events,
    ) -> Result<PlayerId, PuppetError> {
        if puppet.name.is_empty() {
            return Err(PuppetError::NoName);
        }
        if self.closed || self.puppets.len() >= MAX_PUPPETS {
            return Err(PuppetError::TooMany);
        }
        let position = puppet.position.unwrap_or(self.settings.position);
        if !is_inside(position) {
            return Err(PuppetError::Misplaced);
        }
        let id = FIRST_PUPPET_ID + self.last_puppet;
        self.last_puppet += 1;
        let strings = Strings::new(&puppet, position);
        let mut uuid = [0; 16];
        uuid[..8].copy_from_slice(&PUPPET_UUID);
        uuid[8..].copy_from_slice(&id.to_be_bytes());
        let profile = PlayerProfile {
            name: puppet.name,
            uuid,
            xuid: String::new(),
            play_fab_id: String::new(),
            skin: puppet.skin,
        };
        let mut session = PlaySession::with_record(
            PlaySettings {
                runtime_id: id,
                game_mode: GameMode::Survival,
                position,
                chunk_radius: PUPPET_CHUNK_RADIUS,
                max_chunk_radius: PUPPET_CHUNK_RADIUS,
            },
            &self.catalog,
            PlayerRecord {
                position,
                rotation: [0.0, puppet.yaw, puppet.yaw],
                ..PlayerRecord::default()
            },
        );
        session.watch_from_here(PUPPET_CHUNK_RADIUS);
        let mut member = self.member(profile, None);
        member.state = MemberState::Playing(Box::new(session));
        member.touched = true;
        member.name_tag.name = puppet.name_tag;
        let delay = u32::try_from(strings.delay).unwrap_or_default();
        member.latency = Some(Duration::from_secs(1) / TICKS_PER_SECOND * delay);
        self.members.insert(id, member);
        self.puppets.insert(id, strings);
        self.announce(id, false, out);
        self.facts.push_back(News::Of(id, Fact::Joined));
        Ok(id)
    }

    pub(super) fn steer(&mut self, id: PlayerId, steering: Steering) -> bool {
        let strings = self.puppets.get_mut(&id);
        strings.map(|strings| strings.steer(steering)).is_some()
    }

    pub(super) fn click(&mut self, id: PlayerId) -> bool {
        self.puppets.get_mut(&id).map(Strings::click).is_some()
    }

    pub(super) fn reach_puppets(&mut self, first: usize, out: &mut Events) {
        if self.last_puppet == 0 || first >= out.len() {
            return;
        }
        for (id, event) in out.split_off(first) {
            if !Self::is_puppet(id) {
                out.push((id, event));
                continue;
            }
            let (Some(strings), LevelEvent::Packets(packets)) = (self.puppets.get_mut(&id), event)
            else {
                continue;
            };
            for packet in packets {
                if let GamePacket::SetActorMotion(motion) = packet
                    && motion.runtime_id == id
                {
                    strings.push(self.ticks, motion.velocity);
                }
            }
        }
    }

    pub(super) fn move_puppets(&mut self, out: &mut Events) {
        let ids: Vec<PlayerId> = self.puppets.keys().copied().collect();
        for id in ids {
            let Some((mut input, clicks)) = self.pull(id) else {
                continue;
            };
            let target = clicks.then(|| self.aimed(id, &input)).flatten();
            if clicks && target.is_none() {
                input.flags |= 1 << INPUT_MISSED_SWING;
            }
            self.receive(id, GamePacket::PlayerAuthInput(Box::new(input)), out);
            let held = self
                .player(id)
                .map(|session| session.inventory().held_slot());
            if let (Some(target), Some(held)) = (target, held) {
                let attack = InventoryTransaction::Attack {
                    target,
                    hotbar_slot: held.into(),
                };
                self.receive(id, GamePacket::InventoryTransaction(attack), out);
            }
            if self.members.get(&id).is_some_and(|member| member.swung) {
                self.facts.push_back(News::Of(id, Fact::Swung));
            }
        }
    }

    fn pull(&mut self, id: PlayerId) -> Option<(PlayerAuthInput, bool)> {
        let strings = self.puppets.get_mut(&id)?;
        let orders = strings.take_orders();
        let push = strings.take_push(self.ticks);
        let session = self.members.get(&id).and_then(Member::session)?;
        let walker = &mut strings.walker;
        walker.follow(session.position());
        if !session.is_alive()
            || session.is_frozen()
            || !self.world.is_loaded(chunk_of(session.position()))
        {
            walker.stop();
            return None;
        }
        if let Some(velocity) = push {
            walker.push(velocity);
        }
        let terrain = Terrain {
            world: &self.world,
            blocks: &self.catalog.blocks,
            collision: &self.catalog.collision,
        };
        let was = session.pose();
        let mut steering = orders.steering;
        steering.sneak |= was.sneaking && !walker.has_room(&terrain, PLAYER_HEIGHT);
        steering.sprint &= steering.forward > 0.0 && !steering.sneak;
        let gait = Gait {
            steering,
            speed: session.speed(),
            jump_level: f32::from(session.effect_level(Effect::JumpBoost)),
            falls_slowly: session.effect_level(Effect::SlowFalling) > 0,
            height: session.pose().height(),
        };
        let has_jumped = walker.advance(&terrain, gait);
        let flags = [
            (INPUT_START_JUMPING, has_jumped),
            (INPUT_START_SPRINTING, steering.sprint && !was.sprinting),
            (INPUT_STOP_SPRINTING, !steering.sprint && was.sprinting),
            (INPUT_START_SNEAKING, steering.sneak && !was.sneaking),
            (INPUT_STOP_SNEAKING, !steering.sneak && was.sneaking),
        ];
        let set = flags.iter().filter(|(_, is_set)| *is_set);
        let input = PlayerAuthInput {
            flags: set.fold(0, |flags, (flag, _)| flags | 1 << flag),
            pitch: steering.pitch,
            yaw: steering.yaw,
            head_yaw: steering.yaw,
            position: eyes(walker.position()),
            tick: self.ticks,
            use_item: None,
            stack_request: None,
            block_actions: Vec::new(),
        };
        Some((input, orders.clicks))
    }

    fn aimed(&self, id: PlayerId, input: &PlayerAuthInput) -> Option<PlayerId> {
        let member = self.members.get(&id)?;
        let session = member.session()?;
        let delay = self.puppets.get(&id)?.delay;
        let reach = reach_of(session, self.combat?);
        let sight = Sight::new(input.position, [input.pitch, input.yaw], reach);
        let seen = member.visible.iter().filter_map(|&target| {
            let session = self.player(target).filter(|session| session.is_alive())?;
            let height = session.pose().height();
            let distance = sight.distance_to(session.position_before(delay), height)?;
            Some((distance, target))
        });
        let (distance, target) = seen.min_by(|(one, _), (other, _)| one.total_cmp(other))?;
        let terrain = Terrain {
            world: &self.world,
            blocks: &self.catalog.blocks,
            collision: &self.catalog.collision,
        };
        (!sight.is_blocked(&terrain, distance)).then_some(target)
    }
}
