# xo-player

Pure, deterministic player and level state for Minecraft: Bedrock Edition `1.26.70` (protocol `2259`) connections. It performs no I/O and keeps no clock.

## What this crate does

- **Shared level (`Level`, configured by `LevelSettings`)**:
  - Owns the single `xo-world` `World` that every player edits, so there is exactly one owner and no locks. The caller feeds it `join`, `handle`, and `leave` for each `PlayerId` (which is also the player's runtime ID) and receives a list of `(PlayerId, LevelEvent)` pairs: packets to send, `Spawned`, or `Kick` when a spawn packet arrives out of order.
  - Runs the spawn sequence for each joining player, building every spawn chunk from the shared world at the moment it is sent, then hands the player to a `PlaySession` and sends its start packets.
  - Sends every block a player changes as `UpdateBlock` to the other players that already have that chunk, including players still spawning, as Dragonfly, PocketMine-MP, Nukkit, and Cloudburst do. Players that receive the chunk later get the change inside it.
  - Shows players to each other, as Dragonfly, PocketMine-MP, Nukkit, and Cloudburst do: each `join` carries a `PlayerProfile` (name, UUID, XUID, PlayFab ID, and an `Arc<Skin>` shared by every list entry). When a player spawns, it receives a `PlayerList` with every playing player, itself included, and every other player receives its entry. A player receives `AddPlayer` for another player once the other stands in a chunk it already has, and `RemoveActor` once it does not; movement is sent as `MoveActorAbsolute` only to players that see the mover, and only when the position or rotation changed. `leave` sends `RemoveActor` to those who saw the player and a `PlayerList` removal to everyone playing.
  - Ignores packets from unknown players, a second `join` for the same player, and everything for a player after `leave`.
- **Server-authoritative inventory (`PlayerInventory`)**:
  - Holds the 36 hotbar and inventory slots, the cursor, and the creative output slot, assigning a unique stack network ID to every new stack.
  - Applies each `StackRequest` to a staged copy and commits it only when every action succeeds, so a rejected request never leaves a partial change.
  - Supports moving, splitting, merging (up to the maximum stack size of each item, from `SpawnCatalog::stack_sizes`), swapping, and dropping stacks, plus taking items from the creative inventory and destroying them, which are allowed only in creative mode. It validates container IDs, slot ranges, and the stack network IDs the client claims; the request ID is accepted in place of a stack network ID only for slots changed earlier in the same request.
  - Accepts `MineBlock` when the hotbar slot holds the stack the client names, and rejects every action it does not implement, so the client always receives a response.
  - Reports every changed slot in an `ItemStackResponse`, or rejects the request so the client restores its own view.
- **Play session (`PlaySession`, configured by `PlaySettings`)**:
  - Sends the player state when play starts, as Dragonfly, PocketMine-MP, Nukkit, and MiNET do: `SetActorData` with gravity, climbing, and breathing enabled, the player size, and full air (`MAX_AIR_SUPPLY`); `UpdateAbilities` with the base layer for the game mode (flight, instant building, and invulnerability only in creative mode) and the vanilla fly and walk speeds; and `UpdateAttributes` with the vanilla movement speed. Without these the client floats after flight and moves at the wrong speed.
  - Follows the `StartFlying` and `StopFlying` input flags, and answers an attempt to fly where flight is not allowed with `UpdateAbilities`, so the client stops flying.
  - Sends the empty inventory, offhand, and armour windows when play starts.
  - Opens the player inventory on `Interact`, answers `ContainerClose`, follows the selected hotbar slot from `MobEquipment`, and answers every `ItemStackRequest`, including those embedded in `PlayerAuthInput`.
- **Block interaction (`PlaySession` with a borrowed `xo-world` `World`)**:
  - `PlaySession::handle` takes the world by mutable reference and returns the positions it actually changed, so the owner of the world can tell other players.
  - Follows the player position and rotation from `PlayerAuthInput`, ignoring non-finite values.
  - Movement safety check: a single input that moves the player more than `MAX_MOVE_DISTANCE` (15 blocks) is answered with `MovePlayer` in reset mode back to the last accepted position, and later inputs are ignored until the client reports a position within `RESYNC_DISTANCE` (1 block) of it. This protects the server from teleporting clients; it is not an anti-cheat.
  - Places the held block from an `InventoryTransaction` only when the held item matches the client, the clicked block is not air, the target is within 12 blocks, and the target is clear of the player. The block counts as inside the player only if it overlaps the player at both the server position and the position the client reports for the click (`UseItem` player position), which is trusted only within `MAX_CLICK_DRIFT` (1 block) of the server position. The body is shrunk by 0.0001 so touching the edge is not an overlap. This removes the block flicker of fast bridging, where the server position is a tick behind the client, without leaving blocks that exist only on the client. Clicking a replaceable block (`REPLACEABLE_BLOCKS`, light blocks, and empty snow layers) places into it; otherwise the block goes against the clicked face, and only into a replaceable block. Both positions are sent back with `UpdateBlock`, so any prediction the server did not accept is undone.
- **Placement rules (`oriented_block`, `merged_slab`, `completed_slab`, `is_replaceable`)**:
  - Derived from the block states in the shared `BlockPalette` rather than from per-block code: `pillar_axis` follows the clicked face, `minecraft:cardinal_direction` faces the player, stairs (`weirdo_direction` and `upside_down_bit`) face away from the player and turn upside down when placed from above or on the upper half of a side, half slabs (`minecraft:vertical_half`) take the top half under the same rule, and `minecraft:block_face` follows the clicked face.
  - A half slab placed on the open half of the same slab, or into the space beside it with the opposite half, becomes the matching double slab.
  - Blocks whose orientation depends on per-block semantics (`facing_direction`, `direction`, torches, doors, beds) keep their default state.
  - Breaks blocks instantly from block actions and break-block use items. Placing and breaking are allowed only in creative mode; in any other mode, and for blocks out of reach, the client's change is undone.
- **Chunk streaming (`ChunkView`)**:
  - Marks only the columns sent during spawn (radius `SPAWN_CHUNK_RADIUS`, 4) as sent and queues the rest of the view; it then sends `NetworkChunkPublisherUpdate` whenever the player enters another chunk, forgets columns that leave the radius, and queues the new ones nearest first.
  - Sends at most `CHUNKS_PER_INPUT` (4) columns for each `PlayerAuthInput`, so the rate follows the client tick without a clock.
  - Answers `RequestChunkRadius` after spawn with `ChunkRadiusUpdated`, clamped by both the server and client maximums.
