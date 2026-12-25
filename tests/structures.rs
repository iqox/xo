use std::collections::BTreeMap;
use std::sync::mpsc;

use bytes::BytesMut;
use xo_binary::{Reader, Writer};
use xo_nbt::{NbtEncoding, NbtTag};
use xo_protocol::{BlockPalette, GameMode};
use xo_server::api::{
    Access, Call, Caller, Command, Control, EditError, MAX_FILLED_BLOCKS, MAX_STRUCTURE_BYTES,
    MAX_STRUCTURE_PALETTE, Mirror, Module, Reply, Structure, StructureError, Zone,
};
use xo_testing::{TestServer, catalog};
use xo_world::{MAX_Y, MIN_Y, WorldError};

enum Order {
    Build(Vec<([i32; 3], u32)>),
    FillChest([i32; 3], usize, &'static str, u16),
    WriteSign([i32; 3], &'static str),
    Capture(Zone),
    Paste(Structure, [i32; 3]),
}

enum Outcome {
    Captured(Result<Structure, EditError>),
    PasteStarted(Result<(), StructureError>),
    PasteFinished(Result<(), EditError>),
}

struct Mason {
    orders: mpsc::Receiver<Order>,
    outcomes: mpsc::Sender<Outcome>,
}

impl Module for Mason {
    type Player = ();

    fn commands(&self) -> Vec<Command> {
        vec![Command {
            name: "mason",
            aliases: &[],
            description: "Runs structure test orders",
            access: Access::Operator,
            overloads: vec![vec![]],
        }]
    }

    fn run(
        &mut self,
        level: &mut Control<'_, Self>,
        _: Caller,
        _: &Call,
    ) -> Result<Vec<Reply>, Reply> {
        while let Ok(order) = self.orders.try_recv() {
            match order {
                Order::Build(blocks) => {
                    for (position, block) in blocks {
                        level.set_block(position, block).unwrap();
                    }
                }
                Order::FillChest(position, slot, name, count) => {
                    let stack = level.item(name, count);
                    assert!(level.set_chest_item(position, slot, stack));
                }
                Order::WriteSign(position, text) => {
                    assert!(level.write_sign(position, text));
                }
                Order::Capture(zone) => {
                    let _ = self.outcomes.send(Outcome::Captured(level.capture(zone)));
                }
                Order::Paste(structure, corner) => {
                    let outcomes = self.outcomes.clone();
                    let started = level.paste(structure, corner, move |_, _, result| {
                        let _ = outcomes.send(Outcome::PasteFinished(result));
                    });
                    let _ = self.outcomes.send(Outcome::PasteStarted(started));
                }
            }
        }
        Ok(Vec::new())
    }
}

struct Rig {
    server: TestServer,
    orders: mpsc::Sender<Order>,
    outcomes: mpsc::Receiver<Outcome>,
}

impl Rig {
    fn new() -> Self {
        let (order_tx, order_rx) = mpsc::channel();
        let (outcome_tx, outcome_rx) = mpsc::channel();
        let mut server = TestServer::new(GameMode::Survival).unwrap();
        server
            .level_mut()
            .install(Mason {
                orders: order_rx,
                outcomes: outcome_tx,
            })
            .unwrap();
        server.start();
        server.join("Ana");
        server.ticks(4);
        Self {
            server,
            orders: order_tx,
            outcomes: outcome_rx,
        }
    }

    fn run(&mut self, order: Order) {
        self.orders.send(order).unwrap();
        self.server.console("mason");
    }

    fn capture(&mut self, zone: Zone) -> Result<Structure, EditError> {
        self.run(Order::Capture(zone));
        loop {
            match self.outcomes.recv().unwrap() {
                Outcome::Captured(result) => return result,
                Outcome::PasteStarted(_) | Outcome::PasteFinished(_) => {}
            }
        }
    }

    fn paste(&mut self, structure: Structure, corner: [i32; 3]) -> Result<(), StructureError> {
        self.run(Order::Paste(structure, corner));
        let started = loop {
            match self.outcomes.recv().unwrap() {
                Outcome::PasteStarted(result) => break result,
                Outcome::Captured(_) | Outcome::PasteFinished(_) => {}
            }
        };
        started?;
        loop {
            self.server.tick();
            while let Ok(outcome) = self.outcomes.try_recv() {
                if let Outcome::PasteFinished(result) = outcome {
                    return result.map_err(StructureError::from);
                }
            }
        }
    }
}

fn palette() -> &'static BlockPalette {
    &catalog().unwrap().blocks
}

fn block_with(name: &str, updates: &[(&str, NbtTag)]) -> u32 {
    let blocks = palette();
    let default = blocks.default_state(name).unwrap();
    let mut states = blocks.state(default).unwrap().states.clone();
    for (key, value) in updates {
        states.insert((*key).to_owned(), value.clone());
    }
    blocks.hash(name, &states).unwrap()
}

fn door_name() -> &'static str {
    let blocks = palette();
    if blocks.default_state("minecraft:oak_door").is_some() {
        "minecraft:oak_door"
    } else {
        "minecraft:wooden_door"
    }
}

fn state_at(server: &TestServer, position: [i32; 3], key: &str) -> Option<NbtTag> {
    let block = server.level().world().block(position)?;
    let state = palette().state(block)?;
    state.states.get(key).cloned()
}

fn sample_building(rig: &mut Rig) -> (Zone, Structure) {
    let stone = rig.server.level().block("stone").unwrap();
    let stairs = block_with(
        "minecraft:oak_stairs",
        &[("weirdo_direction", NbtTag::Int(3))],
    );
    let log = block_with(
        "minecraft:oak_log",
        &[("pillar_axis", NbtTag::String("x".to_owned()))],
    );
    let sign = block_with(
        "minecraft:wall_sign",
        &[("facing_direction", NbtTag::Int(3))],
    );
    let torch = block_with(
        "minecraft:torch",
        &[("torch_facing_direction", NbtTag::String("north".to_owned()))],
    );
    let chest = block_with(
        "minecraft:chest",
        &[(
            "minecraft:cardinal_direction",
            NbtTag::String("south".to_owned()),
        )],
    );
    let door_low = block_with(
        door_name(),
        &[
            (
                "minecraft:cardinal_direction",
                NbtTag::String("north".to_owned()),
            ),
            ("door_hinge_bit", NbtTag::Byte(0)),
            ("upper_block_bit", NbtTag::Byte(0)),
        ],
    );
    let door_high = block_with(
        door_name(),
        &[
            (
                "minecraft:cardinal_direction",
                NbtTag::String("north".to_owned()),
            ),
            ("door_hinge_bit", NbtTag::Byte(0)),
            ("upper_block_bit", NbtTag::Byte(1)),
        ],
    );

    rig.run(Order::Build(vec![
        ([2, 64, 2], stairs),
        ([3, 64, 2], log),
        ([4, 64, 2], stone),
        ([4, 64, 3], sign),
        ([5, 64, 2], stone),
        ([5, 64, 3], torch),
        ([2, 64, 3], chest),
        ([6, 64, 2], door_low),
        ([6, 65, 2], door_high),
    ]));
    rig.run(Order::FillChest([2, 64, 3], 0, "diamond", 3));
    rig.run(Order::WriteSign([4, 64, 3], "Red team\n0 / 4"));

    let zone = Zone::between([2, 64, 2], [6, 65, 3]);
    let structure = rig.capture(zone).unwrap();
    (zone, structure)
}

fn compound<const N: usize>(fields: [(&str, NbtTag); N]) -> NbtTag {
    NbtTag::Compound(BTreeMap::from(fields.map(|(k, v)| (k.to_owned(), v))))
}

fn encode_nbt(root: &NbtTag) -> Vec<u8> {
    let mut bytes = BytesMut::new();
    xo_nbt::encode(
        &mut Writer::new(&mut bytes),
        NbtEncoding::LittleEndian,
        "",
        root,
    )
    .unwrap();
    bytes.into()
}

fn named(name: &str) -> NbtTag {
    compound([
        ("name", NbtTag::String(name.to_owned())),
        ("states", compound([])),
        ("version", NbtTag::Int(18_168_865)),
    ])
}

fn with_data<const N: usize>(id: &str, fields: [(&str, NbtTag); N]) -> NbtTag {
    let NbtTag::Compound(mut data) = compound(fields) else {
        unreachable!("a compound is a compound");
    };
    data.insert("id".to_owned(), NbtTag::String(id.to_owned()));
    compound([("block_entity_data", NbtTag::Compound(data))])
}

fn file(
    size: [i32; 3],
    layers: [&[i32]; 2],
    palette: Vec<NbtTag>,
    data: impl IntoIterator<Item = NbtTag>,
) -> Vec<u8> {
    let integers =
        |values: &[i32]| NbtTag::List(values.iter().map(|value| NbtTag::Int(*value)).collect());
    let data = data.into_iter().enumerate();
    let data = data.map(|(index, data)| (index.to_string(), data));
    let palette = compound([
        ("block_palette", NbtTag::List(palette)),
        ("block_position_data", NbtTag::Compound(data.collect())),
    ]);
    let content = compound([
        ("block_indices", NbtTag::List(layers.map(integers).to_vec())),
        ("palette", compound([("default", palette)])),
    ]);
    encode_nbt(&compound([
        ("format_version", NbtTag::Int(1)),
        ("size", integers(&size)),
        ("structure", content),
        ("structure_world_origin", integers(&[0; 3])),
    ]))
}

#[test]
fn round_trip_keeps_blocks_directions_chests_signs_and_second_layer() {
    let mut rig = Rig::new();
    let (_, structure) = sample_building(&mut rig);
    assert_eq!(structure.size(), [5, 2, 2]);

    let bytes = structure.write().unwrap();
    let decoded = Structure::read(&bytes).unwrap();
    assert_eq!(decoded, structure);
    let read = xo_nbt::decode_stored(&mut Reader::new(&bytes), NbtEncoding::LittleEndian);
    let (_, root) = read.unwrap();
    let chest = [
        "structure",
        "palette",
        "default",
        "block_position_data",
        "1",
    ]
    .iter()
    .try_fold(&root, |tag, key| tag.get(key))
    .and_then(|entry| entry.get("block_entity_data"))
    .unwrap();
    let place = ["x", "y", "z"].map(|axis| chest.get(axis).and_then(NbtTag::as_i32));
    assert_eq!(place, [Some(0), Some(0), Some(1)]);

    rig.paste(decoded, [12, 64, 12]).unwrap();
    assert_eq!(
        state_at(&rig.server, [12, 64, 12], "weirdo_direction"),
        Some(NbtTag::Int(3))
    );
    assert_eq!(
        state_at(&rig.server, [13, 64, 12], "pillar_axis"),
        Some(NbtTag::String("x".to_owned()))
    );
    assert_eq!(
        state_at(&rig.server, [15, 64, 13], "torch_facing_direction"),
        Some(NbtTag::String("north".to_owned()))
    );
    assert_eq!(
        state_at(&rig.server, [16, 64, 12], "minecraft:cardinal_direction"),
        Some(NbtTag::String("north".to_owned()))
    );
    assert_eq!(
        rig.server.level().sign_text([14, 64, 13]).as_deref(),
        Some("Red team\n0 / 4")
    );
    let items = rig.server.level().chest_items([12, 64, 13]).unwrap();
    assert_eq!(items[0].as_ref().map(|item| item.count), Some(3));
    assert_eq!(
        items[0]
            .as_ref()
            .and_then(|item| rig.server.level().item_name(item)),
        Some("minecraft:diamond")
    );

    let blocks = vec![named("minecraft:oak_stairs"), named("minecraft:water")];
    let waterlogged = Structure::read(&file([1; 3], [&[0], &[1]], blocks, [])).unwrap();
    rig.paste(waterlogged, [20, 64, 20]).unwrap();
    let water = rig.server.level().block("water").unwrap();
    assert_eq!(
        rig.server.level().world().second_layer([20, 64, 20]),
        Some(water)
    );
    let recaptured = rig
        .capture(Zone::between([20, 64, 20], [20, 64, 20]))
        .unwrap();
    let recaptured = Structure::read(&recaptured.write().unwrap()).unwrap();
    rig.paste(recaptured, [21, 64, 20]).unwrap();
    assert_eq!(
        rig.server.level().world().second_layer([21, 64, 20]),
        Some(water)
    );
}

#[test]
fn turning_four_times_gives_the_same_building() {
    let mut rig = Rig::new();
    let (_, structure) = sample_building(&mut rig);

    let quarter = structure.turned(1);
    assert_eq!(quarter.size(), [2, 2, 5]);
    assert_eq!(structure.turned(4), structure);
    assert_eq!(quarter.turned(1).turned(1).turned(1), structure);
    assert_eq!(structure.turned(1).turned(2), structure.turned(3));

    rig.paste(quarter, [10, 64, 10]).unwrap();
    assert_eq!(
        state_at(&rig.server, [11, 64, 10], "weirdo_direction"),
        Some(NbtTag::Int(0))
    );
    assert_eq!(
        state_at(&rig.server, [11, 64, 11], "pillar_axis"),
        Some(NbtTag::String("z".to_owned()))
    );
    assert_eq!(
        state_at(&rig.server, [10, 64, 12], "facing_direction"),
        Some(NbtTag::Int(4))
    );
    assert_eq!(
        rig.server.level().sign_text([10, 64, 12]).as_deref(),
        Some("Red team\n0 / 4")
    );
    assert_eq!(
        state_at(&rig.server, [10, 64, 13], "torch_facing_direction"),
        Some(NbtTag::String("east".to_owned()))
    );
    assert_eq!(
        state_at(&rig.server, [11, 64, 14], "minecraft:cardinal_direction"),
        Some(NbtTag::String("east".to_owned()))
    );
    let items = rig.server.level().chest_items([10, 64, 10]).unwrap();
    assert_eq!(items[0].as_ref().map(|item| item.count), Some(3));

    let full_turn = structure.turned(1).turned(1).turned(1).turned(1);
    rig.paste(full_turn, [20, 64, 20]).unwrap();
    let again = rig
        .capture(Zone::between([20, 64, 20], [24, 65, 21]))
        .unwrap();
    assert_eq!(again, structure);
}

#[test]
fn mirroring_twice_gives_the_same_building() {
    let mut rig = Rig::new();
    let (_, structure) = sample_building(&mut rig);

    assert_eq!(
        structure
            .mirrored(Mirror::EastWest)
            .mirrored(Mirror::EastWest),
        structure
    );
    assert_eq!(
        structure
            .mirrored(Mirror::NorthSouth)
            .mirrored(Mirror::NorthSouth),
        structure
    );

    let mirrored = structure.turned(1).mirrored(Mirror::EastWest);
    rig.paste(mirrored, [10, 64, 10]).unwrap();
    assert_eq!(
        state_at(&rig.server, [10, 64, 10], "weirdo_direction"),
        Some(NbtTag::Int(1))
    );
    assert_eq!(
        state_at(&rig.server, [11, 64, 12], "facing_direction"),
        Some(NbtTag::Int(5))
    );
    assert_eq!(
        state_at(&rig.server, [11, 64, 13], "torch_facing_direction"),
        Some(NbtTag::String("west".to_owned()))
    );
    assert_eq!(
        state_at(&rig.server, [10, 64, 14], "door_hinge_bit"),
        Some(NbtTag::Byte(1))
    );
    assert_eq!(
        rig.server.level().sign_text([11, 64, 12]).as_deref(),
        Some("Red team\n0 / 4")
    );
    let items = rig.server.level().chest_items([11, 64, 10]).unwrap();
    assert_eq!(items[0].as_ref().map(|item| item.count), Some(3));
}

#[test]
fn hostile_files_are_rejected_without_reserving_too_much_memory() {
    assert!(Structure::read(&[]).is_err());
    assert!(Structure::read(&[10, 0, 0]).is_err());

    let oversized = vec![0_u8; MAX_STRUCTURE_BYTES + 1];
    assert_eq!(Structure::read(&oversized), Err(StructureError::TooLarge));

    let huge_size = file([1000; 3], [&[], &[]], Vec::new(), []);
    assert_eq!(
        Structure::read(&huge_size),
        Err(StructureError::TooManyBlocks(1_000_000_000))
    );

    let zero_size = file([1, 0, 1], [&[], &[]], Vec::new(), []);
    assert_eq!(
        Structure::read(&zero_size),
        Err(StructureError::Invalid("size"))
    );

    let huge_palette = vec![named("minecraft:stone"); MAX_STRUCTURE_PALETTE + 1];
    let bad_palette = file([1; 3], [&[0], &[-1]], huge_palette, []);
    assert_eq!(
        Structure::read(&bad_palette),
        Err(StructureError::Invalid("palette"))
    );

    let stone = || vec![named("minecraft:stone")];
    for (size, layers) in [
        ([1; 3], [&[1][..], &[-1]]),
        ([1; 3], [&[-2], &[-1]]),
        ([1; 3], [&[0], &[]]),
        ([2, 1, 1], [&[0], &[-1]]),
    ] {
        assert_eq!(
            Structure::read(&file(size, layers, stone(), [])),
            Err(StructureError::Invalid("list of blocks"))
        );
    }

    let mut huge_nbt_list = vec![10, 0, 0, 9];
    huge_nbt_list.extend_from_slice(b"\x04\x00list");
    huge_nbt_list.push(3);
    huge_nbt_list.extend_from_slice(&(MAX_FILLED_BLOCKS as i32 * 4).to_le_bytes());
    assert!(matches!(
        Structure::read(&huge_nbt_list),
        Err(StructureError::Nbt(_))
    ));

    let bad_position_data = file([1; 3], [&[0], &[-1]], stone(), [NbtTag::Int(7)]);
    assert_eq!(
        Structure::read(&bad_position_data),
        Err(StructureError::Invalid("block data"))
    );
}

#[test]
fn paste_outside_limits_or_on_unloaded_columns_changes_nothing() {
    let mut rig = Rig::new();
    let (_, structure) = sample_building(&mut rig);

    let too_high = rig.paste(structure.clone(), [2, MAX_Y, 2]);
    assert_eq!(
        too_high,
        Err(StructureError::Edit(EditError::World(
            WorldError::OutOfBounds([6, MAX_Y + 1, 3])
        )))
    );
    assert_eq!(rig.server.block_at([2, MAX_Y, 2]), Some("minecraft:air"));

    let too_low = rig.paste(structure.clone(), [2, MIN_Y - 1, 2]);
    assert_eq!(
        too_low,
        Err(StructureError::Edit(EditError::World(
            WorldError::OutOfBounds([2, MIN_Y - 1, 2])
        )))
    );

    let far = rig.paste(structure.clone(), [2000, 64, 2000]);
    assert!(matches!(
        far,
        Err(StructureError::Edit(EditError::World(
            WorldError::NotLoaded(_)
        )))
    ));

    let edge_chunk = (0..16)
        .find(|cx| {
            rig.server.level().world().is_loaded([*cx, 0])
                && !rig.server.level().world().is_loaded([cx + 1, 0])
        })
        .unwrap();
    let border_x = edge_chunk * 16 + 15;
    let marker = rig.server.level().block("gold_block").unwrap();
    rig.run(Order::Build(vec![([border_x, 64, 0], marker)]));
    let straddling = rig.paste(structure, [border_x, 64, 0]);
    assert_eq!(
        straddling,
        Err(StructureError::Edit(EditError::World(
            WorldError::NotLoaded([edge_chunk + 1, 0])
        )))
    );
    assert_eq!(
        rig.server.block_at([border_x, 64, 0]),
        Some("minecraft:gold_block")
    );

    let blocks = vec![named("minecraft:no_such_block")];
    let unknown = Structure::read(&file([1; 3], [&[0], &[-1]], blocks, [])).unwrap();
    assert_eq!(
        rig.paste(unknown, [border_x, 64, 0]),
        Err(StructureError::UnknownBlock(
            "minecraft:no_such_block".to_owned()
        ))
    );
    assert_eq!(
        rig.server.block_at([border_x, 64, 0]),
        Some("minecraft:gold_block")
    );
}

#[test]
fn concurrent_pastes_share_tick_budget_and_preserve_block_data_invariants() {
    let mut rig = Rig::new();

    let half = |other: i32, leads: i8| {
        with_data(
            "Chest",
            [
                ("pairx", NbtTag::Int(other)),
                ("pairz", NbtTag::Int(0)),
                ("pairlead", NbtTag::Byte(leads)),
            ],
        )
    };
    let double_chest = file(
        [2, 1, 1],
        [&[0, 0], &[-1, -1]],
        vec![named("minecraft:chest")],
        [half(1, 1), half(0, 0)],
    );
    let double_chest = Structure::read(&double_chest).unwrap();
    rig.paste(double_chest, [2, 64, 2]).unwrap();
    rig.run(Order::FillChest([2, 64, 2], 0, "diamond", 2));
    rig.run(Order::FillChest([2, 64, 2], 27, "emerald", 4));

    let captured_pair = rig.capture(Zone::between([2, 64, 2], [3, 64, 2])).unwrap();
    rig.paste(captured_pair.turned(1), [10, 64, 10]).unwrap();
    let paired_items = rig.server.level().chest_items([10, 64, 10]).unwrap();
    assert_eq!(paired_items.len(), 54);
    assert_eq!(paired_items[0].as_ref().map(|item| item.count), Some(2));
    assert_eq!(paired_items[27].as_ref().map(|item| item.count), Some(4));

    let half_only = rig
        .capture(Zone::between([10, 64, 10], [10, 64, 10]))
        .unwrap();
    rig.paste(half_only, [14, 64, 10]).unwrap();
    let single_items = rig.server.level().chest_items([14, 64, 10]).unwrap();
    assert_eq!(single_items.len(), 27);
    assert_eq!(single_items[0].as_ref().map(|item| item.count), Some(2));

    let beacon = |data| {
        let blocks = vec![named("minecraft:beacon")];
        Structure::read(&file([1; 3], [&[0], &[-1]], blocks, data)).unwrap()
    };
    let title = ("CustomName", NbtTag::String("Alpha".to_owned()));
    let beacon_with_data = beacon(Some(with_data("Beacon", [title])));
    let plain_beacon = beacon(None);
    rig.paste(beacon_with_data, [6, 64, 6]).unwrap();
    assert!(rig.server.level().world().block_data([6, 64, 6]).is_some());
    rig.paste(plain_beacon, [6, 64, 6]).unwrap();
    assert!(rig.server.level().world().block_data([6, 64, 6]).is_none());

    let big = rig
        .capture(Zone::between([0, 63, 0], [15, 102, 15]))
        .unwrap();
    rig.run(Order::Paste(big.clone(), [16, 64, 0]));
    assert!(matches!(
        rig.outcomes.recv().unwrap(),
        Outcome::PasteStarted(Ok(()))
    ));
    rig.run(Order::Paste(big, [0, 64, 16]));
    assert!(matches!(
        rig.outcomes.recv().unwrap(),
        Outcome::PasteStarted(Ok(()))
    ));
    assert!(rig.outcomes.try_recv().is_err());

    rig.server.tick();
    assert!(matches!(
        rig.outcomes.try_recv(),
        Ok(Outcome::PasteFinished(Ok(())))
    ));
    assert!(rig.outcomes.try_recv().is_err());
    assert_eq!(rig.server.block_at([31, 64, 15]), Some("minecraft:stone"));
    assert_eq!(rig.server.block_at([15, 64, 31]), Some("minecraft:air"));

    rig.server.tick();
    assert!(matches!(
        rig.outcomes.try_recv(),
        Ok(Outcome::PasteFinished(Ok(())))
    ));
    assert_eq!(rig.server.block_at([15, 64, 31]), Some("minecraft:stone"));
}
