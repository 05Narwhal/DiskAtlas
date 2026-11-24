# Security

Disk Atlas reads disks and images from anywhere, so a crafted disk image that makes it crash, hang,
read out of bounds or write where it should not is a security bug.

## Reporting

Please report security problems privately through GitHub: on this repository, open the
**Security** tab and choose **Report a vulnerability**. Do not open a public issue for them.

Include the format, the version of Disk Atlas and, if you can, a small image or the bytes that
trigger it. You will get an answer within a week. Once a fix is released the report is credited in
the release notes, unless you prefer otherwise.

## Supported versions

Only the latest release gets fixes.

## Scope

- In scope: the app, the disk helper, the index service, the installer, and the `atlas-*` reader
  crates.
- Out of scope: problems in FFmpeg or PDFium themselves (report them upstream), and anything that
  needs an attacker who already controls your user account.
