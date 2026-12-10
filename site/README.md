# Posta website

Static pages for Posta: what it is, the privacy policy and terms that platform developer apps (X, LinkedIn, Meta, TikTok) ask for, the sign-in return page, and the app logo. Plain HTML and CSS: no build step, no JavaScript, no web fonts, no analytics, and no requests to other hosts.

Current address: `https://posta.undivided.app` (temporary).

## Structure

| Path | Served at | What it is |
|---|---|---|
| `index.html` | `/` | What Posta is, status, local-first, own keys, licence |
| `privacy/index.html` | `/privacy/` | Privacy policy (draft, not reviewed by a lawyer) |
| `terms/index.html` | `/terms/` | Terms of use (draft, not reviewed by a lawyer) |
| `oauth/index.html` | `/oauth/` | Placeholder. Replaced at deploy time by `docs/bounce/index.html` (see below) |
| `source/index.html` | `/source/` | Link to the source repository. The only page that contains the repository address |
| `404.html` | any missing page | Not-found page |
| `style.css` | `/style.css` | The one stylesheet |
| `assets/calendar.png`, `assets/connect-x.png` | | Screenshots, resized from `apps/desktop/screenshots/v2-calendar.png` and `v2-setup-x.png` (sample data) |
| `logo.svg` | `/logo.svg` | The logo, master file |
| `logo-1024.png`, `logo-512.png` | | Logo exports for developer app forms |
| `favicon.svg`, `favicon.ico`, `apple-touch-icon.png` | | Browser icons (`.ico` holds 16, 32, 48 and 64 px) |

All links between pages are root-relative (`/privacy/`), so the site must be served from the root of its domain. No page contains the site's own domain.

The logo files were generated with Python and Pillow from one geometry: the SVG is written as text and the PNGs are drawn at 4096 px and downscaled. The script is not part of the site; to redraw, edit `logo.svg` and export it with any SVG tool at 1024, 512 and 180 px.

## Placeholders

Two values are not filled in yet. Both are written as `{{name}}` in the HTML.

| Placeholder | Where | Notes |
|---|---|---|
| `{{repo_url}}` | `source/index.html` only (twice: the link and its text) | Every other page links to `/source/`, so this is the one place to change. The repository is private for now |
| `{{contact_email}}` | `privacy/index.html` and `terms/index.html` (twice in each: the `mailto:` link and its text) | Meta, TikTok and LinkedIn reviewers look for a contact on the privacy policy, so it is written on the page itself |

Fill them in before deploying, for example on macOS:

```sh
cd site
sed -i '' 's#{{repo_url}}#https://github.com/OWNER/REPO#g' source/index.html
sed -i '' 's#{{contact_email}}#privacy@example.org#g' privacy/index.html terms/index.html
grep -rn '{{' . --include=*.html   # should print nothing
```

On Linux use `sed -i` without the `''`.

### The site's address

The domain (`posta.undivided.app`) is not written in any page; it appears only in this README. To move the site, deploy the same files on the new domain and update the addresses wherever they are registered: in each developer app (website, privacy policy, terms of service, redirect URL) and in Posta's sign-in page setting (`POSTA_OAUTH_BOUNCE_URL`, or the value saved in the app), which must be the new `https://<domain>/oauth/` address.

## The sign-in return page (`/oauth/`)

LinkedIn, Facebook and Instagram only redirect to `https://` addresses after sign-in. Posta's core sends them to this page, which must forward the browser, with the same query string, to `http://127.0.0.1:<port>/callback` on the user's computer, where `<port>` is the last `.`-separated part of `state` (`crates/posta-core/src/oauth.rs`, `RedirectStyle::Bounce`).

The forwarding page is maintained separately at `docs/bounce/index.html`. `site/oauth/index.html` is only a placeholder. At deploy time:

```sh
cp docs/bounce/index.html site/oauth/index.html
```

Then check that the page still stores nothing and sends the code only to `127.0.0.1`, because the privacy policy says so ("The sign-in return page" section). If that page loads anything from another host, the privacy policy and this README's "no requests to other hosts" must be updated.

## Preview locally

```sh
cd site
python3 -m http.server 8787 --bind 127.0.0.1
```

Open http://127.0.0.1:8787/. Python's server does not use `404.html`; static hosts do. Stop the server with Ctrl-C.

## Deploy

The site is a folder of static files. Any static host works; upload the contents of `site/` (except this README, which is harmless if uploaded) to the root of the domain.

Before each deploy:

1. Fill in the placeholders (above).
2. Copy `docs/bounce/index.html` over `site/oauth/index.html`.
3. If Posta's handling of data changed, update `privacy/index.html` and its "Last updated" date.

### Cloudflare Workers static assets

Create a `wrangler.jsonc` next to (not inside) the folder you deploy, for example in a deploy-only copy:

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

- the permissions each provider requests: the `SCOPES` constants in `crates/posta-core/src/providers/{x,linkedin,facebook,instagram,tiktok}.rs`;
- the hosts the core contacts (`crates/posta-core/src/providers/`, `media_host.rs`);
- where data is stored (`crates/posta-core/src/lib.rs` `default_data_dir`, `db.rs`, `secrets.rs`);
- anything that adds a network call to a host the user did not connect (update checks, crash reports, telemetry), which the policy currently says does not exist.
