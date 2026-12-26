# LocalHub

A desktop app for Windows that gives your local git repositories a GitHub-style interface: code browsing, issues, pull requests, wiki, releases and more. Your data stays on your PC. No account needed, and git doesn't have to be installed.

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
- **Board, wiki, releases, forks, stars, insights**, a yearly activity calendar, and search across everything
- **Dark and light** themes

## Good to know

- Repositories are normal git folders. New ones go in the folder chosen during setup, which you can change in Settings. You can `git clone` them by path and `git push` back.
- Issues, pull requests, wikis and settings are in `%APPDATA%\LocalHub`. Back up that folder too.
- LocalHub never overwrites uncommitted work. If an action would, it stops and tells you.
- Deleting a repository with its folder uses the Recycle Bin.
- Commits made in LocalHub don't run git hooks or signing. Git LFS files must be committed with git itself.
- The window uses Microsoft WebView2, part of Windows 11 and up-to-date Windows 10. Without it, LocalHub opens in your browser.

## Updates

Every push to `main` runs [`release.yml`](.github/workflows/release.yml). It builds LocalHub, installs and starts it on a Windows machine as a check, then replaces the `rolling` release.

Installed copies look at that release shortly after starting and every 4 hours. A newer build is downloaded, checked against its SHA-256 checksum, and installed when you choose **Restart to update** or close the window. This is the only time LocalHub uses the network, and it can be turned off in Settings.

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
| `src/window.rs`, `src/server.rs` | the native window; the browser mode |
| `src/update.rs`, `installer/` | self-updating; the Windows installer |
| `ui/` | the interface, embedded into the program |
| `vendor/webview2-com-sys` | Microsoft WebView2 bindings, with one change so the loader is embedded in the `.exe` |

MIT licensed. Bundled fonts, icons and the syntax highlighter keep their own licenses, in `third-party/`.
