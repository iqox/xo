use std::collections::BTreeSet;
use std::sync::mpsc::channel;

use bytes::{BufMut, BytesMut};
use xo_binary::{DecodeError, Reader, Writer};
use xo_player::{Control, Level, LevelSettings, MAX_MAP_PICTURES, MapPicture, Module, PlayerId};
use xo_protocol::{
    DISCONNECT_KICKED, Disconnect, GameMode, GamePacket, ID_CLIENTBOUND_MAP_ITEM_DATA,
    ID_MAP_INFO_REQUEST, MAP_SIDE, MAX_CLIENT_MAP_PIXELS, MapItemData, PacketHeader, ProtocolError,
};
use xo_testing::{TestServer, catalog};
use xo_world::{MIN_Y, World};

type Act = Box<dyn FnOnce(&mut Control<'_, Gallery>) + Send>;

#[derive(Default)]
struct Gallery {
    act: Option<Act>,
}

impl Module for Gallery {
    type Player = ();

    fn ticked(&mut self, level: &mut Control<'_, Self>) {
        if let Some(act) = self.act.take() {
            act(level);
        }
    }
}

fn act<R: Send + 'static>(
    server: &mut TestServer,
    work: impl FnOnce(&mut Control<'_, Gallery>) -> R + Send + 'static,
) -> R {
    let (sender, receiver) = channel();
    let act: Act = Box::new(move |level| {
        assert!(sender.send(work(level)).is_ok());
    });
    let gallery = Gallery { act: Some(act) };
    assert_eq!(server.level_mut().install(gallery), Ok(()));
    server.tick();
    receiver.try_recv().unwrap()
}

fn server() -> (TestServer, PlayerId) {
    let mut server = TestServer::new(GameMode::Survival).unwrap();
    let ana = server.join("Ana");
    server.ticks(20);
    server.packets(ana);
    (server, ana)
}

fn map_packets(packets: Vec<GamePacket>) -> Vec<MapItemData> {
    packets
        .into_iter()
        .filter_map(|packet| match packet {
            GamePacket::MapItemData(map) => Some(*map),
            _ => None,
        })
        .collect()
}

fn map_id_of(stack: &xo_protocol::ItemStack) -> i64 {
    stack
        .nbt
        .as_deref()
        .unwrap()
        .get("map_uuid")
        .unwrap()
        .as_i64()
        .unwrap()
}

fn encode_map_info_request(id: i64, count: u32, pixels: &[u8]) -> BytesMut {
    let mut buf = BytesMut::new();
    let mut writer = Writer::new(&mut buf);
    PacketHeader::new(ID_MAP_INFO_REQUEST)
        .encode(&mut writer)
        .unwrap();
    writer.write_var_i64(id);
    writer.write_u32_le(count);
    writer.write_slice(pixels);
    buf
}

fn check_encoded_map(bytes: &[u8], expected: &MapItemData, expected_rgba: &[u8]) {
    let mut reader = Reader::new(bytes);
    let header = PacketHeader::decode(&mut reader).unwrap();
    assert_eq!(header.packet_id, ID_CLIENTBOUND_MAP_ITEM_DATA);
    assert_eq!(reader.read_var_i64().unwrap(), expected.id);
    assert_eq!(reader.read_u8().unwrap(), 0);
    assert!(!reader.read_bool().unwrap());
    assert_eq!(
        [
            reader.read_var_i32().unwrap(),
            reader.read_var_i32().unwrap(),
            reader.read_var_i32().unwrap(),
        ],
        [0; 3]
    );
    assert_eq!(reader.read_bool().unwrap(), expected.is_new);
    if expected.is_new {
        assert_eq!(reader.read_var_u32().unwrap(), 1);
        assert_eq!(reader.read_var_i64().unwrap(), expected.id);
    }
    assert!(reader.read_bool().unwrap());
    assert_eq!(reader.read_u8().unwrap(), 0);
    assert!(!reader.read_bool().unwrap());
    assert!(!reader.read_bool().unwrap());
    let width = i32::from(expected.width);
    let height = i32::try_from(expected.pixels.len()).unwrap() / width;
    for side in [
        width,
        height,
        i32::from(expected.start[0]),
        i32::from(expected.start[1]),
    ] {
        assert!(reader.read_bool().unwrap());
        assert_eq!(reader.read_var_i32().unwrap(), side);
    }
    assert!(reader.read_bool().unwrap());
    assert_eq!(
        reader.read_var_u32().unwrap() as usize,
        expected.pixels.len()
    );
    assert_eq!(
        reader.read_slice(expected_rgba.len()).unwrap(),
        expected_rgba
    );
    assert!(reader.is_empty());
}

#[test]
fn protocol_encodes_map_pixels_in_rgba_memory_order_and_rejects_invalid_areas() {
    let pixels = vec![
        [1, 2, 3, 4],
        [5, 6, 7, 8],
        [9, 10, 11, 12],
        [13, 14, 15, 16],
        [17, 18, 19, 20],
        [21, 22, 23, 24],
    ];
    let first = MapItemData {
        id: 77,
        is_new: true,
        start: [10, 20],
        width: 2,
        pixels: pixels.clone(),
    };
    let packet = GamePacket::MapItemData(Box::new(first.clone()));
    assert_eq!(packet.packet_id(), ID_CLIENTBOUND_MAP_ITEM_DATA);

    let mut out = BytesMut::new();
    packet.encode(&mut out).unwrap();
    check_encoded_map(
        &out,
        &first,
        &[
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
        ],
    );

    let update = MapItemData {
        id: 77,
        is_new: false,
        start: [0, 0],
        width: 1,
        pixels: vec![[255, 0, 128, 64]],
    };
    let mut update_out = BytesMut::new();
    GamePacket::MapItemData(Box::new(update.clone()))
        .encode(&mut update_out)
        .unwrap();
    check_encoded_map(&update_out, &update, &[255, 0, 128, 64]);

    let full = MapItemData {
        id: -9,
        is_new: true,
        start: [0, 0],
        width: MAP_SIDE as u8,
        pixels: vec![[9, 8, 7, 6]; MAP_SIDE * MAP_SIDE],
    };
    let mut full_out = BytesMut::new();
    GamePacket::MapItemData(Box::new(full))
        .encode(&mut full_out)
        .unwrap();
    assert_eq!(&full_out[full_out.len() - 4..], &[9, 8, 7, 6]);

    let invalid_areas = [
        ([0, 0], 0, 1),
        ([0, 0], 2, 0),
        ([0, 0], 3, 5),
        ([100, 0], 29, 29),
        ([0, 100], 1, 29),
        ([128, 0], 1, 1),
        ([0, 0], 129, 129),
    ];
    for (start, width, count) in invalid_areas {
        let area = MapItemData {
            id: 1,
            is_new: true,
            start,
            width,
            pixels: vec![[0; 4]; count],
        };
        let mut buf = BytesMut::from(&b"keep"[..]);
        let err = GamePacket::MapItemData(Box::new(area)).encode(&mut buf);
        assert_eq!(err, Err(ProtocolError::InvalidMapArea));
        assert_eq!(&buf[..], b"keep");
    }
}

#[test]
fn protocol_decodes_map_info_request_and_rejects_hostile_inputs() {
    let request = GamePacket::MapInfoRequest(99);
    assert_eq!(request.packet_id(), ID_MAP_INFO_REQUEST);
    let mut dummy = BytesMut::new();
    assert_eq!(
        request.encode(&mut dummy),
        Err(ProtocolError::UnencodablePacket(ID_MAP_INFO_REQUEST))
    );

    let empty = encode_map_info_request(1234, 0, &[]);
    assert_eq!(
        GamePacket::decode(&empty),
        Ok(GamePacket::MapInfoRequest(1234))
    );

    let with_pixels = encode_map_info_request(-55, 2, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    assert_eq!(
        GamePacket::decode(&with_pixels),
        Ok(GamePacket::MapInfoRequest(-55))
    );

    let max_pixels = vec![0_u8; MAX_CLIENT_MAP_PIXELS * 6];
    let at_limit = encode_map_info_request(42, MAX_CLIENT_MAP_PIXELS as u32, &max_pixels);
    assert_eq!(
        GamePacket::decode(&at_limit),
        Ok(GamePacket::MapInfoRequest(42))
    );

    let too_many = encode_map_info_request(1, (MAX_CLIENT_MAP_PIXELS + 1) as u32, &[]);
    assert_eq!(
        GamePacket::decode(&too_many),
        Err(ProtocolError::CollectionLimitExceeded {
            len: MAX_CLIENT_MAP_PIXELS + 1,
            limit: MAX_CLIENT_MAP_PIXELS,
        })
    );

    let max_u32 = encode_map_info_request(1, u32::MAX, &[]);
    assert_eq!(
        GamePacket::decode(&max_u32),
        Err(ProtocolError::CollectionLimitExceeded {
            len: u32::MAX as usize,
            limit: MAX_CLIENT_MAP_PIXELS,
        })
    );

    let truncated = encode_map_info_request(1, 5, &[1, 2, 3, 4, 5, 6]);
    assert_eq!(
        GamePacket::decode(&truncated),
        Err(ProtocolError::BinaryDecode(DecodeError::UnexpectedEof))
    );

    let mut trailing = encode_map_info_request(1, 1, &[1, 2, 3, 4, 5, 6]);
    trailing.put_u8(0xff);
    assert_eq!(
        GamePacket::decode(&trailing),
        Err(ProtocolError::TrailingBytes { remaining: 1 })
    );
}

#[test]
fn picture_rejects_wrong_sizes_and_updates_pixels() {
    assert_eq!(xo_server::api::MAP_SIDE, MAP_SIDE);
    assert_eq!(xo_server::api::MAX_MAP_PICTURES, MAX_MAP_PICTURES);
    let full = xo_server::api::MapPicture::filled([1, 2, 3, 4]);
    assert_eq!((full.width(), full.height()), (MAP_SIDE, MAP_SIDE));
    assert_eq!(full.pixel(MAP_SIDE - 1, MAP_SIDE - 1), Some([1, 2, 3, 4]));
    assert_eq!(MapPicture::from_rgba(0, 1, &[]), None);
    assert_eq!(MapPicture::from_rgba(1, 0, &[]), None);
    assert_eq!(
        MapPicture::from_rgba(MAP_SIDE + 1, 1, &vec![0; (MAP_SIDE + 1) * 4]),
        None
    );
    assert_eq!(
        MapPicture::from_rgba(1, MAP_SIDE + 1, &vec![0; (MAP_SIDE + 1) * 4]),
        None
    );
    assert_eq!(MapPicture::from_rgba(usize::MAX, usize::MAX, &[]), None);
    assert_eq!(MapPicture::from_rgba(2, 2, &[1, 2, 3]), None);
    assert_eq!(MapPicture::from_rgba(2, 2, &[1; 17]), None);

    let rgba: Vec<u8> = (0..8 * 4).flat_map(|i| [i as u8, 10, 20, 200]).collect();
    let mut picture = MapPicture::from_rgba(8, 4, &rgba).unwrap();
    assert_eq!((picture.width(), picture.height()), (8, 4));
    assert_eq!(picture.pixel(3, 2), Some([19, 10, 20, 200]));
    assert_eq!(picture.pixel(8, 0), None);
    assert_eq!(picture.pixel(0, 4), None);
    assert!(picture.set_pixel(3, 2, [99, 88, 77, 66]));
    assert!(!picture.set_pixel(8, 2, [99, 88, 77, 66]));
    assert_eq!(picture.pixel(3, 2), Some([99, 88, 77, 66]));
}

#[test]
fn holding_a_map_sends_whole_picture_and_minimal_updates() {
    let (mut server, ana) = server();
    let rgba: Vec<u8> = (0..16 * 16).flat_map(|_| [10, 20, 30, 128]).collect();
    let pic = MapPicture::from_rgba(16, 16, &rgba).unwrap();

    let map_id = act(&mut server, move |level| {
        assert!(level.draw_map("sign", pic));
        let item = level.map_item("sign").unwrap();
        let id = map_id_of(&item);
        level.player(ana).unwrap().give(item);
        id
    });

    let sent = map_packets(server.packets(ana));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].id, map_id);
    assert!(sent[0].is_new);
    assert_eq!(sent[0].start, [0, 0]);
    assert_eq!(sent[0].width, 16);
    assert_eq!(sent[0].pixels.len(), 16 * 16);
    assert_eq!(sent[0].pixels[0], [10, 20, 30, 128]);

    server.tick();
    assert!(map_packets(server.packets(ana)).is_empty());

    act(&mut server, move |level| {
        let mut updated = MapPicture::from_rgba(16, 16, &rgba).unwrap();
        assert!(updated.set_pixel(4, 5, [1, 2, 3, 255]));
        assert!(updated.set_pixel(6, 7, [4, 5, 6, 0]));
        assert!(level.draw_map("sign", updated));
    });

    let updates = map_packets(server.packets(ana));
    assert_eq!(updates.len(), 1);
    assert!(!updates[0].is_new);
    assert_eq!(updates[0].start, [4, 5]);
    assert_eq!(updates[0].width, 3);
    assert_eq!(updates[0].pixels.len(), 9);
    assert_eq!(updates[0].pixels[0], [1, 2, 3, 255]);
    assert_eq!(updates[0].pixels[8], [4, 5, 6, 0]);

    act(&mut server, move |level| {
        let smaller = MapPicture::from_rgba(8, 8, &vec![55; 8 * 8 * 4]).unwrap();
        assert!(level.draw_map("sign", smaller));
    });
    let resized = map_packets(server.packets(ana));
    assert_eq!(resized.len(), 1);
    assert_eq!(resized[0].width, 16);
    assert_eq!(resized[0].pixels.len(), 16 * 16);
    assert_eq!(resized[0].pixels[0], [55, 55, 55, 55]);
    assert_eq!(resized[0].pixels[15 * 16 + 15], [0, 0, 0, 0]);

    act(&mut server, |level| {
        assert!(level.erase_map("sign"));
        assert!(!level.erase_map("sign"));
    });
    server.tick();
    assert!(map_packets(server.packets(ana)).is_empty());

    act(&mut server, |level| {
        assert!(level.draw_map("sign", MapPicture::filled([7, 8, 9, 255])));
    });
    let redrawn = map_packets(server.packets(ana));
    assert_eq!(redrawn.len(), 1);
    assert!(redrawn[0].is_new);
    assert_eq!(redrawn[0].width, MAP_SIDE as u8);

    act(&mut server, |level| {
        assert!(level.erase_map("sign"));
        assert!(level.draw_map("sign", MapPicture::filled([7, 8, 9, 255])));
    });
    let replaced = map_packets(server.packets(ana));
    assert_eq!(replaced.len(), 1);
    assert!(replaced[0].is_new);
}

#[test]
fn offhand_and_requested_maps_respect_possession_and_cooldown() {
    let (mut server, ana) = server();
    let luis = server.join("Luis");
    server.ticks(20);
    server.packets(ana);
    server.packets(luis);

    let (offhand_id, bag_id) = act(&mut server, move |level| {
        assert!(level.draw_map("off", MapPicture::filled([1, 2, 3, 255])));
        assert!(level.draw_map("bag", MapPicture::filled([4, 5, 6, 255])));
        let off = level.map_item("off").unwrap();
        let bag = level.map_item("bag").unwrap();
        let off_id = map_id_of(&off);
        let bag_id = map_id_of(&bag);
        let mut player = level.player(ana).unwrap();
        player.set_offhand(Some(off));
        player.set_item(5, Some(bag));
        (off_id, bag_id)
    });

    let held = map_packets(server.packets(ana));
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].id, offhand_id);

    server.send(ana, GamePacket::MapInfoRequest(999_999));
    server.send(luis, GamePacket::MapInfoRequest(bag_id));
    server.tick();
    assert!(map_packets(server.packets(ana)).is_empty());
    assert!(map_packets(server.packets(luis)).is_empty());

    server.send(ana, GamePacket::MapInfoRequest(bag_id));
    server.tick();
    let answered = map_packets(server.packets(ana));
    assert_eq!(answered.len(), 1);
    assert_eq!(answered[0].id, bag_id);
    assert!(answered[0].is_new);

    server.send(ana, GamePacket::MapInfoRequest(bag_id));
    server.tick();
    assert!(map_packets(server.packets(ana)).is_empty());

    server.ticks(20);
    server.send(ana, GamePacket::MapInfoRequest(bag_id));
    server.tick();
    assert_eq!(map_packets(server.packets(ana)).len(), 1);

    act(&mut server, move |level| {
        level.player(ana).unwrap().clear_items();
    });
    server.ticks(25);
    server.send(ana, GamePacket::MapInfoRequest(bag_id));
    server.tick();
    assert!(map_packets(server.packets(ana)).is_empty());

    let (unowned_ids, owned_ids) = act(&mut server, move |level| {
        let mut unowned = Vec::new();
        for index in 0..40 {
            let name = format!("other{index}");
            assert!(level.draw_map(&name, MapPicture::filled([index as u8, 0, 0, 255])));
            unowned.push(map_id_of(&level.map_item(&name).unwrap()));
        }
        let mut owned = Vec::new();
        for index in 0..10 {
            let name = format!("q{index}");
            assert!(level.draw_map(&name, MapPicture::filled([0, index as u8, 0, 255])));
            let item = level.map_item(&name).unwrap();
            owned.push(map_id_of(&item));
            level.player(ana).unwrap().set_item(10 + index, Some(item));
        }
        (unowned, owned)
    });
    assert!(map_packets(server.packets(ana)).is_empty());

    for id in unowned_ids {
        server.send(ana, GamePacket::MapInfoRequest(id));
    }
    for &id in &owned_ids {
        server.send(ana, GamePacket::MapInfoRequest(id));
    }
    let mut received = BTreeSet::new();
    for expected in [4, 4, 2, 0] {
        server.tick();
        let batch = map_packets(server.packets(ana));
        assert_eq!(batch.len(), expected);
        for packet in batch {
            assert!(packet.is_new);
            assert!(received.insert(packet.id));
        }
    }
    let expected_ids: BTreeSet<i64> = owned_ids.into_iter().collect();
    assert_eq!(received, expected_ids);
}

#[test]
fn level_limits_pictures_and_forgets_on_leave_and_close() {
    let (mut server, ana) = server();
    let picture = MapPicture::filled([12, 34, 56, 255]);

    act(&mut server, move |level| {
        for index in 0..MAX_MAP_PICTURES {
            assert!(level.draw_map(&format!("m{index}"), picture.clone()));
        }
        assert!(!level.draw_map("overflow", picture.clone()));
        assert!(level.draw_map("m0", MapPicture::filled([99, 1, 2, 255])));
        assert!(level.erase_map("m1"));
        assert!(level.draw_map("overflow", picture));
        let item = level.map_item("m0").unwrap();
        level.player(ana).unwrap().give(item);
    });

    assert_eq!(map_packets(server.packets(ana)).len(), 1);

    server.add_world("arena", GameMode::Survival).unwrap();
    act(&mut server, move |level| {
        assert!(level.send_player(ana, "arena"));
    });
    server.ticks(2);
    assert_eq!(server.whereabouts(ana), Some("arena"));
    server.packets(ana);
    act(&mut server, move |level| {
        assert!(level.send_player(ana, "main"));
    });
    server.ticks(2);
    assert_eq!(server.whereabouts(ana), Some("main"));
    let returned = map_packets(server.packets(ana));
    assert_eq!(returned.len(), 1);
    assert!(returned[0].is_new);

    server.leave(ana);
    server.tick();

    let ana_again = server.join("Ana");
    server.ticks(20);
    server.packets(ana_again);
    act(&mut server, move |level| {
        let item = level.map_item("m0").unwrap();
        level.player(ana_again).unwrap().give(item);
    });
    let packets = map_packets(server.packets(ana_again));
    assert_eq!(packets.len(), 1);
    assert!(packets[0].is_new);

    let catalog = catalog().unwrap();
    let air = catalog
        .blocks
        .default_state("minecraft:air")
        .unwrap_or_default();
    let stone = catalog
        .blocks
        .default_state("minecraft:stone")
        .unwrap_or_default();
    let layers: Vec<u32> = (MIN_Y..=63)
        .map(|y| if y == 63 { stone } else { air })
        .collect();
    let settings = LevelSettings {
        game_mode: GameMode::Survival,
        position: [0.5, 64.0, 0.5],
        world_name: String::new(),
        time: 6_000,
        daylight_cycle: false,
        max_chunk_radius: 4,
        max_players: 10,
    };
    let mut level = Level::new(World::flat(air, &layers), catalog.clone(), settings);
    let (sender, receiver) = channel();
    let gallery = Gallery {
        act: Some(Box::new(move |control| {
            assert!(control.draw_map("kept", MapPicture::filled([1, 2, 3, 255])));
        })),
    };
    level.install(gallery).unwrap();
    let mut out = Vec::new();
    level.tick(&mut out);
    level.close(&Disconnect::new(DISCONNECT_KICKED, "closed"), &mut out);
    level
        .install(Gallery {
            act: Some(Box::new(move |control| {
                let erased = control.erase_map("kept");
                let redrawn = control.draw_map("kept", MapPicture::filled([1, 2, 3, 255]));
                sender.send((erased, redrawn)).unwrap();
            })),
        })
        .unwrap();
    level.tick(&mut out);
    assert_eq!(receiver.try_recv().unwrap(), (false, false));
}
