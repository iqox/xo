use xo::*;

#[event]
fn join(player: Player) {
    player.message(format!("Welcome, {}!", player.name()));
}

#[event]
fn break_block(player: Player, block: Block) -> Answer {
    if block.is("stone") {
        player.message("The floor stays");
        return deny("You cannot break that");
    }
    allow()
}

#[command("Heals you")]
fn heal(player: Player, amount: Option<u8>) -> &'static str {
    player.heal(amount.unwrap_or(20));
    after(seconds(3), move || player.message("Feeling better?"));
    "Healed"
}
