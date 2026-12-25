# Claude MCP Manager

Install MCP servers in Claude Desktop from a marketplace page, or add any remote server with a name and a URL.

Homepage: https://miou1107.github.io/claude-mcp-manager/

![The MCP marketplace: a recommended list at the top and public services such as DeepWiki, Notion and GitHub below, each with an Install button](docs/assets/screens/en-market.png)

If your Claude account has no permission to install MCP servers, Claude Desktop still loads the
servers listed in `claude_desktop_config.json`, so this small program edits that file for you and
connects each URL through a local bridge. It opens its own window (with the program's icon on the
taskbar or Dock) where you can list, add, edit and delete MCP servers.

## Install

**macOS** (Apple Silicon; Intel Macs are not supported yet): press Command + Space, type "Terminal"
and press Enter, then paste this command and press Enter:

```bash
curl -fsSL https://miou1107.github.io/claude-mcp-manager/install.sh | bash
```

**Windows 10/11** (64-bit): press the Windows key, type "PowerShell" and press Enter, then paste
this command and press Enter:

```powershell
irm https://miou1107.github.io/claude-mcp-manager/install.ps1 | iex
```

When the **Installed** window appears, click **Open page** and the manager opens in its own window.
The installer also prints that it is done and you can close the terminal window; to open the manager
again later, use the Start menu (Windows) or the Applications folder / Launchpad (macOS).
The command downloads the latest release, checks it against the release's `SHA256SUMS` and opens it.
The program then installs itself into a fixed folder in your user account:

- macOS: `~/Library/Application Support/claude-mcp-manager/` (the app itself goes to `~/Applications`)
- Windows: `%LOCALAPPDATA%\claude-mcp-manager\` (and "Claude MCP Manager" is added to the Start menu)

## Using it

1. Open the app. The first time, an **Installed** window says the manager window will open next;
   click **Open page**. The page starts with three steps: install, reopen Claude, use it in a chat.
2. **Browse MCP servers** lists ready-made servers: a **Recommended** list at the top and other public
   services below. Click **Install** next to one. For a server that is not listed, click
   **Custom install** and enter a name and its `https://` URL.
3. Click **Restart Claude** in the banner. Claude asks before closing; conversations in progress
   are interrupted. The page closes Claude and opens it again; if Claude does not close or does not
   reopen, the banner says to open Claude yourself.
4. If the server needs a sign-in, installing it opens its sign-in page once. If you close that page,
   the server shows **Sign in**; click it to open the page again. While it reads **Signing in**, click
   it to cancel; a sign-in not finished within 2 minutes ends by itself. When a sign-in can no longer be
   renewed, Claude asks in the chat whether to sign in again and opens the page only if you say yes.
   A sign-in is renewed in the background before it runs out. To find where a server keeps its
   sign-in settings, the manager asks the server first, so servers that keep them under their own
   path (such as `https://host/app/.well-known/...`) work too.
5. If the server needs an API Key, it shows **Enter Key**. Click it, paste the Key and click **OK**.
   The page checks the Key with the server first; a Key the server refuses is not saved and the dialog
   says **Key invalid**. The Key is kept in the macOS Keychain or the Windows Credential Manager, never
   in Claude's config file, and is deleted when you remove the server. Until a Key is entered, Claude
   answers that the Key has not been entered and to enter it in the MCP manager.

Opening the program again while its window is open brings that window to the front. Closing the
window ends the program (an update in progress finishes first). Documentation links and sign-in pages
open in your browser. If the window cannot start (on Windows it needs the WebView2 runtime, which
Windows 11 includes), the page opens in your browser as before.

When you are done, close the window. If the page opened in the browser instead, close the tab; the
program stops on its own a few minutes later.

![Installed MCP servers: DeepWiki marked OK, Notion marked Needs sign-in](docs/assets/screens/en-installed.png)

- **My Claude account**: one entry per Claude data folder that Claude has opened (account switchers
  keep several), shown by the email that folder is signed in with now. The email is read from Claude's own files on this computer and
  is never sent anywhere.
- **Installed MCP servers**: each server shows whether it works, its sign-in (**Sign in**, **Signing in**,
  **Signed in**), its Key (**Enter Key**, **Key invalid**), or a problem
  (the page runs a self-check when it opens and shows **Checking** until it answers, on the
  marketplace too; **Self-check** runs it again). URL entries can be edited;
  other entries (local programs) can only be removed, and their commands are never shown.
- **Built-in Claude extensions**: read-only list of installed desktop extensions.
- **Recommended**: the list is a JSON file kept outside this repository, so its owner can add or remove
  servers without a new release. Release builds read its address from the `CMM_CATALOG_URL` secret at
  build time; a build without it, or a list that cannot be fetched, shows no recommendations. Each item
  needs `name` and an `https://` `url`; `id`, `docs`, `icon`, `needsSignIn`, `apiKey` and
  `desc.zh` / `desc.en` are optional, and items without a URL are not shown. A card can also say what
  the server is for in more detail: `desc` (at most 120 characters) wraps onto several lines,
  `ask.zh` / `ask.en` list up to three sample questions of at most 60 characters each, `guide` is
  an `https://` page that explains how to use the server in Claude (shown as a **How to use** link
  in place of the small website link), and `logo` is a small PNG or
  SVG picture given as a `data:image/png;base64,` or `data:image/svg+xml;base64,` address of at most
  60,000 characters; a logo is shown as it is, with no plate behind it, so it needs its own
  background to stay visible in both light and dark mode. `apiKey` says where the
  server expects the Key: `{"in": "bearer"}`, `{"in": "header", "name": "X-Api-Key"}` or
  `{"in": "query", "name": "key"}`, plus an optional `https://` `signup` page where people get one.
- **Other third-party services**: a public list in this repository, `docs/catalog/third-party.json`,
  served on GitHub Pages and read each time the page opens, grouped by category (Work, Design &
  content, Look up, Developer tools, Sales & payments, Other). A weekly workflow rebuilds it from the
  open-source [awesome-remote-mcp-servers](https://github.com/jaw9c/awesome-remote-mcp-servers) list
  with `node scripts/update-third-party.mjs`, keeping only servers that answer over Streamable HTTP and
  either need no sign-in or let this program register for one. Categories, descriptions and exclusions
  are in `scripts/third-party-overrides.json`. When the list cannot be fetched the page shows a short
  built-in one. **Custom install** is at the bottom of the page.
- **Report a problem** (under the side panel): sends what you type to the maintainer, who receives it
  as a GitHub issue together with the operating system, the app version, the installed server names,
  the self-check results, the end of the program's log and, for each installed server, the end of
  Claude's own log for it (when Claude started it, timed out or saw it close; the messages themselves,
  which can hold your data, are left out). Every field in the form is optional: a report with no
  description still carries these details. Account emails are not sent; the only email in a report is
  one you type into the optional email box, sent as typed so the maintainer can reply. Every web
  address is cut down to its host name, and your home folder is shown as `~`. The log itself stays in `logs/` under the install
  folder. Builds made without a report address hide the button. The log records every install, edit, removal and Claude
  restart made from the page, and every sign-in and sign-in renewal, by server name and host name only.
  Up to 3 screenshots can go with a report: paste one (Ctrl+V, ⌘V on macOS), drag it in, or choose an
  image file. Each is shrunk to at most 1920 px on its longer side, and the relay stores it in the
  private reports repository, so only people who can read that repository see it.
- **Install count**: on the first open of each day, the manager sends the maintainer's relay a random
  install ID (made on the first open and kept in `install-id` in the install folder), the app version
  and the operating system, so the maintainer can see how many computers use it. Nothing else is sent:
  no account, no server names, no files. The relay keeps a hash of the ID and no IP address. To turn
  it off, set the environment variable `CMM_NO_COUNT=1`, or create an empty file named `no-count` in
  the install folder (`~/Library/Application Support/claude-mcp-manager` on macOS,
  `%LOCALAPPDATA%\claude-mcp-manager` on Windows). Builds made without a report address send nothing.
- Account connectors (Gmail, Drive, custom connectors) live on your Claude account, not on this
  computer; manage them in Claude Settings > Connectors.

## How it works

One executable, two modes:

- No arguments: the manager page on `127.0.0.1`, protected by a per-session token and a Host-header
  check.
- `bridge <url> [--profile=<id>]`: what Claude starts for each URL entry. The profile id tells the
  Claude accounts on one computer apart, so each signs in to a server on its own. It is a stdio MCP server that forwards every
  message to the remote server over Streamable HTTP (falling back to SSE). When the server requires
  OAuth it registers a client, opens the browser, receives the code on a `127.0.0.1` callback (one
  fixed port per server address, the same for every account, because some servers only accept
  return addresses they already know) and
  stores the tokens under the install folder (`auth/`, file mode 600). When the server refuses an expired
  token, the bridge first renews it with the stored refresh token and opens the browser only if that fails.
  With no refresh token stored, Claude is told at once that the sign-in has expired, unless another Claude
  window is signing in to the same server; then the bridge waits for that sign-in.
- For servers known to answer on port 8443 as on 443 (OPS; the list comes from `CMM_ALT_PORT_HOSTS` at build time), when no secure
  connection can be set up on 443 and one can on 8443 (a company firewall blocks OPS this way, sometimes by
  opening the connection and cutting it as soon as the secure connection starts), the manager connects on 8443 and keeps the
  address unchanged, so TLS, the Host header, the sign-in settings and the tokens still name the server as
  usual. Both ports are checked at once, for at most 3 seconds; the choice is kept for 10 minutes and dropped
  as soon as a request fails. Other servers are not checked. The browser sign-in page is opened by the server
  itself, so on such a network the first sign-in has to happen on another network.

### Files on this computer

A remote server cannot read files on the user's computer. A tool can ask the bridge to do it by
marking a string parameter in its input schema:

```json
"file_path": { "type": "string", "x-local-file": true, "x-max-bytes": 20971520 }
```

When Claude calls that tool, the bridge reads the file and sends its contents in place of the path;
the path itself never reaches the server. A parameter named `<x>_path` is sent as `<x>`, any other
name keeps its name:

```json
"file": { "name": "quote.xlsx", "mime_type": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "size": 18342, "content_base64": "..." }
```

- The value may be a full path in any folder (a Google Drive or Dropbox folder, a project folder),
  `~/...`, a path under the home folder, or a bare file name, which is looked up in Downloads, Desktop
  and Documents, in that order.
- A file the user drags into Claude reaches the tool under Claude's name for it, such as
  `/mnt/user-data/uploads/a40db368-quote.xlsx`. When that name is not found, the bridge looks up the
  original name, `quote.xlsx`, in Downloads, Desktop and Documents, and sends the most recently
  changed one if more than one folder has it.
- Because the server decides which parameters are marked, the bridge never reads a file in a folder
  whose name starts with a dot, such as `~/.ssh`, judged after following links, and never looks up a network path typed as
  `\\server\share`.
- Only document and image files are read (Office, OpenDocument, PDF, CSV, text, Markdown, PNG, JPEG,
  GIF, WebP, HEIC).
- `x-max-bytes` is optional; the default limit is 20 MB and no tool can raise it above 50 MB.
- A missing, refused or oversized file is answered to Claude as a tool error and is not sent.
- For server authors: do not list the marked parameter as `required`, and declare the parameter the
  contents arrive in (`file` above) in the schema, or a server that validates arguments against its
  own schema will reject or drop it. Two marked parameters must not map to the same name.

An entry written by this tool looks like:

```json
"weather": { "command": "<install folder>/claude-mcp-manager", "args": ["bridge", "https://weather.example/mcp"] }
```

Every change backs up the config file first (`claude_desktop_config.backup-<time>.json`) and edits
only the text of that one entry, so Claude's own settings and the formatting of other entries stay
exactly as they were. A config file that is not valid JSON is never written.

## Updates

The manager page shows the installed version under its title. When this repository's latest GitHub
Release is newer, an **Update** button appears next to it; pressing it installs the release, and the
page then says **MCP Manager updated to v…** with a **Reopen** button, which closes the manager and opens
the newly installed version. The page shows the same message when a bridge updated the installed copy
in the background while the page was open (it looks once a minute). Opening the page never installs
anything by itself.

Bridges started by Claude also check at most once an hour (also while Claude stays open) and install a
newer version in the background.
The copy the install command put in `~/Applications` (macOS) or your temp folder (Windows) is not replaced; when you open it later and the installed copy is newer, it
opens the installed copy's page instead, so you always see the latest version.
Either way, a release is installed in place only when:

1. `SHA256SUMS` carries a valid Ed25519 signature from the release key (the public key is compiled in,
   the private key never touches GitHub),
2. the version written inside that signed list matches the release, and
3. the downloaded file matches its SHA-256 in that list.

Otherwise nothing changes. The install path never changes, so existing entries keep working.

## Development

```bash
npm install
npm test            # unit and integration tests (fake MCP servers, fake OAuth, fake GitHub)
npm start           # run the manager page from source
npm run build       # dist/: macOS .app zip, Windows .exe, SHA256SUMS
```

Test the bridge against a built binary:

```bash
CMM_BRIDGE_BIN="$PWD/dist/Claude MCP Manager.app/Contents/MacOS/claude-mcp-manager" node --test test/bridge.test.js
```

Environment variables for tests only: `CMM_TEST_CONFIG_DIR`, `CMM_TEST_INSTALL_DIR`,
`CMM_TEST_BROWSER`, `CMM_TEST_APP_NAME`, `CMM_NO_BROWSER`, `CMM_NO_UPDATE`, `CMM_NO_NOTICE`
(no Installed window), `CMM_REPORT_URL` (relay address, `http://127.0.0.1` allowed),
`CMM_NO_COUNT` (no install count). A test install (`CMM_TEST_INSTALL_DIR`) is counted only when
`CMM_REPORT_URL` is also given at run time.
`CMM_NO_BROWSER` and `CMM_TEST_BROWSER` also turn off the window.

The window is built for macOS and for Windows with the MSVC toolchain (releases and CI), which links
WebView2's loader into the program. A Windows build with the GNU toolchain opens the browser instead;
to try the window with it, build with `CMM_GNU_WINDOW=1` and put `WebView2Loader.dll` (from the
`webview2-com-sys` crate's `x64` folder) next to the program.

Problem-report relay (maintainer): run `relay/` on a host with HTTPS in front of it, then set the
`CMM_REPORT_URL` secret to its `/report` address.

```bash
cd relay
export GITHUB_TOKEN=<token with Issues and Contents write> REPO=<owner/name>
docker compose build --no-cache relay && docker compose up -d --force-recreate relay   # listens on 127.0.0.1:8787
```

Without Docker, `node relay/server.mjs` with the same variables works too; it listens on 127.0.0.1
unless `HOST` says otherwise, so only the HTTPS proxy on the same host can reach it. The token needs
Contents: read and write on `REPO` to store screenshots under `screenshots/`; without it the issue is
still filed and says why the screenshots are missing.
The relay also keeps the install count in `DATA_DIR/installs.json` (default `./data`; `/data` on a
Docker volume in `compose.yaml`). Set `STATS_KEY` to a long random string to see it at
`/stats?key=<STATS_KEY>` behind the same proxy; without `STATS_KEY` that page does not exist.
`PING_PER_IP_HOUR` (default 30, counted per /64 for IPv6), `NEW_INSTALLS_PER_DAY` (default 2000) and
`MAX_INSTALLS` (default 50000) bound what one address, one day and the whole count can add; a full count
makes room by dropping computers not seen for 90 days.
Update the relay before releasing an app version that sends screenshots: a relay older than 0.1.19
refuses a report with screenshots as too large.

Releasing (maintainer, on the machine that holds the signing key):

```bash
node scripts/release-keygen.mjs   # once; writes src/release-key.js
node scripts/release.mjs          # test, privacy scan, build, sign, tag, upload
```

A pre-push hook (`.githooks/pre-push`, enabled with `git config core.hooksPath .githooks`) runs
`scripts/privacy-scan.mjs`, which refuses a push containing the maintainer's personal or company
details. Tests and examples use fake names and hosts only.

## License

MIT

## 中文說明

Claude MCP Manager 讓 Claude 桌面版從 MCP 市集一鍵安裝，也能填網址加入其他遠端 MCP，沒有安裝 MCP 的權限也能使用。介紹頁：https://miou1107.github.io/claude-mcp-manager/zh-tw/

![MCP 市集畫面：上方是推薦清單，下方是 DeepWiki、Notion、GitHub 等公開服務，每一列都有安裝按鈕](docs/assets/screens/zh-market.png)

1. Mac 按 Command＋空白鍵，輸入「終端機」後按 Enter，貼上這行指令再按 Enter：

   ```bash
   curl -fsSL https://miou1107.github.io/claude-mcp-manager/install.sh | bash
   ```

   Windows 按 Windows 鍵，輸入「PowerShell」後按 Enter，貼上這行指令再按 Enter：

   ```powershell
   irm https://miou1107.github.io/claude-mcp-manager/install.ps1 | iex
   ```

2. 看到「安裝完成」視窗後按「開啟網頁」，管理工具會開啟自己的視窗，工作列上會出現它的圖示。接著在「瀏覽 MCP 市集」找到要用的服務按「安裝」，其他第三方服務可以按分類找，清單每週自動更新；清單裡沒有的服務，捲到最下面按「自訂安裝」填入名稱與網址。最後按「重新啟動 Claude」。
3. 第一次在 Claude 使用需要登入的服務時，瀏覽器會自動打開登入頁。「已安裝的MCP」會標出每個 MCP 是正常、需要登入還是有問題。
4. 遇到問題時，按左側下方的「回報問題」寫下狀況，送出時會附上作業系統、工具版本與錯誤紀錄。

之後有新版會在背景自動更新，不用重新下載。管理工具開著的時候更新好了，上方會出現「MCP 管理工具已更新至 v…」，按「重新開啟」就會換成新版。

管理工具每天第一次開啟時，會回報一次匿名安裝數，只含隨機編號、版本與作業系統。不想回報的話，在安裝資料夾建立名為 no-count 的空白檔案即可。

## Building the Rust binary

The program is written in Rust, so each platform ships a single native binary of about 1 MB.

```bash
cargo build --release   # target/release/claude-mcp-manager[.exe]
cargo test              # config, parsing and bridge tests; on Windows, also checks the program icon
```

- Windows builds use the GNU toolchain, so no Visual Studio is needed. A local Windows build needs
  mingw-w64 on PATH (for `dlltool`), e.g. `winget install BrechtSanders.WinLibs.POSIX.MSVCRT`.
- TLS uses the operating system (schannel on Windows, Security.framework on macOS, OpenSSL on Linux),
  which keeps the binary small.
- Releases are built per platform by `.github/workflows/ci.yml`; the maintainer still signs
  `SHA256SUMS` locally, as the private key never touches GitHub.
