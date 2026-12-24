# Common Problems

Read the last lines of the server window first. The server usually says what is wrong.

## It does not build

- `cargo` is not found: install [Rust](https://rustup.rs) and open a new terminal.
- A linker or C compiler is missing: install the Visual Studio C++ Build Tools on Windows, or `gcc` or `clang` on Linux.
- The Rust version is too old: type `rustup update`.

## It does not start

- The message names an option of `xo.toml`: fix that option. See [settings](settings.md).
- The address is already in use: another server or another copy of `xo` uses the port. Close it, or change `port`.
- The allowlist needs `xbox_auth = true`: turn `xbox_auth` on, or set `allowlist_enabled = false` in `access.toml`.
- `modules.toml names ...`: the folder name in the list must be exactly the folder name in `modules`.
- `modules are built with the source code of xo`: you listed a module in a downloaded server. Remove it, or [build from source](starting.md#from-source).
- The server could not be built with its modules: the error above names the module. Update it, or remove it from `modules.toml`.

## Players cannot join

- Check the game version: only 1.26.70 works.
- The server needs the internet to check Xbox accounts.
- Open port `19132`, TCP and UDP, in the firewall.
- NetherNet also uses one random UDP port for each player. Allow the `xo` program in the firewall, not only the port.
- From the internet, behind a home router: this is not tested. The server may give the player its local address. If players see the server but cannot join, forward only UDP `19132`, so the game uses RakNet.
- Many players behind one address, or a proxy: raise `max_connections_per_address`.
- The player is banned or not on the allowlist: see [commands](commands.md).

## Commands

- `op` fails: the player must be connected, and `xbox_auth` must be `true`.
- You cannot type commands in Docker: start it with `-dit` and use `docker attach xo`.

## Still stuck?

Ask on [Discord](https://discord.gg/Fqr6gmwGcE) or open an [issue](https://github.com/iqox/xo/issues). Include the log and your system. Remove names and addresses you do not want to share, and never send `nethernet_identity.key`.
