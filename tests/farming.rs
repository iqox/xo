use xo_gameplay::plants;
use xo_player::{PlayerId, Zone, ZoneRules, Zones};
use xo_protocol::GameMode;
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
    let before = server.block_at(NEAR).map(str::to_owned);
    assert!(server.hold(ana, "iron_hoe", 1));
    till(&mut server, ana, NEAR);
    assert_eq!(server.block_at(NEAR), before.as_deref());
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
