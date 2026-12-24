xo - a Minecraft: Bedrock Edition server base
For Minecraft 1.26.70 (protocol 2259) only.

This is the plain server. It does not need Rust or any other tool.

Start it
  Windows: open this folder and run xo.exe
  Linux:   open a terminal in this folder and type ./xo

The server creates its files (xo.toml, the world, and so on) in the folder
you start it from. Players need port 19132, TCP and UDP. Press Ctrl+C to
save the world and stop.

Games and features (modules)
  This download cannot add modules. Modules are Rust code that is built
  together with the server, so you need Rust and the source code of xo:
  https://github.com/iqox/xo
  You can move your xo.toml, access.toml, world.redb, worlds folder, and
  nethernet_identity.key into the source folder to keep your server.

Guides: https://github.com/iqox/xo/tree/main/docs
Keep nethernet_identity.key private.
