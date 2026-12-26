use xo::*;

#[derive(Default)]
struct Visits(u32);

#[event]
fn join(player: Player, visits: &mut Visits) {
    visits.0 += 1;
    player.message(format!("Welcome, {}!", player.name()));
    player.title("Welcome!");
}

#[command("Tells how many players came")]
fn visits(visits: &mut Visits) -> String {
    format!("{} visits", visits.0)
}

#[event]
fn break_block(player: Player, block: Block) -> Answer {
    if block.is("stone") {
        player.message("The floor stays");
        return deny("You cannot break that");
    }
    if block.is("snow")
        && player.game_mode() == Some(GameMode::Survival)
        && player
            .held_item()
            .is_none_or(|item| !item.is("diamond_shovel"))
    {
        return deny("Use the shovel");
    }
    allow()
}

#[command("Heals you")]
fn heal(player: Player, amount: Option<u8>) -> &'static str {
    player.heal(amount.unwrap_or(20));
    after(seconds(3), move || player.message("Feeling better?"));
    "Healed"
}

#[command("Starts a snow digging round")]
fn snow_round(player: Player) -> &'static str {
    player.keep_state();
    player.clear_items();
    player.set_game_mode(GameMode::Survival);
    let shovel = Item::new("diamond_shovel")
        .count(1)
        .named("Snow breaker")
        .unbreakable()
        .enchant("efficiency", 5);
    player.set_item(0, shovel);
    player.hold(0);
    player.give("apple");
    player.give(Item::new("bread").count(2));
    player.teleport([4, 64, 4]);
    fill([3, 63, 3], [5, 63, 5], "snow");
    let title = Title::new("Go!").subtitle("Last one wins").times(0, 20, 5);
    player.show_title(&title);
    player.action_bar("Snow breaker ready");
    player.sidebar("Spleef", ["Players: 1", "Floor: snow"]);
    player.sound("random.click");
    "Ready"
}

#[command("Ends the snow round")]
fn leave_round(player: Player) -> String {
    let mode = player.game_mode();
    let held = player
        .held_item()
        .map(|item| item.name().to_owned())
        .unwrap_or_default();
    player.hide_sidebar();
    player.restore_state();
    format!("{mode:?}:{held}")
}
