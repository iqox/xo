use xo_gameplay::projectiles::{self, Projectiles};
use xo_gameplay::with_features;
use xo_player::{
    Combat, Control, Feature, Module, Modules, PlaySession, PlayerId, Setup, SetupError,
};
use xo_protocol::{Enchantment, GameMode, INPUT_START_JUMPING};
use xo_testing::{SPAWN, TestServer};

struct Peace;

impl Module for Peace {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_combat(None);
    }
}

struct OwnShots;

impl Module for OwnShots {
    type Player = ();

    fn prepare(setup: &mut Setup) -> Result<(), SetupError> {
        setup.turn_off(Feature::Projectiles);
        Ok(())
    }
}

struct Rested;

impl Module for Rested {
    type Player = ();

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        if let Some(mut player) = level.player(id) {
            player.pause_hunger(true);
        }
    }
}

fn complete(modules: Modules, is_wanted: impl Fn(Feature) -> bool) -> Modules {
    let mut setup = modules.prepare().unwrap();
    with_features(modules, &mut setup, is_wanted).unwrap()
}

fn opened(modules: &Modules) -> (TestServer, PlayerId, PlayerId) {
    let mut server = TestServer::with_modules(GameMode::Survival, modules).unwrap();
    server.start();
    let (ana, leo) = (server.join("Ana"), server.join("Leo"));
    let [x, y, z] = SPAWN;
    server.walk_to(leo, [x + 2.0, y, z]);
    server.ticks(20);
    (server, ana, leo)
}

fn health(server: &TestServer, id: PlayerId) -> f32 {
    server.player(id).map_or(0.0, PlaySession::health)
}

fn throws_pearls(modules: &Modules) -> bool {
    let (mut server, ana, _) = opened(modules);
    assert!(server.hold(ana, "ender_pearl", 1));
    server.click_air(ana);
    server.tick();
    server.player(ana).unwrap().inventory().held().is_none()
}

fn is_tired_by_jumping(modules: &Modules) -> bool {
    let (mut server, ana, _) = opened(modules);
    server.press(ana, INPUT_START_JUMPING);
    server.tick();
    server.player(ana).unwrap().hunger().exhaustion > 0.0
}

#[test]
fn everything_is_on_without_any_module() {
    let modules = complete(Modules::default(), |_| true);
    let (mut server, ana, leo) = opened(&modules);
    server.fall(ana, 10.0);
    assert_eq!(health(&server, ana), 14.0);
    server.attack(ana, leo);
    assert!(health(&server, leo) < 20.0);
    assert!(throws_pearls(&modules));
    assert!(is_tired_by_jumping(&modules));
}

#[test]
fn the_owner_turns_off_each_part() {
    let modules = complete(Modules::default(), |_| false);
    let (mut server, ana, leo) = opened(&modules);
    server.fall(ana, 10.0);
    server.attack(ana, leo);
    assert_eq!([ana, leo].map(|id| health(&server, id)), [20.0; 2]);
    assert!(!throws_pearls(&modules));
    assert!(!is_tired_by_jumping(&modules));
}

#[test]
fn a_module_changes_or_turns_off_a_part() {
    let modules = complete(Modules::default().with(|| Peace), |_| true);
    let (mut server, ana, _) = opened(&modules);
    server.fall(ana, 10.0);
    assert_eq!(health(&server, ana), 20.0);
    let modules = complete(Modules::default().with(|| OwnShots), |_| true);
    assert!(!throws_pearls(&modules));
    let modules = complete(Modules::default().with(|| Rested), |_| true);
    assert!(!is_tired_by_jumping(&modules));
}

#[test]
fn a_brought_part_replaces_the_one_of_the_server() {
    let own = || Projectiles::new().pearl_cooldown(0);
    let modules = complete(Modules::default().with(own), |_| true);
    assert!(modules.contains::<Projectiles>());
    let (mut server, ana, _) = opened(&modules);
    assert!(server.hold(ana, "ender_pearl", 3));
    server.click_air(ana);
    server.ticks(8);
    server.click_air(ana);
    server.tick();
    let held = server.player(ana).unwrap().inventory().held().cloned();
    assert_eq!(held.map(|pearls| pearls.count), Some(1));
    let twice = Modules::default().with(projectiles::module);
    let modules = complete(twice, |_| true);
    assert!(throws_pearls(&modules));
}

#[test]
fn the_land_of_the_server_is_known_by_its_name() {
    let modules = Modules::default();
    let mut setup = modules.prepare().unwrap();
    with_features(modules, &mut setup, |_| false).unwrap();
    let blocks = xo_vanilla::block_palette(xo_vanilla::BLOCK_STATES_NBT).unwrap();
    let generators = setup.take_generators().create(&blocks).unwrap();
    assert!(generators.find("terrain").is_ok());
}

struct Rules(f32);

impl Module for Rules {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        level.set_combat(Combat::default().falls(self.0, 1.0));
    }
}

#[test]
fn the_owner_chooses_how_much_a_fall_hurts() {
    for (modules, left) in [
        (Modules::default(), 16.0),
        (Modules::default().with(|| Rules(8.0)), 18.0),
    ] {
        let modules = complete(modules, |part| part == Feature::Combat);
        let mut server = TestServer::with_modules(GameMode::Survival, &modules).unwrap();
        server.start();
        let ana = server.join("Ana");
        server.write_options("combat", "safe_fall = 6");
        server.reload_options().unwrap();
        server.fall(ana, 10.0);
        let health = server.player(ana).map(|session| session.health());
        assert_eq!(health, Some(left));
        server.write_options("combat", "safe_fall = \"high\"");
        assert!(server.reload_options().is_err());
    }
}

struct Dress {
    ana: PlayerId,
    leo: PlayerId,
    weapon: Option<Enchantment>,
    armour: Option<Enchantment>,
}

impl Module for Dress {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        let sword = level.item("diamond_sword", 1);
        let shirt = level.item("diamond_chestplate", 1);
        if let (Some(weapon), Some(mut player)) = (self.weapon, level.player(self.ana)) {
            player.set_item(0, sword.map(|sword| sword.enchanted(weapon, 2)));
        }
        if let (Some(armour), Some(mut player)) = (self.armour, level.player(self.leo)) {
            player.set_armour(1, shirt.map(|shirt| shirt.enchanted(armour, 7)));
        }
    }
}

fn dressed(
    weapon: Option<Enchantment>,
    armour: Option<Enchantment>,
) -> (TestServer, PlayerId, PlayerId) {
    let modules = complete(Modules::default(), |part| part == Feature::Combat);
    let (mut server, ana, leo) = opened(&modules);
    let dress = Dress {
        ana,
        leo,
        weapon,
        armour,
    };
    assert_eq!(server.level_mut().install(dress), Ok(()));
    server.start();
    server.select(ana, 0);
    (server, ana, leo)
}

#[test]
fn a_sword_with_fire_aspect_sets_on_fire() {
    let (mut server, ana, leo) = dressed(Some(Enchantment::FireAspect), None);
    server.attack(ana, leo);
    server.tick();
    assert!(server.player(leo).unwrap().pose().burning);
    server.ticks(165);
    assert!(!server.player(leo).unwrap().pose().burning);
}

#[test]
fn thorns_hurt_who_attacks() {
    let (mut server, ana, leo) = dressed(None, Some(Enchantment::Thorns));
    server.attack(ana, leo);
    server.tick();
    let left = health(&server, ana);
    assert!((16.0..=19.0).contains(&left), "{left}");
    assert!(health(&server, leo) < 20.0);
}
