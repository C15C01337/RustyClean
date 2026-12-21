# Junk on Windows: what is safe to delete, and what never is

This is the research behind rustyclean's Windows rules: where the space goes, what can be removed without
losing anything, and what must be left alone although cleaning guides on the web suggest deleting it. The
rules themselves are in [`src/rules/windows.rs`](../src/rules/windows.rs) and
[`src/rules/catalog.rs`](../src/rules/catalog.rs); `rustyclean rules` prints them with explanations.

**Contents:** [Where the space goes](#where-the-space-goes) · [Safe to delete](#safe-to-delete) ·
[Check first](#check-first) · [Never delete these by hand](#never-delete-these-by-hand) ·
[Big files with their own way to shrink](#big-files-with-their-own-way-to-shrink) ·
[How Windows changes deletion](#how-windows-changes-deletion) · [Sources](#sources)

## Where the space goes

| Place | What piles up there |
|---|---|
| `%LOCALAPPDATA%` (`AppData\Local`) | Browser caches, package manager caches, shader caches, updater downloads, crash dumps, Store and WebView2 apps. On a developer's PC this is the biggest source of safe junk. |
| `%APPDATA%` (`AppData\Roaming`) | Electron apps (editors, chat, notes) keep their caches here, right next to their real data |
| `%TEMP%` (`AppData\Local\Temp`) | Installer leftovers, AI-agent scratch files, extracted native libraries, test directories. Windows does not empty it at restart, only when Storage Sense is on. |
| `%USERPROFILE%` | Dot folders of tools: `.gradle`, `.nuget`, `.cargo`, `.m2`, `.cache`, agent folders |
| Project folders on any disk | `node_modules`, `target`, `.venv`, `bin` / `obj`, `.vs`, build trees |
| `C:\Windows` and `C:\ProgramData` | Update downloads, servicing logs, crash dumps, error reports. Needs an administrator. |
| `$Recycle.Bin` on every disk | Files you already deleted |

## Safe to delete

All of this is rebuilt or downloaded again when something needs it (**SAFE** in rustyclean, unless it is
recent or in use):

| What | Where | Notes |
|---|---|---|
| Package downloads | `npm-cache\_cacache`, `npm-cache\_npx`, `pip\cache`, `uv\cache`, `Yarn\Cache`, `NuGet\v3-cache`, `go-build`, `.gradle\caches`, `.cargo\registry\cache`, … | A cache moved with a variable (`npm_config_cache`, `UV_CACHE_DIR`, `PIP_CACHE_DIR`, …) is found at its new place |
| Browser caches | `Cache`, `Code Cache`, `GPUCache`, … in each Chrome, Edge, Brave, Opera or Vivaldi profile; Firefox `cache2` | Never cookies, history, passwords, extensions or site storage |
| Electron and WebView2 app caches | The same folders in any app that has a Chromium `Local State` file | Found by content, not from a list of apps. `Local Storage` and `IndexedDB` hold real data and are not touched. |
| Shader caches | NVIDIA `DXCache` / `GLCache`, AMD `DxCache`, `D3DSCache` | A game may stutter once while it rebuilds them |
| Updater downloads | `%LOCALAPPDATA%\*-updater` | REVIEW for 14 days, in case an update is waiting to be installed |
| Temp files | `%TEMP%` | Unknown items only after 10 days without a change. Microsoft's own Disk Cleanup page calls temp files safe after one week. |
| AI-agent leftovers | `%TEMP%\claude`, `%TEMP%\.<hash>-00000000.node`, `tmpclaude-*-cwd`, `wvm-*`, … | Bun-compiled command line tools unpack a native library **on every launch** and leave it; one user reported 32,900 files and 159 GB |
| Crash dumps and error reports | `%LOCALAPPDATA%\CrashDumps`, Windows Error Reporting | Only useful to debug that crash |
| Delivery Optimization cache | Windows' own store of update files to share with other PCs | Cleared with Windows' own command, as administrator |

## Check first

**REVIEW** in rustyclean: usually fine, but slower to get back or possibly wanted.

| What | Why it is not simply SAFE |
|---|---|
| `C:\Windows\SoftwareDistribution\Download` | Only when no update is waiting for a restart. Windows downloads again what it still needs. |
| Offline web-app storage (`Service Worker\CacheStorage`) | Sites and apps fill it again, but it may hold content saved for offline use |
| `%USERPROFILE%\.nuget\packages` | It is the real package folder, not a copy: every project restores again |
| Blue-screen dumps, `C:\Windows\Logs\CBS` | You may still be tracking down the problem |
| `found.000` | Pieces of files that `chkdsk` rescued |
| `C:\NVIDIA`, `C:\AMD` | Unpacked driver installers |
| `node_modules` and builds outside your profile, a code folder or a git repository | They may belong to an installed program |
| Projects in OneDrive, Dropbox and other synced folders | A deletion there is copied to your other devices |
| The Recycle Bin | Emptying it is final |

## Never delete these by hand

rustyclean does not offer any of these. As a second layer, its guard refuses everything in `C:\Windows`,
`C:\ProgramData` and `C:\Program Files` except the few leftovers listed above, even if a rule were wrong.

| What | Why | Instead |
|---|---|---|
| `C:\Windows\WinSxS` | The component store. Deleting files from it can stop Windows from starting or updating. It also looks bigger than it is, because most of it is hard links to files in use. | `Dism.exe /online /Cleanup-Image /StartComponentCleanup` as administrator. With `/ResetBase`, installed updates can no longer be uninstalled. |
| `C:\Windows\Installer` | Needed to repair, update and uninstall programs. These files are unique to your PC. | Uninstall the program |
| `C:\ProgramData\Package Cache` | The same, for Visual Studio and other bundle installers | Visual Studio Installer |
| `C:\Windows\Prefetch` | Small, managed by Windows. Emptying it only makes programs start slower. | Nothing |
| `SoftwareDistribution\DataStore` | The update history and database | Nothing |
| Office `OfficeFileCache` | Can hold changes that are not uploaded yet | In an Office app: *File → Options → Save → Cache Settings* |
| Outlook's `Content.Outlook` | Attachments you opened, sometimes with edits | Outlook |
| JetBrains `LocalHistory` | Your undo history between commits | IDE settings |

## Big files with their own way to shrink

rustyclean lists these as **LOCKED** with the command to use, because they are often the largest files on
the disk.

### WSL and Docker virtual disks (`ext4.vhdx`, `docker_data.vhdx`)

A Linux distribution or Docker Desktop is one file that grows and never shrinks by itself. Deleting files
inside it, or `docker system prune`, frees nothing on Windows until the file is compacted.
**Never delete the file: it is the whole Linux system.** To shrink it:

1. Free space inside first: run rustyclean in Linux, `docker system prune`, …
2. In Linux, tell the disk what is free: `sudo fstrim -av`
3. Close every Linux and Docker window, then in Windows run `wsl --shutdown`.
4. Compact it, as administrator:

   ```text
   diskpart
   select vdisk file="C:\full\path\to\ext4.vhdx"
   attach vdisk readonly
   compact vdisk
   detach vdisk
   exit
   ```

Back up anything important first, and do not interrupt it. With Hyper-V installed,
`Optimize-VHD -Path <file> -Mode Full` does the same.

### `C:\hiberfil.sys`

The memory image for hibernation and Fast Startup. `powercfg /hibernate off` (as administrator) removes it
and turns both off; `powercfg /hibernate on` brings it back.

### `C:\Windows.old`

The previous Windows version. Windows deletes it about 10 days after an upgrade. To do it earlier:
*Settings → System → Storage → Temporary files → Previous Windows installation(s)*. You can then no longer
go back to that version.

## How Windows changes deletion

- **Open files cannot be deleted.** rustyclean asks Windows which files other programs have open and which
  programs run from a folder, and marks those items LOCKED with the program's name. The caches of an app
  or browser profile count as one: while the app has anything in its folder open, all of its caches are
  LOCKED. A file opened after the check stays, is reported, and the rest is still removed.
- **Junctions and symbolic links** are removed as links; what they point to is never touched. Deletion works
  on open handles, so swapping a folder for a junction during the cleanup changes nothing.
- **OneDrive files that are only in the cloud** are not downloaded by a scan.
- **Hard links** (`pnpm`, `uv`) are shared out, not counted twice, so sizes are what you really get back.
- **Administrator rights are optional.** Without them everything in your own profile and projects can be
  cleaned; leftovers of Windows itself are listed as LOCKED until you choose *Run as admin*. Without them,
  rustyclean can also not see which files programs running as administrator have open. Windows itself
  usually refuses to delete those.

## Sources

Microsoft:

- [cleanmgr (Disk Cleanup)](https://learn.microsoft.com/windows-server/administration/windows-commands/cleanmgr):
  what Windows itself offers to delete, and the one-week rule for temp files
- [Clean up the WinSxS folder](https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/clean-up-the-winsxs-folder)
- [Missing Windows Installer cache](https://support.microsoft.com/kb/2667628): what breaks without `C:\Windows\Installer`
- [Move or disable the Visual Studio package cache](https://learn.microsoft.com/previous-versions/visualstudio/visual-studio-2019/install/disable-or-move-the-package-cache)
- [Storage Sense](https://learn.microsoft.com/windows/configuration/storage/storage-sense) and
  [Free up drive space](https://support.microsoft.com/en-us/kb/5012334)
- [Disable and re-enable hibernation](https://learn.microsoft.com/en-us/troubleshoot/windows-client/setup-upgrade-and-drivers/disable-and-re-enable-hibernation)
- [Is it safe to delete files under `C:\Windows\SoftwareDistribution`?](https://learn.microsoft.com/en-us/answers/questions/2445673/is-it-safe-to-delete-files-under-c-windowssoftware) (Microsoft Q&A)
- [Delivery Optimization commands](https://learn.microsoft.com/windows/deployment/do/waas-delivery-optimization-monitor)
- [NuGet global packages and caches](https://learn.microsoft.com/en-us/nuget/consume-packages/managing-the-global-packages-and-cache-folders)
- [FILE_FULL_DIR_INFO](https://learn.microsoft.com/windows/win32/api/winbase/ns-winbase-file_full_dir_info) and
  [placeholder files](https://learn.microsoft.com/en-us/windows-hardware/drivers/ifs/placeholders_guidance): fast listing, cloud-only files

Tools:

- Claude Code temp files on Windows: issues [#23095](https://github.com/anthropics/claude-code/issues/23095),
  [#24274](https://github.com/anthropics/claude-code/issues/24274),
  [#18711](https://github.com/anthropics/claude-code/issues/18711),
  [#28141](https://github.com/anthropics/claude-code/issues/28141)
- [pnpm store](https://pnpm.io/settings/store), [uv storage](https://docs.astral.sh/uv/reference/storage/),
  [Cargo home](https://doc.rust-lang.org/cargo/guide/cargo-home.html),
  [Playwright browsers](https://playwright.dev/docs/browsers),
  [Cypress binary cache](https://docs.cypress.io/app/references/advanced-installation)
- [Shrinking Docker's virtual disk](https://forums.docker.com/t/one-click-script-to-shrink-docker-data-vhdx-on-windows-prune-fstrim-diskpart-compact/152616)
- [CVE-2022-21658](https://blog.rust-lang.org/2022/01/20/cve-2022-21658/): why deletion works on handles
