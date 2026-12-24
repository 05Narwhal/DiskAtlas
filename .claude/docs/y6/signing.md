# Signed installer (Y6 B6): options, recommendation, steps

Provider pages read 2026-12-24. Nothing was bought, applied for or uploaded.

**Open for Julian:** which option (recommended: SignPath Foundation). The question `e1224181143cde` was skipped while
Julian was away, so nothing is decided. Nothing is to be applied for or bought until he chooses.

## What signing does and does not do

- It puts a verified publisher name on the SmartScreen and UAC windows.
- It does **not** remove the SmartScreen warning at once. Reputation builds per file and publisher ("several weeks
  and hundreds of clean installs", no fixed number), and EV no longer skips it
  ([Microsoft](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation)).
  Signing is what lets reputation carry from one release to the next.
- Of these options, only the Microsoft Store avoids the warning from the start.

## Options

| Option | Cost | Who can | Needs | Time | Publisher shown |
|---|---|---|---|---|---|
| [SignPath Foundation](https://signpath.org/terms.html) | free | open-source projects, OSI licence in all parts, a "verifiable reputation" (no number given) | application; MFA; a "Code signing policy" on the home and download pages; a manual approval for every release; built in CI from source | not stated | SignPath Foundation |
| [Certum Open Source (cloud)](https://shop.certum.eu/open-source-code-signing-on-simplysign.html) | EUR 49 (one year; renewal price not stated) | individuals, non-commercial only | [ID check, a utility bill](https://support.certum.eu/en/code-signing-required-documents/), the project's public page naming you; a phone app for signing | not stated | "Open Source Developer" + your name |
| [Azure Artifact Signing](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart) | about USD 10 a month | individuals **in the USA or Canada only**; organisations also in the EU, UK and others | paid Azure subscription, ID check | 1 to 30 business days | your legal name |
| OV certificate (DigiCert, Sectigo ...) | USD 150 to 300 a year | worldwide | ID check, hardware or cloud key | not checked | your name |
| [Microsoft Store, MSIX](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options) | free | worldwide; no fee for [individual accounts](https://learn.microsoft.com/en-us/windows/apps/publish/faq/get-started-with-the-microsoft-store) | ID check; repackaging; the service needs a restricted capability and the app raw disk access (acceptance not checked) | up to 3 business days per submission | your name, no warning |
| [Microsoft Store, EXE/MSI](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msi/app-package-requirements) | free account | worldwide | **your own** certificate on the installer and every program in it | does not replace signing | |

## Recommendation

**Apply to SignPath Foundation.** It is free, open to a GPL project, works from GitHub Actions, and lets unsigned
upstream open-source binaries (FFmpeg, PDFium) stay in a signed package.

Risks: they may refuse a young project (the repository has 1 star) and there is no appeal; users see "SignPath
Foundation", not your name; the software must **already be released** in the form to be signed, and on
2026-12-24 the GitHub API listed no release for `05Narwhal/DiskAtlas`.

**If refused:** Certum, EUR 49, signed on this PC with the phone app (their page describes no unattended or CI
use), only for as long as Disk Atlas stays non-commercial. **Later, separately:** a Store MSIX as a second
channel; it is its own unit.

## What only Julian can do

1. Publish a release with the Windows installer (26.1.0-beta or the next one).
2. Turn on MFA for GitHub, apply at <https://signpath.org/apply>, accept their terms.
3. After acceptance: create the API token and store it as the repository secret `SIGNPATH_API_TOKEN`.
4. Approve each signing request (two per release, see below).

## Steps for the code and the release build

Done in B6:
- `crates/installer/src/payload.rs` finds the payload in a signed setup exe. Before, signing would have made
  the installer say it carries no payload.

To do, in one unit once a provider has said yes:
1. **Version resources.** Add `VERSIONINFO` (product name "Disk Atlas", the workspace version, company,
   description) to `disk-atlas.exe`, `atlas.exe`, `disk-atlas-helper.exe`, `disk-atlas-index.exe` and the setup
   exe; `disk-atlas.rc` holds only icons. SignPath requires product name and version.
2. **Split `tools/package-windows.ps1`** into *stage* and *pack*.
3. **Release build** (`release.yml`): stage → sign our programs in the stage folder → pack → sign
   `disk-atlas-setup.exe`. SignPath cannot open our payload, so this is two requests
   (`signpath/github-action-submit-signing-request@v3`, inputs `api-token`, `organization-id`, `project-slug`,
   `signing-policy-slug`, `github-artifact-id`). The portable zip is made from the signed stage folder.
   `SHA256SUMS.txt` is computed after signing.
4. **Uninstaller.** The copy cut from the setup exe is unsigned. Sign a bare setup stub, ship it in the payload
   as `uninstall.exe`, and have `job.rs` use it when present.
5. **Service.** `disk-atlas-index.exe` is signed with the other programs. Its install already refuses a folder outside
   Program Files (`crates/index-service/src/install.rs`), so no change there.
6. **Updates (Y7).** Do not trust "signed by SignPath Foundation" alone: many projects share that name. The
   updater checks our own signature over the release's version and SHA-256 (public key built into the app), and
   the Authenticode signature as a second check. Make that key once and keep it outside CI.
7. **Words.** After acceptance: the "Code signing policy" section on the README, the website and the release page,
   with their required sentence "Free code signing provided by [SignPath.io](https://about.signpath.io),
   certificate by [SignPath Foundation](https://signpath.org)", the team roles and the privacy sentence; update
   the "not signed" text in the README, the release notes and `package-windows.ps1`.

Not audited: SignPath's "no proprietary component" rule against every file in the package and every dependency.
