use xo_player::{Cause, Control, Module, PlayerId};
use xo_protocol::{GameMode, GamePacket, ScoreChange};
use xo_testing::TestServer;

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

fn with(server: &mut TestServer, act: impl FnOnce(&mut Control<'_, Once>) + Send + 'static) {
    assert_eq!(
        server.level_mut().install(Once(Some(Box::new(act)))),
        Ok(())
    );
    server.start();
}

fn arena() -> (TestServer, PlayerId, PlayerId) {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    let ana = server.join("Ana");
    let luis = server.join("Luis");
    server.ticks(2);
    server.packets(ana);
    server.packets(luis);
    (server, ana, luis)
}

fn seen(server: &mut TestServer, id: PlayerId) -> Vec<String> {
    let mut seen = Vec::new();
    for packet in server.packets(id) {
        match packet {
            GamePacket::SetDisplayObjective(shown) => {
                seen.push(format!("{} {}", shown.slot, shown.title));
            }
            GamePacket::RemoveObjective(_) => seen.push("removed".to_owned()),
            GamePacket::SetScore(changes) => {
                seen.extend(changes.into_iter().map(|change| match change {
                    ScoreChange::SetPlayer {
                        unique_id, score, ..
                    } => format!("{unique_id}={score}"),
                    ScoreChange::Remove { id, .. } => format!("-{}", id - 15),
                    ScoreChange::Set { text, .. } => text,
                }));
            }
            _ => {}
        }
    }
    seen
}

#[test]
fn health_below_names_follows_every_player() {
    let (mut server, ana, luis) = arena();
    with(&mut server, |level| level.show_health_below_names("hearts"));
    server.tick();
    let all = vec![
        "belowname hearts".to_owned(),
        format!("{ana}=20"),
        format!("{luis}=20"),
    ];
    assert_eq!(seen(&mut server, ana), all);
    server.ticks(5);
    assert!(seen(&mut server, ana).starts_with(&[]) && seen(&mut server, luis) == all);
    with(&mut server, move |level| {
        if let Some(mut player) = level.player(luis) {
            player.hurt(2.5, Cause::Other("ray"));
        }
    });
    server.tick();
    assert_eq!(seen(&mut server, ana), [format!("{luis}=18")]);
    server.leave(luis);
    server.tick();
    assert_eq!(seen(&mut server, ana), [format!("-{luis}")]);
}

#[test]
fn scores_in_the_list_reach_who_joins_later() {
    let (mut server, ana, luis) = arena();
    with(&mut server, move |level| {
        level.show_scores_in_list("Kills");
        level.set_score(ana, 7);
        level.set_score(99, 7);
        assert_eq!(
            [level.score(ana), level.score(luis), level.score(99)],
            [7, 0, 0]
        );
    });
    server.tick();
    let eva = server.join("Eva");
    server.tick();
    let shown = seen(&mut server, eva);
    assert_eq!(shown[0], "list Kills");
    assert_eq!(shown[1], format!("{ana}=7"));
    seen(&mut server, ana);
    with(&mut server, |level| {
        level.show_scores_in_list("Wins");
    });
    server.tick();
    let shown = seen(&mut server, ana);
    assert_eq!(shown[..2], ["removed", "list Wins"]);
    with(&mut server, |level| {
        level.hide_scores_in_list();
        level.hide_health_below_names();
    });
    server.tick();
    assert_eq!(seen(&mut server, ana), ["removed"]);
}
