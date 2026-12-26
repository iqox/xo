use xo_contract::MenuData;
use xo_player::{Control, Menu, PlayerId};

use crate::check::{Ledger, MAX_SCREEN_TEXT_BYTES, MAX_TEXT_BYTES};
use crate::shelf::Shelf;

const MAX_MENU_BUTTONS: usize = 64;

pub(crate) fn show(
    level: &mut Control<'_, Shelf>,
    ledger: &mut Ledger,
    plugin: &str,
    start: u64,
    player: PlayerId,
    data: MenuData,
) {
    if !is_valid(&data) {
        return;
    }
    if ledger.open_menus.contains_key(&player) {
        level.close_forms(player);
    }
    let menu = data.menu;
    let mut built = Menu::<Shelf>::new(data.title).text(data.text);
    for (index, button) in data.buttons.into_iter().enumerate() {
        let Ok(index) = u32::try_from(index) else {
            return;
        };
        let name = plugin.to_owned();
        let press = move |shelf: &mut Shelf, level: &mut Control<'_, Shelf>, id: PlayerId| {
            shelf.answer_menu(level, &name, start, id, menu, Some(index));
        };
        built = match button.image {
            Some(image) => built.button_with_image(button.text, &image, press),
            None => built.button(button.text, press),
        };
    }
    let name = plugin.to_owned();
    built = built.on_close(move |shelf, level, id| {
        shelf.answer_menu(level, &name, start, id, menu, None);
    });
    if level.show_menu(player, built) {
        ledger.open_menus.insert(player, menu);
    } else {
        ledger.open_menus.remove(&player);
        ledger.note_closed(player, menu);
    }
}

fn is_valid(data: &MenuData) -> bool {
    data.title.len() <= MAX_SCREEN_TEXT_BYTES
        && data.text.len() <= MAX_TEXT_BYTES
        && data.buttons.len() <= MAX_MENU_BUTTONS
        && data.buttons.iter().all(|button| {
            button.text.len() <= MAX_SCREEN_TEXT_BYTES
                && button
                    .image
                    .as_ref()
                    .is_none_or(|image| image.len() <= MAX_SCREEN_TEXT_BYTES)
        })
}
