# xo-protocol

Minecraft: Bedrock Edition `1.26.70` (protocol `2259`) batch framing, packet header, bounded compression, encryption, handshake packets, and login authentication.

## What this crate does

Game packets in Bedrock are rarely sent one at a time. Instead, multiple encoded packets are length-prefixed, bundled together into a single batch frame, and optionally compressed before hitting the transport layer. `xo-protocol` handles that wire boundary purely over byte slices and reusable buffers, without sockets or async tasks.

- **Packet header (`PacketHeader`)**: Packs and unpacks the 14-bit Bedrock `VarInt` header carrying the 10-bit `packet_id`, 2-bit `sender_subclient`, and 2-bit `target_subclient`, rejecting out-of-range fields or extra high bits.
- **Transport modes (`BatchMode`)**:
  - `RakNet`: Expects and prepends the `0xFE` game batch header byte.
  - `NetherNet`: Omits `0xFE` when framing over WebRTC data channels.
- **Handshake stages (`BatchStage`)**:
  - `PreSettings`: Raw length-prefixed batch before compression is negotiated.
  - `PostSettings`: Prepends the 1-byte algorithm marker (`0x00` raw DEFLATE, `0x01` raw Snappy, or `0xFF` uncompressed for batches below `threshold`), enforcing that incoming compressed frames match the negotiated algorithm.
- **Bounded compression (`BatchCodec`)**:
  - Reuses per-connection DEFLATE and Snappy encoder/decoder state and scratch buffers (shrinking buffers above 1 MiB after traffic spikes).
  - Enforces strict limits (`BatchLimits`) on compressed/uncompressed payload sizes, packet lengths, and packet counts per batch before allocating or delivering slices.
  - Validates the entire batch atomically before pushing zero-copy `Bytes` slices into the caller's output vector.
- **RakNet packet encryption (`PacketCipher`)**:
  - Derives 256-bit keys via P-384 ECDH and `SHA-256(salt || shared_secret)`.
  - Encrypts and authenticates RakNet payloads after the `0xFE` byte with `AES-256-CTR` (`IV = key[0..12] || [0, 0, 0, 2]`) and a monotonic 8-byte `SHA-256` trailer verified in constant time.
  - Rejects Bedrock encryption on `BatchMode::NetherNet`, where WebRTC DTLS already provides transport security.
- **Handshake and login packets (`HandshakePacket`)**:
  - Encodes and decodes the Bedrock `1.26.70` (protocol `2259`) handshake sequence (`RequestNetworkSettings`, `NetworkSettings`, `Login`, `ServerToClientHandshake`, `ClientToServerHandshake`, `PlayStatus`, and `Disconnect`) with bounded fields and exact trailing-byte checks.
- **Login authentication (`LoginVerifier`)**:
  - Splits `Login.connection_request` into its JSON and client data sections with explicit length limits, rejecting guest logins and trailing bytes.
  - Verifies OpenID tokens (RS256 through the `OidcTokenVerifier` trait, or self-signed ES384) and legacy certificate chains of one or three links, the latter rooted in the official Mojang key.
  - Checks `nbf` and `exp` against a caller-supplied clock, validates gamertag, XUID and UUID, and verifies the client data signature with the player's P-384 key.
- **Server handshake (`server_handshake_jwt`)**: Signs the ES384 token that carries the encryption salt.
- **Login sequence (`LoginSequence`)**:
  - A pure state machine that drives the server side of the login: `RequestNetworkSettings`, `NetworkSettings`, `Login`, `ServerToClientHandshake`, `ClientToServerHandshake`, and `PlayStatus`.
  - Returns ordered `LoginAction` values (send a packet, enable compression, enable encryption, authenticated, reject) so the caller can apply them to its `BatchCodec` in the exact order the protocol requires.
  - With `encryption` disabled, as on NetherNet where DTLS already protects the transport, it answers a valid `Login` with `PlayStatus` directly and skips the encryption handshake.
  - `with_transport_key` binds the login to the key the transport already verified, so a `Login` signed by any other key is rejected.
  - Rejects incompatible protocol versions, unauthenticated players when Xbox Live is required, and any packet received out of order.
- **Game packets (`GamePacket`)**:
  - Encodes the server side of the spawn sequence (`ResourcePacksInfo`, `ResourcePackStack`, `JigsawStructureData`, `VoxelShapes`, `StartGame`, `ItemRegistry`, `BiomeDefinitionList`, `ChunkRadiusUpdated`, `NetworkChunkPublisherUpdate`, `LevelChunk`, `PlayStatus`, and `CreativeContent`) byte for byte as gophertunnel does for protocol `2259`. `BiomeDefinitionList` gives the client the properties of the biomes it already knows by name, each text once, without the client-side generation data.
  - `SpawnCatalog` also shares the maximum stack size of each item (`ItemStackSizes`, 64 unless listed) and the `BlockPalette`, which maps every block state hash to its name and states and back. `ItemUpgrades` applies the renames of every later version, in order, to the name and metadata an older game stored.
  - `MiningTable` shares the hardness, tool, and drops of each block and the kind, tier, speed, and durability of each tool. `BlockMining::speed_of` and `is_harvested_by` answer for a tool.
  - `ItemRegistry`, `CreativeContent`, and `VoxelShapes` carry immutable `Arc` data from a `SpawnCatalog` (`CreativeContent::item` finds an entry by binary search, so `items` must be in ascending network ID order), with item stacks and their user data (NBT, placement and break lists, shield blocking tick) laid out as gophertunnel writes them. The copies of a stack share its NBT, so copying an inventory stays cheap whatever its items carry.
  - Decodes the client packets the spawn depends on (`ResourcePackClientResponse`, `RequestChunkRadius`, `SetLocalPlayerAsInitialised`) with bounded strings and lists; other gameplay packets are decoded as described below, and any remaining packet is kept as `Raw`, with its number and its content unread, and can also be sent that way.
- **World interaction packets**:
  - Decodes `PlayerAuthInput` (input flags as a bit set that rejects repeated or out-of-range flags, rotation, position, tick, item interaction, embedded stack request, and block actions) and `InventoryTransaction` (every transaction type, exposing use-item data and the item that the drop key throws; any other plain transaction is reported as `Mismatch`, so that its inventory can be sent again), with limits on input flags, legacy slots, transaction actions, and block actions.
- **Player state packets**:
  - Encodes `SetActorData` with an `ActorMetadata` map (byte, short, int, float, string, and long values written in key order, with `set_flag` filling the two flag words) and no entity properties.
  - Encodes `UpdateAbilities` (unique ID, permission levels, and ability layers) and `UpdateAttributes` (attributes without modifiers) byte for byte as gophertunnel does.
  - Encodes `MovePlayer` (normal or reset mode, without teleport data) byte for byte as gophertunnel does.
- **Other players**:
  - Encodes `PlayerList` additions (UUID, unique ID, name, XUID, PlayFab ID, skin, and a white colour) and removals, `AddPlayer` (feet position, rotation, held item, game mode, metadata, and ability data), `MoveActorAbsolute` (eye position and rotation packed into one byte per angle by `rotation_byte`), and `RemoveActor`, all byte for byte as gophertunnel does.
  - Encodes the packets of an item on the ground, `AddItemActor`, `TakeItemActor`, `SetActorMotion`, and `ActorEvent` (`ACTOR_EVENT_STACK_SIZE` changes the size of its stack), also byte for byte as gophertunnel does.
  - Encodes `Animate` arm swings (`ANIMATE_SWING_ARM`, without a swing source) and `HeldItemUpdate`, the outbound `MobEquipment` that shows another player's main hand (`window` 0) or offhand (`window` 119) item, and `MobArmourEquipment` with the four armour pieces and an empty body slot, byte for byte as gophertunnel does. Exposes the sneak, sprint, swim, glide, crawl, and missed swing input flags, and the matching actor flags.
  - Writes the build platform as `BUILD_PLATFORM_UNKNOWN` (-1), as Dragonfly does, because 1.26.70 clients disconnect on some deprecated platform values.
- **Skins (`Skin`)**:
  - `Skin::from_client_data` reads the skin from the verified `ClientData` JSON: image, resource patch, geometry, animations, cape, arm size, colour, persona pieces, and piece tints. Every image must hold exactly width x height x 4 bytes, at most `MAX_SKIN_SIDE` (512) pixels per side, with at most `MAX_SKIN_ANIMATIONS`, `MAX_PERSONA_PIECES`, and `MAX_PIECE_TINTS` (64 each) entries, known animation and expression types, and finite non-negative frame counts; anything else is `ProtocolError::InvalidSkin`. The whole document is already bounded by the 2 MiB `Login` limit.
  - Writes skins in the current codec: numeric persona piece types, pack UUIDs, the wire names of piece tints, and colours in the byte order gophertunnel uses.
  - Encodes `UpdateBlock`, `BlockActorData` (the NBT of a block), and `LevelChunk` columns with a caller-provided payload of at most 64 sub-chunks.
- **World time**:
  - Encodes `SetTime`, and `StartGame::daylight_cycle` as the `dodaylightcycle` game rule, sent only when it is off because the client assumes it is on.
- **World effects**:
  - Encodes `OpenSign`, and decodes the `BlockActorData` a client answers with, at most `MAX_BLOCK_ACTOR_DATA_BYTES` (65,536).
  - Encodes `BlockEvent`, with `BLOCK_EVENT_LID` for the lid of a chest.
  - Encodes `WorldEvent` (the protocol's `LevelEvent`), with `WORLD_EVENT_DESTROY_BLOCK` for the particles and the sound of a broken block, and `WorldSound` (the protocol's `LevelSoundEvent`), with `SOUND_PLACE` for a placed block and one name for each way a door, a trapdoor, a fence gate, a button, or a lever moves. Both carry the block network ID in `data`, and the client chooses the sound and the particle texture from it. Sounds have no source actor, and their volume falls with distance.
- **Chat and commands**:
  - Encodes and decodes `Text`: chat and whispers with their author, system messages, and messages that the client translates. A client may send at most `MAX_TEXT_BYTES` (4,096); the author it declares is decoded, but it is not verified here.
  - Decodes `CommandRequest`, at most `MAX_COMMAND_BYTES` (4,000), and encodes `CommandOutput` with the origin of the request, so the client can match them.
  - Encodes `AvailableCommands` from plain descriptions of the commands, building the shared lists of values and their indices. `Suggested` values are completed by the client, which still accepts any other text. Aliases include the name of the command, because the client hides it otherwise.
  - Encodes `SetPlayerGameType`.
- **Inbound limits (`PacketBudget`)**:
  - A token bucket that takes the current time in milliseconds from the caller, refills continuously up to its capacity, never refills when the clock goes backwards, and never spends tokens on a rejected request.
  - `BATCH_BUDGET_*` (200 batches, 40 per second) and `PACKET_BUDGET_*` (2,000 packets, 400 per second) are the recommended limits for a connected player.
- **Inventory packets**:
  - Decodes `Interact`, `ContainerClose`, `MobEquipment`, and `ItemStackRequest` with explicit limits on requests, actions (per request and, at `256`, per packet), ingredients, filter strings, and item user data. Every action defined by protocol `2259` is decoded: take, place, swap, drop, destroy, consume, create, creative and deprecated craft results, and mine block are exposed in full, and the remaining actions (crafting recipes, beacon, grindstone, loom, disc press, lab table) are reported as `StackAction::Unsupported` so that the request can still be answered. Only an action identifier outside the protocol is a decode error.
  - Encodes `ContainerOpen`, `ContainerClose`, `InventoryContent`, `InventorySlot` (one changed slot of an open window), and `ItemStackResponse` byte for byte as gophertunnel does.
- **Spawn sequence (`SpawnSequence`)**:
  - A pure state machine that takes an authenticated player from resource pack negotiation to `SetLocalPlayerAsInitialised`.
  - Places the player at its own position and rotation and announces the world spawn separately, so a compass keeps pointing at the spawn for a player that returns elsewhere.
  - Offers no resource packs, so a client that refuses them or asks to download any is rejected, as are pack responses out of order.
  - Clamps the requested chunk radius to both the server and client maximums, asks the caller for the columns within `SPAWN_CHUNK_RADIUS` (4) of the player nearest first (`SpawnAction::SendChunk`), leaving the rest of the view to be streamed after spawn, ignores gameplay packets that arrive early, and rejects spawn packets out of order or a runtime ID other than the one announced in `StartGame`.
