# xo-player

Pure, deterministic player state for a spawned Minecraft: Bedrock Edition `1.26.70` (protocol `2259`) connection. It performs no I/O and keeps no clock.

## What this crate does

- **Server-authoritative inventory (`PlayerInventory`)**:
  - Holds the 36 hotbar and inventory slots, the cursor, and the creative output slot, assigning a unique stack network ID to every new stack.
  - Applies each `StackRequest` to a staged copy and commits it only when every action succeeds, so a rejected request never leaves a partial change.
  - Supports taking items from the creative inventory, moving, splitting, merging (up to 64 items), swapping, dropping, and destroying stacks, and validates container IDs, slot ranges, and the stack network IDs the client claims, including the request ID it uses for slots changed earlier in the same request.
  - Reports every changed slot in an `ItemStackResponse`, or rejects the request so the client restores its own view.
- **Play session (`PlaySession`)**:
  - Sends the empty inventory, offhand, and armour windows when play starts.
  - Opens the player inventory on `Interact`, answers `ContainerClose`, follows the selected hotbar slot from `MobEquipment`, and answers every `ItemStackRequest`, including those embedded in `PlayerAuthInput`.
- **Block interaction (`PlaySession` with an `xo-world` `World`)**:
  - Follows the player position from `PlayerAuthInput`, ignoring non-finite values.
  - Places the held block against the clicked face from an `InventoryTransaction` only when the held item matches the client, the clicked block is solid, the target is air, within 12 blocks, and clear of the player, and otherwise sends `UpdateBlock` packets that restore both blocks on the client.
  - Breaks blocks instantly, as in creative mode, from block actions and break-block use items, and restores blocks that are out of reach.
