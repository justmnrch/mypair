# mypair

Installs SideStore or LiveContainer + SideStore on an iPhone or iPad from the device itself, using Open Minis. Installs your own IPA from Files too. Pairs the device, signs with your Apple ID, installs, places the pairing file and manages certificates.

## Requirements
- iOS/iPadOS 27 or later, Developer Mode on, Wi-Fi
- Open Minis 1.16 or later, with Local Network and notifications allowed
- LocalDevVPN, connected

## Use
Download and run `mypair` directly in Open Minis:

    wget -O mypair https://github.com/justmnrch/mypair/releases/latest/download/mypair && chmod +x mypair && ./mypair

Or download `mypair` from Releases, put it in a folder mounted in Open Minis, then run (replace FOLDER):

    cp /var/minis/mounts/FOLDER/mypair ~/ && chmod +x ~/mypair && cd ~ && ./mypair

## Build
Needs Rust, Python and Zig (installed through pip):

    rustup target add aarch64-unknown-linux-musl
    pip install ziglang
    cargo install --locked cargo-zigbuild
    cargo zigbuild --release --target aarch64-unknown-linux-musl

The binary is `target/aarch64-unknown-linux-musl/release/mypair`.

## Privacy
- Your password goes through isideload's Apple sign-in and is not saved by mypair.
- Third-party anisette servers (run by SideStore) supply sign-in headers.
- `rp_pairing_file.plist` and `~/.mypair` are sensitive. Never share or commit them.

## Credits
Built on [idevice](https://github.com/jkcoxson/idevice) and [isideload](https://github.com/nab138/isideload). Pairing file locations follow [iloader](https://github.com/nab138/iloader). Not affiliated with SideStore, LiveContainer or Apple.
