use xo_player::{
    BarColour, BossBar, ChatLine, Control, MAX_SIDEBAR_LINES, Module, PlayerId, Sidebar, Sound,
    Title,
};
use xo_protocol::{BossChange, GameMode, GamePacket, ScoreChange, SetTitle, StopSound, Text};
use xo_testing::TestServer;

type Act = fn(&mut Control<'_, Painter>, PlayerId, &str);

struct Painter(Act);

impl Module for Painter {
    type Player = ();

    fn said(&mut self, level: &mut Control<'_, Self>, id: PlayerId, line: &ChatLine) {
        (self.0)(level, id, &line.message);
    }
}

fn painter(act: Act) -> (TestServer, PlayerId) {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    assert_eq!(server.level_mut().install(Painter(act)), Ok(()));
    let ana = server.join("Ana");
    server.packets(ana);
    (server, ana)
}

fn shown(server: &mut TestServer, id: PlayerId, order: &str) -> Vec<GamePacket> {
    server.say(id, order);
    let mut packets = server.packets(id);
    packets.retain(|packet| !matches!(packet, GamePacket::Text(Text::Chat(_))));
    packets
}

fn changed_lines(packets: &[GamePacket]) -> Vec<String> {
    let changes = packets.iter().filter_map(|packet| match packet {
        GamePacket::SetScore(changes) => Some(changes),
        _ => None,
    });
    changes
        .flatten()
        .map(|change| match change {
            ScoreChange::Remove { id, .. } => format!("-{id}"),
            ScoreChange::Set {
                id, score, text, ..
            } => {
                assert_eq!(*id, i64::from(*score));
                format!("+{id} {text}")
            }
            ScoreChange::SetPlayer { .. } => unreachable!("a sidebar has no players"),
        })
        .collect()
}

#[test]
fn a_sidebar_sends_only_the_lines_that_change() {
    let (mut server, ana) = painter(|level, id, order| {
        if let Some(mut player) = level.player(id) {
            let mut sidebar = Sidebar::new("Spleef");
            for line in order.split(',') {
                sidebar = sidebar.line(line);
            }
            player.show_sidebar(&sidebar);
        }
    });
    let first = shown(&mut server, ana, "Left: 4,same,same");
    assert!(matches!(first[0], GamePacket::SetDisplayObjective(_)));
    assert_eq!(
        changed_lines(&first),
        ["+0 Left: 4§1", "+1 same§2", "+2 same§3"]
    );
    let second = shown(&mut server, ana, "Left: 3,same,same");
    assert_eq!(second.len(), 2);
    assert_eq!(changed_lines(&second), ["-0", "+0 Left: 3§1"]);
    assert_eq!(shown(&mut server, ana, "Left: 3,same,same"), []);
    let shorter = shown(&mut server, ana, "Left: 3");
    assert_eq!(changed_lines(&shorter), ["-1", "-2"]);
}

#[test]
fn a_sidebar_has_a_limit_and_can_be_replaced_and_hidden() {
    let (mut server, ana) = painter(|level, id, order| {
        if let Some(mut player) = level.player(id) {
            match order {
                "hide" => player.hide_sidebar(),
                title => {
                    let lines = (0..20).map(|line| line.to_string());
                    player.show_sidebar(&lines.fold(Sidebar::new(title), Sidebar::line))
                }
            };
        }
    });
    assert_eq!(
        changed_lines(&shown(&mut server, ana, "One")).len(),
        MAX_SIDEBAR_LINES
    );
    let replaced = shown(&mut server, ana, "Two");
    assert!(matches!(replaced[0], GamePacket::RemoveObjective(_)));
    assert!(matches!(replaced[1], GamePacket::SetDisplayObjective(_)));
    assert_eq!(changed_lines(&replaced).len(), MAX_SIDEBAR_LINES);
    let title = server.player(ana).and_then(|session| session.sidebar());
    assert_eq!(title.map(Sidebar::title), Some("Two"));
    assert_eq!(shown(&mut server, ana, "hide").len(), 1);
    assert_eq!(shown(&mut server, ana, "hide"), []);
}

#[test]
fn a_boss_bar_updates_without_being_shown_again() {
    let (mut server, ana) = painter(|level, id, order| {
        let bar = BossBar::new("Dragon").colour(BarColour::Red);
        if let Some(mut player) = level.player(id) {
            match order {
                "full" => player.show_boss_bar(&bar),
                "hurt" => player.show_boss_bar(&bar.progress(0.5)),
                "broken" => player.show_boss_bar(&bar.progress(f32::NAN)),
                _ => player.hide_boss_bar(),
            };
        }
    });
    let mut changes = |order| {
        let packets = shown(&mut server, ana, order).into_iter();
        packets
            .filter_map(|packet| match packet {
                GamePacket::BossEvent(event) => Some((event.change, event.progress)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(changes("full"), [(BossChange::Show, 1.0)]);
    assert_eq!(changes("full"), []);
    assert_eq!(changes("hurt"), [(BossChange::Progress, 0.5)]);
    assert_eq!(changes("broken"), [(BossChange::Progress, 0.0)]);
    assert_eq!(changes("hide"), [(BossChange::Hide, 0.0)]);
    assert_eq!(changes("hide"), []);
}

#[test]
fn titles_and_notices_reach_the_player() {
    let (mut server, ana) = painter(|level, id, _| {
        if let Some(mut player) = level.player(id) {
            player
                .show_title(&Title::new("Go").subtitle("Run").times(5, 40, 10))
                .show_action_bar("3 left")
                .show_tip("")
                .show_tip("Tip")
                .show_toast("Win", "First")
                .stop_all_sounds();
        }
    });
    let packets = shown(&mut server, ana, "now");
    let titles: Vec<&SetTitle> = packets
        .iter()
        .filter_map(|packet| match packet {
            GamePacket::SetTitle(title) => Some(title),
            _ => None,
        })
        .collect();
    let times = SetTitle::Times {
        fade_in: 5,
        stay: 40,
        fade_out: 10,
    };
    assert_eq!(
        titles,
        [
            &times,
            &SetTitle::Title("Go".to_owned()),
            &SetTitle::Subtitle("Run".to_owned()),
            &SetTitle::ActionBar("3 left".to_owned()),
        ]
    );
    assert_eq!(
        packets.get(4),
        Some(&GamePacket::Text(Text::Tip("Tip".to_owned())))
    );
    assert!(matches!(packets[5], GamePacket::ToastRequest(_)));
    assert_eq!(packets[6], GamePacket::StopSound(StopSound::All));
}

#[test]
fn effects_reach_only_the_players_that_have_the_place_loaded() {
    let (mut server, ana) = painter(|level, _, order| {
        let x = if order == "near" { 3.0 } else { 3_000.0 };
        level.play_sound(&Sound::new("random.orb").pitch(2.0), [x, 64.0, 3.0]);
        level.show_particle("minecraft:heart_particle", [x, 64.0, 3.0]);
    });
    let bea = server.join("Bea");
    server.packets(ana);
    assert_eq!(shown(&mut server, ana, "near").len(), 2);
    server.packets(bea);
    assert_eq!(shown(&mut server, bea, "far"), []);
}
