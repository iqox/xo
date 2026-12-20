use std::collections::BTreeMap;

use xo_binary::Reader;
use xo_nbt::{NbtEncoding, NbtError, NbtTag};
use xo_protocol::BlockPalette;

use crate::disk::BLOCK_STATE_VERSION;

type States = BTreeMap<String, NbtTag>;

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum UpgradeError {
    #[error(transparent)]
    Nbt(#[from] NbtError),
    #[error("missing or mistyped field `{0}`")]
    InvalidField(&'static str),
}

#[derive(Clone, Debug, Default)]
pub struct BlockUpgrades {
    steps: Vec<Step>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResolvedBlock {
    pub block: u32,
    pub is_completed: bool,
}

#[derive(Clone, Debug)]
struct Step {
    version: i32,
    shares_version: bool,
    blocks: BTreeMap<String, BlockRules>,
}

#[derive(Clone, Debug)]
struct BlockRules {
    replaced: Vec<Replacement>,
    name: Option<NewName>,
    added: States,
    removed: Vec<String>,
    renamed: BTreeMap<String, String>,
    values: BTreeMap<String, Vec<(NbtTag, NbtTag)>>,
}

#[derive(Clone, Debug)]
struct Replacement {
    required: States,
    name: NewName,
    states: States,
    copied: Vec<String>,
}

#[derive(Clone, Debug)]
enum NewName {
    Fixed(String),
    Flattened(Flattened),
}

#[derive(Clone, Debug)]
struct Flattened {
    prefix: String,
    property: String,
    suffix: String,
    tag_id: Option<u8>,
    values: BTreeMap<String, String>,
}

impl BlockUpgrades {
    pub fn decode(source: &[u8]) -> Result<Self, UpgradeError> {
        let mut reader = Reader::new(source);
        let mut steps: Vec<Step> = Vec::new();
        while reader.remaining() > 0 {
            let (_, root) = xo_nbt::decode(&mut reader, NbtEncoding::NetworkLittleEndian)?;
            let version = root
                .get("version")
                .and_then(NbtTag::as_i32)
                .ok_or(UpgradeError::InvalidField("version"))?;
            let blocks = entries(&root, "blocks", BlockRules::read)?;
            let shares_version = match steps.last_mut() {
                Some(last) if last.version > version => {
                    return Err(UpgradeError::InvalidField("version"));
                }
                Some(last) if last.version == version => {
                    last.shares_version = true;
                    true
                }
                _ => false,
            };
            steps.push(Step {
                version,
                shares_version,
                blocks,
            });
        }
        Ok(Self { steps })
    }

    pub fn resolve(
        &self,
        blocks: &BlockPalette,
        name: &str,
        states: &States,
        version: i32,
    ) -> Result<ResolvedBlock, String> {
        let found = |block| ResolvedBlock {
            block,
            is_completed: false,
        };
        if version >= BLOCK_STATE_VERSION
            && let Some(block) = blocks.hash(name, states)
        {
            return Ok(found(block));
        }
        let (name, states) = self.apply(name, states, version);
        if let Some(block) = blocks.hash(&name, &states) {
            return Ok(found(block));
        }
        match complete(blocks, &name, states) {
            Some(block) => Ok(ResolvedBlock {
                block,
                is_completed: true,
            }),
            None => Err(name),
        }
    }

    #[must_use]
    pub fn apply(&self, name: &str, states: &States, version: i32) -> (String, States) {
        let mut name = name.to_owned();
        let mut states = states.clone();
        for step in &self.steps {
            let is_newer = step.version > version;
            if (is_newer || (step.shares_version && step.version == version))
                && let Some(rules) = step.blocks.get(&name)
            {
                rules.apply(&mut name, &mut states);
            }
        }
        (name, states)
    }
}

fn complete(blocks: &BlockPalette, name: &str, states: States) -> Option<u32> {
    let default = blocks.state(blocks.default_state(name)?)?;
    let mut completed = default.states.clone();
    completed.extend(states);
    blocks.hash(name, &completed)
}

impl BlockRules {
    fn read(tag: &NbtTag) -> Result<Self, UpgradeError> {
        let replaced = match tag.get("states") {
            Some(_) => list(tag, "states")?
                .iter()
                .map(Replacement::read)
                .collect::<Result<_, UpgradeError>>()?,
            None => Vec::new(),
        };
        let name = match NewName::read(tag) {
            Err(UpgradeError::InvalidField("renamed")) => None,
            name => Some(name?),
        };
        let values = entries(tag, "values", |pairs| {
            pairs
                .as_list()
                .ok_or(UpgradeError::InvalidField("values"))?
                .iter()
                .map(|pair| {
                    let side = |field| pair.get(field).cloned();
                    side("old")
                        .zip(side("new"))
                        .ok_or(UpgradeError::InvalidField("values"))
                })
                .collect()
        })?;
        Ok(Self {
            replaced,
            name,
            added: entries(tag, "added", |value| Ok(value.clone()))?,
            removed: texts(tag, "removed")?,
            renamed: entries(tag, "properties", |value| owned(value, "properties"))?,
            values,
        })
    }

    fn apply(&self, name: &mut String, states: &mut States) {
        if let Some(replacement) = self.replaced.iter().find(|rule| rule.matches(states)) {
            replacement.apply(name, states);
            return;
        }
        match &self.name {
            Some(NewName::Fixed(new)) => new.clone_into(name),
            Some(NewName::Flattened(rule)) => {
                if let Some(new) = rule.name(states) {
                    *name = new;
                    states.remove(&rule.property);
                }
            }
            None => {}
        }
        for (property, value) in &self.added {
            states
                .entry(property.clone())
                .or_insert_with(|| value.clone());
        }
        for property in &self.removed {
            states.remove(property);
        }
        for (property, pairs) in &self.values {
            if let Some(value) = states.get_mut(property)
                && let Some((_, new)) = pairs.iter().find(|(old, _)| old == value)
            {
                *value = new.clone();
            }
        }
        for (old, new) in &self.renamed {
            if let Some(value) = states.remove(old) {
                states.insert(new.clone(), value);
            }
        }
    }
}

impl Replacement {
    fn read(tag: &NbtTag) -> Result<Self, UpgradeError> {
        Ok(Self {
            required: entries(tag, "old", |value| Ok(value.clone()))?,
            name: NewName::read(tag)?,
            states: entries(tag, "new", |value| Ok(value.clone()))?,
            copied: texts(tag, "copied")?,
        })
    }

    fn matches(&self, states: &States) -> bool {
        self.required
            .iter()
            .all(|(property, value)| states.get(property) == Some(value))
    }

    fn apply(&self, name: &mut String, states: &mut States) {
        match &self.name {
            NewName::Fixed(new) => new.clone_into(name),
            NewName::Flattened(rule) => {
                if let Some(new) = rule.name(states) {
                    *name = new;
                }
            }
        }
        let copied = self
            .copied
            .iter()
            .filter_map(|property| Some((property.clone(), states.get(property)?.clone())));
        let mut replaced = self.states.clone();
        replaced.extend(copied);
        *states = replaced;
    }
}

impl NewName {
    fn read(tag: &NbtTag) -> Result<Self, UpgradeError> {
        if let Some(rule) = tag.get("flattened") {
            return Ok(Self::Flattened(Flattened::read(rule)?));
        }
        text(tag, "renamed").map(Self::Fixed)
    }
}

impl Flattened {
    fn read(tag: &NbtTag) -> Result<Self, UpgradeError> {
        let tag_id = match tag.get("type").map(NbtTag::as_str) {
            None => None,
            Some(Some("byte")) => Some(NbtTag::Byte(0).tag_id()),
            Some(Some("int")) => Some(NbtTag::Int(0).tag_id()),
            Some(Some("string")) => Some(NbtTag::String(String::new()).tag_id()),
            Some(_) => return Err(UpgradeError::InvalidField("type")),
        };
        Ok(Self {
            prefix: text(tag, "prefix")?,
            property: text(tag, "property")?,
            suffix: text(tag, "suffix")?,
            tag_id,
            values: entries(tag, "values", |value| owned(value, "values"))?,
        })
    }

    fn name(&self, states: &States) -> Option<String> {
        let value = states.get(&self.property)?;
        if self.tag_id.is_some_and(|tag_id| tag_id != value.tag_id()) {
            return None;
        }
        let value = match value {
            NbtTag::Byte(value) => value.to_string(),
            NbtTag::Int(value) => value.to_string(),
            NbtTag::String(value) => value.clone(),
            _ => return None,
        };
        let value = self.values.get(&value).unwrap_or(&value);
        Some(format!("{}{value}{}", self.prefix, self.suffix))
    }
}

fn entries<T>(
    tag: &NbtTag,
    field: &'static str,
    read: impl Fn(&NbtTag) -> Result<T, UpgradeError>,
) -> Result<BTreeMap<String, T>, UpgradeError> {
    let Some(tag) = tag.get(field) else {
        return Ok(BTreeMap::new());
    };
    tag.as_compound()
        .ok_or(UpgradeError::InvalidField(field))?
        .iter()
        .map(|(key, value)| Ok((key.clone(), read(value)?)))
        .collect()
}

fn texts(tag: &NbtTag, field: &'static str) -> Result<Vec<String>, UpgradeError> {
    if tag.get(field).is_none() {
        return Ok(Vec::new());
    }
    list(tag, field)?
        .iter()
        .map(|value| owned(value, field))
        .collect()
}

fn list<'a>(tag: &'a NbtTag, field: &'static str) -> Result<&'a [NbtTag], UpgradeError> {
    tag.get(field)
        .and_then(NbtTag::as_list)
        .ok_or(UpgradeError::InvalidField(field))
}

fn text(tag: &NbtTag, field: &'static str) -> Result<String, UpgradeError> {
    owned(
        tag.get(field).ok_or(UpgradeError::InvalidField(field))?,
        field,
    )
}

fn owned(tag: &NbtTag, field: &'static str) -> Result<String, UpgradeError> {
    tag.as_str()
        .map(str::to_owned)
        .ok_or(UpgradeError::InvalidField(field))
}
