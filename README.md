# Nyx Launcher

The launcher for [Nyx](https://github.com/strezcik/NYX-Client), a black and white visual client for Minecraft 1.21.11 to 26.3. One exe for Windows: it brings Nyx, Nyx+ and Fabric API, downloads the game and starts it.

**[Download NyxLauncher.exe](https://github.com/strezcik/NYXLauncher/releases/latest/download/NyxLauncher.exe)**

- Sign in with Microsoft, with as many accounts as you like. You type your password on Microsoft's own page, never in the launcher.
- Instances with their own mods, memory and edition, Nyx or Nyx+.
- Mods from Modrinth and CurseForge, searched inside the launcher. One button updates them all, another one takes the update back.
- When the game crashes, the launcher says why and offers a fix.
- World backups, by hand and by themselves before updates of mods, Nyx or Minecraft.
- Share an instance as a short code with its mods and Nyx settings.
- Your favorite servers on the Play page, and the screenshots of all instances in one place.
- Nyx keeps itself up to date: every time you press Play, a newer Nyx is fetched from GitHub and checked first.
- When instances still have an old Nyx, a bar tells you how many, and one button updates them all.
- A bar tells you when a new version of the launcher is out, and one click updates it. Close it and it stays away until the next day.

You need a Microsoft account that owns Minecraft: Java Edition. Java 25 comes with it when your PC has none, straight from Mojang.

## Build

Needs Rust and the Visual Studio C++ build tools.

```
cargo build --release    # target/release/NyxLauncher.exe
cargo test
```

The Nyx jars in `assets/mods` (one for each edition and Minecraft version) come from the client's repository. They are used when there is no newer one on GitHub or no internet; `NYX_VERSION` in `src/launch.rs` must match them.

## New version

Raise `version` in `Cargo.toml`, build, and make a release here with the tag `v<version>` and `NyxLauncher.exe` attached. Every launcher looks at the latest release when it starts and then once an hour.

## License

Copyright (C) 2026 strezcik. Nyx Launcher is free software under the [GNU General Public License v3.0](LICENSE): use, change and share it, as long as what you share stays open under the same license. It comes without any warranty.

The Inter fonts keep their [own license](assets/Inter-LICENSE.txt), and so does Fabric API (Apache 2.0). Not an official Minecraft product, not approved by or associated with Mojang or Microsoft.
