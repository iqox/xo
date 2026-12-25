use std::collections::VecDeque;

use super::{Level, LevelEvent, MAX_RECENT_PLAYERS, PlayerId, PlayerProfile};
use crate::data::{DataAnswer, DataError, DataRequest};
use crate::record::AccountKey;

pub const MAX_WAITING_DATA_REQUESTS: usize = 256;

#[derive(Debug, Default)]
pub(crate) struct DataDesk {
    last_id: u64,
    waiting: usize,
    outgoing: Vec<(u64, DataRequest)>,
    refused: Vec<(u64, DataAnswer)>,
}

impl DataDesk {
    pub(crate) fn ask(&mut self, request: Result<DataRequest, DataError>) -> u64 {
        self.last_id += 1;
        match request {
            Ok(request) if self.waiting < MAX_WAITING_DATA_REQUESTS => {
                self.waiting += 1;
                self.outgoing.push((self.last_id, request));
            }
            Ok(_) => self.refused.push((self.last_id, Err(DataError::Busy))),
            Err(err) => self.refused.push((self.last_id, Err(err))),
        }
        self.last_id
    }

    pub(crate) fn take_requests(&mut self) -> Vec<(u64, DataRequest)> {
        std::mem::take(&mut self.outgoing)
    }

    pub(crate) fn refuse(&mut self, id: u64, err: DataError) {
        self.waiting = self.waiting.saturating_sub(1);
        self.refused.push((id, Err(err)));
    }

    pub(crate) fn has_refused(&self) -> bool {
        !self.refused.is_empty()
    }

    pub(crate) fn take_refused(&mut self) -> Vec<(u64, DataAnswer)> {
        std::mem::take(&mut self.refused)
    }

    pub(crate) fn receive(&mut self, answers: usize) {
        self.waiting = self.waiting.saturating_sub(answers);
    }
}

#[derive(Debug, Default)]
pub(super) struct Departed(VecDeque<(AccountKey, String)>);

impl Departed {
    pub(super) fn remember(&mut self, profile: &PlayerProfile) {
        let account = profile.account();
        self.0.retain(|(known, _)| *known != account);
        self.0.truncate(MAX_RECENT_PLAYERS - 1);
        self.0.push_front((account, profile.name.clone()));
    }
}

impl Level {
    pub fn take_data_requests(&mut self) -> Vec<(u64, DataRequest)> {
        self.data.take_requests()
    }

    pub fn refuse_data_request(&mut self, id: u64, err: DataError) {
        self.data.refuse(id, err);
    }

    pub fn answer_data_requests(
        &mut self,
        answers: Vec<(u64, DataAnswer)>,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        self.data.receive(answers.len());
        self.settle(out, |level, out| level.pass_answers(answers, out));
    }

    pub(super) fn tell_refused_requests(&mut self, out: &mut Vec<(PlayerId, LevelEvent)>) {
        let refused = self.data.take_refused();
        if !refused.is_empty() {
            self.pass_answers(refused, out);
        }
    }

    fn pass_answers(
        &mut self,
        answers: Vec<(u64, DataAnswer)>,
        out: &mut Vec<(PlayerId, LevelEvent)>,
    ) {
        self.with_modules(out, |modules, level, out| {
            for (id, answer) in answers {
                modules.answer(level, out, id, answer);
            }
        });
    }

    pub(super) fn name_of_account(&self, account: &AccountKey) -> Option<String> {
        let present = self.members.iter().filter(|(id, _)| !Self::is_puppet(**id));
        let mut present = present.map(|(_, member)| &member.profile);
        let mut departed = self.departed.0.iter();
        present
            .find(|profile| profile.account() == *account)
            .map(|profile| &profile.name)
            .or_else(|| {
                let known = departed.find(|(known, _)| known == account);
                known.map(|(_, name)| name)
            })
            .cloned()
    }
}
