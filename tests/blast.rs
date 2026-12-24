use std::sync::mpsc::{Sender, channel};

use xo_nbt::NbtTag;
use xo_player::{Blast, Control, Level, LevelSettings, Module, PlayerId, Zone};
use xo_protocol::{GameMode, GamePacket};
use xo_testing::{SPAWN, TestServer, catalog};
use xo_world::World;

type Act = Box<dyn FnOnce(&mut Control<'_, Once>) + Send>;

struct Once(Option<Act>);

impl Module for Once {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        if let Some(act) = self.0.take() {
            act(level);
        }
    }
}

fn arena() -> (TestServer, PlayerId, PlayerId) {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    let (ana, leo) = (server.join("Ana"), server.join("Leo"));
    server.ticks(20);
    server.packets(ana);
    (server, ana, leo)
}

fn act<R: Send + 'static>(
    server: &mut TestServer,
    act: impl FnOnce(&mut Control<'_, Once>) -> R + Send + 'static,
) -> R {
    let (sender, results) = channel();
    let once = Once(Some(Box::new(move |level| {
        assert!(sender.send(act(level)).is_ok());
    })));
    assert_eq!(server.level_mut().install(once), Ok(()));
    server.start();
    let Ok(result) = results.recv() else {
        unreachable!("the module has started");
    };
    server.ticks(2);
    result
}

fn put(level: &mut Control<'_, Once>, name: &str, place: [i32; 3]) {
    let block = level.block(name);
    assert_eq!(
        block.map(|block| level.set_block(place, block)),
        Some(Ok(()))
    );
}

fn ground() -> [i32; 3] {
    let [x, y, z] = SPAWN;
    [x, y - 1.0, z].map(|axis| axis.floor() as i32)
}

#[test]
fn an_explosion_opens_a_hole_and_drops_what_stood_on_it() {
    let (mut server, ana, _) = arena();
    let [x, y, z] = ground();
    let hard = [x + 1, y, z];
    let torch = [x, y + 1, z - 1];
    let blast = act(&mut server, move |level| {
        put(level, "obsidian", hard);
        put(level, "torch", torch);
        level.explode([SPAWN[0], SPAWN[1] + 0.1, SPAWN[2]], 4.0, |_, _| true)
    });
    let broken = blast.map(|blast| blast.broken).unwrap_or_default();
    assert!((10..200).contains(&broken.len()), "{}", broken.len());
    assert!(broken.iter().any(|(place, _)| *place == torch));
    assert_eq!(server.block_at([x, y, z]), Some("minecraft:air"));
    assert_eq!(server.block_at(torch), Some("minecraft:air"));
    assert_eq!(server.block_at(hard), Some("minecraft:obsidian"));
    let mut places: Vec<_> = broken.iter().map(|(place, _)| *place).collect();
    places.sort_unstable();
    places.dedup();
    assert_eq!(places.len(), broken.len());
    let packets = server.packets(ana);
    let is_heard = |packet: &GamePacket| matches!(packet, GamePacket::PlaySound(sound) if sound.name == "random.explode");
    assert!(packets.iter().any(is_heard));
    assert!(
        packets
            .iter()
            .any(|packet| matches!(packet, GamePacket::SpawnParticle(_)))
    );
}

#[test]
fn an_unknown_block_is_only_broken_in_creative() {
    let (mut server, ana, leo) = arena();
    let [x, y, z] = ground();
    let place = [x + 1, y + 1, z];
    let blast = act(&mut server, move |level| {
        put(level, "unknown", place);
        if let Some(mut leo) = level.player(leo) {
            leo.set_game_mode(GameMode::Creative);
        }
        level.explode([SPAWN[0], SPAWN[1] + 0.1, SPAWN[2]], 4.0, |_, _| true)
    });
    assert!(blast.is_some_and(|blast| !blast.broken.is_empty()));
    assert_eq!(server.block_at(place), Some("minecraft:unknown"));
    server.break_block(ana, place);
    server.ticks(40);
    assert_eq!(server.block_at(place), Some("minecraft:unknown"));
    server.break_block(leo, place);
    server.ticks(2);
    assert_eq!(server.block_at(place), Some("minecraft:air"));
}

#[test]
fn a_module_chooses_which_blocks_an_explosion_breaks() {
    let (mut server, _, _) = arena();
    let [x, y, z] = ground();
    let wool = [x, y + 1, z + 1];
    let blast = act(&mut server, move |level| {
        put(level, "white_wool", wool);
        level.explode(SPAWN, 3.0, |_, name| name.ends_with("_wool"))
    });
    let broken = blast.map(|blast| blast.broken).unwrap_or_default();
    assert_eq!(
        broken.iter().map(|(place, _)| *place).collect::<Vec<_>>(),
        [wool]
    );
    assert_ne!(server.block_at([x, y, z]), Some("minecraft:air"));
}

#[test]
fn an_explosion_reaches_the_players_it_sees() {
    let (mut server, ana, leo) = arena();
    let [x, y, z] = SPAWN;
    let [wall_x, wall_y, wall_z] = ground();
    let (open, covered) = act(&mut server, move |level| {
        for (id, place) in [(ana, [x + 2.0, y, z]), (leo, [x - 4.0, y, z])] {
            assert!(
                level
                    .player(id)
                    .is_some_and(|mut player| player.teleport(place))
            );
        }
        let open = level.explode([x, y + 0.5, z], 4.0, |_, _| false);
        for up in 1..=3 {
            for across in -2..=2 {
                put(
                    level,
                    "obsidian",
                    [wall_x - 2, wall_y + up, wall_z + across],
                );
            }
        }
        (open, level.explode([x, y + 0.5, z], 4.0, |_, _| false))
    });
    let reached = |blast: Option<Blast>| blast.map(|blast| blast.reached).unwrap_or_default();
    let (open, covered) = (reached(open), reached(covered));
    assert_eq!(
        open.iter().map(|hit| hit.id).collect::<Vec<_>>(),
        [ana, leo]
    );
    assert!(open[0].damage > open[1].damage && open[1].damage >= 1.0);
    assert!(open[0].push[0] > 0.0 && open[1].push[0] < 0.0);
    assert_eq!(covered.iter().map(|hit| hit.id).collect::<Vec<_>>(), [ana]);
}

#[test]
fn wrong_numbers_do_not_explode() {
    let (mut server, _, _) = arena();
    let none = act(&mut server, |level| {
        [f32::NAN, f32::INFINITY, 0.0, -3.0]
            .map(|power| level.explode(SPAWN, power, |_, _| true).is_none())
    });
    assert_eq!(none, [true; 4]);
    let far = act(&mut server, |level| {
        level.explode([3e7, 64.0, 3e7], f32::MAX, |_, _| true)
    });
    assert_eq!(far, Some(Blast::default()));
}

#[test]
fn the_blocks_resist_explosions_like_in_the_game() {
    let Ok(catalog) = catalog() else {
        unreachable!("the game data is valid");
    };
    let resistance = |name: &str| {
        let mining = catalog.mining.block(&format!("minecraft:{name}"));
        mining.map(|mining| mining.resistance)
    };
    for (name, expected) in [
        ("stone", 6.0),
        ("obsidian", 1200.0),
        ("end_stone", 9.0),
        ("dirt", 0.5),
    ] {
        assert_eq!(resistance(name), Some(expected), "{name}");
    }
    assert_eq!(resistance("bedrock"), None);
}

fn compound(fields: &[(&str, NbtTag)]) -> NbtTag {
    let fields = fields.iter();
    NbtTag::Compound(
        fields
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect(),
    )
}

fn chest_data(partner_x: i32) -> NbtTag {
    let diamonds = compound(&[
        ("Slot", NbtTag::Byte(0)),
        ("Name", NbtTag::String("minecraft:diamond".to_owned())),
        ("Count", NbtTag::Byte(3)),
        ("Damage", NbtTag::Short(0)),
    ]);
    compound(&[
        ("id", NbtTag::String("Chest".to_owned())),
        ("Items", NbtTag::List(vec![diamonds])),
        ("pairx", NbtTag::Int(partner_x)),
        ("pairz", NbtTag::Int(3)),
    ])
}

#[test]
fn an_explosion_takes_whole_beds_and_gives_what_the_chests_held() {
    let Ok(catalog) = catalog() else {
        unreachable!("the game data is valid");
    };
    let named = |name: &str| catalog.blocks.default_state(name).unwrap_or_default();
    let bed = |is_head: i8| {
        let mut states = catalog.blocks.states_of("minecraft:bed");
        let half = states.find(|state| {
            let direction = state.states.get("direction").and_then(NbtTag::as_i32);
            let head = state.states.get("head_piece_bit").and_then(NbtTag::as_i8);
            direction == Some(0) && head == Some(is_head)
        });
        half.and_then(|half| catalog.blocks.hash(&half.name, &half.states))
            .unwrap_or_default()
    };
    let (foot, head) = ([6, 64, 5], [6, 64, 6]);
    let (near, far) = ([3, 64, 3], [4, 64, 3]);
    let mut layers = vec![named("minecraft:air"); 127];
    layers.push(named("minecraft:stone"));
    let mut world = World::flat(named("minecraft:air"), &layers);
    world.load([0, 0], world.generate([0, 0]));
    let chest = named("minecraft:chest");
    for (place, block) in [(foot, bed(0)), (head, bed(1)), (near, chest), (far, chest)] {
        assert_eq!(world.set(place, block), Ok(()));
    }
    assert_eq!(world.set_block_data(near, chest_data(4)), Ok(()));
    assert_eq!(world.set_block_data(far, chest_data(3)), Ok(()));
    let settings = LevelSettings {
        game_mode: GameMode::Survival,
        position: SPAWN,
        world_name: "xo".to_owned(),
        time: 0,
        daylight_cycle: false,
        max_chunk_radius: 4,
        max_players: 8,
    };
    let mut level = Level::new(world, catalog.clone(), settings);
    let (sender, results) = channel();
    let once = Once(Some(Box::new(move |level| {
        let blast = level.explode([5.0, 64.5, 4.5], 4.0, |place, _| {
            place == near || place == head
        });
        assert_eq!(sender.send(blast), Ok(()));
    })));
    assert_eq!(level.install(once), Ok(()));
    level.start(&mut Vec::new());
    let blast = results.try_recv().ok().flatten().unwrap_or_default();
    let mut broken: Vec<_> = blast.broken.iter().map(|(place, _)| *place).collect();
    broken.sort_unstable();
    assert_eq!(broken, [near, foot, head]);
    let spilled = blast.spilled.iter();
    let spilled: Vec<_> = spilled
        .map(|(place, stack)| (*place, stack.count))
        .collect();
    assert_eq!(spilled, [(near, 3)]);
    let left = level.world().block_data(far);
    assert!(left.is_some_and(|data| data.get("Items").is_some() && data.get("pairx").is_none()));
}

struct Restorer(Sender<Zone>);

impl Module for Restorer {
    type Player = ();

    fn edited(&mut self, level: &mut Control<'_, Self>, zone: Zone) {
        assert_eq!(self.0.send(zone), Ok(()));
        let glass = level.block("glass");
        assert!(glass.is_some_and(|glass| level.fill(zone, glass).is_ok()));
    }
}

#[test]
fn a_module_that_restores_blocks_hears_only_real_changes() {
    let (mut server, _, _) = arena();
    let (sender, edits) = channel();
    assert_eq!(server.level_mut().install(Restorer(sender)), Ok(()));
    let blast = act(&mut server, |level| {
        level.explode([SPAWN[0], SPAWN[1] - 0.5, SPAWN[2]], 6.0, |_, _| true)
    });
    let broken = blast.map_or(0, |blast| blast.broken.len());
    server.ticks(5);
    let edits: Vec<Zone> = edits.try_iter().collect();
    assert!(broken > 1);
    assert_eq!(edits.len(), 2 * broken);
    assert!(edits.iter().all(|zone| zone.volume() == 1));
}
