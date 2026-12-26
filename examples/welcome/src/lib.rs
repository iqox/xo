use xo::*;

#[derive(Default)]
struct Visits(u32);

#[event]
fn join(player: Player, visits: &mut Visits) {
    visits.0 += 1;
    player.message(format!("Welcome, {}!", player.name()));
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
    allow()
}

#[command("Heals you")]
fn heal(player: Player, amount: Option<u8>) -> &'static str {
    player.heal(amount.unwrap_or(20));
    after(seconds(3), move || player.message("Feeling better?"));
    "Healed"
}
