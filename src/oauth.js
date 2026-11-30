// OAuth for remote MCP servers that require sign-in. Implements the SDK's OAuthClientProvider:
// client registration, tokens and the PKCE verifier are kept per server URL in
// <install dir>/auth/<hash>.json (mode 600); the browser returns the code to a 127.0.0.1 callback.
import fs from "node:fs";
import path from "node:path";
import http from "node:http";
import crypto from "node:crypto";
import { log, openBrowser, writePrivate } from "./util.js";
import { callbackPage } from "./pages.js";

const CALLBACK_PATH = "/oauth/callback";
const WAIT_MS = 5 * 60 * 1000;

export class FileOAuthProvider {
  constructor(serverUrl, installDir) {
    this.serverUrl = serverUrl;
    const hash = crypto.createHash("sha256").update(serverUrl).digest("hex");
    this.file = path.join(installDir, "auth", `${hash.slice(0, 16)}.json`);
    // A fixed port per server keeps the registered redirect URI valid on later starts.
    this.port = 33400 + (parseInt(hash.slice(0, 6), 16) % 1000);
    this.codePromise = null;
  }

  read() {
    try {
      return JSON.parse(fs.readFileSync(this.file, "utf8"));
    } catch {
      return {};
    }
  }

  write(patch) {
    this.store({ ...this.read(), ...patch, serverUrl: this.serverUrl });
  }

  // Temp file then rename: a half-written file must never wipe the registration and tokens.
  store(data) {
    fs.mkdirSync(path.dirname(this.file), { recursive: true });
    const tmp = `${this.file}.tmp-${process.pid}`;
    writePrivate(tmp, JSON.stringify(data, null, 2));
    fs.renameSync(tmp, this.file);
  }

  get redirectUrl() {
    return `http://127.0.0.1:${this.port}${CALLBACK_PATH}`;
  }

  get clientMetadata() {
    return {
      client_name: "Claude MCP Manager",
      redirect_uris: [this.redirectUrl],
      grant_types: ["authorization_code", "refresh_token"],
      response_types: ["code"],
    };
  }

  state() {
    const s = crypto.randomBytes(16).toString("hex");
    this.expectedState = s;
    return s;
  }

  clientInformation() { return this.read().client; }
  saveClientInformation(client) { this.write({ client }); }
  tokens() { return this.read().tokens; }
  saveTokens(tokens) { this.write({ tokens }); }
  saveCodeVerifier(verifier) { this.write({ verifier }); }
  codeVerifier() {
    const v = this.read().verifier;
    if (!v) throw new Error("No PKCE verifier saved");
    return v;
  }
  saveDiscoveryState(discovery) { this.write({ discovery }); }
  discoveryState() { return this.read().discovery; }

  invalidateCredentials(scope) {
    const data = this.read();
    if (scope === "all") { delete data.client; delete data.tokens; delete data.verifier; delete data.discovery; }
    if (scope === "client") delete data.client;
    if (scope === "tokens") delete data.tokens;
    if (scope === "verifier") delete data.verifier;
    if (scope === "discovery") delete data.discovery;
    this.store(data);
  }

  async redirectToAuthorization(authorizationUrl) {
    // The address comes from the remote server: only ever open a web page, never file:, ms-*: etc.
    const u = new URL(authorizationUrl.toString());
    const loopback = ["127.0.0.1", "localhost", "[::1]"].includes(u.hostname);
    if (!(u.protocol === "https:" || (u.protocol === "http:" && loopback))) {
      throw new Error(`Refusing to open a sign-in address with scheme ${u.protocol}`);
    }
    // One sign-in at a time: a second request while one is pending reuses it.
    if (!this.pending) {
      this.codePromise = this.listenForCode();
      this.codePromise.catch(() => {}); // nobody may be waiting on it (e.g. a 401 on a background stream)
      this.pending = true;
      this.codePromise.finally(() => { this.pending = false; }).catch(() => {});
      try {
        await this.listening;
      } catch (e) {
        log("bridge", "cannot receive the sign-in result:", e);
        throw e;
      }
    }
    log("bridge", "opening the browser to sign in");
    if (!(await openBrowser(u.toString()))) {
      log("bridge", "could not open the browser; open this address yourself:", u.toString());
    }
  }

  // True while the browser has not come back yet.
  get signingIn() {
    return Boolean(this.pending);
  }

  // Resolves with the authorization code once the browser comes back.
  waitForCode() {
    if (!this.codePromise) return Promise.reject(new Error("Sign-in was not started"));
    return this.codePromise;
  }

  listenForCode() {
    let resolveListening;
    let rejectListening;
    this.listening = new Promise((res, rej) => { resolveListening = res; rejectListening = rej; });
    this.listening.catch(() => {});
    return new Promise((resolve, reject) => {
      const lang = (h) => (/^zh/i.test(String(h || "")) ? "zh" : "en");
      const server = http.createServer((req, res) => {
        const u = new URL(req.url || "/", "http://127.0.0.1");
        if (u.pathname !== CALLBACK_PATH) { res.writeHead(404).end(); return; }
        const code = u.searchParams.get("code");
        const okState = !this.expectedState || u.searchParams.get("state") === this.expectedState;
        const ok = Boolean(code) && okState;
        res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
        res.end(callbackPage(ok, lang(req.headers["accept-language"])));
        if (!ok) return; // a stray request does not end the wait for the real one
        clearTimeout(timer);
        server.close();
        resolve(code);
      });
      const timer = setTimeout(() => {
        server.close();
        reject(new Error("Sign-in was not completed in time"));
      }, WAIT_MS);
      server.once("error", (e) => { clearTimeout(timer); rejectListening(e); reject(e); });
      server.listen(this.port, "127.0.0.1", () => resolveListening());
    });
  }
}
