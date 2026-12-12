# Set up a storage bucket for Instagram images

## What this is for

Instagram does not accept image files sent directly. It fetches each image from a public web address. A storage bucket (online file storage you own) gives Posta that address. Posta uploads the image just before posting and deletes it afterwards.

This guide uses Cloudflare R2. Posta also works with other S3-compatible buckets (S3: a common storage standard).

## What you'll be able to do

- Post images to Instagram from Posta.

## What you won't

- Use it without a Cloudflare account and an R2 subscription. Cloudflare's free tier for standard storage is 10 GB-month of storage, 1 million Class A operations (mostly uploads) and 10 million Class B operations (mostly reads) a month, with free data transfer. Cloudflare bills usage above that monthly.

If you would rather skip this setup, "Connect with Posta" will hold images for you for a few minutes. It is coming later and will be part of the paid service.

## Before you start

- A Cloudflare account. Sign up at [dash.cloudflare.com](https://dash.cloudflare.com).
- Posta open on the storage bucket screen.

## Values Posta shows you

None. Everything comes from Cloudflare.

## Steps

1. Sign in to the [Cloudflare dashboard](https://dash.cloudflare.com).
2. Go to **Storage & databases**, then **R2**, then **Overview**.
3. If Cloudflare asks, complete the checkout to add an R2 subscription.
4. Create a bucket. <!-- unverified label: Cloudflare's docs do not name the button --> Name it `posta-media`. Names may use lowercase letters, numbers and hyphens, 3 to 63 characters.
5. Go back to R2 **Overview**. Under **Account Details**, click **Manage** next to **API Tokens**.
6. Click **Create Account API token**.
7. Under **Permissions**, choose **Object Read and Write**.
8. Limit the token to the `posta-media` bucket. <!-- unverified label: the docs describe this option without naming it -->
9. Click **Create Account API token**.
10. Copy the **Access Key ID** and the **Secret Access Key** now. Cloudflare will not show the secret again.
11. Find your Account ID: press Cmd+K (Mac) or Ctrl+K (Windows), type `Copy account ID` and select the result.
12. In Posta, fill in the fields below and click the button to test the bucket. Posta uploads a test file, fetches it and deletes it.

### Optional: a public address

Posta works without this step for most platforms: it hands them a private link that lasts 15 minutes. TikTok photo posts and slideshows do need it, on a domain you own (see the TikTok guide). Otherwise add a public address only if Instagram fails to fetch your images.

1. In **R2**, select your bucket, then **Settings**.
2. Under **Public Development URL**, click **Enable**.
3. Type `allow` and click **Allow**.
4. Copy the address it shows and paste it into Posta's public address field.

Cloudflare says this address "is rate-limited and should only be used for development purposes." If you own a domain on Cloudflare, use **Custom Domains** on the same Settings page instead.

## Copy these into Posta

| From Cloudflare | Posta field |
|---|---|
| `https://` + your Account ID + `.r2.cloudflarestorage.com` | Endpoint |
| `auto` (type it) | Region |
| `posta-media` (your bucket name) | Bucket |
| Access Key ID | Access key ID |
| Secret Access Key | Secret access key |
| Public Development URL (optional) | Public address |

If your bucket is in the EU jurisdiction, the endpoint ends in `.eu.r2.cloudflarestorage.com` instead.

## If something goes wrong

| Problem | Fix |
|---|---|
| "the storage bucket rejected the secret access key" | Copy the Secret Access Key again. If you lost it, create a new token. |
| "the storage bucket refused access" | The token lacks permission. Create a token with Object Read and Write for this bucket. |
| "the storage bucket was not found" | Check the bucket name and that the endpoint contains your own Account ID. |
| "The file's address redirects" | Instagram needs a direct link. Remove the public address, or use the r2.dev address exactly as Cloudflare shows it. |
| The test says the address answered with an error | The public address is wrong or public access is off. Check step 2 of the optional section, or clear the public address field. |

## Sources

- https://developers.cloudflare.com/r2/get-started/
- https://developers.cloudflare.com/r2/buckets/create-buckets/
- https://developers.cloudflare.com/r2/api/tokens/
- https://developers.cloudflare.com/r2/buckets/public-buckets/
- https://developers.cloudflare.com/r2/pricing/
- https://developers.cloudflare.com/fundamentals/account/find-account-and-zone-ids/
- https://developers.facebook.com/docs/instagram-platform/content-publishing (why Instagram needs a public address)
- crates/posta-core/src/media_host.rs (Posta's bucket fields and error messages)
