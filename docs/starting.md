# Starting a Server

`xo` works with Minecraft: Bedrock Edition **1.26.70** only. A player with another version cannot join.

There are three ways to run it.

| Way | You need | Can add modules |
| --- | --- | --- |
| Download | Nothing | No |
| From source | Git, Rust, a C compiler | Yes |
| Docker | Docker | No |

## Download

Published versions appear on the [releases page](https://github.com/iqox/xo/releases). If the page is empty, there is no version yet: build from source.

1. Download the file for your computer: `windows-x64.zip`, `linux-x64.tar.gz`, or `linux-arm64.tar.gz`.
2. Unpack it.
3. On Windows, run `xo.exe`. On Linux, open a terminal in the folder and type `./xo`.

The file `SHA256SUMS` lets you check that the download is complete. Windows may warn you, because the program is not signed.

## From source

1. Install [Git](https://git-scm.com) and [Rust](https://rustup.rs) 1.100 or newer.
2. Install a C compiler: the Visual Studio C++ Build Tools on Windows, or `gcc` or `clang` on Linux.
3. Type:

```sh
git clone https://github.com/iqox/xo
cd xo
cargo run --release
```

The first build takes several minutes.

## Docker

Build the image in the source folder:

```sh
docker build -t xo .
```

On Linux, use the network of the computer. This is the easiest way for both connection types to work:

```sh
docker run -dit --name xo --network host -v xo-data:/data --stop-timeout 30 xo
```

On Docker Desktop, or if you cannot use `--network host`, open only UDP so the game connects with RakNet:

```sh
docker run -dit --name xo -p 19132:19132/udp -v xo-data:/data --stop-timeout 30 xo
```

To use NetherNet without `--network host`, set `public_address` and `peer_ports` (for example `"20000-20099"`) in `xo.toml`, and publish TCP `19132`, UDP `19132`, and that UDP port range with `-p`. Do not open TCP `19132` without setting `public_address`, or the server would give the player an address inside Docker that cannot be reached.

- `-v xo-data:/data` keeps the settings and worlds. If you use a folder of your computer instead, give it to user `10001`: `sudo chown 10001:10001 myfolder`.
- `docker logs xo` shows the log.
- `docker attach xo` lets you type commands. Leave with `Ctrl+P` and then `Ctrl+Q`. `Ctrl+C` stops the server.
- `docker stop xo` saves the world and stops.

## Update to a newer version

Your worlds, players, settings, and modules are not part of the program, so an update does not touch them.

1. Type `backup now`, wait for `finished`, and then `stop`. Copy the folder `config` too, if you have changed it.
2. Get the new version:
   - Download: unpack it and replace only the program, `xo.exe` or `xo`.
   - From source: type `git pull` in the folder of `xo`.
   - Docker: type `git pull`, build the image again, `docker rm xo`, and start it with the same `docker run`. The volume keeps everything.
3. Start the server and read the first lines. If a [module](first-module.md) does not compile, update it too, or take its name out of `modules.toml`.

New options do not appear in your `xo.toml`: they use their defaults, and [settings](settings.md) lists them. To go back, use the old program with the backup, because an older version may not open a world that a newer one has saved.

## Join

The server is ready when it prints `nethernet signaling listening`. In Minecraft, add a server with the address of the computer and port `19132`.

The server needs the internet so players can join, because it downloads the keys that check Xbox accounts.

Press `Ctrl+C` to save the world and stop.

Next: [settings](settings.md), [operators and commands](commands.md), [your first module](first-module.md).
