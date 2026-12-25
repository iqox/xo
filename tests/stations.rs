use std::error::Error;
use std::sync::Arc;

use xo_player::{
    AccountKey, Control, Craft, Crafted, GRID_SLOTS, Ingredient, KnownRecipe, Module, Modules,
    PlayerId, PlayerProfile, PlayerRecord, PlayerView, Product, Recipe, RecipeBook, Setup,
    SetupError, Station,
};
use xo_protocol::{GameMode, GamePacket, ItemStack, Skin, SlotRef, StackAction, StackRequest};
use xo_testing::{TestServer, catalog};

type TestResult = Result<(), Box<dyn Error>>;

const PLANKS: u32 = 1;
const CAKE: u32 = 2;
const WIDE: u32 = 3;
const PANIC: u32 = 4;
const GREEDY: u32 = 5;
const GLASS: u32 = 6;
const LOG: &str = "minecraft:oak_log";
const PLANK: &str = "minecraft:oak_planks";
const BUCKET: &str = "minecraft:bucket";

#[derive(Default)]
struct Workshop {
    recipes: Vec<KnownRecipe>,
}

fn item(name: &str) -> Ingredient {
    Ingredient::Item {
        name: name.to_owned(),
        data: None,
    }
}

fn shapeless(name: &str, ingredient: &str, results: Vec<Product>) -> Recipe {
    Recipe::Shapeless {
        name: name.to_owned(),
        ingredients: vec![item(ingredient)],
        results,
        priority: 0,
    }
}

impl Module for Workshop {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        let wide = Recipe::Shaped {
            name: "wide".to_owned(),
            width: 3,
            height: 1,
            is_mirrored: false,
            ingredients: vec![Some(item(LOG)), None, Some(item(LOG))],
            results: vec![Product::new("minecraft:stick", 1)],
            priority: 0,
        };
        setup.recipes(vec![
            shapeless("planks", LOG, vec![Product::new(PLANK, 4)]),
            shapeless(
                "cake",
                "minecraft:milk_bucket",
                vec![Product::new("minecraft:cake", 1), Product::new(BUCKET, 3)],
            ),
            wide,
            shapeless("panic", LOG, vec![Product::new(PLANK, 4)]),
            shapeless("greedy", LOG, vec![Product::new(PLANK, 4)]),
        ]);
        setup.recipes(vec![Recipe::Smelting {
            name: "glass".to_owned(),
            station: Station::Furnace,
            ingredient: item("minecraft:sand"),
            result: Product::new("minecraft:glass", 1),
        }]);
        Ok(())
    }

    fn started(&mut self, level: &mut Control<'_, Self>) {
        let recipes = level.recipes().iter();
        self.recipes = recipes.map(|(_, recipe)| recipe.clone()).collect();
        level.open_stations(&[Station::Inventory]);
    }

    fn may_craft(
        &mut self,
        _player: &mut PlayerView<'_, ()>,
        station: Station,
        craft: &Craft,
        inputs: &[ItemStack],
    ) -> Option<Crafted> {
        assert_eq!(station, Station::Inventory);
        let (id, times) = match craft {
            Craft::Recipe { id, times } | Craft::Auto { id, times } => (*id, *times),
            _ => return None,
        };
        let spent = match (id, craft) {
            (PANIC, _) => unreachable!("this recipe always fails"),
            (GREEDY, _) => times + 1,
            _ => times,
        };
        let filled = inputs
            .iter()
            .enumerate()
            .filter(|(_, input)| input.count > 0);
        let consumed = filled.map(|(index, _)| (index, spent)).collect();
        let recipe = self.recipes.get(usize::try_from(id - 1).ok()?)?;
        let results = recipe.results.iter().map(|result| ItemStack {
            count: result.count * u16::from(times),
            ..result.clone()
        });
        Some(Crafted {
            consumed,
            results: results.collect(),
            levels: 0,
        })
    }
}

fn server() -> Result<(TestServer, PlayerId), Box<dyn Error>> {
    let modules = Modules::default().with(Workshop::default);
    let mut server = TestServer::new(GameMode::Survival)?;
    server
        .prepare(&modules)
        .map_err(|error| error.to_string())?;
    modules.install_in(server.level_mut())?;
    server.start();
    let id = server.join("Ana");
    server.open_inventory(id);
    Ok((server, id))
}

fn total(server: &TestServer, id: PlayerId, name: &str) -> u32 {
    let wanted = server.level().item(name, 1).map(|item| item.network_id);
    let items = server.player(id).map(|session| session.inventory().items());
    let stacks = items.into_iter().flat_map(|items| {
        let worn = items.slots.into_iter().chain(items.armour);
        worn.chain([items.offhand, items.cursor]).chain(items.grid)
    });
    let same = stacks
        .flatten()
        .filter(|stack| Some(stack.network_id) == wanted);
    same.map(|stack| u32::from(stack.count)).sum()
}

fn laid(server: &TestServer, id: PlayerId) -> u32 {
    let grid = server.player(id).map(|session| session.inventory().grid());
    let grid = grid.into_iter().flatten();
    grid.map(|item| u32::from(item.stack.count)).sum()
}

fn craft(recipe_id: u32, times: u8) -> StackAction {
    StackAction::CraftRecipe { recipe_id, times }
}

fn consume(count: u8, source: SlotRef) -> StackAction {
    StackAction::Consume { count, source }
}

fn take(count: u8, destination: SlotRef) -> StackAction {
    let source = TestServer::created_slot();
    StackAction::Take {
        count,
        source,
        destination,
    }
}

#[test]
fn turns_what_lies_in_the_grid_into_the_result() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 0, LOG, 3));
    let actions = vec![
        craft(PLANKS, 2),
        StackAction::CraftResultsDeprecated,
        consume(2, server.grid_slot(id, 0)),
        take(8, server.cursor_slot(id)),
    ];
    assert!(server.move_items(id, actions));
    assert_eq!(total(&server, id, LOG), 1);
    assert_eq!(total(&server, id, PLANK), 8);
    assert_eq!(laid(&server, id), 1);
    Ok(())
}

#[test]
fn without_a_module_the_grid_and_the_recipes_are_closed() -> TestResult {
    let mut server = TestServer::new(GameMode::Survival)?;
    server.start();
    let id = server.join("Ana");
    server.open_inventory(id);
    assert!(!server.lay(id, 0, LOG, 3));
    assert!(!server.move_items(id, vec![craft(PLANKS, 1)]));
    assert_eq!(total(&server, id, LOG), 3);
    let sent = server.packets(id);
    let is_crafting = |packet: &GamePacket| matches!(packet, GamePacket::CraftingData(_));
    assert!(!sent.iter().any(is_crafting));
    Ok(())
}

#[test]
fn tells_the_client_every_recipe_when_it_joins() -> TestResult {
    let (mut server, id) = server()?;
    let sent = server.packets(id);
    let mut data = sent.iter().filter_map(|packet| match packet {
        GamePacket::CraftingData(data) => Some(data),
        _ => None,
    });
    let data = data.next().ok_or("no recipes were sent")?;
    let shown: Vec<(u32, &str)> = data
        .recipes
        .iter()
        .map(|recipe| (recipe.network_id, recipe.block.as_str()))
        .collect();
    assert_eq!(shown.len(), 6);
    assert_eq!(shown[0], (PLANKS, "crafting_table"));
    assert_eq!(shown[5], (GLASS, "furnace"));
    Ok(())
}

#[test]
fn a_client_that_lies_about_what_it_spends_changes_nothing() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 0, LOG, 4));
    assert!(server.hold(id, LOG, 5));
    let grid = server.grid_slot(id, 0);
    let held = server
        .player(id)
        .map(|session| session.inventory().held_slot());
    let slot = server.inventory_slot(id, held.ok_or("gone")?);
    let stale = SlotRef {
        stack_id: grid.stack_id + 90,
        ..grid
    };
    let spent = [
        vec![],
        vec![consume(0, grid)],
        vec![consume(1, grid)],
        vec![consume(3, grid)],
        vec![consume(2, grid), consume(1, grid)],
        vec![consume(2, grid), consume(2, slot)],
        vec![consume(2, slot)],
        vec![consume(2, stale)],
        vec![consume(255, grid), consume(3, grid)],
        vec![consume(2, TestServer::created_slot())],
        vec![consume(2, server.grid_slot(id, 1))],
        vec![consume(2, server.cursor_slot(id))],
    ];
    for consumed in spent {
        server.tick();
        let mut actions = vec![craft(PLANKS, 2)];
        actions.extend(consumed.iter().cloned());
        actions.push(take(8, server.cursor_slot(id)));
        assert!(!server.move_items(id, actions), "{consumed:?}");
        assert_eq!(total(&server, id, LOG), 9);
        assert_eq!(total(&server, id, PLANK), 0);
        assert_eq!(laid(&server, id), 4);
    }
    Ok(())
}

#[test]
fn refuses_impossible_recipes_and_counts() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 0, LOG, 4));
    for (recipe, times, spent) in [
        (0, 1, 1),
        (99, 1, 1),
        (u32::MAX, 1, 1),
        (WIDE, 1, 1),
        (GLASS, 1, 1),
        (GREEDY, 1, 1),
        (PLANKS, 0, 1),
        (PLANKS, 255, 255),
        (PLANKS, 255, 4),
    ] {
        server.tick();
        let actions = vec![
            craft(recipe, times),
            consume(spent, server.grid_slot(id, 0)),
            take(1, server.cursor_slot(id)),
        ];
        assert!(!server.move_items(id, actions), "{recipe} {times} {spent}");
    }
    assert_eq!(total(&server, id, LOG), 4);
    assert_eq!(total(&server, id, PLANK), 0);
    Ok(())
}

#[test]
fn every_result_must_be_taken_and_only_once() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 0, LOG, 4));
    let spend = consume(1, server.grid_slot(id, 0));
    let cursor = server.cursor_slot(id);
    let attempts = [
        vec![craft(PLANKS, 1), spend.clone()],
        vec![craft(PLANKS, 1), spend.clone(), take(3, cursor)],
        vec![craft(PLANKS, 1), spend.clone(), take(5, cursor)],
        vec![
            craft(PLANKS, 1),
            take(4, cursor),
            craft(PLANKS, 1),
            spend.clone(),
        ],
        vec![
            craft(PLANKS, 1),
            craft(PLANKS, 1),
            spend.clone(),
            take(4, cursor),
        ],
        vec![take(4, cursor), craft(PLANKS, 1), spend.clone()],
        vec![StackAction::Create { results_slot: 0 }, take(4, cursor)],
        vec![spend.clone()],
        vec![spend.clone(), craft(PLANKS, 1), take(4, cursor)],
    ];
    for actions in attempts {
        server.tick();
        assert!(!server.move_items(id, actions.clone()), "{actions:?}");
        assert_eq!(total(&server, id, LOG), 4);
        assert_eq!(total(&server, id, PLANK), 0);
    }
    Ok(())
}

#[test]
fn a_repeated_or_reordered_request_spends_once() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 0, LOG, 2));
    let request = StackRequest {
        id: -101,
        actions: vec![
            craft(PLANKS, 1),
            consume(1, server.grid_slot(id, 0)),
            take(4, server.inventory_slot(id, 20)),
        ],
    };
    assert!(server.send_request(id, request.clone()));
    assert!(!server.send_request(id, request.clone()));
    assert_eq!(total(&server, id, LOG), 1);
    assert_eq!(total(&server, id, PLANK), 4);
    let reordered = StackRequest {
        id: -103,
        actions: request.actions.into_iter().rev().collect(),
    };
    assert!(!server.send_request(id, reordered));
    assert_eq!(total(&server, id, PLANK), 4);
    Ok(())
}

#[test]
fn nothing_can_be_slipped_between_the_craft_and_the_payment() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 0, LOG, 1));
    let grid = server.grid_slot(id, 0);
    let free = server.inventory_slot(id, 30);
    let actions = vec![
        craft(PLANKS, 1),
        StackAction::Take {
            count: 1,
            source: grid,
            destination: free,
        },
        consume(1, grid),
        take(4, server.cursor_slot(id)),
    ];
    assert!(!server.move_items(id, actions));
    assert_eq!(total(&server, id, LOG), 1);
    assert_eq!(total(&server, id, PLANK), 0);
    Ok(())
}

#[test]
fn a_recipe_with_leftovers_gives_each_of_them_once() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 0, "minecraft:milk_bucket", 1));
    let spend = consume(1, server.grid_slot(id, 0));
    let cursor = server.cursor_slot(id);
    let slot = server.inventory_slot(id, 20);
    let create = |results_slot| StackAction::Create { results_slot };
    let wrong = [
        vec![craft(CAKE, 1), spend.clone(), take(1, cursor)],
        vec![craft(CAKE, 1), spend.clone(), create(0), take(1, cursor)],
        vec![
            craft(CAKE, 1),
            spend.clone(),
            create(0),
            create(1),
            take(3, cursor),
        ],
        vec![
            craft(CAKE, 1),
            spend.clone(),
            create(1),
            take(3, slot),
            create(1),
            take(3, slot),
        ],
        vec![craft(CAKE, 1), spend.clone(), create(2)],
    ];
    for actions in wrong {
        server.tick();
        assert!(!server.move_items(id, actions.clone()), "{actions:?}");
        assert_eq!(total(&server, id, BUCKET), 0);
    }
    let right = vec![
        craft(CAKE, 1),
        spend.clone(),
        create(0),
        take(1, cursor),
        create(1),
        take(3, slot),
    ];
    assert!(server.move_items(id, right));
    assert_eq!(total(&server, id, "minecraft:cake"), 1);
    assert_eq!(total(&server, id, BUCKET), 3);
    assert_eq!(total(&server, id, "minecraft:milk_bucket"), 0);
    Ok(())
}

#[test]
fn a_whole_stack_of_logs_fills_four_slots() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 0, LOG, 64));
    let mut actions = vec![craft(PLANKS, 64), consume(64, server.grid_slot(id, 0))];
    actions.extend((20..24).map(|slot| take(64, server.inventory_slot(id, slot))));
    let mut heaped = actions.clone();
    heaped[2] = take(128, server.inventory_slot(id, 20));
    heaped.remove(3);
    assert!(!server.move_items(id, heaped));
    assert!(server.move_items(id, actions));
    assert_eq!(total(&server, id, PLANK), 256);
    assert_eq!(total(&server, id, LOG), 0);
    Ok(())
}

#[test]
fn crafts_from_the_recipe_book_with_what_the_inventory_holds() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.hold(id, LOG, 5));
    let held = server
        .player(id)
        .map(|session| session.inventory().held_slot());
    let slot = server.inventory_slot(id, held.ok_or("gone")?);
    let auto = StackAction::CraftRecipeAuto {
        recipe_id: PLANKS,
        times: 2,
    };
    let cursor = server.cursor_slot(id);
    assert!(!server.move_items(id, vec![auto.clone(), consume(1, slot), take(8, cursor)]));
    assert!(!server.move_items(id, vec![auto.clone(), consume(6, slot), take(8, cursor)]));
    assert!(server.move_items(id, vec![auto.clone(), consume(2, slot), take(8, cursor)]));
    assert_eq!(total(&server, id, LOG), 3);
    assert_eq!(total(&server, id, PLANK), 8);
    Ok(())
}

#[test]
fn a_closed_inventory_crafts_nothing_and_returns_the_grid() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 0, LOG, 4));
    let actions = vec![
        craft(PLANKS, 1),
        consume(1, server.grid_slot(id, 0)),
        take(4, server.cursor_slot(id)),
    ];
    server.close_window(id);
    assert_eq!(laid(&server, id), 0);
    assert_eq!(total(&server, id, LOG), 4);
    assert!(!server.move_items(id, actions));
    assert_eq!(total(&server, id, LOG), 4);
    Ok(())
}

fn fill_inventory(server: &mut TestServer, item: &str) {
    server.console(&format!("give Ana {item} {}", 36 * 64));
}

#[test]
fn a_grid_that_does_not_fit_in_the_inventory_falls_once() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 0, LOG, 4));
    fill_inventory(&mut server, "stone");
    server.close_window(id);
    assert_eq!(laid(&server, id), 0);
    assert_eq!(total(&server, id, LOG), 0);
    let fallen = server.level().dropped_items().iter().count();
    assert_eq!(fallen, 1);
    Ok(())
}

#[test]
fn leaving_with_a_full_grid_keeps_every_item() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 0, LOG, 4));
    fill_inventory(&mut server, "stone");
    server.save();
    server.leave(id);
    server.tick();
    server.save();
    let account = AccountKey::Xuid(id.to_string());
    let record = server.stored(&account).ok_or("nothing was saved")?.clone();
    let grid = record.items.grid.iter().flatten();
    assert_eq!(grid.map(|stack| stack.count).sum::<u16>(), 4);
    let bytes = record.to_disk(catalog()?)?;
    assert_eq!(PlayerRecord::from_disk(&bytes, catalog()?)?, record);
    let id = server.join_as(PlayerProfile {
        name: "Ana".to_owned(),
        uuid: [7; 16],
        xuid: id.to_string(),
        play_fab_id: String::new(),
        skin: Arc::new(Skin::default()),
    });
    server.ticks(5);
    assert_eq!(laid(&server, id), 4);
    let source = server.inventory_slot(id, 5);
    assert!(server.move_items(id, vec![StackAction::Drop { count: 64, source }]));
    server.ticks(2);
    assert_eq!(laid(&server, id), 0);
    assert_eq!(total(&server, id, LOG), 4);
    Ok(())
}

#[test]
fn a_save_in_the_middle_neither_loses_nor_doubles_the_grid() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 0, LOG, 4));
    server.save();
    let account = AccountKey::Xuid(id.to_string());
    let record = server.stored(&account).ok_or("nothing was saved")?;
    let logs = record.items.slots.iter().flatten();
    assert_eq!(logs.map(|stack| stack.count).sum::<u16>(), 4);
    assert!(record.items.grid.iter().all(Option::is_none));
    assert_eq!(laid(&server, id), 4);
    Ok(())
}

#[test]
fn death_scatters_the_grid_once() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 0, LOG, 4));
    server.console("kill Ana");
    server.tick();
    assert_eq!(total(&server, id, LOG), 0);
    assert_eq!(server.level().dropped_items().iter().count(), 1);
    Ok(())
}

#[test]
fn clearing_a_player_and_changing_its_mode_count_the_grid() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 3, LOG, 4));
    server.console("gamemode creative Ana");
    assert_eq!(laid(&server, id), 0);
    assert_eq!(total(&server, id, LOG), 4);
    assert!(server.lay(id, 0, LOG, 4));
    server.console("clear Ana");
    assert_eq!(total(&server, id, LOG), 0);
    Ok(())
}

#[test]
fn a_module_that_fails_spends_nothing() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.lay(id, 0, LOG, 4));
    let actions = vec![
        craft(PANIC, 1),
        consume(1, server.grid_slot(id, 0)),
        take(4, server.cursor_slot(id)),
    ];
    assert!(!server.move_items(id, actions));
    assert_eq!(total(&server, id, LOG), 4);
    assert_eq!(total(&server, id, PLANK), 0);
    Ok(())
}

#[test]
fn the_grid_of_the_table_is_closed_in_the_inventory() -> TestResult {
    let (mut server, id) = server()?;
    assert!(server.hold(id, LOG, 4));
    let held = server
        .player(id)
        .map(|session| session.inventory().held_slot());
    let source = server.inventory_slot(id, held.ok_or("gone")?);
    for slot in (0..=60).filter(|slot| !(28..=31).contains(slot)) {
        server.tick();
        let destination = SlotRef {
            slot,
            ..server.grid_slot(id, 0)
        };
        let place = StackAction::Place {
            count: 1,
            source,
            destination,
        };
        assert!(!server.move_items(id, vec![place]), "{slot}");
    }
    assert_eq!(laid(&server, id), 0);
    Ok(())
}

#[test]
fn refuses_recipes_that_cannot_be_made() -> TestResult {
    let recipe = |ingredients: usize, item_name: &str, results: Vec<Product>| Recipe::Shapeless {
        name: "odd".to_owned(),
        ingredients: vec![item(item_name); ingredients],
        results,
        priority: 0,
    };
    let plank = || vec![Product::new(PLANK, 1)];
    let wrong = [
        recipe(0, LOG, plank()),
        recipe(GRID_SLOTS + 1, LOG, plank()),
        recipe(1, "minecraft:nothing", plank()),
        recipe(1, LOG, Vec::new()),
        recipe(1, LOG, vec![Product::new(PLANK, 0)]),
        recipe(1, LOG, vec![Product::new("minecraft:nothing", 1)]),
        Recipe::Shaped {
            name: "odd".to_owned(),
            width: 2,
            height: 2,
            is_mirrored: false,
            ingredients: vec![Some(item(LOG))],
            results: plank(),
            priority: 0,
        },
    ];
    for recipe in wrong {
        assert!(
            RecipeBook::new(vec![recipe.clone()], catalog()?).is_err(),
            "{recipe:?}"
        );
    }
    assert!(RecipeBook::new(vec![recipe(GRID_SLOTS, LOG, plank())], catalog()?).is_ok());
    Ok(())
}
