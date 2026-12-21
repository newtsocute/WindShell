# WindShell Control Engine

This Rust library runs inside Windbar on the existing power worker. It needs a Windows Runtime MTA thread. It installs no service or driver.

## Current support

| Detection | Controls | How they work |
| --- | --- | --- |
| Windows reports a LampArray | Dynamic Lighting settings | Windbar opens the Windows settings page |
| MECHREVO system manufacturer and Control Center 3 package | Keyboard backlight, performance page, Office, Balanced and Turbo | The adapter opens the OEM app and uses its English UI |
| No matching adapter | Windows controls only | No vendor commands are dispatched |

The MECHREVO capabilities describe shortcuts offered by the adapter. Detection does not verify each firmware feature. The adapter checks package identity and foreground ownership before interacting with the utility. Presets can change power limits as well as fan behavior. A successful command means navigation or input was sent. It does not confirm the resulting hardware state.

## Adding an adapter

1. Coordinate hardware coverage in [issue #15](https://github.com/newtsocute/WindShell/issues/15). Check the controller family and driver interface on a real device.
2. Keep vendor identifiers, device checks and command mappings in one module under `src/`. Register the adapter in `lib.rs`. Detection must be read-only and fail closed.
3. Return only supported capabilities. Keep Windows Dynamic Lighting independent. Recheck availability before executing any command. For direct controls, verify the resulting state and document recovery.
4. Keep translated labels and layout in Windbar. Map vendor names to typed profiles inside the adapter.
5. Test missing drivers, unsupported commands and failure paths without hardware. Mark tests that touch a live machine as ignored and document their effects.

Run `cargo test --locked -p windshell-control-engine` for the library or `cargo test --locked` for the workspace. On a laptop with WMI brightness support, `cargo test --locked -p windbar live_power -- --ignored --nocapture` prints detected capabilities without changing settings.
