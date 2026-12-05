# OpenToyStory2

<img src="assets/readme/logo.png" alt="OpenToyStory2 logo" width="200">

**Toy Story 2: Buzz Lightyear to the Rescue, rebuilt in Rust.**

OpenToyStory2 is a free, fan-made remake of the engine behind the 1999 PC game *Toy Story 2: Buzz Lightyear to the Rescue*. It plays the game you already own, the same levels, characters, music and movies, on a modern Windows PC, and adds things the original never had, like mods.

**It doesn't include the game itself.** If you don't have it, the original is listed as abandonware [here](https://www.myabandonware.com/game/disney-pixar-toy-story-2-buzz-lightyear-to-the-rescue-bfq).

**Beta:** All 15 levels can be played from start to finish, but levels 2 to 15 are still being tested and polished. Expect the odd bug.

## Download here (Windows only):

[![Download for Windows](https://img.shields.io/badge/Download-Windows%20installer-2ea44f?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/opents2-project/OpenToyStory2/releases/download/v0.2.0/OpenToyStory2-0.2.0-setup.exe)
[![Latest release](https://img.shields.io/github/v/release/opents2-project/OpenToyStory2?style=for-the-badge)](https://github.com/opents2-project/OpenToyStory2/releases/latest)

**Antivirus warnings:** the installer isn't code-signed yet, so Windows SmartScreen may say it's from an unknown publisher, and a few antivirus scanners (for example on VirusTotal) may flag it. That's common for new, unsigned programs. The source code is all here, and you can check that your download is the file published here: in PowerShell, run `Get-FileHash .\OpenToyStory2-0.2.0-setup.exe`. For v0.2.0 the SHA-256 should be `6c9b7ea840b2c0147ad2f566b1c2d7aba389320fa2a5d1c08d084707b2e5f380`.

## Trailer:

[![OpenToyStory2 launch trailer](https://img.youtube.com/vi/KOCBkjdf0J0/maxresdefault.jpg)](https://www.youtube.com/watch?v=KOCBkjdf0J0)

## What you get

- **The whole game.** Every level from Andy's House to Zurg's Spaceship, the bosses, the races and challenges, the level-select map, the movies and the original soundtrack.
- **Made for modern PCs.** It runs in a resizable widescreen window at your display's resolution, smoothly on high refresh rate screens, with mouse look in first person.
- **Your saves still work.** Saves use the original game's format, so you can carry them over in either direction.
- **A friendly launcher.** It finds your installed game for you, sets up the music and movies from your disc or disc image, and lets you jump straight into any level.
- **Mods.** Play as Woody with a revolver, as one of Zurg's bouncing robots or as the giant Tin Man boss, or turn first person into a full shooter. You turn mods on and off with a tick box.

![The OpenToyStory2 launcher](assets/readme/ui.jpg)

## Getting started:

You'll need:

- A Windows PC.
- The original PC game *Toy Story 2: Buzz Lightyear to the Rescue*, installed from its disc.
- Optional: the game disc, a copy of it or a disc image (`.iso`), for the music and movies.

Then:

1. Download the latest installer (`OpenToyStory2-<version>-setup.exe`) from the [Releases page](https://github.com/opents2-project/OpenToyStory2/releases) and run it. It installs just for you and doesn't need administrator rights.
2. Open **OpenToyStory2** from the Start menu.
3. The launcher looks for your game. If it can't find it, open **Game Files** and point it at the folder that has `toy2.exe` in it. To get music and movies, also choose your disc or disc image under **Disc folder**.
4. Press **Play**.

Your settings and mods are kept in `%APPDATA%\OpenToyStory2` and your saves in `%APPDATA%\ts2-rust`. Uninstalling leaves both behind, so you won't lose anything.

![Gameplay](assets/readme/gameplay.png)

## Controls:

| Key | What it does |
|---|---|
| W A S D | Move (arrow keys in menus) |
| Space | Jump; press again in the air to double jump |
| E | Spin attack (hold to charge it up); in the air, stomp |
| Left mouse button | Fire the wrist laser (hold to charge) |
| Q | First person: look around with the mouse; X locks on to a target |
| Escape | Pause menu; back in menus |
| M | Music on or off |
| V | Switch between the original camera and a free camera |
| F11 or Alt+Enter | Fullscreen on or off; the resolution and display mode are also under Options, Configure GFX |

### Controller:

| Xbox | PlayStation | What it does |
|---|---|---|
| Left stick or d-pad | Left stick or d-pad | Move; choose in menus |
| A | Cross | Jump; press again in the air to double jump. Selects in menus |
| B | Circle | Spin attack (hold to charge it up); in the air, stomp. Goes back in menus |
| X | Square | Fire the wrist laser (hold to charge) |
| LB | L1 | First person: look around with either stick |
| RB | R1 | Lock on to a target in first person |
| LT and RT | L2 and R2 | Turn Buzz on the spot, or the camera in passive camera mode |
| Y | Triangle | Put the passive camera back behind Buzz |
| Right stick | Right stick | Turn the camera in passive camera mode (pause menu, Camera Mode) |
| Menu | Options | Pause menu |

You can change the buttons, and the keyboard keys, under Options, Configure Controller.

## Mods:

Mods come with the launcher. Open the **Mods** tab, tick the ones you want and press **Play Full Game Modded**. You can also try them on a single level with the **Level Tester**.

| Mod | What it does |
|---|---|
| **Play as Woody** | Run through the game as Woody, with Buzz's moves and a cowboy revolver. Press Q for first person: you see Woody's hand holding the gun, and you can run, jump and climb while you aim. |
| **First-Person Mod** | Play the whole game through Buzz's eyes, as a first-person shooter: run, jump, climb poles and ride zip lines without leaving first person. |
| **Play as Zurg's robot** | Bounce through the levels as one of Zurg's red spring robots. |
| **Play as the Tin Man** | Stomp around as the giant level 1 boss and knock out anything you walk into. |

Want to make your own? Mods are small text files that point at the game's own characters and objects. See the [modding guide](mods/README.md).

![The Play as Woody mod](assets/readme/modgameplay.png)

## Questions:

**Do I need the original game?**
Yes. OpenToyStory2 contains none of the game's levels, characters, sounds, music or movies. They're all loaded from your copy when you play, and we can't host the game for legal reasons.

**Is this official?**
No. It's an unofficial project made by fans, and it isn't affiliated with or endorsed by Disney, Pixar, Traveller's Tales or Activision.

**How was it made?**
The original game's workings were reverse engineered and then written again from scratch in the Rust programming language. None of the original program code is used.

**Does it work on Mac or Linux?**
Not yet. Windows only for now.

**I found a bug.**
Please [open an issue](https://github.com/opents2-project/OpenToyStory2/issues) and say which level you were on and what happened. A screenshot really helps.

## Credits

OpenToyStory2 is made by **lewiloon2k/asmerdon** and contributors, and inspired by [OpenMW](https://openmw.org), the open-source engine for Morrowind.

*Toy Story 2: Buzz Lightyear to the Rescue* was developed by Traveller's Tales and published by Activision. Toy Story and its characters are the property of Disney and Pixar.

## Licence

OpenToyStory2's own code is released under the [MIT licence](LICENSE). The licence covers this project's code only, not *Toy Story 2* or any of its files.

## For developers

Want to build it yourself, run the tests or see how things work inside? Start with [docs/developing.md](docs/developing.md). It covers the detailed status and known issues, running from source, building the installer, the code layout, the tests and tools, and the differences from the original.
