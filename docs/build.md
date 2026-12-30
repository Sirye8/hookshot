# Build from source

You need Windows 11, a current stable [Rust](https://rustup.rs) and the C++ build tools from Visual Studio. Rust's installer offers those tools if they're missing.

```powershell
git clone https://github.com/Sirye8/hookshot.git
cd hookshot
cargo test
cargo build --release
```

The program ends up in `target\release\Hookshot.exe`.

## Try it without touching your own settings

Set `HOOKSHOT_DATA` to an empty folder first. Hookshot then keeps its settings, uploads and log there.

```powershell
$env:HOOKSHOT_DATA = "$env:TEMP\hookshot-test"
cargo run
```

This copy runs beside an installed Hookshot. Options that change Windows itself, such as starting with Windows, still apply to your account, so leave those off while you test.

## Make the release files

```powershell
powershell -ExecutionPolicy Bypass -File scripts\package.ps1
```

This builds the program and puts four files in `dist`: the setup file, the portable zip and a `.sha256` checksum for each.

The drawing and network libraries only load when they're first needed. `build.rs` sets that up, for the Microsoft linker only.

The setup file is the program itself. When its name contains "setup", it copies itself into place instead of starting.

| Command | What it does |
| --- | --- |
| `Hookshot-1.2-setup.exe --silent` | Installs or updates without asking |
| `Hookshot.exe --uninstall` | Removes it and undoes its changes to Windows |
| `Hookshot.exe --uninstall --silent` | The same without asking; your settings stay |
| `Hookshot.exe --upload <file>` | Uploads a picture |
| `Hookshot.exe --edit <file>` | Opens a picture in the editor |
| `Hookshot.exe --quit` | Closes the running copy |

## CI

Every push checks the code on Ubuntu for the Windows target. The tests and the release files are built on Windows, because the tests use Windows' own picture and clipboard functions.
