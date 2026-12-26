# LocalHub

A desktop app for Windows that gives your local git repositories a GitHub-style interface: code browsing, issues, pull requests, wiki, releases and more. Your data stays on your PC. You only need an account to sync with a server that asks for one, and git doesn't have to be installed.

Written in Rust.

## Install

Download `LocalHub-Setup.exe` from the [rolling release](../../releases/tag/rolling) and run it. It asks where to store repositories and where to install, and doesn't need administrator rights.

The program isn't code-signed, so Windows may show "Windows protected your PC". Choose **More info**, then **Run anyway**.

Unattended: `LocalHub-Setup.exe /S /REPOS="D:\Code"`

Uninstalling keeps your repositories, issues and settings.

## What's inside

- **Code**: browse branches and tags, READMEs, syntax colors, history, blame, file finder, edit and upload files, ZIP downloads
- **Pull requests**: compare, unified and split diffs, line comments, drafts, conflict checks, merge / squash / rebase
- **Issues**: Markdown, labels, milestones, pinning, search, and "fixes #12" closes them
- **Changes**: see uncommitted work in your folder, pick files, commit, switch branches
- **Sync**: clone, fetch, pull and push over HTTPS with GitHub or any other git server
- **Import from GitHub**: code with issues, pull requests, comments, labels, milestones and releases
- **Actions**: run your own scripts after a commit, for a release, or by hand, and keep the files they build
- **Bulk actions**: fetch, pull, push, tag, license, topic or archive for many repositories at once
- **Backup and restore**: everything in one .zip, by hand or on a schedule
- **Open in LocalHub** when right-clicking a folder in Explorer
- **Board, wiki, releases, forks, stars, insights**, a yearly activity calendar, and search across everything
- **Dark and light** themes

## Good to know

- Repositories are normal git folders. New ones go in the folder chosen during setup, which you can change in Settings. You can `git clone` them by path and `git push` back.
- Issues, pull requests, wikis and settings are in `%APPDATA%\LocalHub`. **Settings > Backup and restore** saves them together with your repositories.
- LocalHub never overwrites uncommitted work. If an action would, it stops and tells you.
- Deleting a repository with its folder uses the Recycle Bin.
- Commits made in LocalHub don't run git hooks or signing. Git LFS files must be committed, pulled and pushed with git itself, and submodules aren't downloaded.
- The window uses Microsoft WebView2, part of Windows 11 and up-to-date Windows 10. Without it, LocalHub opens in your browser.

## Network, sign-ins and actions

LocalHub goes online to check for updates, and when you clone, fetch, pull, push or import. Nothing syncs in the background.

- SSH addresses are used as HTTPS. Sign-ins are access tokens, kept in Windows Credential Manager and sent only to the server they belong to.
- Pulling never changes files you have edits in. If both sides have new commits, LocalHub offers to merge, and stops without changing anything if they conflict. It never force-pushes.
- Importing from GitHub only reads from GitHub. Doing it again adds what's new and leaves what's here alone. Wikis and project boards aren't imported.
- Action scripts are written in LocalHub and stored outside your repositories, so cloning something never makes it run. They have the same access to your PC as you do. Commits you pull only start an action if you turn that on for it.
- Backups aren't encrypted. They leave out ignored files, submodules and sign-ins. Restoring only adds repositories that aren't there, and actions come back switched off.
- On Windows 11, **Open in LocalHub** is under **Show more options**. You can turn it off in Settings.

## Updates

Every push to `main` runs [`release.yml`](.github/workflows/release.yml). It builds LocalHub, installs and starts it on a Windows machine as a check, then replaces the `rolling` release.

Installed copies look at that release shortly after starting and every 4 hours. A newer build is downloaded, checked against its SHA-256 checksum, and installed when you choose **Restart to update** or close the window. This can be turned off in Settings.

The repository has to be public for this, because the app downloads without signing in. Copies built by hand don't update themselves.

## Building

On Windows, install [Rust](https://rustup.rs) with the Visual Studio C++ build tools, then:

    cargo build --release

From Linux (how releases are built):

    rustup target add x86_64-pc-windows-gnu
    sudo apt install mingw-w64 nsis
    cargo build --release --target x86_64-pc-windows-gnu
    makensis -DEXE=$PWD/target/x86_64-pc-windows-gnu/release/localhub.exe -DOUT=$PWD/LocalHub-Setup.exe installer/localhub.nsi

`localhub --serve 7878` runs it in a browser instead of a window, on this computer only.

| Folder | What it holds |
|---|---|
| `src/git.rs` | everything that touches git, through libgit2 |
| `src/api.rs`, `src/social.rs`, `src/stats.rs` | repositories; issues, pull requests and the rest; search and insights |
| `src/remote.rs`, `src/github.rs`, `src/net.rs` | clone, fetch, pull and push; importing; HTTPS and sign-ins |
| `src/actions.rs`, `src/backup.rs`, `src/bulk.rs`, `src/jobs.rs` | actions; backups; bulk actions; background tasks |
| `src/shell.rs` | the Explorer menu and keeping to one window |
| `src/window.rs`, `src/server.rs` | the native window; the browser mode |
| `src/update.rs`, `installer/` | self-updating; the Windows installer |
| `ui/` | the interface, embedded into the program |
| `vendor/webview2-com-sys` | Microsoft WebView2 bindings, with one change so the loader is embedded in the `.exe` |

MIT licensed. Bundled fonts, icons and the syntax highlighter keep their own licenses, in `third-party/`.
