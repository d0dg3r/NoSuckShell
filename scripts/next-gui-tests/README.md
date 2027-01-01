# NoSuckShell Next GUI tests

The tests in `apps/next/tests` click, type, and read the window. Run directly with `cargo test`, they use
your desktop and can lose the keyboard focus to another window. These scripts run them out of sight instead.

```bash
scripts/next-gui-tests/run.sh                        # all tests
scripts/next-gui-tests/run.sh session                # one test file
scripts/next-gui-tests/run.sh session typing         # tests whose name matches
JOBS=4 scripts/next-gui-tests/run.sh                 # fewer at a time
```

Each test gets its own headless sway, D-Bus, and accessibility bus. The tests call `hyprctl`, `ydotool`,
and `evdev`. The stand-ins in `bin/` and `python/` answer those calls inside that desktop only.

The scripts need Linux with sway, dbus, grim, wtype, wl-clipboard, tesseract, ImageMagick, at-spi2, and
Python GObject. Logs are in `target/next-gui-tests`.

Each test has its own temporary directory, which is removed at the end. When a test fails, its
pictures are kept next to its log in `target/next-gui-tests/<test>.shots`.

`input_method.py` is a minimal input method. It composes one text and then enters another.
