use xo_contract::{Event, MAX_BLOCK_POSITIONS, Verdict};
use xo_player::{
    BlockBreak, BlockPlacement, ChatLine, Control, Damage, Death, Decision, Impact, ItemStack,
    Level, Owner, PlayerId, PlayerProfile, PlayerView, Struck, Terrain,
};

use crate::blocks;
use crate::check::{NAMESPACE, is_valid_world_pos};
use crate::running::RunningPlugin;
use crate::shelf::Shelf;

impl RunningPlugin {
    pub(crate) fn joined(&mut self, level: &mut Control<'_, Shelf>, player: PlayerId) {
        if self.hears("join") {
            self.tell(level, "join", Event::Join { player });
        }
    }

    pub(crate) fn left(
        &mut self,
        level: &mut Control<'_, Shelf>,
        player: PlayerId,
        profile: &PlayerProfile,
    ) {
        self.last_block.remove(&player);
        self.forget(player);
        self.close_open_menu(level, player);
        self.ledger.bots.remove(&player);
        if self.hears("leave") {
            let name = profile.name.clone();
            let owner = (!Level::is_puppet(player)).then(|| Owner::Player(profile.account()));
            self.ledger.departing = owner.map(|owner| (player, owner));
            self.tell(level, "leave", Event::Leave { player, name });
            self.ledger.departing = None;
        }
    }

    pub(crate) fn moved(
        &mut self,
        level: &mut Control<'_, Shelf>,
        player: PlayerId,
        from: [f32; 3],
    ) {
        if !self.hears("moved") {
            return;
        }
        let Some(position) = level.position(player) else {
            return;
        };
        let block = block_of(position);
        let previous = self
            .last_block
            .get(&player)
            .copied()
            .unwrap_or_else(|| block_of(from));
        if block == previous {
            return;
        }
        self.last_block.insert(player, block);
        self.tell(level, "moved", Event::Moved { player, position });
    }

    pub(crate) fn died(&mut self, level: &mut Control<'_, Shelf>, player: PlayerId, death: &Death) {
        if self.hears("death") {
            let killer = death.killer;
            self.tell(level, "death", Event::Death { player, killer });
        }
    }

    pub(crate) fn respawned(&mut self, level: &mut Control<'_, Shelf>, player: PlayerId) {
        if self.hears("respawn") {
            self.tell(level, "respawn", Event::Respawn { player });
        }
    }

    pub(crate) fn swung(&mut self, level: &mut Control<'_, Shelf>, player: PlayerId) {
        if self.hears("swing") {
            self.tell(level, "swing", Event::Swing { player });
        }
    }

    pub(crate) fn was_hurt(
        &mut self,
        level: &mut Control<'_, Shelf>,
        player: PlayerId,
        damage: &Damage,
    ) {
        if self.hears("was_hurt") {
            let attacker = damage
                .cause
                .attacker()
                .filter(|attacker| *attacker != player);
            self.tell(
                level,
                "was_hurt",
                Event::WasHurt {
                    player,
                    attacker,
                    amount: damage.amount,
                },
            );
        }
    }

    pub(crate) fn used_item(&mut self, level: &mut Control<'_, Shelf>, player: PlayerId) {
        if !self.hears("use_item") {
            return;
        }
        let shared: &Level = level;
        let held = shared
            .player(player)
            .and_then(|session| session.inventory().held());
        if let Some(item) = held.and_then(|stack| name_of(shared, stack)) {
            self.tell(level, "use_item", Event::UseItem { player, item });
        }
    }

    pub(crate) fn released(
        &mut self,
        level: &mut Control<'_, Shelf>,
        player: PlayerId,
        stack: &ItemStack,
        ticks: u8,
    ) {
        if self.hears("release_item")
            && let Some(item) = name_of(level, stack)
        {
            let event = Event::ReleaseItem {
                player,
                item,
                ticks: u32::from(ticks),
            };
            self.tell(level, "release_item", event);
        }
    }

    pub(crate) fn consumed(
        &mut self,
        level: &mut Control<'_, Shelf>,
        player: PlayerId,
        stack: &ItemStack,
    ) {
        if self.hears("consume")
            && let Some(item) = name_of(level, stack)
        {
            self.tell(level, "consume", Event::Consume { player, item });
        }
    }

    pub(crate) fn clicked_player(
        &mut self,
        level: &mut Control<'_, Shelf>,
        player: PlayerId,
        other: PlayerId,
    ) {
        if self.hears("click_player") {
            self.tell(level, "click_player", Event::ClickPlayer { player, other });
        }
    }

    pub(crate) fn projectile_hit(&mut self, level: &mut Control<'_, Shelf>, impact: &Impact) {
        if !self.hears("projectile_hit") {
            return;
        }
        let (player, block) = match impact.struck {
            Struck::Player(player) => (Some(player), None),
            Struck::Block { position, .. } => (
                None,
                Some(blocks::block_at(&level.terrain(), position, vec![position])),
            ),
        };
        let event = Event::ProjectileHit {
            projectile: short(&impact.kind),
            thrower: impact.thrower,
            player,
            block,
            position: impact.position,
            velocity: impact.velocity,
        };
        self.tell(level, "projectile_hit", event);
    }

    pub(crate) fn may_say(&mut self, player: &PlayerView<'_, ()>, line: &ChatLine) -> Decision {
        if !self.hears("chat") {
            return Decision::Allow;
        }
        let event = Event::Chat {
            player: player.id,
            message: line.message.clone(),
        };
        decision(self.judge(player, None, None, "chat", event))
    }

    pub(crate) fn may_break(
        &mut self,
        player: &PlayerView<'_, ()>,
        terrain: &Terrain<'_>,
        broken: &mut BlockBreak,
    ) -> Decision {
        if !self.hears("break_block") {
            return Decision::Allow;
        }
        let Some(positions) = unique_positions(broken.position, &broken.positions) else {
            return Decision::refuse("Too many blocks change at once");
        };
        let event = Event::BreakBlock {
            player: player.id,
            block: blocks::block_of(terrain, broken.position, broken.block, positions),
        };
        match self.judge(player, None, Some(terrain), "break_block", event) {
            Verdict::AllowWithoutDrops => {
                broken.drops.clear();
                Decision::Allow
            }
            Verdict::AllowWith(changes) => {
                if changes.without_drops {
                    broken.drops.clear();
                }
                Decision::Allow
            }
            other => decision(other),
        }
    }

    pub(crate) fn may_place(
        &mut self,
        player: &PlayerView<'_, ()>,
        terrain: &Terrain<'_>,
        placed: &BlockPlacement,
    ) -> Decision {
        if !self.hears("place_block") {
            return Decision::Allow;
        }
        let Some(positions) = unique_positions(placed.position, &placed.positions) else {
            return Decision::refuse("Too many blocks change at once");
        };
        let event = Event::PlaceBlock {
            player: player.id,
            block: blocks::block_of(terrain, placed.position, placed.block, positions),
        };
        decision(self.judge(player, None, Some(terrain), "place_block", event))
    }

    pub(crate) fn may_click(
        &mut self,
        player: &PlayerView<'_, ()>,
        terrain: &Terrain<'_>,
        position: [i32; 3],
    ) -> Decision {
        if !self.hears("click_block") {
            return Decision::Allow;
        }
        let block = blocks::block_at(terrain, position, vec![position]);
        let event = Event::ClickBlock {
            player: player.id,
            block,
        };
        decision(self.judge(player, None, Some(terrain), "click_block", event))
    }

    pub(crate) fn may_drop(&mut self, player: &PlayerView<'_, ()>, item: &str) -> Decision {
        if !self.hears("drop_item") {
            return Decision::Allow;
        }
        let event = Event::DropItem {
            player: player.id,
            item: item.to_owned(),
        };
        decision(self.judge(player, None, None, "drop_item", event))
    }

    pub(crate) fn may_hurt(
        &mut self,
        victim: &PlayerView<'_, ()>,
        attacker: Option<&PlayerView<'_, ()>>,
        damage: &mut Damage,
    ) -> Decision {
        if !self.hears("hurt") {
            return Decision::Allow;
        }
        let event = Event::Hurt {
            player: victim.id,
            attacker: attacker.map(|attacker| attacker.id),
            amount: damage.amount,
        };
        match self.judge(victim, attacker, None, "hurt", event) {
            Verdict::AllowWith(changes) => {
                if let Some(amount) = changes.damage
                    && amount.is_finite()
                    && amount >= 0.0
                {
                    damage.amount = amount;
                }
                if changes.without_critical {
                    damage.is_critical = false;
                }
                Decision::Allow
            }
            other => decision(other),
        }
    }

    pub(crate) fn may_die(&mut self, player: &PlayerView<'_, ()>, death: &mut Death) -> Decision {
        if !self.hears("dying") {
            return Decision::Allow;
        }
        let event = Event::Dying {
            player: player.id,
            killer: death.killer,
        };
        match self.judge(player, None, None, "dying", event) {
            Verdict::AllowWith(changes) => {
                if changes.keep_items {
                    death.keeps_items = true;
                }
                if let Some(place) = changes.respawn_at
                    && is_valid_world_pos(place)
                {
                    death.respawn = place;
                    death.respawns_at_once = true;
                }
                Decision::Allow
            }
            other => decision(other),
        }
    }
}

fn name_of(level: &Level, stack: &ItemStack) -> Option<String> {
    level.item_name(stack).map(short)
}

fn short(name: &str) -> String {
    name.strip_prefix(NAMESPACE).unwrap_or(name).to_owned()
}

fn decision(verdict: Verdict) -> Decision {
    match verdict {
        Verdict::Deny(reason) => Decision::refuse(reason),
        _ => Decision::Allow,
    }
}

fn unique_positions(clicked: [i32; 3], raw: &[[i32; 3]]) -> Option<Vec<[i32; 3]>> {
    let mut positions = Vec::with_capacity(raw.len().min(MAX_BLOCK_POSITIONS));
    positions.push(clicked);
    for &position in raw {
        if !positions.contains(&position) {
            if positions.len() >= MAX_BLOCK_POSITIONS {
                return None;
            }
            positions.push(position);
        }
    }
    Some(positions)
}

#[allow(clippy::cast_possible_truncation)]
fn block_of(position: [f32; 3]) -> [i32; 3] {
    position.map(|axis| axis.floor() as i32)
}
