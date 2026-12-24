# Your First Module

A module adds a game or a feature to your server. It is a small piece of Rust code. You need the [source code and Rust](starting.md#from-source). A downloaded server or the Docker image cannot use modules.

This module welcomes each player and adds the command `/hello`.

## 1. Make the folder

In the folder of `xo`, make these files:

```text
modules/
  hello/
    Cargo.toml
    src/
      lib.rs
```

## 2. Write `Cargo.toml`

```toml
[package]
name = "hello"
version = "0.1.0"
edition = "2024"

[dependencies]
xo-server = { path = "../../crates/server" }
```

## 3. Write `src/lib.rs`

```rust
use xo_server::api::*;

#[derive(Default)]
struct Hello {
    visitors: u32,
}

impl Module for Hello {
    type Player = ();

    fn joined(&mut self, level: &mut Control<'_, Self>, id: PlayerId) {
        self.visitors += 1;
        level.tell(id, format!("Welcome! Visitor number {}", self.visitors));
    }

    fn commands(&self) -> Vec<Command> {
        vec![Command {
            name: "hello",
            aliases: &[],
            description: "Says hello",
            access: Access::Player,
            overloads: vec![vec![]],
        }]
    }

    fn run(&mut self, _: &mut Control<'_, Self>, _: Caller, _: &Call) -> Result<Vec<Reply>, Reply> {
        Ok(vec![Reply::done("Hello!")])
    }
}

pub fn module() -> impl Module {
    Hello::default()
}
```

- `module` is the function the server calls. Every module needs it.
- `joined` runs when a player enters a world.
- `commands` lists your commands and `run` answers them.
- Each world has its own copy of your module, so `visitors` counts one world.

## 4. Turn it on

Open `modules.toml` in the folder of `xo` (the server creates it the first time) and write the name of the folder:

```toml
modules = ["hello"]
```

## 5. Start

```sh
cargo run --release
```

Join and type `/hello`. After you change the code, restart the server.

If the module does not compile, the server does not start and shows the error. To turn it off, remove its name from `modules.toml`.

Next: [Writing a Module](modules.md) explains what modules can do. The folder `examples` has complete games. Then [publish your module](publishing.md).
