# xo-testing

A server without a network, with simulated players, to test modules and minigames in milliseconds.

## What this crate does

- **Server (`TestServer`)**:
  - Holds a real `xo_player::Level` with the data of the game, a flat world of stone, and the commands of the server. Nothing is imitated: the players send the same packets as the game, and the level answers as it does in a real server.
  - `start` tells the modules that the server started. Install them before with `level_mut().install`.
  - Time only moves with `tick` and `ticks`, so a test of a five minute match runs at once and always gives the same result.
- **Players**:
  - `join` returns a player who has finished entering. `walk_to`, `press`, `break_block`, `click_block`, `click_air`, `drop_held`, `hold`, `select`, `say`, and `run` act as that player. `attack` hits another player, `fall` climbs and falls some blocks, and `respawn` leaves the death screen. `send` sends any packet.
  - `press_button`, `answer_form`, and `close_form` answer the open form, which `form` returns. `click_chest` and `close_chest` act on the open chest menu, and `chest_item` reads it. The sidebar and the boss bar are in `player`.
  - `messages` returns the text the player has been shown since the last call, `packets` returns every packet, and `kicked` returns the reason if the server removed the player.
- **Checks**:
  - `block_at` returns the name of a block, `player` the state of a player, and `level` everything else.

## Limits

- `break_block` starts to break a block. In survival mode the block takes its time, as in the game, so the test must keep sending `press` or `walk_to`.
- The world is not read from or written to the disk.
