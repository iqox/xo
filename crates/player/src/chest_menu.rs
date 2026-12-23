use std::collections::BTreeMap;

use xo_protocol::ItemStack;

use crate::level::{Control, PlayerId};
use crate::module::Module;

const SLOTS_PER_ROW: usize = 9;

type Click<M> = Box<dyn FnMut(&mut M, &mut Control<'_, M>, PlayerId) + Send>;
type Action<M> = Box<dyn FnOnce(&mut M, &mut Control<'_, M>, PlayerId) + Send>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rows {
    Three,
    Six,
}

impl Rows {
    #[must_use]
    pub const fn slots(self) -> usize {
        match self {
            Self::Three => 3 * SLOTS_PER_ROW,
            Self::Six => 6 * SLOTS_PER_ROW,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ChestContent {
    pub(crate) title: String,
    pub(crate) rows: Rows,
    pub(crate) items: BTreeMap<usize, ItemStack>,
}

pub struct ChestMenu<M: Module> {
    content: ChestContent,
    clicks: BTreeMap<usize, Click<M>>,
    closed: Option<Action<M>>,
}

impl<M: Module> ChestMenu<M> {
    #[must_use]
    pub fn new(title: impl Into<String>, rows: Rows) -> Self {
        Self {
            content: ChestContent {
                title: title.into(),
                rows,
                items: BTreeMap::new(),
            },
            clicks: BTreeMap::new(),
            closed: None,
        }
    }

    #[must_use]
    pub fn item(
        self,
        slot: usize,
        item: impl Into<Option<ItemStack>>,
        click: impl FnMut(&mut M, &mut Control<'_, M>, PlayerId) + Send + 'static,
    ) -> Self {
        let mut menu = self.decoration(slot, item);
        menu.clicks.insert(slot, Box::new(click));
        menu
    }

    #[must_use]
    pub fn decoration(mut self, slot: usize, item: impl Into<Option<ItemStack>>) -> Self {
        self.clicks.remove(&slot);
        match item.into().filter(|item| item.count > 0) {
            Some(item) if slot < self.content.rows.slots() => {
                self.content.items.insert(slot, item);
            }
            _ => {
                self.content.items.remove(&slot);
            }
        }
        self
    }

    #[must_use]
    pub fn on_close(
        mut self,
        action: impl FnOnce(&mut M, &mut Control<'_, M>, PlayerId) + Send + 'static,
    ) -> Self {
        self.closed = Some(Box::new(action));
        self
    }

    pub(crate) fn into_parts(self) -> (ChestContent, ChestHandler<M>) {
        let handler = ChestHandler {
            menu: 0,
            clicks: self.clicks,
            closed: self.closed,
        };
        (self.content, handler)
    }
}

pub(crate) struct ChestHandler<M: Module> {
    pub(crate) menu: u32,
    pub(crate) clicks: BTreeMap<usize, Click<M>>,
    pub(crate) closed: Option<Action<M>>,
}
