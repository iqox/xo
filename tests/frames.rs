use xo_gameplay::frames;
use xo_nbt::NbtTag;
use xo_player::{
    BlockBreak, Control, Decision, INVENTORY_SLOTS, MAX_DROPPED_ITEMS_PER_CHUNK, Module, Modules,
    PlayerId, PlayerView, TICKS_BETWEEN_USES, Terrain, UNLOAD_INTERVAL_TICKS,
};
use xo_protocol::{
    BLOCK_ACTION_PREDICT_DESTROY, BlockAction, GameMode, GamePacket, INPUT_START_SNEAKING,
    WORLD_EVENT_FRAME_TURNED,
};
use xo_testing::{GROUND, TestServer};

const WALL: [i32; 3] = [2, GROUND + 2, 3];
const FRAME: [i32; 3] = [2, GROUND + 2, 2];
const NORTH: u8 = 2;

struct Orders;

impl Module for Orders {
    type Player = ();

    fn said(&mut self, level: &mut Control<'_, Self>, _: PlayerId, line: &xo_player::ChatLine) {
        let sword = level.item("diamond_sword", 1).unwrap();
        for _ in 0..MAX_DROPPED_ITEMS_PER_CHUNK {
            if line.message == "crowd" {
                level.drop_item([12, GROUND + 1, 12], sword.clone());
            }
        }
    }
}

fn server_of(mode: GameMode, modules: &Modules) -> TestServer {
    let mut server = TestServer::with_modules(mode, modules).unwrap();
    server.start();
    server
}

fn framed_in(mode: GameMode) -> (TestServer, PlayerId) {
    let modules = Modules::default().with(|| Orders).with(frames::module);
    with_frame(server_of(mode, &modules), "frame")
}

fn with_frame(mut server: TestServer, frame: &str) -> (TestServer, PlayerId) {
    let ana = server.join("Ana");
    server.tick();
    let [x, y, z] = WALL;
    server.console(&format!("fill {x} {y} {z} {x} {y} {z} stone"));
    assert!(server.hold(ana, frame, 1));
    server.click_face(ana, WALL, NORTH);
    wait(&mut server);
    server.packets(ana);
    (server, ana)
}

fn wait(server: &mut TestServer) {
    server.ticks(u32::from(TICKS_BETWEEN_USES) + 1);
}

fn click(server: &mut TestServer, id: PlayerId) {
    server.click_face(id, FRAME, NORTH);
    wait(server);
}

fn hit(server: &mut TestServer, id: PlayerId) {
    server.break_block(id, FRAME);
    wait(server);
}

fn shown(server: &TestServer) -> Option<String> {
    let item = server.level().framed_item(FRAME)?;
    assert_eq!(item.count, 1);
    server.level().item_name(&item).map(str::to_owned)
}

fn rotation(server: &TestServer) -> Option<f32> {
    match server
        .level()
        .world()
        .block_data(FRAME)?
        .get("ItemRotation")
    {
        Some(NbtTag::Float(turned)) => Some(*turned),
        _ => None,
    }
}

fn carried(server: &TestServer, id: PlayerId, name: &str) -> u16 {
    let inventory = server.player(id).unwrap().inventory();
    let slots = (0..INVENTORY_SLOTS).filter_map(|slot| inventory.slot(slot));
    let wanted = slots.filter(|stack| server.level().item_name(stack) == Some(name));
    wanted.map(|stack| stack.count).sum()
}

fn on_floor(server: &TestServer, name: &str) -> u16 {
    let items = server.level().dropped_items().iter();
    let wanted = items.filter(|(_, item)| server.level().item_name(item.stack()) == Some(name));
    wanted.map(|(_, item)| item.stack().count).sum()
}

fn everywhere(server: &TestServer, ids: &[PlayerId], name: &str) -> u16 {
    let carried: u16 = ids.iter().map(|id| carried(server, *id, name)).sum();
    let framed = u16::from(shown(server).as_deref() == Some(name));
    carried + framed + on_floor(server, name)
}

#[test]
fn frames_hang_on_walls_floors_and_ceilings() {
    for (frame, name, id) in [
        ("frame", "minecraft:frame", "ItemFrame"),
        ("glow_frame", "minecraft:glow_frame", "GlowItemFrame"),
    ] {
        let modules = Modules::default().with(frames::module);
        let (mut server, ana) = with_frame(server_of(GameMode::Survival, &modules), frame);
        assert_eq!(server.block_at(FRAME), Some(name));
        let block = server.level().world().block(FRAME).unwrap();
        let facing = server.level().block_property(block, "facing_direction");
        assert_eq!(facing, Some(2));
        let data = server.level().world().block_data(FRAME).unwrap();
        assert_eq!(data.get("id").and_then(NbtTag::as_str), Some(id));
        assert_eq!(carried(&server, ana, name), 0);

        assert!(server.hold(ana, frame, 1));
        server.click_face(ana, [1, GROUND, 1], 1);
        let block = server.level().world().block([1, GROUND + 1, 1]).unwrap();
        let facing = server.level().block_property(block, "facing_direction");
        assert_eq!(facing, Some(1));
    }
}

#[test]
fn an_item_goes_in_turns_and_comes_out_before_the_frame_breaks() {
    let (mut server, ana) = framed_in(GameMode::Survival);
    click(&mut server, ana);
    assert_eq!(shown(&server), None);
    assert!(server.hold(ana, "diamond", 3));
    click(&mut server, ana);
    assert_eq!(shown(&server).as_deref(), Some("minecraft:diamond"));
    assert_eq!(carried(&server, ana, "minecraft:diamond"), 2);
    let mut turns = Vec::new();
    for _ in 0..9 {
        turns.extend(rotation(&server));
        click(&mut server, ana);
    }
    assert_eq!(
        turns,
        [0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0, 0.0]
    );
    assert_eq!(carried(&server, ana, "minecraft:diamond"), 2);
    hit(&mut server, ana);
    assert_eq!(shown(&server), None);
    assert_eq!(server.block_at(FRAME), Some("minecraft:frame"));
    assert_eq!(everywhere(&server, &[ana], "minecraft:diamond"), 3);
}

#[test]
fn others_see_what_the_frame_shows() {
    let (mut server, ana) = framed_in(GameMode::Survival);
    let leo = server.join("Leo");
    server.ticks(5);
    assert!(server.hold(ana, "diamond", 1));
    click(&mut server, ana);
    server.packets(leo);
    click(&mut server, ana);
    let packets = server.packets(leo);
    assert!(packets.iter().any(|packet| {
        matches!(packet, GamePacket::BlockActorData(shown)
            if shown.position == FRAME && shown.data.get("Item").is_some())
    }));
    assert!(packets.iter().any(|packet| {
        matches!(packet, GamePacket::WorldEvent(event) if event.event == WORLD_EVENT_FRAME_TURNED)
    }));
}

#[test]
fn one_blow_in_creative_never_takes_the_item_and_the_frame() {
    let (mut server, ana) = framed_in(GameMode::Creative);
    assert!(server.hold(ana, "diamond", 1));
    click(&mut server, ana);
    assert_eq!(carried(&server, ana, "minecraft:diamond"), 1);
    server.break_block(ana, FRAME);
    server.break_block(ana, FRAME);
    assert_eq!(server.block_at(FRAME), Some("minecraft:frame"));
    assert_eq!(shown(&server), None);
    wait(&mut server);
    hit(&mut server, ana);
    assert_eq!(server.block_at(FRAME), Some("minecraft:air"));
    assert_eq!(server.level().dropped_items().iter().count(), 0);
}

#[test]
fn two_players_in_one_tick_neither_copy_nor_lose_items() {
    let (mut server, ana) = framed_in(GameMode::Survival);
    let leo = server.join("Leo");
    server.ticks(5);
    let both = [ana, leo];
    for id in both {
        assert!(server.hold(id, "diamond", 1));
    }
    for id in both {
        server.click_face(id, FRAME, NORTH);
    }
    assert_eq!(everywhere(&server, &both, "minecraft:diamond"), 2);
    assert_eq!(carried(&server, leo, "minecraft:diamond"), 1);
    wait(&mut server);
    for id in both {
        server.break_block(id, FRAME);
    }
    assert_eq!(shown(&server), None);
    assert_eq!(on_floor(&server, "minecraft:diamond"), 1);
    assert_eq!(server.block_at(FRAME), Some("minecraft:frame"));
    server.ticks(60);
    assert_eq!(everywhere(&server, &both, "minecraft:diamond"), 2);
}

#[test]
fn far_and_unloaded_frames_are_left_alone() {
    let (mut server, ana) = framed_in(GameMode::Survival);
    assert!(server.hold(ana, "diamond", 1));
    server.console("tp Ana 30 64 30");
    server.input(ana, |_| {});
    click(&mut server, ana);
    assert_eq!(shown(&server), None);
    server.click_face(ana, [90_000, GROUND, 90_000], NORTH);
    server.break_block(ana, [90_000, GROUND, 90_000]);
    server.click_face(ana, FRAME, u8::MAX);
    server.console("tp Ana 0 64 0");
    server.input(ana, |_| {});
    click(&mut server, ana);
    assert_eq!(shown(&server).as_deref(), Some("minecraft:diamond"));
    server.console("tp Ana 30 64 30");
    server.input(ana, |_| {});
    hit(&mut server, ana);
    assert_eq!(shown(&server).as_deref(), Some("minecraft:diamond"));

    server.console("tp Ana 0 64 0");
    server.input(ana, |_| {});
    for mode in ["adventure", "spectator"] {
        server.console(&format!("gamemode {mode} Ana"));
        click(&mut server, ana);
        hit(&mut server, ana);
        assert_eq!(rotation(&server), Some(0.0), "{mode}");
        assert_eq!(shown(&server).as_deref(), Some("minecraft:diamond"));
    }
}

struct Museum;

impl Module for Museum {
    type Player = ();

    fn may_use(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        _: &Terrain<'_>,
        _: [i32; 3],
    ) -> Decision {
        visitor(player)
    }

    fn may_break(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        _: &Terrain<'_>,
        _: &mut BlockBreak,
    ) -> Decision {
        visitor(player)
    }
}

fn visitor(player: &PlayerView<'_, ()>) -> Decision {
    if player.profile.name == "Leo" {
        Decision::Refuse(String::new())
    } else {
        Decision::Allow
    }
}

#[test]
fn a_protected_frame_can_be_neither_turned_nor_emptied() {
    let modules = Modules::default().with(|| Museum).with(frames::module);
    let (mut server, ana) = with_frame(server_of(GameMode::Survival, &modules), "frame");
    let leo = server.join("Leo");
    server.ticks(5);
    assert!(server.hold(leo, "dirt", 1));
    click(&mut server, leo);
    assert_eq!(shown(&server), None);
    assert!(server.hold(ana, "diamond", 1));
    click(&mut server, ana);
    click(&mut server, leo);
    assert_eq!(rotation(&server), Some(0.0));
    hit(&mut server, leo);
    assert_eq!(shown(&server).as_deref(), Some("minecraft:diamond"));
    assert_eq!(carried(&server, leo, "minecraft:dirt"), 1);
}

#[test]
fn a_frame_falls_with_its_wall_and_keeps_nothing() {
    for mode in [GameMode::Survival, GameMode::Creative] {
        let (mut server, ana) = framed_in(mode);
        assert!(server.hold(ana, "diamond", 1));
        click(&mut server, ana);
        assert!(server.hold(ana, "stone", 1));
        server.break_block(ana, WALL);
        for _ in 0..200 {
            server.input(ana, |_| {});
            server.tick();
        }
        server.input(ana, |input| {
            input.block_actions.push(BlockAction {
                action: BLOCK_ACTION_PREDICT_DESTROY,
                position: WALL,
                face: NORTH.into(),
            });
        });
        server.tick();
        server.tick();
        assert_eq!(server.block_at(FRAME), Some("minecraft:air"));
        assert_eq!(on_floor(&server, "minecraft:diamond"), 1);
        assert_eq!(on_floor(&server, "minecraft:frame"), 1);
        assert!(server.level().world().block_data(FRAME).is_none());
    }
}

#[test]
fn a_crowded_chunk_keeps_the_item_in_the_frame() {
    let (mut server, ana) = framed_in(GameMode::Survival);
    assert!(server.hold(ana, "diamond", 1));
    click(&mut server, ana);
    server.say(ana, "crowd");
    server.tick();
    assert_eq!(
        server.level().dropped_items().iter().count(),
        MAX_DROPPED_ITEMS_PER_CHUNK
    );
    hit(&mut server, ana);
    assert_eq!(shown(&server).as_deref(), Some("minecraft:diamond"));
}

#[test]
fn a_frame_comes_back_from_the_disk() {
    let (mut server, ana) = framed_in(GameMode::Survival);
    assert!(server.hold(ana, "diamond", 1));
    click(&mut server, ana);
    click(&mut server, ana);
    server.console("tp Ana 3000 64 3000");
    for _ in 0..UNLOAD_INTERVAL_TICKS * 3 {
        server.input(ana, |_| {});
        server.tick();
        server.save();
    }
    assert_eq!(server.block_at(FRAME), None);
    server.console("tp Ana 0 64 0");
    for _ in 0..20 {
        server.input(ana, |_| {});
        server.tick();
    }
    assert_eq!(server.block_at(FRAME), Some("minecraft:frame"));
    assert_eq!(shown(&server).as_deref(), Some("minecraft:diamond"));
    assert_eq!(rotation(&server), Some(45.0));
}

#[test]
fn an_item_xo_does_not_know_stays_in_its_frame() {
    let catalog = xo_testing::catalog().unwrap();
    let state = |name: &str| catalog.blocks.default_state(name).unwrap();
    let mut layers = vec![state("minecraft:air"); 127];
    layers.push(state("minecraft:stone"));
    let mut world = xo_world::World::flat(state("minecraft:air"), &layers);
    world.load([0, 0], world.generate([0, 0]));
    let mut states = catalog
        .blocks
        .state(state("minecraft:frame"))
        .unwrap()
        .states
        .clone();
    states.insert("facing_direction".to_owned(), NbtTag::Int(2));
    let frame = catalog.blocks.hash("minecraft:frame", &states).unwrap();
    world.set(WALL, state("minecraft:stone")).unwrap();
    world.set(FRAME, frame).unwrap();
    let item = [
        ("Name", NbtTag::String("lost:relic".to_owned())),
        ("Count", NbtTag::Byte(1)),
        ("Damage", NbtTag::Short(0)),
    ]
    .map(|(name, value)| (name.to_owned(), value));
    let data = NbtTag::Compound(
        [
            ("id".to_owned(), NbtTag::String("ItemFrame".to_owned())),
            ("Item".to_owned(), NbtTag::Compound(item.into())),
            ("ItemRotation".to_owned(), NbtTag::Byte(7)),
        ]
        .into(),
    );
    world.set_block_data(FRAME, data).unwrap();
    let mut server = TestServer::with_world(GameMode::Creative, world).unwrap();
    assert_eq!(server.level_mut().install(frames::module()), Ok(()));
    server.start();
    let ana = server.join("Ana");
    server.tick();
    let name = |server: &TestServer| {
        let data = server.level().world().block_data(FRAME)?;
        let name = data.get("Item")?.get("Name")?.as_str()?;
        Some(name.to_owned())
    };
    hit(&mut server, ana);
    server.break_block(ana, WALL);
    server.tick();
    let [x, y, z] = WALL;
    server.console(&format!("fill {x} {y} {z} {x} {y} {z} air"));
    server.tick();
    assert_eq!(name(&server).as_deref(), Some("lost:relic"));
    click(&mut server, ana);
    assert_eq!(rotation(&server), Some(0.0));
}

#[test]
fn a_box_in_a_frame_does_not_tell_what_it_holds() {
    let list = NbtTag::List(vec![NbtTag::Byte(1)]);
    let tag = NbtTag::Compound([("Items".to_owned(), list)].into());
    let item = NbtTag::Compound([("tag".to_owned(), tag)].into());
    let data = NbtTag::Compound([("Item".to_owned(), item)].into());
    let seen = xo_world::visible_block_data(&data);
    let tag = seen.get("Item").and_then(|item| item.get("tag")).unwrap();
    assert!(tag.get("Items").is_none());
}

#[test]
fn a_block_is_placed_against_a_frame_when_sneaking_or_without_the_part() {
    let (mut server, ana) = framed_in(GameMode::Survival);
    assert!(server.hold(ana, "dirt", 1));
    server.press(ana, INPUT_START_SNEAKING);
    server.click_face(ana, FRAME, NORTH);
    assert_eq!(shown(&server), None);
    assert_eq!(server.block_at([2, GROUND + 2, 1]), Some("minecraft:dirt"));

    let plain = server_of(GameMode::Survival, &Modules::default());
    let (mut server, ana) = with_frame(plain, "frame");
    assert!(server.hold(ana, "diamond", 1));
    click(&mut server, ana);
    assert_eq!(shown(&server), None);
    assert_eq!(carried(&server, ana, "minecraft:diamond"), 1);
}
