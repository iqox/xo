use xo_contract::{BlockAt, Event, Verdict};
use xo_player::{
    BlockBreak, BlockPlacement, ChatLine, Control, Damage, Death, Decision, Level, Owner, PlayerId,
    PlayerProfile, PlayerView, Terrain,
};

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
        let event = Event::BreakBlock {
            player: player.id,
            block: block_at(terrain, broken.position, broken.block),
        };
        match self.judge(player, None, Some(terrain), "break_block", event) {
            Verdict::AllowWithoutDrops => {
                broken.drops.clear();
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
        let event = Event::PlaceBlock {
            player: player.id,
            block: block_at(terrain, placed.position, placed.block),
        };
        decision(self.judge(player, None, Some(terrain), "place_block", event))
    }

    pub(crate) fn may_use(
        &mut self,
        player: &PlayerView<'_, ()>,
        terrain: &Terrain<'_>,
        position: [i32; 3],
    ) -> Decision {
        if !self.hears("click_block") {
            return Decision::Allow;
        }
        let name = terrain.name_at(position).unwrap_or_default().to_owned();
        let event = Event::ClickBlock {
            player: player.id,
            block: BlockAt { position, name },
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
        damage: &Damage,
    ) -> Decision {
        if !self.hears("hurt") {
            return Decision::Allow;
        }
        let event = Event::Hurt {
            player: victim.id,
            attacker: attacker.map(|attacker| attacker.id),
            amount: damage.amount,
        };
        decision(self.judge(victim, attacker, None, "hurt", event))
    }
}

fn decision(verdict: Verdict) -> Decision {
    match verdict {
        Verdict::Deny(reason) => Decision::refuse(reason),
        _ => Decision::Allow,
    }
}

fn block_at(terrain: &Terrain<'_>, position: [i32; 3], block: u32) -> BlockAt {
    let name = terrain.name_of(block).unwrap_or_default().to_owned();
    BlockAt { position, name }
}

#[allow(clippy::cast_possible_truncation)]
fn block_of(position: [f32; 3]) -> [i32; 3] {
    position.map(|axis| axis.floor() as i32)
}
