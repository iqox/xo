use xo_protocol::{
    ACTOR_EVENT_DEATH, ACTOR_EVENT_HURT, ActorEvent, DeathInfo, GamePacket, ItemStack,
    PLAYER_ACTION_RESPAWN, RESPAWN_CLIENT_READY, RESPAWN_READY, RESPAWN_SEARCHING, Respawn,
    SOUND_BIG_FALL, SOUND_SMALL_FALL, SetActorMotion, Text, WorldSound,
};
use xo_world::MIN_Y;

use super::{
    Level, LevelEvent, Member, MemberState, PlayerId, chunk_of, push_packets, remove_actor,
};
use crate::attempt::Attempt;
use crate::combat::{Cause, Damage, Death, Harm, WITHER};
use crate::effect::Effect;
use crate::fact::{Fact, News};
use crate::module::{Author, Decision};

pub const VOID_DEPTH: f32 = 16.0;

const VOID_DAMAGE: f32 = 10.0;
const BURN_DAMAGE: f32 = 1.0;
const BIG_FALL_DAMAGE: f32 = 4.0;
const DEATH_VISIBLE_TICKS: u64 = 22;

type Events = Vec<(PlayerId, LevelEvent)>;

impl Level {
    pub(super) fn vulnerable(&self, id: PlayerId) -> bool {
        let session = self.members.get(&id).and_then(Member::session);
        session.is_some_and(|session| {
            session.is_vulnerable() && !session.vitals().is_protected(self.ticks)
        })
    }

    pub(super) fn deal_harm(&mut self, out: &mut Events) {
        let harms = std::mem::take(&mut self.harms);
        for (id, harm) in harms {
            self.harm(id, harm, out);
        }
    }

    fn is_fireproof(&self, id: PlayerId, harm: &Harm) -> bool {
        let is_fire = matches!(
            harm,
            Harm::Given {
                cause: Cause::Fire,
                ..
            } | Harm::Suffered {
                cause: Cause::Fire,
                ..
            }
        );
        let session = self.player(id);
        is_fire && session.is_some_and(|session| session.has_effect(Effect::FireResistance))
    }

    pub(super) fn harm(&mut self, id: PlayerId, harm: Harm, out: &mut Events) -> Option<Damage> {
        let (base, mut damage, is_fresh) = match harm {
            Harm::Death => {
                let is_alive = self.player(id).is_some_and(|session| session.is_alive());
                if is_alive {
                    self.end_life(id, Cause::Other(""), None, out);
                }
                return None;
            }
            _ if !self.vulnerable(id) || self.is_fireproof(id, &harm) => return None,
            Harm::Given {
                amount,
                cause,
                weapon,
                push,
            } => {
                let damage = Damage {
                    amount,
                    cause,
                    weapon,
                    is_critical: false,
                    push,
                    immunity: 0,
                };
                (None, damage, true)
            }
            Harm::Suffered {
                base,
                power,
                cause,
                weapon,
                is_critical,
                push,
            } => {
                let session = self.player(id)?;
                let opening = session.vitals().opening(base, self.ticks)?;
                let damage = Damage {
                    amount: session.resist(power - opening.already_dealt, cause),
                    cause,
                    weapon,
                    is_critical,
                    push: push.filter(|_| opening.is_fresh),
                    immunity: self.combat.map_or(0, |combat| combat.delay),
                };
                (Some(base), damage, opening.is_fresh)
            }
        };
        if let Decision::Refuse(reason) = self.judge(id, &mut damage) {
            let listener = damage.cause.attacker().unwrap_or(id);
            self.tell_refusal(listener, Some(reason), out);
            return None;
        }
        damage.amount = if damage.amount.is_finite() {
            damage.amount.max(0.0)
        } else {
            0.0
        };
        let push = damage.push.take();
        damage.push = push.filter(|push| push.iter().all(|axis| axis.is_finite()));
        let now = self.ticks;
        let session = self.session_mut(id)?;
        let health = session.vitals_mut();
        if let Some(base) = base {
            health.remember(base);
            if is_fresh {
                health.begin_immunity(now, damage.immunity);
            }
        }
        if let Some(attacker) = damage.cause.attacker().filter(|attacker| *attacker != id) {
            health.blame(attacker, now);
        }
        let survives = health.lose(damage.amount);
        let cause = damage.cause;
        if damage.amount > 0.0 {
            self.wake(id, out);
        }
        let session = self.session_mut(id)?;
        if survives {
            let mut packets = Vec::new();
            if damage.amount > 0.0 {
                packets.push(session.health_attribute());
                session.end_spent_absorption(&mut packets);
            }
            let wounded = is_fresh.then_some(ActorEvent {
                runtime_id: id,
                event: ACTOR_EVENT_HURT,
                data: 0,
            });
            packets.extend(wounded.map(GamePacket::ActorEvent));
            packets.extend(damage.push.map(|velocity| {
                GamePacket::SetActorMotion(SetActorMotion {
                    runtime_id: id,
                    velocity,
                })
            }));
            push_packets(id, packets, out);
            if let Some(wounded) = wounded {
                self.show_to_viewers(id, &GamePacket::ActorEvent(wounded), out);
            }
        }
        if is_fresh {
            self.replays.note_hurt(id);
        }
        self.facts
            .push_back(News::Of(id, Fact::Hurt(damage.clone())));
        if !survives {
            self.end_life(id, cause, damage.weapon.clone(), out);
        }
        Some(damage)
    }

    fn judge(&mut self, id: PlayerId, damage: &mut Damage) -> Decision {
        let mut modules = std::mem::take(&mut self.modules);
        let author = |id: &PlayerId| {
            let member = self.members.get(id)?;
            Some(Author {
                id: *id,
                profile: &member.profile,
                session: member.session()?,
                is_operator: self.is_operator(member),
                tick: self.ticks,
                palette: &self.catalog.blocks,
            })
        };
        let attacker = damage.cause.attacker().filter(|attacker| *attacker != id);
        let attacker = attacker.as_ref().and_then(author);
        let decision = author(&id).map_or(Decision::Allow, |victim| {
            modules.judge(victim, attacker, damage)
        });
        self.modules = modules;
        self.note_failures();
        decision
    }

    fn end_life(
        &mut self,
        id: PlayerId,
        cause: Cause,
        weapon: Option<ItemStack>,
        out: &mut Events,
    ) {
        let now = self.ticks;
        let rules = self.combat.unwrap_or_default();
        let Some(session) = self.player(id) else {
            return;
        };
        let has_room = self.dropped.room(&self.world, chunk_of(session.position())) > 0;
        let culprit = cause.attacker().or_else(|| session.vitals().culprit(now));
        let mut death = Death {
            cause,
            weapon,
            killer: culprit.filter(|killer| *killer != id && self.player(*killer).is_some()),
            message: None,
            keeps_items: rules.keeps_items,
            respawns_at_once: rules.respawns_at_once,
            drops: session.items_to_lose(),
            respawn: self.respawn_of(session),
        };
        let offered = death.respawn;
        if let Decision::Refuse(reason) = self.ask(id, Attempt::Die(&mut death)) {
            if let Some(session) = self.session_mut(id) {
                session.vitals_mut().spare();
                let health = session.health_attribute();
                push_packets(id, vec![health], out);
            }
            self.tell_refusal(id, Some(reason), out);
            return;
        }
        if !super::control::is_inside(death.respawn) {
            death.respawn = self.settings.position;
        }
        let returns_to_bed = death.respawn == offered && self.sleeps_at_home(id);
        if let Some(session) = self.session_mut(id) {
            session.return_to_bed(returns_to_bed);
        }
        self.wake(id, out);
        death.keeps_items |= !has_room;
        let respawns_at_once = death.respawns_at_once;
        self.announce_death(id, &death, out);
        self.bury(id, &mut death, out);
        self.facts
            .push_back(News::Of(id, Fact::Died(Box::new(death))));
        if respawns_at_once {
            self.revive(id, out);
        } else {
            let fallen = GamePacket::ActorEvent(ActorEvent {
                runtime_id: id,
                event: ACTOR_EVENT_DEATH,
                data: 0,
            });
            self.show_to_viewers(id, &fallen, out);
        }
    }

    fn announce_death(&mut self, id: PlayerId, death: &Death, out: &mut Events) {
        let name = self.shown_name(id);
        let (key, parameters) = match death.cause {
            Cause::Attack(killer) => {
                let killer = self.shown_name(killer);
                ("death.attack.player", vec![name, killer])
            }
            Cause::Projectile(Some(shooter)) => {
                let shooter = self.shown_name(shooter);
                ("death.attack.arrow", vec![name, shooter])
            }
            Cause::Explosion(Some(bomber)) => {
                let bomber = self.shown_name(bomber);
                ("death.attack.explosion.player", vec![name, bomber])
            }
            Cause::Explosion(None) => ("death.attack.explosion", vec![name]),
            Cause::Fire => ("death.attack.onFire", vec![name]),
            Cause::Fall => ("death.fell.accident.generic", vec![name]),
            Cause::Void => ("death.attack.outOfWorld", vec![name]),
            Cause::Other("cactus") => ("death.attack.cactus", vec![name]),
            Cause::Other("drowning") => ("death.attack.drown", vec![name]),
            Cause::Other("suffocation") => ("death.attack.inWall", vec![name]),
            WITHER => ("death.attack.wither", vec![name]),
            Cause::Projectile(None) | Cause::Other(_) => ("death.attack.generic", vec![name]),
        };
        let line = match &death.message {
            Some(message) if message.is_empty() => None,
            Some(message) => Some(Text::System(message.clone())),
            None => Some(Text::Translation {
                key,
                parameters: parameters.clone(),
            }),
        };
        if let Some(line) = line {
            self.broadcast(&line, out);
        }
        if death.respawns_at_once {
            return;
        }
        let (cause, parameters) = match &death.message {
            Some(message) => (message.clone(), Vec::new()),
            None => (key.to_owned(), parameters),
        };
        let packets = vec![
            GamePacket::Respawn(Respawn {
                position: super::eyes(death.respawn),
                state: RESPAWN_SEARCHING,
                runtime_id: id,
            }),
            GamePacket::DeathInfo(DeathInfo { cause, parameters }),
        ];
        push_packets(id, packets, out);
    }

    fn shown_name(&self, id: PlayerId) -> String {
        let name = |member: &Member| match Self::is_puppet(id) {
            true => member.name_tag().to_owned(),
            false => member.profile.name.clone(),
        };
        self.members.get(&id).map(name).unwrap_or_default()
    }

    fn bury(&mut self, id: PlayerId, death: &mut Death, out: &mut Events) {
        let now = self.ticks;
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        let MemberState::Playing(session) = &mut member.state else {
            return;
        };
        let mut packets = Vec::new();
        if death.keeps_items {
            death.drops.clear();
        } else {
            session.clear_items();
        }
        session.close_menu(&self.world, &mut packets);
        session.close_container(
            &mut self.world,
            &mut self.containers,
            &mut self.dropped,
            None,
            &mut packets,
        );
        session.stop_digging();
        let position = session.block_position();
        self.dropped.scatter(position, death.drops.clone());
        session.die(now, death.respawn, &mut packets);
        if !death.respawns_at_once {
            packets.push(session.health_attribute());
            session.open_death_screen();
        }
        push_packets(id, packets, out);
        self.show_containers();
    }

    pub(super) fn answer_dead(
        &mut self,
        id: PlayerId,
        packet: &GamePacket,
        out: &mut Events,
    ) -> bool {
        let Some(session) = self.player(id) else {
            return false;
        };
        if session.is_alive() && !session.sees_death_screen() {
            return false;
        }
        let is_alive = session.is_alive();
        match packet {
            GamePacket::Respawn(respawn) if respawn.state == RESPAWN_CLIENT_READY => {
                let ready = GamePacket::Respawn(Respawn {
                    position: super::eyes(if is_alive {
                        session.position()
                    } else {
                        session.respawn_place()
                    }),
                    state: RESPAWN_READY,
                    runtime_id: id,
                });
                push_packets(id, vec![ready], out);
            }
            GamePacket::PlayerAction(action) if action.action == PLAYER_ACTION_RESPAWN => {
                self.leave_death_screen(id, out);
            }
            _ => return !is_alive && is_ignored_when_dead(packet),
        }
        true
    }

    fn leave_death_screen(&mut self, id: PlayerId, out: &mut Events) {
        let was_alive = self.player(id).is_some_and(|session| session.is_alive());
        self.revive(id, out);
        if let Some(session) = self.session_mut(id)
            && session.close_death_screen()
            && was_alive
        {
            let mut packets = Vec::new();
            session.show_life(session.position(), &mut packets);
            push_packets(id, packets, out);
        }
    }

    pub(super) fn revive(&mut self, id: PlayerId, out: &mut Events) {
        let now = self.ticks;
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        let MemberState::Playing(session) = &mut member.state else {
            return;
        };
        if session.is_alive() {
            return;
        }
        let mut packets = Vec::new();
        session.revive(now, &mut packets);
        member.touched = true;
        member.shown = None;
        push_packets(id, packets, out);
        self.hide(id, out);
        self.check_home(id, out);
        self.facts.push_back(News::Of(id, Fact::Respawned));
    }

    pub(super) fn land(&mut self, id: PlayerId, out: &mut Events) {
        let landed = self
            .session_mut(id)
            .and_then(|session| session.take_landing());
        let harm = self
            .combat
            .zip(landed)
            .map(|(combat, blocks)| combat.harm_of_fall(blocks));
        let Some(damage) = harm.filter(|damage| *damage > 0.0) else {
            return;
        };
        let harm = Harm::Suffered {
            base: damage,
            power: damage,
            cause: Cause::Fall,
            weapon: None,
            is_critical: false,
            push: None,
        };
        let position = self.player(id).map(|session| session.position());
        if self.harm(id, harm, out).is_some()
            && let Some(position) = position
        {
            let sound = if damage > BIG_FALL_DAMAGE {
                SOUND_BIG_FALL
            } else {
                SOUND_SMALL_FALL
            };
            self.sound_at(sound, position, out);
        }
    }

    pub(super) fn sound_at(&self, sound: &'static str, position: [f32; 3], out: &mut Events) {
        let sound = GamePacket::WorldSound(WorldSound {
            sound,
            position,
            data: -1,
            is_from_player: true,
        });
        self.show_around(position, sound, out);
    }

    pub(super) fn pass_harm(&mut self, out: &mut Events) {
        let mut gone: Vec<PlayerId> = self.members.keys().copied().collect();
        gone.retain(|id| self.is_gone(*id));
        for id in gone {
            self.hide(id, out);
        }
        if self.combat.is_none() {
            return;
        }
        let bottom = MIN_Y as f32 - VOID_DEPTH;
        let below = |(id, member): (&PlayerId, &Member)| {
            let session = member.session()?;
            (session.position()[1] < bottom).then_some(*id)
        };
        let fallen: Vec<PlayerId> = self.members.iter().filter_map(below).collect();
        for id in fallen {
            let harm = Harm::Suffered {
                base: VOID_DAMAGE,
                power: VOID_DAMAGE,
                cause: Cause::Void,
                weapon: None,
                is_critical: false,
                push: None,
            };
            self.harm(id, harm, out);
        }
    }

    pub(super) fn pass_sickness(&mut self, out: &mut Events) {
        let mut sick = Vec::new();
        for (&id, member) in &self.members {
            let Some(session) = member.session() else {
                continue;
            };
            let burn = session
                .burns_now()
                .then(|| (session.ward(BURN_DAMAGE, Cause::Fire), Cause::Fire));
            let harms = session.sickness().into_iter().chain(burn);
            sick.extend(harms.map(|(amount, cause)| {
                let harm = Harm::Given {
                    amount,
                    cause,
                    weapon: None,
                    push: None,
                };
                (id, harm)
            }));
        }
        for (id, harm) in sick {
            self.harm(id, harm, out);
        }
    }

    pub(super) fn is_gone(&self, id: PlayerId) -> bool {
        let died = self
            .player(id)
            .and_then(|session| session.vitals().died_at());
        died.is_some_and(|tick| self.ticks >= tick + DEATH_VISIBLE_TICKS)
    }

    fn hide(&mut self, id: PlayerId, out: &mut Events) {
        for (&viewer, other) in &mut self.members {
            if other.visible.remove(&id) {
                let removed = GamePacket::RemoveActor(remove_actor(id));
                push_packets(viewer, vec![removed], out);
            }
        }
    }

    pub(super) fn show_to_viewers(&self, id: PlayerId, packet: &GamePacket, out: &mut Events) {
        for (&viewer, member) in &self.members {
            if member.visible.contains(&id) {
                push_packets(viewer, vec![packet.clone()], out);
            }
        }
    }
}

const fn is_ignored_when_dead(packet: &GamePacket) -> bool {
    !matches!(
        packet,
        GamePacket::RequestChunkRadius(_)
            | GamePacket::ContainerClose(_)
            | GamePacket::NetworkStackLatency(_)
    )
}
