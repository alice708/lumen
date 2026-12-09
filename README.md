# Lumen

Control Tapo smart bulbs (L530, L535, L630) from an Android phone. Written in Rust, with the
UI in [Slint](https://slint.dev). The same code also runs on a desktop, which is the quick way
to develop and test it.

## What it does

- **Bulbs**: add a bulb by IP address, with an optional name and a room. Bulbs are saved by the
  app. Edit the name or room later, or delete a bulb. Home screen, then **Bulbs**.
- **Home**: one button per room.
- **Room screen**: the bulbs are drawn as buttons in a box.
  - **Arrange** unlocks the buttons so you can drag them to mirror the real room. **Done**
    locks them again. No separate screen, and the layout is saved.
  - All bulbs start selected. Tapping a bulb while everything is selected picks just that one;
    after that, taps add or remove bulbs. The selection is never empty (removing the last bulb
    selects everything again). **Select all** is one tap.
  - Controls at the bottom apply to the selected bulbs: on/off, brightness, and a White / Colour
    switch. White shows a colour temperature slider; Colour shows a 2D picker (hue left to
    right, saturation top to bottom).
  - Each button shows the colour its bulb is really showing, dims when the bulb is off, and goes
    grey when the bulb can't be reached.
- **Scenes** (per room): **+ Save scene** stores every bulb's own settings (on/off, brightness and
  white temperature or hue/saturation) exactly as they are right now. Tap a scene to put each
  bulb in the room back how it was. A bulb that was unreachable when you saved, or was added
  later, is left alone by that scene. **Manage** lists the scenes with
  Rename and Delete.
- **Account**: your TP-Link login (the one you use in the Tapo app). Entered once in the app.

## Run it on a desktop

```bash
# Debian / Ubuntu (WSL included)
sudo apt install pkg-config libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-dev

# Try the whole app with pretend bulbs, no hardware or account needed:
LUMEN_FAKE=1 cargo run

# With real bulbs:
cp .env.example .env     # then edit it
cargo run
```

On WSL, if you see an "xdg desktop settings" warning, run `dbus-run-session -- cargo run`.

### `.env` (desktop testing only)

| Variable | Meaning |
|---|---|
| `TAPO_USERNAME`, `TAPO_PASSWORD` | Your TP-Link login. Wins over the account saved in the app. |
| `LUMEN_BULBS` | In double quotes, on one line: `ip\|name\|room` entries, comma separated. Name and room are optional. Added once on startup; after that they are ordinary saved bulbs. |
| `LUMEN_FAKE` | `1` swaps in pretend bulbs (and adds a demo living room and bedroom). Uses its own `demo` data folder. |
| `LUMEN_DATA_DIR` | Where bulbs, rooms and scenes are saved. |

`.env` is in `.gitignore`. Never commit it.

## Build for Android

**This part was not built or run while writing the project** (the environment it was written in
could not download the Android toolchain). The Android entry point follows Slint's documented
pattern, but expect to fix small things on the first build.

```bash
rustup target add aarch64-linux-android
cargo install cargo-apk
# Android SDK + NDK installed, with ANDROID_HOME and ANDROID_NDK_ROOT set
cargo apk run --lib          # with a phone connected and USB debugging on
```

Things worth knowing:

- The bulbs speak plain `http` on your network, which Android blocks by default.
  `Cargo.toml` turns this on with `uses_cleartext_traffic = true`. If the bulbs are unreachable
  from the phone but work on desktop, check that this reached the manifest.
- Your phone must be on the same Wi-Fi network as the bulbs.
- Data is stored in the app's private folder. The TP-Link password is stored there as plain
  text (readable only by this app). The Android Keystore would be the proper upgrade.
- The emulator sits behind NAT and cannot see your bulbs. Use a real phone.
- `tapo`'s TLS stack builds C code (`aws-lc-sys`); if the NDK build fails there, that is where
  to look first.
- The Back button: the app handles the Escape key as "go back". Whether Android's Back button
  arrives as Escape is something to check on a device.

## How it is put together

```
ui/*.slint         Screens: home, room, bulbs, bulb form, account, dialogs
src/app.rs         Connects screens to the data, the selection and the bulbs
src/model.rs       Bulbs, rooms, scenes and the rules for changing them (pure, tested)
src/selection.rs   Which bulbs are selected (pure, tested)
src/store.rs       Saving to disk (atomic writes, damaged files kept aside)
src/controller.rs  One worker per bulb: ordered commands, reconnect, timeouts
src/device.rs      The Device / Connector traits: the only thing the app knows about bulbs
src/tapo_device.rs The real backend, using the `tapo` crate (the only file that imports it)
src/fake_device.rs Pretend bulbs for tests and LUMEN_FAKE
src/env.rs         .env parsing
```

The `Device` / `Connector` traits are the seam for replacing the `tapo` crate with your own
protocol client later: write a second `Connector` and nothing else changes.

Why a worker per bulb: commands to one bulb are applied one at a time, in order (bulbs handle
overlapping requests badly), while different bulbs run in parallel. A dropped session is
re-established once automatically.

## Tests

```bash
cargo test           # 55 tests
cargo clippy --all-targets
```

- Unit tests cover the model, selection, storage, colour maths, `.env` parsing, the controller
  (ordering, reconnect, offline bulbs) and the conversion of what a bulb reports.
- `tests/app_flow.rs` builds the real screens and presses their buttons without a display
  (open rooms, select bulbs, change settings, save and apply scenes, move bulbs, add, edit and
  delete bulbs) against fake bulbs.

To see every screen as an image without a window system:

```bash
cargo run --example render -- ./shots   # writes raw .rgba files (800x1600)
```

## Known limits

- Not yet run against a real L630. The calls compile against `tapo` 0.9, but how a real bulb
  reports colour mode (the app treats "colour temperature 0 plus a hue" as colour mode) is
  worth checking first.
- A bulb's state is read at startup and after each command. Changes made from another app are
  not noticed until you next change something.
- Scenes saved by the first version (one look for the whole room) still load and apply that
  look to every bulb.
- Rooms exist because bulbs are in them: there is no separate "create room" step, and a room
  disappears when its last bulb is moved or deleted.

## Notes

- `Cargo.toml` enables the `pkcs1v15` feature of `rsa` and `Cargo.lock` pins `pretty-hex` to
  0.4.1. Both work around the published `tapo` 0.9.0 not compiling against the newest releases
  of those crates. Keep `Cargo.lock` when copying the project.
