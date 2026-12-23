use std::sync::{Arc, Mutex};

use xo_player::{
    Answers, BUSY_CLIENT_PATIENCE_TICKS, ChatLine, Confirm, Control, MAX_PENDING_FORMS, Menu,
    Module, PlayerId, Question, Questions,
};
use xo_protocol::{FormAnswer, FormResponse, GameMode, GamePacket};
use xo_testing::TestServer;

type Log = Arc<Mutex<Vec<String>>>;

struct Clerk(Log);

impl Clerk {
    fn note(&self, text: impl Into<String>) {
        if let Ok(mut log) = self.0.lock() {
            log.push(text.into());
        }
    }

    fn menu(name: &str) -> Menu<Self> {
        Menu::<Self>::new(name)
            .text("Choose one")
            .header("Kits")
            .button("Archer", |clerk, _, _| clerk.note("archer"))
            .divider()
            .button_with_image("Tank", "textures/items/diamond", |clerk, level, id| {
                clerk.note("tank");
                level.tell(id, "Heavy");
            })
            .on_close(|clerk, _, _| clerk.note("closed"))
    }

    fn ask(level: &mut Control<'_, Self>, id: PlayerId) {
        let mut form = Questions::<Self>::new("New match");
        form.label("Fill everything");
        let name = form.input("Name", "Match");
        let is_open = form.toggle("Open", true);
        let size = form.slider("Players", 2..=16);
        let map = form.dropdown("Map", ["Snow", "Sand"]);
        form.on_close(|clerk, _, _| clerk.note("closed"));
        level.show_questions(id, form, move |clerk, _, _, answers| {
            clerk.note(format!(
                "{} {} {} {}",
                answers.get(&name),
                answers.get(&is_open),
                answers.get(&size),
                answers.get(&map)
            ));
        });
    }
}

impl Module for Clerk {
    type Player = ();

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, line: &ChatLine) {
        match line.message.as_str() {
            "ask" => Self::ask(level, id),
            "confirm" => {
                let confirm = Confirm::new("Leave", "Really?", "Yes", "No");
                level.show_confirm(id, confirm, |clerk, _, _, is_sure| {
                    clerk.note(format!("sure {is_sure}"));
                });
            }
            "close" => level.close_forms(id),
            "again" => {
                let menu = Menu::new("One").button("More", |_, level, id| {
                    level.show_menu(id, Self::menu("Two"));
                });
                level.show_menu(id, menu);
            }
            name => {
                let is_shown = level.show_menu(id, Self::menu(name));
                if !is_shown {
                    self.note("no room");
                }
            }
        }
    }
}

fn clerk() -> (TestServer, PlayerId, Log) {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    let log = Log::default();
    assert_eq!(server.level_mut().install(Clerk(Arc::clone(&log))), Ok(()));
    let ana = server.join("Ana");
    server.packets(ana);
    (server, ana, log)
}

fn take(log: &Log) -> Vec<String> {
    log.lock()
        .map(|mut log| std::mem::take(&mut *log))
        .unwrap_or_default()
}

fn respond(server: &mut TestServer, id: PlayerId, answer: FormAnswer) {
    let form = server.level().open_form(id).map_or(0, |form| form.id);
    server.send(
        id,
        GamePacket::FormResponse(FormResponse { id: form, answer }),
    );
}

fn requests(server: &mut TestServer, id: PlayerId) -> usize {
    let packets = server.packets(id).into_iter();
    packets
        .filter(|packet| matches!(packet, GamePacket::FormRequest(_)))
        .count()
}

#[test]
fn a_button_runs_its_own_code_once() {
    let (mut server, ana, log) = clerk();
    server.say(ana, "Kits");
    let form = server.form(ana).unwrap_or_default();
    assert_eq!(form["type"], "form");
    assert_eq!(form["title"], "Kits");
    assert_eq!(form["elements"][3]["image"]["type"], "path");
    assert!(server.press_button(ana, "Tank"));
    assert_eq!(take(&log), ["tank"]);
    assert_eq!(
        server.messages(ana).last().map(String::as_str),
        Some("Heavy")
    );
    assert_eq!(server.form(ana), None);
    assert!(!server.press_button(ana, "Tank"));
    let repeated = FormResponse {
        id: 1,
        answer: FormAnswer::Submitted("0".to_owned()),
    };
    server.send(ana, GamePacket::FormResponse(repeated));
    assert_eq!(take(&log), Vec::<String>::new());
}

#[test]
fn a_bad_answer_counts_as_closing_the_menu() {
    let (mut server, ana, log) = clerk();
    for answer in ["2", "-1", "\"0\"", "[0]", "null", "", "0 0"] {
        server.ticks(40);
        server.say(ana, "Kits");
        server.answer_form(ana, answer);
        assert_eq!(take(&log), ["closed"], "{answer}");
    }
    server.say(ana, "Kits");
    server.answer_form(ana, "0\n");
    assert_eq!(take(&log), ["archer"]);
}

#[test]
fn a_confirmation_that_is_closed_is_a_refusal() {
    let (mut server, ana, log) = clerk();
    server.say(ana, "confirm");
    assert!(server.press_button(ana, "Yes"));
    server.say(ana, "confirm");
    assert!(server.press_button(ana, "No"));
    server.say(ana, "confirm");
    server.close_form(ana);
    assert_eq!(take(&log), ["sure true", "sure false", "sure false"]);
}

#[test]
fn answers_have_types_and_limits() {
    let (mut server, ana, log) = clerk();
    for (answer, expected) in [
        ("[null,\"Duel\",false,4,1]", "Duel false 4 1"),
        ("[\"Duel\",true,16.0,0]", "Duel true 16 0"),
        ("[null,\"Duel\",false,17,1]", "closed"),
        ("[null,\"Duel\",false,4.5,1]", "closed"),
        ("[null,\"Duel\",false,4,2]", "closed"),
        ("[null,\"Duel\",false,4,-1]", "closed"),
        ("[null,7,false,4,1]", "closed"),
        ("[null,\"Duel\",0,4,1]", "closed"),
        ("[null,\"Duel\",false,[4],1]", "closed"),
        ("[null,\"Duel\",false]", "closed"),
        ("[null,\"Duel\",false,4,1,1]", "closed"),
        ("{}", "closed"),
    ] {
        server.ticks(40);
        server.say(ana, "ask");
        server.answer_form(ana, answer);
        assert_eq!(take(&log), [expected], "{answer}");
    }
}

#[test]
fn a_question_of_another_form_has_no_answer() {
    fn read(answers: &Answers, question: &Question<String>) -> String {
        answers.get(question)
    }
    let mut other = Questions::<Clerk>::new("Other");
    for _ in 0..9 {
        other.divider();
    }
    let foreign = other.input("Name", "");
    let (mut server, ana, log) = clerk();
    assert_eq!(take(&log), Vec::<String>::new());
    struct Asker(Option<Question<String>>, Log);
    impl Module for Asker {
        type Player = ();

        fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
            let mut form = Questions::new("Form");
            form.input("Name", "");
            let foreign = self.0.take();
            level.show_questions(id, form, move |asker, _, _, answers| {
                let text = foreign.map(|question| read(&answers, &question));
                if let Ok(mut log) = asker.1.lock() {
                    log.push(format!("{text:?}"));
                }
            });
        }
    }
    let asker = Asker(Some(foreign), Arc::clone(&log));
    assert_eq!(server.level_mut().install(asker), Ok(()));
    let bea = server.join("Bea");
    server.answer_form(bea, "[\"Bea\"]");
    assert_eq!(take(&log), ["Some(\"\")"]);
    server.leave(ana);
}

#[test]
fn a_busy_client_is_asked_again_until_its_time_ends() {
    let (mut server, ana, log) = clerk();
    server.say(ana, "Kits");
    assert_eq!(requests(&mut server, ana), 1);
    respond(&mut server, ana, FormAnswer::Busy);
    server.ticks(9);
    assert_eq!(requests(&mut server, ana), 0);
    server.ticks(1);
    assert_eq!(requests(&mut server, ana), 1);
    assert!(server.press_button(ana, "Archer"));
    assert_eq!(take(&log), ["archer"]);
    server.say(ana, "Kits");
    for _ in 0..BUSY_CLIENT_PATIENCE_TICKS / 10 {
        respond(&mut server, ana, FormAnswer::Busy);
        server.ticks(10);
    }
    assert_eq!(take(&log), Vec::<String>::new());
    respond(&mut server, ana, FormAnswer::Busy);
    assert_eq!(take(&log), ["closed"]);
    assert_eq!(server.form(ana), None);
}

#[test]
fn forms_wait_for_their_turn_and_have_a_limit() {
    let (mut server, ana, log) = clerk();
    for name in 0..MAX_PENDING_FORMS + 1 {
        server.ticks(40);
        server.say(ana, &name.to_string());
    }
    assert_eq!(take(&log), ["no room"]);
    assert_eq!(requests(&mut server, ana), 1);
    server.close_form(ana);
    assert_eq!(server.form(ana).unwrap_or_default()["title"], "1");
    assert_eq!(take(&log), ["closed"]);
    server.ticks(40);
    server.say(ana, "close");
    assert_eq!(take(&log).len(), MAX_PENDING_FORMS - 1);
    assert_eq!(server.form(ana), None);
    assert!(server.packets(ana).contains(&GamePacket::CloseForms));
}

#[test]
fn a_menu_can_open_another() {
    let (mut server, ana, log) = clerk();
    server.say(ana, "again");
    assert!(server.press_button(ana, "More"));
    assert!(server.press_button(ana, "Archer"));
    assert_eq!(take(&log), ["archer"]);
}

#[test]
fn a_player_that_leaves_answers_nothing() {
    let (mut server, ana, log) = clerk();
    server.say(ana, "Kits");
    server.leave(ana);
    server.ticks(20);
    assert_eq!(take(&log), Vec::<String>::new());
}
