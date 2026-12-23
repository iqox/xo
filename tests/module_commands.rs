use std::sync::{Arc, Mutex};

use bytes::Bytes;
use xo_command::{Access, Argument, Call, Command, CommandSetError, Parameter, ParameterKind};
use xo_player::{
    Caller, ChatLine, Control, Decision, JournalEntry, Module, Modules, PlayerId, PlayerView, Reply,
};
use xo_protocol::{GameMode, GamePacket, RawPacket, Text};
use xo_testing::{GROUND, TestServer};

fn server() -> TestServer {
    match TestServer::new(GameMode::Creative) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    }
}

fn command(name: &'static str, access: Access, overloads: Vec<Vec<Parameter>>) -> Command {
    Command {
        name,
        aliases: &[],
        description: "A command of the game",
        access,
        overloads,
    }
}

#[derive(Default)]
struct Duel {
    waiting: Vec<PlayerId>,
}

impl Module for Duel {
    type Player = ();

    fn commands(&self) -> Vec<Command> {
        let choice = Parameter::required(
            "action",
            ParameterKind::Choice {
                name: "duel",
                values: &["join", "leave"],
            },
        );
        let target = Parameter::required("player", ParameterKind::Player);
        vec![
            command("duel", Access::Player, vec![vec![choice]]),
            command("heal", Access::Operator, vec![vec![target]]),
            command("crash", Access::Player, vec![vec![]]),
        ]
    }

    fn run(
        &mut self,
        level: &mut Control<'_, Self>,
        caller: Caller,
        call: &Call,
    ) -> Result<Vec<Reply>, Reply> {
        match (call.command, call.arguments.as_slice(), caller) {
            ("duel", [Argument::Choice("join")], Caller::Player(id)) => {
                if self.waiting.contains(&id) {
                    return Err(Reply::failed("You are already waiting"));
                }
                self.waiting.push(id);
                level.broadcast(format!("{} waiting", self.waiting.len()));
                Ok(vec![Reply::done("Joined"), Reply::done("Good luck {}")])
            }
            ("heal", [Argument::Player(target)], _) => {
                let healed = level.targets(caller, target)?;
                Ok(vec![Reply::done(format!("Healed {}", healed.len()))])
            }
            ("crash", ..) => {
                let missing = self.waiting[self.waiting.len()];
                Ok(vec![Reply::done(missing.to_string())])
            }
            _ => Err(Reply::failed("Only players can do that")),
        }
    }
}

#[test]
fn a_module_has_commands() {
    let mut server = server();
    assert_eq!(server.level_mut().install(Duel::default()), Ok(()));
    let ana = server.join("Ana");
    let is_offered = |packet: &GamePacket| match packet {
        GamePacket::AvailableCommands(commands) => {
            let named = |name| commands.iter().any(|command| command.name == name);
            named("duel") && !named("heal")
        }
        _ => false,
    };
    assert!(server.packets(ana).iter().any(is_offered));
    assert_eq!(server.run(ana, "/duel join"), ["Joined", "Good luck {}"]);
    assert_eq!(server.messages(ana), ["1 waiting"]);
    assert_eq!(server.run(ana, "/duel join"), ["You are already waiting"]);
    assert_eq!(server.console("duel join"), ["Only players can do that"]);
    assert_eq!(server.console("heal @a"), ["Healed 1"]);
    assert_eq!(server.console("heal Nobody").len(), 1);
    assert!(server.run(ana, "/heal Ana")[0].starts_with("%commands.generic.unknown"));
    assert!(server.console("help duel")[0].contains("/duel"));
    assert_eq!(server.console("list").len(), 2);
}

#[test]
fn a_command_that_panics_stops_the_server_and_answers() {
    let mut server = server();
    assert_eq!(server.level_mut().install(Duel::default()), Ok(()));
    let ana = server.join("Ana");
    assert_eq!(server.run(ana, "/crash"), ["The command failed"]);
    assert!(server.run(ana, "/duel join").is_empty());
    assert!(server.level_mut().take_stop());
    let journal = server.level_mut().take_journal();
    let name = "module_commands::Duel";
    assert!(journal.contains(&JournalEntry::ModuleFailed { name }));
}

#[test]
fn a_repeated_command_is_not_installed() {
    let mut server = server();
    let modules = Modules::default().with(Duel::default).with(Duel::default);
    let repeated = Err(CommandSetError::RepeatedName("duel"));
    assert_eq!(modules.install_in(server.level_mut()), repeated);

    struct Tell;
    impl Module for Tell {
        type Player = ();

        fn commands(&self) -> Vec<Command> {
            vec![command("tell", Access::Player, vec![vec![]])]
        }
    }
    let repeated = Err(CommandSetError::RepeatedName("tell"));
    assert_eq!(server.level_mut().install(Tell), repeated);
    assert_eq!(server.console("tell @a hi").len(), 1);
}

const EMOTE: u16 = 138;

struct Wire(Arc<Mutex<Vec<u16>>>);

impl Module for Wire {
    type Player = u32;

    fn may_receive(&mut self, player: &mut PlayerView<'_, u32>, packet: &GamePacket) -> Decision {
        if let Ok(mut seen) = self.0.lock() {
            seen.push(packet.packet_id());
        }
        *player.data += 1;
        let is_input = matches!(packet, GamePacket::PlayerAuthInput(_));
        Decision::allow_if(!is_input || *player.data > 1, "Wait")
    }

    fn may_send(&mut self, _: PlayerId, packet: &mut GamePacket) -> bool {
        if let GamePacket::Text(Text::Chat(said)) = packet {
            said.message = said.message.to_uppercase();
        }
        !matches!(packet, GamePacket::UpdateBlock(_))
    }

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, _: &ChatLine) {
        if let Some(mut player) = level.player(id) {
            player.send(emote());
        }
    }
}

fn emote() -> GamePacket {
    GamePacket::Raw(RawPacket {
        id: EMOTE,
        payload: Bytes::from_static(b"wave"),
    })
}

#[test]
fn packets_can_be_seen_changed_blocked_and_sent() {
    let mut server = server();
    let seen = Arc::default();
    assert_eq!(server.level_mut().install(Wire(Arc::clone(&seen))), Ok(()));
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.packets(ana);
    server.packets(luis);
    server.break_block(ana, [2, GROUND, 2]);
    assert_eq!(server.block_at([2, GROUND, 2]), Some("minecraft:stone"));
    assert_eq!(server.messages(ana), ["Wait"]);
    server.break_block(ana, [2, GROUND, 2]);
    assert_eq!(server.block_at([2, GROUND, 2]), Some("minecraft:air"));
    server.send(ana, emote());
    server.tick();
    server.say(ana, "hello");
    let packets = server.packets(luis);
    assert!(
        !packets
            .iter()
            .any(|packet| matches!(packet, GamePacket::UpdateBlock(_)))
    );
    let is_loud = |packet: &GamePacket| matches!(packet, GamePacket::Text(Text::Chat(said)) if said.message == "HELLO");
    assert!(packets.iter().any(is_loud));
    assert!(server.packets(ana).contains(&emote()));
    let seen = seen.lock().map(|seen| seen.clone()).unwrap_or_default();
    assert!(seen.contains(&EMOTE));
}
