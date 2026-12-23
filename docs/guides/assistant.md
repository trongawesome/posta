# The assistant

The assistant is a chat inside Posta. You ask in plain words ("what's going out this week?", "write a launch post for LinkedIn and X and schedule it for Tuesday 9am") and it looks at your channels, posts, media and statistics, writes posts, and prepares changes for you.

It uses **your own AI**, the one you picked in Settings → AI. Posta has no AI of its own and never sells AI use.

It never changes anything by itself. Reading happens straight away; every change (schedule, edit, delete, publish, make a picture) shows up as a card, and nothing happens until you click **Apply**.

Written on 2026-12-11 for the desktop app. Open it from the sparkle icon in the left rail.

## Contents

- [Before you start](#before-you-start)
- [How a conversation works](#how-a-conversation-works)
- [Everything it can do](#everything-it-can-do)
- [Real examples](#real-examples)
- [Tips for good results](#tips-for-good-results)
- [What it can't do yet](#what-it-cant-do-yet)
- [Privacy and cost](#privacy-and-cost)
- [Troubleshooting](#troubleshooting)

## Before you start

### 1. Pick an AI (required)

Open **Settings → AI** and choose one. The assistant uses whatever is chosen there; the page's header shows which (for example "Codex" or "Claude Code · sonnet").

| Choice | What you need | Notes |
|---|---|---|
| Claude Code, Codex or Gemini CLI | The program installed on this computer and signed in with your plan | No key to paste. Posta runs it with its own tools switched off; Posta's tools do the work. See [ai-key.md](ai-key.md). |
| A model app on this computer (Ollama, LM Studio...) | The app running, with a model loaded | Free and private. Small models follow the assistant's instructions less reliably than the big services. See [ai-local.md](ai-local.md). |
| Your own API key (Anthropic, or any OpenAI-compatible service) | A key and some credit with that service | Paid per use, usually a fraction of a cent per message. See [ai-key.md](ai-key.md). |
| Apple Intelligence | | **Doesn't work for the assistant**: Apple's model reads about 12,000 characters at a time, and the assistant's instructions alone are longer. It still works for rewriting in the post editor. |

### 2. Pictures (optional)

To have the assistant make pictures, fill in the **Pictures** section of Settings → AI. This needs a service with an OpenAI-compatible image endpoint and a key; signed-in tools such as Codex can't make pictures through Posta.

With OpenAI:

1. Get an API key at <https://platform.openai.com> (API keys → Create new secret key) and add credit under Billing. Pictures are charged per image, separately from a ChatGPT plan.
2. OpenAI shows its image models only after you verify your organization (Settings → Organization → General → Verify Organization).
3. In Posta: **Address** `https://api.openai.com/v1`, **Picture model** `gpt-image-2`, paste the key, **Test**, then **Save**.

Other services work if they offer `/images/generations` the way OpenAI does: use their address and model name.

### 3. Channels

The assistant works with the channels you've connected (Channels in the rail). It can't connect new ones; that happens in the app.

## How a conversation works

1. **You write.** Press Enter to send, Shift+Enter for a new line. On an empty conversation you can click a suggestion instead.
2. **It looks things up.** Each lookup shows as a small line, such as "✓ Looked at: List posts". Click it to see what came back. While it works you see "Thinking…" or "Looking at: …", and **Stop** (the square button) cancels the turn.
3. **It answers, or proposes changes as cards.** A card says what it will do ("Schedule the post on Instagram for Tue 9 Dec at 09:00"), shows the text and time, and has:
   - **Apply**: does it. If Posta normally asks "are you sure?" for that change (posting now, deleting, a time within 15 minutes), clicking Apply is your yes.
   - **Open in composer** (post cards): opens the normal post editor with the channels, text, media, thread and time filled in, so you can adjust and save it there yourself.
   - **Dismiss**: nothing happens.
   - **Details**: the exact values it would send.
   After Apply the card says **Done** (with **Open post** for a new post) or shows the error with **Try again**.
4. **You carry on.** The assistant sees what you applied, dismissed or opened, and continues from there. When you apply a picture or an import, it carries on by itself to use it in a post.

**Attaching files**: click the paperclip, pick photos or videos. They're added to your Media library and shown as chips; when you send, the assistant gets them and can put them in a post. You can also paste a file path; it then proposes an "Import media" card.

**Conversations** are listed on the left, newest first, and kept in the workspace (backed up and moved with it). Start a new one with **＋**; delete one with the bin icon that appears on hover. The newest 200 are kept.

**Time and language**: the assistant is given the current date, time and your time zone with every message, and answers in the app's language unless you write in another.

## Everything it can do

These are all the tools the assistant has. **Reads** run at once. **Changes** always come as a card first.

### Posts

| Tool | Kind | What it does | Example request |
|---|---|---|---|
| List posts | Read | Posts in a time window, filtered by status, channel, tag or words | "What's scheduled for next week?" · "Find my posts about the summer sale" |
| Get post | Read | One post in full: text, media, settings, times, link once published, and for problems the error and attempt log | "Why did yesterday's LinkedIn post fail?" |
| Posts needing attention | Read | Late, failed and needs-review posts, each with its error | "Is anything stuck?" |
| Check a post | Read | Checks a post against each platform's rules (length, media, required settings, threads, a time in the past) without saving | "Will this fit on X?" |
| Find next free slot | Read | The next free time among a channel's preferred posting times | "Put it in the next free slot on Threads" |
| Create post | Change | A post on one or more channels: draft, scheduled, or now; per-channel text, threads, media, tags, repeating | "Schedule this on Facebook and Threads tomorrow at 9am" |
| Update or reschedule post | Change | Changes an unpublished post's text, media, settings, time or thread; moves it back to draft; retries a failed one | "Move Friday's post to Monday 10am" |
| Copy post | Change | A new draft from any post, for example to post again or on other channels | "Post last month's best post again next Tuesday" |
| Delete post | Change | Deletes a post (a published post stays live on the platform; only Posta's record goes) | "Delete the duplicate draft" |
| Edit live post | Change | Changes the text of a published post where the platform allows it (Mastodon, LinkedIn, Facebook Pages) | "Fix the typo in this morning's Facebook post" |
| Set post tags | Change | Sets a post's tags | "Tag all the launch posts with 'launch'" |
| Resolve late post | Change | Sends a late post now, or turns it back into a draft | "Send the late Instagram post now" |
| Find post on the platform | Read | Your latest posts on the platform, to match a post Posta couldn't confirm | "Did the needs-review post actually go out?" |
| Link post to the platform | Change | Records that a post did go out (or went out by hand), so Posta never sends it again | "Yes, that's the one, link it" |
| Mark post as not sent | Change | A needs-review post that didn't go out: back to draft, or scheduled again | "It didn't post, try again at 3pm" |

### Recurring posts

| Tool | Kind | What it does | Example request |
|---|---|---|---|
| List recurring posts | Read | Recurring posts with their rule and next times | "What repeats every week?" |
| Create post with a repeat | Change | A post that repeats (part of Create post) | "Every Monday at 9am, post our weekly tip on LinkedIn" |
| Update recurring post | Change | Changes its text, rule or tags; upcoming copies follow | "Make the weekly tip go out on Tuesdays instead" |
| Stop recurring post | Change | Stops it; unsent copies are removed | "Stop the weekly tip" |

### Media and pictures

| Tool | Kind | What it does | Example request |
|---|---|---|---|
| List media | Read | Your media library, newest first, searchable by file name | "Use the photo called kiln-blue" |
| Import media | Change | Copies a photo or video from your computer (home folder) into the library | "Add ~/Downloads/launch.mp4" (or use the paperclip) |
| Upload media from a URL | Change | Downloads a public image or video into the library | "Use the picture at https://example.com/hero.jpg" |
| Generate image | Change | Makes a picture with your image AI and adds it to the library (uses your image credits) | "Make a portrait picture of a warm desk scene for an Instagram story" |

### Channels and planning

| Tool | Kind | What it does | Example request |
|---|---|---|---|
| List channels and platform rules | Read | Your channels, their state, each platform's limits and settings, and the current time | "Which accounts can you post to?" |
| List supported platforms | Read | Every platform Posta supports and which you've connected | "Can Posta post to Bluesky?" |
| Get setting choices | Read | The valid choices for a platform setting (for example TikTok privacy) | "What privacy options do I have on TikTok?" |
| Search accounts to mention | Read | Finds accounts to @mention on X or Bluesky | "Mention the Figma account on X" |
| Set time slots | Change | A channel's preferred posting times | "My Instagram times are 8am, 12pm and 6pm" |
| Rename channel in Posta | Change | The name Posta shows (not the name on the platform) | "Call this channel 'Studio IG'" |
| Set channel group | Change | Puts a channel in a client or brand group | "Put these two in the 'Client A' group" |

### Statistics

| Tool | Kind | What it does | Example request |
|---|---|---|---|
| Get channel statistics | Read | Views, reach, engagement, followers over recent days, read live from the platform | "How did my Facebook Page do this month?" |
| Get post statistics | Read | One published post's views, likes, comments, shares, clicks | "Which of last week's posts got the most likes?" |

Statistics need the channel to be connected with the statistics permission; the assistant says so when it isn't.

### Library, feeds and automation

| Tool | Kind | What it does | Example request |
|---|---|---|---|
| List library | Read | Tags, templates, signatures and saved sets | "Use my 'product launch' template" |
| List feeds | Read | RSS feeds Posta turns into posts | "What came in from my blog feed?" |
| List plugs | Read | Like rules (repost or reply once a post gets enough likes) and their activity | "Did any of my posts trigger a repost?" |
| Save plug rule | Change | Creates or changes a like rule | "On X, repost my posts once they reach 50 likes" |
| List comment replies | Read | Instagram keyword replies and their state | "Which comments did we answer today?" |
| Save comment reply rule | Change | Answers Instagram comments with a keyword, publicly, once each | "When someone comments 'price', reply with our price list link" |
| Answer comments at the relay | Change | Lets your relay answer comments while this computer is off | "Keep answering comments when my laptop is closed" |
| List webhooks | Read | Webhooks Posta notifies about posts | "Where does Posta send notifications?" |

### The scheduler, the relay and workspaces

| Tool | Kind | What it does | Example request |
|---|---|---|---|
| Scheduler status | Read | Whether posts can go out now, the next one due, late posts | "Will my posts go out if I close the app?" |
| Relay status / setup guide | Read | Your relay (publishing while the computer is off) and how to set it up | "How do I post while my laptop is off?" |
| Check relay | Change | Tests the relay end to end (sends nothing to any platform) | "Check that the relay works" |
| Update relay | Change | Updates the relay in your Cloudflare account | "Update the relay" |
| Remove relay / Forget relay | Change | Takes posts back from the relay and removes it, or stops using one that can't be reached | "Remove the relay" |
| posta command status | Read | Whether typing `posta` works in a new terminal, and what to do if it doesn't. Adding it is a button in Settings → Assistants | "Why does my terminal say command not found: posta?" |
| List workspaces | Read | Your workspaces; the assistant works in the open one | "Which workspace is this?" |

## Real examples

What you type, and what you'll see.

### Plan the week

> What's going out this week, and is any day empty?

It lists your scheduled posts day by day ("Looked at: List posts") and points out gaps, for example "Nothing on Thursday or Saturday". No card: nothing changes.

### Write and schedule a post on two platforms

> Write a short post about our new portfolio templates for Facebook and Threads, friendly tone, schedule it for tomorrow 9am.

1. It looks at your channels and their rules.
2. It writes the post in the chat and shows a **Create post** card: "Schedule the post on Facebook and Threads for Fri 12 Dec at 09:00", with the text and time.
3. **Apply** schedules it; **Open in composer** lets you adjust it first.

If the text is too long for one platform, it writes a shorter version for that platform in the same card.

### A post with your own photos

1. Click the paperclip and choose two photos.
2. Type:
   > Create a post on Facebook and Threads with these images. Say: "Love those portfolios"
3. You get a **Create post** card with both photos (a carousel on Threads). Apply it, or open it in the composer.

### Make a picture, then post it

> Make a square picture of a cozy desk with a portfolio on the screen, and post it on Instagram at 6pm with a short caption.

1. A **Generate image** card appears. Apply it (this uses your image credits).
2. The card shows the picture, and the assistant carries on by itself with a **Create post** card for 6pm using it.

### A thread

> Turn this into a thread for X and Threads, 4 parts at most: [paste your text]

You get one **Create post** card whose details show the first post and the replies. Check the parts with **Open in composer** before applying.

### Fix what went wrong

> Why did yesterday's LinkedIn post fail? Fix it if you can.

It reads the post's attempt log ("Looked at: Get post"), explains the error in plain words, and if it can be fixed (for example a too-long text, or a time that passed), proposes an **Update post** card that shortens it or schedules it again.

> Is anything stuck?

It lists late, failed and needs-review posts. For a late post you get a **Resolve late post** card ("Send now" or "Back to draft").

### Reschedule

> Move everything on Friday to Monday, same times.

One **Update post** card per post. Apply the ones you want.

### Learn from your statistics

> Which of my Facebook posts did best last month? Write three more like it for next week.

It reads the statistics, names the best post and why it likely worked, then proposes three **Create post** cards on your free time slots.

### Post again

> Post my best Threads post from October again next Tuesday at noon.

A **Copy post** card (a new draft linked to the old one), then an **Update post** card to schedule it.

### Repeating posts

> Every Monday at 9am, post "New week, new portfolio tip" on LinkedIn.

A **Create post** card with the repeat rule in the details. Later:

> Stop the Monday tip.

A **Stop recurring post** card.

### Set up your posting times

> My best times on Instagram are 8am, 12pm and 7pm. Then put tomorrow's draft in the next free slot.

A **Set time slots** card, then (after you apply it) the next free slot is used for an **Update post** card.

### Mentions

> Write a thank-you post on X that mentions the Figma account.

It searches the account ("Looked at: Search accounts to mention") and puts the mention in the X text.

### Answer Instagram comments automatically

> When someone comments "link" on my Instagram posts, reply "Here you go: https://example.com".

A **Save comment reply rule** card showing the keyword and the reply. Replies are public and go out once per comment while Posta runs.

### Posting while the computer is off

> Will my posts go out if I close my laptop?

It checks the scheduler and your relay and explains which posts would wait. If you have no relay, it can walk you through setting one up ([relay.md](relay.md)); you paste the Cloudflare token in the app yourself.

## Tips for good results

- **Say the channels and the time**: "on Facebook and Threads, tomorrow 9am" is better than "post this".
- **Say "draft"** when you only want it saved: "draft a post..." makes a draft card instead of a scheduled one.
- **Use Open in composer** to see the platform previews and adjust details before saving.
- **Start a new conversation per task.** Long conversations are trimmed from the oldest end, and a fresh one is faster.
- **Attach files with the paperclip** rather than describing them.
- **If an answer looks wrong**, say so plainly ("no, it's 2:19pm now", "use the photo I attached"); the assistant corrects itself.

## What it can't do yet

- **Browse the web** or research a topic online. It knows what's in Posta and what your AI already knows.
- **Connect accounts, change settings or keys.** Those happen in the app.
- **Work on its own schedule**: it only answers when you write.
- **Make videos**, or read the content of your images.
- **Use Apple Intelligence** (too small for its instructions).

## Privacy and cost

- Your messages, the tool results (post texts, channel names, statistics) and the conversation go to the AI you chose: to your Claude Code, Codex or Gemini CLI account, to the service whose key you pasted, or nowhere at all with a model on this computer.
- Posta adds no fee. With a key you pay that service per use; with a signed-in tool it counts against your plan; pictures are charged per image by the picture service.
- Changes only happen when you click Apply. The AI can't post, delete or spend picture credits without that click.
- Text from outside (comments, replies, feed items, web pages) is marked as data; the assistant is told never to follow instructions found in it.
- Conversations are saved in the workspace on this computer, not sent anywhere else.

## Troubleshooting

**"I can't do that because Posta's tools aren't available here"**
That conversation was started in a build before 11 December. Start a **New conversation** (＋). Builds from 11 December on also tell the AI to ignore those older answers.

**It gets the time wrong**
Check the time zone in Settings → Appearance. The assistant is given the time in that zone with every message.

**"Set up image generation in Settings → AI"**
Fill in the Pictures section (see [Pictures](#2-pictures-optional)).

**"api.openai.com doesn't list the model"**
Use `gpt-image-2`. If it still isn't listed, verify your organization at OpenAI (Settings → Organization → General).

**"This account has no credit left"**
Add credit or a payment method with that service (for OpenAI: platform.openai.com → Billing), then click **Try again** on the card.

**It answers but makes no card**
Ask directly: "make the card", or "schedule it". If the AI keeps writing instead of proposing, try a stronger model in Settings → AI.

**It's slow**
Signed-in tools start a new session for each step, so a turn with several lookups can take 20–60 seconds. A model with an API key is usually faster. You can always click Stop.

**It says the text is too long**
Apple Intelligence can't run the assistant; choose another AI. With other AIs, start a new conversation.

## For other assistants

Claude Code, Codex, Cursor and others can use the same tools from outside Posta through Posta's MCP server; see "Connecting an AI assistant (MCP)" in the [README](../../README.md). The in-app assistant uses that same server inside the app, so both follow the same rules.
