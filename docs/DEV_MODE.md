# openDS dev mode: testing tools

Everything here is for testing. None of it exists in the original game.

## Run

Build openDS as the [README](../README.md#build-and-run) describes, then add the options below
to the usual command. `<DATA>` is the game's folder that holds `dvdbnd0.bhd5`.

macOS / Linux:
```sh
./target/release/opends-play "<DATA>" <options>
```
Windows (PowerShell):
```powershell
.\target\release\opends-play.exe "<DATA>" <options>
```

## Teleport: start anywhere

| Option | What it does |
|---|---|
| `--at list` | Prints every named place and exits. |
| `--at taurus-demon` | Starts in front of that boss's fog wall, facing it. |
| `--at m10_01_00_00:12.5:40.0:130.2:90` | Starts on map `m10_01_00_00` at x:y:z, facing 90° (yaw optional). |
| `--slot 2` (with `--at`) | Uses save slot 2's character (level, gear, items) instead of a new one. |
| `--class 9` | New character of that class: 0 Warrior, 1 Knight, 2 Wanderer, 3 Thief, 4 Bandit, 5 Hunter, 6 Sorcerer, 7 Pyromancer, 8 Cleric, 9 Deprived. |

A `--at` session **never saves**, so your real slots stay as they were.

A real new game starts as DS1's does: the class's armour, the Straight Sword Hilt, no Estus Flask
until Oscar, the class's weapons on a corpse past the Asylum Demon. Testing starts (`--at`, or
`--map` anywhere but the Asylum) give the class's full kit and a full flask instead.

Places (`--at list` has the full list):

| Area | Places |
|---|---|
| Asylum | `asylum-demon`, `asylum-demon-balcony`, `stray-demon` |
| Burg / Parish | `taurus-demon`, `bell-gargoyles`, `capra-demon` |
| Depths and below | `gaping-dragon`, `quelaag`, `demon-firesage`, `centipede-demon` |
| Darkroot | `moonlight-butterfly`, `sif` |
| Anor Londo | `iron-golem`, `ornstein-smough`, `gwyndolin` |
| Painted World | `priscilla` |
| Catacombs and Tomb | `pinwheel`, `nito` |
| Duke's Archives | `seath` |
| Kiln | `gwyn` |
| DLC | `sanctuary-guardian`, `artorias`, `manus` |

Some fogs appear only at the right point in the story, as in the original:
- **Asylum balcony:** only after the demon has dropped into the hall. "Traverse the white light" works anyway.
- **Stray Demon, Seath:** only later in the story.
- **Sif:** a closed door stands in front of the fog.

## Controls: DS1 PTDE's default PC layout

From the Fextralife "PC Controls" page (https://darksouls.wiki.fextralife.com/PC+Controls). The mouse
extras are ours: PTDE's own mouse support was poor.

| Key | In the game | In menus |
|---|---|---|
| W / A / S / D | Move | Select |
| I / J / K / L (or the arrows) | Camera up / left / down / right | (arrows) Select |
| Mouse | Camera | |
| Left Ctrl (hold) | Walk | |
| Space | Tap: roll (backstep with no direction); hold: dash; tap while dashing: jump | Back |
| H, left click | Attack (R1). With W pressed at the same moment: kick; while dashing: running attack; right after a roll: rolling attack; falling: plunging attack. With a catalyst, talisman or flame in the right hand: cast the attuned spell | |
| U | Heavy attack (R2). With W pressed at the same moment: jumping attack | |
| Left Shift, right click | Guard (L1). With a catalyst, talisman or flame in the left hand: cast the attuned spell | |
| Tab | Parry (L2) | |
| Q | Action: talk, open, pick up, light / rest at a bonfire, ladders | Confirm |
| Enter | Action (as Q) | Confirm |
| E | Use the item (Estus) | Toggle Display / Unequip (as Delete) |
| O, middle click | Lock-on on / off | |
| R / F / C / V | Spell / item / left weapon / right weapon (the quick-slot cross; 1 / 4 / 2 / 3 too) | |
| Left Alt (or T, Insert) | Two-hand the right weapon / back to one hand (Y); the shield goes on the back | Toggle Status (as Insert) |
| End, Esc | Start menu | Esc: Back |
| G | Gestures | |
| Backspace | | Back |
| Page Down / Page Up (or Z / X) | | Previous / next page (LB / RB) |
| Insert (or T) | | Toggle Status (Y) |
| Delete | | Toggle Display, Unequip (X) |
| A / D, ← / → (Level Up) | | Add / take back a point in the selected attribute (souls permitting); then Q / Enter asks "Confirm reinforcement" (OK / CANCEL), Backspace drops the points |

On a Mac keyboard: there is no Insert key, so use T or Left Alt. Page Up / Page Down are fn+↑ / fn+↓ (or Z / X), End
is fn+→ (or Esc), and Delete is fn+⌫ (or E).

Esc no longer quits. Quit from Start menu > System > Quit Game, or close the window.

## Keys while playing

| Key | What it does |
|---|---|
| **F1** | God mode on/off. No HP loss, stamina always full, "God mode (F1)" top right. Falling into the abyss still kills. |
| **F2** | Hollow / human form (the humanity counter and the hero's look change). A note top right says which. |
| **F3** | +10 humanity and +10,000 souls (for level-ups, Reverse Hollowing, shops). A note top right shows the new totals. |
| **F4** | Every item in the inventory (DLC ones too). Only what you lack is added, so pressing it again adds nothing. Equip them from the equipment screen (Start menu > Equipment). In a normal session they go into that save. It gives: <ul><li>one of each weapon, shield, catalyst, talisman and bow, and 99 of each arrow and bolt;</li><li>one of each armour piece and ring;</li><li>every consumable (Firebombs, Throwing Knives, moss, resins, soul items, Humanity and so on) and every upgrade material, at a full stack;</li><li>one of each spell.</li></ul>Key items (keys, embers, the Peculiar Doll) are left out, because scripts check them. |
| **F6** | Max level: every attribute at 99, the soul level raised with them (710 for a Warrior, 713 for a Sorcerer), full HP and stamina. No souls are spent. A note top right shows the level. |
| **F5** | Fast travel: the list of every bonfire in the game (43, named by their place, as the area banners). Up/Down choose, the action key goes, Esc closes. You arrive beside the bonfire, facing it, and it becomes the place you come back to after a death (it is not lit). Another map loads as when walking into it. |
| **F11** or **Alt+Enter** | Fullscreen on/off. |
| Insert / pad Y (in menus) | Toggle Status: attributes, then HP / attack / defence, then resistances. |
| Page Down / Page Up, pad LB / RB (in menus) | Previous / next page: inventory, equipment, status, system. |

Key guides at the bottom of the menus show the gamepad's buttons after you touch the pad, and the keyboard's keys after you press a key.

## Try every weapon on a boss

```sh
./target/release/opends-play "<DATA>" --at taurus-demon --giveall --god
```
- Open the equipment screen (Start menu > Equipment), pick the right hand and choose any weapon.
- Each weapon fights with its own moveset.
- Known gaps:
  - bows don't shoot yet;
  - catalysts, talismans and the pyromancy flame cast the attuned spell (R1 in the right
    hand, L1 in the left); with no cast left, or without the INT/Faith it needs, R1 swings
    instead and L1 does nothing.
- `--at list` names every boss.
- Without `--at`, F4 does the same in any session, but the items then go into that save.

## Window and speed

| Option | What it does |
|---|---|
| `--god` | Start with god mode on. |
| `--giveall` | Start with every item in the inventory (as F4). |
| `--fullscreen` | Start fullscreen. The window can also be resized by dragging. |
| `--size 1600 900` | Window size. |
| `--low` | Lighter settings for weak machines: textures boxed down to 256 px in 16 bits, no normal or specular maps (about 2.1 GB instead of 3.7 GB at a map border). Standard (the default) shows the game's own textures. |
| `--tex N` / `--chr-tex N` | Largest map / character texture side, in either mode (standard 2048, low 256). |
| `--no-title` | Skip the title screen and load save slot 1 (or `--slot N`). |
| `--new-game` | Start a new character (the old slot is kept as `.bak`). |
| `--all-groups` | Draw every map piece, ignoring DS1's draw groups (to compare: the far-view stand-ins show up). |

## Movies (title, opening, credits)

DS1 plays three movies: the logo forming before the title page (`frpg_title`), the Age of
Fire after you make your character (`frpg_opening`, with its subtitles), and the credits after
either ending (`frpg_goodending`). Its files (`movWW/*.wmv`) use Windows-only codecs, so they are
converted **once** into Motion-JPEG frames and MP3 sound, which openDS decodes itself the same
way on macOS, Windows, Linux and ArkOS. ffmpeg is needed for the conversion only, not to play.

| Where | Command |
|---|---|
| macOS / Linux | `tools/convert_movies.sh "<game folder>"` |
| Windows | `tools\convert_movies.bat "<game folder>"` (ffmpeg.exe on PATH) |
| R36S (ArkOS) | Convert on a computer, then copy `movWW/opends/` into the handheld's `openDS/DATA/movWW/`. It only needs the `*.sd.mjpeg` and `*.mp3` files (about 155 MB instead of 580). |

The files land in `<game folder>/movWW/opends/`. Without them the game simply skips the
movies (`OPENDS_LOG=1` says so). Any key, or pad A / B / Start, skips a movie.

| Option | What it does |
|---|---|
| `--movie opening` | Play one movie (`title`, `opening`, `ending`) and quit. `--movie opening@64` starts at 64 s (silent); with `--screenshot out.png` it saves that frame with its subtitle. |
| `--no-movies` | Leave the movies out. |

`--low` plays the 640x360 frames, the standard mode the 1280x720 ones (the originals' size).

## Logs

Start with `OPENDS_LOG=1` (PowerShell: `$env:OPENDS_LOG="1"`) to print what the game does: events, hits, ladders, fog gates, saves.

## Screenshots without playing (the test harness)

```sh
./target/release/opends-play "<game>" --at capra-demon --size 1280 720 \
  --screenshot out.png --shot-time 2 --shot-input "peace"
```
`--map <map> --focus <n>` (no `--at`) looks at that map's NPC number n from 3.5 m, with no hero (`OPENDS_LOG=1` prints "npc #n name ..." for the first 8 NPCs and every human one; the rest follow in order of distance from the map's start point, `nearest_spawns`). It runs no map scripts and no time passes: NPCs the scripts keep hidden at this point are drawn as well, in the first frame of their start pose (the Parish's Oswald, Rhea and their companions before their flags). `--shot-input` words are ignored with `--focus` (they need the hero), so `npcclip=` does nothing there. Check one in play with `--at` and the flag (`flag=11010700` for Oswald) before calling it a bug.

`--shot-input` takes comma-separated words:

| Word | What it does |
|---|---|
| `peace` | Enemies stand still. |
| `twohand` | Press Y at 1 s: two-hand the weapon. |
| `quick=292,estus` | 10 of a goods item in the first usable-item slot, chosen; `estus` presses the item button in the last second: here a Firebomb is thrown (290 Throwing Knife, 330 Homeward Bone, 117 Darksign). |
| `ammo=0:2000000` | 30 of an arrow or bolt in ammo slot k (0, 1 arrows; 2, 3 bolts): `wear=0:1200000,ammo=0:2000000,twohand,attack` shoots the Short Bow. |
| `human` | Human form, 12 humanity. |
| `face=180`, `cam=0` | Turn the hero / the camera (degrees). |
| `climb`, `climbdown` | Climb the nearest ladder up / down. |
| `fight=<chr>`, `weak` | Fight an enemy; enemies at 1 HP. |
| `fight=<chr>,solo,slay` | Kill it at once to film its death (`fight=c2410_0010` is a Silver Knight on Anor Londo's ground floor). |
| `readmsg`, `readmsg2` | Press the action button once the hero stands (a floor message underfoot is read); `readmsg2` presses again 1 s later, which closes it. |
| `shop`, `shop=<row>,souls=<n>,shopsel=<i>` | Open a merchant's list (default the Burg's Undead Merchant, 1100; Andre is 1400). `shopask` asks "Purchase for N souls?" (on CANCEL, as DS1), `shopok` with OK lit, `shopqty=<n>` for n. |
| `respawned` | With `--at`: arrive as a respawn in another map does (the place shows no name). |
| `OPENDS_SOUND_TRACE=1` | With a harness shot: every animation sound (TAE) and the bank that plays it, or MISSING. While playing (or in a bench): each sound as it plays, with its gain and distance. |
| `OPENDS_BENCH_AUDIO=1` | Keep the sound on in a `--bench` run (music and ambience; `OPENDS_LOG=1` logs each ambience loop as it starts). |
| `OPENDS_BENCH_MOVE=x,y` | A `--bench` run holds the move stick there (`0,1` runs forward, `0,0.4` walks). |
| `OPENDS_BENCH_PRESS=2.0,5.5` | A `--bench` run presses interact (talk, open) at those seconds: `--at m18_01_00_00:-5.25:202.2:20.55:20` stands before Oscar; with `OPENDS_SOUND_TRACE=1` each line's voice is printed. |
| `OPENDS_BENCH_DIE=4` | A `--bench` run kills the hero at that second (meant for a `--slot` save with its `home` in another map, to test the respawn trip). Unverified: bench runs can hang when the window isn't on screen. `--bench N` counts frames, not seconds. The harness word `respawned` checks the arrival side instead. |
| `OPENDS_PL_GAIN=0` / `OPENDS_TONE=1` | Point lights off (or scaled) to compare; DrawParam tone correction on (off by default). |
| `OPENDS_DIR3=1` | Objects without a lightmap lit by LightBank's three directional lights (before DS1's HemEnv env cube; the Asylum bonfire's white disc comes back), to compare. |
| `OPENDS_NO_ENVDIF=1` | With `OPENDS_OLD_LIGHT`: lightmaps untinted (before LightBank's envDif colour, Anor Londo's gold), to compare. |
| `OPENDS_OLD_LIGHT=1` | The look before DS1's own lightmap formula and eye adaptation (lightmap x 1.3 x envDif colour + 0.35 of the lights, exposure 1; `--lightmap-scale` applies only here), to compare. By default a lightmapped surface is lit as DS1's `FRPG_Phn_*Lit*_HemEnv` shaders do (lightmap x env cube x envDif colour x colA/100 + hemisphere), and the frame is scaled by DS1's eye adaptation (ToneMapBank, measured 10 times a second; screenshots settle it first and log `exposure`). |
| `OPENDS_NO_VSYNC=1` | Frame rate uncapped, for `--bench` (otherwise it stops at the display's 60). |
| `OPENDS_NO_SHADOWS=1` | No shadows in normal mode (they are always off in `--low`), to compare or to save the shadow pass (about 1 ms a frame on an M-series Mac, plus 16 depth tests per receiving pixel). Off renders pixel-identical to the build before shadows. On Linux (GLES 2) shadows are off unless `OPENDS_SHADOWS=1` (untested there). |
| `OPENDS_SCATTER=1` | DS1's light scattering (the haze that turns Darkroot teal and lights far scenery), normal mode. Off by default until it matches DS1 in more than Darkroot; `OPENDS_SCATTER_K=100`, `OPENDS_SCATTER_RHO=1`, `OPENDS_SCATTER_E=5` override the fit. Try `OPENDS_SCATTER=1 OPENDS_REFLECT=1 OPENDS_TONE=1` at Darkroot's lake. |
| `OPENDS_REFLECT=1` | Water mirrors the scene as DS1's does (normal mode). Off by default until DS1's light scattering is drawn: without its haze the mirrored Darkroot lake is much darker than DS1's. |
| `OPENDS_NO_DISP_MASK=1` | Draw every `#nn#` mesh of every character, ignoring display masks (to compare). |
| `cutscene=180101@12.5` | The frame of a cutscene at 12.5 s, with its subtitle (`--map m18_01_00_00`; 180125 the crow, 100225 Firelink's landing with `--map m10_02_00_00`). In play, scenes start from the map scripts; Start / Esc / Enter / Q skips one. |
| `items`, `equip`, `startmenu=1`, `itemview` | Open menus (`equip`: the chest's item list). |
| `items=<n>,itemmenu=<k>`, `itemdrop=<n>`, `itemreset` | The inventory on row n with DS1's item menu open (entry k lit: 0 Use Item, 1 Drop, 2 Change Order, 3 Reset Order), its drop box at n, or its "Reset item order?". |
| `bonfirerest,attune`, `attune=3` | The bonfire's Attune Magic (C05) at `--shot-time 12`; `attune=<n>` presses A on the first n spells carried (attuned ones come out). With `giveall`, every spell. |
| `startmenu=2,startstatus`, `bonfirerest,levelup` | DS1's Status screen (R02); the Level Up screen (C01) with two pending Vitality points (`--shot-time 12`; `levelupask`: ACCEPT's question; `levelupleave`: backing out with points pending). |
| `human,summon` / `human,summonask` | Touch the first NPC summon sign the scripts place and answer OK (Solaire rises about 3 s later), or just show "Summon this phantom?" (try `--at bell-gargoyles` with `pos=17.6:47.9:70.2,face=20`). |
| `perishat=20` | The hero drops dead at 20 s of the run (a death after a summon, say); `OPENDS_LOG=1` ends the run with every human NPC's state (enabled, phantom, hostile, HP, place). |
| `resummonat=28` | Human again at 28 s, and `summon` may fire once more: the next attempt after a `perishat` death. |
| `showflags=11015101:11015102` | `OPENDS_LOG=1` ends the run with those event flags. |
| `giveall` | Every item in the inventory (as F4); with `wear=0:9012000` one in hand (the Abyss Greatsword), and `attack` to swing it. |
| `maxlevel` | Every attribute at 99 (as F6). |
| `stain` | A bloodstain of 1000 souls 2 m in front of the hero (to see its green glow). |
| `npchp=1010800:0.55@20`, `shownpc=1010801` | Set an enemy's HP to 55% at 20 s (move a fight along: the second Bell Gargoyle comes at 60%); `OPENDS_LOG=1` ends the run with that NPC's state, AI state and clip. |
| `cuttail=8` | Every tail part (Bell Gargoyle, drake) is cut at 8 s: the boss reels, the tail drops, the item is given. |
| `dest=11010984` | Fast travel to the bonfire with that flag (as F5), at the start; `destlist` shows F5's list. |
| `equipslots`, `equipweapon`, `equipview=1` | The equipment grid; the right hand's item list; the list's figures (`=2` description). |
| `equipcell=1:2` | The item list of the grid's cell at row 1, column 2 (the first arrow slot). |
| `status=1`, `status=2` | The status column's second / third page (Toggle Status). |
| `pad` | Key guides with the gamepad's button icons (otherwise the keyboard's keys). |
| `give=<item>`, `warp=<region>`, `pos=x:y:z` | Give an item, warp, place the hero. |
| `flag=<id>` | Set an event flag first (`flag=11810000`: the Asylum is done, so bonfires offer Level Up). |
| `npcclip=c2300_0000:3009@1` | That NPC (by MSB name) plays its clip a00_3009 at 1 s: an attack to look at (the Titanite Demon's lightning bolt; stand at `m10_01_00_00:89:-2.6:73:200`). |
| `clip=<name>` | Play one of the hero's clips as soon as he stands (`clip=a00_7800`: seated at a bonfire). With `face=0,cam=90` he is seen from the side: how the fall clips were told from the ladder's. |
| `look,press=<s>` | No automatic presses; press interact at second `s` (repeatable): `bonfire,look,press=0.5,press=1.0` lights, then rests. |
| `swing=<s>` | A light attack at second `s` (repeatable). `--at m10_01_00_00:6.7:38.2:112.6:-90` with `cam=60,swing=0.6` breaks the Burg barrel, and its corpse falls out. |

Record what a walk sounds like, to a file and not the speakers (SDL's disk driver writes the
mix as raw 16-bit stereo at 44.1 kHz):

```sh
SDL_AUDIODRIVER=disk SDL_DISKAUDIOFILE=/tmp/walk.raw OPENDS_BENCH_AUDIO=1 OPENDS_BENCH_MOVE=0,0.4 \
  ./target/release/opends-play "<DATA>" --at m18_01_00_00:2:212:-90:0 --bench 720 --size 640 360
```

(The Asylum courtyard, walking north: the comparison with a recording of the original that
set the characters' sound level, `CHARACTER_SOUND_GAIN` in `play.rs`.)

Saves live in `~/.opends/slot1.txt` … `slot4.txt` (plain text).
