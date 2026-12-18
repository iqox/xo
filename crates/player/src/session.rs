use std::sync::Arc;

use xo_protocol::{
    BLOCK_ACTION_CONTINUE_DESTROY, BLOCK_ACTION_PREDICT_DESTROY, BLOCK_ACTION_START_BREAK,
    BlockPalette, CONTAINER_TYPE_INVENTORY, ChunkRadiusUpdated, ContainerClose, ContainerOpen,
    GameMode, GamePacket, INTERACT_OPEN_INVENTORY, InventoryContent, ItemInstance, MOVE_MODE_RESET,
    MovePlayer, NetworkChunkPublisherUpdate, PLAYER_EYE_HEIGHT, PlayerAuthInput,
    RequestChunkRadius, SPAWN_CHUNK_RADIUS, SpawnCatalog, UPDATE_BLOCK_NETWORK,
    USE_ITEM_BREAK_BLOCK, USE_ITEM_CLICK_BLOCK, UpdateBlock, UseItem, clamp_chunk_radius,
};
use xo_world::World;

use crate::chunks::ChunkView;
use crate::inventory::PlayerInventory;
use crate::placement::{completed_slab, is_replaceable, merged_slab, oriented_block};

pub const WINDOW_INVENTORY: u32 = 0;
pub const WINDOW_OFFHAND: u32 = 119;
pub const WINDOW_ARMOUR: u32 = 120;
pub const OFFHAND_SLOTS: usize = 1;
pub const ARMOUR_SLOTS: usize = 4;
pub const MAX_REACH: f32 = 12.0;
pub const PLAYER_HALF_WIDTH: f32 = 0.3;
pub const PLAYER_HEIGHT: f32 = 1.8;
pub const MAX_MOVE_DISTANCE: f32 = 15.0;
pub const RESYNC_DISTANCE: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaySettings {
    pub runtime_id: u64,
    pub game_mode: GameMode,
    pub position: [f32; 3],
    pub chunk_radius: i32,
    pub max_chunk_radius: i32,
}

#[derive(Debug)]
pub struct PlaySession {
    runtime_id: u64,
    game_mode: GameMode,
    position: [f32; 3],
    rotation: [f32; 3],
    resync: Option<[f32; 3]>,
    max_chunk_radius: i32,
    blocks: Arc<BlockPalette>,
    inventory: PlayerInventory,
    inventory_open: bool,
    world: World,
    chunks: ChunkView,
}

impl PlaySession {
    #[must_use]
    pub fn new(settings: PlaySettings, catalog: &SpawnCatalog, world: World) -> Self {
        let mut session = Self {
            runtime_id: settings.runtime_id,
            game_mode: settings.game_mode,
            position: settings.position,
            rotation: [0.0; 3],
            resync: None,
            max_chunk_radius: settings.max_chunk_radius,
            blocks: Arc::clone(&catalog.blocks),
            inventory: PlayerInventory::new(catalog, settings.game_mode),
            inventory_open: false,
            world,
            chunks: ChunkView::new([0, 0], 0, 0),
        };
        session.chunks = ChunkView::new(
            session.chunk_position(),
            settings.chunk_radius,
            SPAWN_CHUNK_RADIUS,
        );
        session
    }

    #[must_use]
    pub fn is_resyncing(&self) -> bool {
        self.resync.is_some()
    }

    #[must_use]
    pub fn chunks(&self) -> &ChunkView {
        &self.chunks
    }

    #[must_use]
    pub fn world(&self) -> &World {
        &self.world
    }

    #[must_use]
    pub fn position(&self) -> [f32; 3] {
        self.position
    }

    #[must_use]
    pub fn inventory(&self) -> &PlayerInventory {
        &self.inventory
    }

    #[must_use]
    pub fn is_inventory_open(&self) -> bool {
        self.inventory_open
    }

    pub fn start(&self, out: &mut Vec<GamePacket>) {
        let shield_runtime_id = self.inventory.shield_runtime_id();
        out.push(GamePacket::InventoryContent(Box::new(InventoryContent {
            window: WINDOW_INVENTORY,
            items: self.inventory.instances(),
            shield_runtime_id,
        })));
        for (window, slots) in [
            (WINDOW_OFFHAND, OFFHAND_SLOTS),
            (WINDOW_ARMOUR, ARMOUR_SLOTS),
        ] {
            out.push(GamePacket::InventoryContent(Box::new(InventoryContent {
                window,
                items: vec![ItemInstance::empty(); slots],
                shield_runtime_id,
            })));
        }
    }

    pub fn handle(&mut self, packet: GamePacket, out: &mut Vec<GamePacket>) {
        match packet {
            GamePacket::Interact(interact)
                if interact.action == INTERACT_OPEN_INVENTORY && !self.inventory_open =>
            {
                self.inventory_open = true;
                out.push(GamePacket::ContainerOpen(ContainerOpen {
                    window: 0,
                    container_type: CONTAINER_TYPE_INVENTORY,
                    position: self.block_position(),
                    entity_unique_id: -1,
                }));
            }
            GamePacket::ContainerClose(close) => {
                if close.window == 0 {
                    self.inventory_open = false;
                }
                out.push(GamePacket::ContainerClose(ContainerClose {
                    window: close.window,
                    container_type: close.container_type,
                    server_side: false,
                }));
            }
            GamePacket::MobEquipment(equipment)
                if equipment.runtime_id == self.runtime_id && equipment.window == 0 =>
            {
                self.inventory.select(equipment.hotbar_slot);
            }
            GamePacket::ItemStackRequest(requests) => {
                let responses = requests
                    .iter()
                    .map(|request| self.inventory.handle(request))
                    .collect();
                out.push(GamePacket::ItemStackResponse(responses));
            }
            GamePacket::PlayerAuthInput(input) => self.on_input(*input, out),
            GamePacket::RequestChunkRadius(request) => self.on_chunk_radius(request, out),
            GamePacket::InventoryTransaction(transaction) => {
                if let Some(use_item) = transaction.use_item {
                    self.on_use_item(&use_item, out);
                }
            }
            _ => {}
        }
    }

    fn on_input(&mut self, input: PlayerAuthInput, out: &mut Vec<GamePacket>) {
        let rotation = [input.pitch, input.yaw, input.head_yaw];
        if rotation.iter().all(|angle| angle.is_finite()) {
            self.rotation = rotation;
        }
        if input.position.iter().all(|axis| axis.is_finite()) {
            let [x, y, z] = input.position;
            self.move_to([x, y - PLAYER_EYE_HEIGHT, z], input.tick, out);
        }
        if self.chunks.move_to(self.chunk_position()) {
            self.publish_chunks(out);
        }
        if let Some(request) = input.stack_request {
            let response = self.inventory.handle(&request);
            out.push(GamePacket::ItemStackResponse(vec![response]));
        }
        if let Some(use_item) = input.use_item
            && use_item.action == USE_ITEM_BREAK_BLOCK
        {
            self.break_block(use_item.position, out);
        }
        for action in input.block_actions {
            if matches!(
                action.action,
                BLOCK_ACTION_START_BREAK
                    | BLOCK_ACTION_CONTINUE_DESTROY
                    | BLOCK_ACTION_PREDICT_DESTROY
            ) {
                self.break_block(action.position, out);
            }
        }
        for [x, z] in self.chunks.next_batch() {
            out.push(GamePacket::LevelChunk(self.world.column(x, z)));
        }
    }

    fn move_to(&mut self, position: [f32; 3], tick: u64, out: &mut Vec<GamePacket>) {
        if let Some(expected) = self.resync {
            if distance_squared(position, expected) <= RESYNC_DISTANCE * RESYNC_DISTANCE {
                self.resync = None;
                self.position = position;
            }
            return;
        }
        if distance_squared(position, self.position) > MAX_MOVE_DISTANCE * MAX_MOVE_DISTANCE {
            self.resync = Some(self.position);
            let [x, y, z] = self.position;
            let [pitch, yaw, head_yaw] = self.rotation;
            out.push(GamePacket::MovePlayer(MovePlayer {
                runtime_id: self.runtime_id,
                position: [x, y + PLAYER_EYE_HEIGHT, z],
                pitch,
                yaw,
                head_yaw,
                mode: MOVE_MODE_RESET,
                on_ground: false,
                tick,
            }));
            return;
        }
        self.position = position;
    }

    fn on_chunk_radius(&mut self, request: RequestChunkRadius, out: &mut Vec<GamePacket>) {
        let radius = clamp_chunk_radius(request, self.max_chunk_radius);
        self.chunks.set_radius(radius);
        out.push(GamePacket::ChunkRadiusUpdated(ChunkRadiusUpdated {
            radius,
        }));
        self.publish_chunks(out);
    }

    fn publish_chunks(&self, out: &mut Vec<GamePacket>) {
        out.push(GamePacket::NetworkChunkPublisherUpdate(
            NetworkChunkPublisherUpdate {
                position: self.block_position(),
                radius: self.chunks.radius().unsigned_abs() << 4,
            },
        ));
    }

    fn chunk_position(&self) -> [i32; 2] {
        let [x, _, z] = self.block_position();
        [x >> 4, z >> 4]
    }

    fn can_edit_blocks(&self) -> bool {
        self.game_mode == GameMode::Creative
    }

    fn on_use_item(&mut self, use_item: &UseItem, out: &mut Vec<GamePacket>) {
        match use_item.action {
            USE_ITEM_CLICK_BLOCK => self.place_block(use_item, out),
            USE_ITEM_BREAK_BLOCK => self.break_block(use_item.position, out),
            _ => {}
        }
    }

    fn place_block(&mut self, use_item: &UseItem, out: &mut Vec<GamePacket>) {
        let Some(target) = neighbour(use_item.position, use_item.face) else {
            return;
        };
        if let Ok(hotbar_slot) = u8::try_from(use_item.hotbar_slot) {
            self.inventory.select(hotbar_slot);
        }
        let block = self
            .inventory
            .held()
            .filter(|held| held.network_id == use_item.held.network_id)
            .map(|held| held.block_runtime_id.cast_unsigned())
            .filter(|block| *block != 0);
        if let Some(block) = block
            && self.can_edit_blocks()
        {
            self.try_place(block, use_item, target);
        }
        self.send_block(target, out);
        self.send_block(use_item.position, out);
    }

    fn try_place(&mut self, block: u32, use_item: &UseItem, neighbour: [i32; 3]) {
        let clicked = use_item.position;
        let clicked_block = self.world.block(clicked);
        if clicked_block == self.world.air() {
            return;
        }
        let placed = oriented_block(
            &self.blocks,
            block,
            use_item.face,
            use_item.clicked_position,
            self.rotation[1],
        );
        let stacks_on_clicked = matches!(
            (use_item.face, self.half(clicked_block)),
            (1, Some("bottom")) | (0, Some("top"))
        );
        if stacks_on_clicked
            && let Some(double) = completed_slab(&self.blocks, clicked_block, placed)
        {
            if self.within_reach(clicked) {
                let _ = self.world.set(clicked, double);
            }
            return;
        }
        let target = if is_replaceable(&self.blocks, clicked_block) {
            clicked
        } else {
            neighbour
        };
        let existing = self.world.block(target);
        if let Some(double) = merged_slab(&self.blocks, existing, placed) {
            if self.within_reach(target) {
                let _ = self.world.set(target, double);
            }
            return;
        }
        if is_replaceable(&self.blocks, existing)
            && self.within_reach(target)
            && !self.intersects_player(target)
        {
            let _ = self.world.set(target, placed);
        }
    }

    fn half(&self, block: u32) -> Option<&str> {
        self.blocks
            .state(block)?
            .states
            .get("minecraft:vertical_half")?
            .as_str()
    }

    fn break_block(&mut self, position: [i32; 3], out: &mut Vec<GamePacket>) {
        let air = self.world.air();
        if self.world.block(position) == air {
            return;
        }
        if self.can_edit_blocks() && self.within_reach(position) {
            let _ = self.world.set(position, air);
        }
        self.send_block(position, out);
    }

    fn send_block(&self, position: [i32; 3], out: &mut Vec<GamePacket>) {
        out.push(GamePacket::UpdateBlock(UpdateBlock {
            position,
            block: self.world.block(position),
            flags: UPDATE_BLOCK_NETWORK,
            layer: 0,
        }));
    }

    #[allow(clippy::cast_precision_loss)]
    fn within_reach(&self, position: [i32; 3]) -> bool {
        let [x, y, z] = self.position;
        let eye = [x, y + PLAYER_EYE_HEIGHT, z];
        let distance: f32 = position
            .iter()
            .zip(eye)
            .map(|(block, eye)| (*block as f32 + 0.5 - eye).powi(2))
            .sum();
        distance <= MAX_REACH * MAX_REACH
    }

    #[allow(clippy::cast_precision_loss)]
    fn intersects_player(&self, [bx, by, bz]: [i32; 3]) -> bool {
        let [x, y, z] = self.position;
        let overlaps = |low: f32, high: f32, block: i32| {
            let block = block as f32;
            low < block + 1.0 && high > block
        };
        overlaps(x - PLAYER_HALF_WIDTH, x + PLAYER_HALF_WIDTH, bx)
            && overlaps(y, y + PLAYER_HEIGHT, by)
            && overlaps(z - PLAYER_HALF_WIDTH, z + PLAYER_HALF_WIDTH, bz)
    }

    #[allow(clippy::cast_possible_truncation)]
    fn block_position(&self) -> [i32; 3] {
        self.position
            .map(|axis| axis.floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32)
    }
}

fn neighbour([x, y, z]: [i32; 3], face: u8) -> Option<[i32; 3]> {
    let offset = match face {
        0 => [0, -1, 0],
        1 => [0, 1, 0],
        2 => [0, 0, -1],
        3 => [0, 0, 1],
        4 => [-1, 0, 0],
        5 => [1, 0, 0],
        _ => return None,
    };
    Some([
        x.checked_add(offset[0])?,
        y.checked_add(offset[1])?,
        z.checked_add(offset[2])?,
    ])
}

fn distance_squared(left: [f32; 3], right: [f32; 3]) -> f32 {
    left.iter()
        .zip(right)
        .map(|(left, right)| (left - right).powi(2))
        .sum()
}
