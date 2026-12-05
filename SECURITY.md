# Security policy

Spinbert is under active development. Security fixes go into the latest commit on `main` and the next build in [GitHub Releases](https://github.com/elfunkhauser/spinbert/releases). Older builds are not patched.

## Report a vulnerability

Please do not open a public issue for security problems. Report them privately through GitHub: **Security → Report a vulnerability** in this repository.

Include the affected version or commit, your platform, steps to reproduce and the impact you expect. Do not include personal training records, OAuth tokens or device identifiers.

You should get a first reply within seven days. Please give us reasonable time to fix the problem before you disclose it.

## Scope

In scope: the desktop and mobile app, the Rust core, the Strava integration service in `services/strava/`, the Vercel configuration in `site/` that forwards Strava OAuth callbacks and webhooks to the service, and the release scripts.

Out of scope: vulnerabilities in trainers, sensors, controllers or third-party services such as Strava. Report those to their vendors.

See [privacy and security](docs/privacy-security.md) for how Spinbert handles local data and credentials.
