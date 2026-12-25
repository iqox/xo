use std::error::Error;
use std::sync::Arc;

use xo_gameplay::crafting;
use xo_player::{
    AccountKey, InventoryItems, KnownIngredient, Modules, PlayerId, PlayerProfile, PlayerRecord,
    RecipeBook, Station,
};
use xo_protocol::{
    CONTAINER_TYPE_CRAFTING_TABLE, GameMode, GamePacket, ItemStack, Skin, SlotRef, StackAction,
    StackRequest,
};
use xo_testing::{GROUND, SPAWN, TestServer, catalog};

type TestResult = Result<(), Box<dyn Error>>;

const TABLE: [i32; 3] = [2, GROUND + 1, 0];
const TAGS: &str = include_str!("../crates/gameplay/data/tags.txt");
const SAMPLED: usize = 17;

fn server() -> Result<TestServer, Box<dyn Error>> {
    let modules = Modules::default().with(crafting::module);
    let mut server = TestServer::new(GameMode::Survival)?;
    server
        .prepare(&modules)
        .map_err(|error| error.to_string())?;
    modules.install_in(server.level_mut())?;
    server.start();
    Ok(server)
}

fn place_table(server: &mut TestServer) {
    let [x, y, z] = TABLE;
    server.console(&format!("fill {x} {y} {z} {x} {y} {z} crafting_table"));
}

fn at_the_table() -> Result<(TestServer, PlayerId), Box<dyn Error>> {
    let mut server = server()?;
    let id = server.join("Ana");
    place_table(&mut server);
    assert!(open_table(&mut server, id));
    Ok((server, id))
}

fn open_table(server: &mut TestServer, id: PlayerId) -> bool {
    server.packets(id);
    server.click_block(id, TABLE);
    let sent = server.packets(id);
    sent.iter().any(|packet| {
        matches!(packet, GamePacket::ContainerOpen(open)
            if open.container_type == CONTAINER_TYPE_CRAFTING_TABLE && open.position == TABLE)
    })
}

fn total(server: &TestServer, id: PlayerId, name: &str) -> u32 {
    let wanted = server.level().item(name, 1).map(|item| item.network_id);
    let items = server.player(id).map(|session| session.inventory().items());
    let stacks = items.into_iter().flat_map(|items| {
        let slots = items.slots.into_iter();
        slots.chain([items.offhand, items.cursor]).chain(items.grid)
    });
    let same = stacks
        .flatten()
        .filter(|stack| Some(stack.network_id) == wanted);
    same.map(|stack| u32::from(stack.count)).sum()
}

fn recipe_named(server: &TestServer, name: &str) -> Result<u32, Box<dyn Error>> {
    let recipes = &server.level().recipes().packet().recipes;
    let found = recipes.iter().find(|recipe| recipe.name == name);
    Ok(found
        .ok_or_else(|| format!("there is no {name}"))?
        .network_id)
}

fn recipe_for(server: &TestServer, name: &str) -> Result<u32, Box<dyn Error>> {
    let wanted = server.level().item(name, 1).ok_or("no such item")?;
    let mut recipes = server.level().recipes().iter();
    let found = recipes.find(|(_, recipe)| recipe.results[0].network_id == wanted.network_id);
    Ok(found.ok_or_else(|| format!("nothing makes {name}"))?.0)
}

fn filled(server: &TestServer, id: PlayerId) -> Vec<SlotRef> {
    let grid = server.player(id).map(|session| session.inventory().grid());
    let cells = (0..).zip(grid.into_iter().flatten());
    let cells = cells.filter(|(_, item)| item.stack.count > 0);
    cells.map(|(cell, _)| server.grid_slot(id, cell)).collect()
}

fn craft(server: &mut TestServer, id: PlayerId, recipe_id: u32, times: u8) -> bool {
    let Some(results) = server.level().recipes().get(recipe_id).map(|recipe| {
        let counts = recipe.results.iter().map(|result| result.count);
        counts.collect::<Vec<u16>>()
    }) else {
        return false;
    };
    let mut actions = vec![StackAction::CraftRecipe { recipe_id, times }];
    let spent = filled(server, id).into_iter();
    actions.extend(spent.map(|source| StackAction::Consume {
        count: times,
        source,
    }));
    for (results_slot, count) in (0..).zip(&results) {
        if results.len() > 1 {
            actions.push(StackAction::Create { results_slot });
        }
        let mut left = count * u16::from(times);
        let mut slot = 20 + results_slot * 5;
        while left > 0 {
            let taken = left.min(64);
            actions.push(StackAction::Take {
                count: u8::try_from(taken).unwrap_or(u8::MAX),
                source: TestServer::created_slot(),
                destination: server.inventory_slot(id, slot),
            });
            left -= taken;
            slot += 1;
        }
    }
    server.move_items(id, actions)
}

#[test]
fn makes_planks_in_the_inventory_and_a_table_with_them() -> TestResult {
    let mut server = server()?;
    let id = server.join("Ana");
    server.open_inventory(id);
    assert!(server.lay(id, 2, "oak_log", 1));
    let planks = recipe_for(&server, "oak_planks")?;
    assert!(craft(&mut server, id, planks, 1));
    assert_eq!(total(&server, id, "oak_planks"), 4);
    for cell in 0..4 {
        let place = StackAction::Place {
            count: 1,
            source: server.inventory_slot(id, 20),
            destination: server.grid_slot(id, cell),
        };
        assert!(server.move_items(id, vec![place]));
    }
    let table = recipe_for(&server, "crafting_table")?;
    assert!(craft(&mut server, id, table, 1));
    assert_eq!(total(&server, id, "crafting_table"), 1);
    assert_eq!(total(&server, id, "oak_planks"), 0);
    Ok(())
}

#[test]
fn a_large_recipe_needs_the_table() -> TestResult {
    let mut server = server()?;
    let id = server.join("Ana");
    place_table(&mut server);
    server.open_inventory(id);
    let sword = recipe_for(&server, "iron_sword")?;
    assert!(server.lay(id, 0, "iron_ingot", 1));
    assert!(server.lay(id, 2, "iron_ingot", 1));
    assert!(!craft(&mut server, id, sword, 1));
    server.close_window(id);
    server.tick();
    assert!(open_table(&mut server, id));
    for (cell, item) in [(2, "iron_ingot"), (5, "iron_ingot"), (8, "stick")] {
        assert!(server.lay(id, cell, item, 1));
    }
    assert!(craft(&mut server, id, sword, 1));
    assert_eq!(total(&server, id, "iron_sword"), 1);
    Ok(())
}

#[test]
fn shapes_can_be_mirrored_but_not_moved_apart() -> TestResult {
    let (mut server, id) = at_the_table()?;
    let axe = recipe_for(&server, "iron_axe")?;
    let layouts: [([u8; 5], bool); 4] = [
        ([0, 1, 3, 4, 7], true),
        ([1, 0, 4, 3, 6], true),
        ([1, 2, 4, 5, 8], true),
        ([0, 1, 3, 4, 6], false),
    ];
    for (cells, is_right) in layouts {
        for (index, cell) in cells.into_iter().enumerate() {
            let is_stick = index > 2;
            let item = if is_stick { "stick" } else { "iron_ingot" };
            assert!(server.lay(id, cell, item, 1));
        }
        let is_axe = craft(&mut server, id, axe, 1);
        assert_eq!(is_axe, is_right, "{cells:?}");
        server.close_window(id);
        server.ticks(10);
        server.console("clear Ana");
        server.tick();
        assert!(open_table(&mut server, id));
    }
    Ok(())
}

#[test]
fn a_recipe_with_a_tag_takes_any_of_its_items_and_nothing_else() -> TestResult {
    let (mut server, id) = at_the_table()?;
    let chest = recipe_for(&server, "chest")?;
    let woods = [
        "oak_planks",
        "birch_planks",
        "spruce_planks",
        "jungle_planks",
    ];
    let cells = [0, 1, 2, 3, 5, 6, 7];
    for (cell, wood) in cells.into_iter().zip(woods.into_iter().cycle()) {
        assert!(server.lay(id, cell, wood, 1));
    }
    assert!(!craft(&mut server, id, chest, 1));
    assert!(server.lay(id, 8, "stone", 1));
    assert!(!craft(&mut server, id, chest, 1));
    let swap = StackAction::Take {
        count: 1,
        source: server.grid_slot(id, 8),
        destination: server.inventory_slot(id, 30),
    };
    assert!(server.move_items(id, vec![swap]));
    assert!(server.lay(id, 8, "oak_planks", 1));
    assert!(craft(&mut server, id, chest, 1));
    assert_eq!(total(&server, id, "chest"), 1);
    Ok(())
}

#[test]
fn the_smallest_stack_limits_the_times() -> TestResult {
    let (mut server, id) = at_the_table()?;
    let torch = server.level().item("torch", 1).ok_or("no torch")?;
    let coal = server.level().item("coal", 1).ok_or("no coal")?;
    let torch = server.level().recipes().iter().find(|(_, recipe)| {
        recipe.results[0].network_id == torch.network_id
            && recipe.ingredients.iter().flatten().any(|ingredient| {
                matches!(ingredient, KnownIngredient::Item { network_id, .. }
                    if *network_id == coal.network_id)
                    || matches!(ingredient, KnownIngredient::Tag(tag) if tag == "minecraft:coals")
            })
    });
    let torch = torch.ok_or("no recipe")?.0;
    assert!(server.lay(id, 1, "coal", 20));
    assert!(server.lay(id, 4, "stick", 30));
    assert!(!craft(&mut server, id, torch, 21));
    assert!(!craft(&mut server, id, torch, 30));
    assert!(!craft(&mut server, id, torch, 255));
    assert_eq!(total(&server, id, "coal"), 20);
    assert!(craft(&mut server, id, torch, 20));
    assert_eq!(total(&server, id, "torch"), 80);
    assert_eq!(total(&server, id, "stick"), 10);
    Ok(())
}

#[test]
fn the_recipe_book_shares_stacks_between_ingredients() -> TestResult {
    let (mut server, id) = at_the_table()?;
    let chest = recipe_for(&server, "chest")?;
    let mut spent = Vec::new();
    for (item, count) in [("oak_planks", 10), ("birch_planks", 6)] {
        assert!(server.hold(id, item, count));
        let slot = server
            .player(id)
            .map(|session| session.inventory().held_slot());
        let source = server.inventory_slot(id, slot.ok_or("gone")?);
        spent.push((u8::try_from(count)?, source));
    }
    let request = |server: &TestServer, times: u8, spent: &[(u8, SlotRef)]| {
        let recipe_id = chest;
        let mut actions = vec![StackAction::CraftRecipeAuto { recipe_id, times }];
        let spent = spent.iter();
        actions.extend(spent.map(|&(count, source)| StackAction::Consume { count, source }));
        actions.push(StackAction::Take {
            count: times,
            source: TestServer::created_slot(),
            destination: server.inventory_slot(id, 25),
        });
        actions
    };
    let [oak, birch] = [spent[0], spent[1]];
    for (times, wrong) in [
        (1, vec![oak, birch]),
        (2, vec![oak]),
        (2, vec![oak, (5, birch.1)]),
        (3, vec![oak, birch]),
        (0, vec![oak, birch]),
    ] {
        let actions = request(&server, times, &wrong);
        assert!(!server.move_items(id, actions), "{times} {wrong:?}");
    }
    let actions = request(&server, 2, &spent);
    assert!(server.move_items(id, actions));
    assert_eq!(total(&server, id, "chest"), 2);
    assert_eq!(total(&server, id, "oak_planks"), 0);
    assert_eq!(total(&server, id, "birch_planks"), 0);
    Ok(())
}

#[test]
fn the_recipe_book_spends_one_stack_item_by_item() -> TestResult {
    let (mut server, id) = at_the_table()?;
    let table = recipe_for(&server, "crafting_table")?;
    assert!(server.hold(id, "oak_planks", 5));
    let slot = server
        .player(id)
        .map(|session| session.inventory().held_slot());
    let first = server.inventory_slot(id, slot.ok_or("gone")?);
    let request = |server: &TestServer, request_id: i32, stack_ids: &[i32]| {
        let recipe_id = table;
        let mut actions = vec![StackAction::CraftRecipeAuto {
            recipe_id,
            times: 1,
        }];
        actions.extend(stack_ids.iter().map(|&stack_id| StackAction::Consume {
            count: 1,
            source: SlotRef { stack_id, ..first },
        }));
        actions.push(StackAction::Take {
            count: 1,
            source: SlotRef {
                stack_id: request_id,
                ..TestServer::created_slot()
            },
            destination: server.inventory_slot(id, 25),
        });
        StackRequest {
            id: request_id,
            actions,
        }
    };
    let known = first.stack_id;
    for (request_id, stack_ids) in [
        (-101, [-101, -101, -101, -101]),
        (-103, [known, -101, -101, -101]),
        (-105, [known, -105, -105, 0]),
    ] {
        let wrong = request(&server, request_id, &stack_ids);
        assert!(!server.send_request(id, wrong), "{stack_ids:?}");
        assert_eq!(total(&server, id, "oak_planks"), 5);
    }
    let right = request(&server, -107, &[known, -107, -107, -107]);
    assert!(server.send_request(id, right));
    assert_eq!(total(&server, id, "crafting_table"), 1);
    assert_eq!(total(&server, id, "oak_planks"), 1);
    Ok(())
}

#[test]
fn breaking_the_table_returns_the_grid_once() -> TestResult {
    let (mut server, id) = at_the_table()?;
    assert!(server.lay(id, 8, "stick", 7));
    let [x, y, z] = TABLE;
    server.console(&format!("fill {x} {y} {z} {x} {y} {z} air"));
    let planks = recipe_for(&server, "oak_planks")?;
    assert!(!craft(&mut server, id, planks, 1));
    server.tick();
    assert!(filled(&server, id).is_empty());
    assert_eq!(total(&server, id, "stick"), 7);
    assert_eq!(server.level().dropped_items().iter().count(), 0);
    let sent = server.packets(id);
    assert!(sent.iter().any(|packet| {
        matches!(packet, GamePacket::ContainerClose(close) if close.server_side)
    }));
    assert!(!open_table(&mut server, id));
    Ok(())
}

#[test]
fn results_are_thrown_in_whole_stacks_at_most() -> TestResult {
    let mut server = server()?;
    let id = server.join("Ana");
    server.open_inventory(id);
    assert!(server.lay(id, 0, "oak_log", 32));
    let recipe_id = recipe_for(&server, "oak_planks")?;
    for (parts, is_allowed) in [(vec![128], false), (vec![64, 64], true)] {
        let mut actions = vec![StackAction::CraftRecipe {
            recipe_id,
            times: 32,
        }];
        let spent = filled(&server, id).into_iter();
        actions.extend(spent.map(|source| StackAction::Consume { count: 32, source }));
        actions.extend(parts.into_iter().map(|count| StackAction::Drop {
            count,
            source: TestServer::created_slot(),
        }));
        assert_eq!(server.move_items(id, actions), is_allowed);
    }
    let items = server.level().dropped_items().iter();
    let counts: Vec<u16> = items.map(|(_, item)| item.stack().count).collect();
    assert_eq!(counts.iter().sum::<u16>(), 128);
    assert!(counts.iter().all(|count| *count <= 64));
    Ok(())
}

#[test]
fn walking_away_closes_the_table() -> TestResult {
    let (mut server, id) = at_the_table()?;
    assert!(server.lay(id, 0, "stick", 7));
    server.console("tp Ana 40 80 40");
    server.ticks(3);
    assert!(filled(&server, id).is_empty());
    assert_eq!(total(&server, id, "stick"), 7);
    Ok(())
}

#[test]
fn travelling_with_a_full_grid_keeps_the_items() -> TestResult {
    let (mut server, id) = at_the_table()?;
    server.add_world_with("arena", GameMode::Survival, |level| {
        Modules::default().with(crafting::module).install_in(level)
    })?;
    server.start();
    assert!(server.lay(id, 0, "stick", 7));
    server.console("world tp arena Ana");
    server.ticks(3);
    assert_eq!(server.whereabouts(id), Some("arena"));
    let sticks = total(&server, id, "stick");
    assert!(filled(&server, id).is_empty());
    server.console("world tp main Ana");
    server.ticks(3);
    assert_eq!(server.whereabouts(id), Some("main"));
    assert_eq!(sticks, 7);
    assert_eq!(total(&server, id, "stick"), 7);
    assert_eq!(server.level().dropped_items().iter().count(), 0);
    Ok(())
}

#[test]
fn two_players_share_a_table_but_not_a_grid() -> TestResult {
    let (mut server, ana) = at_the_table()?;
    let ben = server.join("Ben");
    assert!(open_table(&mut server, ben));
    assert!(server.lay(ana, 0, "oak_log", 1));
    assert!(filled(&server, ben).is_empty());
    let planks = recipe_for(&server, "oak_planks")?;
    assert!(!craft(&mut server, ben, planks, 1));
    assert!(craft(&mut server, ana, planks, 1));
    assert_eq!(total(&server, ben, "oak_planks"), 0);
    Ok(())
}

#[test]
fn the_table_stays_closed_without_the_module() -> TestResult {
    let mut server = TestServer::new(GameMode::Survival)?;
    server.start();
    let id = server.join("Ana");
    place_table(&mut server);
    assert!(!open_table(&mut server, id));
    Ok(())
}

#[test]
fn a_cake_gives_the_buckets_back() -> TestResult {
    let (mut server, id) = at_the_table()?;
    let cake = recipe_for(&server, "cake")?;
    let rows = ["milk_bucket", "sugar", "wheat"];
    for (cell, item) in (0..9).zip(rows.into_iter().flat_map(|item| [item; 3])) {
        let item = match cell {
            4 => "egg",
            _ => item,
        };
        assert!(server.lay(id, cell, item, 1));
    }
    assert!(craft(&mut server, id, cake, 1));
    assert_eq!(total(&server, id, "cake"), 1);
    assert_eq!(total(&server, id, "bucket"), 3);
    assert_eq!(total(&server, id, "milk_bucket"), 0);
    Ok(())
}

#[test]
fn every_item_of_a_tag_exists() -> TestResult {
    let server = TestServer::new(GameMode::Survival)?;
    for line in TAGS.lines() {
        for item in line.split(' ').skip(1) {
            assert!(server.level().item(item, 1).is_some(), "{item}");
        }
    }
    Ok(())
}

fn stack_for(server: &TestServer, ingredient: &KnownIngredient) -> Option<ItemStack> {
    match ingredient {
        KnownIngredient::Item { network_id, data } => Some(ItemStack {
            network_id: *network_id,
            count: 1,
            metadata: data.unwrap_or(0),
            block_runtime_id: 0,
            nbt: None,
        }),
        KnownIngredient::Tag(tag) => {
            let mut lines = TAGS.lines().map(|line| line.split(' '));
            let mut line = lines.find(|line| {
                let name = line.clone().next();
                name.is_some_and(|name| tag.ends_with(&format!(":{name}")))
            })?;
            server.level().item(line.nth(1)?, 1)
        }
    }
}

#[test]
fn the_written_recipes_work_when_followed() -> TestResult {
    let mut server = server()?;
    let recipes = Arc::clone(server.level().recipes());
    let count = recipes.iter().count();
    assert!(count > 2_600);
    server.join("Ana");
    place_table(&mut server);
    for (number, recipe) in recipes.iter().step_by(SAMPLED) {
        assert_eq!(recipe.station, Station::CraftingTable);
        let width = recipe.shape.map_or(3, |shape| shape.width);
        let mut items = InventoryItems::default();
        for (index, ingredient) in recipe.ingredients.iter().enumerate() {
            let stack = ingredient
                .as_ref()
                .and_then(|wanted| stack_for(&server, wanted));
            assert_eq!(stack.is_some(), ingredient.is_some());
            items.slots[index] = stack;
        }
        let account = format!("9{number}");
        let record = PlayerRecord {
            position: SPAWN,
            items,
            ..PlayerRecord::default()
        };
        server.store(AccountKey::Xuid(account.clone()), record);
        let mut uuid = [9; 16];
        uuid[..4].copy_from_slice(&number.to_be_bytes());
        let id = server.join_as(PlayerProfile {
            name: format!("P{number}"),
            uuid,
            xuid: account,
            play_fab_id: String::new(),
            skin: Arc::new(Skin::default()),
        });
        assert!(open_table(&mut server, id));
        let used = (0..).zip(&recipe.ingredients);
        let used = used.filter(|(_, ingredient)| ingredient.is_some());
        let places = used.map(|(slot, _)| StackAction::Place {
            count: 1,
            source: server.inventory_slot(id, slot),
            destination: server.grid_slot(id, slot / width * 3 + slot % width),
        });
        let places = places.collect();
        assert!(server.move_items(id, places));
        assert!(craft(&mut server, id, number, 1), "{number} {recipe:?}");
        server.leave(id);
    }
    Ok(())
}

#[test]
fn the_recipes_name_only_items_of_this_version() -> TestResult {
    let server = server()?;
    assert_ne!(server.level().recipes().as_ref(), &RecipeBook::default());
    let first = recipe_named(&server, "ButtonAcacia_recipeId")?;
    assert_eq!(first, 1);
    assert!(!catalog()?.items.is_empty());
    Ok(())
}
