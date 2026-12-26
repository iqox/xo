use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BlockSet(Arc<BTreeSet<u32>>);

impl BlockSet {
    #[must_use]
    pub fn contains(&self, block: u32) -> bool {
        self.0.contains(&block)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl FromIterator<u32> for BlockSet {
    fn from_iter<I: IntoIterator<Item = u32>>(blocks: I) -> Self {
        Self(Arc::new(blocks.into_iter().collect()))
    }
}
