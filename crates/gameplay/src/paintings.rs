use xo_player::{Click, Control, Level, MOTIVES, Module, Motive, PlayerId, Touch};
use xo_protocol::GameMode;

const PAINTING: &str = "minecraft:painting";
const NEVER_CHOSEN: [&str; 4] = ["Earth", "Fire", "Water", "Wind"];

pub struct Paintings;

#[must_use]
pub fn module() -> Paintings {
    Paintings
}

impl Module for Paintings {
    type Player = ();

    fn applied(&mut self, level: &mut Control<'_, Self>, id: PlayerId, click: Click) {
        let shared: &Level = level;
        let Some(session) = shared.player(id) else {
            return;
        };
        let held = session.inventory().held();
        let is_held = held.and_then(|held| shared.item_name(held)) == Some(PAINTING);
        let Some(place) = click.block.and_then(|block| in_front(block, click.face)) else {
            return;
        };
        if !is_held {
            return;
        }
        let is_free = session.game_mode() == GameMode::Creative;
        let Some(motive) = choose(level, place, click.face) else {
            return;
        };
        let cells: Vec<[i32; 3]> = level
            .painting_at(place, click.face, motive)
            .into_iter()
            .flat_map(|painting| painting.cells())
            .collect();
        let air = level.world().air();
        let Some(mut player) = level.player(id) else {
            return;
        };
        let may_hang = cells.into_iter().all(|cell| player.may_place(cell, air));
        if may_hang && (is_free || player.take_item(PAINTING, 1)) {
            level.hang(place, click.face, motive);
        }
    }

    fn touched(&mut self, level: &mut Control<'_, Self>, id: PlayerId, thing: u64, touch: Touch) {
        if touch != Touch::Hit {
            return;
        }
        let Some(painting) = level.painting(thing).copied() else {
            return;
        };
        let Some(mut player) = level.player(id) else {
            return;
        };
        let mode = player.session().map(|session| session.game_mode());
        let is_builder = matches!(mode, Some(GameMode::Survival | GameMode::Creative));
        if is_builder && painting.cells().all(|cell| player.may_break(cell)) {
            level.take_down(thing, mode == Some(GameMode::Survival));
        }
    }
}

fn choose(level: &mut Control<'_, Paintings>, place: [i32; 3], face: u8) -> Option<Motive> {
    let area = |motive: &Motive| u16::from(motive.width) * u16::from(motive.height);
    let fitting: Vec<Motive> = MOTIVES
        .into_iter()
        .filter(|motive| !NEVER_CHOSEN.contains(&motive.name))
        .filter(|motive| level.painting_at(place, face, *motive).is_some())
        .collect();
    let largest = fitting.iter().map(area).max()?;
    let mut left = fitting;
    left.retain(|motive| area(motive) == largest);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss
    )]
    let chosen = (level.roll() * left.len() as f64) as usize;
    left.get(chosen).copied()
}

fn in_front([x, y, z]: [i32; 3], face: u8) -> Option<[i32; 3]> {
    match face {
        2 => Some([x, y, z.checked_sub(1)?]),
        3 => Some([x, y, z.checked_add(1)?]),
        4 => Some([x.checked_sub(1)?, y, z]),
        5 => Some([x.checked_add(1)?, y, z]),
        _ => None,
    }
}
