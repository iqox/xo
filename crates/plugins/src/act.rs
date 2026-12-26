use xo_contract::{OptionValue, Order, Question, Reply};
use xo_player::{
    Control, FULL_FOOD, HOTBAR_SLOTS, INVENTORY_SLOTS, Level, MAX_GIVEN_ITEMS, MAX_SIDEBAR_LINES,
    Sidebar, Sound, Title, Zone,
};

use crate::blocks;
use crate::bots;
use crate::check::{
    Ledger, MAX_SCREEN_TEXT_BYTES, MAX_STACK_COUNT, MAX_TEXT_BYTES, build_item, contract_mode,
    game_mode, is_valid_block_pos, is_valid_sound, item_data, resolve_block, resolve_item,
};
use crate::combat;
use crate::menu;
use crate::saved;
use crate::shelf::Shelf;

const MAX_TIMERS: usize = 1_024;

pub(crate) fn obey(
    level: &mut Control<'_, Shelf>,
    ledger: &mut Ledger,
    plugin: &str,
    start: u64,
    order: Order,
) {
    match order {
        Order::Message(id, text) => {
            if text.len() <= MAX_TEXT_BYTES {
                level.tell(id, text);
            }
        }
        Order::Broadcast(text) => {
            if text.len() <= MAX_TEXT_BYTES {
                level.broadcast(text);
            }
        }
        Order::Heal(id, amount) => {
            if amount.is_finite()
                && amount > 0.0
                && let Some(mut player) = level.player(id)
            {
                player.heal(amount);
            }
        }
        Order::Teleport(id, place) => {
            if place.iter().all(|axis| axis.is_finite())
                && let Some(mut player) = level.player(id)
            {
                player.teleport(place);
            }
        }
        Order::Wake { timer, ticks } => {
            if ledger.timers.len() < MAX_TIMERS {
                let due = level.now().saturating_add(u64::from(ticks.max(1)));
                ledger.timers.insert((due, timer));
            } else {
                tracing::warn!(
                    plugin,
                    "a plugin has more than {MAX_TIMERS} timers, one was left out"
                );
            }
        }
        Order::Title(id, title) => {
            if title.text.len() > MAX_SCREEN_TEXT_BYTES
                || title.subtitle.len() > MAX_SCREEN_TEXT_BYTES
            {
                return;
            }
            if let Some(mut player) = level.player(id) {
                let [fade_in, stay, fade_out] = title.times;
                let shown = Title::new(title.text)
                    .subtitle(title.subtitle)
                    .times(fade_in, stay, fade_out);
                player.show_title(&shown);
            }
        }
        Order::ActionBar(id, text) => {
            if text.len() <= MAX_SCREEN_TEXT_BYTES
                && let Some(mut player) = level.player(id)
            {
                player.show_action_bar(text);
            }
        }
        Order::Sidebar(id, title, lines) => {
            if title.len() > MAX_SCREEN_TEXT_BYTES
                || lines.len() > MAX_SIDEBAR_LINES
                || lines.iter().any(|line| line.len() > MAX_SCREEN_TEXT_BYTES)
            {
                return;
            }
            if let Some(mut player) = level.player(id) {
                let sidebar = lines.into_iter().fold(Sidebar::new(title), Sidebar::line);
                player.show_sidebar(&sidebar);
            }
        }
        Order::HideSidebar(id) => {
            if let Some(mut player) = level.player(id) {
                player.hide_sidebar();
            }
        }
        Order::Sound(id, name) => {
            if level.player(id).is_none() {
                return;
            }
            if !is_valid_sound(&name) {
                ledger.unknowns.note(plugin, "sound", &name);
                return;
            }
            if let Some(mut player) = level.player(id) {
                player.play_sound(&Sound::new(name));
            }
        }
        Order::SetGameMode(id, mode) => {
            if let Some(mut player) = level.player(id) {
                player.set_game_mode(game_mode(mode));
            }
        }
        Order::KeepState(id) => {
            if let Some(mut player) = level.player(id) {
                player.keep_state();
            }
        }
        Order::RestoreState(id) => {
            if let Some(mut player) = level.player(id) {
                player.restore_state();
            }
        }
        Order::Give(id, item) => {
            if level.player(id).is_none() {
                return;
            }
            if let Some(stack) =
                build_item(level, plugin, &mut ledger.unknowns, &item, MAX_GIVEN_ITEMS)
                && let Some(mut player) = level.player(id)
            {
                player.give_or_drop(stack);
            }
        }
        Order::SetItem(id, slot, item) => {
            let slot = usize::from(slot);
            if slot >= INVENTORY_SLOTS || level.player(id).is_none() {
                return;
            }
            let stack = match item {
                Some(item) => {
                    let Some(stack) = build_item(
                        level,
                        plugin,
                        &mut ledger.unknowns,
                        &item,
                        i32::from(MAX_STACK_COUNT),
                    ) else {
                        return;
                    };
                    Some(stack)
                }
                None => None,
            };
            if let Some(mut player) = level.player(id) {
                player.set_item(slot, stack);
            }
        }
        Order::Hold(id, slot) => {
            if slot < HOTBAR_SLOTS
                && let Some(mut player) = level.player(id)
            {
                player.hold(slot);
            }
        }
        Order::ClearItems(id) => {
            if let Some(mut player) = level.player(id) {
                player.clear_items();
            }
        }
        Order::Fill(from, to, name) => {
            if !is_valid_block_pos(from) || !is_valid_block_pos(to) {
                return;
            }
            if let Some(block) = resolve_block(level, plugin, &mut ledger.unknowns, &name) {
                blocks::fill(level, ledger, plugin, start, Zone::between(from, to), block);
            }
        }
        Order::Menu(id, data) => {
            menu::show(level, ledger, plugin, start, id, data);
        }
        Order::Sleep(timer) => ledger.timers.retain(|(_, waiting)| *waiting != timer),
        Order::Data(data) => {
            saved::request(level, ledger, plugin, start, data);
        }
        Order::SetArmour(id, piece, item) => {
            combat::set_armour(level, ledger, plugin, id, piece, item);
        }
        Order::AddEffect(id, name, amplifier, ticks) => {
            combat::add_effect(level, ledger, plugin, id, &name, amplifier, ticks);
        }
        Order::ClearEffects(id) => {
            if let Some(mut player) = level.player(id) {
                player.clear_effects();
            }
        }
        Order::SetFood(id, food) => {
            if food <= FULL_FOOD
                && let Some(mut player) = level.player(id)
            {
                player.set_food(food);
            }
        }
        Order::Push(id, velocity) => combat::push(level, id, velocity),
        Order::Hurt(id, amount) => combat::hurt(level, id, amount),
        Order::CoolDown(id, name, ticks) => {
            if level.player(id).is_none() {
                return;
            }
            if resolve_item(level, plugin, &mut ledger.unknowns, &name).is_some()
                && let Some(mut player) = level.player(id)
            {
                player.cool_down(&name, ticks);
            }
        }
        Order::Throw(id, projectile, speed) => {
            combat::throw(level, ledger, plugin, id, projectile, speed);
        }
        Order::SetScore(id, score) => level.set_score(id, score),
        Order::Explode(position, power) => combat::explode(level, ledger, plugin, position, power),
        Order::ShowHealthBelowNames(label) => {
            if label.len() <= MAX_SCREEN_TEXT_BYTES {
                level.show_health_below_names(label);
            }
        }
        Order::ShowScoresInList(title) => {
            if title.len() <= MAX_SCREEN_TEXT_BYTES {
                level.show_scores_in_list(title);
            }
        }
        Order::SetCombat(rules) => combat::set_combat(level, rules),
        Order::SetBlock(position, name, properties) => {
            if !is_valid_block_pos(position) {
                return;
            }
            if let Some(block) =
                blocks::resolve_block_with(level, plugin, &mut ledger.unknowns, &name, &properties)
            {
                let zone = Zone::between(position, position);
                blocks::fill(level, ledger, plugin, start, zone, block);
            }
        }
        Order::TurnOff(_) | Order::AddItem(_) | Order::AddBlock(_) => {
            ledger.unknowns.note_outside_prepare(plugin);
        }
        Order::Steer(id, steering) => bots::steer(level, ledger, id, steering),
        Order::Swing(id) => bots::swing(level, ledger, id),
        Order::RemoveBot(id) => bots::remove(level, ledger, id),
        Order::PauseHunger(id, is_paused) => {
            if let Some(mut player) = level.player(id) {
                player.pause_hunger(is_paused);
            }
        }
    }
}

pub(crate) fn answer(
    level: &mut Control<'_, Shelf>,
    ledger: &mut Ledger,
    plugin: &str,
    options: Option<&[(String, OptionValue)]>,
    question: Question,
) -> Reply {
    let shared: &Level = level;
    let told = match question {
        Question::Players => Some(Reply::Players(level.players())),
        Question::Name(id) => shared.name_of(id).map(|name| Reply::Text(name.to_owned())),
        Question::Position(id) => shared.position(id).map(Reply::Position),
        Question::Health(id) => shared
            .player(id)
            .map(|player| Reply::Number(player.health())),
        Question::Block(position) => {
            blocks::seen_block(&shared.terrain(), position).map(Reply::Block)
        }
        Question::World => Some(Reply::Text(shared.name().to_string())),
        Question::GameMode(id) => shared
            .player(id)
            .map(|player| Reply::GameMode(contract_mode(player.game_mode()))),
        Question::HeldItem(id) => shared
            .player(id)
            .and_then(|player| player.inventory().held())
            .and_then(|stack| item_data(stack, shared.item_name(stack)))
            .map(Reply::Item),
        Question::IsMainWorld => Some(Reply::Bool(shared.name().is_main())),
        Question::Options => options.map(|values| Reply::Options(values.to_vec())),
        Question::TakeItem(id, name, count) => {
            if level.player(id).is_none()
                || resolve_item(level, plugin, &mut ledger.unknowns, &name).is_none()
            {
                return Reply::Bool(false);
            }
            let taken = level
                .player(id)
                .is_some_and(|mut player| player.take_item(&name, count));
            Some(Reply::Bool(taken))
        }
        Question::CountItem(id, name) => {
            if shared.player(id).is_none() {
                return Reply::Count(0);
            }
            let Some(stack) = resolve_item(level, plugin, &mut ledger.unknowns, &name) else {
                return Reply::Count(0);
            };
            let count = shared
                .player(id)
                .map_or(0, |player| player.inventory().count_item(stack.network_id));
            Some(Reply::Count(count))
        }
        Question::IsCoolingDown(id, name) => {
            if shared.player(id).is_none() {
                return Reply::Bool(false);
            }
            let Some(stack) = resolve_item(level, plugin, &mut ledger.unknowns, &name) else {
                return Reply::Bool(false);
            };
            let cooling = shared
                .player(id)
                .is_some_and(|player| player.is_cooling_down(stack.network_id));
            Some(Reply::Bool(cooling))
        }
        Question::LookDirection(id) => shared
            .player(id)
            .map(|player| Reply::Direction(player.aim().1)),
        Question::SpawnBot(data) => bots::spawn(level, ledger, plugin, data).map(Reply::Player),
        Question::IsBot(id) => shared.player(id).map(|_| Reply::Bool(Level::is_puppet(id))),
        Question::Rotation(id) => shared.player(id).map(|player| {
            let [pitch, yaw, _] = player.rotation();
            Reply::Rotation([pitch, yaw])
        }),
    };
    told.unwrap_or(Reply::Nothing)
}
