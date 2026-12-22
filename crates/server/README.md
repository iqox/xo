# xo-server

The complete `xo` server as a library, so a program of your own can run it. The `xo` program only calls it.

## What this crate does

- **Running the server (`run`)**:
  - Reads `xo.toml` and `access.toml`, opens the world, and accepts players over RakNet and NetherNet until it is told to stop. It returns the exit code of the program.
  - `import <world folder>` as the arguments of the program copies a Bedrock world and returns.
  - It must be called inside a Tokio runtime with several threads. It writes its log to the terminal unless the program has already set up `tracing`.
- **Tasks**:
  - One task owns the level and is the only one that changes it. Every connection, the storage thread, and the console talk to it through bounded channels, so there are no locks.
  - A connection that does not read its packets in time is closed instead of holding back the others.
- **Stopping**:
  - `Ctrl+C`, the `stop` command, closing the window, and the signals of the system all disconnect the players, save the world, and close it before returning.
