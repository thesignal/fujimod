# Power off and on for every body

A session can switch its camera off and on again, the way the real body does.

1. The firmware drops its supply.
2. The session runs no instructions while the power is off.
3. A wake source brings the power back.
4. The session builds a fresh board, with fresh processors and devices, on
   the same timeline.
5. The fresh board gets the media that survive power loss.

Any host (CLI, desktop window, browser, Python) gets this from the session.
No host matches on the body or the processor generation.

## Today

- `PowerCycle` is wired up for one firmware only. `open_prepared_mode` checks
  for that firmware id.
- The supply state comes from the EXR II clock's `WakeAlarm`
  (`resources.clock(..).power_alarm()`).
- Only the firmware's own alarm wakes the camera. A camera the user switched
  off stays off.
- What survives (`durable::Spec`) is spelled out in the opener: every card,
  plus the `nand` medium.
- XP5 has no session power cycle. A frontend can end a run, read the flash
  and open a new run with the changed pages. That is a host-side workaround,
  not a model.

## Design

### Supply (devices)

`fujimod_emulator_devices::supply` holds the generation-neutral supply model,
moved out of `exr2::wake_alarm`:

- `Supply` (`On`, `Off`, `Wake`) and a `PowerSupply` trait with:
  - `supply()`
  - `next_deadline()`
  - `advance(at)`
  - `retained()`: the controller's persistent state bytes, the EXR II
    packet being one case
  - `switch(at, on)`
- The EXR II wake alarm implements `PowerSupply`. Its behavior does not
  change.
- `switch(at, true)` while the supply is `Off` moves it to `Wake`, as the
  power switch does on the real part. On a part whose switch does not wake
  it, `switch` refuses.
- Each generation's power part is a device model configured from the
  catalog:
  - It drops supply when the firmware releases the hold the part reads
    (its register or pin), not from program counters.
  - An unmodeled power-down write still refuses as unmodeled MMIO.
- The board's resources expose one named `PowerSupply`. The name and the
  part come from the body's catalog record, not from the opener.

### Durable media (catalog)

The body's catalog record lists its nonvolatile media by resource name:

- the cards,
- the EXR II NAND,
- the XP5 and XP4 flash storage,
- and any retained RAM ranges.

`durable::Spec` is built from that list. `durable::Media` learns the flash
storage medium, using the same read as the run's flash read-back.

### Session

- `PowerCycle::new(supply, media, builder)` names the supply resource, not a
  clock. The logic inputs and retained RAM stay as they are.
- `advance_power_cycle` waits for the earlier of two wakes:
  - the supply's own deadline;
  - the body's power switch turned on, which the session forwards to
    `PowerSupply::switch`.
- While the camera is off with no deadline, the session still reports
  "powered off". Turning the switch on then rebuilds the board. Nothing
  else changes.
- Host-facing state gets a `powered_off` flag, so a frontend can show a dark
  screen and an enabled power switch.

### Openers

- Every opener that builds a `Session` installs a `PowerCycle` when the
  body's catalog declares a power supply part and durable media:
  - the shared opener;
  - the XP5 opener (both the boot ROM start and the handover start);
  - the XP4 application opener;
  - X-Processor Pro.
- The firmware-id check is deleted.
- A body that declares no supply opens without a power cycle, as now.
- Each opener provides a `ColdBoot` that rebuilds the same checked board:
  - at the same tick and instruction counts;
  - with fresh processors and devices;
  - with the supply's retained state, from power-on.
- An XP5 cold boot starts from the boot ROM. A handover cache would replay
  the previous flash contents, so it must not be used for a cold boot.

### Rules

- Device models consume registers, pins, inputs and virtual time only.
- The XP5, XP4 and X-Processor Pro power parts are modeled from the register
  traffic of a real power-down:
  - the writes after the firmware's last flash program, during a power
    switch OFF;
  - the evidence goes in the part's doc comment and the PR.
- No host matches on generation. No body or firmware id appears in the code.

## Worker checklist

Work on branch `justjake/power-cycle-every-body` (FujiMod). Commit and push
after each step. Keep the draft PR description current.

1. **Supply trait.**
   - Move `Supply` into `devices::supply` and add `PowerSupply`.
   - Implement it for the EXR II wake alarm and switch the session over.
   - Every existing power-cycle test passes unchanged:
     - `emulator-session` portable and ram_option;
     - `exr2::clock`;
     - the NAND retention test.
2. **Durable media from the catalog.**
   - Add the catalog field and its schema, and fill it in for every EXR II
     body.
   - Build `durable::Spec` from it and delete the opener's literal spec.
3. **Switch wake.**
   - Add `switch` on the EXR II part, forwarded by the session from the
     body's power switch control.
   - Add a test with a synthetic board: switch off, firmware drops the hold,
     the session stays off with no instructions run, switch on, the board is
     rebuilt and the card and NAND are kept.
4. **Remove the firmware-id gate.**
   - Install the cycle for every EXR II body that declares a supply.
   - Prove it on the X70 and on one more EXR II body that reaches REC:
     power switch OFF, then ON, then REC again, with a picture taken
     before the cycle still on the card.
   - Report each run's instruction counts.
5. **XP5 power part.**
   - From an X-T5 4.32 boot ROM run with the power switch turned OFF, find
     the register writes that drop the supply after the last flash program.
   - Model that part from the catalog.
   - Make the flash storage a durable medium and add the XP5 `ColdBoot`
     from the boot ROM.
   - Prove it on the X-T5 4.32: OFF, stock saves its flash pages, ON, then
     REC again with the saved pages in place. A setting changed before the
     cycle must survive.
   - Then show every XP5 body with a REC configuration powering off and back
     on. List any body that refuses, with the refused access.
6. **X-Processor Pro and XP4.**
   - Do the same as step 5 for the X-Pro3 path.
   - Implement `PowerSupply` on the XP4 checksum power SPI controller using
     the X-S10 body's power register definitions. Retain XP4 flash storage
     and provide a `ColdBoot` in the XP4 application opener.
   - Prove XP4 on the X-T3 5.11 or X-S10, whichever reaches REC, using the
     same OFF, saved setting, ON and REC checks as step 5.
   - A body whose power-down write is not understood stays without a power
     cycle and is listed with its refusal.
7. **Hosts.**
   - Expose `powered_off`.
   - Check that the CLI, the desktop window and the browser binding switch a
     camera off and on through the power switch control alone, with no
     host code that names a generation.
8. **Keep it fast.** Unit tests use synthetic boards and stay under 10 s.
   Real-firmware runs are proof in the PR description, not tests.
9. **Coordinate with the open XP5 power-cycle PR (#1277).**
   - Its SPI port-reset fix is independent: build on it if it lands first.
   - Its flash read-back is the read `durable::Media` should use. Once it
     lands, rebase onto it rather than adding a second read.
   - Do not copy its code into this branch.
10. **Publish.**
    - Open the PR as a draft with the first push.
    - Verify steps 1–8 on the latest main and leave the PR in draft.
    - Report each body's result, and every refusal with its address.
