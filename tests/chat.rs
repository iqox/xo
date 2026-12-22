use std::sync::Arc;

use xo_player::{
    CHAT_BURST, JournalEntry, Level, LevelEvent, LevelSettings, LoadedPlayer, MAX_CHAT_CHARACTERS,
    PlayerId, PlayerProfile, clean_message,
};
use xo_protocol::{
    AuthoredText, GameMode, GamePacket, PackResponse, RequestChunkRadius,
    ResourcePackClientResponse, SetLocalPlayerAsInitialised, Skin, SpawnCatalog, Text,
};
use xo_world::World;

const ANA: PlayerId = 1;
const LUIS: PlayerId = 2;

struct Server {
    level: Level,
    heard: Vec<(PlayerId, Text)>,
}

impl Server {
    fn new() -> Self {
        let settings = LevelSettings {
            game_mode: GameMode::Creative,
            position: [0.5, 64.0, 0.5],
            world_name: String::new(),
            time: 0,
            daylight_cycle: false,
            max_chunk_radius: 4,
            max_players: 8,
        };
        Self {
            level: Level::new(World::flat(0, &[]), SpawnCatalog::default(), settings),
            heard: Vec::new(),
        }
    }

    fn collect(&mut self, out: Vec<(PlayerId, LevelEvent)>) {
        for (id, event) in out {
            if let LevelEvent::Packets(packets) = event {
                self.heard
                    .extend(packets.into_iter().filter_map(|packet| match packet {
                        GamePacket::Text(text) => Some((id, text)),
                        _ => None,
                    }));
            }
        }
    }

    fn handle(&mut self, id: PlayerId, packet: GamePacket) {
        let mut out = Vec::new();
        self.level.handle(id, packet, &mut out);
        self.collect(out);
    }

    fn join(&mut self, id: PlayerId, name: &str) {
        let profile = PlayerProfile {
            name: name.to_owned(),
            uuid: [id as u8; 16],
            xuid: id.to_string(),
            play_fab_id: String::new(),
            skin: Arc::new(Skin::default()),
        };
        let mut out = Vec::new();
        self.level.join(id, profile, &mut out);
        for (id, _) in self.level.take_player_requests() {
            self.level.load_player(id, LoadedPlayer::New, &mut out);
        }
        self.collect(out);
    }

    fn spawn(&mut self, id: PlayerId, name: &str) {
        self.join(id, name);
        for response in [PackResponse::HaveAllPacks, PackResponse::Completed] {
            let response = ResourcePackClientResponse { response };
            self.handle(id, GamePacket::ResourcePackClientResponse(response));
        }
        let radius = RequestChunkRadius {
            radius: 2,
            max_radius: 2,
        };
        self.handle(id, GamePacket::RequestChunkRadius(radius));
        loop {
            let requests = self.level.take_column_requests();
            if requests.is_empty() {
                break;
            }
            let mut out = Vec::new();
            for position in requests {
                let column = self.level.world().generate(position);
                self.level.load(position, column, &mut out);
            }
            self.collect(out);
        }
        let initialised = SetLocalPlayerAsInitialised { runtime_id: id };
        self.handle(id, GamePacket::SetLocalPlayerAsInitialised(initialised));
    }

    fn say(&mut self, id: PlayerId, message: &str) {
        let claimed = AuthoredText {
            name: "Server".to_owned(),
            xuid: "999".to_owned(),
            message: message.to_owned(),
        };
        self.handle(id, GamePacket::Text(Text::Chat(claimed)));
    }

    fn take_heard(&mut self) -> Vec<(PlayerId, Text)> {
        std::mem::take(&mut self.heard)
    }
}

fn both() -> Server {
    let mut server = Server::new();
    server.spawn(ANA, "Ana");
    server.spawn(LUIS, "Luis");
    server.take_heard();
    server
}

fn from_ana(message: &str) -> Text {
    Text::Chat(AuthoredText {
        name: "Ana".to_owned(),
        xuid: "1".to_owned(),
        message: message.to_owned(),
    })
}

fn notice(key: &'static str, name: &str) -> Text {
    Text::Translation {
        key,
        parameters: vec![name.to_owned()],
    }
}

#[test]
fn everyone_hears_the_real_author() {
    let mut server = both();
    server.say(ANA, "  hola\n§cAdmin§r: \u{202e}hey  ");
    let said = from_ana("hola Admin: hey");
    assert_eq!(server.take_heard(), [(ANA, said.clone()), (LUIS, said)]);
    assert_eq!(
        server.level.take_journal(),
        [JournalEntry::Said {
            name: "Ana".to_owned(),
            message: "hola Admin: hey".to_owned(),
        }]
    );
    assert_eq!(server.level.take_journal(), []);
}

#[test]
fn nothing_is_said_without_words_or_before_playing() {
    let mut server = both();
    for message in ["", "   ", "§a§b", "\n\t"] {
        server.say(ANA, message);
    }
    let system = Text::System("hola".to_owned());
    server.handle(ANA, GamePacket::Text(system));
    server.join(3, "Eva");
    server.say(3, "hola");
    server.say(4, "hola");
    assert_eq!(server.take_heard(), []);
}

#[test]
fn a_fast_writer_is_warned_and_recovers() {
    let mut server = both();
    for _ in 0..CHAT_BURST + 3 {
        server.say(ANA, "x");
    }
    let heard = server.take_heard();
    let by_luis = heard.iter().filter(|(id, _)| *id == LUIS).count();
    assert_eq!(by_luis, CHAT_BURST as usize);
    let warnings = heard
        .iter()
        .filter(|(_, text)| matches!(text, Text::System(_)));
    assert!(warnings.clone().all(|(id, _)| *id == ANA));
    assert_eq!(warnings.count(), 3);
    server.say(LUIS, "y");
    assert_eq!(server.take_heard().len(), 2);
    for _ in 0..20 {
        server.level.tick(&mut Vec::new());
    }
    server.say(ANA, "z");
    server.say(ANA, "z");
    let heard = server.take_heard();
    assert_eq!(heard.len(), 3);
    assert_eq!(heard[0], (ANA, from_ana("z")));
}

#[test]
fn long_messages_are_refused() {
    let mut server = both();
    server.say(ANA, &"ñ".repeat(MAX_CHAT_CHARACTERS));
    assert_eq!(server.take_heard().len(), 2);
    server.say(ANA, &"ñ".repeat(MAX_CHAT_CHARACTERS + 1));
    let heard = server.take_heard();
    assert!(matches!(&heard[..], [(ANA, Text::System(_))]));
}

#[test]
fn arrivals_and_departures_are_told_once() {
    let mut server = Server::new();
    server.spawn(ANA, "Ana");
    let joined = |name| notice("§e%multiplayer.player.joined", name);
    assert_eq!(server.take_heard(), [(ANA, joined("Ana"))]);
    server.join(LUIS, "Luis");
    server.level.leave(LUIS, &mut Vec::new());
    server.spawn(LUIS, "Luis");
    let expected = [(ANA, joined("Luis")), (LUIS, joined("Luis"))];
    assert_eq!(server.take_heard(), expected);
    let mut out = Vec::new();
    server.level.leave(LUIS, &mut out);
    server.collect(out);
    let left = notice("§e%multiplayer.player.left", "Luis");
    assert_eq!(server.take_heard(), [(ANA, left)]);
}

#[test]
fn cleaning_keeps_ordinary_text() {
    for (message, cleaned) in [
        (
            "¿Qué tal? 100% 👨\u{200d}👩\u{200d}👧 你好",
            "¿Qué tal? 100% 👨\u{200d}👩\u{200d}👧 你好",
        ),
        ("a§", "a"),
        ("§§a", "a"),
        ("a\u{0}b", "a b"),
    ] {
        assert_eq!(clean_message(message), cleaned);
    }
}
