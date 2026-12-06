## 1. Relay

- [ ] 1.1 `POST /ping`: validate, hash the ID, upsert first/last day, version, OS; no IP stored
- [ ] 1.2 Limits: pings per address per hour, cap on distinct IDs; data saved to `DATA_DIR`
- [ ] 1.3 `GET /stats?key=`: totals, last 7 days, by OS and version; 404 without the key
- [ ] 1.4 Tests

## 2. Manager

- [ ] 2.1 `rust/count.rs`: install ID, opt-out checks, ping URL from the report URL, daily marker
- [ ] 2.2 Send in the background when the manager window opens
- [ ] 2.3 Unit tests

## 3. Wrap-up

- [ ] 3.1 README (both languages), home pages, CHANGELOG, FILELIST
- [ ] 3.2 Deploy the relay with `STATS_KEY`, send a test ping, open the count page
