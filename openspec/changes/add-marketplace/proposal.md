## Why

On 2026-12-01 the owner opened the manager page and expected the marketplace prototype he had been
shown earlier that day (`docs/prototype/marketplace.html`): browse ready-made MCP servers and install
one with a button. The shipped page still only had "Add MCP" with a name and URL. He asked to build the
prototype into the program.

The prototype's "Recommended" cards point at company servers. This repository is public and the
pre-push privacy scan blocks company addresses, so the owner chose (2026-12-01) to keep that list on a
company web page that the program reads, accepting that the downloaded program carries the list's
address.

## What Changes

- The page follows the marketplace prototype: a side rail (profile, Browse / Installed, version and
  update button), a **Browse MCP servers** view with a search box, **Recommended** cards, a
  **Custom install** row and **Other services**, and an **Installed MCP servers** view with a status for
  each server, Edit / Remove, and the built-in extensions.
- Recommended servers come from a JSON list fetched when the page starts. Its address is given at build
  time (`CMM_CATALOG_URL`, a repository secret in the release workflow). Items without an `https://`
  URL are not shown; a missing or unreadable list shows no recommendations.
- Other services (DeepWiki, Notion, GitHub, Linear, Figma, Sentry) are built into the page.
- The self-check runs when the page opens and after each install; each result carries a state
  (`ok`, `needs_signin`, `error`) that the page shows on every row.
- Custom install needs a name and an `https://` URL, as in the prototype.

## Capabilities

### Modified Capabilities
- `manager-page`: browse and install listed servers, see each installed server's status.

## Impact

- `rust/catalog.rs` (new): list address, fetch, sanitising.
- `rust/server.rs`: `GET /api/catalog`; `rust/manager.rs`: fetch on a worker thread at start.
- `rust/selfcheck.rs`: `state` on each check.
- `src/ui/index.html`: new layout, CSS from the prototype (without its web-font import).
- `.github/workflows/release.yml`: passes the secret to `cargo build`.
- `docs/prototype/marketplace.html`: committed with example sample data; the UI tests compare the page
  against it.
