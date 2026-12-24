use std::collections::BTreeSet;

pub const CHUNKS_PER_TICK: usize = 4;
pub const MAX_CHUNKS_PER_TICK: usize = 48;
const TICKS_TO_CATCH_UP: usize = 4;

#[derive(Clone, Debug)]
pub struct ChunkView {
    center: [i32; 2],
    radius: i32,
    sent: BTreeSet<[i32; 2]>,
    pending: Vec<[i32; 2]>,
}

impl ChunkView {
    #[must_use]
    pub fn new(center: [i32; 2], radius: i32, sent_radius: i32) -> Self {
        let mut view = Self {
            center,
            radius,
            sent: circle(center, sent_radius.min(radius)).collect(),
            pending: Vec::new(),
        };
        view.refresh();
        view
    }

    #[must_use]
    pub fn center(&self) -> [i32; 2] {
        self.center
    }

    #[must_use]
    pub fn radius(&self) -> i32 {
        self.radius
    }

    #[must_use]
    pub fn is_sent(&self, chunk: [i32; 2]) -> bool {
        self.sent.contains(&chunk)
    }

    #[must_use]
    pub fn pending(&self) -> &[[i32; 2]] {
        &self.pending
    }

    pub fn chunks(&self) -> impl Iterator<Item = [i32; 2]> {
        self.sent.iter().chain(&self.pending).copied()
    }

    pub fn move_to(&mut self, center: [i32; 2]) -> bool {
        if center == self.center {
            return false;
        }
        self.center = center;
        self.refresh();
        true
    }

    pub fn set_radius(&mut self, radius: i32) {
        self.radius = radius;
        self.refresh();
    }

    pub fn next_batch(
        &mut self,
        allowance: usize,
        ready: impl Fn([i32; 2]) -> bool,
    ) -> Vec<[i32; 2]> {
        let share = self.pending.len() / TICKS_TO_CATCH_UP;
        let share = share.clamp(CHUNKS_PER_TICK, MAX_CHUNKS_PER_TICK);
        let batch: Vec<[i32; 2]> = self
            .pending
            .iter()
            .copied()
            .filter(|chunk| ready(*chunk))
            .take(share.min(allowance))
            .collect();
        self.pending.retain(|chunk| !batch.contains(chunk));
        self.sent.extend(batch.iter().copied());
        batch
    }

    fn refresh(&mut self) {
        let (center, radius) = (self.center, self.radius);
        self.sent.retain(|chunk| within(center, radius, *chunk));
        let mut pending: Vec<[i32; 2]> = circle(center, radius)
            .filter(|chunk| !self.sent.contains(chunk))
            .collect();
        pending.sort_by_key(|chunk| (distance(center, *chunk), *chunk));
        self.pending = pending;
    }
}

fn circle(center: [i32; 2], radius: i32) -> impl Iterator<Item = [i32; 2]> {
    (-radius..=radius)
        .flat_map(move |dx| {
            (-radius..=radius).filter_map(move |dz| {
                Some([center[0].checked_add(dx)?, center[1].checked_add(dz)?])
            })
        })
        .filter(move |chunk| within(center, radius, *chunk))
}

fn within(center: [i32; 2], radius: i32, chunk: [i32; 2]) -> bool {
    distance(center, chunk) <= i64::from(radius) * i64::from(radius)
}

fn distance(center: [i32; 2], chunk: [i32; 2]) -> i64 {
    let dx = i64::from(chunk[0]) - i64::from(center[0]);
    let dz = i64::from(chunk[1]) - i64::from(center[1]);
    dx * dx + dz * dz
}
