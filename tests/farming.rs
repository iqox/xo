use xo_gameplay::plants;
use xo_player::{PlayerId, Zone, ZoneRules, Zones};
use xo_protocol::{GameMode, GamePacket, WORLD_EVENT_CROP_GROWTH};
use xo_testing::{GROUND, TestServer};

const NEAR: [i32; 3] = [2, GROUND, 2];

fn farm(zones: Option<Zones>) -> (TestServer, PlayerId) {
    let Ok(mut server) = TestServer::new(GameMode::Survival) else {
        unreachable!("the game data is valid");
    };
    if let Some(zones) = zones {
        assert_eq!(server.level_mut().install(zones), Ok(()));
    }
    assert_eq!(server.level_mut().install(plants::module()), Ok(()));
    server.start();
    let ana = server.join("Ana");
    server.ticks(10);
    (server, ana)
}

fn fill(server: &mut TestServer, from: [i32; 3], to: [i32; 3], block: &str) {
    let [[x, y, z], [far_x, far_y, far_z]] = [from, to];
    let told = server.console(&format!("fill {x} {y} {z} {far_x} {far_y} {far_z} {block}"));
    assert!(told.iter().any(|line| line.contains("filled")), "{told:?}");
}

fn moisture(server: &TestServer, position: [i32; 3]) -> Option<i32> {
    let level = server.level();
    level.block_property(level.world().block(position)?, "moisturized_amount")
}

fn damage(server: &TestServer, id: PlayerId) -> Option<i32> {
    let held = server.player(id)?.inventory().held()?;
    Some(held.damage())
}

fn till(server: &mut TestServer, id: PlayerId, position: [i32; 3]) {
    server.click_block(id, position);
    server.ticks(6);
}

#[test]
fn a_hoe_tills_the_ground_and_wears_out() {
    let (mut server, ana) = farm(None);
    assert!(server.hold(ana, "iron_hoe", 1));
    for (ground, tilled) in [
        ("grass_block", "minecraft:farmland"),
        ("grass_path", "minecraft:farmland"),
        ("coarse_dirt", "minecraft:dirt"),
        ("dirt", "minecraft:farmland"),
        ("stone", "minecraft:stone"),
    ] {
        fill(&mut server, NEAR, NEAR, ground);
        till(&mut server, ana, NEAR);
        assert_eq!(server.block_at(NEAR), Some(tilled), "{ground}");
    }
    assert_eq!(damage(&server, ana), Some(4));
}

#[test]
fn ground_is_not_tilled_without_a_hoe_from_below_or_under_a_block() {
    let (mut server, ana) = farm(None);
    fill(&mut server, NEAR, NEAR, "dirt");
    assert!(server.hold(ana, "iron_pickaxe", 1));
    till(&mut server, ana, NEAR);
    assert_eq!(server.block_at(NEAR), Some("minecraft:dirt"));
    assert!(server.hold(ana, "iron_hoe", 1));
    server.click_face(ana, NEAR, 0);
    server.ticks(6);
    assert_eq!(server.block_at(NEAR), Some("minecraft:dirt"));
    let above = [NEAR[0], NEAR[1] + 1, NEAR[2]];
    fill(&mut server, above, above, "torch");
    till(&mut server, ana, NEAR);
    assert_eq!(server.block_at(NEAR), Some("minecraft:dirt"));
    assert_eq!(damage(&server, ana), Some(0));
}

#[test]
fn a_shovel_makes_paths() {
    let (mut server, ana) = farm(None);
    assert!(server.hold(ana, "iron_shovel", 1));
    for ground in ["grass_block", "dirt", "coarse_dirt", "podzol", "mycelium"] {
        fill(&mut server, NEAR, NEAR, ground);
        till(&mut server, ana, NEAR);
        let made = server.block_at(NEAR);
        assert_eq!(made, Some("minecraft:grass_path"), "{ground}");
    }
    till(&mut server, ana, NEAR);
    assert_eq!(damage(&server, ana), Some(5));
}

#[test]
fn an_axe_strips_logs_without_turning_them() {
    let (mut server, ana) = farm(None);
    let [x, y, z] = NEAR;
    let (wall, log) = ([x, y + 1, z], [x + 1, y + 1, z]);
    fill(&mut server, wall, wall, "stone");
    let woods = ["oak_log", "crimson_stem", "warped_hyphae", "bamboo_block"];
    for (wood, worn) in woods.into_iter().zip(1..) {
        fill(&mut server, log, log, "air");
        assert!(server.hold(ana, wood, 1));
        server.click_face(ana, wall, 5);
        server.ticks(6);
        let level = server.level();
        let lying = level.world().block(log);
        let stripped = lying.and_then(|lying| level.with_name(lying, &format!("stripped_{wood}")));
        assert!(stripped.is_some() && lying != level.block(wood), "{wood}");
        assert!(server.hold(ana, "iron_axe", 1));
        till(&mut server, ana, log);
        assert_eq!(server.level().world().block(log), stripped, "{wood}");
        till(&mut server, ana, log);
        assert_eq!(damage(&server, ana), Some(worn));
    }
}

#[test]
fn soft_ground_turns_to_dirt_under_a_whole_block() {
    let (mut server, _) = farm(None);
    let above = [NEAR[0], NEAR[1] + 1, NEAR[2]];
    for ground in ["farmland", "grass_path"] {
        fill(&mut server, above, above, "air");
        fill(&mut server, NEAR, NEAR, ground);
        fill(&mut server, above, above, "torch");
        server.ticks(3);
        let kept = format!("minecraft:{ground}");
        assert_eq!(server.block_at(NEAR), Some(kept.as_str()));
        fill(&mut server, above, above, "stone");
        server.ticks(3);
        assert_eq!(server.block_at(NEAR), Some("minecraft:dirt"));
    }
}

#[test]
fn protected_ground_is_not_tilled() {
    let all = Zone::between([-20, GROUND - 5, -20], [20, GROUND + 5, 20]);
    let zones = Zones::default().with(all, ZoneRules::protected());
    let (mut server, ana) = farm(Some(zones));
    fill(&mut server, NEAR, NEAR, "grass_block");
    assert!(server.hold(ana, "iron_hoe", 1));
    till(&mut server, ana, NEAR);
    assert_eq!(server.block_at(NEAR), Some("minecraft:grass_block"));
    assert_eq!(damage(&server, ana), Some(0));
}

#[test]
fn farmland_drinks_water_within_four_blocks_and_dries_without_it() {
    let (mut server, _) = farm(None);
    let row = |x: i32| (0..24).map(move |z| [x, GROUND, z]);
    let [near, far, sown] = [4, 10, 11];
    fill(&mut server, [0, GROUND, 0], [0, GROUND, 23], "water");
    fill(&mut server, [5, GROUND, 0], [5, GROUND, 23], "stone");
    fill(
        &mut server,
        [near, GROUND, 0],
        [near, GROUND, 23],
        "farmland",
    );
    fill(
        &mut server,
        [far, GROUND, 0],
        [sown, GROUND, 23],
        "farmland",
    );
    fill(
        &mut server,
        [sown, GROUND + 1, 0],
        [sown, GROUND + 1, 23],
        "wheat",
    );
    server.ticks(1_500);

    let wet = row(near).filter(|place| moisture(&server, *place) == Some(7));
    assert!(wet.count() > 8);
    let named = |x: i32, name: &str| {
        let same = row(x).filter(|place| server.block_at(*place) == Some(name));
        same.count()
    };
    assert_eq!(named(near, "minecraft:farmland"), 24);
    assert!(named(far, "minecraft:dirt") > 8);
    assert_eq!(named(sown, "minecraft:farmland"), 24);
}

const PLANT: [i32; 3] = [NEAR[0], NEAR[1] + 1, NEAR[2]];

fn property(server: &TestServer, position: [i32; 3], name: &str) -> Option<i32> {
    let level = server.level();
    level.block_property(level.world().block(position)?, name)
}

fn bone_meal(server: &TestServer, id: PlayerId) -> u16 {
    let held = server
        .player(id)
        .and_then(|session| session.inventory().held());
    held.map_or(0, |held| held.count)
}

fn garden(ground: &str, plant: &str) -> (TestServer, PlayerId) {
    let (mut server, ana) = farm(None);
    fill(&mut server, NEAR, NEAR, ground);
    fill(&mut server, PLANT, PLANT, plant);
    assert!(server.hold(ana, "bone_meal", 64));
    (server, ana)
}

#[test]
fn bone_meal_ripens_crops_and_is_not_wasted_on_ripe_ones() {
    for (crop, fewest, most) in [("wheat", 2, 4), ("pumpkin_stem", 2, 4)] {
        let (mut server, ana) = garden("farmland", crop);
        let mut uses = 0;
        while property(&server, PLANT, "growth") < Some(7) {
            let before = property(&server, PLANT, "growth");
            till(&mut server, ana, PLANT);
            assert!(property(&server, PLANT, "growth") > before);
            uses += 1;
        }
        assert!((fewest..=most).contains(&uses), "{crop}: {uses}");
        till(&mut server, ana, PLANT);
        assert_eq!(bone_meal(&server, ana), 64 - uses, "{crop}");
    }
}

#[test]
fn bone_meal_grows_berries_by_one_and_doubles_grass() {
    let (mut server, ana) = garden("grass_block", "sweet_berry_bush");
    till(&mut server, ana, PLANT);
    assert_eq!(property(&server, PLANT, "growth"), Some(1));

    let above = [PLANT[0], PLANT[1] + 1, PLANT[2]];
    fill(&mut server, PLANT, PLANT, "fern");
    till(&mut server, ana, PLANT);
    let halves = [PLANT, above].map(|place| {
        let half = server.block_at(place).map(str::to_owned);
        (half, property(&server, place, "upper_block_bit"))
    });
    let fern = Some("minecraft:large_fern".to_owned());
    assert_eq!(halves, [(fern.clone(), Some(0)), (fern, Some(1))]);
    assert_eq!(bone_meal(&server, ana), 62);
}

#[test]
fn bone_meal_grows_cane_to_three_blocks() {
    let (mut server, ana) = farm(None);
    let water = [NEAR[0], NEAR[1], NEAR[2] + 1];
    fill(&mut server, water, water, "water");
    fill(&mut server, NEAR, NEAR, "dirt");
    fill(&mut server, PLANT, PLANT, "reeds");
    assert!(server.hold(ana, "bone_meal", 64));
    till(&mut server, ana, PLANT);
    let [x, y, z] = PLANT;
    let height = (y..y + 6).filter(|y| server.block_at([x, *y, z]) == Some("minecraft:reeds"));
    assert_eq!(height.count(), 3);
    till(&mut server, ana, [x, y + 1, z]);
    assert_eq!(bone_meal(&server, ana), 63);
}

#[test]
fn bone_meal_covers_a_meadow_and_shows_it() {
    let (mut server, ana) = farm(None);
    let [x, y, z] = NEAR;
    let (near, far) = ([x - 4, y, z - 4], [x + 4, y, z + 4]);
    fill(&mut server, near, far, "grass_block");
    fill(&mut server, [x, y, z + 1], [x, y, z + 1], "stone");
    assert!(server.hold(ana, "bone_meal", 64));
    server.packets(ana);
    till(&mut server, ana, NEAR);
    let plants = |server: &TestServer| {
        let cells = (-8..=8).flat_map(|side| (-8..=8).map(move |other| (side, other)));
        let grown = cells.filter(|(side, other)| {
            server.block_at([x + side, y + 1, z + other]) != Some("minecraft:air")
        });
        grown.collect::<Vec<_>>()
    };
    let grown = plants(&server);
    let is_close = |(side, other): &(i32, i32)| side.abs() <= 3 && other.abs() <= 3;
    assert!((3..=14).contains(&grown.len()) && grown.iter().all(is_close));
    assert!(!grown.contains(&(0, 1)));
    let is_growth = |packet: &GamePacket| {
        matches!(packet, GamePacket::WorldEvent(effect)
            if effect.event == WORLD_EVENT_CROP_GROWTH && effect.data == 1)
    };
    assert_eq!(
        server
            .packets(ana)
            .iter()
            .filter(|packet| is_growth(packet))
            .count(),
        1
    );
    assert_eq!(bone_meal(&server, ana), 63);
}

#[test]
fn bone_meal_respects_protected_ground() {
    let all = Zone::between([-20, GROUND - 5, -20], [20, GROUND + 5, 20]);
    let zones = Zones::default().with(all, ZoneRules::protected());
    let (mut server, ana) = farm(Some(zones));
    fill(&mut server, NEAR, NEAR, "grass_block");
    assert!(server.hold(ana, "bone_meal", 64));
    till(&mut server, ana, NEAR);
    assert_eq!(server.block_at(PLANT), Some("minecraft:air"));
    assert_eq!(bone_meal(&server, ana), 64);
}

fn count(server: &TestServer, [x, y, z]: [i32; 3], name: &str) -> usize {
    let cells = (-12..=12).flat_map(|side| (-12..=12).map(move |other| [x + side, y, z + other]));
    let same = cells.filter(|place| server.block_at(*place) == Some(name));
    same.count()
}

fn berries(server: &TestServer) -> u16 {
    let level = server.level();
    let items = level.dropped_items().iter().map(|(_, item)| item.stack());
    let berries = items.filter(|item| level.item_name(item) == Some("minecraft:sweet_berries"));
    berries.map(|item| item.count).sum()
}

#[test]
fn a_melon_stem_bears_one_melon_at_a_time() {
    bears_one_fruit_at_a_time("melon_stem", "minecraft:melon_block");
}

#[test]
fn a_pumpkin_stem_bears_one_pumpkin_at_a_time() {
    bears_one_fruit_at_a_time("pumpkin_stem", "minecraft:pumpkin");
}

fn bears_one_fruit_at_a_time(stem: &str, fruit: &str) {
    let (mut server, ana) = garden("farmland", stem);
    let [x, y, z] = NEAR;
    fill(&mut server, [x - 1, y, z - 1], [x + 1, y, z + 1], "dirt");
    fill(&mut server, NEAR, NEAR, "farmland");
    fill(&mut server, PLANT, PLANT, stem);
    let water = [x, y, z + 2];
    fill(&mut server, water, water, "water");
    for _ in 0..5 {
        till(&mut server, ana, PLANT);
    }
    assert_eq!(property(&server, PLANT, "growth"), Some(7));
    let bear = |server: &mut TestServer| {
        for _ in 0..2_000 {
            server.ticks(100);
            if count(server, PLANT, fruit) > 0 {
                break;
            }
        }
        let facing = property(server, PLANT, "facing_direction");
        assert!(facing > Some(0), "{stem}");
        facing
    };
    let facing = bear(&mut server);
    server.ticks(3_000);
    assert_eq!(count(&server, PLANT, fruit), 1);
    let (side_x, side_z) = match facing {
        Some(2) => (0, -1),
        Some(3) => (0, 1),
        Some(4) => (-1, 0),
        _ => (1, 0),
    };
    let place = [PLANT[0] + side_x, PLANT[1], PLANT[2] + side_z];
    assert_eq!(server.block_at(place), Some(fruit));
    fill(&mut server, place, place, "air");
    server.ticks(2);
    assert_eq!(property(&server, PLANT, "facing_direction"), Some(0));
    bear(&mut server);
}

#[test]
fn berry_bushes_grow_and_are_picked_without_placing_the_held_block() {
    let (mut server, ana) = farm(None);
    fill(&mut server, NEAR, NEAR, "grass_block");
    fill(&mut server, PLANT, PLANT, "sweet_berry_bush");
    assert!(server.hold(ana, "stone", 5));
    for _ in 0..2_000 {
        server.ticks(100);
        if property(&server, PLANT, "growth") == Some(3) {
            break;
        }
    }
    assert_eq!(property(&server, PLANT, "growth"), Some(3));
    let stones = count(&server, PLANT, "minecraft:stone");
    server.click_block(ana, PLANT);
    server.tick();
    assert_eq!(property(&server, PLANT, "growth"), Some(1));
    assert!((2..=3).contains(&berries(&server)));
    assert_eq!(count(&server, PLANT, "minecraft:stone"), stones);
    assert_eq!(bone_meal(&server, ana), 5);
}

#[test]
fn a_ripe_bush_is_picked_with_bone_meal_in_the_hand() {
    let (mut server, ana) = garden("grass_block", "sweet_berry_bush");
    for growth in [1, 2, 3] {
        till(&mut server, ana, PLANT);
        assert_eq!(property(&server, PLANT, "growth"), Some(growth));
    }
    assert_eq!(berries(&server), 0);
    server.click_block(ana, PLANT);
    server.tick();
    assert_eq!(property(&server, PLANT, "growth"), Some(1));
    assert!((2..=3).contains(&berries(&server)));
    assert_eq!(bone_meal(&server, ana), 61);
}

fn tree_blocks(server: &TestServer, ending: &str) -> Vec<[i32; 3]> {
    let [x, y, z] = PLANT;
    let cells = (-6..=6).flat_map(|side_x| (0..14).map(move |up| (side_x, up)));
    let cells =
        cells.flat_map(|(side_x, up)| (-6..=6).map(move |side_z| [x + side_x, y + up, z + side_z]));
    let same = cells.filter(|place| {
        let name = server.block_at(*place);
        name.is_some_and(|name| name.ends_with(ending))
    });
    same.collect()
}

#[test]
fn every_sapling_grows_into_its_own_tree_with_bone_meal() {
    for (wood, trunks) in [
        ("oak", 4..=6),
        ("birch", 5..=7),
        ("jungle", 4..=6),
        ("cherry", 4..=6),
        ("poplar", 6..=8),
        ("spruce", 6..=8),
        ("acacia", 5..=7),
        ("dark_oak", 24..=32),
        ("pale_oak", 24..=32),
    ] {
        let sapling = format!("{wood}_sapling");
        let (mut server, ana) = garden("grass_block", &sapling);
        if wood.ends_with("_oak") {
            let [x, y, z] = NEAR;
            till(&mut server, ana, PLANT);
            assert_eq!(bone_meal(&server, ana), 64, "{wood} needs four saplings");
            fill(&mut server, NEAR, [x + 1, y, z + 1], "grass_block");
            fill(&mut server, PLANT, [x + 1, y + 1, z + 1], &sapling);
        }
        for _ in 0..40 {
            if server.block_at(PLANT) != Some(&format!("minecraft:{sapling}")) {
                break;
            }
            till(&mut server, ana, PLANT);
        }
        let logs = tree_blocks(&server, &format!("{wood}_log"));
        let leaves = tree_blocks(&server, &format!("{wood}_leaves"));
        assert!(trunks.contains(&logs.len()), "{wood}: {}", logs.len());
        assert!(leaves.len() > 15, "{wood}: {}", leaves.len());
        assert!(tree_blocks(&server, "_sapling").is_empty(), "{wood}");
        assert_eq!(server.block_at(NEAR), Some("minecraft:dirt"));
        assert!(bone_meal(&server, ana) < 64);
    }
}

#[test]
fn a_sapling_without_room_stays_and_wastes_no_bone_meal() {
    let (mut server, ana) = garden("grass_block", "oak_sapling");
    let roof = [PLANT[0], PLANT[1] + 3, PLANT[2]];
    fill(&mut server, roof, roof, "stone");
    for _ in 0..10 {
        till(&mut server, ana, PLANT);
    }
    assert_eq!(server.block_at(PLANT), Some("minecraft:oak_sapling"));
    assert_eq!(server.block_at(roof), Some("minecraft:stone"));
    assert_eq!(bone_meal(&server, ana), 64);
}

#[test]
fn a_sapling_becomes_a_tree_by_itself_around_what_was_built() {
    let (mut server, _) = garden("grass_block", "oak_sapling");
    let wall = [PLANT[0] + 1, PLANT[1], PLANT[2]];
    let top = [wall[0], wall[1] + 5, wall[2]];
    fill(&mut server, wall, top, "stone");
    for _ in 0..2_000 {
        server.ticks(100);
        if server.block_at(PLANT) == Some("minecraft:oak_log") {
            break;
        }
    }
    assert_eq!(server.block_at(PLANT), Some("minecraft:oak_log"));
    assert_eq!(tree_blocks(&server, "minecraft:stone").len(), 6);
}

#[test]
fn only_the_leaves_of_a_felled_tree_wither() {
    let (mut server, ana) = garden("grass_block", "oak_sapling");
    for _ in 0..40 {
        if server.block_at(PLANT) == Some("minecraft:oak_log") {
            break;
        }
        till(&mut server, ana, PLANT);
    }
    let logs = tree_blocks(&server, "oak_log");
    let leaves = tree_blocks(&server, "oak_leaves").len();
    let [bottom, middle @ .., top] = logs.as_slice() else {
        unreachable!("the tree has a trunk");
    };
    assert!(middle.len() > 1);
    fill(&mut server, *bottom, *bottom, "air");
    server.ticks(10_000);
    assert_eq!(tree_blocks(&server, "oak_leaves").len(), leaves);

    fill(&mut server, *bottom, *top, "air");
    for _ in 0..600 {
        server.ticks(100);
        if tree_blocks(&server, "oak_leaves").is_empty() {
            break;
        }
    }
    assert!(tree_blocks(&server, "oak_leaves").is_empty());
}

#[test]
fn leaves_placed_by_a_player_stay() {
    let (mut server, ana) = farm(None);
    assert!(server.hold(ana, "oak_leaves", 1));
    till(&mut server, ana, NEAR);
    assert_eq!(server.block_at(PLANT), Some("minecraft:oak_leaves"));
    let [x, y, z] = PLANT;
    fill(&mut server, [x + 1, y, z], [x + 1, y, z], "oak_leaves");
    fill(&mut server, [x, y + 1, z], [x + 1, y + 1, z], "torch");
    fill(&mut server, [x, y + 1, z], [x + 1, y + 1, z], "air");
    server.ticks(30_000);
    assert_eq!(tree_blocks(&server, "oak_leaves"), [PLANT]);
}

fn roofed(light: &str) -> TestServer {
    let (mut server, _) = farm(None);
    let [x, y, z] = NEAR;
    let (from, to) = ([x - 8, y + 1, z - 8], [x + 8, y + 4, z + 8]);
    fill(&mut server, from, to, "stone");
    fill(
        &mut server,
        [x - 7, y + 1, z - 7],
        [x + 7, y + 3, z + 7],
        "air",
    );
    fill(&mut server, NEAR, NEAR, "farmland");
    fill(&mut server, [x, y, z + 2], [x, y, z + 2], "water");
    fill(&mut server, PLANT, PLANT, "wheat");
    let lamp = [x, y + 3, z + 3];
    fill(&mut server, lamp, lamp, light);
    server.ticks(20_000);
    server
}

#[test]
fn crops_need_light_from_the_sky_or_a_lamp() {
    assert_eq!(property(&roofed("air"), PLANT, "growth"), Some(0));
    assert_eq!(property(&roofed("soul_lantern"), PLANT, "growth"), Some(0));
    assert!(property(&roofed("glowstone"), PLANT, "growth") > Some(0));
}

#[test]
fn rain_wets_the_farmland_it_reaches() {
    let (mut server, _) = farm(None);
    let [x, y, z] = NEAR;
    let covered = [x + 3, y, z];
    for place in [NEAR, covered] {
        fill(&mut server, place, place, "farmland");
    }
    fill(&mut server, [x + 3, y + 3, z], [x + 3, y + 3, z], "stone");
    for place in [PLANT, [x + 3, y + 1, z]] {
        fill(&mut server, place, place, "wheat");
    }
    server.console("weather rain");
    server.ticks(12_000);
    assert_eq!(moisture(&server, NEAR), Some(7));
    assert_eq!(moisture(&server, covered), Some(0));
}

#[test]
fn landing_on_farmland_ruins_it_and_the_crop() {
    let (mut server, ana) = farm(None);
    let Some([x, y, z]) = server.player(ana).map(|session| session.position()) else {
        unreachable!("Ana is playing");
    };
    let ground = [x, y - 0.1, z].map(|axis| axis.floor() as i32);
    let soil = [x, y - 0.0625, z];
    fill(&mut server, ground, ground, "farmland");
    server.fall(ana, 0.4);
    server.walk_to(ana, soil);
    server.ticks(2);
    assert_eq!(server.block_at(ground), Some("minecraft:farmland"));
    server.fall(ana, 3.0);
    server.walk_to(ana, soil);
    server.ticks(2);
    assert_eq!(server.block_at(ground), Some("minecraft:dirt"));
}
