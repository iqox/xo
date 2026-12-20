use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ItemRenames {
    pub renamed: BTreeMap<String, String>,
    pub split: BTreeMap<(String, i32), String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ItemUpgrades {
    versions: Vec<ItemRenames>,
}

impl ItemUpgrades {
    #[must_use]
    pub fn new(versions: Vec<ItemRenames>) -> Self {
        Self { versions }
    }

    #[must_use]
    pub fn upgrade(&self, name: &str, metadata: i32) -> (String, i32) {
        self.versions
            .iter()
            .fold((name.to_owned(), metadata), |(name, metadata), version| {
                let key = (name, metadata);
                if let Some(split) = version.split.get(&key) {
                    return (split.clone(), 0);
                }
                let (name, metadata) = key;
                let name = version.renamed.get(&name).cloned().unwrap_or(name);
                (name, metadata)
            })
    }
}
