# PocketFox

PocketFox is a local-first API workbench with a desktop interface and a command-line client. Both use the same Rust core. Collections and requests are stored as files in your workspace.

## Getting started

Download the package for your operating system from [Releases](https://github.com/Aevum12/PocketFox/releases). The first release is an alpha. Check the platform notes attached to the release before running it.

Verify the archive's SHA-256 against its accompanying checksum before extracting it. On macOS, move PocketFox.app to Applications and open it. The app is ad hoc signed and is not notarized. If macOS blocks it, after verifying the source and checksum, open System Settings → Privacy & Security → Open Anyway and confirm. See [Apple's instructions](https://support.apple.com/en-us/102445).

Extract the CLI archive and run `./pocketfox-cli --help` from its directory on macOS or Linux. On Windows, run `.\pocketfox-cli.exe --help` in PowerShell. Linux Desktop requires an X11 or Wayland session, Vulkan and an XDG Desktop Portal backend for file dialogs. On Debian and Ubuntu, install `libxkbcommon-x11-0`, `libxkbcommon0`, `libvulkan1`, a Vulkan driver such as `mesa-vulkan-drivers`, and `xdg-desktop-portal` with a backend suitable for your desktop. Windows Desktop has not been tested on native Windows.

Open PocketFox, create a collection and a request, enter a method and URL, then select Send. Save the request to the collection. Drafts are saved locally on an interval; explicit Save updates the collection.

## Local data

The default workspace is `~/PocketFox` on macOS and Linux, and `%USERPROFILE%\PocketFox` on Windows. Collections are portable files. Runtime data, including desktop drafts, history and local file references, lives separately in the workspace's `runtime/` directory and is excluded from Git. Drafts can contain plaintext credentials. Back up the workspace before upgrading and review files before sharing them.

## Build from source

Install Rust 1.95 or newer and the native dependencies required by eframe for your platform.

```sh
cargo test --locked --workspace
cargo run --locked -p pocketfox-desktop
cargo run --locked -p pocketfox-cli -- get https://example.com
cargo run --locked -p pocketfox-cli -- workspace list
cargo run --locked -p pocketfox-cli -- --help
```

Build optimized clients with `cargo build --locked --release -p pocketfox-desktop -p pocketfox-cli`. The executables are in `target/release/`.

## Project layout

- `crates/pocketfox-core` — shared application API and storage
- `apps/pocketfox-desktop` — desktop client
- `apps/pocketfox-cli` — terminal client

## License

PocketFox uses its own Internal Use License. See [LICENSE](LICENSE) for the
terms, including the Anthropic exclusion. Third-party components retain their
respective licenses.

The terms were inspired by [PolyForm Internal Use 1.0.0](https://polyformproject.org/licenses/internal-use/1.0.0)
and [MIT + NO CLAUDE 1.0](https://github.com/the-shop/mitnc/blob/main/versions/MITNC-1.0/LICENSE).
These links describe provenance; neither upstream license is offered as an
alternative license for PocketFox.
