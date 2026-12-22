# xo-config

The format of the settings file of an `xo` server. It never touches the disk: the caller reads the file and passes its text.

## What this crate does

- **Settings (`ServerConfig::parse`)**:
  - Reads [TOML](https://toml.io) and returns a `ServerConfig` whose values are all within their limits, or an error. There is no partial result.
  - An option that is missing takes its default value, so a file written for an older version keeps working.
  - An unknown option or section is an error, so a misspelled name is never ignored. PocketMine-MP turns a number it cannot read into 0, and Dragonfly ignores options it does not know.
- **Errors (`ConfigError`)**:
  - A mistake in the file itself is reported with its line and column. A value that is not allowed is reported with the name of the option, the value found, and the values accepted.
- **Default file (`DEFAULT_FILE`)**:
  - The text to write when a server has no settings file yet. It explains every option and holds the same values that missing options take.

## Options

| Option | Values | Default |
| --- | --- | --- |
| `server.name` | 1 to 64 characters | `A xo server` |
| `server.description` | up to 64 characters | `https://github.com/iqox/xo` |
| `server.port` | 1 to 65535 | `19132` |
| `server.max_players` | 1 to 256 | `20` |
| `server.xbox_auth` | `true` or `false` | `true` |
| `server.max_connections_per_address` | 1 to 256 | `8` |
| `world.file` | a path | `world.redb` |
| `world.game_mode` | `creative`, `survival`, `adventure`, or `spectator` | `creative` |
| `view.max_chunk_radius` | 4 to 12 chunks | `8` |
