# Changelog

## [1.0.10] - 2026-12-25

- **Recommended cards say what each server is for**: a card in the Recommended section showed one short line that was cut off when it did not fit, so it was hard to tell what installing the server would let you do. A card now shows the server's logo, a description that wraps, up to three sample questions under **Try asking**, and a **How to use** link when the server has a guide page. The list's owner adds these to the list; on a card without them, the description now sits on its own line under the name and is no longer cut off. Searching also finds a card by the words in its sample questions.
- **Firecrawl has a Chinese description**: the weekly update added Firecrawl to the third-party list without a Chinese description, so the Chinese list showed it with an empty line.

## [1.0.9] - 2026-12-10

- **Sign-in renewals on Windows no longer stall for about 2 seconds**: on the Windows test machine, a renewal that found the sign-in expired sometimes took about 2 seconds instead of a few hundredths of a second, so Claude's "sign in again" question came that much later. The bridge started the sign-in page's small web server on the callback port for every renewal and closed it again right away; closing it is the most likely cause of the wait. The bridge now holds the port without starting that server, and starts it only when the browser sign-in actually opens. Bridges still renew one at a time, and a bridge still waits while another Claude window is signing in to the same server.

## [1.0.8] - 2026-12-09

- **OPS works on networks that cut port 443 after it opens**: on one office Wi-Fi the firewall lets the connection to OPS on port 443 open and then cuts it as soon as the secure connection starts. The manager only checked whether the connection opened, so it kept using 443 and OPS showed **Can't reach server** on every request, while 8443 worked. The check now counts a port as working only when a secure connection to the server can be set up, so on that Wi-Fi the manager moves OPS to 8443 and the log says so. On other networks nothing changes.

## [1.0.7] - 2026-12-08

- **A server with a problem says what went wrong**: every failed connection showed the same **Problem** tag and "Connection problem. Check the settings.", whatever the cause. Now the installed list and the marketplace say which one it is: **Can't reach server** (for example OPS blocked by the office network) with "Check the network connection.", **URL not found** (a mistyped or moved address) with "Check that the URL is correct.", or **Server error** with the HTTP code and "Try again later." when the service itself is down. Other refusals, such as 403 from a company proxy, still show **Problem**.
- **Problem reports can carry an email**: the report form has an optional email box. If you type an address, the report sends it with the message, so the maintainer can tell you when the problem is fixed. The manager never reads the email of your Claude account.
- **Every field in a problem report is optional**: you can send a report without describing the problem; it still carries your system details and the error log. The email box takes whatever you type. The keyboard-shortcut hint under the screenshot area is gone; the area says to paste or drag a screenshot.
- **Manifold has a Chinese description**: the weekly update added Manifold to the marketplace without a Chinese description, so the Chinese marketplace showed it with an empty line. It now reads 預測市場資料 (prediction market data).

## [1.0.6] - 2026-12-07

- **Servers blocked on port 443 are reached on 8443**: in one office the company firewall blocks OPS on port 443 while port 8443 is open, so everyone there saw OPS as unreachable. When 443 cannot be reached and 8443 can, the manager now connects to OPS on 8443 for every request, including token renewal, and the log says so. It checks both ports at once and waits at most 3 seconds; other servers are not checked, so they connect as before. Only the port changes: the address stays the same, so a sign-in already made keeps working. The browser sign-in page is still opened by the server on port 443, so on such a network sign in once on another network (for example a phone hotspot); after that the sign-in renews itself.

## [1.0.5] - 2026-12-06

- **Files dragged into Claude are found**: when someone dragged a quote into Claude and asked to check it, the tool answered "File not found", because Claude names a dragged file after its own copy, such as `/mnt/user-data/uploads/a40db368-quote.xlsx`, and no such file is on the computer. When the name Claude gives is not found, the manager now drops Claude's folder and the 8-character prefix and looks up `quote.xlsx` in Downloads, Desktop and Documents. If more than one of those folders has a file with that name, the most recently changed one is sent, and the log says which. A file dragged in from another folder still needs its full path.

## [1.0.4] - 2026-12-06

- **Anonymous install count**: GitHub's download count also counts every automatic update and every test install, so it could not say how many computers use the manager. Now, on the first open of each day, the manager sends the maintainer's relay a random install ID, the app version and the operating system; the maintainer's private stats page shows how many computers were ever counted and how many opened the manager in the last 7 days. Nothing else is sent, and the relay keeps no IP address. A `no-count` file in the install folder, or `CMM_NO_COUNT=1`, turns it off; the home pages and the README now say so. Counting starts with this version.

## [1.0.3] - 2026-12-04

- **Third-party services by category, updated every week**: the marketplace listed only six third-party services, built into the program. It now reads a public list of 79 services from this project's website each time it opens, grouped into Work, Design & content, Look up, Developer tools, Sales & payments and Other. A weekly job rebuilds the list from an open-source list of remote MCP servers and keeps only the ones that work with the manager: they answer over Streamable HTTP and need no sign-in or let the manager register. GitHub now asks for a personal access token, since its sign-in does not let other programs register; Figma is left out, since its sign-in refuses the manager. **Custom install** moved to the bottom of the page.

## [1.0.2] - 2026-12-03

- **The page says when the manager itself was updated**: after an update, the open manager kept running the old version, and the page only offered to restart Claude, so it was not clear the manager needed reopening. Now the page says **MCP Manager updated to v…** with a **Reopen** button; pressing it closes the manager and opens the newly installed version on the same address. The page also shows this when Claude's background update installed a newer copy while the page was open (it looks once a minute).

## [1.0.1] - 2026-12-03

- **"Signing in" no longer spins for minutes**: after clicking **Sign in**, a sign-in that failed or that the person never finished kept the tag on **Signing in** for 5 minutes. Now it ends as soon as the server sends the browser back with an error (for example the person declined, or the account may not use the server), and a sign-in started from the page ends after 2 minutes if the page is not finished. Clicking **Signing in** cancels it at once (its tooltip says **Cancel**). The tag then goes back to **Sign in**. The log says which of these happened.

## [1.0.0] - 2026-12-03

- **"Checking" on the marketplace while the self-check runs**: when the page opened, installed servers on the marketplace (the company cards and the third-party list) showed no tag for several seconds, until the self-check answered, so it looked as if the sign-in state was missing. They now show **Checking** with a spinner, as the Installed list already did, and then the result: **Signed in**, **Sign in**, **Enter Key**, or **Problem** when the server cannot be reached.

- **Sign in from the page works for servers that keep their settings under their own path**: for a server at an address like `https://host/app/mcp`, clicking **Sign in** on the page logged "could not find the server's sign-in settings", and the sign-in never started. The button did not ask the server where its sign-in settings are; it only tried the usual well-known addresses, and such a server keeps them under its own path (`https://host/app/.well-known/...`), which none of those are. Since 0.1.18 the sign-in starts from the page instead of the bridge, so the address the server gives was never read. The manager now first sends the server a request without a sign-in and reads the address from its answer (the `resource_metadata` in `WWW-Authenticate`), and tries the well-known addresses only when the server gives none. OPS was not affected: its settings are at one of the well-known addresses, which the server also names. A test reproduces that layout and fails without this change.

## [0.1.19] - 2026-12-03

- **Screenshots in a problem report**: the **Report a problem** dialog now takes up to 3 screenshots. Take a screenshot and press Ctrl+V (⌘V on macOS) in the dialog, drag an image in, or click **Choose image**; each shows as a thumbnail with a button to remove it. The page shrinks each one to at most 1920 px on its longer side. The issue the maintainer receives shows the screenshots under the user's message; they are stored in the private reports repository, so only people who can read it see them. A file that is not an image is refused in the dialog, and again by the program and the relay, which read the file's first bytes. If a screenshot cannot be stored, the issue still arrives and says why the screenshot is missing. The relay needs this version too: an older relay refuses a report with screenshots as too large, so update the relay before releasing the app.

## [0.1.18] - 2026-12-03

- **Problem reports carry what is needed to find the cause**: a report from Windows (OPS sign-in page every two minutes) showed only the manager's log, which could not tell why Claude kept restarting the server. Reports now also carry, for each installed server, the end of Claude's own log for it: when Claude started it, gave up waiting for it, or saw it close, and what the bridge wrote there. The lines that hold the messages themselves (tool calls and results, which can hold the user's data) are left out. The Windows version is now read correctly on a Windows set to another language (a Chinese Windows showed garbled text), and the report carries the time it was sent. The issue the relay files is now in English, lists every self-check as a table row, and is assigned to the maintainer (the owner of the reports repository, or `ASSIGNEES` on the relay).
- **Sign in when you choose to**: installing a server that needs a sign-in, such as OPS, now opens its sign-in page once, right away. After that the browser opens only when you ask: the server shows **Sign in** on the page until you are signed in, and clicking it opens the sign-in page (the tag then reads **Signing in**, and **Signed in** once done). When a sign-in can no longer be renewed, Claude asks in the chat whether to sign in again and opens the page only if you say yes; before, the bridge opened the browser on its own whenever Claude started the server. A sign-in is renewed in the background before it runs out, without the browser. Servers that need no sign-in show no tag.
- **Servers that take an API Key**: a recommended server can now say it needs an API Key (`apiKey` in the list). Installing it adds no Key field; the server shows **Enter Key**, and clicking it opens a dialog to paste the Key, with a link to where you get one. Clicking **OK** checks the Key with the server first: a Key the server refuses is not saved and the dialog says it is invalid, including Keys the server cannot read at all (GitHub answers those with "badly formatted"). The Key is kept in the macOS Keychain or the Windows Credential Manager, never in Claude's config file, and is deleted with the server. Until a Key is entered Claude answers that it has not been entered and to enter it in the MCP manager; when the server later refuses the Key, the page shows **Key invalid** and Claude says the same.
- **The sign-in page stops coming back every two minutes**: a server that needs a sign-in, such as OPS, opened its sign-in page, and while it was open the bridge did not answer Claude. Claude gives up on a server that has not answered within about a minute and starts it again a few minutes later, so a new sign-in page opened every two minutes or so, and a page finished late reached a bridge Claude had already closed. The bridge now answers Claude within 15 seconds: renewing a saved sign-in still finishes in that time, and a sign-in in the browser carries on in the background. Claude lists the server at once, and its tools appear as soon as the sign-in is done. A tool called while the page is still open says to finish signing in first. A test fails if the bridge ever waits for the browser before answering Claude again.
- **Restart Claude on Windows**: a report from Windows showed the restart giving up with "not closed" and Claude not reopening. On Windows the page now looks only at Claude running in the signed-in person's own session, and the log records every step of a restart: which Claude was running, asking it to close, forcing it to close after 5 seconds, what is still running if it does not close (or that PowerShell could not list it), and how it was opened again. The 0.1.17 log had one line with the result only, so a report could not show where a restart stopped.

## [0.1.17] - 2026-12-03

- **The manager opens in its own window**: opening Claude MCP Manager from the Start menu or the Applications folder used to open the page as a tab in the default browser. It now opens a window of its own, with the program's icon on the taskbar (Windows) or in the Dock (macOS), and the same page inside. Opening the program again brings that window to the front instead of opening another one. Closing the window ends the program; an update that is still running finishes first. Documentation links and server sign-in pages still open in the browser. The window uses the web view that comes with the system (WebView2 on Windows, WKWebView on macOS), so the program stays one file and grows by about 0.3 MB; if the window cannot start, the page opens in the browser as before. On macOS the window has a menu bar so copy, paste and quit work. The Installed window, the install commands and the homepage now say the manager opens in its own window instead of the browser.
- `Cargo.lock` now records version 0.1.16; the bump commit had left it at 0.1.15. The published 0.1.16 programs already report 0.1.16.

## [0.1.16] - 2026-12-03

- **Restart Claude works right after an update**: the page installs a new version on disk but keeps running the version it started with, so pressing **Restart Claude** right after **Update** still ran the old restart code, and on Windows the banner again said to open Claude yourself. When the installed copy is newer than the running page, that newer copy now does the restart.
- **No blank icon under "Recently added"**: from 0.1.14 every update re-saved the Start menu shortcut, so Windows listed Claude MCP Manager under "Recently added" with the icon it read at that moment, which came out blank (All apps showed the right icon). The shortcut is now saved only when its icon is wrong. An existing blank entry can be removed from the Start menu by right-clicking it; it also drops off by itself.

## [0.1.15] - 2026-12-03

- **Restart Claude works on Windows**: pressing **Restart Claude** closed Claude but never opened it again, and the banner said "Claude did not reopen. Please open Claude yourself." The page checks that Claude has closed by listing its running processes, and once none were left that check reported a failure (PowerShell ends with an error when it finds no process), so the page took "closed" for "cannot tell" and stopped. The check now treats "no Claude running" as closed, and Claude reopens. A test on Windows fails if the check ever reads "nothing running" as a failure again.

## [0.1.14] - 2026-12-03

- **The Start menu shows the icon after an update**: Windows keeps the icon it first saw for a Start menu shortcut, so a shortcut made before the program had an icon kept the default icon even after updating to a version that has one. The first start of each new version now re-saves the Start menu shortcut with the program's icon and refreshes the Windows icon cache, once per version. The install command also names the icon when it makes the shortcut.
## [0.1.13] - 2026-12-03

- **Signing in lasts**: a server sign-in such as OPS ends after about an hour, and Claude then opened the sign-in page again. The bridge now renews the sign-in in the background with the renewal token the server gave at sign-in, so the page opens only when the server refuses the renewal. Bridges renew one at a time, and a renewal token the server refuses is not tried again.
- **The log shows what changed**: installing, editing or removing a server and restarting Claude from the page each add a line to the program log (server name, its host name and the Claude profile; never the full address, tokens or account emails), and so do signing in and renewing a sign-in. A problem report, which carries the end of the log, now shows what was changed and when.
- **Updates arrive within an hour**: Claude used to look for a new version at most once a day, and only when it started a server, so a Claude left open all day waited until the next restart. It now looks at most once an hour, also while Claude stays open; all the servers on one computer share that one check. A check that fails (no network, or GitHub busy) also waits an hour before the next try.

## [0.1.12] - 2026-12-02

- **The Windows program shows its icon**: File Explorer, the taskbar and the Start menu showed the default program icon for Claude MCP Manager on Windows, because the icon file was never put into the program. The Windows build now carries the same icon as the Mac app, and a test fails if a Windows build is ever made without it.
- **Signing in to OPS works again after 0.1.11**: 0.1.11 gave each Claude account its own sign-in, and with it a different callback port, so the address the browser returns to changed (for example from port 33540 to 33872). OPS only accepts return addresses it already knows, so it refused every new sign-in with "redirect_uri not allowed" and Claude opened the sign-in page again every few minutes. The callback port now comes from the server address alone, so every account uses the same return address it had before; each account still keeps its own sign-in.
- **Installer says you can close the window**: after a successful install, `install.ps1` and `install.sh` now print two short lines: that the install is done and the window can be closed, and that to add MCP servers or change settings later you open the app again — on Windows from the Start menu, on a Mac from the Applications folder or Launchpad.

## [0.1.11] - 2026-12-02

- **Each Claude account signs in on its own**: two Claude accounts on one computer (for example a work and a personal one) that installed the same server shared one sign-in, so the second account silently used the first one's login. Servers installed or edited from now on remember which account they belong to, and each account signs in once for itself. Servers installed with an earlier version keep the sign-in they have. If two accounts already share one, edit that server once in one of the accounts: it then asks that account to sign in for itself.
- **Signing in once connects every Claude window**: Claude starts the same remote server several times at once (for the chat and for Cowork and Code sessions). When the server needed a sign-in, each copy opened its own sign-in page, and every copy after the first stopped at once with "this server needs you to sign in", even while the first sign-in page was still open. Now only the first copy opens the browser; the others wait up to five minutes for that sign-in and then connect with it. If Claude closes the first copy while its sign-in page is open, the next copy opens a new sign-in page instead of waiting out the five minutes. A copy that starts just after a sign-in finished uses it right away.
- **Install with one command**: the homepage and README now show one install command per system instead of download links. On a Mac, open Terminal and paste `curl -fsSL https://miou1107.github.io/claude-mcp-manager/install.sh | bash`; on Windows, open PowerShell and paste `irm https://miou1107.github.io/claude-mcp-manager/install.ps1 | iex`. The command downloads the latest release, checks it against the release's SHA256SUMS and opens it, and the Installed window appears. The Mac app is placed in `~/Applications`; on Windows the program is added to the Start menu.

## [0.1.10] - 2026-12-02

- **Installed window and first steps**: right after the program installs itself, Mac and Windows show an "Installed" window that says the browser will open the manager page, where the MCP servers are installed. Clicking **Open page** opens it, and that first page lists three steps: install the MCP servers you need, reopen Claude, then use them in a chat.
- **Report a problem**: a **Report a problem** button under the side panel sends what you type to the maintainer, together with the operating system, the app version, the names of the installed MCP servers, the self-check results and the end of the program's log. Account emails are not sent, every web address is cut down to its host name, and your home folder is shown as `~`. The button appears only in release builds that carry a report address.
- **Program log on disk**: the program keeps its log in `logs/` under the install folder (two files of about 512 KB at most), so a report shows what happened before the problem.
- **No terminal window on Windows**: opening the manager on Windows left a black terminal window open for as long as the page was in use, and restarting Claude from the page flashed another one. The manager now opens only the browser page. Typing `claude-mcp-manager --version` or `selfcheck` in a terminal still prints the result there.
- **Homepage and README show the app itself**: the homepage (English and Traditional Chinese) and the README now show screenshots of the marketplace, custom install, the installed-server status and the account picker beside each feature, instead of number cards. The answers about what the app connects to and about files on this computer now match what the app does.

## [0.1.9] - 2026-12-02

- **The account picker shows the account each Claude is signed in to now**: a Claude that had once been signed in to another account still showed that old email, because newer Claude builds stopped updating the place the manager read it from. The manager now reads the account Claude keeps for the current sign-in first, so the picker matches the email shown inside Claude. A leftover Claude folder that holds only a settings file and that Claude never opened, such as `Claude-3p`, is no longer listed. The picker's label now reads "My Claude account".

## [0.1.8] - 2026-12-02

- **Newer Claude Code connects to servers like OPS**: Claude Code 2.1.3xx sends a discovery probe before it connects. A server that keeps a session, such as OPS, refuses that probe, and the bridge took the refusal as "cannot connect": Claude listed only the `connection_status` tool and calling it failed with "no initialize to replay". The bridge now answers the probe with "method not found" and lets the normal connection decide, so Claude lists the server's own tools again.

## [0.1.7] - 2026-12-02

- **Sign-in to servers like OPS**: a server that publishes its sign-in settings the standard way under a path (for example `https://host/.well-known/oauth-authorization-server/mcp-oauth`) or only accepts clients with a secret used to stop before the browser opened, so the user never saw a sign-in page. The manager now finds those settings, registers with a secret when the server requires one, and sends it when it finishes the sign-in. Servers that signed in before keep working the same way.

## [0.1.6] - 2026-12-01

- **MCP marketplace**: the manager page opens on **Browse MCP servers**. A **Recommended** list sits at the top and public services such as DeepWiki, Notion and GitHub below; each has an Install button, and anything not listed goes through **Custom install**. **Installed MCP servers** shows every server as working, needing a sign-in, or having a problem, from a self-check that runs when the page opens. The recommended list is kept outside this repository and can change without a new release.

## [0.1.5] - 2026-12-01

- **An old download opens the latest page**: a user who keeps the downloaded app in Applications (or an old `.exe` on the Desktop) and opens it later used to see the page of the version they downloaded, without the version number or the Update button, even after Claude's copy had updated itself. Opening an older copy now starts the installed, newer copy instead, so the page always shows the latest version. If the installed copy does not open a page within a few seconds, the older copy opens its own page as before. Copies downloaded before this release still open their own old page once more; downloading the app again fixes that.

## [0.1.4] - 2026-12-01

- **Files on this computer for remote tools**: a remote server cannot read the user's files, so a tool can now mark a parameter with `"x-local-file": true`. When Claude calls that tool with a file name or path, the bridge reads the file and sends its name, type and contents instead; the path never reaches the server. A bare name such as `quote.xlsx` is found in Downloads, Desktop or Documents; a file anywhere else, such as a Google Drive folder, is read from its full path. Only document and image files are read, up to 20 MB (a tool may ask for up to 50 MB); nothing in a folder whose name starts with a dot, such as `~/.ssh`, even through a link, and never a network path typed as `\\server\share`.

## [0.1.3] - 2026-12-01

- **Version and update button**: the manager page shows the installed version under the title (for example `v0.1.1`). When a newer release is out, an Update button appears next to it; pressing it installs the release and the page offers to restart Claude. Opening the page no longer installs an update by itself; Claude's background updates once a day are unchanged.
- **Repository**: `.gitignore` again ignores internal design notes, `node_modules/`, build output and logs (the Rust rewrite had cut it down to `target/` only, so the pre-push privacy scan blocked every push).
- **Profile picker reads the email again**: newer Claude builds no longer keep the signed-in email in Local Storage (`ajs_user_traits`), so the picker had fallen back to showing a folder name. It now also reads the email from the profile's IndexedDB, where the current build stores the signed-in user, and shows that email again.
- **Docs**: `RELEASING.md` — maintainer handoff for signing and publishing a release on the key machine.

## [0.1.2] - 2026-12-01

- **Rust rewrite**: the program is rewritten in Rust so each platform ships a single native binary of about 1 MB (macOS 0.93 MB, Windows 0.98 MB, Linux 1.09 MB), down from the ~40–115 MB Bun build, with the same features and install locations. Windows builds with the GNU toolchain (no Visual Studio); every platform's binary is built by that platform's own toolchain on GitHub Actions. Self-contained LevelDB, Snappy, JSONC-preserving config edits, Streamable-HTTP/SSE bridge and OAuth are reimplemented without heavy dependencies.
- **Release pipeline**: a GitHub Actions `Release` workflow builds the Windows exe and packages the macOS `.app` (ad-hoc signed, zipped), then opens a draft release with the binaries and `SHA256SUMS`; `scripts/sign-release.mjs` signs it locally with the release key and publishes. The macOS self-install now copies the whole `.app` bundle, not just the binary.
- **Self-check**: the manager page can confirm, on demand and right after an install, that the program is in place, the config this Claude reads holds the entries, and each remote server connects or clearly needs a sign-in.
- **CI**: all three OSes build on every push and PR, but the macOS job is non-blocking (`continue-on-error`), since GitHub frequently cannot allocate a macOS runner and queue-cancels it; a missing or failing macOS runner no longer fails the run or blocks a merge, while Linux and Windows must pass.
- **Bridge reconnects when the remote forgets its session (#1)**: a stateful Streamable-HTTP server that restarts or expires its session answers 404 to later requests. The bridge now detects a 404 on a request that carried a session id, opens a fresh session by replaying the stored `initialize` (dropping that response) and `notifications/initialized`, and retries the original request once, so tools keep working without restarting Claude.
- **Bridge stays up when a server cannot connect (#5)**: instead of exiting (which made Claude report the server as not installed), the bridge answers `initialize` and `tools/list` itself with a single `connection_status` tool whose description says why — server down, sign-in needed, sign-in redirect rejected, or network error. Calling the tool retries; once it connects the bridge switches to forwarding and sends `notifications/tools/list_changed`.
- **Homepage**: https://miou1107.github.io/claude-mcp-manager/ introduces the app in English and Traditional Chinese, with download links and first-launch steps.

## [0.1.1] - 2026-11-30

- **Profile picker**: with several Claude accounts on one computer, the picker lists each profile by the email it is signed in with, instead of a folder name such as Claude_Profile2. A profile that is not signed in still shows its folder name.

## [0.1.0] - 2026-11-30

First release.

- **Manager page**: opening the app shows a page in the browser listing the MCP servers Claude Desktop
  will load and the installed desktop extensions, for each Claude profile on the computer. Remote MCP
  servers are added with a name and a URL, and can be edited or deleted; other entries can be deleted.
- **Restart Claude**: after a change, the green bar offers to restart Claude, after a confirmation.
  With several Claude accounts on one Mac, Claude reopens with the account that was open.
- **Remote servers in Claude**: each URL entry appears in Claude with the remote server's tools,
  including servers that ask you to sign in once in the browser.
- **Automatic updates**: new versions install themselves in the background, only when the release is
  signed by the maintainer's key.
- **English and Traditional Chinese**: the page follows the browser language.
- **App icon**: the macOS app and the manager page's browser tab show the Claude MCP Manager logo.
