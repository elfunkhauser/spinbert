# Desktop appearance

Open **Settings**, then choose **Color theme** under **Appearance**. All themes share the same layout and controls.

| Theme (id) | Surface direction | Accent reference |
| --- | --- | --- |
| Bert Night (`performance`) | Dark navy | Coral `#FF7A59` |
| Carbon (`race`) | Dark carbon | Sun yellow `#FFC93C` |
| Bert Day (`studio`) | Light cream | Navy `#1D2B53` with sun-yellow labels |
| Sunny (`sunny`) | Light sun yellow | Deep coral `#C93F22` |
| Sunrise (`sunrise`) | Dark navy | Sun yellow `#FFC93C` |
| Ember (`ember`) | Dark carbon | Coral `#FF7A59` |
| Gumwall (`gumwall`) | Light tan | Carbon `#2A2F3A` with sun-yellow labels |
| Coral (`coral`) | Light blush | Deep coral `#C93F22` |

The selected theme applies immediately through semantic CSS tokens. The appearance hook stores the theme ID under `appearance-theme` in the native webview's local storage. Bert Night is the default when the ID is missing, unknown, or unavailable. If saving fails, the selected theme stays active in the current window and the app reports the failure.

## Verification on 2026-10-09

Thirteen binding, appearance, and presentation tests pass. The appearance tests cover all supported stored IDs, absent/obsolete values, and unavailable storage. Contrast checks read the production CSS palettes and require at least 4.5:1 for checked text combinations and 3:1 for checked control/focus combinations. They cover text, muted text, accent/button labels, gradient endpoints, warning/error text, and control borders. Disabled controls are outside these contrast checks. Existing status labels remain explicit text, not color-only indicators.

TypeScript/Vite, the debug macOS bundle, and the core-isolation check pass. No Rust or IPC behavior changed.

In an isolated native simulator run, the existing synthetic trainer connected and produced power, then exercised its scripted disconnect. The same recording continued across the Performance, Studio, and Race selections without a theme-induced reset. The native palette and visible keyboard focus were inspected in each theme. Race pause/resume and final save worked. After a full process restart, Race remained selected with its palette applied. Performance was restored after testing. The owner's activity database was not modified.

These checks do not establish physical BLE, real display-off/suspend acceptance, or a complete assistive-technology audit. Those remain separate gates. The restart used local storage without an application server; system networking was not disabled during the test.
