use std::sync::Arc;

use xo_player::{
    Cause, Combat, Control, Effect, Module, PlayerControl, PlayerId, PlayerProfile, seconds,
};
use xo_protocol::{
    ACTOR_FLAG_ALWAYS_SHOW_NAME, ACTOR_FLAG_INVISIBLE, ActorMetadata, EffectChange, Emote,
    GameMode, GamePacket, HudElement, METADATA_FLAGS, METADATA_VISIBLE_EFFECTS, MetadataValue,
    SetHud, Skin,
};
use xo_testing::{SPAWN, TestServer};

type Act = Box<dyn FnOnce(&mut PlayerControl<'_>) + Send>;

struct Once(Option<(PlayerId, Act)>);

impl Module for Once {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_combat(Combat::default());
        if let Some((id, act)) = self.0.take()
            && let Some(mut player) = level.player(id)
        {
            act(&mut player);
        }
    }
}

fn with(
    server: &mut TestServer,
    id: PlayerId,
    act: impl FnOnce(&mut PlayerControl<'_>) + Send + 'static,
) {
    let once = Once(Some((id, Box::new(act))));
    assert_eq!(server.level_mut().install(once), Ok(()));
    server.start();
}

fn arena() -> (TestServer, PlayerId, PlayerId) {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.ticks(3);
    server.packets(ana);
    server.packets(luis);
    (server, ana, luis)
}

fn health(server: &TestServer, id: PlayerId) -> f32 {
    server.player(id).map_or(-1.0, |session| session.health())
}

fn level(server: &TestServer, id: PlayerId, effect: Effect) -> u8 {
    let session = server.player(id);
    session.map_or(0, |session| session.effect_level(effect))
}

fn speeds(packets: &[GamePacket]) -> Vec<f32> {
    let updates = packets.iter().filter_map(|packet| match packet {
        GamePacket::UpdateAttributes(update) => Some(&update.attributes),
        _ => None,
    });
    updates
        .flatten()
        .filter(|attribute| attribute.name == "minecraft:movement")
        .map(|attribute| {
            assert_eq!(attribute.value, attribute.default);
            attribute.value
        })
        .collect()
}

fn changes(packets: &[GamePacket]) -> Vec<(EffectChange, i32, i32, i32)> {
    let effects = packets.iter().filter_map(|packet| match packet {
        GamePacket::MobEffect(effect) => {
            Some((effect.change, effect.effect, effect.amplifier, effect.ticks))
        }
        _ => None,
    });
    effects.collect()
}

fn is_near(left: f32, right: f32) -> bool {
    (left - right).abs() < 1e-4
}

#[test]
fn an_effect_starts_changes_and_ends() {
    let (mut server, ana, _) = arena();
    with(&mut server, ana, |player| {
        player.add_effect(Effect::Speed, 2, 5);
        player.add_effect(Effect::Speed, 1, 3);
    });
    let packets = server.packets(ana);
    assert_eq!(
        changes(&packets),
        [
            (EffectChange::Added, 1, 1, 5),
            (EffectChange::Changed, 1, 0, 3)
        ]
    );
    let shown = speeds(&packets);
    assert!(is_near(shown[0], 0.14) && is_near(shown[1], 0.12));
    server.ticks(2);
    assert_eq!(level(&server, ana, Effect::Speed), 1);
    server.tick();
    assert_eq!(level(&server, ana, Effect::Speed), 0);
    let packets = server.packets(ana);
    assert_eq!(changes(&packets), [(EffectChange::Removed, 1, 0, 0)]);
    assert!(is_near(speeds(&packets)[0], 0.1));
}

#[test]
fn an_effect_of_no_level_or_time_removes_it() {
    let (mut server, ana, _) = arena();
    with(&mut server, ana, |player| {
        player.add_effect(Effect::Slowness, 255, u64::MAX);
        player.add_effect(Effect::Slowness, 0, 20);
        player.add_effect(Effect::Blindness, 1, 0);
    });
    let packets = server.packets(ana);
    assert_eq!(changes(&packets).len(), 2);
    assert_eq!(speeds(&packets)[0], 0.0);
    assert_eq!(level(&server, ana, Effect::Slowness), 0);
}

#[test]
fn strength_weakness_and_resistance_change_a_hit() {
    let cases: [(&[Effect], &[Effect], f32); 4] = [
        (&[Effect::Strength], &[], 1.6),
        (&[Effect::Weakness], &[], 0.6),
        (&[], &[Effect::Resistance], 0.6),
        (&[Effect::Strength], &[Effect::Resistance], 0.96),
    ];
    for (attacking, defending, expected) in cases {
        let (mut server, ana, luis) = arena();
        with(&mut server, ana, move |player| {
            for effect in attacking {
                player.add_effect(*effect, 2, seconds(9));
            }
        });
        with(&mut server, luis, move |player| {
            for effect in defending {
                player.add_effect(*effect, 2, seconds(9));
            }
        });
        server.attack(ana, luis);
        let dealt = 20.0 - health(&server, luis);
        assert!(is_near(dealt, expected), "{dealt} {expected}");
    }
}

#[test]
fn a_blind_player_lands_no_critical_hit() {
    let (mut server, ana, luis) = arena();
    with(&mut server, ana, |player| {
        player.add_effect(Effect::Blindness, 1, seconds(9));
    });
    let [x, y, z] = SPAWN;
    server.walk_to(ana, [x, y + 1.0, z]);
    server.walk_to(ana, [x, y + 0.5, z]);
    server.attack(ana, luis);
    assert_eq!(health(&server, luis), 19.0);
}

#[test]
fn regeneration_heals_and_stops_at_the_maximum() {
    let (mut server, ana, _) = arena();
    with(&mut server, ana, |player| {
        player.hurt(3.0, Cause::Other("ray"));
        player.add_effect(Effect::Regeneration, 1, 200);
    });
    server.ticks(51);
    assert_eq!(health(&server, ana), 19.0);
    server.ticks(149);
    assert_eq!(health(&server, ana), 20.0);
}

#[test]
fn jump_boost_and_slow_falling_soften_a_fall() {
    for (effect, left) in [(Effect::JumpBoost, 15.0), (Effect::SlowFalling, 20.0)] {
        let (mut server, ana, _) = arena();
        with(&mut server, ana, move |player| {
            player.add_effect(effect, 2, seconds(9));
        });
        server.fall(ana, 10.0);
        assert_eq!(health(&server, ana), left);
    }
}

fn has_flag(metadata: &ActorMetadata, flag: u32) -> bool {
    matches!(metadata.0.get(&METADATA_FLAGS), Some(MetadataValue::Long(flags)) if flags & (1 << flag) != 0)
}

#[test]
fn others_stop_seeing_an_invisible_player() {
    let (mut server, ana, luis) = arena();
    with(&mut server, ana, |player| {
        player.add_effect(Effect::Invisibility, 1, 5);
    });
    let looks = |server: &mut TestServer| -> Vec<(bool, bool, bool)> {
        let packets = server.packets(luis).into_iter();
        let looks = packets.filter_map(|packet| match packet {
            GamePacket::SetActorData(data) if data.runtime_id == ana => Some((
                has_flag(&data.metadata, ACTOR_FLAG_INVISIBLE),
                has_flag(&data.metadata, ACTOR_FLAG_ALWAYS_SHOW_NAME),
                data.metadata.0.get(&METADATA_VISIBLE_EFFECTS) == Some(&MetadataValue::Long(28)),
            )),
            _ => None,
        });
        looks.collect()
    };
    server.tick();
    assert_eq!(looks(&mut server), [(true, false, true)]);
    server.ticks(6);
    assert_eq!(looks(&mut server), [(false, true, false)]);
}

#[test]
fn death_ends_the_effects() {
    let (mut server, ana, _) = arena();
    with(&mut server, ana, |player| {
        player.add_effect(Effect::NightVision, 1, seconds(9)).kill();
    });
    assert_eq!(level(&server, ana, Effect::NightVision), 0);
    with(&mut server, ana, |player| {
        player.add_effect(Effect::NightVision, 1, seconds(9));
    });
    assert_eq!(level(&server, ana, Effect::NightVision), 0);
}

#[test]
fn effects_are_saved_and_restored() {
    let profile = PlayerProfile {
        name: "Eva".to_owned(),
        uuid: [9; 16],
        xuid: "99".to_owned(),
        play_fab_id: String::new(),
        skin: Arc::new(Skin::default()),
    };
    let (mut server, _, _) = arena();
    let eva = server.join_as(profile.clone());
    with(&mut server, eva, |player| {
        player.add_effect(Effect::Speed, 3, seconds(60));
        assert!(player.keep_state());
        player.clear_effects();
        player.add_effect(Effect::Weakness, 1, seconds(60));
        assert!(player.restore_state());
    });
    assert_eq!(level(&server, eva, Effect::Speed), 3);
    assert_eq!(level(&server, eva, Effect::Weakness), 0);
    server.leave(eva);
    let eva = server.join_as(profile);
    assert_eq!(level(&server, eva, Effect::Speed), 3);
    let shown = changes(&server.packets(eva));
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (shown[0].0, shown[0].1, shown[0].2),
        (EffectChange::Added, 1, 2)
    );
}

#[test]
fn golden_hearts_are_lost_first_and_end_with_their_effect() {
    let (mut server, ana, _) = arena();
    with(&mut server, ana, |player| {
        player.add_effect(Effect::Absorption, 1, seconds(60));
        player.hurt(3.0, Cause::Other("test"));
    });
    let hearts = |server: &TestServer| server.player(ana).map(|session| session.absorption());
    assert_eq!(hearts(&server), Some(1.0));
    assert!((health(&server, ana) - 20.0).abs() < f32::EPSILON);
    let shown = server.packets(ana).into_iter().rev().find_map(|packet| {
        let GamePacket::UpdateAttributes(update) = packet else {
            return None;
        };
        let mut attributes = update.attributes.into_iter();
        attributes.find(|attribute| attribute.name == "minecraft:absorption")
    });
    assert_eq!(shown.map(|attribute| attribute.value), Some(1.0));
    let record = server.player(ana).map(|session| session.record());
    assert_eq!(record.and_then(|record| record.absorption), Some(1.0));

    with(&mut server, ana, |player| {
        player.hurt(3.0, Cause::Other("test"));
    });
    assert_eq!(hearts(&server), Some(0.0));
    assert!((health(&server, ana) - 18.0).abs() < f32::EPSILON);
    assert_eq!(level(&server, ana, Effect::Absorption), 0);

    with(&mut server, ana, |player| {
        player.add_effect(Effect::Absorption, 2, 2);
    });
    assert_eq!(hearts(&server), Some(8.0));
    server.ticks(3);
    assert_eq!(hearts(&server), Some(0.0));
}

#[test]
fn flames_are_seen_by_everyone_and_go_out_with_death() {
    let (mut server, ana, luis) = arena();
    with(&mut server, ana, |player| {
        player.set_burning(true);
    });
    server.ticks(2);
    let burns = |server: &TestServer| server.player(ana).map(|session| session.pose().burning);
    let seen = |packets: Vec<GamePacket>| {
        packets.into_iter().rev().find_map(|packet| match packet {
            GamePacket::SetActorData(data) if data.runtime_id == ana => {
                let flags = data
                    .metadata
                    .0
                    .into_iter()
                    .find_map(|(key, value)| match value {
                        MetadataValue::Long(flags) if key == METADATA_FLAGS => Some(flags),
                        _ => None,
                    });
                flags.map(|flags| flags & 1 == 1)
            }
            _ => None,
        })
    };
    assert_eq!(burns(&server), Some(true));
    assert_eq!(seen(server.packets(ana)), Some(true));
    assert_eq!(seen(server.packets(luis)), Some(true));

    with(&mut server, ana, |player| {
        player.kill();
    });
    assert_eq!(burns(&server), Some(false));
}

#[test]
fn the_experience_bar_shows_what_a_module_asks() {
    let (mut server, ana, _) = arena();
    for (progress, expected) in [(0.5, 0.5), (7.0, 1.0), (f32::NAN, 0.0)] {
        with(&mut server, ana, move |player| {
            player.show_experience(30, progress);
        });
        let packets = server.packets(ana);
        let bars: Vec<(String, f32)> = packets
            .into_iter()
            .filter_map(|packet| match packet {
                GamePacket::UpdateAttributes(update) => Some(update.attributes),
                _ => None,
            })
            .flatten()
            .map(|attribute| (attribute.name, attribute.value))
            .collect();
        let expected = [
            ("minecraft:player.level".to_owned(), 30.0),
            ("minecraft:player.experience".to_owned(), expected),
        ];
        assert_eq!(bars, expected);
    }
}

#[test]
fn an_emote_is_seen_by_the_others_once_a_second() {
    let (mut server, ana, luis) = arena();
    server.packets(luis);
    let emotes = |packets: Vec<GamePacket>| {
        let emotes = packets.into_iter().filter_map(|packet| match packet {
            GamePacket::Emote(emote) => Some(emote),
            _ => None,
        });
        emotes.collect::<Vec<Emote>>()
    };
    let wave = Emote {
        runtime_id: luis,
        emote: "4c8ae710-df2e-47cd-814d-cc7bf21a3d67".to_owned(),
        ticks: 60,
    };
    let nonsense = Emote {
        emote: "wave".to_owned(),
        ..wave.clone()
    };
    for sent in [&nonsense, &wave, &wave] {
        server.send(ana, GamePacket::Emote(sent.clone()));
    }
    let shown = Emote {
        runtime_id: ana,
        ..wave.clone()
    };
    assert_eq!(emotes(server.packets(luis)), std::slice::from_ref(&shown));
    assert_eq!(emotes(server.packets(ana)), []);
    server.ticks(20);
    server.send(ana, GamePacket::Emote(wave));
    assert_eq!(emotes(server.packets(luis)), [shown]);
}

#[test]
fn a_module_hides_the_screen_and_turns_the_compass() {
    let (mut server, ana, _) = arena();
    server.packets(ana);
    with(&mut server, ana, |player| {
        player.hide_hud(&[HudElement::Food, HudElement::Health]);
        player.point_compass([1.5, 64.0, -2.5]);
        player.show_hud().show_hud();
    });
    let packets = server.packets(ana);
    let hud = |elements: [HudElement; 2], is_shown| {
        let elements = elements.to_vec();
        GamePacket::SetHud(SetHud { elements, is_shown })
    };
    let expected = [
        hud([HudElement::Food, HudElement::Health], false),
        GamePacket::SetSpawnPosition([1, 64, -3]),
        hud([HudElement::Health, HudElement::Food], true),
    ];
    let found = packets.iter().filter(|packet| {
        matches!(
            packet,
            GamePacket::SetHud(_) | GamePacket::SetSpawnPosition(_)
        )
    });
    assert_eq!(
        found.collect::<Vec<_>>(),
        expected.iter().collect::<Vec<_>>()
    );
}
