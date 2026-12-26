use std::any::Any;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;
use std::sync::Arc;

use thiserror::Error;
use xo_command::Target;
use xo_nbt::NbtTag;
use xo_protocol::{
    FormRequest, GameMode, GamePacket, HudElement, ItemStack, MOVE_MODE_RESET, MOVE_MODE_TELEPORT,
    SetTitle, StopSound, Text, ToastRequest, Transfer,
};
use xo_world::{BlockSet, MAX_Y, MIN_Y, WorldError, column_position};

use super::blocks::MAX_CHANGED_BLOCKS;
use super::copies::CopyError;
use super::{
    Caller, Level, LevelEvent, Member, MemberState, NameTag, PlayerId, PlayerProfile, chunk_of,
    compass_packet, push_packets,
};
use crate::attempt::{Attempt, BlockBreak, BlockPlacement};
use crate::blast::{Blast, MAX_BLAST_POWER, blocks_reached, players_reached};
use crate::chest_menu::{ChestContent, ChestHandler, ChestMenu};
use crate::combat::{Cause, Combat, Harm};
use crate::connection::connected_block;
use crate::container::{new_block_data, partner, separate_chest};
use crate::data::{
    Change, DataAnswer, DataError, DataOutcome, DataRequest, Found, Key, Number, Owner, Standing,
};
use crate::display::Display;
use crate::dropped_item::Terrain;
use crate::effect::{ActiveEffect, Effect, LONGEST_EFFECT_TICKS};
use crate::experience::Experience;
use crate::fact::{Fact, News};
use crate::firework::Firework;
use crate::form::{Answers, Confirm, FormHandler, Menu, Questions};
use crate::furnace::Furnace;
use crate::hall::{Hall, HallError};
use crate::hunger::Hunger;
use crate::inventory::ItemPlace;
use crate::module::{DataHandler, Decision, Module};
use crate::note::Note;
use crate::painting::Motive;
use crate::particle::{Particle, is_valid_name};
use crate::placement::other_half_of_bed;
use crate::projectile::{Aim, Projectile, first_aimed_at};
use crate::puppet::{Puppet, PuppetError, Steering};
use crate::reply::Reply;
use crate::scores::Scores;
use crate::screen::{BossBar, Sidebar, Sound, Title};
use crate::session::{PlaySession, neighbour};
use crate::sign::{MAX_SIGN_CHARACTERS, new_sign_data, with_text};
use crate::station::{EnchantOffer, Station};
use crate::support::is_supported;
use crate::timer::{TimerId, Timers, Work};
use crate::weather::{Weather, lightning};
use crate::zone::Zone;

pub const MAX_FILLED_BLOCKS: u64 = 262_144;
pub const MAX_KEPT_COLUMNS: usize = 1_024;

const FARTHEST: f32 = 30_000_000.0;
const HIGHEST: f32 = 4_096.0;
const ROCKET_SOUND: &str = "firework.launch";
const ROCKET_START: [f32; 3] = [0.0, 0.05, 0.0];
const EXPLOSION_SOUND: &str = "random.explode";
const EXPLOSION_PARTICLE: &str = "minecraft:huge_explosion_emitter";
const FIRST_SEED: u64 = 0x9e37_79b9_7f4a_7c15;

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum EditError {
    #[error(transparent)]
    World(#[from] WorldError),
    #[error("{0} is not a block of the game")]
    UnknownBlock(u32),
    #[error("the zone has {0} blocks, more than {MAX_FILLED_BLOCKS}")]
    TooManyBlocks(u64),
    #[error("no more than {MAX_KEPT_COLUMNS} columns can be kept loaded")]
    TooManyColumns,
    #[error("{0} blocks cannot change at once, only {MAX_CHANGED_BLOCKS}")]
    TooManyChanges(usize),
}

pub struct Control<'a, M: Module> {
    pub(crate) owner: usize,
    pub(crate) level: &'a mut Level,
    pub(crate) out: &'a mut Vec<(PlayerId, LevelEvent)>,
    pub(crate) players: &'a mut BTreeMap<PlayerId, M::Player>,
    pub(crate) timers: &'a mut Timers<M>,
    pub(crate) forms: &'a mut BTreeMap<(PlayerId, u32), FormHandler<M>>,
    pub(crate) chests: &'a mut BTreeMap<PlayerId, ChestHandler<M>>,
    pub(crate) requests: &'a mut BTreeMap<u64, DataHandler<M>>,
}

impl<M: Module> Deref for Control<'_, M> {
    type Target = Level;

    fn deref(&self) -> &Level {
        self.level
    }
}

impl<M: Module> Control<'_, M> {
    #[must_use]
    pub fn players(&self) -> Vec<PlayerId> {
        self.level.playing().collect()
    }

    pub fn player(&mut self, id: PlayerId) -> Option<PlayerControl<'_>> {
        self.level.player(id)?;
        Some(PlayerControl {
            level: self.level,
            out: self.out,
            id,
        })
    }

    pub fn data(&mut self, id: PlayerId) -> Option<&mut M::Player> {
        if self.level.player(id).is_some() {
            return Some(self.players.entry(id).or_default());
        }
        self.players.get_mut(&id)
    }

    pub fn tell(&mut self, id: PlayerId, message: impl Into<String>) {
        let message = message.into();
        let member = self.level.members.get(&id);
        if !message.is_empty() && member.is_some_and(Member::is_reachable) {
            self.level.tell(id, Text::System(message), self.out);
        }
    }

    pub fn broadcast(&mut self, message: impl Into<String>) {
        let message = message.into();
        if !message.is_empty() {
            self.level.broadcast(&Text::System(message), self.out);
        }
    }

    pub fn each_player(&mut self, mut act: impl FnMut(&mut PlayerControl<'_>)) {
        for id in self.players() {
            if let Some(mut player) = self.player(id) {
                act(&mut player);
            }
        }
    }

    pub fn play_sound(&mut self, sound: &Sound, position: [f32; 3]) {
        self.level
            .show_around(position, sound.at(position), self.out);
    }

    pub fn show_particle(&mut self, name: &str, position: [f32; 3]) {
        if is_valid_name(name) {
            self.show_effect(&Particle::named(name), position);
        }
    }

    pub fn show_effect(&mut self, particle: &Particle, position: [f32; 3]) {
        if particle.has_valid_block(&self.level.catalog.blocks)
            && let Some(packet) = particle.at(position)
        {
            self.level.show_around(position, packet, self.out);
        }
    }

    pub fn show_menu(&mut self, id: PlayerId, menu: Menu<M>) -> bool {
        let (json, handler) = menu.into_parts();
        self.show_form(id, json, handler)
    }

    pub fn show_confirm(
        &mut self,
        id: PlayerId,
        confirm: Confirm,
        then: impl FnOnce(&mut M, &mut Control<'_, M>, PlayerId, bool) + Send + 'static,
    ) -> bool {
        let handler = FormHandler::Confirm(Box::new(then));
        self.show_form(id, confirm.into_json(), handler)
    }

    pub fn show_questions(
        &mut self,
        id: PlayerId,
        questions: Questions<M>,
        then: impl FnOnce(&mut M, &mut Control<'_, M>, PlayerId, Answers) + Send + 'static,
    ) -> bool {
        let (json, handler) = questions.into_parts(Box::new(then));
        self.show_form(id, json, handler)
    }

    pub fn close_forms(&mut self, id: PlayerId) {
        self.level.close_forms(id, self.out);
    }

    pub fn show_chest(&mut self, id: PlayerId, menu: ChestMenu<M>) -> bool {
        let (content, handler) = menu.into_parts();
        let menu = self.level.show_chest(id, content, self.out);
        if let Some(menu) = menu {
            self.chests.insert(id, ChestHandler { menu, ..handler });
        }
        menu.is_some()
    }

    pub fn close_chest(&mut self, id: PlayerId) {
        self.level.close_chest(id, self.out);
    }

    fn show_form(&mut self, id: PlayerId, json: String, handler: FormHandler<M>) -> bool {
        let form = self.level.show_form(id, json, self.out);
        if let Some(form) = form {
            self.forms.insert((id, form), handler);
        }
        form.is_some()
    }

    pub fn targets(&self, caller: Caller, target: &Target) -> Result<Vec<PlayerId>, Reply> {
        self.level.targets(caller, target)
    }

    pub fn set_block(&mut self, position: [i32; 3], block: u32) -> Result<(), EditError> {
        self.level.fill(Zone::between(position, position), block)
    }

    pub fn fill(&mut self, zone: Zone, block: u32) -> Result<(), EditError> {
        self.level.fill(zone, block)
    }

    pub fn set_blocks(&mut self, changes: &[([i32; 3], u32)]) -> Result<u32, EditError> {
        self.level.set_blocks(changes)
    }

    pub fn set_second_layer(&mut self, position: [i32; 3], block: u32) -> Result<(), EditError> {
        self.level.set_second_layer(position, block)
    }

    #[must_use]
    pub fn block_drops(&mut self, block: u32) -> Vec<ItemStack> {
        self.level.block_drops(block)
    }

    #[must_use]
    pub fn may_edit(&mut self, zone: Zone) -> bool {
        self.level.may_edit(zone)
    }

    pub fn random_blocks(&mut self, per_sub_chunk: u8, wanted: &BlockSet) -> Vec<([i32; 3], u32)> {
        self.level.random_blocks(per_sub_chunk, wanted)
    }

    pub fn roll(&mut self) -> f64 {
        self.level.dropped.next_roll()
    }

    pub fn drop_block(&mut self, position: [i32; 3]) -> Option<u64> {
        self.level.drop_block(position, None)
    }

    pub fn drop_block_hardening(&mut self, position: [i32; 3], hardened: u32) -> Option<u64> {
        self.level.drop_block(position, Some(hardened))
    }

    pub fn hang(&mut self, position: [i32; 3], face: u8, motive: Motive) -> Option<u64> {
        self.level.hang(position, face, motive)
    }

    pub fn take_down(&mut self, painting: u64, drops: bool) -> bool {
        self.level.take_down(painting, drops)
    }

    pub fn open_frames(&mut self) {
        self.level.has_frames = true;
    }

    pub fn open_stations(&mut self, stations: &[Station]) {
        for station in stations {
            self.level.stations.entry(*station).or_insert(self.owner);
        }
        for column in self.level.world.positions().collect::<Vec<[i32; 2]>>() {
            self.level.stir_column(column);
        }
    }

    pub fn schedule(&mut self, position: [i32; 3], ticks: u32) -> bool {
        self.level.schedule(self.owner, position, ticks)
    }

    pub fn keep_loaded(
        &mut self,
        zone: Zone,
        then: impl FnOnce(&mut M, &mut Control<'_, M>) + Send + 'static,
    ) -> Result<(), EditError> {
        self.level.keep(zone)?;
        self.timers.wait_for(zone, Box::new(then));
        Ok(())
    }

    pub fn once_loaded(
        &mut self,
        zone: Zone,
        work: impl FnOnce(&mut M, &mut Control<'_, M>) + Send + 'static,
    ) -> Result<(), EditError> {
        self.keep_loaded(zone, move |module, level| {
            work(module, level);
            level.level.release(zone);
        })
    }

    pub fn release(&mut self, zone: Zone) {
        self.timers.stop_waiting(zone);
        self.level.release(zone);
    }

    pub fn after(
        &mut self,
        ticks: u64,
        work: impl FnOnce(&mut M, &mut Control<'_, M>) + Send + 'static,
    ) -> TimerId {
        let now = self.level.now();
        self.timers.add(now, ticks, Work::Once(Box::new(work)))
    }

    pub fn every(
        &mut self,
        period: u64,
        work: impl FnMut(&mut M, &mut Control<'_, M>) + Send + 'static,
    ) -> TimerId {
        let now = self.level.now();
        let work = Work::Repeated(period, Box::new(work));
        self.timers.add(now, period, work)
    }

    pub fn cancel(&mut self, timer: TimerId) -> bool {
        self.timers.cancel(timer)
    }

    pub fn add_puppet(&mut self, puppet: Puppet) -> Result<PlayerId, PuppetError> {
        self.level.add_puppet(puppet, self.out)
    }

    pub fn remove_puppet(&mut self, id: PlayerId) -> bool {
        Level::is_puppet(id) && self.level.remove(id, self.out)
    }

    pub fn steer(&mut self, id: PlayerId, steering: Steering) -> bool {
        self.level.steer(id, steering)
    }

    pub fn click(&mut self, id: PlayerId) -> bool {
        self.level.click(id)
    }

    pub fn drop_item(&mut self, position: [i32; 3], stack: ItemStack) -> bool {
        self.level.drop_item(position, stack)
    }

    pub fn remove_dropped_item(&mut self, id: u64) -> bool {
        self.level.dropped.discard(id)
    }

    pub fn clear_dropped_items(&mut self, zone: Zone) {
        let items = self.level.dropped.iter();
        let inside = items.filter(|(_, item)| zone.contains_point(item.position()));
        let inside: Vec<u64> = inside.map(|(id, _)| id).collect();
        for id in inside {
            self.level.dropped.discard(id);
        }
    }

    pub fn set_chest_item(
        &mut self,
        position: [i32; 3],
        slot: usize,
        item: Option<ItemStack>,
    ) -> bool {
        let level = &mut *self.level;
        let containers = &mut level.containers;
        let is_put = containers.put(&mut level.world, position, slot, item);
        level.show_containers();
        is_put
    }

    pub fn set_furnace(&mut self, position: [i32; 3], furnace: Furnace) -> bool {
        self.level.set_furnace(position, &furnace)
    }

    #[must_use]
    pub fn max_stack(&self, item: &ItemStack) -> u16 {
        self.level.catalog.stack_sizes.max(item.network_id).into()
    }

    pub fn write_sign(&mut self, position: [i32; 3], text: &str) -> bool {
        self.level.write_sign(position, text)
    }

    pub fn explode(
        &mut self,
        position: [f32; 3],
        power: f32,
        breaks: impl FnMut([i32; 3], &str) -> bool,
    ) -> Option<Blast> {
        let blast = self.level.explode(position, power, breaks)?;
        self.play_sound(&Sound::new(EXPLOSION_SOUND), position);
        self.show_particle(EXPLOSION_PARTICLE, position);
        Some(blast)
    }

    pub fn launch(
        &mut self,
        projectile: Projectile,
        thrower: Option<PlayerId>,
        position: [f32; 3],
        velocity: [f32; 3],
    ) -> Option<u64> {
        let projectiles = &mut self.level.projectiles;
        projectiles.launch(projectile, thrower, position, velocity)
    }

    pub fn launch_firework(&mut self, firework: Firework, position: [f32; 3]) -> Option<u64> {
        let rocket = Projectile::rocket(firework);
        let id = self.launch(rocket, None, position, ROCKET_START)?;
        self.play_sound(&Sound::new(ROCKET_SOUND), position);
        Some(id)
    }

    pub fn remove_projectile(&mut self, id: u64) -> bool {
        self.level.projectiles.remove(id)
    }

    pub fn show_text(&mut self, position: [f32; 3], text: impl Into<String>) -> Option<u64> {
        self.show_display(Display::text(text).at(position))
    }

    pub fn change_text(&mut self, id: u64, text: impl Into<String>) -> bool {
        self.change_display(id, |display| display.labelled(text))
    }

    pub fn remove_text(&mut self, id: u64) -> bool {
        self.remove_display(id)
    }

    pub fn show_display(&mut self, display: Display) -> Option<u64> {
        let is_possible = self.level.can_show(&display);
        is_possible.then(|| self.level.displays.add(display))?
    }

    pub fn change_display(&mut self, id: u64, change: impl FnOnce(Display) -> Display) -> bool {
        let Some(shown) = self.level.displays.get(id) else {
            return false;
        };
        let next = change(shown.clone());
        self.level.can_show(&next) && self.level.displays.change(id, next)
    }

    pub fn move_display(&mut self, id: u64, position: [f32; 3]) -> bool {
        self.change_display(id, |display| display.at(position))
    }

    pub fn remove_display(&mut self, id: u64) -> bool {
        self.level.displays.remove(id)
    }

    #[must_use]
    pub fn combat(&self) -> Option<Combat> {
        self.level.combat
    }

    pub fn set_combat(&mut self, combat: impl Into<Option<Combat>>) {
        self.level.combat = combat.into();
    }

    pub fn show_health_below_names(&mut self, label: impl Into<String>) {
        let label = Some(label.into());
        self.name_board(|scores, views| scores.name_health(label, views));
    }

    pub fn hide_health_below_names(&mut self) {
        self.name_board(|scores, views| scores.name_health(None, views));
    }

    pub fn show_scores_in_list(&mut self, title: impl Into<String>) {
        let title = Some(title.into());
        self.name_board(|scores, views| scores.name_list(title, views));
    }

    pub fn hide_scores_in_list(&mut self) {
        self.name_board(|scores, views| scores.name_list(None, views));
    }

    fn name_board(
        &mut self,
        name: impl FnOnce(&mut Scores, &mut BTreeMap<PlayerId, Vec<GamePacket>>),
    ) {
        let mut views = BTreeMap::new();
        name(&mut self.level.scores, &mut views);
        for (id, packets) in views {
            push_packets(id, packets, self.out);
        }
    }

    #[must_use]
    pub fn score(&self, id: PlayerId) -> i32 {
        self.level.scores.get(id)
    }

    pub fn set_score(&mut self, id: PlayerId, score: i32) {
        if self.level.player(id).is_some() {
            self.level.scores.set(id, score);
        }
    }

    pub fn set_time(&mut self, time: i64) {
        self.level.set_time(time, self.out);
    }

    pub fn set_daylight_cycle(&mut self, is_moving: bool) {
        self.level.settings.daylight_cycle = is_moving;
    }

    pub fn set_weather(&mut self, weather: Weather) {
        self.level.change_weather(weather, self.out);
    }

    pub fn show_lightning(&mut self, position: [f32; 3]) {
        if position.iter().all(|axis| axis.is_finite()) {
            let bolt = lightning(self.level.next_lightning_id, position);
            self.level.next_lightning_id += 1;
            self.level.show_around(position, bolt, self.out);
        }
    }

    pub fn open_copy(&mut self, template: &str) -> Result<String, CopyError> {
        self.level.open_copy(template)
    }

    pub fn close_world(&mut self, copy: &str) -> bool {
        self.level.close_copy(copy)
    }

    pub fn notify(&mut self, world: &str, message: impl Any + Send + Sync) -> bool {
        let world = self.level.world_called(world);
        if let Some(world) = &world {
            let note = Note::new(self.level.atlas.name.clone(), message);
            self.level.notify(world, note);
        }
        world.is_some()
    }

    pub fn notify_all(&mut self, message: impl Any + Send + Sync) {
        let note = Note::new(self.level.atlas.name.clone(), message);
        self.level.notify_all(note);
    }

    #[must_use]
    pub fn options<T: Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.level.options.get()
    }

    pub fn tell_hall<H: Hall>(&mut self, message: H::Message) -> Result<(), HallError<H::Message>> {
        self.level.tell_hall::<H>(message)
    }

    pub fn send_player(&mut self, id: PlayerId, world: &str) -> bool {
        let world = self.level.world_called(world);
        world.is_some_and(|world| self.level.send_to(id, &world))
    }

    #[must_use]
    pub fn account(&self, id: PlayerId) -> Option<Owner> {
        let profile = self.level.profile(id)?;
        (!Level::is_puppet(id)).then(|| Owner::Player(profile.account()))
    }

    pub fn read<K: Key>(
        &mut self,
        owner: &Owner,
        key: &K,
        then: impl FnOnce(&mut M, &mut Control<'_, M>, Result<Found<K::Value>, DataError>)
        + Send
        + 'static,
    ) {
        self.ask_for_data(DataRequest::read(owner, key), |module, level, answer| {
            then(module, level, answer.and_then(DataOutcome::found::<K>));
        });
    }

    pub fn change(
        &mut self,
        mut change: Change,
        then: impl FnOnce(&mut M, &mut Control<'_, M>, Result<Vec<i64>, DataError>) + Send + 'static,
    ) {
        change.name_players(|account| self.level.name_of_account(account));
        self.ask_for_data(DataRequest::change(change), |module, level, answer| {
            then(module, level, answer.and_then(DataOutcome::totals));
        });
    }

    pub fn top(
        &mut self,
        key: &Number,
        count: u8,
        then: impl FnOnce(&mut M, &mut Control<'_, M>, Result<Vec<Standing>, DataError>)
        + Send
        + 'static,
    ) {
        self.ask_for_data(DataRequest::top(key, count), |module, level, answer| {
            then(module, level, answer.and_then(DataOutcome::standings));
        });
    }

    fn ask_for_data(
        &mut self,
        request: Result<DataRequest, DataError>,
        then: impl FnOnce(&mut M, &mut Control<'_, M>, DataAnswer) + Send + 'static,
    ) {
        let id = self.level.data.ask(request);
        self.requests.insert(id, Box::new(then));
    }

    pub fn stop_server(&mut self) {
        self.level.ask_to_stop();
    }
}

pub struct PlayerControl<'a> {
    pub(super) level: &'a mut Level,
    pub(super) out: &'a mut Vec<(PlayerId, LevelEvent)>,
    pub(super) id: PlayerId,
}

impl PlayerControl<'_> {
    #[must_use]
    pub fn id(&self) -> PlayerId {
        self.id
    }

    #[must_use]
    pub fn profile(&self) -> Option<&PlayerProfile> {
        self.level.profile(self.id)
    }

    #[must_use]
    pub fn session(&self) -> Option<&PlaySession> {
        self.level.player(self.id)
    }

    pub fn tell(&mut self, message: impl Into<String>) -> &mut Self {
        let message = message.into();
        if message.is_empty() {
            return self;
        }
        self.send(GamePacket::Text(Text::System(message)))
    }

    pub fn send(&mut self, packet: GamePacket) -> &mut Self {
        if self.session().is_some() {
            push_packets(self.id, vec![packet], self.out);
        }
        self
    }

    pub fn show_title(&mut self, title: &Title) -> &mut Self {
        self.show(|_, out| title.push(out))
    }

    pub fn clear_title(&mut self) -> &mut Self {
        self.send(GamePacket::SetTitle(SetTitle::Clear))
    }

    pub fn show_action_bar(&mut self, text: impl Into<String>) -> &mut Self {
        self.send(GamePacket::SetTitle(SetTitle::ActionBar(text.into())))
    }

    pub fn show_tip(&mut self, text: impl Into<String>) -> &mut Self {
        self.show_text(Text::Tip, text.into())
    }

    pub fn show_popup(&mut self, text: impl Into<String>) -> &mut Self {
        self.show_text(Text::Popup, text.into())
    }

    pub fn show_jukebox_popup(&mut self, text: impl Into<String>) -> &mut Self {
        self.show_text(Text::JukeboxPopup, text.into())
    }

    pub fn show_toast(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
    ) -> &mut Self {
        self.send(GamePacket::ToastRequest(ToastRequest {
            title: title.into(),
            message: message.into(),
        }))
    }

    pub fn show_sidebar(&mut self, sidebar: &Sidebar) -> &mut Self {
        self.show(|session, out| session.show_sidebar(Some(sidebar), out))
    }

    pub fn hide_sidebar(&mut self) -> &mut Self {
        self.show(|session, out| session.show_sidebar(None, out))
    }

    pub fn show_boss_bar(&mut self, bar: &BossBar) -> &mut Self {
        self.show(|session, out| session.show_boss_bar(Some(bar), out))
    }

    pub fn hide_boss_bar(&mut self) -> &mut Self {
        self.show(|session, out| session.show_boss_bar(None, out))
    }

    pub fn play_sound(&mut self, sound: &Sound) -> &mut Self {
        self.show(|session, out| out.push(sound.at(session.position())))
    }

    pub fn stop_sound(&mut self, name: impl Into<String>) -> &mut Self {
        self.send(GamePacket::StopSound(StopSound::Named(name.into())))
    }

    pub fn stop_all_sounds(&mut self) -> &mut Self {
        self.send(GamePacket::StopSound(StopSound::All))
    }

    pub fn show_particle(&mut self, name: &str, position: [f32; 3]) -> &mut Self {
        if is_valid_name(name) {
            self.show_effect(&Particle::named(name), position);
        }
        self
    }

    pub fn show_effect(&mut self, particle: &Particle, position: [f32; 3]) -> &mut Self {
        if particle.has_valid_block(&self.level.catalog.blocks)
            && let Some(packet) = particle.at(position)
        {
            self.send(packet);
        }
        self
    }

    fn show_text(&mut self, kind: fn(String) -> Text, text: String) -> &mut Self {
        if text.is_empty() {
            return self;
        }
        self.send(GamePacket::Text(kind(text)))
    }

    pub fn set_name_tag(&mut self, text: impl Into<String>) -> &mut Self {
        let text = text.into();
        self.rename(|tag| tag.name = Some(text))
    }

    pub fn clear_name_tag(&mut self) -> &mut Self {
        self.rename(|tag| tag.name = None)
    }

    pub fn set_list_name(&mut self, name: impl Into<String>) -> &mut Self {
        self.level.list_as(self.id, Some(name.into()), self.out);
        self
    }

    pub fn clear_list_name(&mut self) -> &mut Self {
        self.level.list_as(self.id, None, self.out);
        self
    }

    pub fn set_text_below_name(&mut self, text: impl Into<String>) -> &mut Self {
        let text = text.into();
        self.rename(|tag| tag.below = text)
    }

    fn rename(&mut self, rename: impl FnOnce(&mut NameTag)) -> &mut Self {
        if let Some(member) = self.level.members.get_mut(&self.id) {
            rename(&mut member.name_tag);
            member.name_tag.has_changed = true;
            member.touched = true;
        }
        self
    }

    pub fn hide_player(&mut self, other: PlayerId) -> &mut Self {
        if other != self.id && self.level.members.contains_key(&other) {
            self.see(other, |hidden| hidden.insert(other));
        }
        self
    }

    pub fn show_player(&mut self, other: PlayerId) -> &mut Self {
        self.see(other, |hidden| hidden.remove(&other));
        self
    }

    fn see(&mut self, other: PlayerId, change: impl FnOnce(&mut BTreeSet<PlayerId>) -> bool) {
        let member = self.level.members.get_mut(&self.id);
        let has_changed = member.is_some_and(|member| change(&mut member.hidden));
        if has_changed && let Some(other) = self.level.members.get_mut(&other) {
            other.reappears = true;
            other.touched = true;
        }
    }

    pub fn transfer(&mut self, address: impl Into<String>, port: u16) -> bool {
        let address = address.into();
        let transfer = Transfer { address, port };
        self.level.transfer(self.id, transfer, self.out)
    }

    pub fn kick(&mut self, reason: &str) {
        self.level.expel(self.id, reason, self.out);
    }

    pub fn send_to(&mut self, world: &str) -> bool {
        let world = self.level.world_called(world);
        world.is_some_and(|world| self.level.send_to(self.id, &world))
    }

    pub fn teleport(&mut self, position: [f32; 3]) -> bool {
        is_inside(position) && self.level.move_player(self.id, position, self.out)
    }

    pub fn teleport_facing(&mut self, position: [f32; 3], rotation: [f32; 2]) -> bool {
        let is_valid = is_inside(position) && rotation.iter().all(|angle| angle.is_finite());
        is_valid
            && self
                .level
                .place(self.id, position, Some(rotation), self.out)
    }

    pub fn freeze(&mut self) -> &mut Self {
        self.show(|session, out| session.freeze(true, out))
    }

    pub fn unfreeze(&mut self) -> &mut Self {
        self.show(|session, out| session.freeze(false, out))
    }

    pub fn set_game_mode(&mut self, mode: GameMode) -> &mut Self {
        self.level.set_mode(self.id, mode, self.out);
        self
    }

    pub fn allow_flight(&mut self, is_allowed: bool) -> &mut Self {
        self.change(|session, out| session.allow_flight(is_allowed, out))
    }

    pub fn set_walk_speed(&mut self, speed: f32) -> &mut Self {
        self.change(|session, out| session.set_walk_speed(speed, out))
    }

    pub fn set_fly_speed(&mut self, speed: f32) -> &mut Self {
        self.change(|session, out| session.set_fly_speed(speed, out))
    }

    pub fn hurt(&mut self, amount: f32, cause: Cause) -> &mut Self {
        self.hurt_with(amount, cause, None)
    }

    pub fn hurt_with(
        &mut self,
        amount: f32,
        cause: Cause,
        weapon: impl Into<Option<ItemStack>>,
    ) -> &mut Self {
        self.harm(Harm::Given {
            amount,
            cause,
            weapon: weapon.into(),
            push: None,
        })
    }

    pub fn strike(
        &mut self,
        amount: f32,
        cause: Cause,
        weapon: impl Into<Option<ItemStack>>,
        push: [f32; 3],
    ) -> &mut Self {
        self.harm(Harm::Given {
            amount,
            cause,
            weapon: weapon.into(),
            push: Some(push),
        })
    }

    pub fn kill(&mut self) -> &mut Self {
        self.harm(Harm::Death)
    }

    fn harm(&mut self, harm: Harm) -> &mut Self {
        self.level.harms.push((self.id, harm));
        self
    }

    pub fn heal(&mut self, amount: f32) -> &mut Self {
        self.show(|session, out| session.heal(amount, out))
    }

    pub fn ignite(&mut self, ticks: u64) -> &mut Self {
        let ticks = u32::try_from(ticks).unwrap_or(u32::MAX);
        self.change(|session, out| session.ignite(ticks, out))
    }

    pub fn extinguish(&mut self) -> &mut Self {
        self.change(PlaySession::extinguish)
    }

    pub fn set_air(&mut self, air: u16) -> &mut Self {
        self.change(|session, out| session.set_air(air, out))
    }

    pub fn set_burning(&mut self, is_burning: bool) -> &mut Self {
        self.change(|session, out| session.set_burning(is_burning, out))
    }

    pub fn show_experience(&mut self, level: u16, progress: f32) -> &mut Self {
        self.show(|session, out| session.show_experience(level, progress, out))
    }

    pub fn hide_hud(&mut self, elements: &[HudElement]) -> &mut Self {
        self.show(|session, out| session.hide_hud(elements, out))
    }

    pub fn show_hud(&mut self) -> &mut Self {
        self.show(PlaySession::show_hud)
    }

    pub fn point_compass(&mut self, position: [f32; 3]) -> &mut Self {
        self.send(compass_packet(position))
    }

    pub fn set_food(&mut self, food: u8) -> &mut Self {
        self.change(|session, out| session.set_food(food, out))
    }

    pub fn set_hunger(&mut self, hunger: Hunger) -> &mut Self {
        self.change(|session, out| session.set_hunger(hunger, out))
    }

    pub fn pause_hunger(&mut self, is_paused: bool) -> &mut Self {
        self.change(|session, _| session.pause_hunger(is_paused))
    }

    pub fn set_experience(&mut self, experience: Experience) -> &mut Self {
        self.show(|session, out| session.set_experience(experience, out))
    }

    pub fn offer_enchantments(&mut self, offers: &[EnchantOffer]) -> &mut Self {
        self.show(|session, out| session.offer_enchantments(offers, out))
    }

    pub fn set_max_health(&mut self, max: f32) -> &mut Self {
        self.show(|session, out| session.set_max_health(max, out))
    }

    pub fn push(&mut self, velocity: [f32; 3]) -> &mut Self {
        self.show(|session, out| session.push(velocity, out))
    }

    pub fn lift(&mut self, velocity: [f32; 3]) -> &mut Self {
        self.show(|session, _| session.lift()).push(velocity)
    }

    pub fn add_effect(&mut self, effect: Effect, level: u8, ticks: u64) -> &mut Self {
        let active = ActiveEffect {
            effect,
            level,
            ticks: u32::try_from(ticks).unwrap_or(LONGEST_EFFECT_TICKS),
        };
        self.change(|session, out| {
            if session.is_alive() {
                session.add_effect(active, out);
            }
        })
    }

    pub fn remove_effect(&mut self, effect: Effect) -> &mut Self {
        self.change(|session, out| session.remove_effect(effect, out))
    }

    pub fn clear_effects(&mut self) -> &mut Self {
        self.change(PlaySession::clear_effects)
    }

    pub fn protect(&mut self, ticks: u64) -> &mut Self {
        let now = self.level.now();
        self.show(|session, _| session.vitals_mut().protect(now, ticks))
    }

    pub fn set_respawn(&mut self, position: [f32; 3]) -> &mut Self {
        if is_inside(position) {
            self.show(|session, _| session.set_respawn_point(Some(position)));
        }
        self
    }

    pub fn sleep(&mut self, position: [i32; 3]) -> bool {
        self.level.lay_down(self.id, position, self.out)
    }

    pub fn wake(&mut self) -> &mut Self {
        self.level.wake(self.id, self.out);
        self
    }

    pub fn live_at_bed(&mut self, position: [i32; 3]) -> bool {
        self.level.settle_at_bed(self.id, position)
    }

    pub fn respawn(&mut self) -> &mut Self {
        self.level.revive(self.id, self.out);
        self
    }

    pub fn keep_state(&mut self) -> bool {
        let Some(member) = self.level.members.get_mut(&self.id) else {
            return false;
        };
        let Some(session) = member.session().filter(|_| member.kept.is_none()) else {
            return false;
        };
        let (record, respawn) = (session.record(), session.respawn_point());
        member.kept = Some(record);
        member.kept_respawn = respawn;
        true
    }

    pub fn restore_state(&mut self) -> bool {
        let member = self.level.members.get_mut(&self.id);
        let kept = member.and_then(|member| Some((member.kept.take()?, member.kept_respawn)));
        let Some((record, respawn)) = kept else {
            return false;
        };
        self.respawn();
        let default = self.session().map(PlaySession::default_mode);
        if let Some(mode) = record.game_mode.or(default) {
            self.set_game_mode(mode);
        }
        let position = record.position;
        self.change(|session, out| {
            session.set_respawn_point(respawn);
            session.restore_health(&record, out);
            session.restore_nourishment(&record, out);
            session.restore_items(record.items, out);
        });
        self.level.move_player(self.id, position, self.out)
    }

    pub fn give(&mut self, stack: ItemStack) -> u16 {
        self.level.give_item(self.id, stack)
    }

    #[allow(clippy::cast_possible_truncation)]
    pub fn give_or_drop(&mut self, stack: ItemStack) {
        let given = self.give(stack.clone());
        let left = stack.count.saturating_sub(given);
        let Some(position) = self.session().map(PlaySession::position) else {
            return;
        };
        if left > 0 {
            let rest = ItemStack {
                count: left,
                ..stack
            };
            self.level
                .drop_item(position.map(|axis| axis.floor() as i32), rest);
        }
    }

    #[must_use]
    pub fn count_item(&self, name: &str) -> u32 {
        let item = self.level.item(name, 1);
        let inventory = self.session().map(PlaySession::inventory);
        let count = inventory.zip(item);
        count.map_or(0, |(inventory, item)| inventory.count_item(item.network_id))
    }

    pub fn take_item(&mut self, name: &str, count: u32) -> bool {
        let Some(item) = self.level.item(name, 1) else {
            return false;
        };
        let mut is_taken = false;
        self.change(|session, _| is_taken = session.take_item(item.network_id, count));
        is_taken
    }

    #[must_use]
    pub fn aims_at(&self, distance: f32) -> Option<Aim> {
        let (eyes, ahead) = self.session()?.aim();
        let mut targets = self.level.bodies();
        targets.retain(|target| self.level.sees(self.id, target.id));
        let terrain = Terrain {
            world: &self.level.world,
            blocks: &self.level.catalog.blocks,
            collision: &self.level.catalog.collision,
        };
        first_aimed_at(terrain, &targets, eyes, ahead, distance)
    }

    pub fn throw(&mut self, projectile: Projectile, speed: f32) -> Option<u64> {
        let (eyes, ahead) = self.session().filter(|session| session.is_alive())?.aim();
        let velocity = ahead.map(|axis| axis * speed);
        let projectiles = &mut self.level.projectiles;
        projectiles.launch(projectile, Some(self.id), eyes, velocity)
    }

    pub fn cool_down(&mut self, name: &str, ticks: u32) -> bool {
        let Some(item) = self.level.item(name, 1) else {
            return false;
        };
        let category = name.strip_prefix("minecraft:").unwrap_or(name);
        self.show(|session, out| session.cool_down(item.network_id, category, ticks, out));
        true
    }

    #[must_use]
    pub fn is_cooling_down(&self, name: &str) -> bool {
        let item = self.level.item(name, 1);
        let session = self.session().zip(item);
        session.is_some_and(|(session, item)| session.is_cooling_down(item.network_id))
    }

    pub fn set_item(&mut self, slot: usize, item: Option<ItemStack>) -> &mut Self {
        self.change(|session, _| session.set_item(ItemPlace::Slot(slot), item))
    }

    pub fn set_armour(&mut self, piece: usize, item: Option<ItemStack>) -> &mut Self {
        self.change(|session, _| session.set_item(ItemPlace::Armour(piece), item))
    }

    pub fn set_offhand(&mut self, item: Option<ItemStack>) -> &mut Self {
        self.change(|session, _| session.set_item(ItemPlace::Offhand, item))
    }

    pub fn clear_items(&mut self) -> &mut Self {
        self.change(|session, _| {
            session.clear_items();
        })
    }

    pub fn hold(&mut self, hotbar_slot: u8) -> &mut Self {
        self.change(|session, out| session.hold(hotbar_slot, out))
    }

    pub fn damage_held(&mut self, blows: u32) -> &mut Self {
        self.level
            .wear(self.id, self.out, |session, roll, packets| {
                session.damage_held(blows, roll, packets)
            });
        self
    }

    #[must_use]
    pub fn may_place(&mut self, position: [i32; 3], block: u32) -> bool {
        if self.session().is_none()
            || self
                .level
                .check_editable(Zone::between(position, position))
                .is_err()
            || self.level.catalog.blocks.state(block).is_none()
        {
            return false;
        }
        let placed = BlockPlacement {
            position,
            block,
            positions: vec![position],
        };
        self.level.ask(self.id, Attempt::Place(&placed)) == Decision::Allow
    }

    #[must_use]
    pub fn may_break(&mut self, position: [i32; 3]) -> bool {
        if self.session().is_none()
            || self
                .level
                .check_editable(Zone::between(position, position))
                .is_err()
        {
            return false;
        }
        let Some(block) = self.level.world.block(position) else {
            return false;
        };
        let mut broken = BlockBreak {
            position,
            block,
            positions: vec![position],
            drops: Vec::new(),
        };
        self.level.ask(self.id, Attempt::Break(&mut broken)) == Decision::Allow
    }

    fn change(&mut self, change: impl FnOnce(&mut PlaySession, &mut Vec<GamePacket>)) -> &mut Self {
        self.show(change);
        if let Some(member) = self.level.members.get_mut(&self.id) {
            member.touched = true;
        }
        self
    }

    fn show(&mut self, show: impl FnOnce(&mut PlaySession, &mut Vec<GamePacket>)) -> &mut Self {
        if let Some(member) = self.level.members.get_mut(&self.id)
            && let MemberState::Playing(session) = &mut member.state
        {
            let mut packets = Vec::new();
            show(session, &mut packets);
            push_packets(self.id, packets, self.out);
        }
        self
    }
}

impl Level {
    pub(super) fn playing(&self) -> impl Iterator<Item = PlayerId> {
        let playing = |(id, member): (&PlayerId, &Member)| member.session().map(|_| *id);
        self.members.iter().filter_map(playing)
    }

    fn can_show(&self, display: &Display) -> bool {
        let block = display.shown_block();
        block.is_none_or(|block| self.catalog.blocks.state(block).is_some())
            && display
                .viewer()
                .is_none_or(|viewer| self.player(viewer).is_some())
    }

    fn show_chest(
        &mut self,
        id: PlayerId,
        content: ChestContent,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) -> Option<u32> {
        let member = self.members.get_mut(&id)?;
        let MemberState::Playing(session) = &mut member.state else {
            return None;
        };
        self.last_form = self.last_form.wrapping_add(1);
        let mut packets = Vec::new();
        session.close_container(
            &mut self.world,
            &mut self.containers,
            &mut self.dropped,
            None,
            &mut packets,
        );
        let is_shown = session.show_menu(&self.world, self.last_form, content, &mut packets);
        push_packets(id, packets, out);
        self.show_containers();
        is_shown.then_some(self.last_form)
    }

    fn close_chest(&mut self, id: PlayerId, out: &mut Vec<(PlayerId, LevelEvent)>) {
        if let Some(member) = self.members.get_mut(&id)
            && let MemberState::Playing(session) = &mut member.state
        {
            let mut packets = Vec::new();
            session.close_menu(&self.world, &mut packets);
            push_packets(id, packets, out);
        }
    }

    fn show_form(
        &mut self,
        id: PlayerId,
        json: String,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) -> Option<u32> {
        let member = self.members.get_mut(&id)?;
        member.session()?;
        if !member.forms.has_room() {
            return None;
        }
        self.last_form = self.last_form.wrapping_add(1);
        let form = self.last_form;
        let mut packets = Vec::new();
        let request = FormRequest { id: form, json };
        member.forms.add(request, self.ticks, &mut packets);
        push_packets(id, packets, out);
        Some(form)
    }

    fn close_forms(&mut self, id: PlayerId, out: &mut Vec<(PlayerId, LevelEvent)>) {
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        let mut packets = Vec::new();
        let closed = member.forms.close(&mut packets).into_iter();
        self.facts
            .extend(closed.map(|form| News::Of(id, Fact::Answered(form, None))));
        push_packets(id, packets, out);
    }

    pub(super) fn show_around(
        &self,
        position: [f32; 3],
        packet: GamePacket,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        let chunk = chunk_of(position);
        for (&id, member) in &self.members {
            let session = member.session();
            if session.is_some_and(|session| session.chunks().is_sent(chunk)) {
                push_packets(id, vec![packet.clone()], out);
            }
        }
    }

    fn fill(&mut self, zone: Zone, block: u32) -> Result<(), EditError> {
        self.fill_where(zone, |_, _| Some(block)).map(|_| ())
    }

    pub(super) fn fill_where(
        &mut self,
        zone: Zone,
        choose: impl Fn([i32; 3], u32) -> Option<u32>,
    ) -> Result<u64, EditError> {
        self.check_editable(zone)?;
        let mut changed = 0;
        for position in zone.blocks() {
            let Some(current) = self.world.block(position) else {
                continue;
            };
            if let Some(block) = choose(position, current).filter(|block| *block != current) {
                let state = self.catalog.blocks.state(block);
                let name = &state.ok_or(EditError::UnknownBlock(block))?.name;
                let data = new_block_data(name);
                self.put_block(position, block, data)?;
                changed += 1;
            }
        }
        if changed > 0 || !self.answers_an_edit {
            self.show_containers();
            self.facts.push_back(News::Edited(zone));
        }
        Ok(changed)
    }

    pub(super) fn check_editable(&self, zone: Zone) -> Result<(), EditError> {
        self.check_loaded(zone)?;
        match zone
            .columns()
            .find(|column| !self.world.is_editable(*column))
        {
            Some(column) => Err(WorldError::Protected(column).into()),
            None => Ok(()),
        }
    }

    pub(super) fn check_loaded(&self, zone: Zone) -> Result<(), EditError> {
        for corner in [zone.min(), zone.max()] {
            if !(MIN_Y..=MAX_Y).contains(&corner[1]) {
                return Err(WorldError::OutOfBounds(corner).into());
            }
        }
        let volume = zone.volume();
        if volume > MAX_FILLED_BLOCKS {
            return Err(EditError::TooManyBlocks(volume));
        }
        match zone.columns().find(|column| !self.world.is_loaded(*column)) {
            Some(column) => Err(WorldError::NotLoaded(column).into()),
            None => Ok(()),
        }
    }

    pub(super) fn put_block(
        &mut self,
        position: [i32; 3],
        block: u32,
        data: Option<NbtTag>,
    ) -> Result<(), EditError> {
        let chest = partner(&self.catalog.blocks, &self.world, position);
        self.world.drain(position)?;
        self.world.set(position, block)?;
        match data {
            Some(data) => self.world.set_block_data(position, data)?,
            None => self.world.clear_block_data(position)?,
        }
        self.record_change(position, None);
        self.containers.forget(&mut self.world, position);
        if let Some(chest) = chest
            && separate_chest(&mut self.world, chest)
        {
            self.record_change(chest, None);
        }
        Ok(())
    }

    fn write_sign(&mut self, position: [i32; 3], text: &str) -> bool {
        let block = self.world.block(position);
        let state = block.and_then(|block| self.catalog.blocks.state(block));
        let Some(new) = state.and_then(|state| new_sign_data(&state.name)) else {
            return false;
        };
        let text = text.chars().take(MAX_SIGN_CHARACTERS).collect();
        let current = self.world.block_data(position);
        let current = current.map_or(new, |data| (**data).clone());
        let Some(next) = with_text(&current, true, text) else {
            return true;
        };
        let is_written = self.world.set_block_data(position, next).is_ok();
        if is_written {
            self.record_change(position, None);
        }
        is_written
    }

    fn explode(
        &mut self,
        position: [f32; 3],
        power: f32,
        mut breaks: impl FnMut([i32; 3], &str) -> bool,
    ) -> Option<Blast> {
        if !position
            .iter()
            .chain([&power])
            .all(|number| number.is_finite())
            || power <= 0.0
        {
            return None;
        }
        let power = power.min(MAX_BLAST_POWER);
        let center = position.map(f64::from);
        let terrain = Terrain {
            world: &self.world,
            blocks: &self.catalog.blocks,
            collision: &self.catalog.collision,
        };
        let reached = players_reached(terrain, &self.bodies(), center, power);
        let seed = self.ticks ^ FIRST_SEED;
        let blocks = blocks_reached(terrain, &self.catalog.mining, center, power, seed);
        let mut blast = Blast {
            reached,
            ..Blast::default()
        };
        for place in blocks {
            let block = self.world.block(place);
            let state = block.and_then(|block| self.catalog.blocks.state(block));
            if state.is_some_and(|state| breaks(place, &state.name)) {
                self.clear(place, &mut blast);
            }
        }
        let mut next = 0;
        while let Some((place, _)) = blast.broken.get(next).copied() {
            next += 1;
            for beside in (0..6).filter_map(|face| neighbour(place, face)) {
                if !self.stands(beside) {
                    self.clear(beside, &mut blast);
                }
            }
        }
        for (place, _) in &blast.broken {
            for beside in (0..6).filter_map(|face| neighbour(*place, face)) {
                self.reconnect(beside);
            }
        }
        if !blast.broken.is_empty() {
            self.show_containers();
        }
        let edited = blast
            .broken
            .iter()
            .map(|(place, _)| Zone::between(*place, *place));
        self.facts.extend(edited.map(News::Edited));
        Some(blast)
    }

    pub(super) fn reconnect(&mut self, position: [i32; 3]) {
        let Some(block) = self.world.block(position) else {
            return;
        };
        let around = |side| self.world.block(neighbour(position, side)?);
        let (blocks, shapes) = (&self.catalog.blocks, &self.catalog.collision);
        let connected = connected_block(blocks, shapes, block, &around);
        if connected != block && self.world.set_state(position, connected).is_ok() {
            self.record_change(position, None);
        }
    }

    pub(super) fn stands(&self, position: [i32; 3]) -> bool {
        let around = |side| self.world.block(neighbour(position, side)?);
        self.world.block(position).is_none_or(|block| {
            is_supported(
                &self.catalog.blocks,
                &self.catalog.collision,
                block,
                &around,
            )
        })
    }

    pub(super) fn clear(&mut self, position: [i32; 3], blast: &mut Blast) {
        let air = self.world.air();
        let bed = other_half_of_bed(&self.catalog.blocks, &self.world, position);
        let chest = partner(&self.catalog.blocks, &self.world, position);
        for part in [Some(position), bed].into_iter().flatten() {
            let Some(block) = self.world.block(part).filter(|block| *block != air) else {
                continue;
            };
            let Some(contents) = self.dropped.contents_to_scatter(&self.world, part) else {
                continue;
            };
            if !self.world.is_editable(column_position(part))
                || self.world.drain(part).is_err()
                || self.world.set(part, air).is_err()
            {
                continue;
            }
            self.record_change(part, None);
            self.containers.forget(&mut self.world, part);
            blast.broken.push((part, block));
            let contents = contents.into_iter().map(|stack| (part, stack));
            blast.spilled.extend(contents);
        }
        if self.world.block(position) == Some(air)
            && let Some(chest) = chest
            && separate_chest(&mut self.world, chest)
        {
            self.record_change(chest, None);
        }
    }

    pub(super) fn keep(&mut self, zone: Zone) -> Result<(), EditError> {
        let count = zone.column_count();
        if count > MAX_KEPT_COLUMNS as u64 {
            return Err(EditError::TooManyColumns);
        }
        let new = zone
            .columns()
            .filter(|column| !self.kept.contains_key(column));
        if self.kept.len() + new.count() > MAX_KEPT_COLUMNS {
            return Err(EditError::TooManyColumns);
        }
        for column in zone.columns() {
            *self.kept.entry(column).or_default() += 1;
        }
        Ok(())
    }

    pub(super) fn release(&mut self, zone: Zone) {
        if zone.column_count() > MAX_KEPT_COLUMNS as u64 {
            return;
        }
        for column in zone.columns() {
            if let Entry::Occupied(mut kept) = self.kept.entry(column) {
                *kept.get_mut() -= 1;
                if *kept.get() == 0 {
                    kept.remove();
                }
            }
        }
    }

    fn drop_item(&mut self, position: [i32; 3], stack: ItemStack) -> bool {
        let largest = u16::from(self.catalog.stack_sizes.max(stack.network_id)).max(1);
        let piles = usize::from(stack.count.div_ceil(largest));
        let room = self.dropped.room(&self.world, column_position(position));
        let is_dropped = (1..=room).contains(&piles);
        if is_dropped {
            let mut left = stack.count;
            let piles = std::iter::from_fn(|| {
                let count = left.min(largest);
                left -= count;
                let pile = ItemStack {
                    count,
                    ..stack.clone()
                };
                (count > 0).then_some(pile)
            });
            self.dropped.scatter(position, piles.collect());
        }
        is_dropped
    }

    pub(super) fn change_weather(
        &mut self,
        weather: Weather,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        if self.weather == weather {
            return;
        }
        self.weather = weather;
        let ids: Vec<PlayerId> = self.playing().collect();
        for id in ids {
            push_packets(id, weather.packets().into(), out);
        }
    }

    pub(super) fn take_items(&mut self, id: PlayerId) -> u32 {
        let Some(member) = self.members.get_mut(&id) else {
            return 0;
        };
        let MemberState::Playing(session) = &mut member.state else {
            return 0;
        };
        member.touched = true;
        session.clear_items()
    }

    pub(super) fn give_item(&mut self, id: PlayerId, stack: ItemStack) -> u16 {
        let Some(member) = self.members.get_mut(&id) else {
            return 0;
        };
        let MemberState::Playing(session) = &mut member.state else {
            return 0;
        };
        member.touched = true;
        session.receive(&self.world, &mut self.dropped, stack)
    }

    pub(super) fn move_player(
        &mut self,
        id: PlayerId,
        position: [f32; 3],
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) -> bool {
        self.place(id, position, None, out)
    }

    fn place(
        &mut self,
        id: PlayerId,
        position: [f32; 3],
        rotation: Option<[f32; 2]>,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) -> bool {
        let Some(member) = self.members.get_mut(&id) else {
            return false;
        };
        member.touched = true;
        let MemberState::Playing(session) = &mut member.state else {
            return false;
        };
        let mut packets = Vec::new();
        session.stop_digging();
        let mode = match rotation {
            Some(rotation) => {
                session.turn(rotation);
                MOVE_MODE_TELEPORT
            }
            None => MOVE_MODE_RESET,
        };
        session.teleport(position, mode, &mut packets);
        push_packets(id, packets, out);
        true
    }

    pub(super) fn set_mode(
        &mut self,
        id: PlayerId,
        mode: GameMode,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        let Some(member) = self.members.get_mut(&id) else {
            return;
        };
        let MemberState::Playing(session) = &mut member.state else {
            return;
        };
        member.touched = true;
        member.reappears = true;
        let is_new = session.game_mode() != mode;
        let mut packets = Vec::new();
        session.close_container(
            &mut self.world,
            &mut self.containers,
            &mut self.dropped,
            None,
            &mut packets,
        );
        session.stop_digging();
        if mode == GameMode::Spectator {
            session.get_up(&self.world, &mut packets);
        }
        session.set_game_mode(mode, &mut packets);
        push_packets(id, packets, out);
        if is_new {
            self.facts.push_back(News::Of(id, Fact::ChangedMode(mode)));
        }
        self.show_containers();
    }
}

pub(crate) fn is_inside([x, y, z]: [f32; 3]) -> bool {
    x.abs() <= FARTHEST && z.abs() <= FARTHEST && (MIN_Y as f32..=HIGHEST).contains(&y)
}
