# Changelog

This project follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [0.1.5] - 2026-12-12

### Changed

- macOS builds are now universal and run natively on Intel and Apple silicon.

## [0.1.4] - 2026-12-12

### Changed

- Published in-app updates with a new signing key. Versions 0.1.0–0.1.3 must install 0.1.4 manually once.
- Added standalone styling to the Strava confirmation pages.

## [0.1.3] - 2026-12-05

### Changed

- Marked FIT exports and Strava uploads as “Recorded with Spinbert”.
- Added the official “Connect with Strava” button and styled the local connection confirmation page.
- Made Strava available in builds configured with a service URL and documented self-hosting.
- Bundled complete third-party license notices, including Android.

### Added

- Documented network requests and added a code of conduct, pull request template and changelog for contributors.

## [0.1.2] - 2026-12-05

### Changed

- Matched the desktop Strava sign-in confirmation page to the service pages.
- Scoped Android local network permission requests to phone remote pairing and reconnection.

### Security

- Expired phone remote pairing codes, protected reconnections and limited handshake attempts.
- Added size limits before loading untrusted backups.

## [0.1.1] - 2026-12-03

### Changed

- Added a drag-to-Applications arrow to the macOS DMG and rendered its background at Retina resolution.

## [0.1.0] - 2026-12-03

### Added

- Published the first macOS and Windows installers on GitHub Releases. This release includes smart trainer control, structured workouts, local ride history, FIT export, optional Strava upload and phone remote control.

[Unreleased]: https://github.com/elfunkhauser/spinbert/compare/v0.1.5...HEAD
[0.1.5]: https://github.com/elfunkhauser/spinbert/releases/tag/v0.1.5
[0.1.4]: https://github.com/elfunkhauser/spinbert/releases/tag/v0.1.4
[0.1.3]: https://github.com/elfunkhauser/spinbert/releases/tag/v0.1.3
[0.1.2]: https://github.com/elfunkhauser/spinbert/releases/tag/v0.1.2
[0.1.1]: https://github.com/elfunkhauser/spinbert/releases/tag/v0.1.1
[0.1.0]: https://github.com/elfunkhauser/spinbert/releases/tag/v0.1.0
