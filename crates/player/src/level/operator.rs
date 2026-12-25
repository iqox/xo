use std::sync::Arc;

use xo_command::{Argument, Call, Coordinate, Target};
use xo_protocol::{GamePacket, SetTitle};
use xo_world::MAX_Y;

use super::control::EditError;
use super::orders::{Events, NO_TARGET, absolute, short_name};
use super::{Caller, Level, PlayerId, compass_packet, full_name, push_packets};
use crate::commands::MAX_FILLED_BY_COMMAND;
use crate::enchanting::{
    enchantment_fits, enchantment_named, enchantment_rivals, highest_enchantment_level,
};
use crate::inventory::ItemPlace;
use crate::record::Home;
use crate::reply::{Phrase, Reply};
use crate::screen::Sound;
use crate::zone::Zone;

const HEARING_DISTANCE: f32 = 16.0;

const WORLD_SPAWN_SET: Phrase = Phrase::new(
    "%commands.setworldspawn.success",
    "Set the world spawn point to ({}, {}, {})",
);
const SPAWN_POINT_SET: Phrase = Phrase::new(
    "%commands.spawnpoint.success.single",
    "Set {}'s spawn point to ({}, {}, {})",
);
const OUTSIDE: Phrase = Phrase::new(
    "%commands.setblock.outOfWorld",
    "Cannot place block outside of the world",
);
const ENCHANTED: Phrase = Phrase::new("%commands.enchant.success", "Enchanting succeeded for {}");
const NOTHING_HELD: Phrase = Phrase::new(
    "%commands.enchant.noItem",
    "The target doesn't hold an item: {}",
);
const WRONG_LEVEL: Phrase = Phrase::new(
    "%commands.enchant.invalidLevel",
    "{} does not support level {}",
);
const CANNOT_ENCHANT: Phrase = Phrase::new(
    "%commands.enchant.cantEnchant",
    "The selected enchantment can't be added to the target item: {}",
);
const CANNOT_COMBINE: Phrase = Phrase::new(
    "%commands.enchant.cantCombine",
    "{} can't be combined with {}",
);
const TITLE_DONE: Phrase = Phrase::new(
    "%commands.title.success",
    "Title command successfully executed",
);
const SOUND_PLAYED: Phrase = Phrase::new("%commands.playsound.success", "Played sound '{}' to {}");
const TOO_FAR: Phrase = Phrase::new(
    "%commands.playsound.playerTooFar",
    "Player {} is too far away to hear the sound",
);
const FILLED: Phrase = Phrase::new("%commands.fill.success", "{} blocks filled");
const NOTHING_FILLED: Phrase = Phrase::new("%commands.fill.failed", "No blocks filled");
const FILL_OUTSIDE: Phrase = Phrase::new(
    "%commands.fill.outOfWorld",
    "Cannot place blocks outside of the world",
);
const TOO_MANY_BLOCKS: Phrase = Phrase::new(
    "%commands.fill.tooManyBlocks",
    "Too many blocks in the specified area ({} > {})",
);
const BLOCK_NOT_FOUND: Phrase = Phrase::new(
    "%commands.setblock.notFound",
    "There is no such block with ID/name {}",
);

type Outcome = Result<Vec<Reply>, Reply>;

impl Level {
    pub(super) fn operate(
        &mut self,
        caller: Caller,
        call: &Call,
        out: &mut Events,
    ) -> Option<Outcome> {
        Some(match (call.command, &call.arguments[..]) {
            ("setworldspawn", rest) => self.move_spawn(caller, rest.first(), out),
            ("spawnpoint", rest) => self.settle_players(caller, rest),
            ("enchant", [Argument::Player(target), Argument::Choice(name), rest @ ..]) => {
                self.enchant(caller, target, name, rest.first())
            }
            ("title", [Argument::Player(target), rest @ ..]) => {
                self.show_titles(caller, target, title_from(rest)?, out)
            }
            ("playsound", [Argument::Word(name), rest @ ..]) => {
                self.play_to(caller, name, rest, out)
            }
            (
                "fill",
                [
                    Argument::Position(from),
                    Argument::Position(to),
                    Argument::Item(block),
                    rest @ ..,
                ],
            ) => self.order_fill(caller, [from, to], block, rest),
            _ => return None,
        })
    }

    fn place_named(
        &self,
        caller: Caller,
        position: Option<&Argument>,
        otherwise: Phrase,
    ) -> Result<[f32; 3], Reply> {
        let origin = match caller {
            Caller::Console => self.settings.position,
            Caller::Player(id) => self
                .player(id)
                .map_or(self.settings.position, |session| session.position()),
        };
        match position {
            Some(Argument::Position(coordinates)) => absolute(coordinates, origin),
            _ => Some(origin),
        }
        .ok_or_else(|| Reply::failure(otherwise, []))
    }

    fn block_to_stand(
        &self,
        caller: Caller,
        position: Option<&Argument>,
    ) -> Result<[i32; 3], Reply> {
        let block = block_of(self.place_named(caller, position, OUTSIDE)?);
        if block[1] > MAX_Y {
            return Err(Reply::failure(OUTSIDE, []));
        }
        Ok(block)
    }

    fn move_spawn(
        &mut self,
        caller: Caller,
        position: Option<&Argument>,
        out: &mut Events,
    ) -> Outcome {
        let block = self.block_to_stand(caller, position)?;
        self.settings.position = centre_of(block);
        self.moved_spawn = Some(block);
        self.time_changed = true;
        self.save_due = true;
        let ids: Vec<PlayerId> = self.playing().collect();
        for id in ids {
            push_packets(id, vec![compass_packet(self.settings.position)], out);
        }
        let place = block.map(|axis| axis.to_string());
        Ok(vec![Reply::success(WORLD_SPAWN_SET, place)])
    }

    fn settle_players(&mut self, caller: Caller, arguments: &[Argument]) -> Outcome {
        let (target, position) = match arguments {
            [Argument::Player(target), rest @ ..] => (target, rest.first()),
            _ => (&Target::Caller, None),
        };
        let targets = self.targets(caller, target)?;
        let block = self.block_to_stand(caller, position)?;
        let home = Home {
            world: self.atlas.name.clone(),
            position: centre_of(block),
            bed: None,
        };
        let mut replies = Vec::new();
        for id in targets {
            if let Some(session) = self.session_mut(id) {
                session.settle_at(home.clone());
            }
            let [x, y, z] = block.map(|axis| axis.to_string());
            let name = self.member_name(id);
            replies.push(Reply::success(SPAWN_POINT_SET, [name, x, y, z]));
        }
        Ok(replies)
    }

    fn enchant(
        &mut self,
        caller: Caller,
        target: &Target,
        name: &str,
        level: Option<&Argument>,
    ) -> Outcome {
        let targets = self.targets(caller, target)?;
        let enchantment =
            enchantment_named(name).ok_or_else(|| Reply::failure(CANNOT_ENCHANT, [name.into()]))?;
        let asked = match level {
            Some(Argument::Integer(level)) => *level,
            _ => 1,
        };
        let level = u8::try_from(asked)
            .ok()
            .filter(|level| (1..=highest_enchantment_level(enchantment)).contains(level))
            .ok_or_else(|| Reply::failure(WRONG_LEVEL, [name.into(), asked.to_string()]))?;
        let mut replies = Vec::new();
        for id in targets {
            let player = self.member_name(id);
            let held = self.player(id).and_then(|session| {
                let inventory = session.inventory();
                Some((inventory.held_slot(), inventory.held()?.clone()))
            });
            let Some((slot, held)) = held else {
                replies.push(Reply::failure(NOTHING_HELD, [player]));
                continue;
            };
            let item = self.item_name(&held).unwrap_or_default();
            if !enchantment_fits(enchantment, item) {
                let item = short_name(item).to_owned();
                replies.push(Reply::failure(CANNOT_ENCHANT, [item]));
                continue;
            }
            let rival = enchantment_rivals(enchantment)
                .find(|(rival, _)| held.enchantment_level(*rival) > 0);
            if let Some((_, rival)) = rival {
                let names = [name.to_owned(), rival.to_owned()];
                replies.push(Reply::failure(CANNOT_COMBINE, names));
                continue;
            }
            if let Some(member) = self.members.get_mut(&id) {
                member.touched = true;
            }
            if let Some(session) = self.session_mut(id) {
                let enchanted = held.enchanted(enchantment, level);
                session.set_item(ItemPlace::Slot(slot.into()), Some(enchanted));
            }
            replies.push(Reply::success(ENCHANTED, [player]));
        }
        Ok(replies)
    }

    fn show_titles(
        &mut self,
        caller: Caller,
        target: &Target,
        title: SetTitle,
        out: &mut Events,
    ) -> Outcome {
        for id in self.targets(caller, target)? {
            push_packets(id, vec![GamePacket::SetTitle(title.clone())], out);
        }
        Ok(vec![Reply::success(TITLE_DONE, [])])
    }

    fn play_to(
        &mut self,
        caller: Caller,
        name: &str,
        arguments: &[Argument],
        out: &mut Events,
    ) -> Outcome {
        let (target, rest) = match arguments {
            [Argument::Player(target), rest @ ..] => (target, rest),
            _ => (&Target::Caller, arguments),
        };
        let targets = self.targets(caller, target)?;
        let position = match rest.first() {
            None => None,
            position => Some(self.place_named(caller, position, OUTSIDE)?),
        };
        let number = |index: usize| match rest.get(index) {
            Some(Argument::Decimal(number)) => *number,
            _ => 1.0,
        };
        let volume = number(1).max(0.0);
        let sound = Sound::new(name).volume(volume).pitch(number(2));
        let farthest = HEARING_DISTANCE * volume.max(1.0);
        let mut replies = Vec::new();
        for id in targets {
            let player = self.member_name(id);
            let Some(ears) = self.player(id).map(|session| session.position()) else {
                replies.push(Reply::failure(NO_TARGET, []));
                continue;
            };
            let place = position.unwrap_or(ears);
            let away = place.iter().zip(ears).map(|(one, other)| one - other);
            if away.map(|axis| axis * axis).sum::<f32>() > farthest * farthest {
                replies.push(Reply::failure(TOO_FAR, [player]));
                continue;
            }
            push_packets(id, vec![sound.at(place)], out);
            replies.push(Reply::success(SOUND_PLAYED, [name.to_owned(), player]));
        }
        Ok(replies)
    }

    fn order_fill(
        &mut self,
        caller: Caller,
        corners: [&[Coordinate; 3]; 2],
        block: &str,
        rest: &[Argument],
    ) -> Outcome {
        let known = |name: &str| {
            let block = self.block(name);
            block.ok_or_else(|| Reply::failure(BLOCK_NOT_FOUND, [name.to_owned()]))
        };
        let filling = known(block)?;
        let replaced = match rest {
            [_, Argument::Item(name)] => {
                known(name)?;
                Some(full_name(name))
            }
            _ => None,
        };
        let mode = match rest.first() {
            Some(Argument::Choice(mode)) => *mode,
            _ => "replace",
        };
        let corner = |coordinates: &[Coordinate; 3]| {
            let position = Argument::Position(*coordinates);
            self.place_named(caller, Some(&position), FILL_OUTSIDE)
                .map(block_of)
        };
        let zone = Zone::between(corner(corners[0])?, corner(corners[1])?);
        let volume = zone.volume();
        if volume > MAX_FILLED_BY_COMMAND {
            let numbers = [volume, MAX_FILLED_BY_COMMAND].map(|number| number.to_string());
            return Err(Reply::failure(TOO_MANY_BLOCKS, numbers));
        }
        let air = self.world.air();
        let blocks = Arc::clone(&self.catalog.blocks);
        let is_edge = |position: [i32; 3]| {
            (0..3).any(|axis| {
                position[axis] == zone.min()[axis] || position[axis] == zone.max()[axis]
            })
        };
        let choose = |position, current| match (mode, &replaced) {
            (_, Some(name)) => {
                let is_it = blocks
                    .state(current)
                    .is_some_and(|state| state.name == *name);
                is_it.then_some(filling)
            }
            ("keep", _) => (current == air).then_some(filling),
            ("outline", _) => is_edge(position).then_some(filling),
            ("hollow", _) if !is_edge(position) => Some(air),
            _ => Some(filling),
        };
        match self.fill_where(zone, choose) {
            Ok(0) => Err(Reply::failure(NOTHING_FILLED, [])),
            Ok(count) => Ok(vec![Reply::success(FILLED, [count.to_string()])]),
            Err(EditError::World(_)) => Err(Reply::failure(FILL_OUTSIDE, [])),
            Err(error) => Err(Reply::failed(error.to_string())),
        }
    }
}

fn title_from(arguments: &[Argument]) -> Option<SetTitle> {
    Some(match arguments {
        [Argument::Choice("clear")] => SetTitle::Clear,
        [Argument::Choice("reset")] => SetTitle::Reset,
        [Argument::Choice(place), Argument::Text(text)] => {
            let text = text.clone();
            match *place {
                "subtitle" => SetTitle::Subtitle(text),
                "actionbar" => SetTitle::ActionBar(text),
                _ => SetTitle::Title(text),
            }
        }
        [
            Argument::Choice(_),
            Argument::Integer(fade_in),
            Argument::Integer(stay),
            Argument::Integer(fade_out),
        ] => SetTitle::Times {
            fade_in: *fade_in,
            stay: *stay,
            fade_out: *fade_out,
        },
        _ => return None,
    })
}

fn block_of(position: [f32; 3]) -> [i32; 3] {
    position.map(|axis| axis.floor() as i32)
}

fn centre_of([x, y, z]: [i32; 3]) -> [f32; 3] {
    [x as f32 + 0.5, y as f32, z as f32 + 0.5]
}
