use xo_protocol::{Disconnect, GamePacket};
use xo_world::Column;

use super::{Level, LevelEvent, LoadedPlayer, PlayerId, PlayerProfile};
use crate::options::ModuleOptions;

type Events = Vec<(PlayerId, LevelEvent)>;

impl Level {
    pub fn join(&mut self, id: PlayerId, profile: PlayerProfile, out: &mut Events) {
        self.settle(out, |level, out| level.admit(id, profile, out));
    }

    pub fn load_player(&mut self, id: PlayerId, loaded: LoadedPlayer, out: &mut Events) {
        self.settle(out, |level, out| level.add_record(id, loaded, out));
    }

    pub fn load(&mut self, position: [i32; 2], column: Column, out: &mut Events) {
        self.settle(out, |level, out| level.add_column(position, column, out));
    }

    pub fn leave(&mut self, id: PlayerId, out: &mut Events) -> bool {
        self.settle(out, |level, out| level.remove(id, out))
    }

    pub fn handle(&mut self, id: PlayerId, packet: GamePacket, out: &mut Events) {
        self.settle(out, |level, out| level.receive(id, packet, out));
    }

    pub fn start(&mut self, out: &mut Events) {
        self.settle(out, |level, out| {
            level.with_modules(out, |modules, level, out| modules.started(level, out));
        });
    }

    pub fn change_options(&mut self, options: ModuleOptions, out: &mut Events) {
        self.options = options;
        self.settle(out, |level, out| {
            level.with_modules(out, |modules, level, out| modules.reloaded(level, out));
        });
    }

    pub fn tick(&mut self, out: &mut Events) {
        self.settle(out, Self::pass_tick);
    }

    pub fn close(&mut self, reason: &Disconnect, out: &mut Events) {
        self.settle(out, |level, out| level.shut(Some(reason), out));
    }

    pub(super) fn settle<R>(
        &mut self,
        out: &mut Events,
        change: impl FnOnce(&mut Self, &mut Events) -> R,
    ) -> R {
        let first = out.len();
        let result = change(self, out);
        self.report(out);
        self.send_departures(out);
        if let Some(sent) = out.get_mut(first..) {
            self.modules.screen(sent);
            self.note_failures();
        }
        self.reach_puppets(first, out);
        result
    }
}
