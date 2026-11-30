// Claude MCP Manager: one executable, two modes.
//   (no arguments)  the manager page: install self, start the local page, open the browser
//   bridge <url>    stdio MCP server that forwards to a remote MCP server (started by Claude)
import { runBridge } from "./bridge.js";
import { installDir, installedExecutable, installedBundle } from "./platform.js";
import { checkForUpdate, shouldCheck, cleanupOld } from "./updater.js";
import { VERSION } from "./version.js";
import { log } from "./util.js";

const args = process.argv.slice(2).filter((a) => !a.startsWith("-psn_"));

if (args[0] === "bridge") {
  const dir = installDir();
  cleanupOld(dir);
  await runBridge(args[1], {
    installDir: dir,
    // Claude starts the bridge every time it opens, so this is how people who never reopen the
    // page get updates. Runs only after the connection is up, at most once a day.
    onConnected: () => {
      if (process.env.CMM_NO_UPDATE || !shouldCheck(dir)) return;
      checkForUpdate({ currentVersion: VERSION, installDir: dir, exe: installedExecutable(), bundle: installedBundle() })
        .then((r) => log("bridge", "update check:", JSON.stringify(r)))
        .catch(() => {});
    },
  });
} else {
  const { runManager } = await import("./manager.js");
  await runManager();
}
