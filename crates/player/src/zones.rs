use std::collections::BTreeSet;

use xo_protocol::ItemStack;

use crate::attempt::{BlockBreak, BlockPlacement};
use crate::combat::Damage;
use crate::level::{Control, PlayerId};
use crate::module::{Decision, Module, PlayerView};
use crate::terrain::Terrain;
use crate::zone::Zone;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Breaking {
    #[default]
    Always,
    OnlyPlaced,
    Never,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ZoneRules {
    pub breaking: Breaking,
    pub placing: bool,
    pub using: bool,
    pub dropping: bool,
    pub picking_up: bool,
    pub fighting: bool,
    pub refusal: String,
}

impl Default for ZoneRules {
    fn default() -> Self {
        Self {
            breaking: Breaking::Always,
            placing: true,
            using: true,
            dropping: true,
            picking_up: true,
            fighting: true,
            refusal: String::new(),
        }
    }
}

impl ZoneRules {
    #[must_use]
    pub fn protected() -> Self {
        Self {
            breaking: Breaking::Never,
            placing: false,
            using: false,
            dropping: false,
            picking_up: false,
            fighting: false,
            refusal: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Zones {
    areas: Vec<(Zone, ZoneRules)>,
    placed: BTreeSet<[i32; 3]>,
}

impl Zones {
    #[must_use]
    pub fn with(mut self, zone: Zone, rules: ZoneRules) -> Self {
        self.areas.push((zone, rules));
        self
    }

    fn rules(&self, is_inside: impl Fn(&Zone) -> bool) -> Option<&ZoneRules> {
        let area = self.areas.iter().rev().find(|(zone, _)| is_inside(zone));
        area.map(|(_, rules)| rules)
    }

    fn decide_blocks(
        &self,
        positions: &[[i32; 3]],
        allows: impl Fn(&ZoneRules, [i32; 3]) -> bool,
    ) -> Decision {
        self.decide_zone(positions.iter().copied(), allows)
    }

    fn decide_zone(
        &self,
        mut positions: impl Iterator<Item = [i32; 3]>,
        allows: impl Fn(&ZoneRules, [i32; 3]) -> bool,
    ) -> Decision {
        let refusal = positions.find_map(|position| {
            let rules = self.rules(|zone| zone.contains(position))?;
            (!allows(rules, position)).then_some(rules)
        });
        refusal.map_or(Decision::Allow, |rules| Decision::refuse(&*rules.refusal))
    }

    fn decide_at(&self, player: &PlayerView<'_, ()>, allows: fn(&ZoneRules) -> bool) -> Decision {
        let position = player.session.position();
        match self.rules(|zone| zone.contains_point(position)) {
            Some(rules) if !player.is_operator && !allows(rules) => {
                Decision::refuse(&*rules.refusal)
            }
            _ => Decision::Allow,
        }
    }
}

impl Module for Zones {
    type Player = ();

    fn may_break(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        _: &Terrain<'_>,
        broken: &mut BlockBreak,
    ) -> Decision {
        if player.is_operator {
            return Decision::Allow;
        }
        self.decide_blocks(&broken.positions, |rules, position| match rules.breaking {
            Breaking::Always => true,
            Breaking::OnlyPlaced => self.placed.contains(&position),
            Breaking::Never => false,
        })
    }

    fn may_place(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        terrain: &Terrain<'_>,
        placed: &BlockPlacement,
    ) -> Decision {
        if player.is_operator {
            return Decision::Allow;
        }
        self.decide_blocks(&placed.positions, |rules, position| {
            let joins_map = rules.breaking == Breaking::OnlyPlaced
                && !terrain.is_replaceable(position)
                && !self.placed.contains(&position);
            rules.placing && !joins_map
        })
    }

    fn may_edit(&mut self, terrain: &Terrain<'_>, zone: Zone) -> Decision {
        self.decide_zone(zone.blocks(), |rules, position| {
            let protected = !terrain.is_replaceable(position)
                && match rules.breaking {
                    Breaking::Always => false,
                    Breaking::OnlyPlaced => !self.placed.contains(&position),
                    Breaking::Never => true,
                };
            rules.placing && !protected
        })
    }

    fn may_use(
        &mut self,
        player: &mut PlayerView<'_, ()>,
        _: &Terrain<'_>,
        position: [i32; 3],
    ) -> Decision {
        if player.is_operator {
            return Decision::Allow;
        }
        self.decide_blocks(&[position], |rules, _| rules.using)
    }

    fn may_hurt(
        &mut self,
        victim: &mut PlayerView<'_, ()>,
        attacker: Option<&mut PlayerView<'_, ()>>,
        _: &mut Damage,
    ) -> Decision {
        let Some(attacker) = attacker else {
            return Decision::Allow;
        };
        if attacker.is_operator {
            return Decision::Allow;
        }
        for position in [victim.session.position(), attacker.session.position()] {
            let rules = self.rules(|zone| zone.contains_point(position));
            if let Some(rules) = rules.filter(|rules| !rules.fighting) {
                return Decision::refuse(&*rules.refusal);
            }
        }
        Decision::Allow
    }

    fn may_drop(&mut self, player: &mut PlayerView<'_, ()>, _: &ItemStack) -> Decision {
        self.decide_at(player, |rules| rules.dropping)
    }

    fn may_pick_up(&mut self, player: &mut PlayerView<'_, ()>, _: &ItemStack) -> Decision {
        self.decide_at(player, |rules| rules.picking_up)
    }

    fn broke(&mut self, _: &mut Control<'_, Self>, _: PlayerId, broken: &BlockBreak) {
        for position in &broken.positions {
            self.placed.remove(position);
        }
    }

    fn placed(&mut self, _: &mut Control<'_, Self>, _: PlayerId, placed: &BlockPlacement) {
        for position in &placed.positions {
            let rules = self.rules(|zone| zone.contains(*position));
            if rules.is_some_and(|rules| rules.breaking == Breaking::OnlyPlaced) {
                self.placed.insert(*position);
            }
        }
    }

    fn edited(&mut self, _: &mut Control<'_, Self>, zone: Zone) {
        if zone.min() == zone.max() {
            self.placed.remove(&zone.min());
        } else {
            self.placed.retain(|position| !zone.contains(*position));
        }
    }
}
