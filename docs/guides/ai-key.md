# Your own AI key

Posta can help you write: improve or shorten a post, fix spelling, change its tone, translate it, write a draft for each platform, or split long text into a thread. For this it uses an AI service with your own account. Posta does not sell AI and takes no cut: you pay the AI company directly for what you use.

No key? A model app on your computer, or Apple Intelligence on a Mac, can write too: see [ai-local.md](ai-local.md).

Written on 2026-12-10 from Anthropic's public pages, without access to a real account. Screen labels may differ slightly.

## What you need

- An Anthropic account (the company that makes Claude). This is a developer account in the Claude Console, separate from a Claude.ai chat subscription: a Claude Pro or Max plan does not include API use.
- A payment method or some prepaid credit in that account.
- About 5 minutes.

## Get a key

1. Go to the Claude Console at <https://console.anthropic.com> and sign up or sign in.
2. Add credit or a payment method under **Billing** (Plans & Billing). Without credit, Posta shows "this account has no credit left".
3. Open **API keys** (<https://console.anthropic.com/settings/keys>) and choose **Create key**. Give it a name you will recognise, such as "Posta on my laptop".
4. Copy the key. It starts with `sk-ant-`. The Console shows it only once; if you lose it, make a new one.

## Put it in Posta

1. In Posta, open **Settings → AI**.
2. Keep **Anthropic (Claude)** selected and paste the key into **Anthropic API key**.
3. Pick a model. **Claude Sonnet 5.5** is a good start for social posts. Haiku is faster and cheaper; Opus and Fable write more carefully and cost more.
4. Press **Test**. Posta sends one tiny message and shows "It works" or says what is wrong.
5. Press **Save**.

Posta keeps the key in your computer's keychain (Keychain on a Mac, Credential Manager on Windows). It is never stored in Posta's database, shown again, or sent anywhere except to Anthropic with your requests.

## What it costs

Anthropic charges per use: a small amount for the text you send and for the text it writes back, measured in "tokens" (a token is roughly three quarters of a word). The price depends on the model you pick. A social post is short, so one rewrite usually costs a fraction of a cent; a thread split of a long article costs a little more.

See the current prices on Anthropic's pricing page: <https://www.anthropic.com/pricing> (look for the API prices). Posta does not show prices because they change.

To stay in control:

- In the Console you can set a monthly spend limit and see what you used.
- Prepaid credit means you can never spend more than you put in.
- Posta sends nothing on its own: only when you press an AI button.

## What is sent, and when

When you press an AI button in the composer, Posta sends the text you are working on (or the part you selected), the names of the platforms and their character limits, and what you asked for (for example "shorten" or "friendly tone"). For "Write a post" it sends the topic, tone and audience you typed. Nothing is sent otherwise: not your other posts, not your channels' passwords or keys.

The suggestion appears beside your text. Your post changes only when you press **Replace**, **Insert below**, **Use this** or **Use this thread**.

Anthropic's own terms and privacy policy apply to what you send. See <https://www.anthropic.com/legal>.

## Other AI services

Choose **OpenAI or another service** in Settings → AI to use any service that works like OpenAI's: OpenAI itself, or a model running on your own computer with Ollama or LM Studio (then nothing leaves your computer and there is nothing to pay).

- OpenAI: address `https://api.openai.com/v1`, a model name such as `gpt-4o-mini`, and a key from <https://platform.openai.com/api-keys>. Prices: <https://openai.com/api/pricing>.
- Ollama: install it from <https://ollama.com>, download a model (for example `ollama pull llama3.2`), then use the address `http://localhost:11434/v1`, the model name, and no key.

## Pictures

Anthropic doesn't make pictures. To make pictures in the composer, fill in the **Pictures** section of Settings → AI with a service that has an OpenAI-compatible image endpoint, such as OpenAI (address `https://api.openai.com/v1`, model `gpt-image-2`; OpenAI asks you to verify your organization before its image models appear). Each picture is charged by that service; see its pricing page. Pictures are added to your media library.

## Troubleshooting

| What Posta says | What to do |
|---|---|
| didn't accept the API key | Paste the whole key again, or make a new one in the Console. Check there is no space at the start or end. |
| this account has no credit left | Add credit or a payment method under Billing in the Console. |
| is limiting requests from this key right now | Wait a minute and try again. New accounts have lower limits that rise with use. |
| doesn't know the model | Pick another model in Settings → AI. |
| Couldn't reach | Check your internet connection. For a model on your computer, check that Ollama or LM Studio is running. |
| is too busy right now | The service is overloaded. Try again in a few minutes. |
