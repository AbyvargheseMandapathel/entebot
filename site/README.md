# kochukunj.com

The KochuKunj homepage. Plain HTML, CSS and JavaScript: no build step, no trackers, no third-party requests.

Preview it with `python -m http.server 4173 -d site`, then open http://localhost:4173.
It deploys itself: `.github/workflows/site.yml` runs `wrangler deploy` after CI passes on `main` (it needs the
`CLOUDFLARE_API_TOKEN` repository secret). To publish by hand, run `npx wrangler login` once, then `npx wrangler deploy` in this folder. It is served as static files by a
Cloudflare Worker, set up in `wrangler.jsonc`; `.assetsignore` lists what is not uploaded.

- `faces/` and `logo.svg` are copies of the app's own artwork.
- `og.png` is the link-preview image; the PNG icons are `logo.svg` at fixed sizes.
- `_headers` sets security and caching headers; `404.html` is shown for pages that don't exist.
- `fonts/` holds Baloo Chettan 2 and Anek Malayalam (SIL Open Font License 1.1).
- `og.png` is the 1200×630 link preview image.
