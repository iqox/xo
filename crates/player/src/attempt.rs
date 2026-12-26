use xo_protocol::{CollisionBox, GamePacket, ItemStack, StackRequest};
use xo_world::World;

use crate::combat::Death;
use crate::session::PlaySession;
use crate::station::{Craft, Crafted, Station};

#[derive(Clone, Debug, PartialEq)]
pub struct ChatLine {
    pub name: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockBreak {
    pub position: [i32; 3],
    pub block: u32,
    pub positions: Vec<[i32; 3]>,
    pub drops: Vec<ItemStack>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockPlacement {
    pub position: [i32; 3],
    pub block: u32,
    pub positions: Vec<[i32; 3]>,
}

#[derive(Debug)]
pub enum Attempt<'a> {
    Say(&'a mut ChatLine),
    Run(&'a str),
    Break(&'a mut BlockBreak),
    Place(&'a BlockPlacement),
    Click([i32; 3]),
    Use([i32; 3]),
    Drop(&'a ItemStack),
    Consume(&'a ItemStack),
    PickUp(&'a ItemStack),
    Receive(&'a GamePacket),
    MoveItems(&'a StackRequest),
    Die(&'a mut Death),
}

pub trait Surroundings {
    fn is_occupied(&self, block: [i32; 3], boxes: &[CollisionBox]) -> bool;

    fn allows(&mut self, _session: &PlaySession, _world: &World, _attempt: Attempt<'_>) -> bool {
        true
    }

    fn has_frames(&self) -> bool {
        false
    }

    fn has_station(&self, _station: Station) -> bool {
        false
    }

    fn craft(
        &mut self,
        _session: &PlaySession,
        _station: Station,
        _craft: &Craft,
        _inputs: &[ItemStack],
    ) -> Option<Crafted> {
        None
    }
}

impl<F: Fn([i32; 3], &[CollisionBox]) -> bool> Surroundings for F {
    fn is_occupied(&self, block: [i32; 3], boxes: &[CollisionBox]) -> bool {
        self(block, boxes)
    }
}
