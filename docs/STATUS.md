# openDS status: what works (0.1.0-alpha.1, December 2026)

This page lists what openDS does today and where it still differs from the original game.
For what comes next, see [ROADMAP.md](../ROADMAP.md).

How to read it:

- **Done** means it works in play. Most such features also have tests against the real game
  data.
- **Partial** means it works but is approximate or incomplete.
- Everything is read from the player's own PTDE files at run time.

## Game files (data layer)

**Done.** These are readers for every format the game needs:

- **Archives:** BHD5/BDT archives (with name recovery from hashes), DCX compression, BND3
  containers.
- **Models and textures:** TPF/DDS textures, FLVER models, Havok HKX skeletons, animations
  and collision.
- **Maps:** MSB map layouts, NVM navmeshes, MTD materials, DrawParam lighting and fog banks.
- **Parameters and text:** PARAM/PARAMDEF tables (all of GameParam), FMG text, DRB menu
  layouts, CCM fonts.
- **Scripts:** EMEVD event scripts, ESD talk scripts, compiled Lua 5.0 AI scripts, TAE
  animation events.
- **Sound and cutscenes:** FMOD FEV/FSB sound banks, and "remo" cutscenes.

## World and graphics

- **Done:**
  - All maps load and connect. Walking into a neighbouring map loads it in place, and the
    lifts that serve two maps work.
  - DS1's materials: alpha test and blend, additive, water and sky.
  - Lightmaps lit the way DS1's own shaders do, with eye adaptation and per-area fog.
  - Draw groups: what's drawn depends on where you stand, as in DS1.
  - LODs, culling and texture caps for weak machines (`--low`).
- **Partial:**
  - Point lights and torches, and shadows.
  - Light scattering and water reflections. Both are off by default until they match DS1
    everywhere.
  - Distant scenery from neighbouring maps.
  - Human NPCs' faces and hair (FaceGen colours, flat skin tones).
- **Missing:**
  - DS1's FFX particle effects. Bonfire fire, summon signs, item glows and spell trails use
    stand-ins.
  - Hair and cloth physics.

## The hero

- **Done:**
  - Classes, gifts and name entry; the starting kit as in DS1 (no Estus Flask until Oscar).
  - Levelling at bonfires, hollowing on death, humanity, and reverse hollowing.
  - Equipment: weapons, shields, armour and rings, with their stats, effects and equip load.
    Fast, mid and fat rolls follow the equip load.
  - Movement on DS1's own animations and timing: walk, run, dash, roll, backstep, jump, falls
    (including fatal ones), ladders, stairs, and wading through water and swamp.
  - Attacks: light and heavy chains, kicks, jump, running, rolling and plunging attacks.
    Two-handing, guarding, parrying, backstabs and ripostes work too.
  - Bloodstains: dying drops your souls, and you can pick them up again.
- **Partial:**
  - Base defences are fitted for the Pyromancer, but not confirmed for every class.
  - Jump and backstep timing, and the camera's feel.
  - Big hits that knock the hero down or blow him away. The clips are in, but which attacks
    use them isn't fully mapped yet.

## Combat and status effects

- **Done:**
  - Damage from AtkParam, NpcParam and weapon upgrade levels with stat scaling, against
    physical, magic, fire and lightning defences.
  - Shield blocks, poise, staggers, i-frames, and pushes from hits.
  - Poison, toxic, bleed and curse build up and tick, with HUD gauges and cures.
  - Rats and mosquitoes poison, as in DS1. Lava burns (the Orange Charred Ring protects you),
    water slows you (unless you wear the Rusted Iron Ring), and the Blighttown swamp poisons.
  - Breakable objects, traps (Sen's Fortress blades and arrow traps), and tail cuts that drop
    their item.
- **Partial:**
  - Tail cuts: a hit finds the tail more loosely than DS1's tail hitboxes do.
  - Weapons don't bounce off walls yet.

## Enemies and bosses

- **Done:**
  - Enemies placed from the maps, with their stats, resistances and drops.
  - DS1's own compiled Lua AI for attacks, combos, spacing and strafing, plus senses (sight,
    hearing) and returning home.
  - Navmesh pathfinding, and death animations.
  - Bosses run from the maps' event scripts:
    - fog walls, health bars and boss music;
    - phases, such as the second Bell Gargoyle joining at 60%;
    - invincibility windows;
    - VICTORY ACHIEVED, the soul reward, and the doors that open afterwards.
- **Partial:**
  - Each boss's behaviour still has to be checked against the original, one boss at a time.

## NPCs, dialogue and shops

- **Done:**
  - Talk scripts run as in DS1, with voices, subtitles, talk menus, Yes/No dialogs and event
    flags.
  - Merchants sell from their shop lists.
  - Bonfires can be kindled, and the Fire Keeper reinforces the Estus Flask.
  - NPC summons, such as Solaire before the Bell Gargoyles. Their sign and the phantom work,
    and so does the Sunlight Medal reward.
- **Partial:**
  - NPC questlines past their first steps.
  - Andre's reinforce and ascend screens, and Frampt.
  - The summoned phantoms lack DS1's glowing outline.

## Magic and items

- **Done:**
  - Casting sorceries, miracles and pyromancies with catalysts, talismans and the flame,
    including attunement slots and casts.
  - Bows and crossbows, throwing knives, firebombs, and usable items such as the Darksign and
    the Homeward Bone.
  - Item pickups and treasure, with their glow, messages and item discovery.

## Menus and HUD

- **Done:**
  - DS1's own menu layouts (menu.drb), fonts and textures:
    - the HUD, area names and banners;
    - the title screen and character creation;
    - the start menu, inventory with its item menu, equipment, status and level up;
    - the bonfire menu, prompts, floor messages and key guides.
  - Key guides show pad or keyboard buttons, whichever was used last.
  - The HUD and menus scale to any window size, from 320x240 handhelds to large desktop
    windows, portrait included.
- **Partial:**
  - The Attune Magic and Kindle screens, and parts of the status and equipment pages.

## Sound, movies and cutscenes

- **Done:**
  - The game's FMOD sound banks are decoded by openDS (MP3 and PCM): music, area ambience,
    voices, and animation sounds.
  - Footsteps match the floor (stone, wood, grass, water, swamp, snow and others).
  - The opening, title and ending movies play on every platform, after a one-time conversion
    with ffmpeg.
  - In-engine cutscenes play with camera, actors, voices and subtitles, and can be skipped.
- **Partial:**
  - Some cutscenes after the Asylum.
  - Multichannel (5.1) sound tracks, which some cutscenes use, aren't decoded yet.

## Saves and options

- **Done:**
  - Four save slots: the character, inventory, event flags (bosses, doors, shortcuts,
    pickups) and the last bonfire.
  - Fullscreen, any window size, low and standard modes, keyboard, mouse and gamepad.
- **Missing:**
  - Importing the original game's saves.
  - Key remapping.

## Platforms

- **macOS on Apple Silicon:** the main platform. Builds without warnings, all tests pass,
  plays at 60 fps.
- **Windows x86_64:** built and played at the start of development. Not re-verified since.
- **Linux desktop and the R36S:** not tested yet.
  - The R36S's 1 GB of RAM is below what even `--low` uses today.

## Not in this version

- **Online play:** co-op, invasions, other players' messages and bloodstains. openDS is
  offline only.
- Covenants, New Game+, and the endings past the credits movie.

## Tests

About 500 automated tests:

- **Unit tests (about 310)** for the formats, rules and menus.
- **About 100 real-data tests** that read the player's game files.
- **About 90 scenario tests.** Each one loads a real map and plays a situation headlessly: a
  boss fight, a door, a shop, a summon, a fall, poison from the swamp.

The real-data tests skip themselves when no game is installed.
