# Contributing to openDS

Thank you for helping! Bug reports, test results on new platforms and pull requests are all
welcome.

## The one hard rule: no game files

- Never commit, attach or link game files: archives, extracted textures, models, sounds,
  movies, parameter dumps or save files.
- Short screenshots or clips of the original in an issue are fine when they show how
  something should behave.

## Reporting a bug

Please include:

1. **Platform:** the OS and CPU, the GPU, and how you built openDS (the exact `cargo build`
   command).
2. **Your game copy:** PTDE for PC, and any mods (DSfix and so on).
3. **What happened, and how to get there.** A testing start such as
   `--at taurus-demon` or `--at m10_01_00_00:x:y:z` helps a lot (see
   [docs/DEV_MODE.md](docs/DEV_MODE.md)).
4. **What the original game does instead.** A video timestamp or a screenshot of the original
   is the best reference.
5. **The log, if it's relevant.** Run with `OPENDS_LOG=1` and attach the output.

## Changing the code

- **Measure the original first.** Values come from the game's own data (param rows, event
  scripts, animation events) or from recordings of the original. Guesses are a last resort.
  Comments say where a number comes from, such as a param row, a recording's timestamp or a
  wiki page.
- **Add a test.** Most fixes come with a test in `tests/real_data.rs` or
  `tests/scenarios.rs`:
  - it loads the real map;
  - it plays the situation headlessly with the `Play` harness;
  - it checks the result.

  The test should fail without the fix.
- **Keep the build clean.** It should build with no warnings, and
  `OPENDS_GAME_DIR=/path/to/DATA cargo test --release --no-default-features` should pass.
- **Keep game logic out of the renderer.** `src/` (the library) has no OpenGL or SDL code, so
  it can be tested. Rendering, windowing and input live in `src/bin/play.rs`.
- Use plain Rust with few dependencies. Today the only ones are `sdl2`, `gl`, `png` and
  `flate2`.

About references in the code: comments sometimes cite timestamps in reference recordings of
the original (`part 1, 12:49`). Those recordings aren't part of the repository. The comment
itself says what was measured.

## Licence

By contributing, you agree that your contributions are licensed under the GNU General Public
License v3.0 or later, like the rest of openDS (see [LICENSE](LICENSE)).
