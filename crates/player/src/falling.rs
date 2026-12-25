use std::collections::BTreeMap;

use xo_protocol::{
    ACTOR_FLAG_HAS_COLLISION, ACTOR_FLAG_HAS_GRAVITY, ActorMetadata, AddActor, BlockChange,
    GamePacket, METADATA_HEIGHT, METADATA_VARIANT, METADATA_WIDTH, MetadataValue,
    MoveActorAbsolute, UPDATE_BLOCK_NETWORK, UpdateBlock, UpdateBlockSynced,
};
use xo_world::{MIN_Y, column_position};

use crate::dropped_item::{Body, Terrain, block_at, to_wire};
use crate::level::Moving;

pub const FIRST_FALLING_BLOCK_ID: u64 = 1 << 44;
pub const MAX_FALLING_BLOCKS: usize = 1_024;

const KIND: &str = "minecraft:falling_block";
const SIZE: f32 = 0.98;
const GRAVITY: f64 = 0.04;
const DRAG: f64 = 0.02;
const FLOOR_MARGIN: f64 = 1e-4;
const TURN_TICK: u8 = 3;
const REMOVAL_TICK: u8 = 6;
const CONFIRMATION_TICKS: u8 = 10;

#[derive(Clone, Copy, Debug)]
pub(crate) struct FallingBlock {
    block: u32,
    hardened: Option<u32>,
    feet: [f64; 3],
    speed: f64,
    landed: Option<Landed>,
}

#[derive(Clone, Copy, Debug)]
struct Landed {
    landing: Landing,
    ticks: u8,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Landing {
    pub(crate) position: [i32; 3],
    pub(crate) block: u32,
}

#[derive(Debug, Default)]
pub(crate) struct FallingBlocks {
    falling: BTreeMap<u64, FallingBlock>,
    gone: Vec<u64>,
    turned: Vec<UpdateBlockSynced>,
    unconfirmed: BTreeMap<[i32; 3], u8>,
    started: u64,
}

impl FallingBlocks {
    pub(crate) fn has_room(&self) -> bool {
        self.falling.len() < MAX_FALLING_BLOCKS
    }

    pub(crate) fn start(
        &mut self,
        position: [i32; 3],
        block: u32,
        hardened: Option<u32>,
        air: u32,
    ) -> Option<u64> {
        if !self.has_room() {
            return None;
        }
        let id = FIRST_FALLING_BLOCK_ID + self.started;
        self.started += 1;
        let falling = FallingBlock {
            block,
            hardened,
            feet: feet_at(position),
            speed: 0.0,
            landed: None,
        };
        self.falling.insert(id, falling);
        self.turn(id, position, air, BlockChange::BecomesActor);
        Some(id)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.falling.is_empty()
    }

    pub(crate) fn has_changed(&self) -> bool {
        !self.falling.is_empty() || !self.gone.is_empty()
    }

    pub(crate) fn veiled(&self) -> BTreeMap<[i32; 3], (u64, u32)> {
        let waiting = self.falling.iter().filter_map(|(id, falling)| {
            let Landed { landing, ticks } = falling.landed?;
            (ticks < TURN_TICK).then_some((landing.position, (*id, landing.block)))
        });
        let turned = self.turned.iter();
        let turned = turned.map(|turned| {
            let UpdateBlock {
                position, block, ..
            } = turned.update;
            (position, (turned.actor, block))
        });
        turned.chain(waiting).collect()
    }

    pub(crate) fn take_confirmed(&mut self) -> Vec<[i32; 3]> {
        for left in self.unconfirmed.values_mut() {
            *left = left.saturating_sub(1);
        }
        let confirmed = self.unconfirmed.extract_if(.., |_, left| *left == 0);
        confirmed.map(|(position, _)| position).collect()
    }

    pub(crate) fn ids(&self) -> Vec<u64> {
        self.falling.keys().copied().collect()
    }

    pub(crate) fn all(&self) -> &BTreeMap<u64, FallingBlock> {
        &self.falling
    }

    pub(crate) fn take_gone(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.gone)
    }

    pub(crate) fn columns(&self) -> impl Iterator<Item = [i32; 2]> {
        let falling = self.falling.values();
        falling.map(|falling| column_position(block_at(falling.feet)))
    }

    pub(crate) fn advance(&mut self, id: u64, terrain: Terrain<'_>) -> Option<Landing> {
        let falling = self.falling.get_mut(&id)?;
        if let Some(Landed { landing, ticks }) = &mut falling.landed {
            *ticks += 1;
            let (Landing { position, block }, ticks) = (*landing, *ticks);
            if ticks >= REMOVAL_TICK || terrain.world.block(position) != Some(block) {
                self.remove(id);
            } else if ticks == TURN_TICK {
                self.turn(id, position, block, BlockChange::BecomesBlock);
            }
            return None;
        }
        let landing = falling.advance(terrain);
        if landing.is_none() && falling.feet[1] < f64::from(MIN_Y) {
            self.remove(id);
        }
        landing
    }

    pub(crate) fn settle(&mut self, id: u64, landing: Landing) {
        if let Some(falling) = self.falling.get_mut(&id) {
            falling.feet = feet_at(landing.position);
            falling.speed = 0.0;
            falling.landed = Some(Landed { landing, ticks: 0 });
        }
    }

    pub(crate) fn remove(&mut self, id: u64) {
        if self.falling.remove(&id).is_some() {
            self.gone.push(id);
        }
    }

    pub(crate) fn take_turned(&mut self) -> Vec<UpdateBlockSynced> {
        std::mem::take(&mut self.turned)
    }

    fn turn(&mut self, actor: u64, position: [i32; 3], block: u32, change: BlockChange) {
        self.unconfirmed.insert(position, CONFIRMATION_TICKS);
        self.turned.push(UpdateBlockSynced {
            update: UpdateBlock {
                position,
                block,
                flags: UPDATE_BLOCK_NETWORK,
                layer: 0,
            },
            actor,
            change,
        });
    }
}

fn feet_at(position: [i32; 3]) -> [f64; 3] {
    let [x, y, z] = position.map(f64::from);
    [x + 0.5, y, z + 0.5]
}

impl FallingBlock {
    fn advance(&mut self, terrain: Terrain<'_>) -> Option<Landing> {
        self.speed -= GRAVITY;
        let [x, y, z] = self.feet;
        let half = f64::from(SIZE) / 2.0;
        let body = Body {
            low: [x - half, y, z - half],
            high: [x + half, y + half * 2.0, z + half],
        };
        let [_, step, _] = terrain.clip(body, [0.0, self.speed, 0.0]);
        let has_landed = step > self.speed;
        let start = block_at([x, y + FLOOR_MARGIN, z]);
        self.feet[1] += step;
        let position = block_at([x, self.feet[1] + FLOOR_MARGIN, z]);
        if let Some(block) = self.hardened
            && let Some(wet) = (position[1]..=start[1])
                .rev()
                .map(|height| [position[0], height, position[2]])
                .find(|place| terrain.is_water(*place))
        {
            return Some(Landing {
                position: wet,
                block,
            });
        }
        self.speed *= 1.0 - DRAG;
        has_landed.then_some(Landing {
            position,
            block: self.block,
        })
    }

    fn centre(&self) -> [f32; 3] {
        let [x, y, z] = to_wire(self.feet);
        [x, y + SIZE / 2.0, z]
    }
}

impl Moving for FallingBlock {
    fn position(&self) -> [f32; 3] {
        to_wire(self.feet)
    }

    fn appearance(&self, id: u64) -> GamePacket {
        let mut metadata = ActorMetadata::default();
        metadata.set_flag(ACTOR_FLAG_HAS_COLLISION);
        metadata.set_flag(ACTOR_FLAG_HAS_GRAVITY);
        metadata.0.extend([
            (
                METADATA_VARIANT,
                MetadataValue::Int(self.block.cast_signed()),
            ),
            (METADATA_WIDTH, MetadataValue::Float(SIZE)),
            (METADATA_HEIGHT, MetadataValue::Float(SIZE)),
        ]);
        GamePacket::AddActor(Box::new(AddActor {
            runtime_id: id,
            kind: KIND.to_owned(),
            position: self.centre(),
            velocity: to_wire([0.0, self.speed, 0.0]),
            rotation: [0.0; 3],
            metadata,
        }))
    }

    fn movement(&self, id: u64) -> Option<GamePacket> {
        Some(GamePacket::MoveActorAbsolute(MoveActorAbsolute {
            runtime_id: id,
            flags: 0,
            position: self.centre(),
            rotation: [0.0; 3],
        }))
    }
}
