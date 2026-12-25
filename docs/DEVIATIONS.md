# Deviations from the spec

Where the build intentionally differs from `docs/superpowers/specs/cyberpsych-spec.md`, and why.

## Second version: a task manager first

After using the first version, the owner asked for the real Windows host, one short command, a list that reads like Task Manager, and a much bolder city. That replaced these parts of the spec:

- **The Windows host is read from WSL through Windows PowerShell.** Smart App Control blocks a native build on the owner's machine and has no exceptions. `--guest` shows the Linux guest as before.
- **A list instead of Optic Scan.** Target slots, the reticle, the inspector drawer and the fuzzy finder are gone. There is one list with grouping, sorting, search and a detail panel, and everything can be clicked.
- **Plain words** instead of `FLATLINE`, `BREACH` and `NEURAL OVERLOAD`.
- **CPU per app is a share of the machine,** as in Task Manager, not of one core.
- **Tower height means something.** It was random. Now it follows the sorted column, on a curve, because most apps use a percent or two; the exact value is on the sign.
- **A whole app can be ended with one question.** Its processes are ended one after the other, oldest first, each with all checks of its own. After 15 seconds the rest is left alone.
- **Critical Windows processes are recognized by owner and name from WSL,** because PowerShell cannot ask Windows for the "critical" flag. The native Windows build still asks.
- **Swap no longer tints windows,** the breach wording and the suggested suspect are gone, and the moon shows the temperature instead of the whole sky.

Sections below that mention Optic Scan, `Shift+K` or signs per screen width describe the first version.

## Safety

- **Program name is part of the check.** The spec binds a confirmation to PID, creation time and owner. On Linux `exec` swaps the program while keeping all three, so the prompt could name one program and end another. The live name must match too.
- **One live request at a time.** A request is watched for up to 10 seconds. With a queue, a second confirmed kill could fire late, even after switching to the demo. It is refused instead.
- **Extra outcome `StillRunning`.** The spec had no result for a process that ignores `SIGTERM`. It is reported, and never retried.
- **Longer protected list.** Terminal hosts and shell processes (Windows Terminal, conhost, explorer, common Linux terminals) were added. On Windows a terminal is often not an ancestor of what runs in it, so ancestry alone would miss it.
- **A held key is not a second press.** Most terminals report a held key as rapid presses, so the same key within 150 ms counts as held: it moves and types, but does not confirm, request or toggle.
- **`Shift+K` needs Optic Scan open,** because the inspector shows what you are about to end.
- **At most 3 flashes per second,** the WCAG photosensitivity limit. The spec asked for "aggressive" flicker without a bound.

## Data model

- **Unavailable values are `Option`, not 0.** The baseline types used plain numbers, which would have shown warm-up and missing sensors as real zeros.
- **`top_processes` is a view of the sorted process list,** not a second copy that could disagree with it.
- **Creation stamp is a `u64`,** the platform's native value, not a `String`.
- **Identities carry their source (live or demo),** so a synthetic process can never equal a real one.
- **Outcomes travel with their request** (`FlatlineReport`), which lets a late result be matched to the right source.
- **`UserAction::FuzzyCancel` and `CancelFlatline` became one `Dismiss`,** which always closes the topmost overlay.
- **Effects use elapsed time.** `CityState.tick` became `elapsed_ms`.
- **Warm-up samples do not start the index,** otherwise it would begin from a reading without CPU.

## Structure

- **Added modules:** `platform` (the OS process adapter), `worker` (polling), `terminal` (setup and restore) and `app` (everything `main.rs` was to hold, so it can be tested without a terminal). The renderer has three extra files.
- **Own terminal guard instead of `ratatui::init`.** Its panic hook restores the screen even when a background thread panics under a running interface.
- **Demo clock counts samples.** One sample is one demo second, so there is no clock to drift, and pausing is simply not sampling.

## Display

- **Rain leans `╲`.** The spec's `╱` pointed against the direction of fall.
- **Fewer signs on narrow screens:** 5 at 80 columns, 8 from about 120.
- **`--ascii` option added** for the "legible fallback" the spec asks for.
- **Small additions:** a load bar under each sign, faint stars, and a distant skyline.

## Process and tools

- **Rust edition 2024, minimum 1.95** (required by `sysinfo` 0.40). `ratatui` 0.30.
- **Built and tested in WSL and CI, not natively on the development PC,** where Windows Smart App Control blocks locally compiled programs. It was left on.
- **The written plan was not sent for approval,** because the work was requested in one unattended run.
- **CI and a pseudo-terminal smoke test were added** so that Windows and macOS are actually exercised.
