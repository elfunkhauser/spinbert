# Licensing and distribution review

Reviewed 2026-10-06. The owner selected MIT and authorized applying it to project-owned code and documentation. This decision does not establish clearance for third-party materials or vendor API access.

## Project-owned code

Use **MIT** for the Rust core, first-party application code and project-owned documentation. The exact grant is in [LICENSE](../LICENSE); contribution terms are in [CONTRIBUTING.md](../CONTRIBUTING.md). Retain copyright/license notices when distributing project-owned material. Dependencies, assets, specifications and vendor code keep their own terms. No vendor SDK is incorporated by adding this license.

## Installer notices

Tauri bundles [THIRD-PARTY-NOTICES.txt](../licenses/THIRD-PARTY-NOTICES.txt) via the installer resource configuration. Regenerate and review it before every release, then commit it with the release source. From the repository root, run:

```sh
cargo install cargo-about --version 0.9.3 --locked --features cli
corepack pnpm --dir apps/desktop install --frozen-lockfile
node scripts/generate-notices.mjs
```

[cargo-about](../about.toml) reads the locked normal dependencies of `training-desktop` for macOS (Intel and Apple silicon), Windows x64, iOS arm64 and Android arm64. The report includes versioned source links for MPL-2.0 crates. The frontend section walks the installed production dependency graph and includes its license and notice files. Tree-shaken packages can appear in the report. A separate section covers Tailwind CSS and the runtime helpers embedded by Vite and Rolldown. The npm release of `react-remove-scroll-bar` 2.3.8 omits the MIT text, so the generator uses a checked-in copy of upstream's notice for that version.

Run `node scripts/generate-notices.mjs --check` to verify the committed file against the current dependency inputs. The Android section uses a checked-in inventory and license texts, so checking it needs neither Gradle nor network access.

### Refresh Android notices

When the Android dependency graph changes or before distributing an APK, set `JAVA_HOME` to JDK 17 and `ANDROID_HOME` to an Android SDK with platform 37 and Build Tools 37. Run `pnpm notices:android` and then `pnpm notices` from the repository root. Review and commit the [Android inventory](../licenses/android-dependencies.json), any updated license inputs, and the generated notices.

The refresh command uses Gradle to resolve the app's release runtime artifacts before minification for the universal, arm64, arm, x86, and x86_64 variants. On a fresh checkout it temporarily supplies the Gradle project links that Tauri normally generates, using the locked Cargo metadata. It needs no NDK or Rust compilation. Gradle reads Maven POM licenses, following parent POMs as needed. For the Rustls verifier AAR and the Tauri Gradle projects, the inventory records the verified upstream source. If the command reports an unknown license, verify its source and add the full text before rerunning.

The generator includes upstream notices for `alloc-stdlib` and the Microsoft WebView2 loader linked into the Windows binary. The latter comes from the SDK package whose x64 static library matches the one in `webview2-com-sys`. Review the supplemental notice inputs when either dependency changes.

## Bundled assets

| Asset | Provenance |
| --- | --- |
| App icons and in-app mark | The Bert wheel artwork entered the repository in commit `007f8de`. The desktop PNG, ICNS and ICO were generated from [the app icon SVG](../apps/desktop/src-tauri/icons/app-icon.svg). The in-app, site and README mark SVGs are identical. The desktop Strava confirmation page embeds the same artwork. The Android and iOS launcher icons were updated to use the Spinbert icon in `a235b54`. Android also retains the original Tauri scaffold launcher drawables from `836c22f`. The site favicon is a byte-for-byte copy of the desktop ICO. |
| macOS installer backdrop | [DMG background](../apps/desktop/src-tauri/icons/dmg-background.png), made in-house on 2026-12-03. The arrow artwork was added in `9792db7` and rendered at Retina resolution in `24bada8`. |
| README mark and screenshots | The README mark is a copy of the site SVG. The five screenshots came from the Spinbert website assets and show simulated development preview data. See [image provenance](images/README.md). |
| App and site fonts | The app bundles Inter, Barlow Condensed and Nunito from Fontsource packages declared in [the desktop manifest](../apps/desktop/package.json). Their SIL Open Font License 1.1 texts appear in the [installer notices](../licenses/THIRD-PARTY-NOTICES.txt). The site's Nunito Latin Black Italic WOFF2 matches the Fontsource file and ships with [its OFL text](../site/nunito-OFL.txt). |
| UI icons | The app uses Lucide icons under ISC and Feather-derived icons under MIT, as listed in the [installer notices](../licenses/THIRD-PARTY-NOTICES.txt). |
| Connect with Strava button | Strava's official button graphic was added in `6b57975`. It remains third-party branding. See [Strava brand guidelines](https://developers.strava.com/guidelines/). |

## FIT

On 2026-12-05, the owner approved distributing RustyFIT and fitparser, including their generated Garmin FIT profile tables, in Spinbert’s open-source releases. RustyFIT handles app import and export. fitparser is used for independent verification. The published crates widely distribute these tables, which are needed for interoperability. The S1-12 distribution gate is resolved by the [owner’s FIT distribution decision](stage-1-fit-research.md#owner-distribution-decision-on-2026-12-05). Garmin’s FIT SDK terms leave redistribution of generated tables unclear. Revisit if Garmin or a crate author objects.

References: [protocol](https://developer.garmin.com/fit/protocol/), [file types](https://developer.garmin.com/fit/file-types/), [SDK availability](https://developer.garmin.com/fit/get-the-sdk/). Older [FIT license page](https://thisisant.developer.garmin.com/pages/developer/ant/licensing/flexible-and-interoperable-data-transfer-fit-protocol-license/index.html) differs from the inspected SDK terms; evaluate the exact artifact/version intended for use.

## ANT+, Bluetooth and formats

### ANT+ FE-C feasibility

Reviewed 2026-11-12 for TIW-93. Garmin ended ANT+ membership, certification, and associated engineering support on June 30, 2025. The current Adopter Agreement still governs access to profile documents and tools. It restricts redistribution of those materials and allows an individual to accept for personal use on non-transferable terms. The separate Shared Source License prohibits distributing source code containing the ANT+ network key. Spinbert has no confirmed distribution route for the key or a bundled vendor stack. Confirm the exact terms for the proposed adapter, key provisioning, and any included vendor material before distribution. [Garmin downloads and Adopter Agreement](https://developer.garmin.com/ant-program/downloads/) · [Garmin licensing](https://developer.garmin.com/ant-program/licensing/) · [Shared Source License](https://developer.garmin.com/ant-program/licensing/shared-source-license/)

| Platform | Candidate and prerequisites |
| --- | --- |
| macOS | A compatible ANT USB radio and an FE-C trainer. Garmin documents I/O Kit support for the legacy ANTUSB-m. Verify discovery, exclusive access, and reconnect on a current Apple silicon Mac before committing to the adapter. [ANTUSB-m hardware notes](https://thisisant.developer.garmin.com/pages/developer/components/antusb-m/index.html) |
| Windows | A compatible USB radio and a supported driver for the selected transport. Garmin's downloads exclude native Windows ARM drivers. Check x64 with the selected stick and treat ARM as unverified. [Garmin downloads](https://developer.garmin.com/ant-program/downloads/) · [libusb Windows backends](https://github.com/libusb/libusb/wiki/Windows) |
| Linux | A compatible USB radio and a userspace USB backend such as libusb. Verify unprivileged access with device-specific permissions and confirm reconnect on a supported distribution. [libusb platform support and permissions](https://github.com/libusb/libusb/wiki/FAQ) |
| Android | A handset with compatible ANT services or USB host support and a compatible ANT stick. Check current service and FE-C profile availability on an actual device. [Garmin Android ANT](https://thisisant.developer.garmin.com/pages/developer/ant/ant-in-android/index.html) · [Android USB host](https://developer.android.com/develop/connectivity/usb/host) |
| iOS | Garmin's documented iOS path uses a compatible third-party accessory. The public legacy accessory list does not establish a supported current iOS setup for Spinbert. [Garmin mobile accessories](https://thisisant.developer.garmin.com/pages/consumer/ant-101/ant-in-phones/index.html) · [Apple External Accessory](https://developer.apple.com/documentation/externalaccessory) |

**Recommendation for Stage 3.** Defer FE-C and continue with BLE FTMS. If the owner later approves FE-C for a concrete trainer, start with one macOS USB stick and one confirmed FE-C trainer. Verify read-only telemetry, disconnect and reconnect before testing a control write. Keep host USB access in an adapter and reuse the existing transport-independent training and safety behavior. No platform has been tested for FE-C in Spinbert.

[Bluetooth qualification](https://www.bluetooth.com/develop-with-bluetooth/qualify/) and [trademark guidance](https://support.bluetooth.com/hc/en-us/articles/38391050584077-Frequently-Asked-Questions-FAQs) require an applicability review for a software application using pre-existing OS stacks. Do not assert automatic exemption or assume hardware qualification covers every application scenario. Private planning does not require inventing a qualification submission now. Check current requirements and fees if qualification is applicable before distribution.

FIT, ZWO, TCX and GPX adapters must document both schema provenance and fixture rights. Support for importing a user's workout does not authorize redistributing vendor workout catalogs. Specification/test-suite PDFs are referenced, not copied into this repository.

## Metric names and methods

[TrainingPeaks identifies](https://www.trainingpeaks.com/about-us.html) NP/Normalized Power, IF/Intensity Factor and TSS/Training Stress Score as registered trademarks. Generic working labels such as weighted-power estimate, relative-intensity estimate and training-load estimate avoid promising a branded result. Research algorithm provenance, patent status where relevant, permitted implementation and naming separately. A trademark is not automatic ownership of every mathematical formula; changing a name also does not settle all rights. No formula is licensed or implemented by this plan.

## External APIs and stores

Record exact agreements, allowed data use, retention/deletion, attribution, partner approval and credential deployment per adapter. [Strava's stated AI-training restriction](https://press.strava.com/articles/updates-to-stravas-api-agreement) is a concrete reason to retain origin/use-policy metadata and exclude API-derived data from research unless explicitly permitted by applicable terms.

Garmin/COROS approvals and Polar read/write asymmetry must not become promises to users. Manual file exchange remains a separate interoperability path. Native store distribution needs dependency-license compatibility, signing, privacy declarations and current store rules. Permissive first-party licensing reduces some distribution friction but does not clear vendor terms.

### Garmin workout publishing: eligibility check

Checked 2026-10-06. The [Training API](https://developer.garmin.com/gc-developer-program/training-api/) publishes planned workouts and training plans to Garmin Connect's calendar for user-consented sync to compatible devices. The [program FAQ](https://developer.garmin.com/gc-developer-program/program-faq/) states that access is for business use and requires an application/approval. It lists no licensing or maintenance fees for program access, while noting that some metrics can have separate commercial conditions.

**Owner-confirmed scope: personal/noncommercial open-source project.** This falls outside the official partner program's published business-use requirement. Only that official Training API route requires partner application/approval; this is not a blanket blocker on sending workouts. No partner application, rejection or approved exception is established.

**Approval-free alternatives to evaluate:** an unofficial client authenticated with the user's own Garmin Connect account can create/schedule workouts without partner-program credentials; [python-garminconnect](https://github.com/cyberjunky/python-garminconnect) documents this workflow and is a protocol/reference candidate, not a Python client-runtime decision. This is the simpler automatic route to investigate for personal use, with authentication/MFA, secure token storage and private-endpoint drift to validate. Ordinary dependency-license obligations and Garmin account/service terms still apply; working client code is not proof of Garmin endorsement or unrestricted access rights. FIT export/direct device transfer is a separate manual alternative requiring actual device compatibility tests, and must not be confused with completed-activity upload. No alternative has been implemented or selected for shipping; review the route trade-off before replacing the original official-API plan.

## Public launch gate

- MIT license and contribution policy are selected; check third-party notices and dependency/asset provenance for the actual release artifacts.
- Brand/name clearance in target jurisdictions plus GitHub/package/domain/store namespace checks.
- ANT+ distribution review if ANT+ ships.
- Bluetooth qualification/trademark applicability determination.
- Store rules, privacy policy and truthful supported-device/metric claims.

None of these unresolved items blocks this private planning repository. They block the relevant release claim or dependent implementation, as specified in the backlog.
