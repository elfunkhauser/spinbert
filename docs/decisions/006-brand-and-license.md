# ADR-006: Brand isolation and license direction

Status: **Accepted: brand isolation and MIT license**. Date: 2026-10-06.

## Context

Spinbert is a renameable product brand; core should be reusable independently. After reviewing the permissive options, the owner accepted the recommendation to use MIT.

## Decision

Repository/display/assets/distribution may use Spinbert. Technical crates/packages/types use generic domain names. Centralize display/branding configuration when created; stable distributed bundle IDs are managed separately.

## License decision

Use `MIT` for project-owned code and documentation, with the grant in [LICENSE](../../LICENSE) and contribution terms in [CONTRIBUTING.md](../../CONTRIBUTING.md). Keep dependency/specification/vendor material under its actual terms. Official Garmin partner-API eligibility/approval is a separate route-specific gate; MIT does not grant it or settle account/service terms for other routes.

## Consequences

Renaming the product should not change domain APIs. Brand clearance remains a launch gate. Permissive project licensing does not clear FIT SDK/profile material, ANT+ keys, branded metrics, or external API uses.

## Product rename — 2026-10-07

The owner renamed the product and private repository to **Spinbert** (`elfunkhauser/spinbert`). Update display names and repository references; retain generic technical names. Keep the existing bundle identifier `io.github.elfunkhauser.yeetletics` stable to preserve application identity, local data paths and OS permissions. The local checkout directory is independent of the product name. The rename preserved issue and milestone numbers and history in the pre-release repository.
