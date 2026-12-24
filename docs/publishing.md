# Publishing a Module

Give each module its own repository. Other people download it into their `modules` folder.

## Put it on GitHub

The folder of the module is the repository, with `Cargo.toml` at the top. Add a `README.md` that says what the module does and which commands it has, a `LICENSE` file, and a `.gitignore` with these lines:

```text
target
Cargo.lock
```

Then create an empty repository on GitHub and type, in the folder of the module:

```sh
git init
git add .
git commit -m "feat: first version"
git branch -M main
git remote add origin https://github.com/YOUR-NAME/hello
git push -u origin main
```

Keep the line `xo-server = { path = "../../crates/server" }`. It works for everyone who puts the module in `modules`.

Never add keys, passwords, `access.toml`, or worlds to the repository.

## Install a published module

In the folder of `xo`:

```sh
git clone https://github.com/YOUR-NAME/hello modules/hello
```

Add `"hello"` to `modules.toml` and start the server. To update it, type `git pull` in `modules/hello` and restart.

A module is a program with full access to the computer. Read its code, or install only modules from people you trust.

## When xo changes

`xo` is in early development, so a new version can break a module. Say in your README which commit of `xo` you tested. Type `git log -1 --format=%h` in the folder of `xo` to get it.
