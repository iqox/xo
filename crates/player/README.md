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
  - Opens the player inventory on `Interact`, answers `ContainerClose`, follows the selected hotbar slot from `MobEquipment`, and answers every `ItemStackRequest`.
