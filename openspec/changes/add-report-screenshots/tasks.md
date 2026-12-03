## 1. Page

- [x] 1.1 Screenshot area in the report dialog: paste, drag, choose; thumbnails; limit 3; shrink to 1920 px
- [x] 1.2 `img-src` in the page's CSP for the thumbnails

## 2. Manager

- [x] 2.1 `/api/report` accepts bodies up to 18 MB; other routes keep 64 KB
- [x] 2.2 Check each screenshot and add them after redaction; longer send timeout

## 3. Relay

- [x] 3.1 Accept up to 3 screenshots, check type by their bytes and size
- [x] 3.2 Store them with the Contents API; "Screenshots" section; reason when storing fails
- [x] 3.3 Tests

## 4. Wrap-up

- [x] 4.1 Deploy the relay, send a real report with a screenshot, close the test issue
- [x] 4.2 README, FILELIST, CHANGELOG
