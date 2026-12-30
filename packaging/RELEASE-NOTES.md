# PocketFox 0.1.0-alpha.1

PocketFox is a local-first alternative to Postman. Desktop and CLI share the same Rust core and workspace files. No cloud account, hosted workspace or synchronization service is required.

## Highlights

- **Local by design.** Requests, collections and runtime data live on your machine.
- **Built in Rust.** On macOS Apple Silicon, the release executables are about 14.2 MiB for CLI and 29.7 MiB for Desktop. In a local 30-run measurement, `pocketfox-cli --help` took a median of 3.9 ms (including process launch). Results vary by machine.
- **Git-friendly collections.** Collections use structured JSON files with separate request files, making changes easier to review and version in Git. Local drafts and runtime data stay separate from collections.

## Downloads

Each platform has separate Desktop and CLI archives with SHA-256 checksums. Verify the checksum before extracting.

| Platform | Architecture | Verification |
|---|---|---|
| macOS | Apple Silicon | Local package, signature and launch checked |
| macOS | Intel | Local package and launch checked under Rosetta |
| Windows | x86_64 | CLI checked under Wine; Desktop failed under Wine. Native Windows not tested |
| Linux | x86_64 | CLI and Desktop startup checked in a container with Xvfb |

Only attach platforms whose packages were successfully built. See the release checksums for the exact files.

## First launch

On macOS, PocketFox.app is ad hoc signed and has not been notarized by Apple. The executable permissions are already set in the ZIP; no `chmod` or Terminal command is needed. Extract the ZIP, move PocketFox.app to Applications, and double-click it.

If Gatekeeper blocks the first launch, verify the source and checksum, then attempt to open the app. Go to System Settings → Privacy & Security → Open Anyway and confirm Open. Subsequent launches use a normal double-click. Follow [Apple's guidance](https://support.apple.com/en-us/102445). Do not disable Gatekeeper globally.

Extract the CLI archive and run `./pocketfox-cli --help` from its directory. On Windows use `.\pocketfox-cli.exe --help`. On Linux, install the native graphics and window-system libraries required by your distribution.

Create a collection and request, enter a URL, send it, and save it. Restart to reopen the saved request.

## Data and limitations

The default workspace is `~/PocketFox` on macOS and Linux and `%USERPROFILE%\PocketFox` on Windows. Back up the whole workspace before upgrading. Runtime drafts and history may contain sensitive data in plaintext. Review files before sharing them.

This is an alpha release. See LICENSE and THIRD-PARTY-NOTICES.txt for usage terms and dependency notices. Report defects with reproduction steps and sanitized data.
