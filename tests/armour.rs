use xo_protocol::Armour;
use xo_vanilla::{ARMOUR, VanillaError, armour_table, load};

#[test]
fn every_wearable_armour_has_its_numbers() {
    let catalog = match load() {
        Ok(catalog) => catalog,
        Err(err) => unreachable!("{err}"),
    };
    let piece = |name: &str| {
        let name = format!("minecraft:{name}");
        let item = catalog.items.iter().find(|item| item.name == name)?;
        catalog.armour.piece(item.runtime_id.into()).copied()
    };
    for (name, defence, durability, knockback_resistance) in [
        ("leather_helmet", 1, 55, 0),
        ("copper_chestplate", 4, 176, 0),
        ("iron_leggings", 5, 225, 0),
        ("diamond_boots", 3, 429, 0),
        ("netherite_chestplate", 8, 592, 10),
        ("turtle_helmet", 2, 275, 0),
    ] {
        let expected = Armour {
            defence,
            durability,
            knockback_resistance,
        };
        assert_eq!(piece(name), Some(expected), "{name}");
    }
    assert_eq!(piece("elytra"), None);
    assert_eq!(ARMOUR.lines().count(), 29);
}

#[test]
fn a_wrong_armour_table_is_refused() {
    let catalog = match load() {
        Ok(catalog) => catalog,
        Err(err) => unreachable!("{err}"),
    };
    let read = |table: &str| armour_table(&catalog.items, table).err();
    let range = || Some(VanillaError::OutOfRange("armour"));
    let missing = || Some(VanillaError::MissingField("armour"));
    for (table, error) in [
        ("minecraft:iron_boots 2 195", missing()),
        ("minecraft:iron_boots 2 195 0 0", missing()),
        ("minecraft:iron_boots 21 195 0", range()),
        ("minecraft:iron_boots 2 0 0", range()),
        ("minecraft:iron_boots 2 195 26", range()),
        ("minecraft:iron_boots -2 195 0", range()),
        (
            "minecraft:tin_boots 2 195 0",
            Some(VanillaError::UnknownItem("minecraft:tin_boots".to_owned())),
        ),
        (
            "minecraft:iron_boots 2 195 0\nminecraft:iron_boots 2 195 0",
            Some(VanillaError::DuplicateItem(
                "minecraft:iron_boots".to_owned(),
            )),
        ),
    ] {
        assert_eq!(read(table), error, "{table}");
    }
}
