use std::sync::{Arc, Mutex};

use xo_player::{
    Cause, Combat, Control, Damage, Death, Decision, Module, PlayerControl, PlayerId,
    PlayerProfile, PlayerView, RESPAWN_PROTECTION_TICKS, seconds,
};
use xo_protocol::{
    Enchantment, GameMode, GamePacket, INPUT_START_JUMPING, PLAYER_EYE_HEIGHT, RESPAWN_READY,
    RESPAWN_SEARCHING, Skin, StackAction, Text,
};
use xo_testing::{GROUND, SPAWN, TestServer};

const BED: [f32; 3] = [20.5, 64.0, 20.5];

type Log = Arc<Mutex<Vec<String>>>;

#[derive(Default)]
struct Arena {
    combat: Option<Combat>,
    log: Log,
    spares: bool,
    revives: bool,
    message: Option<String>,
}

impl Arena {
    fn note(&self, fact: String) {
        if let Ok(mut log) = self.log.lock() {
            log.push(fact);
        }
    }
}

impl Module for Arena {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_combat(self.combat);
    }

    fn may_hurt(
        &mut self,
        victim: &mut PlayerView<'_, ()>,
        attacker: Option<&mut PlayerView<'_, ()>>,
        damage: &mut Damage,
    ) -> Decision {
        if damage.cause == Cause::Other("double") {
            damage.amount *= 2.0;
        }
        let is_friend = attacker.is_some_and(|attacker| attacker.profile.name == "Friend");
        Decision::allow_if(
            !is_friend,
            format!("{} is your friend", victim.profile.name),
        )
    }

    fn may_die(&mut self, _: &mut PlayerView<'_, ()>, death: &mut Death) -> Decision {
        death.message.clone_from(&self.message);
        death.respawns_at_once |= self.revives;
        Decision::allow_if(!self.spares, "")
    }

    fn hurt(&mut self, _: &mut Control<'_, Self>, _: PlayerId, damage: &Damage) {
        self.note(format!("hurt {} {:?}", damage.amount, damage.cause));
    }

    fn died(&mut self, _: &mut Control<'_, Self>, _: PlayerId, death: &Death) {
        let stacks = death.drops.len();
        self.note(format!("died {:?} {stacks}", death.killer));
    }

    fn respawned(&mut self, _: &mut Control<'_, Self>, _: PlayerId) {
        self.note("respawned".to_owned());
    }
}

type Act = Box<dyn FnOnce(&mut PlayerControl<'_>) + Send>;

struct Once(Option<(PlayerId, Act)>);

impl Module for Once {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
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
    server.packets(id);
}

fn arena(arena: Arena) -> (TestServer, PlayerId) {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    assert_eq!(server.level_mut().install(arena), Ok(()));
    server.start();
    let ana = server.join("Ana");
    server.packets(ana);
    (server, ana)
}

fn fighting() -> Arena {
    Arena {
        combat: Some(Combat::default()),
        ..Arena::default()
    }
}

fn health(server: &TestServer, id: PlayerId) -> f32 {
    server.player(id).map_or(-1.0, |session| session.health())
}

fn is_alive(server: &TestServer, id: PlayerId) -> bool {
    server.player(id).is_some_and(|session| session.is_alive())
}

fn shown_health(packets: &[GamePacket]) -> Vec<f32> {
    let updates = packets.iter().filter_map(|packet| match packet {
        GamePacket::UpdateAttributes(update) => Some(&update.attributes),
        _ => None,
    });
    updates
        .flatten()
        .filter(|attribute| attribute.name == "minecraft:health")
        .map(|attribute| attribute.value)
        .collect()
}

#[test]
fn a_fall_hurts_only_when_there_is_combat() {
    let (mut server, ana) = arena(Arena::default());
    server.fall(ana, 12.0);
    assert_eq!(health(&server, ana), 20.0);

    let (mut server, ana) = arena(fighting());
    server.fall(ana, 3.0);
    assert_eq!(health(&server, ana), 20.0);
    server.fall(ana, 10.0);
    assert_eq!(health(&server, ana), 13.0);
    assert_eq!(shown_health(&server.packets(ana)), [13.0]);
    let safe = Arena {
        combat: Some(Combat::default().fall_damage(false)),
        ..Arena::default()
    };
    let (mut server, ana) = arena(safe);
    server.fall(ana, 12.0);
    assert_eq!(health(&server, ana), 20.0);
}

fn hop(server: &mut TestServer, id: PlayerId, position: [f32; 3]) {
    server.input(id, |input| {
        let [x, y, z] = position;
        input.position = [x, y + PLAYER_EYE_HEIGHT, z];
        input.flags |= 1 << INPUT_START_JUMPING;
    });
}

#[test]
fn jumping_as_the_feet_land_does_not_put_off_the_harm() {
    let [x, y, z] = SPAWN;
    for (block, left) in [("stone", 13.0), ("hay_block", 20.0)] {
        let (mut server, ana) = arena(fighting());
        assert_eq!(
            server.level_mut().install(Fill([0, GROUND, 1], block)),
            Ok(())
        );
        server.start();
        for height in [6.0, 10.0, 7.0, 3.5, 0.8] {
            server.walk_to(ana, [x, y + height, z + 0.5]);
        }
        hop(&mut server, ana, [x, y + 0.42, z + 1.0]);
        assert_eq!(health(&server, ana), left, "{block}");
        server.walk_to(ana, [x, y + 0.75, z + 1.3]);
        server.walk_to(ana, [x, y, z + 1.6]);
        assert_eq!(health(&server, ana), left, "{block}");
    }
}

#[test]
fn a_jump_claimed_in_the_air_does_not_end_the_fall() {
    let [x, y, z] = SPAWN;
    let (mut server, ana) = arena(fighting());
    for height in [6.0, 10.0] {
        server.walk_to(ana, [x, y + height, z]);
    }
    for height in [8.0, 6.0, 4.0, 2.5] {
        hop(&mut server, ana, [x, y + height, z]);
        assert_eq!(health(&server, ana), 20.0);
    }
    server.walk_to(ana, SPAWN);
    assert_eq!(health(&server, ana), 13.0);
}

#[test]
fn a_module_chooses_how_much_a_fall_hurts() {
    let cases = [
        (3.0, 1.0, 13.0),
        (4.0, 1.0, 14.0),
        (4.0, 0.5, 17.0),
        (9.75, 1.0, 19.0),
        (10.0, 1.0, 20.0),
        (3.0, 0.0, 20.0),
        (f32::NAN, 1.0, 10.0),
        (f32::INFINITY, f32::INFINITY, 20.0),
    ];
    for (safe, harm, left) in cases {
        let (mut server, ana) = arena(Arena {
            combat: Some(Combat::default().falls(safe, harm)),
            ..Arena::default()
        });
        server.fall(ana, 10.0);
        assert_eq!(health(&server, ana), left, "{safe} {harm}");
    }
}

#[test]
fn hay_and_water_soften_a_fall() {
    for (block, left) in [("hay_block", 20.0), ("water", 20.0), ("dirt", 9.0)] {
        let (mut server, ana) = arena(fighting());
        server.console("gamemode creative Ana");
        assert!(server.hold(ana, block, 1) || block == "water", "{block}");
        server.console("gamemode survival Ana");
        let below = if block == "water" {
            [0, GROUND + 1, 0]
        } else {
            [0, GROUND, 0]
        };
        let fill = Fill(below, block);
        assert_eq!(server.level_mut().install(fill), Ok(()));
        server.start();
        server.fall(ana, 14.0);
        assert_eq!(health(&server, ana), left, "{block}");
    }
}

struct Fill([i32; 3], &'static str);

impl Module for Fill {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        let block = level.block(self.1).unwrap_or_default();
        assert_eq!(level.set_block(self.0, block), Ok(()));
    }
}

#[test]
fn a_ladder_a_flight_and_a_teleport_end_the_fall() {
    let (mut server, ana) = arena(fighting());
    let [x, _, z] = SPAWN;
    for y in [70.0, 76.0, 82.0, 76.0] {
        server.walk_to(ana, [x, y, z]);
    }
    with(&mut server, ana, |player| {
        assert!(player.teleport(SPAWN));
    });
    server.walk_to(ana, SPAWN);
    assert_eq!(health(&server, ana), 20.0);

    let ladder = Fill([0, GROUND + 1, 0], "ladder");
    assert_eq!(server.level_mut().install(ladder), Ok(()));
    server.start();
    server.fall(ana, 12.0);
    assert_eq!(health(&server, ana), 20.0);

    server.console("gamemode creative Ana");
    server.fall(ana, 12.0);
    assert_eq!(health(&server, ana), 20.0);
}

#[test]
fn feather_falling_reduces_a_fall_and_armour_does_not() {
    let (mut server, ana) = arena(fighting());
    let boots = server.level().item("diamond_boots", 1);
    with(&mut server, ana, move |player| {
        player.set_armour(3, boots);
    });
    server.fall(ana, 10.0);
    assert_eq!(health(&server, ana), 13.0);

    let (mut server, ana) = arena(fighting());
    let boots = server.level().item("diamond_boots", 1);
    let boots = boots.map(|boots| boots.enchanted(Enchantment::FeatherFalling, 4));
    with(&mut server, ana, move |player| {
        player.set_armour(3, boots);
    });
    server.fall(ana, 10.0);
    assert!((health(&server, ana) - (20.0 - 7.0 * 0.44)).abs() < 1e-4);
}

#[test]
fn the_void_kills_and_the_player_comes_back() {
    let settings = fighting();
    let log = Arc::clone(&settings.log);
    let (mut server, ana) = arena(settings);
    assert!(server.hold(ana, "dirt", 7));
    let [x, _, z] = SPAWN;
    for step in 0..12 {
        server.walk_to(ana, [x, 64.0 - 14.0 * step as f32, z]);
    }
    server.packets(ana);
    server.tick();
    assert_eq!(health(&server, ana), 10.0);
    server.ticks(9);
    assert_eq!(health(&server, ana), 10.0);
    server.tick();
    assert!(!is_alive(&server, ana));
    let packets = server.packets(ana);
    assert_eq!(shown_health(&packets), [10.0, 0.0]);
    let death = packets.iter().find_map(|packet| match packet {
        GamePacket::DeathInfo(death) => Some(death),
        _ => None,
    });
    assert_eq!(
        death.map(|death| (&*death.cause, &*death.parameters)),
        Some(("death.attack.outOfWorld", &["Ana".to_owned()][..]))
    );
    let states = |packets: &[GamePacket]| -> Vec<u8> {
        let states = packets.iter().filter_map(|packet| match packet {
            GamePacket::Respawn(respawn) => Some(respawn.state),
            _ => None,
        });
        states.collect()
    };
    assert_eq!(states(&packets), [RESPAWN_SEARCHING]);

    server.walk_to(ana, SPAWN);
    server.ticks(30);
    assert!(!is_alive(&server, ana));
    server.respawn(ana);
    assert_eq!(states(&server.packets(ana)), [RESPAWN_READY]);
    assert_eq!(health(&server, ana), 20.0);
    let place = server.player(ana).map(|session| session.position());
    assert_eq!(place, Some(SPAWN));
    let held = server
        .player(ana)
        .and_then(|session| session.inventory().held());
    assert_eq!(held, None);
    server.tick();
    let log = log.lock().map(|log| log.join(", ")).unwrap_or_default();
    assert_eq!(log, "hurt 10 Void, hurt 10 Void, died None 1, respawned");
}

#[test]
fn a_player_who_returns_is_safe_for_three_seconds() {
    let (mut server, ana) = arena(fighting());
    with(&mut server, ana, |player| {
        player.kill();
    });
    assert!(!is_alive(&server, ana));
    server.respawn(ana);
    server.fall(ana, 10.0);
    assert_eq!(health(&server, ana), 20.0);
    server.ticks(u32::try_from(RESPAWN_PROTECTION_TICKS).unwrap_or(0));
    server.fall(ana, 10.0);
    assert_eq!(health(&server, ana), 13.0);
}

#[test]
fn a_dead_player_can_only_come_back() {
    let (mut server, ana) = arena(fighting());
    server.respawn(ana);
    assert_eq!(server.packets(ana), []);
    with(&mut server, ana, |player| {
        player.kill().kill().heal(20.0).hurt(1.0, Cause::Fall);
    });
    server.break_block(ana, [2, GROUND, 2]);
    server.walk_to(ana, BED);
    assert_eq!(health(&server, ana), 0.0);
    let place = server.player(ana).map(|session| session.position());
    assert_eq!(place, Some(SPAWN));
}

#[test]
fn a_module_hurts_heals_and_changes_the_damage() {
    let settings = Arena::default();
    let log = Arc::clone(&settings.log);
    let (mut server, ana) = arena(settings);
    with(&mut server, ana, |player| {
        player.hurt(4.5, Cause::Other("ray"));
        player.hurt(1.0, Cause::Other("double"));
        player.hurt(f32::NAN, Cause::Other("ray"));
        player.hurt(-3.0, Cause::Other("ray"));
    });
    assert_eq!(health(&server, ana), 13.5);
    with(&mut server, ana, |player| {
        player.heal(3.0).heal(-9.0).heal(f32::NAN);
    });
    assert_eq!(health(&server, ana), 16.5);
    with(&mut server, ana, |player| {
        player.set_max_health(40.0).heal(f32::MAX);
        player.set_max_health(f32::NAN);
    });
    assert_eq!(health(&server, ana), 40.0);
    with(&mut server, ana, |player| {
        player.protect(seconds(1)).hurt(4.0, Cause::Other("ray"));
    });
    assert_eq!(health(&server, ana), 40.0);
    let count = log.lock().map(|log| log.len()).unwrap_or_default();
    assert_eq!(count, 4);
}

#[test]
fn a_module_can_spare_a_player() {
    let settings = Arena {
        spares: true,
        ..fighting()
    };
    let (mut server, ana) = arena(settings);
    server.fall(ana, 40.0);
    assert!(is_alive(&server, ana));
    assert_eq!(health(&server, ana), 1.0);
    let packets = server.packets(ana);
    assert_eq!(shown_health(&packets), [1.0]);
    let is_told = |packet: &GamePacket| matches!(packet, GamePacket::DeathInfo(_));
    assert!(!packets.iter().any(is_told));
}

#[test]
fn a_friend_cannot_hurt() {
    let (mut server, ana) = arena(fighting());
    let friend = server.join("Friend");
    let luis = server.join("Luis");
    with(&mut server, ana, move |player| {
        player.hurt(4.0, Cause::Attack(friend));
    });
    assert_eq!(health(&server, ana), 20.0);
    with(&mut server, ana, move |player| {
        player.hurt(4.0, Cause::Attack(luis));
    });
    assert_eq!(health(&server, ana), 16.0);
}

#[test]
fn whoever_pushed_a_player_gets_the_kill() {
    let settings = fighting();
    let log = Arc::clone(&settings.log);
    let (mut server, ana) = arena(settings);
    let luis = server.join("Luis");
    with(&mut server, ana, move |player| {
        player.hurt(1.0, Cause::Attack(luis));
    });
    server.fall(ana, 40.0);
    server.tick();
    let last = log.lock().ok().and_then(|log| log.last().cloned());
    assert_eq!(last, Some(format!("died {:?} 0", Some(luis))));
}

#[test]
fn a_death_can_have_its_own_message_or_none() {
    for (message, expected) in [("Ana slipped", vec!["Ana slipped"]), ("", vec![])] {
        let settings = Arena {
            message: Some(message.to_owned()),
            ..fighting()
        };
        let (mut server, ana) = arena(settings);
        let luis = server.join("Luis");
        server.packets(luis);
        server.fall(ana, 40.0);
        assert_eq!(server.messages(luis), expected);
        let shown = server
            .packets(ana)
            .into_iter()
            .find_map(|packet| match packet {
                GamePacket::DeathInfo(death) => Some(death.cause),
                _ => None,
            });
        assert_eq!(shown.as_deref(), Some(message));
    }
    let (mut server, ana) = arena(fighting());
    server.fall(ana, 40.0);
    let told = server.packets(ana).into_iter().any(|packet| {
        matches!(packet, GamePacket::Text(Text::Translation { key, .. })
            if key == "death.fell.accident.generic")
    });
    assert!(told);
}

#[test]
fn a_dead_player_moves_no_items() {
    let (mut server, ana) = arena(Arena {
        combat: Some(Combat::default().keep_items(true)),
        ..Arena::default()
    });
    assert!(server.hold(ana, "dirt", 7));
    let throw = |server: &TestServer| StackAction::Drop {
        count: 1,
        source: server.inventory_slot(ana, 0),
    };
    let alive = throw(&server);
    assert!(server.move_items(ana, vec![alive]));
    server.fall(ana, 40.0);
    assert!(!is_alive(&server, ana));
    let dead = throw(&server);
    assert!(!server.move_items(ana, vec![dead]));
    assert_eq!(server.level().dropped_items().iter().count(), 1);
}

#[test]
fn items_can_be_kept_and_the_return_can_be_instant() {
    let settings = Arena {
        combat: Some(Combat::default().keep_items(true).instant_respawn(true)),
        ..Arena::default()
    };
    let (mut server, ana) = arena(settings);
    assert!(server.hold(ana, "dirt", 7));
    with(&mut server, ana, |player| {
        player.set_respawn(BED);
        player.set_respawn([f32::NAN; 3]);
    });
    server.fall(ana, 40.0);
    assert!(is_alive(&server, ana));
    let packets = server.packets(ana);
    assert_eq!(shown_health(&packets), [20.0]);
    let opens_screen =
        |packet: &GamePacket| matches!(packet, GamePacket::Respawn(_) | GamePacket::DeathInfo(_));
    assert!(!packets.iter().any(opens_screen));
    let place = server.player(ana).map(|session| session.position());
    assert_eq!(place, Some(BED));
    let held = server
        .player(ana)
        .and_then(|session| session.inventory().held());
    assert_eq!(held.map(|held| held.count), Some(7));
    let fallen = server.level().dropped_items().iter().count();
    assert_eq!(fallen, 0);
}

#[test]
fn a_module_can_skip_the_death_screen_of_one_death() {
    let (mut server, ana) = arena(Arena {
        revives: true,
        ..fighting()
    });
    server.fall(ana, 40.0);
    assert!(is_alive(&server, ana));
    let opens_screen = |packet: &GamePacket| matches!(packet, GamePacket::DeathInfo(_));
    assert!(!server.packets(ana).iter().any(opens_screen));
}

#[test]
fn others_see_the_death_and_the_return() {
    let (mut server, ana) = arena(fighting());
    let luis = server.join("Luis");
    server.ticks(2);
    assert!(server.level().sees(luis, ana));
    server.packets(luis);
    server.fall(ana, 40.0);
    let events: Vec<u8> = server
        .packets(luis)
        .into_iter()
        .filter_map(|packet| match packet {
            GamePacket::ActorEvent(event) if event.runtime_id == ana => Some(event.event),
            _ => None,
        })
        .collect();
    assert_eq!(events, [3]);
    server.ticks(10);
    assert!(server.level().sees(luis, ana));
    server.ticks(20);
    assert!(!server.level().sees(luis, ana));
    server.respawn(ana);
    server.ticks(2);
    assert!(server.level().sees(luis, ana));

    with(&mut server, ana, |player| {
        player.kill();
    });
    server.respawn(ana);
    server.packets(luis);
    server.ticks(2);
    let is_shown = |packet: &GamePacket| matches!(packet, GamePacket::AddPlayer(_));
    assert!(server.packets(luis).iter().any(is_shown));
}

#[test]
fn health_is_kept_and_a_dead_player_returns_alive() {
    let profile = PlayerProfile {
        name: "Eva".to_owned(),
        uuid: [9; 16],
        xuid: "99".to_owned(),
        play_fab_id: String::new(),
        skin: Arc::new(Skin::default()),
    };
    let (mut server, _) = arena(fighting());
    let eva = server.join_as(profile.clone());
    server.fall(eva, 10.0);
    server.leave(eva);
    let eva = server.join_as(profile.clone());
    assert_eq!(health(&server, eva), 13.0);
    server.walk_to(eva, [5.5, 64.0, 0.5]);
    server.fall(eva, 40.0);
    assert!(!is_alive(&server, eva));
    server.leave(eva);
    let eva = server.join_as(profile);
    assert_eq!(health(&server, eva), 20.0);
    let place = server.player(eva).map(|session| session.position());
    assert_eq!(place, Some(SPAWN));
}

#[test]
fn restoring_a_player_restores_the_health_and_the_life() {
    let (mut server, ana) = arena(fighting());
    server.fall(ana, 8.0);
    with(&mut server, ana, |player| {
        assert!(player.keep_state());
        player.set_max_health(40.0).heal(40.0).kill();
    });
    assert!(!is_alive(&server, ana));
    with(&mut server, ana, |player| {
        assert!(player.restore_state());
    });
    assert!(is_alive(&server, ana));
    assert_eq!(health(&server, ana), 15.0);
    let max = server.player(ana).map(|session| session.max_health());
    assert_eq!(max, Some(20.0));
}

#[test]
fn a_player_revived_by_a_module_can_still_leave_the_death_screen() {
    let (mut server, ana) = arena(fighting());
    with(&mut server, ana, |player| {
        player.kill();
    });
    with(&mut server, ana, |player| {
        player.respawn();
    });
    assert!(is_alive(&server, ana));
    server.walk_to(ana, [3.5, 64.0, 0.5]);
    server.packets(ana);
    server.respawn(ana);
    let packets = server.packets(ana);
    let is_ready = |packet: &GamePacket| matches!(packet, GamePacket::Respawn(respawn) if respawn.state == RESPAWN_READY);
    assert!(packets.iter().any(is_ready));
    assert_eq!(shown_health(&packets), [20.0]);
    let is_moved = |packet: &GamePacket| matches!(packet, GamePacket::MovePlayer(_));
    assert!(packets.iter().any(is_moved));
    server.respawn(ana);
    assert_eq!(server.packets(ana), []);
}

#[test]
fn restoring_a_player_restores_where_it_comes_back() {
    let (mut server, ana) = arena(fighting());
    let place = |server: &mut TestServer| {
        with(server, ana, |player| {
            player.kill();
        });
        server.ticks(2);
        server.respawn(ana);
        server.player(ana).map(|player| player.position())
    };
    with(&mut server, ana, |player| {
        player.keep_state();
        player.set_respawn(BED);
    });
    assert_eq!(place(&mut server), Some(BED));
    with(&mut server, ana, |player| {
        player.restore_state();
    });
    assert_eq!(place(&mut server), Some(SPAWN));
}
