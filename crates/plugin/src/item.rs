use xo_contract::ItemData;

const NAMESPACE: &str = "minecraft:";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Item(pub(crate) ItemData);

impl Item {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self(ItemData {
            name: name.into(),
            count: 1,
            display_name: None,
            unbreakable: false,
            enchantments: Vec::new(),
        })
    }

    #[must_use]
    pub fn count(mut self, count: u16) -> Self {
        self.0.count = count;
        self
    }

    #[must_use]
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.0.display_name = Some(name.into());
        self
    }

    #[must_use]
    pub fn unbreakable(mut self) -> Self {
        self.0.unbreakable = true;
        self
    }

    #[must_use]
    pub fn enchant(mut self, name: impl Into<String>, level: u8) -> Self {
        self.0.enchantments.push((name.into(), level));
        self
    }

    #[must_use]
    pub fn name(&self) -> &str {
        let name = &self.0.name;
        name.strip_prefix(NAMESPACE).unwrap_or(name)
    }

    #[must_use]
    pub fn is(&self, name: &str) -> bool {
        self.name() == name.strip_prefix(NAMESPACE).unwrap_or(name)
    }
}

impl From<&str> for Item {
    fn from(name: &str) -> Self {
        Self::new(name)
    }
}

impl From<String> for Item {
    fn from(name: String) -> Self {
        Self::new(name)
    }
}

impl From<&String> for Item {
    fn from(name: &String) -> Self {
        Self::new(name)
    }
}

pub trait SlotItem {
    fn into_slot(self) -> Option<ItemData>;
}

impl SlotItem for Item {
    fn into_slot(self) -> Option<ItemData> {
        Some(self.0)
    }
}

impl SlotItem for &str {
    fn into_slot(self) -> Option<ItemData> {
        Some(Item::new(self).0)
    }
}

impl SlotItem for String {
    fn into_slot(self) -> Option<ItemData> {
        Some(Item::new(self).0)
    }
}

impl SlotItem for &String {
    fn into_slot(self) -> Option<ItemData> {
        Some(Item::new(self).0)
    }
}

impl SlotItem for Option<Item> {
    fn into_slot(self) -> Option<ItemData> {
        self.map(|item| item.0)
    }
}
