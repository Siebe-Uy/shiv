# Code Signing Policy

> **Status:** Pending enrollment with [SignPath Foundation](https://signpath.org/). Current Windows releases are **unsigned** until enrollment and CI integration are complete.
>
> Once enrolled: Free code signing provided by [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org).

## What is signed

Once active, only official Windows binaries built directly from this repository's public source code via the GitHub Actions release workflow (`.github/workflows/release.yml`) will be code-signed:

- `Shiv-<version>-x64-portable.exe` (standalone Windows executable)
- `shiv.exe` bundled inside the Windows installer
- `Shiv-<version>-x64-setup.exe` (Inno Setup installer)

Local developer builds and third-party components are not covered by this policy.

## Team roles

In accordance with SignPath Foundation requirements, repository access and release signing responsibilities are separated as follows:

- **Committers & Reviewers:** Project maintainers with repository write access (`Siebe-Uy`, `luxus`). External pull requests are reviewed by a maintainer before merging.
- **Approvers:** Repository owners and designated maintainers authorized to approve signing requests in SignPath.
- **Security:** Multi-factor authentication (MFA) is required on GitHub and SignPath for all maintainers.

## Privacy

Shiv contains no telemetry, analytics, or crash reporting. Network requests are limited to core functionality and user-initiated actions:

- Browsing and downloading mods from the Deadlock Mods API, GameBanana, and user-configured mod registries
- Checking for and downloading application updates from GitHub Releases
- Fetching CompLock pack data from `deadlockconfig.com`

## Verification

1. Download Windows releases only from the [official GitHub Releases page](https://github.com/baxter-society/shiv/releases).
2. Every release asset ships a `<asset>.minisig` [minisign](https://jedisct1.github.io/minisign/) signature. The in-app updater verifies it against the public key compiled into Shiv (`UPDATE_PUBLIC_KEY` in `crates/shiv-api/src/github.rs`) and refuses to apply an asset that fails. To check by hand: `minisign -Vm <asset> -P <public key>`. The `.sha256` files only detect corruption.
3. Once code signing is active, verify that the Authenticode digital signature lists **SignPath Foundation** as the verified publisher.
