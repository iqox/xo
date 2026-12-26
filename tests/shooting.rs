use std::sync::mpsc::{Receiver, Sender, channel};

use xo_gameplay::projectiles::Projectiles;
use xo_gameplay::{combat, projectiles, with_features};
use xo_player::{
    Control, Damage, Decision, Effect, FIRST_DISPLAY_ID, FIRST_PROJECTILE_ID, Feature, Impact,
    InventoryItems, MAX_PROJECTILE_STAY_TICKS, MAX_PROJECTILES, Module, Modules, PlaySession,
    PlayerId, PlayerView, Projectile,
};
use xo_protocol::{
    ACTOR_FLAG_ON_FIRE, Enchantment, GameMode, GamePacket, INPUT_START_FLYING,
    InventoryTransaction, ItemStack, METADATA_CLOUD_DURATION, METADATA_CLOUD_PARTICLE,
    METADATA_CLOUD_RADIUS, METADATA_CLOUD_RADIUS_ON_PICKUP, METADATA_CLOUD_RADIUS_PER_TICK,
    METADATA_EFFECT_COLOUR, METADATA_FLAGS, METADATA_VARIANT, MetadataValue, WORLD_EVENT_PARTICLE,
    WORLD_EVENT_SPLASH, WORLD_EVENT_WIND_BURST,
};
use xo_testing::{GROUND, SPAWN, TestServer};

struct Dress(PlayerId, Option<Box<InventoryItems>>);

impl Module for Dress {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        if let Some(items) = self.1.take()
            && let Some(mut player) = level.player(self.0)
        {
            for (slot, item) in items.slots.iter().enumerate() {
                player.set_item(slot, item.clone());
            }
            player.set_offhand(items.offhand);
            for (piece, item) in items.armour.iter().enumerate() {
                player.set_armour(piece, item.clone());
            }
        }
    }
}

struct StuckProbe {
    place: [f32; 3],
    velocity: [f32; 3],
    stays: u32,
    launched: bool,
    impacts: Sender<Impact>,
}

impl Module for StuckProbe {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        if std::mem::replace(&mut self.launched, true) {
            return;
        }
        let arrow = Projectile::arrow().stays(self.stays);
        assert!(
            level
                .launch(arrow, None, self.place, self.velocity)
                .is_some()
        );
    }

    fn projectile_hit(&mut self, _: &mut Control<'_, Self>, impact: &Impact) {
        assert_eq!(self.impacts.send(impact.clone()), Ok(()));
    }
}

struct FillLimit(bool);

impl Module for FillLimit {
    type Player = ();

    fn started(&mut self, level: &mut Control<'_, Self>) {
        if std::mem::replace(&mut self.0, true) {
            return;
        }
        let [x, y, z] = SPAWN;
        let place = [x, y + 30.0, z];
        for _ in 0..MAX_PROJECTILES {
            let ball = Projectile::snowball().with_gravity(0.0).with_drag(1.0);
            assert!(level.launch(ball, None, place, [0.0; 3]).is_some());
        }
    }
}

fn server_with(module: Projectiles, mode: GameMode) -> (TestServer, PlayerId, PlayerId) {
    let mut server = match TestServer::new(mode) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    assert_eq!(server.level_mut().install(module), Ok(()));
    server.start();
    let (ana, leo) = (server.join("Ana"), server.join("Leo"));
    server.ticks(10);
    let [x, y, z] = SPAWN;
    server.walk_to(leo, [x, y, z + 5.0]);
    server.ticks(3);
    server.packets(ana);
    server.packets(leo);
    (server, ana, leo)
}

fn item(server: &TestServer, name: &str, count: u16) -> ItemStack {
    match server.level().item(name, count) {
        Some(item) => item,
        None => unreachable!("{name} must exist"),
    }
}

fn dress(server: &mut TestServer, id: PlayerId, items: InventoryItems) {
    assert_eq!(
        server.level_mut().install(Dress(id, Some(Box::new(items)))),
        Ok(())
    );
    server.start();
}

fn held_count(server: &TestServer, id: PlayerId) -> u16 {
    server
        .player(id)
        .and_then(|session| session.inventory().held())
        .map_or(0, |stack| stack.count)
}

fn count_slot(server: &TestServer, id: PlayerId, slot: usize) -> u16 {
    server
        .player(id)
        .and_then(|session| session.inventory().slot(slot))
        .map_or(0, |stack| stack.count)
}

fn total_items(server: &TestServer, id: PlayerId, name: &str) -> u32 {
    let Some(target) = server.level().item(name, 1) else {
        return 0;
    };
    let Some(session) = server.player(id) else {
        return 0;
    };
    let inv = session.inventory();
    let offhand = Some(inv.offhand().stack)
        .filter(|stack| stack.network_id == target.network_id)
        .map_or(0, |stack| u32::from(stack.count));
    inv.count_item(target.network_id) + offhand
}

fn health(server: &TestServer, id: PlayerId) -> f32 {
    server.player(id).map_or(0.0, PlaySession::health)
}

fn release(server: &mut TestServer, id: PlayerId) {
    server.send(
        id,
        GamePacket::InventoryTransaction(InventoryTransaction::ReleaseItem),
    );
}

fn draw_and_release(server: &mut TestServer, id: PlayerId, slot: u8, hold_ticks: u32) {
    server.select(id, slot);
    server.tick();
    server.click_air(id);
    if hold_ticks > 0 {
        server.ticks(hold_ticks);
    }
    release(server, id);
    server.tick();
}

fn removed_projectiles(packets: &[GamePacket]) -> usize {
    packets
        .iter()
        .filter(|packet| {
            matches!(packet, GamePacket::RemoveActor(gone)
                if gone.unique_id.unsigned_abs() >= FIRST_PROJECTILE_ID)
        })
        .count()
}

fn added_variants(packets: &[GamePacket]) -> Vec<(String, Option<&MetadataValue>)> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            GamePacket::AddActor(actor) if actor.runtime_id >= FIRST_PROJECTILE_ID => {
                Some((actor.kind.clone(), actor.metadata.0.get(&METADATA_VARIANT)))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn bow_draws_takes_one_arrow_and_applies_enchantments() {
    let (mut server, ana, leo) = server_with(projectiles::module(), GameMode::Survival);
    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "bow", 1));
    items.slots[1] = Some(
        item(&server, "bow", 1)
            .enchanted(Enchantment::Power, 3)
            .enchanted(Enchantment::Flame, 1)
            .enchanted(Enchantment::Punch, 2)
            .enchanted(Enchantment::Infinity, 1),
    );
    items.slots[5] = Some(item(&server, "arrow", 10));
    let mut tipped = item(&server, "arrow", 1);
    tipped.metadata = 18;
    items.offhand = Some(tipped);
    dress(&mut server, ana, items);

    let before = health(&server, leo);
    draw_and_release(&mut server, ana, 0, 1);
    server.ticks(10);
    assert_eq!(total_items(&server, ana, "arrow"), 11);
    assert_eq!(health(&server, leo), before);

    server.packets(leo);
    draw_and_release(&mut server, ana, 0, 20);
    server.ticks(10);
    assert_eq!(total_items(&server, ana, "arrow"), 10);
    assert!(health(&server, leo) <= before - 6.0);
    assert_eq!(
        server.player(leo).map(|p| p.effect_level(Effect::Slowness)),
        Some(1)
    );
    assert!(
        added_variants(&server.packets(leo))
            .contains(&("minecraft:arrow".to_owned(), Some(&MetadataValue::Int(18))))
    );

    let [x, y, z] = SPAWN;
    server.walk_to(leo, [x + 10.0, y, z + 5.0]);
    let eva = server.join("Eva");
    server.walk_to(eva, [x, y, z + 5.0]);
    server.ticks(3);
    server.packets(eva);
    let before = health(&server, eva);
    draw_and_release(&mut server, ana, 1, 20);
    server.ticks(10);
    assert_eq!(total_items(&server, ana, "arrow"), 10);
    assert!(health(&server, eva) <= before - 10.0 && health(&server, eva) > 0.0);
    let eva_packets = server.packets(eva);
    let burning = eva_packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::SetActorData(data)
                if data.runtime_id == eva
                    && matches!(
                        data.metadata.0.get(&METADATA_FLAGS),
                        Some(MetadataValue::Long(flags))
                            if (flags & (1_i64 << ACTOR_FLAG_ON_FIRE)) != 0
                    )
        )
    });
    assert!(burning);
    let punched = eva_packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::SetActorMotion(motion)
                if motion.runtime_id == eva && motion.velocity[2] > 1.0
        )
    });
    assert!(punched);
}

#[test]
fn a_shot_is_born_at_the_eyes_and_moves_at_once() {
    let (mut server, ana, leo) = server_with(projectiles::module(), GameMode::Survival);
    assert!(server.hold(ana, "ender_pearl", 1));
    server.input(ana, |input| input.pitch = -30.0);
    server.packets(leo);
    server.click_air(ana);
    server.tick();
    let packets = server.packets(leo);
    let born = packets.iter().find_map(|packet| match packet {
        GamePacket::AddActor(actor) if actor.runtime_id >= FIRST_PROJECTILE_ID => {
            Some(actor.position)
        }
        _ => None,
    });
    let moved = packets.iter().find_map(|packet| match packet {
        GamePacket::MoveActorAbsolute(moved) if moved.runtime_id >= FIRST_PROJECTILE_ID => {
            Some(moved.position)
        }
        _ => None,
    });
    let [x, y, z] = SPAWN;
    let Some([born_x, born_y, born_z]) = born else {
        unreachable!("the pearl was not shown");
    };
    assert!((born_x - x).hypot(born_z - z) < 0.01);
    assert!((1.0..2.0).contains(&(born_y - y)));
    assert!(moved.is_some_and(|[_, height, _]| height > born_y));
}

#[test]
fn stuck_arrows_stay_bounded_and_leave_when_their_block_changes() {
    let mut server = match TestServer::new(GameMode::Survival) {
        Ok(server) => server,
        Err(err) => unreachable!("{err}"),
    };
    let ana = server.join("Ana");
    server.ticks(5);
    let (sender, impacts): (Sender<Impact>, Receiver<Impact>) = channel();
    let [x, y, z] = SPAWN;
    let probe = StuckProbe {
        place: [x + 2.0, y + 0.5, z],
        velocity: [0.0, -0.5, 0.0],
        stays: u32::MAX,
        launched: false,
        impacts: sender,
    };
    assert_eq!(server.level_mut().install(probe), Ok(()));
    server.start();
    server.ticks(3);
    server.packets(ana);
    assert!(impacts.try_recv().is_ok());

    server.ticks(MAX_PROJECTILE_STAY_TICKS - 3);
    assert_eq!(removed_projectiles(&server.packets(ana)), 0);
    server.tick();
    assert_eq!(removed_projectiles(&server.packets(ana)), 1);
    assert!(impacts.try_recv().is_err());

    let (mut server, ana, _) = server_with(projectiles::module(), GameMode::Survival);
    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "bow", 1));
    items.slots[1] = Some(item(&server, "arrow", 4));
    dress(&mut server, ana, items);
    server.input(ana, |input| input.pitch = 90.0);
    server.packets(ana);
    draw_and_release(&mut server, ana, 0, 20);
    server.ticks(5);
    assert_eq!(removed_projectiles(&server.packets(ana)), 0);
    let under = [x.floor() as i32, GROUND, z.floor() as i32];
    server.console(&format!(
        "fill {} {} {} {} {} {} air",
        under[0], under[1], under[2], under[0], under[1], under[2]
    ));
    assert_eq!(server.block_at(under), Some("minecraft:air"));
    server.ticks(3);
    assert_eq!(removed_projectiles(&server.packets(ana)), 1);
}

#[test]
fn crossbow_charges_fires_and_supports_multishot() {
    let (mut server, ana, leo) = server_with(projectiles::module(), GameMode::Survival);
    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "crossbow", 1));
    items.slots[1] = Some(
        item(&server, "crossbow", 1)
            .enchanted(Enchantment::QuickCharge, 3)
            .enchanted(Enchantment::Multishot, 1),
    );
    items.slots[2] = Some(item(&server, "arrow", 5));
    dress(&mut server, ana, items);

    draw_and_release(&mut server, ana, 0, 10);
    assert_eq!(count_slot(&server, ana, 2), 5);
    assert!(
        server
            .player(ana)
            .and_then(|p| p.inventory().slot(0))
            .and_then(ItemStack::charged)
            .is_none()
    );

    draw_and_release(&mut server, ana, 0, 25);
    assert_eq!(count_slot(&server, ana, 2), 4);
    assert!(
        server
            .player(ana)
            .and_then(|p| p.inventory().slot(0))
            .and_then(ItemStack::charged)
            .is_some()
    );

    let before = health(&server, leo);
    server.click_air(ana);
    server.ticks(10);
    assert!(health(&server, leo) < before);
    assert!(
        server
            .player(ana)
            .and_then(|p| p.inventory().slot(0))
            .and_then(ItemStack::charged)
            .is_none()
    );

    draw_and_release(&mut server, ana, 1, 10);
    assert_eq!(count_slot(&server, ana, 2), 3);
    server.packets(leo);
    server.click_air(ana);
    server.ticks(5);
    let arrows = added_variants(&server.packets(leo))
        .into_iter()
        .filter(|(kind, _)| kind == "minecraft:arrow")
        .count();
    assert_eq!(arrows, 3);
}

#[test]
fn trident_comes_back_keeping_enchantments_and_custom_name() {
    let (mut server, ana, leo) = server_with(projectiles::module(), GameMode::Survival);
    let storm = item(&server, "trident", 1)
        .named("Storm")
        .enchanted(Enchantment::Loyalty, 3)
        .enchanted(Enchantment::Impaling, 5);
    let mut items = InventoryItems::default();
    items.slots[0] = Some(storm.clone());
    dress(&mut server, ana, items);

    draw_and_release(&mut server, ana, 0, 5);
    assert_eq!(count_slot(&server, ana, 0), 1);

    let before = health(&server, leo);
    draw_and_release(&mut server, ana, 0, 10);
    assert_eq!(count_slot(&server, ana, 0), 0);
    server.ticks(10);
    assert!(health(&server, leo) <= before - 8.0);
    let returned = server
        .player(ana)
        .and_then(|p| p.inventory().slot(0))
        .cloned();
    assert_eq!(
        returned.as_ref().and_then(ItemStack::custom_name),
        Some("Storm")
    );
    assert_eq!(
        returned
            .as_ref()
            .map(|s| s.enchantment_level(Enchantment::Loyalty)),
        Some(3)
    );
    assert_eq!(
        returned
            .as_ref()
            .map(|s| s.enchantment_level(Enchantment::Impaling)),
        Some(5)
    );
}

#[test]
fn ender_pearl_hurts_and_cools_down_according_to_settings() {
    let (mut server, ana, _) = server_with(projectiles::module(), GameMode::Survival);
    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "ender_pearl", 4));
    dress(&mut server, ana, items);

    server.input(ana, |input| input.yaw = 180.0);
    server.select(ana, 0);
    server.tick();
    server.click_air(ana);
    server.ticks(2);
    assert_eq!(count_slot(&server, ana, 0), 3);
    server.click_air(ana);
    server.ticks(25);
    assert_eq!(count_slot(&server, ana, 0), 3);
    assert!(
        server
            .player(ana)
            .is_some_and(|p| p.position()[2] < SPAWN[2] - 8.0)
    );
    assert_eq!(health(&server, ana), 15.0);

    server.click_air(ana);
    server.ticks(25);
    assert_eq!(count_slot(&server, ana, 0), 2);
    assert_eq!(health(&server, ana), 10.0);

    let custom = Projectiles::default().pearl_damage(0.0).pearl_cooldown(0);
    let (mut server, ana, _) = server_with(custom, GameMode::Survival);
    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "ender_pearl", 4));
    dress(&mut server, ana, items);
    server.select(ana, 0);
    server.tick();
    server.click_air(ana);
    server.ticks(3);
    server.click_air(ana);
    server.ticks(25);
    assert_eq!(count_slot(&server, ana, 0), 2);
    assert_eq!(health(&server, ana), 20.0);
}

#[test]
fn pearl_into_a_wall_and_into_an_unloaded_column() {
    let (mut server, ana, _) = server_with(projectiles::module(), GameMode::Survival);
    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "ender_pearl", 4));
    dress(&mut server, ana, items);
    server.console("fill 0 64 3 0 67 3 stone");
    server.ticks(2);
    server.select(ana, 0);
    server.tick();
    server.click_air(ana);
    server.ticks(10);
    let pos = server.player(ana).map(PlaySession::position);
    assert!(
        pos.is_some_and(|[_, _, z]| (z - 2.65).abs() < 0.05),
        "{pos:?}"
    );
    assert_eq!(count_slot(&server, ana, 0), 3);

    server.console("tp Ana 0 200 0");
    server.ticks(20);
    server.input(ana, |input| {
        input.pitch = 0.0;
        input.yaw = -90.0;
    });
    server.tick();
    let before_health = health(&server, ana);
    server.click_air(ana);
    server.tick();
    assert_eq!(count_slot(&server, ana, 0), 2);
    server.ticks(120);
    let pos = server.player(ana).map(PlaySession::position);
    assert!(pos.is_some_and(|[x, _, _]| x.abs() < 1.0), "{pos:?}");
    assert_eq!(health(&server, ana), before_health);
}

#[test]
fn death_and_disconnection_while_pearl_or_trident_flies() {
    let (mut server, ana, _) = server_with(projectiles::module(), GameMode::Survival);
    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "ender_pearl", 2));
    dress(&mut server, ana, items);

    server.input(ana, |input| {
        input.pitch = -75.0;
        input.yaw = 180.0;
    });
    server.select(ana, 0);
    server.tick();
    server.click_air(ana);
    server.tick();
    assert_eq!(count_slot(&server, ana, 0), 1);
    server.console("kill Ana");
    server.ticks(5);
    server.respawn(ana);
    server.ticks(115);
    let pos = server.player(ana).map(PlaySession::position);
    assert!(
        pos.is_some_and(|[_, _, z]| (z - SPAWN[2]).abs() < 1.0),
        "{pos:?}"
    );
    assert_eq!(health(&server, ana), 20.0);

    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "trident", 1).named("Tide"));
    dress(&mut server, ana, items);
    server.input(ana, |input| {
        input.pitch = -75.0;
        input.yaw = 180.0;
    });
    draw_and_release(&mut server, ana, 0, 10);
    assert_eq!(count_slot(&server, ana, 0), 0);
    server.console("kill Ana");
    server.ticks(120);
    server.respawn(ana);
    server.ticks(5);
    assert_eq!(total_items(&server, ana, "trident"), 0);
    let dropped_names: Vec<_> = server
        .level()
        .dropped_items()
        .iter()
        .filter_map(|(_, item)| item.stack().custom_name().map(str::to_owned))
        .collect();
    assert_eq!(dropped_names, ["Tide"]);

    let (mut server, ana, leo) = server_with(projectiles::module(), GameMode::Survival);
    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "ender_pearl", 1));
    items.slots[1] = Some(item(&server, "trident", 1).named("Wave"));
    dress(&mut server, ana, items);
    server.input(ana, |input| {
        input.pitch = -75.0;
        input.yaw = 180.0;
    });
    server.select(ana, 0);
    server.tick();
    server.click_air(ana);
    server.tick();
    assert_eq!(count_slot(&server, ana, 0), 0);
    draw_and_release(&mut server, ana, 1, 10);
    assert_eq!(count_slot(&server, ana, 1), 0);
    server.leave(ana);
    server.ticks(120);
    let dropped_names: Vec<_> = server
        .level()
        .dropped_items()
        .iter()
        .filter_map(|(_, item)| item.stack().custom_name().map(str::to_owned))
        .collect();
    assert_eq!(dropped_names, ["Wave"]);
    assert_eq!(health(&server, leo), 20.0);
}

#[test]
fn full_inventory_when_trident_returns() {
    let (mut server, ana, _) = server_with(projectiles::module(), GameMode::Survival);
    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "trident", 1).named("Anchor"));
    let stone = item(&server, "stone", 64);
    for slot in items.slots.iter_mut().skip(1) {
        *slot = Some(stone.clone());
    }
    dress(&mut server, ana, items);

    server.input(ana, |input| {
        input.pitch = -75.0;
        input.yaw = 180.0;
    });
    draw_and_release(&mut server, ana, 0, 10);
    server.console("give Ana dirt 1");
    server.ticks(120);
    assert_eq!(total_items(&server, ana, "trident"), 0);
    let dropped_names: Vec<_> = server
        .level()
        .dropped_items()
        .iter()
        .filter_map(|(_, item)| item.stack().custom_name().map(str::to_owned))
        .collect();
    assert_eq!(dropped_names, ["Anchor"]);
}

#[test]
fn world_change_while_pearl_or_trident_flies() {
    let (mut server, ana, _) = server_with(projectiles::module(), GameMode::Survival);
    let added = server.add_world_with("arena", GameMode::Survival, |level| {
        level.install(projectiles::module())
    });
    assert!(added.is_ok());

    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "ender_pearl", 1));
    items.slots[1] = Some(item(&server, "trident", 1).named("Horizon"));
    dress(&mut server, ana, items);

    server.input(ana, |input| {
        input.pitch = -75.0;
        input.yaw = 180.0;
    });
    server.select(ana, 0);
    server.tick();
    server.click_air(ana);
    server.tick();
    assert_eq!(count_slot(&server, ana, 0), 0);
    draw_and_release(&mut server, ana, 1, 10);
    assert_eq!(count_slot(&server, ana, 1), 0);
    server.console("world tp arena Ana");
    server.ticks(120);

    assert_eq!(server.whereabouts(ana), Some("arena"));
    assert_eq!(server.player(ana).map(PlaySession::position), Some(SPAWN));
    assert_eq!(health(&server, ana), 20.0);
    assert_eq!(total_items(&server, ana, "trident"), 0);
    let dropped_names: Vec<_> = server
        .level()
        .dropped_items()
        .iter()
        .filter_map(|(_, item)| item.stack().custom_name().map(str::to_owned))
        .collect();
    assert_eq!(dropped_names, ["Horizon"]);
}

#[test]
fn full_projectile_limit_takes_nothing_from_inventory() {
    let (mut server, ana, _) = server_with(projectiles::module(), GameMode::Survival);
    assert_eq!(server.level_mut().install(FillLimit(false)), Ok(()));
    server.start();

    let pearl_id = item(&server, "ender_pearl", 1).network_id;
    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "ender_pearl", 4));
    items.slots[1] = Some(item(&server, "splash_potion", 1));
    items.slots[2] = Some(item(&server, "trident", 1).named("Safe"));
    items.slots[3] = Some(item(&server, "bow", 1));
    items.slots[4] = Some(item(&server, "crossbow", 1).charged_with("minecraft:arrow", 0));
    items.slots[5] = Some(item(&server, "arrow", 10));
    dress(&mut server, ana, items);

    server.select(ana, 0);
    server.tick();
    server.click_air(ana);
    server.tick();
    assert_eq!(count_slot(&server, ana, 0), 4);
    assert!(
        server
            .player(ana)
            .is_some_and(|p| !p.is_cooling_down(pearl_id))
    );

    server.select(ana, 1);
    server.tick();
    server.click_air(ana);
    server.tick();
    assert_eq!(count_slot(&server, ana, 1), 1);

    draw_and_release(&mut server, ana, 2, 10);
    assert_eq!(count_slot(&server, ana, 2), 1);

    draw_and_release(&mut server, ana, 3, 20);
    assert_eq!(count_slot(&server, ana, 5), 10);

    server.select(ana, 4);
    server.tick();
    server.click_air(ana);
    server.tick();
    assert!(
        server
            .player(ana)
            .and_then(|p| p.inventory().slot(4))
            .and_then(ItemStack::charged)
            .is_some()
    );
}

#[test]
fn creative_mode_keeps_items_and_never_duplicates_trident() {
    let (mut server, ana, _) = server_with(projectiles::module(), GameMode::Creative);
    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "bow", 1));
    items.slots[1] = Some(item(&server, "crossbow", 1));
    items.slots[2] = Some(item(&server, "trident", 1).named("Solo"));
    items.slots[3] = Some(item(&server, "ender_pearl", 2));
    items.slots[4] = Some(item(&server, "splash_potion", 1));
    dress(&mut server, ana, items);

    draw_and_release(&mut server, ana, 0, 20);
    draw_and_release(&mut server, ana, 1, 25);
    assert!(
        server
            .player(ana)
            .and_then(|p| p.inventory().slot(1))
            .and_then(ItemStack::charged)
            .is_some()
    );
    server.click_air(ana);
    server.tick();

    server.input(ana, |input| input.pitch = 90.0);
    draw_and_release(&mut server, ana, 2, 10);
    server.ticks(10);
    assert_eq!(count_slot(&server, ana, 2), 1);
    assert_eq!(server.level().dropped_items().iter().count(), 0);

    server.select(ana, 3);
    server.tick();
    server.click_air(ana);
    server.ticks(5);
    assert_eq!(count_slot(&server, ana, 3), 2);
    assert_eq!(health(&server, ana), 20.0);

    server.select(ana, 4);
    server.tick();
    server.click_air(ana);
    server.ticks(5);
    assert_eq!(count_slot(&server, ana, 4), 1);
}

#[test]
fn splash_potions_colour_particle_and_apply_area_effects() {
    let (mut server, ana, leo) = server_with(projectiles::module(), GameMode::Survival);
    let eva = server.join("Eva");
    let [x, y, z] = SPAWN;
    server.walk_to(eva, [x, y, z + 12.0]);
    server.ticks(3);

    let mut swiftness = item(&server, "splash_potion", 1);
    swiftness.metadata = 14;
    let mut harming = item(&server, "splash_potion", 1);
    harming.metadata = 23;
    let mut healing = item(&server, "splash_potion", 1);
    healing.metadata = 21;

    let mut items = InventoryItems::default();
    items.slots[0] = Some(swiftness);
    items.slots[1] = Some(harming);
    items.slots[2] = Some(healing);
    dress(&mut server, ana, items);

    server.packets(leo);
    server.select(ana, 0);
    server.tick();
    server.click_air(ana);
    server.ticks(15);
    assert_eq!(count_slot(&server, ana, 0), 0);
    assert_eq!(
        server.player(leo).map(|p| p.effect_level(Effect::Speed)),
        Some(1)
    );
    assert_eq!(
        server.player(eva).map(|p| p.effect_level(Effect::Speed)),
        Some(0)
    );
    let packets = server.packets(leo);
    assert!(added_variants(&packets).contains(&(
        "minecraft:splash_potion".to_owned(),
        Some(&MetadataValue::Int(14))
    )));
    let swiftness_colour = i32::from_be_bytes([u8::MAX, 124, 175, 198]);
    assert!(packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::WorldEvent(event)
                if event.event == WORLD_EVENT_SPLASH && event.data == swiftness_colour
        )
    }));

    server.select(ana, 1);
    server.tick();
    server.click_air(ana);
    server.ticks(15);
    assert!(health(&server, leo) < 20.0);
    assert_eq!(health(&server, eva), 20.0);

    let hurt = health(&server, leo);
    server.select(ana, 2);
    server.tick();
    server.click_air(ana);
    server.ticks(15);
    assert!(health(&server, leo) > hurt);
}

struct Shield;

impl Module for Shield {
    type Player = ();

    fn may_hurt(
        &mut self,
        _: &mut PlayerView<'_, ()>,
        _: Option<&mut PlayerView<'_, ()>>,
        _: &mut Damage,
    ) -> Decision {
        Decision::refuse("")
    }
}

fn is_pushed(packets: &[GamePacket], id: PlayerId) -> bool {
    packets.iter().any(|packet| {
        matches!(packet, GamePacket::SetActorMotion(motion)
            if motion.runtime_id == id && motion.velocity[2] > 0.0)
    })
}

#[test]
fn snowballs_and_eggs_push_without_hurting_and_break_in_pieces() {
    let (mut server, ana, leo) = server_with(projectiles::module(), GameMode::Survival);
    let egg = item(&server, "egg", 1);
    for (name, particle, data) in [("snowball", 15, 0), ("egg", 14, egg.network_id << 16)] {
        assert!(server.hold(ana, name, 3));
        server.tick();
        server.packets(leo);
        server.click_air(ana);
        server.ticks(15);
        assert_eq!(count_slot(&server, ana, 0), 2, "{name}");
        assert_eq!(health(&server, leo), 20.0, "{name}");
        let packets = server.packets(leo);
        assert!(is_pushed(&packets, leo), "{name}");
        let pieces = packets.iter().filter(|packet| {
            matches!(packet, GamePacket::WorldEvent(event)
                if event.event == WORLD_EVENT_PARTICLE | particle && event.data == data)
        });
        assert_eq!(pieces.count(), 6, "{name}");
    }
}

#[test]
fn a_refused_shot_does_not_push() {
    let (mut server, ana, leo) = server_with(projectiles::module(), GameMode::Survival);
    assert_eq!(server.level_mut().install(Shield), Ok(()));
    server.start();
    assert!(server.hold(ana, "snowball", 1));
    server.tick();
    server.click_air(ana);
    server.ticks(15);
    assert_eq!(count_slot(&server, ana, 0), 0);
    assert!(!is_pushed(&server.packets(leo), leo));
}

#[test]
fn opening_a_chest_keeps_the_pearl_in_the_hand() {
    let (mut server, ana, _) = server_with(projectiles::module(), GameMode::Survival);
    server.console("fill 2 64 0 2 64 0 chest");
    for name in [
        "ender_pearl",
        "experience_bottle",
        "wind_charge",
        "lingering_potion",
    ] {
        assert!(server.hold(ana, name, 1), "{name}");
        let before = held_count(&server, ana);
        assert_eq!(before, 1, "{name}");
        server.tick();
        server.click_block(ana, [2, 64, 0]);
        server.ticks(3);
        assert_eq!(held_count(&server, ana), before, "{name}");
        server.close_window(ana);
        server.ticks(12);
    }
    server.click_block(ana, [2, 63, 2]);
    server.ticks(3);
    assert_eq!(held_count(&server, ana), 0);
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn xp_points(session: &PlaySession) -> u32 {
    let exp = session.experience();
    let (base, next) = if exp.level == 0 { (0, 7.0) } else { (7, 9.0) };
    base + (exp.progress * next).round() as u32
}

#[test]
fn experience_bottle_awards_nearest_survival_player_within_range() {
    let (mut server, ana, leo) = server_with(projectiles::module(), GameMode::Survival);
    let eva = server.join("Eva");
    let [x, y, z] = SPAWN;
    server.walk_to(eva, [x, y, z + 15.0]);
    server.ticks(3);

    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "experience_bottle", 3));
    dress(&mut server, ana, items);

    server.packets(leo);
    server.select(ana, 0);
    server.tick();
    server.click_air(ana);
    server.ticks(20);

    assert_eq!(count_slot(&server, ana, 0), 2);
    let leo_xp = server.player(leo).map_or(0, xp_points);
    assert!((3..=11).contains(&leo_xp), "{leo_xp}");
    assert_eq!(server.player(eva).map_or(0, xp_points), 0);
    assert_eq!(server.player(ana).map_or(0, xp_points), 0);

    let packets = server.packets(leo);
    assert!(
        added_variants(&packets)
            .iter()
            .any(|(kind, _)| kind == "minecraft:xp_bottle")
    );
    let blue = i32::from_be_bytes([u8::MAX, 0x38, 0x5d, 0xc6]);
    assert!(packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::WorldEvent(event)
                if event.event == WORLD_EVENT_SPLASH && event.data == blue
        )
    }));
    assert!(packets.iter().any(|packet| {
        matches!(packet, GamePacket::PlaySound(sound) if sound.name == "random.glass")
    }));

    let (mut creative, c_ana, _) = server_with(projectiles::module(), GameMode::Creative);
    assert!(creative.hold(c_ana, "experience_bottle", 2));
    creative.tick();
    creative.click_air(c_ana);
    creative.ticks(15);
    assert_eq!(count_slot(&creative, c_ana, 0), 2);
    assert_eq!(creative.player(c_ana).map_or(0, xp_points), 0);
}

#[test]
fn experience_bottle_gives_nothing_when_experience_feature_is_off() {
    let mut setup = Modules::default().prepare().unwrap();
    let modules = with_features(Modules::default(), &mut setup, |feature| {
        feature != Feature::Experience
    })
    .unwrap();
    let mut server = TestServer::with_modules(GameMode::Survival, &modules).unwrap();
    server.start();
    let ana = server.join("Ana");
    server.ticks(10);
    assert!(server.hold(ana, "experience_bottle", 2));
    server.input(ana, |input| input.pitch = 90.0);
    server.tick();
    server.click_air(ana);
    server.ticks(10);
    assert_eq!(count_slot(&server, ana, 0), 1);
    assert_eq!(server.player(ana).map_or(0, xp_points), 0);
}

#[test]
fn wind_charge_cools_down_hurts_pushes_and_resets_fall() {
    let (mut server, ana, leo) = server_with(projectiles::module(), GameMode::Survival);
    let [x, y, z] = SPAWN;
    server.walk_to(leo, [x, y, z + 3.0]);
    let eva = server.join("Eva");
    server.walk_to(eva, [x, y, z + 15.0]);
    server.ticks(3);

    let mut items = InventoryItems::default();
    items.slots[0] = Some(item(&server, "wind_charge", 4));
    dress(&mut server, ana, items);

    let charge_id = item(&server, "wind_charge", 1).network_id;
    server.packets(ana);
    server.packets(leo);
    server.packets(eva);
    server.select(ana, 0);
    server.tick();
    server.click_air(ana);
    server.tick();
    assert_eq!(count_slot(&server, ana, 0), 3);
    assert!(
        server
            .player(ana)
            .is_some_and(|p| p.is_cooling_down(charge_id))
    );
    server.click_air(ana);
    server.tick();
    assert_eq!(count_slot(&server, ana, 0), 3);

    let ana_packets = server.packets(ana);
    assert!(ana_packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::ItemCooldown(cd) if cd.category == "wind_charge" && cd.ticks == 10
        )
    }));

    server.ticks(10);
    assert_eq!(health(&server, leo), 19.0);
    assert_eq!(health(&server, eva), 20.0);
    let leo_packets = server.packets(leo);
    assert!(
        added_variants(&leo_packets)
            .iter()
            .any(|(kind, _)| kind == "minecraft:wind_charge_projectile")
    );
    assert!(is_pushed(&leo_packets, leo));
    assert!(leo_packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::WorldEvent(event) if event.event == WORLD_EVENT_WIND_BURST
        )
    }));
    assert!(leo_packets.iter().any(|packet| {
        matches!(packet, GamePacket::PlaySound(s) if s.name == "wind_charge.burst")
    }));
    assert!(!is_pushed(&server.packets(eva), eva));

    server.walk_to(ana, [x, y + 10.0, z]);
    server.walk_to(ana, [x, y + 1.5, z]);
    assert!(
        server
            .player(ana)
            .is_some_and(|p| p.fallen_distance() > 7.0)
    );
    server.input(ana, |input| input.pitch = 90.0);
    server.tick();
    server.packets(ana);
    server.click_air(ana);
    server.ticks(5);
    assert_eq!(count_slot(&server, ana, 0), 2);
    let ana_packets = server.packets(ana);
    assert!(ana_packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::SetActorMotion(motion)
                if motion.runtime_id == ana && motion.velocity[1] > 0.0
        )
    }));
    server.walk_to(ana, [x, y, z]);
    assert_eq!(health(&server, ana), 20.0);

    let (mut creative, c_ana, _) = server_with(projectiles::module(), GameMode::Creative);
    assert!(creative.hold(c_ana, "wind_charge", 2));
    creative.input(c_ana, |input| input.pitch = 90.0);
    creative.press(c_ana, INPUT_START_FLYING);
    creative.tick();
    creative.packets(c_ana);
    creative.click_air(c_ana);
    creative.ticks(5);
    assert_eq!(count_slot(&creative, c_ana, 0), 2);
    assert!(!creative.packets(c_ana).iter().any(|packet| {
        matches!(packet, GamePacket::SetActorMotion(m) if m.runtime_id == c_ana)
    }));

    let (mut shielded, s_ana, s_leo) = server_with(projectiles::module(), GameMode::Survival);
    assert_eq!(shielded.level_mut().install(Shield), Ok(()));
    shielded.start();
    assert!(shielded.hold(s_ana, "wind_charge", 1));
    shielded.tick();
    shielded.click_air(s_ana);
    shielded.ticks(10);
    assert_eq!(health(&shielded, s_leo), 20.0);
}

#[test]
fn wind_charge_push_is_blocked_by_walls() {
    let (mut server, ana, leo) = server_with(projectiles::module(), GameMode::Survival);
    let [x, y, z] = SPAWN;
    server.walk_to(leo, [x, y, z + 2.0]);
    server.ticks(2);
    server.console("fill 0 64 1 0 66 1 stone");
    server.ticks(2);
    assert!(server.hold(ana, "wind_charge", 1));
    server.tick();
    server.packets(leo);
    server.click_air(ana);
    server.ticks(10);
    assert_eq!(health(&server, leo), 20.0);
    assert!(!is_pushed(&server.packets(leo), leo));
}

#[test]
fn lingering_potion_shrinks_reapplies_after_40_ticks_shows_late_and_ends() {
    let (mut server, ana, leo) = server_with(projectiles::module(), GameMode::Survival);
    let eva = server.join("Eva");
    let [x, y, z] = SPAWN;
    server.walk_to(leo, [x, y, z + 2.3]);
    server.walk_to(eva, [x, y, z + 15.0]);
    server.ticks(3);

    let mut swiftness = item(&server, "lingering_potion", 1);
    swiftness.metadata = 14;
    let mut healing = item(&server, "lingering_potion", 1);
    healing.metadata = 21;
    let mut harming = item(&server, "lingering_potion", 1);
    harming.metadata = 23;

    let mut items = InventoryItems::default();
    items.slots[0] = Some(swiftness);
    items.slots[1] = Some(harming.clone());
    items.slots[2] = Some(healing);
    dress(&mut server, ana, items);

    server.input(ana, |input| input.pitch = 30.0);
    server.select(ana, 0);
    server.tick();
    server.packets(leo);
    server.click_air(ana);
    server.ticks(6);
    assert_eq!(count_slot(&server, ana, 0), 0);
    server.walk_to(ana, [x, y, z - 8.0]);

    let packets = server.packets(leo);
    assert!(added_variants(&packets).contains(&(
        "minecraft:lingering_potion".to_owned(),
        Some(&MetadataValue::Int(14))
    )));
    let cloud = packets.iter().find_map(|packet| match packet {
        GamePacket::AddActor(actor) if actor.kind == "minecraft:area_effect_cloud" => Some(actor),
        _ => None,
    });
    assert!(cloud.is_some_and(|cloud| {
        cloud.metadata.0.get(&METADATA_CLOUD_RADIUS) == Some(&MetadataValue::Float(3.0))
            && cloud.metadata.0.contains_key(&METADATA_EFFECT_COLOUR)
            && cloud.metadata.0.contains_key(&METADATA_CLOUD_PARTICLE)
            && cloud.metadata.0.get(&METADATA_CLOUD_DURATION) == Some(&MetadataValue::Int(i32::MAX))
            && cloud.metadata.0.get(&METADATA_CLOUD_RADIUS_PER_TICK)
                == Some(&MetadataValue::Float(0.0))
            && cloud.metadata.0.get(&METADATA_CLOUD_RADIUS_ON_PICKUP)
                == Some(&MetadataValue::Float(0.0))
    }));
    let cloud_id = cloud.map(|c| c.runtime_id).unwrap();
    assert_eq!(
        server.player(leo).map(|p| p.effect_level(Effect::Speed)),
        Some(0)
    );

    server.ticks(10);
    let speed = server.player(leo).and_then(|p| p.effect(Effect::Speed));
    assert!(
        speed.is_some_and(|s| s.level == 1 && (880..=900).contains(&s.ticks)),
        "{speed:?}"
    );
    assert_eq!(
        server.player(eva).map(|p| p.effect_level(Effect::Speed)),
        Some(0)
    );
    let resized = server
        .packets(leo)
        .into_iter()
        .find_map(|packet| match packet {
            GamePacket::SetActorData(data) if data.runtime_id == cloud_id => {
                match data.metadata.0.get(&METADATA_CLOUD_RADIUS) {
                    Some(MetadataValue::Float(radius)) => Some(*radius),
                    _ => None,
                }
            }
            _ => None,
        });
    assert!(resized.is_some_and(|r| r < 2.55), "{resized:?}");

    let bea = server.join("Bea");
    server.ticks(3);
    let bea_packets = server.packets(bea);
    server.walk_to(bea, [x, y, z - 15.0]);
    assert!(bea_packets.iter().any(|packet| {
        matches!(
            packet,
            GamePacket::AddActor(actor)
                if actor.runtime_id == cloud_id && actor.kind == "minecraft:area_effect_cloud"
        )
    }));

    server.ticks(25);
    let before_reapply = server
        .player(leo)
        .and_then(|p| p.effect(Effect::Speed))
        .map(|s| s.ticks)
        .unwrap_or(0);
    server.ticks(15);
    let after_reapply = server
        .player(leo)
        .and_then(|p| p.effect(Effect::Speed))
        .map(|s| s.ticks)
        .unwrap_or(0);
    assert!(
        after_reapply > before_reapply,
        "{before_reapply} -> {after_reapply}"
    );

    server.packets(leo);
    server.ticks(400);
    assert!(server.packets(leo).iter().any(|packet| {
        matches!(
            packet,
            GamePacket::RemoveActor(gone) if gone.unique_id.unsigned_abs() == cloud_id
        )
    }));

    server.walk_to(ana, [x, y, z]);
    server.select(ana, 1);
    server.tick();
    server.click_air(ana);
    server.ticks(20);
    assert_eq!(health(&server, leo), 17.0);

    server.select(ana, 2);
    server.tick();
    server.click_air(ana);
    server.ticks(20);
    assert_eq!(health(&server, leo), 19.0);

    let (mut creative, c_ana, _) = server_with(projectiles::module(), GameMode::Creative);
    let potion = item(&creative, "lingering_potion", 1);
    let mut c_items = InventoryItems::default();
    c_items.slots[0] = Some(potion);
    dress(&mut creative, c_ana, c_items);
    creative.input(c_ana, |input| input.pitch = 90.0);
    creative.select(c_ana, 0);
    creative.tick();
    creative.packets(c_ana);
    for _ in 0..65 {
        creative.click_air(c_ana);
        creative.ticks(3);
    }
    creative.ticks(5);
    assert_eq!(count_slot(&creative, c_ana, 0), 1);
    let c_packets = creative.packets(c_ana);
    let spawned_clouds = c_packets
        .iter()
        .filter(|packet| matches!(packet, GamePacket::AddActor(a) if a.kind == "minecraft:area_effect_cloud"))
        .count();
    let removed_clouds = c_packets
        .iter()
        .filter(|packet| matches!(packet, GamePacket::RemoveActor(g) if g.unique_id.unsigned_abs() >= FIRST_DISPLAY_ID))
        .count();
    assert_eq!(spawned_clouds, 65);
    assert_eq!(removed_clouds, 1);

    let (mut shielded, s_ana, s_leo) = server_with(projectiles::module(), GameMode::Survival);
    assert_eq!(shielded.level_mut().install(Shield), Ok(()));
    shielded.start();
    let [sx, sy, sz] = SPAWN;
    shielded.walk_to(s_leo, [sx, sy, sz + 2.3]);
    let mut s_items = InventoryItems::default();
    s_items.slots[0] = Some(harming);
    dress(&mut shielded, s_ana, s_items);
    shielded.input(s_ana, |input| input.pitch = 30.0);
    shielded.select(s_ana, 0);
    shielded.tick();
    shielded.click_air(s_ana);
    shielded.ticks(20);
    assert_eq!(health(&shielded, s_leo), 20.0);
}

#[test]
fn the_wind_only_forgives_the_fall_above_the_place_of_the_push() {
    let (mut server, ana, _) = server_with(projectiles::module(), GameMode::Survival);
    assert_eq!(server.level_mut().install(combat::module()), Ok(()));
    server.start();
    let [x, floor, z] = server.player(ana).unwrap().position();
    let lift = |server: &mut TestServer| {
        assert!(server.hold(ana, "wind_charge", 1));
        server.input(ana, |input| input.pitch = 90.0);
        server.tick();
        server.click_air(ana);
        server.ticks(3);
        for height in 1..=7_u8 {
            server.walk_to(ana, [x, floor + f32::from(height), z]);
        }
    };
    lift(&mut server);
    for height in (0..7_u8).rev() {
        server.walk_to(ana, [x, floor + f32::from(height), z]);
    }
    assert_eq!(health(&server, ana), 20.0);
    for _ in 0..60 {
        server.walk_to(ana, [x, floor, z]);
    }
    server.fall(ana, 7.0);
    assert!(health(&server, ana) < 20.0);
}
