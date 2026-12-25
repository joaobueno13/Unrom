# Unrom

[Português](README.md) · **English**

Android app that extracts the `romfs` and `exefs` folders from Nintendo Switch `.nsp`, `.xci`, `.nsz` and `.xcz` files, with updates and DLCs. Works offline, in Portuguese and English, following the device's language.

> [!IMPORTANT]
> **Bring your own ROMs and keys.** Unrom does not include, download or point to games or keys. It is for dumps you made yourself, of games you bought, with the keys from your own console. Requests for games, keys or links will be closed.

## About the project

- **Made almost 100% with AI.** Nearly all of the code, tests and texts were written by Claude, from Anthropic. I decided what the app should do and tested it on my phone.
- **Born out of curiosity.** I published it because it may help other people.
- **Not complete yet.** It was tested with few games and on a single device. Some games may fail; see the [limits](#limits).
- **No promise of continuity.** You can [report bugs](#reporting-bugs), but there is no guarantee that they will be fixed or that the app will keep being developed. The license lets you make your own version.

## Installing

You need Android 11 or newer, on a 64-bit device (`arm64-v8a`).

1. Download the `.apk` from the [latest release](https://github.com/joaobueno13/Unrom/releases/latest) and open it on your phone.
2. If Android asks, allow installing apps from that source.
3. When the app opens, turn on **Access to all files**. The app reads the games and writes thousands of files straight to the device's folders, and Android requires this permission for that.

## Using

1. Choose `prod.keys` and, if the game needs it, `title.keys`. They are stored only inside the app.
2. Tap **Game folder** and use the folder where the files are. The app finds the ROM, the newest update and the DLCs, and shows the game's name and icon. If you prefer, choose each file by hand; only the **Base ROM** is required.
3. In **Output**, create or choose a subfolder.
4. If you want, open **More options** to extract only a part or to check the dump first.
5. Tap **Extract**. You can turn off the screen or leave the app; the progress stays in the notification.

| "Merge the DLCs into the same romfs" option | Result |
|---|---|
| Off | `exefs/` and `romfs/` with the update applied, and `dlc/<id>/romfs/` for each DLC |
| On | `exefs/` and a single `romfs/` with the game, the update and the DLCs; for repeated files, the last one is kept |

**More options**

- **exefs and romfs:** extract both or only one of them.
- **Folders of the romfs:** choose which folders you want. This also applies to the DLCs.
- **Check the files:** before extracting, reads in full the inner files it is going to use and compares them with the hash in each one's name. This makes it slower.

**Several games:** if the folder has more than one, mark the ones you want. They are extracted one after another, each in its own subfolder. If one fails, the others go on.

While extracting, everything stays in `unrom-partial/`, and only moves to its final place at the end. The app does not overwrite a `romfs`, `exefs` or `dlc` that already exists in the output.

## Limits

- Some `.nsz` and `.xcz` files (the *solid* type) have to be decompressed first. The app does it by itself, but it takes longer and uses, during the extraction, extra space the size of the game.
- Some ROMs (sparse romfs) come without the parts that the update replaces. They can only be extracted together with the update; without it, the app tells you.
- `.nsz` and `.xcz` have worked with real games, but in few tests. Compressed romfs and sparse romfs were tested only with artificial files, made from the format's documentation.
- It looks for games in the chosen folder and in the folders directly inside it, no deeper.
- Without the check option, a damaged dump can produce damaged files.
- For *solid* `.nsz` and `.xcz` files, you cannot choose the folders.

## Next versions

The next step is to measure the speed on the phone, to know what is worth speeding up, and to work on the visuals. This is an intention, not a promise; the details are in the [roadmap](docs/planejamento.md) (in Portuguese).

## Reporting bugs

[Open an issue](https://github.com/joaobueno13/Unrom/issues/new/choose) with:

- the text from the **Copy error** button, which already has the message, the app version, the device and the Android version, without your folders;
- the file format (`.nsp`, `.xci`, `.nsz` or `.xcz`) and whether you used an update or DLCs.

**Never send** keys, ROMs, files extracted from games, or links to them.

## Building

Tools: Rust with the `aarch64-linux-android` and `x86_64-linux-android` targets, `cargo-ndk`, Android SDK 37, build-tools 36.0.0, NDK 30.0.16248370 and a JDK (Android Studio's works). The `JAVA_HOME` and `ANDROID_HOME` variables must point to the JDK and the SDK.

```
cargo test
cd android
./gradlew assembleDebug
```

| Folder | What it is |
|---|---|
| `core/` | format reading, cryptography and extraction, in Rust |
| `cli/` | the same extractor for the PC (messages in Portuguese): `cargo run --release -p unrom-cli` |
| `jni/` | bridge between the core and the app |
| `android/` | the app, in Kotlin and Compose |

The steps to sign a release APK are in the [Portuguese README](README.md#apk-de-lançamento).

## Legal notice

Independent, non-profit project, not affiliated with or endorsed by Nintendo. Nintendo Switch is a trademark of Nintendo, mentioned here only to say which files the app works with. The rules on copying games and opening protected files change from country to country: check yours. Do not distribute the extracted files; they still belong to the game's owners.

## License

[MIT](LICENSE), only for this project's code. The app is provided as is, without warranty. The licenses of the libraries used are in [licenses.txt](android/app/src/main/assets/licenses.txt). The formats were implemented based on [hactool](https://github.com/SciresM/hactool), on the behavior of [Atmosphère](https://github.com/Atmosphere-NX/Atmosphere) and on the [Switchbrew](https://switchbrew.org/wiki/NCA) documentation; NSZ, on [nsz](https://github.com/nicoboss/nsz).
