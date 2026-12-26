use xo::*;

const FLOOR: [[i32; 3]; 2] = [[80, 120, 80], [103, 120, 103]];
const WALLS: [[i32; 3]; 2] = [[80, 121, 80], [103, 124, 103]];
const INSIDE: [[i32; 3]; 2] = [[81, 121, 81], [102, 124, 102]];
const CORNERS: [[f32; 3]; 2] = [[84.0, 121.0, 84.0], [100.0, 121.0, 100.0]];
const ARMOUR: [(Armour, &str); 4] = [
    (Armour::Head, "iron_helmet"),
    (Armour::Chest, "iron_chestplate"),
    (Armour::Legs, "iron_leggings"),
    (Armour::Feet, "iron_boots"),
];
const COUNTDOWN: u32 = 3;

static WINS: Saved<i64> = ranked("wins");

#[derive(Default)]
struct Duel {
    waiting: Option<Player>,
    fighters: Option<[Player; 2]>,
    countdown: Option<Timer>,
    seconds_left: u32,
}

#[event]
fn start() {
    if !is_main_world() {
        return;
    }
    set_combat(
        Combat::new()
            .fall_damage(false)
            .instant_respawn(true)
            .keep_items(true),
    );
    show_health_below_names("§c❤");
    show_scores_in_list("Duels won");
    for ([from, to], block) in [(FLOOR, "smooth_stone"), (WALLS, "glass"), (INSIDE, "air")] {
        fill(from, to, block);
    }
}

#[event]
fn join(player: Player) {
    WINS.get(player).then(move |wins| save_score(player, wins));
}

#[command("Waits for a rival, or leaves the queue")]
fn duel(player: Player, game: &mut Duel) -> Result<Option<&'static str>, &'static str> {
    if !is_main_world() {
        return Err("Duels are played in the main world");
    }
    if game.fighters.is_some() {
        return Err("Wait for the end of this duel");
    }
    match game.waiting.take() {
        None => {
            game.waiting = Some(player);
            Ok(Some("Waiting for a rival"))
        }
        Some(rival) if rival == player => Ok(Some("You left the queue")),
        Some(rival) => {
            begin(game, [rival, player]);
            Ok(None)
        }
    }
}

#[event]
fn hurt(player: Player, attacker: Option<Player>, game: &mut Duel) -> Answer {
    let is_right = attacker.is_none_or(|attacker| {
        game.countdown.is_none() && is_fighter(game, player) && is_fighter(game, attacker)
    });
    allow_if(is_right || !is_main_world())
}

#[event]
fn drop_item(player: Player, game: &mut Duel) -> Answer {
    allow_if(!is_fighter(game, player))
}

#[event]
fn death(player: Player, game: &mut Duel) {
    finish(game, player);
}

#[event]
fn leave(player: Player, game: &mut Duel) {
    game.waiting.take_if(|waiting| *waiting == player);
    finish(game, player);
}

fn is_fighter(game: &Duel, player: Player) -> bool {
    game.fighters
        .is_some_and(|fighters| fighters.contains(&player))
}

fn begin(game: &mut Duel, fighters: [Player; 2]) {
    for (player, corner) in fighters.into_iter().zip(CORNERS) {
        player.keep_state();
        player.clear_items();
        player.clear_effects();
        player.set_game_mode(GameMode::Adventure);
        player.heal(f32::MAX);
        player.set_item(0, "stone_sword");
        player.hold(0);
        for (piece, item) in ARMOUR {
            player.set_armour(piece, item);
        }
        player.teleport(corner);
    }
    game.fighters = Some(fighters);
    game.seconds_left = COUNTDOWN;
    game.countdown = Some(every(seconds(1), count));
}

fn count(game: &mut Duel) {
    if game.seconds_left > 0 {
        let title = Title::new(game.seconds_left.to_string()).times(0, 20, 5);
        game.seconds_left -= 1;
        show(game, &title, "random.click");
    } else {
        stop_countdown(game);
        show(game, &Title::new("Fight!"), "random.levelup");
    }
}

fn show(game: &Duel, title: &Title, sound: &str) {
    for player in game.fighters.into_iter().flatten() {
        player.show_title(title);
        player.sound(sound);
    }
}

fn finish(game: &mut Duel, loser: Player) {
    let Some(fighters) = game.fighters.take_if(|fighters| fighters.contains(&loser)) else {
        return;
    };
    stop_countdown(game);
    for player in fighters {
        player.restore_state();
    }
    for winner in fighters.into_iter().filter(|player| *player != loser) {
        broadcast(format!("{} wins the duel", winner.name()));
        WINS.add(winner, 1)
            .then(move |wins| save_score(winner, wins));
    }
}

fn save_score(player: Player, wins: i64) {
    if let Ok(score) = i32::try_from(wins) {
        player.set_score(score);
    }
}

fn stop_countdown(game: &mut Duel) {
    if let Some(timer) = game.countdown.take() {
        timer.cancel();
    }
}
