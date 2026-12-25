use std::sync::Arc;

use crate::error::ProtocolError;
use crate::game::{
    ChunkRadiusUpdated, GameMode, GamePacket, NetworkChunkPublisherUpdate, PackResponse,
    RequestChunkRadius, ResourcePackStack, StartGame,
};
use crate::handshake::{GAME_VERSION, PlayStatus, PlayStatusKind};
use crate::item::SpawnCatalog;
use crate::pack::PackOffer;

pub const DEFAULT_MAX_CHUNK_RADIUS: i32 = 8;
pub const MAX_CHUNK_RADIUS: i32 = 32;
pub const SPAWN_CHUNK_RADIUS: i32 = 4;
pub const PLAYER_EYE_HEIGHT: f32 = 1.62;

#[derive(Clone, Debug, PartialEq)]
pub struct SpawnSettings {
    pub runtime_id: u64,
    pub game_mode: GameMode,
    pub position: [f32; 3],
    pub pitch: f32,
    pub yaw: f32,
    pub world_spawn: [f32; 3],
    pub world_name: String,
    pub time: i64,
    pub daylight_cycle: bool,
    pub max_chunk_radius: i32,
    pub catalog: SpawnCatalog,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SpawnAction {
    Send(GamePacket),
    SendChunk { x: i32, z: i32 },
    Spawned,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SpawnState {
    Idle,
    AwaitPacks,
    AwaitStack,
    AwaitRadius,
    AwaitInitialised,
    Spawned,
}

#[derive(Debug)]
pub struct SpawnSequence {
    settings: SpawnSettings,
    state: SpawnState,
    chunk_radius: i32,
    later_radius: Option<RequestChunkRadius>,
}

impl SpawnSequence {
    #[must_use]
    pub fn new(settings: SpawnSettings) -> Self {
        Self {
            settings,
            state: SpawnState::Idle,
            chunk_radius: 0,
            later_radius: None,
        }
    }

    #[must_use]
    pub fn chunk_radius(&self) -> i32 {
        self.chunk_radius
    }

    #[must_use]
    pub fn later_radius(&self) -> Option<RequestChunkRadius> {
        self.later_radius
    }

    #[must_use]
    pub fn is_spawned(&self) -> bool {
        self.state == SpawnState::Spawned
    }

    pub fn start(&mut self, out: &mut Vec<SpawnAction>) {
        if self.state != SpawnState::Idle {
            return;
        }
        let offer = Arc::clone(&self.settings.catalog.packs);
        out.push(SpawnAction::Send(GamePacket::ResourcePacksInfo(offer)));
        self.state = SpawnState::AwaitPacks;
    }

    pub fn handle(
        &mut self,
        packet: GamePacket,
        out: &mut Vec<SpawnAction>,
    ) -> Result<(), ProtocolError> {
        match (self.state, packet) {
            (
                SpawnState::AwaitPacks | SpawnState::AwaitStack,
                GamePacket::ResourcePackClientResponse(response),
            ) => self.on_pack_response(response.response, out),
            (SpawnState::AwaitRadius, GamePacket::RequestChunkRadius(request)) => {
                self.send_world(request, out);
                Ok(())
            }
            (SpawnState::AwaitInitialised, GamePacket::RequestChunkRadius(request)) => {
                self.later_radius = Some(request);
                Ok(())
            }
            (
                SpawnState::AwaitInitialised,
                GamePacket::SetLocalPlayerAsInitialised(initialised),
            ) => {
                if initialised.runtime_id != self.settings.runtime_id {
                    return Err(ProtocolError::RuntimeIdMismatch {
                        expected: self.settings.runtime_id,
                        actual: initialised.runtime_id,
                    });
                }
                out.push(SpawnAction::Spawned);
                self.state = SpawnState::Spawned;
                Ok(())
            }
            (SpawnState::Spawned, _) => Ok(()),
            (
                _,
                other @ (GamePacket::ResourcePackClientResponse(_)
                | GamePacket::RequestChunkRadius(_)
                | GamePacket::SetLocalPlayerAsInitialised(_)),
            ) => Err(ProtocolError::UnexpectedSpawnPacket(other.packet_id())),
            _ => Ok(()),
        }
    }

    fn on_pack_response(
        &mut self,
        response: PackResponse,
        out: &mut Vec<SpawnAction>,
    ) -> Result<(), ProtocolError> {
        let offer = &self.settings.catalog.packs;
        match (self.state, response) {
            (SpawnState::AwaitPacks, PackResponse::Refused) if !offer.packs.is_empty() => {
                if offer.is_required {
                    return Err(ProtocolError::PacksNeeded);
                }
                self.send_stack(Arc::default(), out);
                Ok(())
            }
            (_, response @ (PackResponse::Refused | PackResponse::SendPacks(_))) => {
                Err(ProtocolError::RejectedPackResponse(response))
            }
            (SpawnState::AwaitPacks, PackResponse::HaveAllPacks) => {
                self.send_stack(Arc::clone(offer), out);
                Ok(())
            }
            (SpawnState::AwaitStack, PackResponse::Completed) => {
                out.extend(
                    [
                        GamePacket::JigsawStructureData,
                        GamePacket::VoxelShapes(Arc::clone(&self.settings.catalog.voxel_shapes)),
                        GamePacket::StartGame(Box::new(self.start_game())),
                        GamePacket::ItemRegistry(Arc::clone(&self.settings.catalog.items)),
                        GamePacket::BiomeDefinitionList(Arc::clone(&self.settings.catalog.biomes)),
                    ]
                    .map(SpawnAction::Send),
                );
                self.state = SpawnState::AwaitRadius;
                Ok(())
            }
            (_, response) => Err(ProtocolError::UnexpectedPackResponse(response)),
        }
    }

    fn send_stack(&mut self, offer: Arc<PackOffer>, out: &mut Vec<SpawnAction>) {
        let stack = ResourcePackStack {
            offer,
            base_game_version: GAME_VERSION.to_owned(),
        };
        out.push(SpawnAction::Send(GamePacket::ResourcePackStack(stack)));
        self.state = SpawnState::AwaitStack;
    }

    fn send_world(&mut self, request: RequestChunkRadius, out: &mut Vec<SpawnAction>) {
        let radius = clamp_chunk_radius(request, self.settings.max_chunk_radius);
        self.chunk_radius = radius;
        let [x, y, z] = block_position(self.settings.position);
        let center_x = x >> 4;
        let center_z = z >> 4;
        out.push(SpawnAction::Send(GamePacket::ChunkRadiusUpdated(
            ChunkRadiusUpdated { radius },
        )));
        out.push(SpawnAction::Send(GamePacket::NetworkChunkPublisherUpdate(
            NetworkChunkPublisherUpdate {
                position: [x, y, z],
                radius: radius.unsigned_abs() << 4,
            },
        )));
        let sent = radius.min(SPAWN_CHUNK_RADIUS);
        let mut offsets: Vec<(i32, i32)> = (-sent..=sent)
            .flat_map(|dx| (-sent..=sent).map(move |dz| (dx, dz)))
            .filter(|(dx, dz)| dx * dx + dz * dz <= sent * sent)
            .collect();
        offsets.sort_by_key(|(dx, dz)| (dx * dx + dz * dz, *dx, *dz));
        out.extend(offsets.into_iter().map(|(dx, dz)| SpawnAction::SendChunk {
            x: center_x + dx,
            z: center_z + dz,
        }));
        out.push(SpawnAction::Send(GamePacket::PlayStatus(PlayStatus {
            status: PlayStatusKind::PlayerSpawn,
        })));
        out.push(SpawnAction::Send(GamePacket::CreativeContent(Arc::clone(
            &self.settings.catalog.creative,
        ))));
        let crafting = &self.settings.catalog.crafting;
        if !crafting.recipes.is_empty() {
            let packet = GamePacket::CraftingData(Arc::clone(crafting));
            out.push(SpawnAction::Send(packet));
        }
        self.state = SpawnState::AwaitInitialised;
    }

    fn start_game(&self) -> StartGame {
        let [x, y, z] = self.settings.position;
        let runtime_id = self.settings.runtime_id;
        StartGame {
            entity_unique_id: i64::try_from(runtime_id).unwrap_or(i64::MAX),
            entity_runtime_id: runtime_id,
            player_game_mode: self.settings.game_mode,
            player_position: [x, y + PLAYER_EYE_HEIGHT, z],
            pitch: self.settings.pitch,
            yaw: self.settings.yaw,
            world_seed: 0,
            dimension: 0,
            generator: 2,
            world_game_mode: self.settings.game_mode,
            hardcore: false,
            difficulty: 1,
            world_spawn: block_position(self.settings.world_spawn),
            achievements_disabled: true,
            day_cycle_lock_time: 0,
            daylight_cycle: self.settings.daylight_cycle,
            multiplayer_game: true,
            lan_broadcast: true,
            xbox_live_broadcast_mode: 6,
            platform_broadcast_mode: 6,
            commands_enabled: true,
            texture_packs_required: false,
            player_permissions: 1,
            server_chunk_tick_radius: 4,
            persona_disabled: false,
            custom_skins_disabled: false,
            emote_chat_muted: false,
            base_game_version: GAME_VERSION.to_owned(),
            new_nether: true,
            chat_restriction_level: 0,
            disable_player_interactions: false,
            level_id: String::new(),
            world_name: self.settings.world_name.clone(),
            rewind_history_size: 0,
            server_authoritative_block_breaking: true,
            time: self.settings.time,
            custom_blocks: Arc::clone(&self.settings.catalog.custom_blocks),
            multiplayer_correlation_id: String::new(),
            server_authoritative_inventory: true,
            game_version: GAME_VERSION.to_owned(),
            client_side_generation: false,
            block_network_ids_are_hashes: true,
            server_authoritative_sound: true,
        }
    }
}

#[allow(clippy::cast_possible_truncation)]
fn block_position(position: [f32; 3]) -> [i32; 3] {
    position.map(|axis| axis.floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32)
}

#[must_use]
pub fn clamp_chunk_radius(request: RequestChunkRadius, server_max: i32) -> i32 {
    let limit = server_max
        .min(i32::from(request.max_radius))
        .clamp(1, MAX_CHUNK_RADIUS);
    request.radius.clamp(1, limit)
}
