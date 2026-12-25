use std::collections::BTreeMap;
use std::sync::Arc;

use xo_nbt::NbtTag;
use xo_protocol::{Enchantment, ItemStack};

fn item() -> ItemStack {
    ItemStack {
        network_id: 5,
        count: 1,
        ..ItemStack::empty()
    }
}

fn field<'a>(item: &'a ItemStack, path: &[&str]) -> Option<&'a NbtTag> {
    path.iter()
        .try_fold(item.nbt.as_deref()?, |tag, name| tag.get(name))
}

fn levels(item: &ItemStack) -> Vec<(Option<i16>, Option<i16>)> {
    let enchantments = field(item, &["ench"]).and_then(NbtTag::as_list);
    let number = |tag: &NbtTag, name| tag.get(name).and_then(NbtTag::as_i16);
    enchantments
        .into_iter()
        .flatten()
        .map(|tag| (number(tag, "id"), number(tag, "lvl")))
        .collect()
}

#[test]
fn names_and_lore_share_a_section() {
    let named = item().named("Excalibur").lore(["Very old", "Very sharp"]);
    assert_eq!(named.custom_name(), Some("Excalibur"));
    let lines = ["Very old", "Very sharp"].map(|line| NbtTag::String(line.to_owned()));
    assert_eq!(
        field(&named, &["display", "Lore"]),
        Some(&NbtTag::List(lines.into()))
    );
    assert_eq!(named.clone().named("Other").custom_name(), Some("Other"));
    assert_eq!(item().custom_name(), None);
}

#[test]
fn an_enchantment_replaces_its_previous_level() {
    let sword = item()
        .enchanted(Enchantment::Sharpness, 1)
        .enchanted(Enchantment::Unbreaking, 3)
        .enchanted(Enchantment::Sharpness, 5);
    assert_eq!(levels(&sword), [(Some(17), Some(3)), (Some(9), Some(5))]);
}

#[test]
fn tags_tell_items_apart() {
    let kit = item().tagged("kit", "archer").tagged("level", "2");
    assert_eq!(kit.tag("kit"), Some("archer"));
    assert_eq!(kit.tag("level"), Some("2"));
    assert_eq!(kit.tag("owner"), None);
    assert_eq!(item().tag("kit"), None);
    assert_ne!(kit, item());
}

#[test]
fn an_unbreakable_item_keeps_its_other_data() {
    let tool = item().named("Drill").unbreakable();
    assert_eq!(tool.custom_name(), Some("Drill"));
    assert_eq!(field(&tool, &["Unbreakable"]), Some(&NbtTag::Byte(1)));
}

fn with_enchantments(list: NbtTag) -> ItemStack {
    let fields = BTreeMap::from([("ench".to_owned(), list)]);
    ItemStack {
        nbt: Some(Arc::new(NbtTag::Compound(fields))),
        ..item()
    }
}

fn entry(id: NbtTag, level: NbtTag) -> NbtTag {
    let fields = [("id", id), ("lvl", level)];
    NbtTag::Compound(fields.map(|(name, tag)| (name.to_owned(), tag)).into())
}

#[test]
fn an_item_tells_the_level_of_an_enchantment() {
    let sword = item()
        .enchanted(Enchantment::Sharpness, 5)
        .enchanted(Enchantment::Unbreaking, 255);
    assert_eq!(sword.enchantment_level(Enchantment::Sharpness), 5);
    assert_eq!(sword.enchantment_level(Enchantment::Unbreaking), 255);
    assert_eq!(sword.enchantment_level(Enchantment::Smite), 0);
    assert_eq!(item().enchantment_level(Enchantment::Sharpness), 0);
}

#[test]
fn strange_enchantments_count_as_none() {
    let level = |list| with_enchantments(list).enchantment_level(Enchantment::Sharpness);
    let id = || NbtTag::Short(Enchantment::Sharpness.id());
    for strange in [
        NbtTag::Int(9),
        NbtTag::List(Vec::new()),
        NbtTag::List(vec![id()]),
        NbtTag::List(vec![entry(id(), NbtTag::Short(-1))]),
        NbtTag::List(vec![entry(id(), NbtTag::Short(256))]),
        NbtTag::List(vec![entry(id(), NbtTag::String("5".to_owned()))]),
        NbtTag::List(vec![entry(NbtTag::Int(9), NbtTag::Short(5))]),
    ] {
        assert_eq!(level(strange.clone()), 0, "{strange:?}");
    }
    let twice = NbtTag::List(vec![
        entry(id(), NbtTag::Short(2)),
        entry(id(), NbtTag::Short(4)),
        entry(id(), NbtTag::Short(3)),
    ]);
    assert_eq!(level(twice), 4);
}
