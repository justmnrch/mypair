# mypair

**Sideload SideStore and LiveContainer from your iPhone or iPad. No computer needed.**

mypair runs inside Open Minis. It pairs your device with itself, signs the app with your Apple ID, installs it and places the pairing file for you.

## Features
- On-device pairing through iOS 27's Developer Mode
- SideStore (stable or nightly)
- LiveContainer + SideStore (stable or nightly)
- Automatic pairing file placement
- Certificate list and revoke
- A simple touch interface with light and dark modes

## Requirements
- iOS or iPadOS 27 or later, with Developer Mode on
- Wi-Fi
- [LocalDevVPN](https://apps.apple.com/search?term=LocalDevVPN), connected
- Open Minis 1.16 or later, with Local Network and notifications allowed
- An Apple ID (a free account works)

## Install
1. Download `mypair` from the Releases page.
2. In Open Minis, go to Settings › Mount External Folders and pick the folder holding it.
3. Run this in the terminal, replacing `FOLDER`:

```sh
cp /var/minis/mounts/FOLDER/mypair ~/ && chmod +x ~/mypair && cd ~ && ./mypair
```

4. Choose **Install an app** and follow the prompts.
5. Trust your account in Settings › General › VPN & Device Management.

## Good to know
- With a free Apple ID, apps expire after 7 days. Refresh them in SideStore.
- Revoking a certificate can stop apps signed with it from opening.
- Keep Open Minis in front while it works.

## Build from source
Needs Rust, Python and pip.

```sh
rustup target add aarch64-unknown-linux-musl
pip install ziglang
cargo install --locked cargo-zigbuild
cargo zigbuild --release --target aarch64-unknown-linux-musl
```

The binary is written to `target/aarch64-unknown-linux-musl/release/mypair`.

## Security
- Your Apple ID password is used for Apple sign-in and is not saved by mypair.
- SideStore's anisette servers help with sign-in.
- Never share `rp_pairing_file.plist` or the `~/.mypair` folder.
- Use this at your own risk. A spare Apple ID is a sensible choice.

## Credits
Built on [idevice](https://github.com/jkcoxson/idevice) and [isideload](https://github.com/nab138/isideload). Pairing file locations follow [iloader](https://github.com/nab138/iloader).

Not affiliated with Apple, SideStore, LiveContainer or Open Minis.

## License
MIT
