# Posta website

Static pages for Posta: what it is, the privacy policy and terms that platform developer apps (X, LinkedIn, Meta, TikTok) ask for, the sign-in return page, and the app logo. Plain HTML and CSS: no build step, no JavaScript (except the sign-in return page's one script), no web fonts, no analytics, and no requests to other hosts.

Current address: `https://posta.undivided.app` (temporary).

## Structure

| Path | Served at | What it is |
|---|---|---|
| `index.html` | `/` | What Posta is, status, local-first, own keys, licence |
| `privacy/index.html` | `/privacy/` | Privacy policy (draft, not reviewed by a lawyer) |
| `terms/index.html` | `/terms/` | Terms of use (draft, not reviewed by a lawyer) |
| `oauth/index.html`, `oauth/relay.js` | `/oauth/` | The sign-in return page and its script: copies of `docs/bounce/index.html` and `relay.js` (see below) |
| `_headers` | (not served) | Response headers for `/oauth/*` (Cloudflare reads this file; see below) |
| `source/index.html` | `/source/` | Where the source code will be. The repository is not public yet, so the page says so; when it is, its address goes here and nowhere else |
| `404.html` | any missing page | Not-found page |
| `style.css` | `/style.css` | The one stylesheet |
| `assets/calendar.png`, `assets/connect-x.png` | | Screenshots, resized from `apps/desktop/screenshots/v2-calendar.png` and `v2-setup-x.png` (sample data) |
| `logo.svg` | `/logo.svg` | The logo, master file |
| `logo-1024.png`, `logo-512.png` | | Logo exports for developer app forms |
| `favicon.svg`, `favicon.ico`, `apple-touch-icon.png` | | Browser icons (`.ico` holds 16, 32, 48 and 64 px) |

All links between pages are root-relative (`/privacy/`), so the site must be served from the root of its domain. No page contains the site's own domain.

The logo files were generated with Python and Pillow from one geometry: the SVG is written as text and the PNGs are drawn at 4096 px and downscaled. The script is not part of the site; to redraw, edit `logo.svg` and export it with any SVG tool at 1024, 512 and 180 px.

## Filled-in values

The contact address (`mailto:` link and its text, in `privacy/index.html` and `terms/index.html`) is filled in: Meta, TikTok and LinkedIn reviewers look for a contact on the privacy policy, so it is written on the page itself.

The repository address (`https://github.com/trongawesome/posta`, public since 2026-12-10) is written in `source/index.html` only; every other page links to `/source/`. If the repository moves, change it there.

```sh
grep -rn '{{' site --include=*.html   # prints nothing
```

### The site's address

The domain (`posta.undivided.app`) is not written in any page; it appears only in this README, in `cloudflare.config.ts`, and in the app (`DEFAULT_SIGN_IN_PAGE_URL` in `crates/posta-core/src/oauth.rs`, `POSTA_SITE` in `apps/desktop/src/lib/guides.ts`, which fills the website, privacy and terms addresses on the setup screen). To move the site, deploy the same files on the new domain and update the addresses wherever they are registered: in each developer app (website, privacy policy, terms of service, redirect URL) and in Posta's sign-in page setting (`POSTA_OAUTH_BOUNCE_URL`, or the value saved in the app), which must be the new `https://<domain>/oauth/` address.

## The sign-in return page (`/oauth/`)

LinkedIn, Facebook, Instagram (both methods) and Threads only redirect to `https://` addresses after sign-in. Posta's core sends them to this page, which must forward the browser, with the same query string, to `http://127.0.0.1:<port>/callback` on the user's computer, where `<port>` is the last `.`-separated part of `state` (`crates/posta-core/src/oauth.rs`, `RedirectStyle::Bounce`).

The forwarding page is maintained at `docs/bounce/index.html`; `site/oauth/index.html` is a copy of it, live since 2026-12-10 (sign-ins to Facebook, Instagram through Facebook, LinkedIn and Threads went through it). After changing the page, copy it again:

```sh
cp docs/bounce/index.html docs/bounce/relay.js site/oauth/
```

Then check that the page still stores nothing and sends the code only to `127.0.0.1`, because the privacy policy says so ("The sign-in return page" section). If that page loads anything from another host, the privacy policy and this README's "no requests to other hosts" must be updated.

### Headers for `/oauth/`

The page's address carries a one-time sign-in code, so `_headers` gives every response under `/oauth/` these headers (Cloudflare Workers static assets and Cloudflare Pages read `_headers` from the deployed folder; on another host, set the same headers there):

- `Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`: the script is the separate file `relay.js` (no inline script), the page loads nothing else, and no other site can frame it.
- `Cache-Control: no-store`, `Referrer-Policy: no-referrer`, `X-Content-Type-Options: nosniff`.

To check locally before a deploy, serve the folder with the same static-assets runtime and look at the headers, then open the page with a made-up query and watch it forward (nothing listens, so it shows the fallback after 4 seconds, and the browser console shows no CSP error):

```sh
cd site
npx wrangler dev --assets . --port 8787          # or: cf dev
curl -sI 'http://127.0.0.1:8787/oauth/?code=x&state=abc.50000'
# open http://127.0.0.1:8787/oauth/?code=x&state=abc.50000 in a browser
```

After a deploy, `curl -sI 'https://<domain>/oauth/?state=a.1'` shows the same headers.

## Preview locally

```sh
cd site
python3 -m http.server 8787 --bind 127.0.0.1
```

Open http://127.0.0.1:8787/. Python's server does not use `404.html`; static hosts do. Stop the server with Ctrl-C.

## Deploy

The site is a folder of static files. Any static host works; upload the contents of `site/` (except this README, which is harmless if uploaded) to the root of the domain.

Before each deploy:

1. Check that `site/oauth/index.html` matches `docs/bounce/index.html` (`diff docs/bounce/index.html site/oauth/index.html && diff docs/bounce/relay.js site/oauth/relay.js` prints nothing).
2. If the repository has become public, add its address to `source/index.html` (see "Filled-in values").
3. If Posta's handling of data changed, update `privacy/index.html` and its "Last updated" date.

### Cloudflare with the cf CLI

`cloudflare.config.ts` in this folder names the worker (`posta-site`) and the domain (`posta.undivided.app`). Deploy with the `cf` CLI from this folder: `cf deploy .`

### Cloudflare Workers static assets with Wrangler

Alternatively, create a `wrangler.jsonc` next to (not inside) the folder you deploy, for example in a deploy-only copy:

```jsonc
{
  "name": "posta-site",
  "compatibility_date": "2026-12-01",
  "assets": {
    "directory": "./site",
    "not_found_handling": "404-page",
    "html_handling": "auto-trailing-slash"
  }
}
```

Then `npx wrangler deploy` and attach the custom domain in the Cloudflare dashboard (Workers, the worker, Settings, Domains and routes). `auto-trailing-slash` serves `privacy/index.html` at `/privacy/`.

### Cloudflare Pages, Netlify, GitHub Pages

Point the project at the `site/` folder with no build command and no output transform. All three serve `index.html` for folder paths and `404.html` for missing pages.

## Keeping the privacy policy true

The privacy policy was written against the code on 2026-12-10. Re-check it when any of these change:

- the permissions each provider requests: the `SCOPES` constants and sign-in choices (`optional_scopes`) in `crates/posta-core/src/providers/{x,linkedin,facebook,instagram,instagram_facebook,threads,tiktok}.rs`;
- the hosts the core contacts (`crates/posta-core/src/providers/`, `media_host.rs`);
- where data is stored (`crates/posta-core/src/lib.rs` `default_data_dir`, `db.rs`, `secrets.rs`);
- anything that adds a network call to a host the user did not connect (update checks, crash reports, telemetry), which the policy currently says does not exist.
