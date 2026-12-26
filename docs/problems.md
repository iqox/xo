# Common Problems

Read the last lines of the server window first. The server usually says what is wrong.

## It does not build

- `cargo` is not found: install [Rust](https://rustup.rs) and open a new terminal.
- A linker or C compiler is missing: install the Visual Studio C++ Build Tools on Windows, or `gcc` or `clang` on Linux.
- The Rust version is too old: type `rustup update`.

## It does not start

- The message names an option of `xo.toml`: fix that option. See [settings](settings.md).
- `port 19132 is used by another program`: another server or another copy of `xo` uses the port. Close it, or change `port`.
- `Database already open`: another copy of `xo` is running in this same folder. Close it first.
- `cannot find the path specified`: `file` in `[world]` names a drive or a folder that does not exist. Write folders with `/`.
- `TOML parse error`: the line and the mark `^` show the place. Texts go between quotes, and numbers, `true`, and `false` without them.
- The allowlist needs `xbox_auth = true`: turn `xbox_auth` on, or set `allowlist_enabled = false` in `access.toml`.
- `modules.toml names ...`: the folder name in the list must be exactly the folder name in `modules`.
- `modules are built with the source code of xo`: you listed a module in a downloaded server. Remove it, or [build from source](starting.md#from-source).
- The server could not be built with its modules: the error above names the module. Update it, or remove it from `modules.toml`.

- `the first time takes minutes` stays for long: it is building. The first server with modules takes about as long as the first build, and the next ones much less.

## Players cannot join

- Check the game version: only 1.26.70 works.
- The server needs the internet to check Xbox accounts.
- Open port `19132`, TCP and UDP, in the firewall.
- Without `peer_ports`, NetherNet uses one random UDP port for each player. Allow the `xo` program in the firewall, or set `peer_ports` in `xo.toml` and open those UDP ports.
- From the internet, behind a home router: set `public_address` in `xo.toml` to your public IP address (not a domain name) and `peer_ports` to a small range such as `"20000-20099"`. Forward TCP `19132`, UDP `19132`, and those UDP ports to this computer. Friends on your home network keep working as before. Or forward only UDP `19132`, so the game uses RakNet.
- Many players behind one address, or a proxy: raise `max_connections_per_address`.
- The player is banned or not on the allowlist: see [commands](commands.md).

## Commands

- `op` fails: the player must be connected, and `xbox_auth` must be `true`.
- You cannot type commands in Docker: start it with `-dit` and use `docker attach xo`.

## Still stuck?

Ask on [Discord](https://discord.gg/Fqr6gmwGcE) or open an [issue](https://github.com/iqox/xo/issues). Include the log and your system. Remove names and addresses you do not want to share, and never send `nethernet_identity.key`.
