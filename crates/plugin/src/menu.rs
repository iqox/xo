use std::cell::RefCell;
use std::collections::BTreeMap;

use xo_contract::{MenuButton, MenuData, Order, PlayerNumber};

use crate::player::Player;
use crate::state::with_state;
use crate::wire::order;

type Work = Box<dyn FnOnce(Player)>;

pub trait Action<Kind>: 'static {
    fn run(self, player: Player);
}

impl<F: FnOnce(Player) + 'static> Action<()> for F {
    fn run(self, player: Player) {
        self(player);
    }
}

impl<S: Default + 'static, F: FnOnce(Player, &mut S) + 'static> Action<(S,)> for F {
    fn run(self, player: Player) {
        with_state(|state: &mut S| self(player, state));
    }
}

struct OpenMenu {
    id: u32,
    buttons: Vec<Work>,
}

#[derive(Default)]
struct Menus {
    last: u32,
    open: BTreeMap<PlayerNumber, OpenMenu>,
}

thread_local! {
    static MENUS: RefCell<Menus> = RefCell::default();
}

pub struct Menu {
    title: String,
    text: String,
    buttons: Vec<(MenuButton, Work)>,
}

impl Menu {
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            text: String::new(),
            buttons: Vec::new(),
        }
    }

    #[must_use]
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    #[must_use]
    pub fn button<Kind>(mut self, text: impl Into<String>, action: impl Action<Kind>) -> Self {
        let button = MenuButton {
            text: text.into(),
            image: None,
        };
        self.buttons
            .push((button, Box::new(move |player| action.run(player))));
        self
    }

    #[must_use]
    pub fn button_with_image<Kind>(
        mut self,
        text: impl Into<String>,
        image: impl Into<String>,
        action: impl Action<Kind>,
    ) -> Self {
        let button = MenuButton {
            text: text.into(),
            image: Some(image.into()),
        };
        self.buttons
            .push((button, Box::new(move |player| action.run(player))));
        self
    }
}

pub(crate) fn show(player: Player, menu: Menu) {
    let (buttons, works): (Vec<MenuButton>, Vec<Work>) = menu.buttons.into_iter().unzip();
    let id = MENUS.with_borrow_mut(|menus| {
        menus.last = menus.last.wrapping_add(1);
        let id = menus.last;
        menus.open.insert(player.0, OpenMenu { id, buttons: works });
        id
    });
    order(Order::Menu(
        player.0,
        MenuData {
            menu: id,
            title: menu.title,
            text: menu.text,
            buttons,
        },
    ));
}

pub(crate) fn answer(menu: u32, player: PlayerNumber, button: Option<u32>) {
    let work = MENUS.with_borrow_mut(|menus| {
        let matches = menus.open.get(&player).is_some_and(|open| open.id == menu);
        if !matches {
            return None;
        }
        let open = menus.open.remove(&player)?;
        let index = usize::try_from(button?).ok()?;
        open.buttons.into_iter().nth(index)
    });
    if let Some(work) = work {
        work(Player(player));
    }
}

pub(crate) fn forget(player: PlayerNumber) {
    MENUS.with_borrow_mut(|menus| {
        menus.open.remove(&player);
    });
}
