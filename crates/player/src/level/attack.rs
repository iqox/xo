use xo_protocol::{ANIMATE_CRITICAL_HIT, ANIMATE_MAGIC_HIT, Animate, GameMode, GamePacket};

use super::{Level, LevelEvent, MemberState, PlayerId, push_packets};
use crate::combat::{Cause, Combat, Harm};
use crate::display::Touch;
use crate::fact::{Fact, News};
use crate::hit::{Strike, push_away};
use crate::session::PlaySession;

const CRITICAL_PARTICLES: u16 = 55;
const MAGIC_PARTICLES: u16 = 15;
pub(super) const CREATIVE_REACH: f32 = 5.0;
pub(super) const REACH_MARGIN: f32 = 1.0;

type Events = Vec<(PlayerId, LevelEvent)>;

impl Level {
    pub(super) fn attack(
        &mut self,
        id: PlayerId,
        target: PlayerId,
        hotbar_slot: i32,
        out: &mut Events,
    ) {
        let now = self.ticks;
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        let sees = member.visible.contains(&target);
        let MemberState::Playing(session) = &mut member.state else {
            return;
        };
        let can_strike = session.bed().is_none() && session.game_mode() != GameMode::Spectator;
        if !can_strike || !session.begin_strike(now) {
            return;
        }
        if let Ok(slot) = u8::try_from(hotbar_slot) {
            session.select(slot);
        }
        member.swung = true;
        member.touched = true;
        if self.reaches_display(id, target) || self.reaches_painting(id, target) {
            let touched = Fact::Touched(target, Touch::Hit);
            return self.facts.push_back(News::Of(id, touched));
        }
        let Some(combat) = self.combat.filter(|_| sees) else {
            return;
        };
        let (Some(attacker), Some(victim)) = (self.player(id), self.player(target)) else {
            return;
        };
        if !victim.is_alive() || !is_reached(attacker, victim, combat) {
            return;
        }
        let strike = attacker.strike();
        let weapon = attacker.inventory().held().cloned();
        let harm = Harm::Suffered {
            base: strike.base,
            power: strike.power(),
            cause: Cause::Attack(id),
            weapon,
            is_critical: strike.is_critical,
            push: Some(push_away(
                attacker,
                victim,
                combat.push,
                strike.knockback_level,
            )),
        };
        let Some(damage) = self.harm(target, harm, out) else {
            return;
        };
        self.animate(target, damage.is_critical, &strike, out);
        self.wear_weapon(id, out);
        self.wear_armour(target, strike.base, out);
    }

    pub(super) fn click_player(&mut self, id: PlayerId, target: PlayerId, hotbar_slot: i32) {
        let reaches_display = self.reaches_display(id, target) || self.reaches_painting(id, target);
        let sees = self.sees(id, target);
        let is_near = self
            .player(id)
            .zip(self.player(target))
            .is_some_and(|(clicker, other)| {
                other.distance_from(clicker.eye()) <= CREATIVE_REACH + REACH_MARGIN
            });
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        let MemberState::Playing(session) = &mut member.state else {
            return;
        };
        if let Ok(slot) = u8::try_from(hotbar_slot) {
            session.select(slot);
        }
        member.touched = true;
        let fact = if reaches_display {
            Fact::Touched(target, Touch::Click)
        } else {
            Fact::ClickedPlayer(target)
        };
        if (sees && is_near || reaches_display) && session.begin_actor_click() {
            self.facts.push_back(News::Of(id, fact));
        }
    }

    fn reaches_display(&self, id: PlayerId, target: u64) -> bool {
        let Some(member) = self.members.get(&id) else {
            return false;
        };
        let shown = self.displays.get(target).zip(member.session());
        member.visible_things.contains(&target)
            && shown.is_some_and(|(display, session)| {
                session.game_mode() != GameMode::Spectator
                    && display.distance_from(session.eye()) <= CREATIVE_REACH + REACH_MARGIN
            })
    }

    fn animate(&self, target: PlayerId, is_critical: bool, strike: &Strike, out: &mut Events) {
        for (is_shown, action, data) in [
            (is_critical, ANIMATE_CRITICAL_HIT, CRITICAL_PARTICLES),
            (strike.bonus > 0.0, ANIMATE_MAGIC_HIT, MAGIC_PARTICLES),
        ] {
            if is_shown {
                let animation = GamePacket::Animate(Animate {
                    action,
                    runtime_id: target,
                    data,
                });
                self.show_to_viewers(target, &animation, out);
                push_packets(target, vec![animation], out);
            }
        }
    }

    fn wear_weapon(&mut self, id: PlayerId, out: &mut Events) {
        self.wear(id, out, |session, roll, packets| {
            session.wear_weapon(roll, packets)
        });
    }

    fn wear_armour(&mut self, id: PlayerId, base: f32, out: &mut Events) {
        self.wear(id, out, |session, roll, packets| {
            session.wear_armour(base, roll, packets)
        });
    }

    pub(super) fn wear(
        &mut self,
        id: PlayerId,
        out: &mut Events,
        wear: impl FnOnce(&mut PlaySession, &mut dyn FnMut() -> f64, &mut Vec<GamePacket>) -> bool,
    ) {
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        let MemberState::Playing(session) = &mut member.state else {
            return;
        };
        let mut packets = Vec::new();
        let dropped = &mut self.dropped;
        let is_broken = wear(session, &mut || dropped.next_roll(), &mut packets);
        member.touched = true;
        if is_broken {
            let effect = session.broken_item();
            packets.extend(effect.packets());
            self.effects.push((Some(id), effect));
        }
        push_packets(id, packets, out);
    }
}

pub(super) fn reach_of(attacker: &PlaySession, combat: Combat) -> f32 {
    match attacker.game_mode() {
        GameMode::Creative => combat.reach.max(CREATIVE_REACH),
        _ => combat.reach,
    }
}

fn is_reached(attacker: &PlaySession, victim: &PlaySession, combat: Combat) -> bool {
    victim.distance_from(attacker.eye()) <= reach_of(attacker, combat) + REACH_MARGIN
}
