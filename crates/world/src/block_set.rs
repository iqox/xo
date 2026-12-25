use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BlockSet(BTreeSet<u32>);

impl BlockSet {
    #[must_use]
    pub fn contains(&self, block: u32) -> bool {
        self.0.contains(&block)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl FromIterator<u32> for BlockSet {
    fn from_iter<I: IntoIterator<Item = u32>>(blocks: I) -> Self {
        Self(blocks.into_iter().collect())
    }
}
