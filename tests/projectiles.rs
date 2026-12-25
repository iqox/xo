use std::sync::mpsc::{Receiver, Sender, channel};

use xo_player::{
    Aim, Cause, Click, Control, FIRST_PROJECTILE_ID, Impact, MAX_PROJECTILES, Module,
    PROJECTILE_LIFE_TICKS, PlayerId, Projectile, Struck,
};
use xo_protocol::{GameMode, GamePacket};
use xo_testing::{SPAWN, TestServer};

type Act = Box<dyn FnOnce(&mut Control<'_, Snowballs>) + Send>;

struct Snowballs {
    act: Option<Act>,
    impacts: Sender<Impact>,
}

impl Module for Snowballs {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        if let Some(act) = self.act.take() {
            act(level);
        }
    }

    fn clicked(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: Click) {
        if let Some(mut player) = level.player(id) {
            assert!(player.throw(Projectile::snowball(), 1.5).is_some());
        }
    }

    fn projectile_hit(&mut self, level: &mut Control<'_, Self>, impact: &Impact) {
        assert_eq!(self.impacts.send(impact.clone()), Ok(()));
        if let (Struck::Player(id), Some(thrower)) = (impact.struck, impact.thrower)
            && let Some(mut player) = level.player(id)
        {
            player.hurt(1.0, Cause::Attack(thrower));
        }
    }
}

struct Field {
    server: TestServer,
    ana: PlayerId,
    leo: PlayerId,
    impacts: Receiver<Impact>,
}

fn field(
    act: impl FnOnce(&mut Control<'_, Snowballs>, PlayerId, PlayerId) + Send + 'static,
) -> Field {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    let (ana, leo) = (server.join("Ana"), server.join("Leo"));
    server.ticks(20);
    server.packets(leo);
    let (sender, impacts) = channel();
    let module = Snowballs {
        act: Some(Box::new(move |level| act(level, ana, leo))),
        impacts: sender,
    };
    assert_eq!(server.level_mut().install(module), Ok(()));
    server.start();
    Field {
        server,
        ana,
        leo,
        impacts,
    }
}

fn face(
    leo_at: [f32; 3],
    pitch: f32,
) -> impl FnOnce(&mut Control<'_, Snowballs>, PlayerId, PlayerId) + Send + 'static {
    move |level, ana, leo| {
        if let Some(mut player) = level.player(ana) {
            assert!(player.teleport_facing(SPAWN, [pitch, 0.0]));
        }
        if let Some(mut player) = level.player(leo) {
            assert!(player.teleport(leo_at));
        }
    }
}

fn health(server: &TestServer, id: PlayerId) -> f32 {
    server.player(id).map_or(0.0, |player| player.health())
}

fn seen(packets: &[GamePacket]) -> [usize; 3] {
    let count =
        |is_kind: fn(&GamePacket) -> bool| packets.iter().filter(|packet| is_kind(packet)).count();
    [
        count(|packet| {
            matches!(packet, GamePacket::AddActor(actor)
                if actor.kind == "minecraft:snowball" && actor.runtime_id >= FIRST_PROJECTILE_ID)
        }),
        count(|packet| {
            matches!(packet, GamePacket::MoveActorAbsolute(moved)
                if moved.runtime_id >= FIRST_PROJECTILE_ID)
        }),
        count(|packet| {
            matches!(packet, GamePacket::RemoveActor(gone)
                if gone.unique_id.unsigned_abs() >= FIRST_PROJECTILE_ID)
        }),
    ]
}

#[test]
fn a_thrown_snowball_flies_and_hits_the_player_ahead() {
    let [x, y, z] = SPAWN;
    let mut field = field(face([x, y, z + 6.0], 0.0));
    field.server.ticks(5);
    field.server.packets(field.leo);
    let before = health(&field.server, field.leo);
    field.server.click_air(field.ana);
    field.server.ticks(10);
    let Ok(impact) = field.impacts.try_recv() else {
        unreachable!("the snowball hits something");
    };
    assert_eq!(impact.struck, Struck::Player(field.leo));
    assert_eq!(impact.thrower, Some(field.ana));
    assert_eq!(impact.kind, "minecraft:snowball");
    assert!((impact.position[2] - (z + 6.0 - 0.6)).abs() < 0.01);
    assert!(health(&field.server, field.leo) < before);
    let [added, moved, removed] = seen(&field.server.packets(field.leo));
    assert_eq!([added, removed], [1, 1]);
    assert!(moved >= 2);
}

#[test]
fn a_snowball_thrown_at_the_ground_hits_the_top_of_a_block() {
    let [x, y, z] = SPAWN;
    let mut field = field(face([x + 9.0, y, z], 90.0));
    field.server.ticks(5);
    field.server.click_air(field.ana);
    field.server.ticks(5);
    let struck = field
        .impacts
        .try_recv()
        .map(|impact| (impact.struck, impact.position[1]));
    let below = [x, y - 1.0, z].map(|axis| axis.floor() as i32);
    let ground = Struck::Block {
        position: below,
        face: 1,
    };
    assert_eq!(struck, Ok((ground, y)));
    assert!(field.impacts.try_recv().is_err());
}

#[test]
fn a_fast_arrow_never_skips_a_thin_wall_or_a_player() {
    let [x, y, z] = SPAWN;
    let mut field = field(move |level, _, leo| {
        if let Some(mut player) = level.player(leo) {
            assert!(player.teleport([x, y, z + 25.0]));
        }
        let arrow = Projectile::arrow().with_gravity(0.0).with_drag(0.0);
        let start = [x, y + 1.0, z + 2.0];
        assert!(
            level
                .launch(arrow, None, start, [0.0, 0.0, 900.0])
                .is_some()
        );
    });
    field.server.ticks(4);
    let struck = field.impacts.try_recv().map(|impact| impact.struck);
    assert_eq!(struck, Ok(Struck::Player(field.leo)));
}

#[test]
fn wrong_numbers_and_too_many_projectiles_are_refused() {
    let [x, y, z] = SPAWN;
    let field = field(move |level, _, _| {
        let ball = || Projectile::snowball().with_gravity(0.0).with_drag(1.0);
        let place = [x, y + 20.0, z];
        for wrong in [f32::NAN, f32::INFINITY, f32::MAX] {
            assert_eq!(level.launch(ball(), None, place, [wrong, 0.0, 0.0]), None);
        }
        assert_eq!(level.launch(ball(), None, [f32::NAN, y, z], [0.0; 3]), None);
        let ids: Vec<u64> = (0..MAX_PROJECTILES)
            .filter_map(|_| level.launch(ball(), None, place, [0.0; 3]))
            .collect();
        assert_eq!(ids.len(), MAX_PROJECTILES);
        assert_eq!(level.launch(ball(), None, place, [0.0; 3]), None);
        for id in &ids[1..] {
            assert!(level.remove_projectile(*id));
        }
        assert!(!level.remove_projectile(ids[1]));
    });
    let mut server = field.server;
    server.ticks(3);
    assert_eq!(seen(&server.packets(field.leo)), [1, 3, 0]);
    server.ticks(PROJECTILE_LIFE_TICKS);
    assert_eq!(seen(&server.packets(field.leo))[2], 1);
    assert!(field.impacts.try_recv().is_err());
    assert!(
        server
            .player(field.ana)
            .is_some_and(|player| player.health() > 0.0)
    );
}

#[test]
fn a_projectile_leaving_the_top_of_a_block_does_not_hit_it() {
    let [x, y, z] = SPAWN;
    let mut field = field(move |level, _, _| {
        let place = [x + 3.0, y, z];
        let ball = Projectile::snowball();
        assert!(level.launch(ball, None, place, [0.0, 0.5, 0.0]).is_some());
    });
    field.server.ticks(5);
    assert!(field.impacts.try_recv().is_err());
    field.server.ticks(60);
    let landed = field.impacts.try_recv().map(|impact| impact.struck);
    let ground = Struck::Block {
        position: [x + 3.0, y - 1.0, z].map(|axis| axis.floor() as i32),
        face: 1,
    };
    assert_eq!(landed, Ok(ground));
}

#[test]
fn a_module_knows_what_a_player_aims_at() {
    let [x, y, z] = SPAWN;
    let (sender, aims) = channel();
    let mut field = field(move |level, ana, leo| {
        face([x, y, z + 6.0], 0.0)(level, ana, leo);
        let aim = |level: &mut Control<'_, Snowballs>, distance| {
            level
                .player(ana)
                .and_then(|player| player.aims_at(distance))
        };
        let far = aim(level, 50.0);
        let short = aim(level, 5.0);
        let nothing = aim(level, f32::NAN);
        if let Some(mut player) = level.player(ana) {
            player.hide_player(leo);
            assert!(player.teleport_facing(SPAWN, [90.0, 0.0]));
        }
        let ground = aim(level, f32::INFINITY);
        assert_eq!(sender.send([far, short, nothing, ground]), Ok(()));
    });
    field.server.ticks(2);
    let Ok([Some(far), None, None, Some(ground)]) = aims.try_recv() else {
        unreachable!("only the player and the ground are ahead");
    };
    assert_eq!(far.struck, Struck::Player(field.leo));
    assert!((far.distance - 5.7).abs() < 0.01);
    assert!((far.position[2] - (z + 5.7)).abs() < 0.01);
    let Aim {
        struck: Struck::Block { position, face },
        ..
    } = ground
    else {
        unreachable!("the ground is made of blocks");
    };
    assert_eq!((position[1], face), (63, 1));
    assert!((ground.distance - 1.62).abs() < 0.01);
}

#[test]
fn a_snowball_passes_through_a_player_hidden_from_its_thrower() {
    let [x, y, z] = SPAWN;
    let mut field = field(move |level, ana, leo| {
        face([x, y, z + 6.0], 0.0)(level, ana, leo);
        if let Some(mut player) = level.player(ana) {
            player.hide_player(leo);
        }
    });
    field.server.ticks(5);
    let before = health(&field.server, field.leo);
    field.server.click_air(field.ana);
    field.server.ticks(60);
    let struck: Vec<Struck> = field.impacts.try_iter().map(|hit| hit.struck).collect();
    assert_eq!(struck.len(), 1);
    assert!(!struck.contains(&Struck::Player(field.leo)));
    assert_eq!(health(&field.server, field.leo), before);
}
