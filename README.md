# Hide and Seek Multiplayer

Online co-op for up to 4 players in **Hello Neighbor: Hide and Seek** (Epic Games version). Open source, and no server to rent: players connect directly to each other.

![Two players in one lobby](docs/screenshots/lobby.jpg)

- **Lobbies by code.** Host, share five characters, play.
- **One shared world.** Items, doors, the brother and the toys in the basket are the same for everyone.
- **See each other,** animated, with name tags and whatever they are holding.
- **Saves for the whole group.** Everyone gets their items and position back.
- **Drop out and come back** with the same code.
- **Pick a character** in the lobby: the girl, Nicky, teen Nicky or the Neighbor. Only the look changes, never your size or speed; looking down shows your character's own body.
- **Mark a spot** with the middle mouse button: everyone sees it through walls for 8 seconds, with your name and the distance. In Brother vs Sister only the sisters see each other's marks.
- **Hints** (host's choice in the lobby): after 2 minutes without finding anything, every item still to find flashes through walls, with its distance and a ding.
- **Chase music volume** in the game's own Settings > GAME.
- **Brother vs Sister:** one random player is the brother and hunts the others. Each sister has lives (the host picks how many); a catch sends her back to the start. The sisters win by finishing the stage, the brother by catching everyone. The brother waits 10 seconds at the start, lives and roles show at the top of the screen, and a sister who is out watches the others (Left/Right to switch).

| | |
|---|---|
| ![MULTIPLAYER in the main menu](docs/screenshots/main-menu.jpg) | ![Multiplayer menu](docs/screenshots/multiplayer-menu.jpg) |
| ![Another player holding an apple](docs/screenshots/item-in-hand.jpg) | ![Two players in the toy basket](docs/screenshots/basket.jpg) |

**[Download the latest version](https://github.com/RichUmbrella/hide-and-seek-multiplayer/releases/latest)**. This is an early test version: see [Known limits](#known-limits).

This is an unofficial fan mod, not made or supported by the game's developers or publisher. It contains no game files, and you need your own copy of the game.

## Install

Everyone needs the Epic version of the game and the same version of the mod. Start the game once before installing, then close it and its launcher.

The same command installs the mod, or updates it to the latest version.

**Linux:** paste this in a terminal:

```bash
curl -fLo /tmp/hns-mp.sh https://github.com/RichUmbrella/hide-and-seek-multiplayer/releases/latest/download/hide-and-seek-multiplayer-linux.sh && sh /tmp/hns-mp.sh
```

It looks for the game in your home folder and on other drives, and tells Wine or Proton to use the mod. If it cannot find the game, add the game's folder at the end. Add `--uninstall` to remove the mod. It does not need sudo, and keeps a copy of the Wine settings it changes (`user.reg.before-hns-mp`).

**Windows:** paste this in PowerShell:

```powershell
irm https://github.com/RichUmbrella/hide-and-seek-multiplayer/releases/latest/download/install-windows.ps1 | iex
```

It finds the game through the Epic launcher and puts `XAPOFX1_5.dll` next to the game's exe. To remove it, run `$env:HNS_UNINSTALL = 1` first, then the same command. You can also copy `XAPOFX1_5.dll` from the release into `HelloNeighbor\Binaries\Win64` by hand. Windows may warn about it, because it is not signed.

Then start the game: MULTIPLAYER is in the main menu. Single-player saves are not touched.

## What is shared

- Loose objects, doors, switches and other things with a state: each change is sent by the player who makes it.
- Items: what somebody carries is gone for the others, and shows in their hand when they hold it. It drops if they leave.
- The brother: run by the game of the nearest player, and copied to everyone else.
- Goals: toys in the basket count for everyone, whoever brings them. When one player finishes a chapter, everybody moves on.
- The stage: when the host picks a stage or a save (MULTIPLAYER in the pause menu, or the game's own stage rows), everyone goes there together.

## Two-player test

1. Host: MULTIPLAYER, host, and send the code to your friend. Friend: MULTIPLAYER, join, type the code.
2. Start chapter 1. Can you see each other walk, crouch and jump?
3. Pick something up, hold it, throw it. Does the other player see all three?
4. One opens a door, the other closes it.
5. Both go near the brother. Is he in the same place for both? Let him catch one of you.
6. Each bring a toy to the basket. Does it count for both?
7. The friend quits to the menu while carrying something, then joins again with the same code.
8. Save, quit, and load it from the lobby.

If something goes wrong, keep `hns-mp.log` from both PCs. It is next to the game's exe.

## Known limits

- Tested with two copies on one Linux PC only. Not tested: Windows, 3 or 4 players, a controller in the mod's menus.
- Chapters 3 to 5 load but their goals are untested. Chapter 5 has no basket, and its ending is not specially shared.
- Characters: the Neighbor shows as himself to others, but your own first-person body only changes for the girl and the Nickys (the Neighbor's skeleton does not fit the player's animations).
- Cutscenes play in each player's own game and may not start at the same moment.
- Two players grabbing one item at the same instant: the lower player number keeps it.
- Works only with the game build it was made for. After a game update the mod turns itself off.

## Multiplayer saves

- The host picks LOAD SAVE in the lobby to continue a save, or SELECT STAGE to start fresh.
- SAVE in the pause menu saves everybody, whoever presses it. The game's automatic saves do too.
- The game's own save system does the work, in `Saved/SaveGames/multiplayer/` on the host's PC. Single-player saves are never touched.
- `<save>.players` holds each player's own save (items, powers, world) and exact position.
- Players are matched by a random number kept on their PC (`hns-mp-id.txt`), not by name. A new PC, or deleting that file, makes you a new player.
- Someone who is not in the save starts the stage from the beginning.
- During a session the game's own LOAD row is hidden; the host loads for everyone through MULTIPLAYER > LOAD SAVE, which works mid-game too. Joiners also lose NEW GAME and RESTART ACT, since only the host picks the stage.

## Build it yourself

You need Podman. `./build.sh` makes the DLL and the Linux installer in `dist/`.

- `net/`: lobbies and peer to peer connections, through [iroh](https://github.com/n0-computer/iroh).
- `mod/`: the DLL. The game loads it as `XAPOFX1_5.dll`.
- `tools/install.sh`: the Linux installer. `tools/test-install.sh` checks it.
- `tools/hidden.sh`, `tools/duo.sh`, `tools/dev.sh`: run test copies of the game and send them developer commands.
- `tools/pdbsyms.py`: finds engine addresses in the game's PDB. The mod turns itself off on any other game build.

## Licence

MIT, see [LICENSE](LICENSE). The libraries inside the DLL have their own licences, listed in `THIRD-PARTY-LICENSES.txt` with each release.
