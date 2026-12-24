# Lane E: eject, background, tray

**Julian's decisions:** a small Windows service, approved once at install; the app itself runs without admin rights. Force eject names the blocking program first. A disk is ejected only when the user chose it.

`crates/index-service` already exists: read-only, follows the NTFS change journal, serves the app over a named pipe.

| Unit | Work | Done when | Mark |
|---|---|---|---|
| E1 | **Service safety.** It runs with as few rights as it can. The pipe accepts only signed-in local users and gives a user no names from folders that user may not list. Every message is checked and bounded. | Tests with a second, limited account and with malformed messages. | A |
| E2 | **Install once.** The installer asks for admin rights once and sets up the service to start with Windows. Uninstall removes it. The app uses the service when it answers and works without it when it does not. | Install, restart, use and uninstall on a scratch setup (admin runner; never `--delete-data` on the real profile). No admin prompt at sign-in. | |
| E3 | **Release our own hold.** Ejecting closes Disk Atlas's windows, tabs, previews, thumbnails and watchers on that disk and stops indexing it. Running transfers must finish or be cancelled by the user first. | A disk open in several tabs ejects without a "used by another app" message. | |
| E4 | **Blocked by another program.** Name the program, offer **Try again** and **Force eject**. Force warns that unsaved data may be lost. The system disk never gets the option. Eject buttons also appear under "On my computer". | Tested on a VHD held open by another process. Screenshots of every message. | A |
| E5 | **"Safe to unplug".** Shown for removable disks once all writes of Disk Atlas are on the disk, and hidden as soon as a new write starts. If Windows still holds data from other programs, the text says so instead of promising safety. | The state is right during and after a copy, for a disk opened by Windows and for one opened by Disk Atlas. | A |
| E6 | **Tray icon:** status, open, pause indexing, unfinished transfers, quit. Quitting asks "Are you sure?" and says what stops: hotkeys, live index, instant search. It stays stopped until the app is opened or Windows restarts. | Works after Explorer restarts. Screenshots, light and dark. | |
