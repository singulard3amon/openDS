# openDS roadmap

The goal is that openDS **acts and looks like the original Dark Souls: Prepare to Die
Edition**, and runs from its files on macOS, Windows, Linux and Linux handhelds.
[docs/STATUS.md](docs/STATUS.md) lists what already works.

The plan for each step:

- Measure the original first: its data, recordings and screenshots, and the community wikis.
- Then change openDS to match.
- Then add a test that loads the real game data and checks the result.

Items are roughly in priority order within each section.

## Next: 0.1.0-alpha.2

### Platforms

- [ ] Re-verify the **Windows** build: the full game, audio, movies and saves.
- [ ] First **Linux desktop** run (x86_64), checking the OpenGL ES 2.0 path and shadows.
- [ ] Prebuilt binaries for each platform, so players don't need Rust.

### Combat feel

- [ ] **Knockdowns and blow-aways.** Big hits throw the hero down or send him flying in DS1.
  The clips and timing are in, but which attacks use them still needs checking against
  recordings.
- [ ] Jump and backstep timing, and the camera's feel on slopes and stairs.
- [ ] Weapons bouncing off walls, as in DS1.
- [ ] Tail cuts that test the tail's own hitboxes.

### Bosses

- [ ] Check each boss's behaviour against the original, one at a time: attacks, phases,
  arenas, music and rewards.

## Then: toward beta

### Graphics

- [ ] **FFX particle effects**, played from the game's own effect files. They replace today's
  stand-ins for fire, summon signs, item glows, spells and hits.
- [ ] Finish the lighting: point lights and torches, shadow tuning, light scattering and water
  reflections (both on by default once they match DS1).
- [ ] Distant scenery from neighbouring maps.
- [ ] Human NPCs' faces and hair, and the phantoms' glowing outline.

### Game systems

- [ ] NPC questlines to their ends: Solaire, Siegmeyer, Laurentius, Logan, Lautrec and the
  others.
- [ ] Andre's reinforce and ascend screens, and Frampt.
- [ ] Attune Magic and Kindle screens as DS1's.
- [ ] Base defences checked for every class.
- [ ] The remaining event-script instructions (map effects that follow objects, plates
  pressed by hits, the rock giant's rolling boulders).
- [ ] The cutscenes after the Asylum, and 5.1 cutscene sound.

### Handhelds (R36S / ArkOS)

- [ ] **Memory:** fit in 1 GB of RAM by streaming textures, using smaller caches and loading
  maps in pieces.
- [ ] First run on real hardware: KMSDRM, Mali driver quirks, the controller layout and
  thermals.
- [ ] A ready-made ArkOS package.

## Later

- [ ] Covenants, New Game+ and both endings.
- [ ] Hair and cloth physics.
- [ ] Key remapping and a settings menu.
- [ ] Importing the original game's saves (`DRAKS0005.sl2`).
- [ ] Other languages (the game's own text and fonts are already read for English).

## Not planned

- **Online play** (co-op, invasions, other players' messages): openDS is offline only.
- **Dark Souls Remastered**, Dark Souls II or III. Their file formats differ.
- **Shipping any game files.** openDS will always need the player's own copy.
