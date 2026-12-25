use std::path::PathBuf;
use std::sync::Arc;

use bytes::{Bytes, BytesMut};
use xo_config::PacksConfig;
use xo_pack::{
    CHUNK_BYTES, CHUNK_INTERVAL_MS, DeliveryError, MAX_PACK_FILES, MAX_PACKS, MAX_UNPACKED_BYTES,
    Pack, PackDelivery, PackError, PackSet,
};
use xo_player::Setup;
use xo_protocol::{
    GameMode, GamePacket, OfferedPack, PackOffer, PackResponse, ProtocolError,
    ResourcePackChunkData, ResourcePackChunkRequest, ResourcePackClientResponse,
    ResourcePackDataInfo, ResourcePackStack, SpawnAction, SpawnCatalog, SpawnSequence,
    SpawnSettings, uuid_text,
};
use xo_server::read_packs;
use xo_testing::zip_archive;

const UUID: &str = "01234567-89ab-cdef-0123-456789abcdef";
const KEY: &str = "0123456789abcdef0123456789ABCDEF";

fn manifest(uuid: &str, version: &str) -> String {
    format!(
        r#"{{"format_version": 2,
        "header": {{"name": "Test", "uuid": "{uuid}", "version": {version}}},
        "modules": [{{"type": "resources", "uuid": "{uuid}", "version": [1, 0, 0]}}]}}"#
    )
}

fn numbered(number: u8) -> String {
    format!("01234567-89ab-cdef-0123-456789abcd{number:02x}")
}

fn archive(number: u8, filler: usize) -> Vec<u8> {
    let manifest = manifest(&numbered(number), "[1, 2, 3]");
    let mut state = u32::from(number) + 1;
    let filler: Vec<u8> = (0..filler)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect();
    zip_archive(&[
        ("manifest.json", manifest.as_bytes()),
        ("textures/filler.bin", &filler),
    ])
}

fn pack(number: u8, filler: usize) -> Pack {
    Pack::read(Bytes::from(archive(number, filler))).unwrap()
}

fn refused(files: &[(&str, &[u8])]) -> PackError {
    Pack::read(Bytes::from(zip_archive(files))).unwrap_err()
}

fn id(number: u8) -> String {
    format!("{}_1.2.3", numbered(number))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn request(number: u8, index: i32) -> ResourcePackChunkRequest {
    ResourcePackChunkRequest {
        id: id(number),
        index,
    }
}

#[test]
fn packets_match_gophertunnel_bytes() {
    let uuid = 0x0123_4567_89ab_cdef_0123_4567_89ab_cdef_u128.to_be_bytes();
    let first = OfferedPack {
        uuid,
        version: "1.2.3".to_owned(),
        size: 300,
        key: "k".to_owned(),
        address: "u".to_owned(),
    };
    let second = OfferedPack {
        uuid,
        version: "1.0.0".to_owned(),
        size: 7,
        key: String::new(),
        address: String::new(),
    };
    let info = PackOffer {
        is_required: true,
        packs: vec![first.clone(), second],
    };
    let stack = ResourcePackStack {
        offer: Arc::new(PackOffer {
            is_required: true,
            packs: vec![first],
        }),
        base_game_version: "1.26.70".to_owned(),
    };
    let data_info = ResourcePackDataInfo {
        id: "a_1".to_owned(),
        chunk_size: 131_072,
        chunk_count: 2,
        size: 131_073,
        sha256: [9; 32],
    };
    let chunk = ResourcePackChunkData {
        id: "a_1".to_owned(),
        index: 1,
        offset: 131_072,
        data: Bytes::from_static(&[7]),
    };
    let cases = [
        (
            GamePacket::ResourcePacksInfo(Arc::new(info)),
            "0601000000000000000000000000000000000000000002efcdab8967452301efcdab896745230105312e322e332c01000000000000016b002430313233343536372d383961622d636465662d303132332d3435363738396162636465660000000175efcdab8967452301efcdab896745230105312e302e30070000000000000000000000000000",
        ),
        (
            GamePacket::ResourcePackStack(stack),
            "0700012430313233343536372d383961622d636465662d303132332d34353637383961626364656605312e322e330007312e32362e3730000000000000",
        ),
        (
            GamePacket::ResourcePackDataInfo(Box::new(data_info)),
            "5203615f31000002000200000001000200000000002009090909090909090909090909090909090909090909090909090909090909090006",
        ),
        (
            GamePacket::ResourcePackChunkData(chunk),
            "5303615f310100000000000200000000000107",
        ),
    ];
    for (packet, expected) in cases {
        let mut out = BytesMut::new();
        assert_eq!(packet.encode(&mut out), Ok(()));
        assert_eq!(hex(&out), expected);
    }
    let asked = [3, b'a', b'_', b'1', 0xfe, 0xff, 0xff, 0xff];
    let expected = ResourcePackChunkRequest {
        id: "a_1".to_owned(),
        index: -2,
    };
    assert_eq!(ResourcePackChunkRequest::decode(&asked), Ok(expected));
    assert!(ResourcePackChunkRequest::decode(&asked[..7]).is_err());
    let long = [asked.as_slice(), &[0]].concat();
    assert!(ResourcePackChunkRequest::decode(&long).is_err());
    assert_eq!(uuid_text(uuid), UUID);
}

#[test]
fn a_pack_is_read_with_its_manifest() {
    let written = format!(
        "\u{feff}\x2f/ a pack\n{}\x2f* the end \x2a/",
        manifest(UUID, r#""1.4""#)
            .replace("Test", r"\x2f/ Te\nst")
            .replace(r"\x2f", "/")
    );
    let files: [(&str, &[u8]); 3] = [
        ("base/", b""),
        ("base/manifest.json", written.as_bytes()),
        ("base/subpacks/hd/manifest.json", b"ignored"),
    ];
    let archive = zip_archive(&files);
    let pack = Pack::read(Bytes::from(archive.clone())).unwrap();
    assert_eq!(pack.name(), "\x2f/ Test");
    assert_eq!(uuid_text(pack.offered().uuid), UUID);
    assert_eq!(pack.offered().version, "1.4.0");
    assert_eq!(pack.offered().size, archive.len() as u64);
    assert_eq!(pack.archive()[..], archive[..]);
    assert!(pack.is_in_folder());
    assert!(!self::pack(1, 0).is_in_folder());
}

#[test]
fn paths_that_leave_the_pack_are_refused() {
    let manifest = manifest(UUID, "[1, 0, 0]");
    let long = "a".repeat(600);
    for path in [
        "../evil.png",
        "textures/../../evil.png",
        "/etc/passwd",
        "C:/evil.png",
        "textures\\evil.png",
        "textures/./a.png",
        "textures\x2f/a.png",
        "a\nb.png",
        "",
        &long,
    ] {
        let files: [(&str, &[u8]); 2] = [("manifest.json", manifest.as_bytes()), (path, b"x")];
        assert!(
            matches!(refused(&files), PackError::WrongPath(_)),
            "{path:?}"
        );
    }
}

#[test]
fn packs_without_a_usable_manifest_are_refused() {
    let good = manifest(UUID, "[1, 0, 0]");
    let behaviour = good.replace("resources", "data");
    let no_uuid = manifest("not-a-uuid", "[1, 0, 0]");
    let bad_version = manifest(UUID, r#""1.x""#);
    let large = format!("{good}{}", " ".repeat(300 * 1024));
    assert!(matches!(
        refused(&[("a/b/manifest.json", good.as_bytes())]),
        PackError::NoManifest
    ));
    assert!(matches!(refused(&[]), PackError::NoManifest));
    let two: [(&str, &[u8]); 2] = [
        ("a/manifest.json", good.as_bytes()),
        ("b/manifest.json", good.as_bytes()),
    ];
    assert!(matches!(refused(&two), PackError::SeveralManifests));
    let read = |text: &str| refused(&[("manifest.json", text.as_bytes())]);
    assert!(matches!(read(&behaviour), PackError::NotResources));
    assert!(matches!(read("{"), PackError::Manifest(_)));
    assert!(matches!(read(&"[".repeat(9_000)), PackError::Manifest(_)));
    for text in [no_uuid, bad_version, large] {
        assert!(matches!(read(&text), PackError::WrongManifest(_)));
    }
}

#[test]
fn archives_that_lie_are_refused() {
    let manifest = manifest(UUID, "[1, 0, 0]");
    let zeros = vec![0; 1024 * 1024];
    let files: [(&str, &[u8]); 2] = [("manifest.json", manifest.as_bytes()), ("zeros", &zeros)];
    let honest = zip_archive(&files);
    assert!(Pack::read(Bytes::from(honest.clone())).is_ok());
    let entry = honest
        .windows(4)
        .rposition(|bytes| bytes == b"PK\x01\x02")
        .unwrap();
    let changed = |at: usize, bytes: &[u8]| {
        let mut archive = honest.clone();
        archive[at..at + bytes.len()].copy_from_slice(bytes);
        Pack::read(Bytes::from(archive)).unwrap_err()
    };
    let small = changed(entry + 24, &10_u32.to_le_bytes());
    assert!(matches!(small, PackError::DamagedFile(_)));
    let checksum = changed(entry + 16, &[0; 4]);
    assert!(matches!(checksum, PackError::DamagedFile(_)));
    let huge = u32::try_from(MAX_UNPACKED_BYTES).unwrap();
    let huge = changed(entry + 24, &huge.to_le_bytes());
    assert!(matches!(huge, PackError::UnpacksTooLarge));
    let outside = changed(entry + 42, &u32::MAX.to_le_bytes());
    assert!(matches!(outside, PackError::DamagedFile(_)));
    let shared = changed(entry + 42, &0_u32.to_le_bytes());
    assert!(matches!(shared, PackError::DamagedFile(_)));
    let protected = changed(entry + 8, &1_u16.to_le_bytes());
    assert!(matches!(protected, PackError::UnsupportedFile(_)));
    let link = changed(entry + 38, &0xa1ff_0000_u32.to_le_bytes());
    assert!(matches!(link, PackError::UnsupportedFile(_)));
    let end = honest.len() - 22;
    let many = u16::try_from(MAX_PACK_FILES + 1).unwrap().to_le_bytes();
    let many = changed(end + 8, &[many, many].concat());
    assert!(matches!(many, PackError::TooManyFiles));
    for (at, bytes) in [
        (end + 8, [3, 0, 3, 0]),
        (end + 12, [255; 4]),
        (end + 16, [255; 4]),
        (end + 4, [1, 0, 0, 0]),
        (entry, [0; 4]),
    ] {
        assert!(matches!(changed(at, &bytes), PackError::NotAnArchive));
    }
    for length in 0..honest.len() {
        assert!(Pack::read(Bytes::copy_from_slice(&honest[..length])).is_err());
    }
    let twice = [files[0], files[0]];
    assert!(matches!(refused(&twice), PackError::RepeatedFile(_)));
}

#[test]
fn a_set_of_packs_has_limits() {
    let repeated = PackSet::new(vec![pack(1, 0), pack(1, 9)], false);
    assert!(matches!(repeated, Err(PackError::RepeatedPack(_))));
    let many = (0..=MAX_PACKS as u8).map(|number| pack(number, 0));
    let many = PackSet::new(many.collect(), false);
    assert!(matches!(many, Err(PackError::TooManyPacks)));
    let none = PackSet::new(Vec::new(), true).unwrap();
    assert_eq!(**none.offer(), PackOffer::default());
    assert!(pack(1, 0).with_key("short").is_err());
    assert!(pack(1, 0).with_address("ftp:\x2f/a").is_err());
    assert!(pack(1, 0).with_address("https:\x2f/a b").is_err());
}

fn chunks(packets: &[GamePacket]) -> Vec<(String, u32, usize)> {
    let chunk = |packet: &GamePacket| match packet {
        GamePacket::ResourcePackChunkData(chunk) => {
            Some((chunk.id.clone(), chunk.index, chunk.data.len()))
        }
        _ => None,
    };
    packets.iter().filter_map(chunk).collect()
}

fn announced(packets: &[GamePacket]) -> Vec<(String, u32)> {
    let info = |packet: &GamePacket| match packet {
        GamePacket::ResourcePackDataInfo(info) => Some((info.id.clone(), info.chunk_count)),
        _ => None,
    };
    packets.iter().filter_map(info).collect()
}

#[test]
fn chunks_leave_one_at_a_time_and_not_too_fast() {
    let packs = PackSet::new(vec![pack(1, 300_000), pack(2, 10)], false).unwrap();
    let size = packs.packs()[0].archive().len();
    let mut delivery = PackDelivery::new(Arc::new(packs));
    delivery.open();
    assert_eq!(delivery.begin(&[]), Err(DeliveryError::OutOfTurn));
    let info = delivery.begin(&[id(1), id(2)]).unwrap();
    assert_eq!(announced(info.as_slice()), [(id(1), 3)]);
    assert_eq!(
        delivery.request(&request(2, 0)),
        Err(DeliveryError::UnknownPack(id(2)))
    );
    for index in 0..3 {
        assert_eq!(delivery.request(&request(1, index)), Ok(()));
    }
    assert!(delivery.is_unfinished());
    assert_eq!(chunks(&delivery.next(1_000)), [(id(1), 0, CHUNK_BYTES)]);
    assert_eq!(delivery.due_at_ms(), None);
    assert!(delivery.next(9_000).is_empty());
    delivery.delivered();
    assert_eq!(delivery.due_at_ms(), Some(1_000 + CHUNK_INTERVAL_MS));
    assert!(delivery.next(1_000 + CHUNK_INTERVAL_MS - 1).is_empty());
    assert_eq!(chunks(&delivery.next(1_200)), [(id(1), 1, CHUNK_BYTES)]);
    delivery.delivered();
    let last = delivery.next(5_000);
    assert_eq!(chunks(&last), [(id(1), 2, size - 2 * CHUNK_BYTES)]);
    assert_eq!(announced(&last), [(id(2), 1)]);
    delivery.delivered();
    assert_eq!(delivery.request(&request(1, 2)), Ok(()));
    assert_eq!(delivery.request(&request(2, 0)), Ok(()));
    let again = delivery.next(6_000);
    assert_eq!((chunks(&again).len(), announced(&again).len()), (1, 0));
    delivery.delivered();
    assert_eq!(chunks(&delivery.next(7_000)).len(), 1);
    assert!(!delivery.is_unfinished());
}

#[test]
fn wrong_requests_for_packs_are_refused() {
    let packs = Arc::new(PackSet::new(vec![pack(1, 10)], false).unwrap());
    let mut delivery = PackDelivery::new(Arc::clone(&packs));
    assert_eq!(delivery.begin(&[id(1)]), Err(DeliveryError::OutOfTurn));
    assert_eq!(
        delivery.request(&request(1, 0)),
        Err(DeliveryError::OutOfTurn)
    );
    delivery.open();
    let wrong_version = format!("{}_9.9.9", numbered(1));
    for unknown in [id(2), wrong_version, String::new()] {
        let expected = Err(DeliveryError::UnknownPack(unknown.clone()));
        assert_eq!(delivery.begin(&[unknown]), expected);
    }
    assert_eq!(
        delivery.begin(&[id(1), numbered(1)]),
        Err(DeliveryError::RepeatedPack(numbered(1)))
    );
    let bare = numbered(1).to_uppercase();
    let info = delivery.begin(std::slice::from_ref(&bare)).unwrap();
    assert_eq!(announced(info.as_slice()), [(bare, 1)]);
    assert_eq!(delivery.begin(&[id(1)]), Err(DeliveryError::OutOfTurn));
    for index in [-1, 1, i32::MAX, i32::MIN] {
        assert_eq!(
            delivery.request(&request(1, index)),
            Err(DeliveryError::UnknownChunk(index))
        );
    }
    assert_eq!(delivery.request(&request(1, 0)), Ok(()));
    assert_eq!(delivery.request(&request(1, 0)), Ok(()));
    assert_eq!(
        delivery.request(&request(1, 0)),
        Err(DeliveryError::RepeatedChunk(0))
    );
    delivery.close();
    assert_eq!(delivery.due_at_ms(), None);
    let mut nothing = PackDelivery::new(Arc::default());
    nothing.open();
    assert!(!nothing.is_open());
}

fn answered(is_required: bool, response: PackResponse) -> Result<GamePacket, ProtocolError> {
    let packs = PackSet::new(vec![pack(1, 0)], is_required).unwrap();
    let mut spawn = SpawnSequence::new(SpawnSettings {
        runtime_id: 1,
        game_mode: GameMode::Creative,
        position: [0.0; 3],
        pitch: 0.0,
        yaw: 0.0,
        world_spawn: [0.0; 3],
        world_name: String::new(),
        time: 0,
        daylight_cycle: false,
        max_chunk_radius: 8,
        catalog: SpawnCatalog {
            packs: Arc::clone(packs.offer()),
            ..SpawnCatalog::default()
        },
    });
    let mut out = Vec::new();
    spawn.start(&mut out);
    let info = SpawnAction::Send(GamePacket::ResourcePacksInfo(Arc::clone(packs.offer())));
    assert_eq!(out, [info]);
    let response = ResourcePackClientResponse { response };
    spawn.handle(GamePacket::ResourcePackClientResponse(response), &mut out)?;
    match out.pop() {
        Some(SpawnAction::Send(packet)) => Ok(packet),
        other => unreachable!("{other:?}"),
    }
}

#[test]
fn only_required_packs_keep_a_player_out() {
    let stacked = |answer| match answer {
        Ok(GamePacket::ResourcePackStack(stack)) => stack.offer.packs.len(),
        other => unreachable!("{other:?}"),
    };
    assert_eq!(stacked(answered(false, PackResponse::HaveAllPacks)), 1);
    assert_eq!(stacked(answered(true, PackResponse::HaveAllPacks)), 1);
    assert_eq!(stacked(answered(false, PackResponse::Refused)), 0);
    assert_eq!(
        answered(true, PackResponse::Refused),
        Err(ProtocolError::PacksNeeded)
    );
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str, files: &[(&str, &[u8])]) -> Self {
        let path = std::env::temp_dir().join(format!("xo-packs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        for (name, content) in files {
            std::fs::write(path.join(name), content).unwrap();
        }
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_folder_of_packs_is_read_in_order() {
    let (one, two, three) = (archive(1, 0), archive(2, 0), archive(3, 0));
    let folder = Folder::new(
        "order",
        &[
            ("a.mcpack", &one),
            ("b.zip", &two),
            ("c.MCPACK", &three),
            ("b.zip.key", format!("{KEY}\r\n").as_bytes()),
            ("notes.txt", b"not a pack"),
        ],
    );
    let address = "https:\x2f/example.com/a.mcpack";
    let config = PacksConfig {
        is_required: true,
        order: vec!["c.MCPACK".to_owned()],
        addresses: [("a.mcpack".to_owned(), address.to_owned())].into(),
    };
    let mut setup = Setup::default();
    let module: &'static [u8] = Box::leak(archive(4, 0).into_boxed_slice());
    assert!(setup.pack(module).is_ok());
    let packs = read_packs(&folder.0, &config, &mut setup).unwrap();
    let offer = packs.offer();
    let last = |pack: &OfferedPack| pack.uuid[15];
    let order: Vec<u8> = offer.packs.iter().map(last).collect();
    assert_eq!(order, [4, 3, 1, 2]);
    assert!(offer.is_required);
    assert_eq!(offer.packs[2].address, address);
    assert_eq!(offer.packs[3].key, KEY);
    let unknown = PacksConfig {
        order: vec!["../b.zip".to_owned()],
        ..PacksConfig::default()
    };
    let refused = read_packs(&folder.0, &unknown, &mut Setup::default());
    assert!(refused.unwrap_err().to_string().contains("packs.order"));
}

#[test]
fn a_server_without_packs_offers_nothing() {
    let missing = std::env::temp_dir().join("xo-there-is-no-such-folder");
    let config = PacksConfig {
        is_required: true,
        ..PacksConfig::default()
    };
    let packs = read_packs(&missing, &config, &mut Setup::default()).unwrap();
    assert_eq!(**packs.offer(), PackOffer::default());
}

#[test]
fn a_damaged_pack_in_the_folder_is_named() {
    let folder = Folder::new("damaged", &[("bad.zip", b"PK")]);
    let config = PacksConfig::default();
    let refused = read_packs(&folder.0, &config, &mut Setup::default());
    assert!(refused.unwrap_err().to_string().contains("bad.zip"));
}

#[test]
fn a_module_with_a_damaged_pack_does_not_start() {
    let mut setup = Setup::default();
    assert!(setup.pack(b"nothing").is_err());
    assert!(!setup.are_packs_required());
    setup.require_packs();
    assert!(setup.are_packs_required());
}
