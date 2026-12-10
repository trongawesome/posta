# Posta's sign-in page

LinkedIn, Facebook and Instagram do not accept `http://127.0.0.1` redirect addresses, so they can't send the browser straight back to the Posta app. They redirect to this page instead. The page sends the browser on to the Posta app on the same computer.

How it works:

1. Posta starts a listener on `127.0.0.1` on a free port and puts the port at the end of `state` (`<random>.<port>`).
2. The platform redirects to this page with `?code=...&state=...`.
3. The page reads the port from the last `.`-separated part of `state`, checks it is a number from 1024 to 65535, and redirects to `http://127.0.0.1:<port>/callback?<the same query>`.
4. If that fails (Posta closed, another device), the page shows its own address so it can be pasted into Posta. When the browser shows an error page for `127.0.0.1` instead, the address in its address bar works too: Posta reads `code` and `state` from either.

The page sends nothing anywhere else and stores nothing. It is two static files with no dependencies: `index.html` and its script `relay.js` (separate, so a Content-Security-Policy can forbid inline scripts).

## Where it is served

Posta's built-in address is `https://posta.undivided.app/oauth/` (`oauth::DEFAULT_SIGN_IN_PAGE_URL`). The domain is temporary. That exact address, with the trailing slash, is what users register as the redirect URL with each platform.

To use another address, set it in Posta (`Posta::set_sign_in_page_url`) or with the `POSTA_OAUTH_BOUNCE_URL` environment variable. A saved or environment value that is empty turns the page off: those platforms then show that sign-in is not set up.

## Hosting it

Any static HTTPS host works. Serve `index.html` as the index of the folder whose address you register, so `https://<host>/oauth/` returns it:

- Put the files at `oauth/index.html` and `oauth/relay.js` on the host.
- Send these headers for everything under `/oauth/` (`site/_headers` does it on Cloudflare): `Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`, `Cache-Control: no-store`, `Referrer-Policy: no-referrer`, `X-Content-Type-Options: nosniff`.
- Use HTTPS. Platforms refuse plain `http://` redirect addresses.
- Do not redirect `/oauth/` to another address. The platform compares the address exactly, and a redirect may drop the query string.
- Keep the query string in logs out of reach or turn request logging off: it carries a one-time sign-in code. The code is useless without the app secret, which stays on the user's computer.

This page is not deployed by the code in this repository.
