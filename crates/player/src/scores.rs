use std::collections::{BTreeMap, BTreeSet};

use xo_protocol::{
    BELOW_NAME_SLOT, GamePacket, PLAYER_LIST_SLOT, ScoreChange, SetDisplayObjective,
};

use crate::level::PlayerId;
use crate::screen::MAX_SIDEBAR_LINES;

type Points = BTreeMap<PlayerId, i32>;
type Views = BTreeMap<PlayerId, Vec<GamePacket>>;

#[derive(Debug)]
struct Board {
    slot: &'static str,
    objective: &'static str,
    title: Option<String>,
    shown: Points,
    viewers: BTreeSet<PlayerId>,
}

impl Board {
    fn new(slot: &'static str, objective: &'static str) -> Self {
        Self {
            slot,
            objective,
            title: None,
            shown: Points::new(),
            viewers: BTreeSet::new(),
        }
    }

    fn rename(&mut self, title: Option<String>, views: &mut Views) {
        if self.title == title {
            return;
        }
        for viewer in std::mem::take(&mut self.viewers) {
            let removed = GamePacket::RemoveObjective(self.objective);
            views.entry(viewer).or_default().push(removed);
        }
        self.shown.clear();
        self.title = title;
    }

    fn hide_from(&mut self, viewer: PlayerId, out: &mut Vec<GamePacket>) {
        if self.viewers.remove(&viewer) {
            out.push(GamePacket::RemoveObjective(self.objective));
        }
    }

    fn show(&mut self, points: Points, views: &mut Views) {
        let Some(title) = &self.title else {
            return;
        };
        let set = |(&id, &score): (&PlayerId, &i32)| ScoreChange::SetPlayer {
            id: score_id(id),
            unique_id: unique_id(id),
            objective: self.objective,
            score,
        };
        let is_new = |(id, score): &(&PlayerId, &i32)| self.shown.get(id) != Some(score);
        let changed: Vec<ScoreChange> = points.iter().filter(is_new).map(set).collect();
        let gone = self.shown.keys().filter(|id| !points.contains_key(id));
        let gone: Vec<ScoreChange> = gone
            .map(|id| ScoreChange::Remove {
                id: score_id(*id),
                objective: self.objective,
            })
            .collect();
        for viewer in points.keys() {
            if self.viewers.contains(viewer) {
                for changes in [&gone, &changed] {
                    if !changes.is_empty() {
                        let changes = GamePacket::SetScore(changes.clone());
                        views.entry(*viewer).or_default().push(changes);
                    }
                }
            } else {
                views.entry(*viewer).or_default().extend([
                    GamePacket::SetDisplayObjective(SetDisplayObjective {
                        slot: self.slot,
                        objective: self.objective,
                        title: title.clone(),
                    }),
                    GamePacket::SetScore(points.iter().map(set).collect()),
                ]);
            }
        }
        self.viewers = points.keys().copied().collect();
        self.shown = points;
    }
}

#[derive(Debug)]
pub(crate) struct Scores {
    below_names: Board,
    in_list: Board,
    points: Points,
}

impl Default for Scores {
    fn default() -> Self {
        Self {
            below_names: Board::new(BELOW_NAME_SLOT, "xo_health"),
            in_list: Board::new(PLAYER_LIST_SLOT, "xo_list"),
            points: Points::new(),
        }
    }
}

impl Scores {
    pub(crate) fn name_health(&mut self, title: Option<String>, views: &mut Views) {
        self.below_names.rename(title, views);
    }

    pub(crate) fn name_list(&mut self, title: Option<String>, views: &mut Views) {
        self.in_list.rename(title, views);
    }

    pub(crate) fn get(&self, id: PlayerId) -> i32 {
        self.points.get(&id).copied().unwrap_or_default()
    }

    pub(crate) fn set(&mut self, id: PlayerId, score: i32) {
        self.points.insert(id, score);
    }

    pub(crate) fn hide_from(&mut self, id: PlayerId, out: &mut Vec<GamePacket>) {
        self.below_names.hide_from(id, out);
        self.in_list.hide_from(id, out);
    }

    pub(crate) fn forget(&mut self, id: PlayerId) {
        self.points.remove(&id);
    }

    #[allow(clippy::cast_possible_truncation)]
    pub(crate) fn show(&mut self, players: &[(PlayerId, f32)], views: &mut Views) {
        let health = players
            .iter()
            .map(|(id, health)| (*id, health.ceil() as i32));
        self.below_names.show(health.collect(), views);
        let points = players.iter().map(|(id, _)| (*id, self.get(*id)));
        let points = points.collect();
        self.in_list.show(points, views);
    }
}

fn unique_id(id: PlayerId) -> i64 {
    i64::try_from(id).unwrap_or(i64::MAX)
}

fn score_id(id: PlayerId) -> i64 {
    unique_id(id).saturating_add_unsigned(MAX_SIDEBAR_LINES as u64)
}
