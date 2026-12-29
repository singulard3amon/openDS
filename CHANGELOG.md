# Changelog

## 0.1.0-alpha.1 (2026-12-29)

The first public alpha.

- **Game files:** every map loads from the player's own Dark Souls: Prepare to Die Edition
  files. openDS reads every format it needs.
- **Graphics:** DS1's materials, lightmaps, fog, sky, water, draw groups, shadows and point
  lights. A low mode is available for weak machines.
- **The hero:** classes, gifts and name entry. Levelling, hollowing and humanity, and
  equipment. DS1's animations and timing for movement, ladders, falls, attacks, guards,
  parries, backstabs and ripostes.
- **Combat:** damage, defences, poise and status effects (poison, toxic, bleed, curse). Lava,
  water and swamp work as in DS1.
- **Enemies and bosses:** enemies run DS1's own Lua AI, and bosses run from the maps' event
  scripts (fog walls, phases, tail cuts, rewards).
- **NPCs:** dialogue with voices and subtitles, shops, Estus upgrades, and NPC summons with the
  Sunlight Medal.
- **Magic and items:** sorceries, miracles, pyromancies, bows, crossbows and throwables.
- **Menus:** DS1's own layouts and fonts, from the title screen to the level-up screen.
- **Sound, movies and cutscenes:** music, ambience, voices and footsteps that match the floor.
  Movies play on every platform after a one-time conversion, and in-engine cutscenes have
  subtitles.
- **Saves and testing:** four save slots, plus dev tools (start anywhere, god mode, every item,
  max level, fast travel).
- **Tests:** about 500 automated tests, about 200 of them against the real game data.

See [docs/STATUS.md](docs/STATUS.md) for details and known gaps.
