use std::collections::BTreeMap;

use xo::*;

const FLOOR: [[i32; 3]; 2] = [[32, 120, 32], [47, 120, 47]];
const MIDDLE: [f32; 3] = [40.0, 121.0, 40.0];
const LOWEST: f32 = 115.0;

options! {
    "Seconds of countdown before a match begins"
    countdown: u32 = 5,
    "The title when a match begins"
    go: String = "Go!",
    "The text below that title"
    goal: String = "Break the snow under the others",
    "What everyone reads when a player falls"
    out: String = "{player} is out",
    "What everyone reads at the end"
    wins: String = "{player} wins! Wins today: {wins}",
}

#[derive(Default)]
struct Match {
    players: Vec<Player>,
    wins: BTreeMap<String, u32>,
    countdown: Option<Timer>,
    seconds_left: u32,
    is_playing: bool,
    is_alone: bool,
}

#[event]
fn start() {
    if is_main_world() {
        build_floor();
    }
}

#[command("Joins the next match of Spleef")]
fn spleef(player: Player, game: &mut Match) -> Result<(), &'static str> {
    if !is_main_world() {
        return Err("Spleef is played in the main world");
    }
    if game.is_playing || game.players.contains(&player) {
        return Err("Wait for the next match");
    }
    let menu = Menu::new("Spleef")
        .text(format!("Players waiting: {}", game.players.len()))
        .button_with_image("Play", "textures/items/diamond_shovel", enter)
        .button("Not now", |_| {});
    player.show_menu(menu);
    Ok(())
}

fn enter(player: Player, game: &mut Match) {
    if game.is_playing || game.players.contains(&player) {
        player.message("Wait for the next match");
        return;
    }
    game.players.push(player);
    player.keep_state();
    player.clear_items();
    player.set_game_mode(GameMode::Adventure);
    player.teleport(MIDDLE);
    if game.countdown.is_none() {
        game.seconds_left = options().countdown;
        game.countdown = Some(every(seconds(1), count));
    }
    show_survivors(game);
}

fn count(game: &mut Match) {
    if game.seconds_left > 0 {
        let title = Title::new(game.seconds_left.to_string()).times(0, 20, 5);
        for player in &game.players {
            player.show_title(&title);
            player.sound("random.click");
        }
        game.seconds_left -= 1;
        return;
    }
    stop_countdown(game);
    game.is_playing = true;
    game.is_alone = game.players.len() == 1;
    let shovel = Item::new("diamond_shovel")
        .named("§bSnow breaker")
        .unbreakable();
    let title = Title::new(&options().go).subtitle(&options().goal);
    for player in &game.players {
        player.set_game_mode(GameMode::Survival);
        player.set_item(0, shovel.clone());
        player.hold(0);
        player.show_title(&title);
        player.sound("random.levelup");
    }
}

#[event]
fn break_block(player: Player, block: Block, game: &mut Match) -> Answer {
    if !is_main_world() {
        return allow();
    }
    match (is_floor(block.position()), game.players.contains(&player)) {
        (true, true) if game.is_playing => allow().without_drops(),
        (false, false) => allow(),
        _ => deny("You cannot break that now"),
    }
}

#[event]
fn hurt(player: Player, game: &mut Match) -> Answer {
    allow_if(!game.players.contains(&player))
}

#[event]
fn drop_item(player: Player, game: &mut Match) -> Answer {
    allow_if(!game.players.contains(&player))
}

#[event]
fn moved(player: Player, position: Position, game: &mut Match) {
    if position.y < LOWEST {
        lose(player, game);
    }
}

#[event]
fn leave(player: Player, game: &mut Match) {
    lose(player, game);
}

fn lose(player: Player, game: &mut Match) {
    if !game.players.contains(&player) {
        return;
    }
    game.players.retain(|other| *other != player);
    player.hide_sidebar();
    player.restore_state();
    show_survivors(game);
    broadcast(options().out.replace("{player}", &player.name()));
    let survivors = game.players.len();
    if game.is_playing && (survivors == 0 || (survivors == 1 && !game.is_alone)) {
        finish(game);
    }
    if survivors == 0 {
        stop_countdown(game);
    }
}

fn finish(game: &mut Match) {
    game.is_playing = false;
    for winner in std::mem::take(&mut game.players) {
        let name = winner.name();
        let wins = game.wins.entry(name.clone()).or_default();
        *wins += 1;
        let text = options().wins.replace("{player}", &name);
        broadcast(text.replace("{wins}", &wins.to_string()));
        winner.hide_sidebar();
        winner.restore_state();
    }
    build_floor();
}

fn show_survivors(game: &Match) {
    for player in &game.players {
        player.sidebar("§lSpleef", [format!("Players: {}", game.players.len())]);
    }
}

fn stop_countdown(game: &mut Match) {
    if let Some(timer) = game.countdown.take() {
        timer.cancel();
    }
}

fn is_floor(place: [i32; 3]) -> bool {
    let [low, high] = FLOOR;
    (0..3).all(|axis| (low[axis]..=high[axis]).contains(&place[axis]))
}

fn build_floor() {
    fill(FLOOR[0], FLOOR[1], "snow");
}
