// In-memory stand-in for posta-core, used when the UI runs in a plain browser
// (`pnpm dev`). It takes and returns the same shapes as the Tauri commands and
// follows the core's rules where the UI can notice them (status changes, the
// late window, what can be edited). A small timer plays the scheduler.
//
// Add `?empty` to the URL to start with no channels (first-run screen).
//
// Platforms: Bluesky, Mastodon and Mock match what posta-core really has
// today. X, LinkedIn, Facebook, Instagram and TikTok are mocked the way the
// core's browser sign-in (begin_connect / finish_connect) works for them.
// Commands use the core's names and shapes; api.ts maps them for the screens.

import { addDays, setHours, setMinutes, startOfWeek, subDays, subHours } from "date-fns";
import { PostaError } from "./errors";
import { countStored, previewText } from "./text";
import type {
  AccountOption,
  AnalyticsMetric,
  AnalyticsSupport,
  AppCredentialStatus,
  Attempt,
  BucketConfig,
  Channel,
  ChannelAnalytics,
  ChannelCheck,
  ChannelRemoval,
  ConnectOutcome,
  ConnectStart,
  CopyPost,
  DeclinedOption,
  Customer,
  Held,
  LateAction,
  Media,
  MediaRef,
  MentionCandidate,
  MentionSearch,
  NewPost,
  Page,
  PlatformPostList,
  Post,
  PostAnalytics,
  PostFamily,
  PostPatch,
  PostProblem,
  PostQuery,
  PostSet,
  PostSetInput,
  PostStatus,
  ProviderInfo,
  RelayCheck,
  RelayForget,
  RelayRoute,
  RelaySetupGuide,
  RelayStatus,
  Repeat,
  SchedulerStatus,
  SendFrom,
  Series,
  SeriesChange,
  SeriesCreated,
  SeriesPatch,
  SettingField,
  Signature,
  SignatureInput,
  Tag,
  TagInput,
  Template,
  TemplateInput,
  ThreadEdit,
} from "./types";
import { nextSlot, repeatProblem, upcomingSlots } from "./repeat";
import { makeAiMock } from "./aiMock";
import { makeAgentMock } from "./agentMock";
import { makeAutomationMock } from "./automationMock";

const uuid = () => crypto.randomUUID();
const iso = (d: Date) => d.toISOString();
const delay = (ms = 120) => new Promise((r) => setTimeout(r, ms));

// ---------------------------------------------------------------- providers

/** A setting field in the core's shape. */
function sf(key: string, label: string, kind: SettingField["kind"], extra: Partial<SettingField> = {}): SettingField {
  return { key, label, kind, required: false, hint: null, options: [], optionsTool: null, defaultValue: null, maxLength: null, ...extra };
}
const opts = (...pairs: [string, string][]) => pairs.map(([value, label]) => ({ value, label }));

/** Postiz's Facebook text backgrounds, as in the core (facebook.rs PRESETS). */
const FACEBOOK_PRESETS: [string, string][] = [["106018623298955", "Solid purple"], ["365653833956649", "Pink tropical plants"], ["618093735238824", "Brown illustration"], ["191761991491375", "3D hearts"], ["2193627793985415", "3D heart-eyes emojis"], ["200521337465306", "3D flame emojis"], ["1821844087883360", "Walking yellow illustration"], ["177465482945164", "Light purple 3D cube pattern"], ["160419724814650", "Orange with pink illustration"], ["248623902401250", "3D smiling emoji"], ["240401816771706", "3D rose emojis"], ["1868855943417360", "3D crying-laughter emoji"], ["255989551804163", "Eye pink illustration"], ["1792915444087912", "Illustration"], ["1654916007940525", "Light grey illustration"], ["1679248482160767", "Light blue illustration"], ["518948401838663", "Pink heart pattern on pink"], ["423339708139719", "Illustration"], ["204187940028597", "Solid red"], ["621731364695726", "Solid red"], ["518596398537417", "Red illustration"], ["134273813910336", "Tree red illustration"], ["217321755510854", "Pink and purple hearts on pink"], ["323371698179784", "Sunset red illustration"], ["901751159967576", "Gradient, dark orange-red"], ["552118025129095", "Brown illustration"], ["263789377694911", "Apple red illustration"], ["606643333067842", "Tulip light-orange illustration"], ["458988134561491", "Cat dark-orange illustration"], ["548109108916650", "Unicorn red illustration"], ["175493843120364", "Pink and yellow gradient"], ["338976169966519", "Stairs beige illustration"], ["206513879997925", "Spiral beige illustration"], ["168373304017982", "Cube beige illustration"], ["1271157196337260", "Solid red"], ["174496469882866", "Lemon yellow illustration"], ["862667370603267", "Egg light-yellow illustration"], ["127541261450947", "Ball green illustration"], ["218067308976029", "Light grey illustration"], ["688479024672716", "Gradient, teal light-green"], ["238863426886624", "Cat light-blue illustration"], ["301029513638534", "Solid teal"], ["154977255088164", "Solid teal"], ["1941912679424590", "Gradient, grey dark-grey"], ["396343990807392", "Flower teal illustration"], ["143093446467972", "Blue clouds on dark blue"], ["161409924510923", "Rocket ship makes heart in sky"], ["145893972683590", "Solid dark purple"], ["217761075370932", "Solid blue"], ["931584293685988", "Wave blue illustration"], ["148862695775447", "Pink and purple hearts on purple"], ["100114277230063", "Deep sea blue illustration"], ["558836317844129", "Spiral purple illustration"], ["172497526576609", "Watermelon light-purple illustration"], ["433967226963128", "Solid purple"], ["197865920864520", "Donut light-purple illustration"], ["643122496026756", "Pink illustration"], ["762009070855346", "Balloon light-grey illustration"], ["228164237768720", "Grey heart pattern on black"], ["146487026137131", "Rain black illustration"], ["221828835275596", "Glasses light-grey illustration"], ["1903718606535395", "Solid red"], ["1881421442117417", "Solid black"], ["249307305544279", "Gradient, red-blue"], ["1777259169190672", "Gradient, purple-magenta"], ["303063890126415", "Yellow/orange/pink gradient"], ["122708641613922", "Gradient, dark-grey-black"], ["319468561816672", "Dark blue illustration"], ["121945541697934", "Pink illustration"], ["288211338285858", "Blue illustration"], ["446330032368780", "Gradient, red"], ["219266485227663", "Solid magenta"], ["1289741387813798", "Solid dark red"], ["1365883126823705", "Solid blue"]];

/** Core instagram.rs settings(). */
const INSTAGRAM_SETTINGS: SettingField[] = [
      sf("post_type", "Post as", "select", { defaultValue: "post", options: opts(["post", "Post (photo, Reel or carousel)"], ["story", "Story"]) }),
      sf("collaborators", "Collaborators", "text", {
        hint: "Up to 3 usernames, separated by commas. Each account must be public and is invited to share the post. Not used on stories.",
      }),
      sf("is_trial_reel", "Trial Reel", "checkbox", { defaultValue: false, hint: "Shown first to people who don't follow you. Needs exactly one video." }),
      sf("graduation_strategy", "Share with followers", "select", {
        defaultValue: "MANUAL",
        options: opts(["MANUAL", "When I choose"], ["SS_PERFORMANCE", "Automatically, if it does well"]),
        hint: "Trial Reels only",
      }),
      sf("made_with_ai", "Made with AI", "checkbox", { defaultValue: false, hint: "Instagram shows an AI info label on the post." }),
    ];

/** The core's built-in sign-in page (oauth::DEFAULT_SIGN_IN_PAGE_URL). */
export const DEFAULT_SIGN_IN_PAGE = "https://posta.undivided.app/oauth/";
const SIGN_IN_PAGE_KEY = "posta.mock.signInPage";

/** The saved sign-in page address: null = built-in, "" = turned off. */
let savedSignInPage: string | null = (() => {
  try {
    return localStorage.getItem(SIGN_IN_PAGE_KEY);
  } catch {
    return null;
  }
})();

/** The address in effect, or null when the sign-in page is turned off. */
const signInPage = (): string | null => (savedSignInPage === null ? DEFAULT_SIGN_IN_PAGE : savedSignInPage || null);

/** Platforms that refuse http:// redirects and go through Posta's sign-in page (the core's RedirectStyle::Bounce). */
const SIGN_IN_PAGE_PLATFORMS = ["linkedin", "facebook", "instagram", "instagram-facebook", "instagram-unified", "threads"];

/** The core's `optionalScopes` (facebook.rs, instagram.rs and instagram_facebook.rs `oauth()`). */
const OPTIONAL_SCOPES: Record<string, NonNullable<ProviderInfo["oauth"]>["optionalScopes"]> = {
  facebook: [
    {
      key: "comments",
      label: "Comments: post and reply",
      hint: "Lets Posta post follow-up comments from the Page under your posts, such as the replies in a thread. Add pages_manage_engagement and pages_read_user_content to your app first, or Facebook refuses the sign-in.",
      scopes: ["pages_manage_engagement", "pages_read_user_content"],
    },
    {
      key: "analytics",
      label: "Also read statistics (Analytics)",
      hint: "Posta reads the Page's views, engagement and follows, and each post's statistics. Add read_insights to your app first, or Facebook refuses the sign-in.",
      scopes: ["read_insights"],
    },
  ],
  instagram: [
    {
      key: "comments",
      label: "Comments: post and reply",
      hint: "Lets Posta post follow-up comments under your posts, such as a first comment or the replies in a thread, and answer comments automatically. Add instagram_business_manage_comments to your app first.",
      scopes: ["instagram_business_manage_comments"],
    },
    {
      key: "analytics",
      label: "Also read statistics (Analytics)",
      hint: "Posta reads the account's reach, views and interactions, and each post's statistics. Add instagram_business_manage_insights to your app first.",
      scopes: ["instagram_business_manage_insights"],
    },
  ],
  "instagram-facebook": [
    {
      key: "comments",
      label: "Comments: post and reply",
      hint: "Lets Posta post follow-up comments under your posts, such as a first comment or the replies in a thread, and answer comments automatically. Add instagram_manage_comments to your Meta app's Instagram use case first, or Facebook refuses the sign-in.",
      scopes: ["instagram_manage_comments"],
    },
    {
      key: "analytics",
      label: "Also read statistics (Analytics)",
      hint: "Posta reads the account's reach, views and interactions, and each post's statistics. Add instagram_manage_insights to your Meta app's Instagram use case first, or Facebook refuses the sign-in.",
      scopes: ["instagram_manage_insights"],
    },
  ],
  threads: [
    {
      key: "analytics",
      label: "Also read statistics (Analytics)",
      hint: "Posta reads your profile's views, likes, replies, reposts and quotes, and those of each post. Add the threads_manage_insights permission to your Threads app first.",
      scopes: ["threads_manage_insights"],
    },
  ],
  tiktok: [
    {
      key: "analytics",
      label: "Also read statistics (Analytics)",
      hint: "Posta reads follower, like and video counts, and the views, likes, comments and shares of your videos. Add the user.info.stats and video.list scopes to your TikTok app first.",
      scopes: ["user.info.stats", "video.list"],
    },
  ],
};

/** The core's `meta_use_case_steps` (facebook.rs). */
function metaSteps(useCase: string, permissions: string[]): string[] {
  const names = permissions.length > 1 ? `${permissions.slice(0, -1).join(", ")} and ${permissions[permissions.length - 1]}` : permissions[0];
  const many = permissions.length > 1;
  return [
    "On developers.facebook.com, open the app you use with Posta.",
    `Open the use case named “${useCase}” (look in the left menu, or under Use cases on the dashboard).`,
    "Open its list of permissions: look for Permissions and features, or a Customize button.",
    many ? `Find ${names} in that list and click Add next to each one.` : `Find ${names} in that list and click Add next to it.`,
    many ? "Check that the list now shows them as added." : "Check that the list now shows it as added.",
  ];
}

// The core's `app`, `steps` and `guideAnchor` of each choice.
for (const [provider, options] of Object.entries(OPTIONAL_SCOPES)) {
  for (const o of options ?? []) {
    const file = provider === "facebook" ? "facebook.md" : provider === "instagram" ? "instagram.md" : provider === "instagram-facebook" ? "instagram-facebook.md" : provider === "instagram-unified" ? "instagram-unified.md" : `${provider}.md`;
    o.guideAnchor = `${file}#${o.key === "comments" ? "optional-comments" : "optional-statistics"}`;
    if (provider === "tiktok") {
      o.app = "TikTok app";
      o.steps = [
        "Open developers.tiktok.com/apps (not the profile menu) and choose the app you use with Posta. A sandbox app is under the Sandbox toggle.",
        "Find the app's list of scopes (next to Login Kit and Content Posting API).",
        "Add user.info.stats and video.list. If video.list is not offered, add the product that lists it (Display API) first.",
        "Click Apply changes (or Save) so TikTok keeps them.",
      ];
    } else {
      o.app = "Meta app";
      const useCase = provider === "facebook" ? "Manage everything on your Page" : provider === "threads" ? "Access the Threads API" : "Manage messaging and content on Instagram";
      o.steps = metaSteps(useCase, o.scopes);
    }
  }
}

/** What the core reports in ProviderInfo.oauth (RedirectStyle::public_info, then Posta::providers). */
function oauthFor(provider: string): ProviderInfo["oauth"] {
  if (provider === "x") return { redirectUri: "http://127.0.0.1:8723/callback", anyPort: false, scopes: [], usesSignInPage: false };
  if (provider === "tiktok") return { redirectUri: "http://127.0.0.1:*/callback/", anyPort: true, scopes: [], usesSignInPage: false, optionalScopes: OPTIONAL_SCOPES.tiktok };
  const page = signInPage();
  const name = infoOf(provider)?.name ?? provider;
  const optionalScopes = OPTIONAL_SCOPES[provider] ?? [];
  return page
    ? { redirectUri: page, anyPort: false, scopes: [], usesSignInPage: true, optionalScopes }
    : { redirectUri: "", anyPort: false, scopes: [], usesSignInPage: true, optionalScopes, signInPageMissing: `Sign-in for ${name} needs Posta's sign-in page, which is not set up yet.` };
}

/** The 0.2 additions every provider has, with the core's defaults. */
function base(p: Pick<ProviderInfo, "id" | "name" | "authKind" | "fields" | "maxLength" | "supportsThreads" | "supportsMedia"> & Partial<ProviderInfo>): ProviderInfo {
  return {
    editor: "normal",
    settingsFields: [],
    tools: [],
    platformScheduling: null,
    repeats: true,
    managesHeld: false,
    needsMediaHost: false,
    accountSelection: false,
    oauth: null,
    revokesAccess: false,
    countedAs: "UTF-16 units (most emoji count as 2)",
    ...p,
  };
}

const app = (idLabel: string, secretLabel?: string): ProviderInfo["fields"] => [
  { key: "client_id", label: idLabel, kind: "text", hint: null, defaultValue: null, required: true },
  ...(secretLabel ? [{ key: "client_secret", label: secretLabel, kind: "password" as const, hint: null, defaultValue: null, required: true }] : []),
];

/** Core pinterest.rs settings_fields(), the same for both ways to connect. */
const PINTEREST_SETTINGS = [
  sf("board", "Board", "select", { required: true, optionsTool: "boards" }),
  sf("title", "Title", "text", { maxLength: 100 }),
  sf("link", "Link", "text", { maxLength: 2048, hint: "The page that opens when someone clicks the pin" }),
];

/** Accounts the mock "finds" when mentioning. */
const MOCK_MENTIONS: Record<string, MentionCandidate[]> = {
  x: [
    { id: "ada_dev", label: "Ada Okafor", handle: "@ada_dev" },
    { id: "posta_app", label: "Posta", handle: "@posta_app" },
    { id: "lindqvist", label: "Lindqvist Studio", handle: "@lindqvist" },
  ],
  bluesky: [
    { id: "alice.bsky.social", label: "Alice Moreau", handle: "@alice.bsky.social" },
    { id: "alicia.dev", label: "Alicia Chen", handle: "@alicia.dev" },
    { id: "ali.bsky.social", label: "Ali Haddad", handle: "@ali.bsky.social" },
    { id: "bob.bsky.social", label: "Bob Tanaka", handle: "@bob.bsky.social" },
    { id: "posta.bsky.social", label: "Posta", handle: "@posta.bsky.social" },
  ],
};

const providers: ProviderInfo[] = [
  base({
    id: "bluesky",
    name: "Bluesky",
    authKind: "fields",
    countedAs: "graphemes (what a reader sees as one character)",
    maxLength: 300,
    mentionSearch: true,
    mentionFormat: "handle",
    supportsThreads: true,
    supportsMedia: true,
    fields: [
      { key: "service", label: "Service", kind: "text", hint: "https://bsky.social unless you use another server", defaultValue: "https://bsky.social", required: false },
      { key: "identifier", label: "Handle or email", kind: "text", hint: "for example you.bsky.social", required: true },
      { key: "password", label: "App password", kind: "password", hint: "Create one in Bluesky under Settings > Privacy and security > App passwords", required: true },
    ],
  }),
  base({
    id: "mastodon",
    name: "Mastodon",
    authKind: "fields",
    mentionHint: "Posta can't search Mastodon accounts. Type @user@server; it goes out as you wrote it.",
    countedAs: "Unicode characters (code points)",
    maxLength: 500,
    supportsThreads: true,
    supportsMedia: true,
    fields: [
      { key: "instanceUrl", label: "Instance address", kind: "text", hint: "for example https://mastodon.social", required: true },
      { key: "accessToken", label: "Access token", kind: "password", hint: "Preferences > Development > New application, with read and write scopes", required: true },
    ],
    revokesAccess: true,
    // Core mastodon.rs: sign in on your own server (begin_server_connect).
    serverSignIn: {
      scopes: ["read:accounts", "read:statuses", "write:statuses", "write:media"],
      redirectUri: "http://127.0.0.1:8724/mastodon/callback",
      example: "mastodon.social",
    },
    settingsFields: [
      sf("visibility", "Visibility", "select", { defaultValue: "public", options: opts(["public", "Public"], ["unlisted", "Quiet public"], ["private", "Followers only"]) }),
      sf("spoiler", "Content warning", "text", { hint: "Optional. Readers see this first and tap to show the post." }),
    ],
  }),
  base({
    id: "x",
    name: "X",
    authKind: "oauth",
    countedAs: "X weighted count: every link counts as 23, most emoji and CJK characters count as 2",
    maxLength: 280,
    mentionSearch: true,
    mentionFormat: "handle",
    mentionHint: "X finds an account by its exact username, like @posta_app. Accounts found before are offered as you type.",
    supportsThreads: true,
    supportsMedia: true,
    fields: app("Client ID"),
    settingsFields: [
      sf("whoCanReply", "Who can reply", "select", {
        defaultValue: "everyone",
        options: opts(["everyone", "Everyone"], ["following", "Accounts you follow"], ["mentionedUsers", "Only accounts you mention"]),
      }),
    ],
  }),
  base({
    id: "linkedin",
    name: "LinkedIn",
    authKind: "oauth",
    maxLength: 3000,
    mentionFormat: "linkedin",
    mentionHint:
      "Posta can't search LinkedIn. Only company pages can be mentioned, and finding them needs a LinkedIn permission Posta's sign-in doesn't have; people can't be looked up by apps. A typed @name goes out as plain text.",
    supportsThreads: false,
    supportsMedia: true,
    fields: app("Client ID", "Client secret"),
    // Core linkedin.rs settings_fields().
    settingsFields: [
      sf("post_as_images_carousel", "Post images as a carousel", "checkbox", {
        defaultValue: false,
        hint: "Two or more images, no videos. Posta turns them into one document people swipe through, one image per page.",
      }),
      sf("carousel_name", "Carousel title", "text", { hint: 'Shown on the carousel. Leave empty for "slides".' }),
    ],
  }),
  base({
    id: "facebook",
    name: "Facebook Page",
    authKind: "oauth",
    countedAs: "Unicode characters (code points)",
    maxLength: 63206,
    // Replies are comments on the Page post (core facebook.rs).
    supportsThreads: true,
    supportsMedia: true,
    fields: app("App ID", "App secret"),
    accountSelection: true,
    platformScheduling: { minLeadMinutes: 10, maxLeadMinutes: 30 * 24 * 60 },
    // Core facebook.rs settings_fields().
    settingsFields: [
      sf("post_type", "Post as", "select", {
        defaultValue: "post",
        options: opts(["post", "Post"], ["story", "Story"]),
        hint: "A story needs at least one photo or video, and each one becomes its own story. Stories are sent from this computer at their time. A video story needs a storage bucket.",
      }),
      sf("url", "Link", "text", { hint: "Posts only. Shown as a preview card; Facebook ignores it on posts with photos" }),
      sf("title", "Video title", "text", { hint: "Used only for video posts" }),
      sf("text_format_preset_id", "Background", "select", {
        options: opts(...FACEBOOK_PRESETS),
        hint: "Text-only posts of up to 130 characters. Facebook keeps no official list, so the names are approximate. If Facebook refuses a background, the post goes out as plain text.",
      }),
      sf("made_with_ai", "Made with AI", "checkbox", {
        defaultValue: false,
        hint: "Facebook shows an AI info label on the post or story. Labelled posts are sent from this computer at their time.",
      }),
    ],
  }),
  base({
    id: "instagram",
    name: "Instagram",
    authKind: "oauth",
    maxLength: 2200,
    // Replies are text comments, such as a first comment (core instagram.rs).
    supportsThreads: true,
    supportsMedia: true,
    fields: app("Instagram App ID", "Instagram app secret"),
    accountSelection: true,
    needsMediaHost: true,
    // Core instagram.rs settings(), shared by both sign-in methods.
    settingsFields: INSTAGRAM_SETTINGS,
    connectionMethod: {
      group: "instagram",
      label: "Through Instagram",
      description: 'Older Meta apps only: Meta no longer offers "API setup with Instagram login" to newer apps (use Unified login there). Uses the Instagram App ID and Instagram app secret. No Facebook Page needed.',
      rank: 2,
    },
  }),
  // Instagram through Facebook Login (core provider `instagram-facebook`): the main Meta app keys, shared with Facebook Page.
  base({
    id: "instagram-facebook",
    name: "Instagram",
    authKind: "oauth",
    maxLength: 2200,
    supportsThreads: true,
    supportsMedia: true,
    fields: app("App ID", "App secret"),
    accountSelection: true,
    needsMediaHost: true,
    settingsFields: INSTAGRAM_SETTINGS,
    connectionMethod: {
      group: "instagram",
      label: "Through Facebook",
      description:
        'Works with most Meta apps today: the Instagram use case shows "API setup with Facebook login". Uses your Meta App ID and App secret, the same as for Facebook Pages. The Instagram account must be linked to a Facebook Page you manage.',
      rank: 1,
    },
    sharesAppWith: "facebook",
  }),
  // Instagram through Unified login (core provider `instagram-unified`): no Facebook Page, a configuration ID.
  base({
    id: "instagram-unified",
    name: "Instagram",
    authKind: "oauth",
    maxLength: 2200,
    supportsThreads: true,
    supportsMedia: true,
    fields: [...app("App ID", "App secret"), { key: "config_id", label: "Configuration ID", kind: "text", hint: null, defaultValue: null, required: true }],
    accountSelection: true,
    needsMediaHost: true,
    settingsFields: INSTAGRAM_SETTINGS,
    connectionMethod: {
      group: "instagram",
      label: "Through Instagram (Unified login)",
      description:
        'No Facebook Page needed. Meta\'s recommended setup for new apps: the Instagram use case shows "API setup with Unified login". Uses your Meta App ID and App secret, and a configuration ID. The app must belong to a business portfolio.',
      rank: 3,
    },
    sharesAppWith: "facebook",
  }),
  base({
    id: "threads",
    name: "Threads",
    authKind: "oauth",
    mentionHint: "Posta can't search Threads accounts. Type the @username; it goes out as you wrote it.",
    countedAs: "characters, with an emoji counting as its size in bytes",
    maxLength: 500,
    supportsThreads: true,
    supportsMedia: true,
    fields: app("Client ID", "Client secret"),
  }),
  base({
    id: "tiktok",
    name: "TikTok",
    authKind: "oauth",
    maxLength: 2200,
    supportsThreads: false,
    supportsMedia: true,
    fields: app("Client key", "Client secret"),
    needsMediaHost: true,
    // TikTok documents a token revocation endpoint; the core calls it when the channel is removed.
    revokesAccess: true,
    // The core's settings_fields (providers/tiktok.rs): no default privacy, interactions off.
    settingsFields: [
      sf("content_posting_method", "How to send", "select", {
        defaultValue: "DIRECT_POST",
        options: opts(["DIRECT_POST", "Post directly to TikTok"], ["UPLOAD", "Send to my TikTok inbox as a draft"]),
        hint: "A draft waits in the TikTok app's inbox, where you finish and publish it. TikTok ignores the settings below for drafts (photo drafts keep the title).",
      }),
      sf("privacy_level", "Who can see this post", "select", {
        optionsTool: "privacy_levels",
        hint: 'Required when posting directly. TikTok offers different choices per account; an app TikTok has not audited can only use "Only me".',
        options: opts(["PUBLIC_TO_EVERYONE", "Everyone"], ["MUTUAL_FOLLOW_FRIENDS", "Friends (followers you follow back)"], ["FOLLOWER_OF_CREATOR", "Followers"], ["SELF_ONLY", "Only me"]),
      }),
      sf("title", "Title", "text", { maxLength: 90, hint: "Photo posts only. The post text is the caption." }),
      sf("comment", "Allow comments", "checkbox", { defaultValue: false }),
      sf("duet", "Allow Duet", "checkbox", { defaultValue: false, hint: "Videos only." }),
      sf("stitch", "Allow Stitch", "checkbox", { defaultValue: false, hint: "Videos only." }),
      sf("video_made_with_ai", "Video made with AI", "checkbox", { defaultValue: false, hint: "Videos only." }),
      sf("autoAddMusic", "Add recommended music", "select", { defaultValue: "no", options: opts(["no", "No"], ["yes", "Yes"]), hint: "Photo posts only." }),
      sf("disclose", "Disclose post content", "checkbox", { defaultValue: false, hint: "Turn on if this post promotes goods or services in exchange for something of value." }),
      sf("brand_organic_toggle", "Your brand", "checkbox", {
        defaultValue: false,
        hint: 'You are promoting yourself or your own business. The post is labeled "Promotional content". By posting, you agree to TikTok\'s Music Usage Confirmation.',
      }),
      sf("brand_content_toggle", "Branded content", "checkbox", {
        defaultValue: false,
        hint: 'You are promoting another brand or a third party. The post is labeled "Paid partnership" and can\'t be private. By posting, you agree to TikTok\'s Branded Content Policy and Music Usage Confirmation.',
      }),
    ],
    tools: [
      { name: "creator_info", description: "The account's posting screen data: {nickname, username, avatarUrl, privacyLevelOptions: [{value, label}], commentDisabled, duetDisabled, stitchDisabled, maxVideoPostDurationSec}" },
      { name: "privacy_levels", description: "The privacy choices this account allows, as {value, label}" },
    ],
  }),
  base({
    id: "youtube",
    name: "YouTube",
    authKind: "oauth",
    countedAs: "bytes",
    maxLength: 5000,
    supportsThreads: false,
    supportsMedia: true,
    fields: app("Client ID", "Client secret"),
    platformScheduling: { minLeadMinutes: 15, maxLeadMinutes: 365 * 24 * 60 },
    repeats: false,
    managesHeld: true,
    // Core youtube.rs settings_fields().
    settingsFields: [
      sf("title", "Title", "text", { required: true, maxLength: 100 }),
      sf("privacy", "Who can watch", "select", { defaultValue: "public", options: opts(["public", "Public"], ["unlisted", "Unlisted"], ["private", "Private"]), hint: "YouTube can only time public videos. A scheduled unlisted video's link works as soon as Posta has uploaded it, before its time." }),
      sf("madeForKids", "Made for kids", "select", { required: true, options: opts(["no", "No"], ["yes", "Yes"]), hint: "YouTube asks this for every video. Say yes when children are the audience." }),
      sf("tags", "Tags", "text", { hint: "Separate tags with commas" }),
      sf("ai", "Altered or AI content that looks real", "checkbox", { defaultValue: false }),
    ],
  }),
  // Pinterest and its test area (core pinterest.rs).
  base({
    id: "pinterest",
    name: "Pinterest",
    authKind: "oauth",
    countedAs: "Unicode characters (code points)",
    maxLength: 800,
    supportsThreads: false,
    supportsMedia: true,
    fields: app("App ID", "App secret key"),
    settingsFields: PINTEREST_SETTINGS,
    tools: [{ name: "boards", description: "The account's boards" }],
    connectionMethod: {
      group: "pinterest",
      label: "My app has Standard access",
      description: "Pinterest has approved your app. Pins are public.",
      rank: 1,
    },
  }),
  base({
    id: "pinterest-sandbox",
    name: "Pinterest test area",
    authKind: "oauth",
    countedAs: "Unicode characters (code points)",
    maxLength: 800,
    supportsThreads: false,
    supportsMedia: true,
    fields: app("App ID", "App secret key"),
    settingsFields: PINTEREST_SETTINGS,
    tools: [{ name: "boards", description: "The account's boards" }],
    connectionMethod: {
      group: "pinterest",
      label: "My app has Trial access",
      description: "For a new app that Pinterest hasn't approved yet. Pins go to Pinterest's test area, where only you see them. Pictures only, no video.",
      rank: 2,
    },
    sharesAppWith: "pinterest",
  }),
  base({
    // The core registers this one only with POSTA_ENABLE_MOCK=1.
    id: "mock",
    name: "Mock (testing)",
    authKind: "fields",
    countedAs: "Unicode characters (code points)",
    maxLength: 500,
    supportsThreads: true,
    supportsMedia: true,
    fields: [{ key: "name", label: "Account name", kind: "text", hint: "Any name; nothing is sent anywhere", required: true }],
  }),
];

/** The core's `ProviderInfo.analytics` (each provider's `analytics()`). */
const ANALYTICS_SUPPORT: Record<string, AnalyticsSupport> = {
  facebook: { days: [7, 30, 90], previousPeriod: true, posts: true, permissions: ["read_insights"], option: "analytics" },
  instagram: { days: [7, 30], previousPeriod: false, posts: true, permissions: ["instagram_business_manage_insights"], option: "analytics" },
  "instagram-facebook": { days: [7, 30], previousPeriod: false, posts: true, permissions: ["instagram_manage_insights"], option: "analytics" },
  tiktok: { days: [7, 30], previousPeriod: false, posts: true, permissions: ["user.info.stats", "video.list"], option: "analytics" },
  // Additions 0.14.
  x: { days: [7, 30, 90], previousPeriod: false, posts: true, permissions: [], option: null },
  threads: { days: [7, 30], previousPeriod: true, posts: true, permissions: ["threads_manage_insights"], option: "analytics" },
  bluesky: { days: [7, 30], previousPeriod: false, posts: true, permissions: [], option: null },
  mastodon: { days: [7, 30], previousPeriod: false, posts: true, permissions: [], option: null },
};
for (const p of providers) if (ANALYTICS_SUPPORT[p.id]) p.analytics = ANALYTICS_SUPPORT[p.id];

// ---------------------------------------------------------------- media

function swatch(a: string, b: string, label: string, w = 1200, h = 900) {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}">
<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${a}"/><stop offset="1" stop-color="${b}"/></linearGradient></defs>
<rect width="${w}" height="${h}" fill="url(#g)"/>
<circle cx="${w * 0.72}" cy="${h * 0.34}" r="${h * 0.16}" fill="#fff" fill-opacity=".35"/>
<path d="M0 ${h * 0.78} Q ${w * 0.3} ${h * 0.6} ${w * 0.55} ${h * 0.76} T ${w} ${h * 0.7} V ${h} H 0Z" fill="#000" fill-opacity=".12"/>
<text x="${w * 0.06}" y="${h * 0.14}" font-family="system-ui,sans-serif" font-size="${h * 0.06}" fill="#fff" fill-opacity=".8">${label}</text>
</svg>`;
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

const now = new Date();
const weekStart = startOfWeek(now, { weekStartsOn: 1 });
const at = (dayOffset: number, h: number, m = 0) => setMinutes(setHours(addDays(weekStart, dayOffset), h), m);

let media: Media[] = [
  { id: uuid(), path: swatch("#F4C9A8", "#D98E73", "studio-morning.jpg"), name: "studio-morning.jpg", mime: "image/jpeg", size: 482_113, width: 1200, height: 900, alt: "Morning light in the studio", createdAt: iso(subDays(now, 0)) },
  { id: uuid(), path: swatch("#B9D3E8", "#6C93B8", "launch-teaser.png"), name: "launch-teaser.png", mime: "image/png", size: 1_204_551, width: 1200, height: 900, alt: null, createdAt: iso(subDays(now, 0)) },
  { id: uuid(), path: swatch("#CFE3C4", "#7FA66E", "workshop-1.jpg"), name: "workshop-1.jpg", mime: "image/jpeg", size: 655_020, width: 1200, height: 900, alt: "Workshop table with prototypes", createdAt: iso(subDays(now, 2)) },
  { id: uuid(), path: swatch("#E5D4F0", "#9A7DB8", "team-photo.jpg"), name: "team-photo.jpg", mime: "image/jpeg", size: 903_774, width: 1200, height: 900, alt: null, createdAt: iso(subDays(now, 2)) },
  { id: uuid(), path: "/sample/demo-clip.mp4", name: "demo-clip.mp4", mime: "video/mp4", size: 7_529, width: 640, height: 360, alt: null, createdAt: iso(subDays(now, 9)) },
  { id: uuid(), path: "/sample/vertical-clip.mp4", name: "vertical-clip.mp4", mime: "video/mp4", size: 17_968, width: 360, height: 640, alt: null, createdAt: iso(subDays(now, 9)) },
  { id: uuid(), path: swatch("#F6E7A6", "#D9B75B", "newsletter-cover.png"), name: "newsletter-cover.png", mime: "image/png", size: 342_600, width: 1200, height: 900, alt: null, createdAt: iso(subDays(now, 9)) },
];

const toRef = (m: Media): MediaRef => ({ id: m.id, path: m.path, mime: m.mime, alt: m.alt ?? null, thumbnailId: m.thumbnailId ?? null, thumbnailMs: m.thumbnailMs ?? null });

// ---------------------------------------------------------------- channels

const emptyStart = typeof window !== "undefined" && new URLSearchParams(window.location.search).has("empty");

/** Postiz's default posting times (the core's DEFAULT_TIME_SLOTS): minutes after local midnight. */
export const DEFAULT_TIME_SLOTS = [120, 400, 700];

/** A channel as the core returns it, with the organization fields filled from the platform's values. */
function newChannel(c: Pick<Channel, "id" | "provider" | "name" | "username" | "avatarUrl" | "disabled" | "needsReconnect" | "createdAt"> & Partial<Channel>): Channel {
  return { platformName: c.name, customName: null, platformAvatarUrl: c.avatarUrl ?? null, customPicture: false, customerId: null, timeSlots: [...DEFAULT_TIME_SLOTS], ...c };
}

interface MockCustomer {
  id: string;
  name: string;
  createdAt: string;
}
let customers: MockCustomer[] = emptyStart
  ? []
  : [
      { id: uuid(), name: "Lindqvist Studio", createdAt: iso(subDays(now, 21)) },
      { id: uuid(), name: "Maya personal", createdAt: iso(subDays(now, 21)) },
    ];
const [studioGroup, personalGroup] = customers.map((c) => c.id);

let channels: Channel[] = emptyStart
  ? []
  : [
      newChannel({ id: uuid(), provider: "x", name: "Maya Lindqvist", username: "maya_builds", avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(subDays(now, 40)), customerId: personalGroup, timeSlots: [540, 750, 1020] }),
      newChannel({ id: uuid(), provider: "linkedin", name: "Maya Lindqvist", username: "maya-lindqvist", avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(subDays(now, 40)), customerId: personalGroup, timeSlots: [480, 750] }),
      newChannel({ id: uuid(), provider: "facebook", name: "Lindqvist Studio", username: null, avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(subDays(now, 21)), customerId: studioGroup, timeSlots: [600, 1080] }),
      newChannel({ id: uuid(), provider: "instagram", name: "Lindqvist Studio", username: "lindqvist.studio", avatarUrl: null, disabled: false, needsReconnect: true, createdAt: iso(subDays(now, 21)), customerId: studioGroup, timeSlots: [600, 1140] }),
      newChannel({ id: uuid(), provider: "bluesky", name: "Maya", username: "maya.bsky.social", avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(subDays(now, 12)) }),
      newChannel({ id: uuid(), provider: "tiktok", name: "Lindqvist Studio", username: "lindqvist.studio", avatarUrl: null, disabled: true, needsReconnect: false, createdAt: iso(subDays(now, 5)), customerId: studioGroup }),
      newChannel({ id: uuid(), provider: "threads", name: "Maya Lindqvist", username: "maya.makes", avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(subDays(now, 9)), customerId: personalGroup }),
      newChannel({ id: uuid(), provider: "mastodon", name: "Maya", username: "maya", avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(subDays(now, 9)), customerId: personalGroup }),
      // A second X account, so other accounts can repost (plugs, 0.16).
      newChannel({ id: uuid(), provider: "x", name: "Lindqvist Studio", username: "lindqvist_studio", avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(subDays(now, 8)), customerId: studioGroup }),
      newChannel({ id: uuid(), provider: "youtube", name: "Lindqvist Studio", username: "@lindqviststudio", avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(subDays(now, 2)), customerId: studioGroup }),
      newChannel({ id: uuid(), provider: "pinterest", name: "Lindqvist Studio", username: "lindqviststudio", avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(subDays(now, 1)), customerId: studioGroup }),
      newChannel({ id: uuid(), provider: "pinterest-sandbox", name: "Lindqvist Studio", username: "lindqviststudio", avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(subDays(now, 1)), customerId: studioGroup }),
    ];

// Posts on the platform (core 0.18): what each platform allows, as in the core.
for (const p of providers) {
  p.platformPosts =
    p.id === "linkedin"
      ? { available: false, reason: "LinkedIn lets only apps it has approved read your posts, so Posta can't list them. Open the post on LinkedIn and copy its address instead", permissions: ["r_member_social"] }
      : p.id.startsWith("pinterest")
        ? { available: false, reason: `Posta can't list your posts on ${p.name} yet`, permissions: [] }
      : p.id === "tiktok"
        ? { available: true, permissions: ["video.list"], option: "analytics" }
        : p.id === "x"
          ? { available: true, permissions: [], costNote: "X charges your developer app for every read. Listing your latest posts is one read" }
          : { available: true, permissions: [] };
  p.liveEdit = ["mastodon", "linkedin", "facebook", "mock"].includes(p.id)
    ? { available: true, replies: p.id === "mastodon" || p.id === "mock" }
    : { available: false, reason: p.id === "youtube" ? "Posta can't change a video after it is published; change it in YouTube Studio" : `${p.name} doesn't let apps change a post after it is published`, replies: false };
}

const infoOf = (provider: string) => providers.find((p) => p.id === provider);

/** Where a scheduled root post is sent from (the core's plan_send_from, with
 *  facebook.rs platform_scheduling_for: stories and AI-labelled posts stay here). */
// The relay (0.19). `?relay=on` starts with one set up, `?relay=update` with
// an older one (an update is available), `?relay=problem` with one that
// reported a problem.
// `?boards=none`: the Pinterest account has no boards; `?boards=problem`: reading them fails twice, then works.
const boardScene = typeof window !== "undefined" ? new URLSearchParams(window.location.search).get("boards") : null;
let boardsAsked = 0;
const relayScene = typeof window !== "undefined" ? new URLSearchParams(window.location.search).get("relay") : null;
// The real Worker's version (read from relay/worker.ts by vite.config.ts).
const RELAY_VERSION = __POSTA_RELAY_VERSION__;
let relay: { url: string; account: string; at: string; version: number } | null = relayScene
  ? {
      url: "https://posta-relay.posta-1a2b.workers.dev",
      account: "Maya’s Cloudflare account with a fairly long name",
      at: new Date(Date.now() - (relayScene === "problem" ? 3 * 86_400_000 : 4 * 60_000)).toISOString(),
      version: relayScene === "update" ? RELAY_VERSION - 1 : RELAY_VERSION,
    }
  : null;
let relayProblem: string | null =
  relayScene === "problem" ? "The relay could not reach Instagram for the last 3 days: the platform answered 500 Internal Server Error each time. Posts held by the relay are still waiting." : null;
let relayAuto = true;
/** The platforms whose threads and text posts a relay can send in the mock, as in the core. */
// LinkedIn: text posts and their comments (0.25).
const RELAYABLE = new Set(["x", "bluesky", "mastodon", "linkedin", "pinterest", "pinterest-sandbox"]);

function planSendFrom(provider: string, publishAt: string | null | undefined, hasThread: boolean, settings: unknown = {}): SendFrom {
  const s = (settings ?? {}) as Record<string, unknown>;
  const flagged = (v: unknown) => v === true || v === "true";
  const keptHere = provider === "facebook" && (s.post_type === "story" || flagged(s.made_with_ai));
  const ps = keptHere ? null : infoOf(provider)?.platformScheduling;
  // A set-up relay takes scheduled posts of the platforms it can send (see RELAYABLE).
  const here: SendFrom = publishAt && relay && relayAuto && RELAYABLE.has(provider) ? "relay" : "this_computer";
  if (!publishAt || !ps || hasThread) return here;
  return new Date(publishAt).getTime() - Date.now() >= ps.minLeadMinutes * 60_000 ? "platform" : here;
}

// ---------------------------------------------------------------- posts

function seedPost(channelIdx: number, content: string, when: Date, status: PostStatus, mediaIdx: number[] = [], extra: Partial<Post> = {}): Post {
  const ch = channels[channelIdx];
  return {
    id: uuid(),
    groupId: uuid(),
    channelId: ch.id,
    parentId: null,
    content,
    media: mediaIdx.map((i) => toRef(media[i])),
    settings: {},
    status,
    publishAt: iso(when),
    publishedAt: status === "published" ? iso(when) : null,
    releaseUrl: status === "published" ? "https://example.com/post" : null,
    error: null,
    sendFrom: status === "scheduled" ? planSendFrom(ch.provider, iso(when), false) : "this_computer",
    createdAt: iso(subDays(when, 2)),
    updatedAt: iso(subDays(when, 1)),
    delayMinutes: 0,
    tags: [],
    ...extra,
  };
}

/** One post sent to several channels: a row per channel sharing a group, as the composer makes them. */
function seedGroup(channelIdxs: number[], content: string, when: Date, status: PostStatus, mediaIdx: number[] = [], perChannel: Record<number, Partial<Post>> = {}): Post[] {
  const groupId = uuid();
  return channelIdxs.map((c) => seedPost(c, content, when, status, mediaIdx, { groupId, ...perChannel[c] }));
}

const tokenExpired: Partial<Post> = {
  status: "failed",
  publishedAt: null,
  releaseUrl: null,
  error: "Channel disconnected: the access token has expired",
  errorCoded: { code: "provider_disconnected", params: { detail: "the access token has expired" } },
};

let posts: Post[] = emptyStart
  ? []
  : [
      seedPost(0, "Shipping the new export flow today. Two clicks instead of seven, and it finally remembers your last folder.", at(0, 9, 30), "published", [1]),
      seedPost(1, "Three things I learned running our first in-person workshop: start with the mess, let people touch the prototype early, and end ten minutes before you think you should.", at(0, 12), "published", [2]),
      seedPost(2, "We’re open late on Thursday for the winter market. Come say hello and see the new ceramics line.", at(1, 10), "published", [0]),
      seedPost(0, "Small thread on how we price custom commissions, since a few of you asked.", at(1, 16, 15), "failed", [], { error: "Channel disconnected: the access token has expired", errorCoded: { code: "provider_disconnected", params: { detail: "the access token has expired" } } }),
      seedPost(1, "Hiring: we’re looking for a part-time studio assistant, two days a week. Details: https://lindqvist.studio/jobs/assistant", at(2, 8, 45), "published", [], { settings: { shortenLinks: true } }),
      seedPost(0, "Behind the scenes from this week’s photo shoot.", subHours(now, 2), "scheduled", [3]),
      seedPost(2, "Gift cards are back for the holidays, available in the shop and online.", at(3, 11), "scheduled", [6]),
      seedPost(0, "Quick poll: would you rather see more process videos or finished pieces?", at(3, 17, 30), "scheduled"),
      seedPost(1, "Reflecting on a year of running a small studio. Notes on what worked, what didn’t, and what we’re changing in January.", at(4, 9), "scheduled", [2, 3]),
      seedPost(0, "Friday studio playlist is up. Mostly piano, some rain.", at(4, 15), "draft"),
      seedPost(2, "Closed Saturday for inventory. Back Sunday at 10.", at(5, 9), "scheduled"),
      seedPost(1, "Draft: what a good client brief looks like, with an example you can copy.", at(6, 10, 30), "draft", [6]),
      seedPost(4, "Late opening tonight, see you at the market.", at(2, 18), "needs_review", [], {
        error: `This post was sent to ${channels[4]?.name ?? "Bluesky"}, but Posta couldn't confirm it was published. Check the account before posting again, to avoid a duplicate. (the platform did not answer in time)`,
        errorCoded: { code: "needs_review", params: { channel: channels[4]?.name ?? "Bluesky", detail: { code: "no_answer_in_time", params: {} } } },
      }),
      seedPost(3, "New glaze tests from the kiln this morning.", at(4, 12), "scheduled", [0]),
      seedPost(5, "Ten seconds of wheel throwing, slowed down.", at(5, 16), "draft", [5]),
      seedPost(4, "Glaze notes from this week, for anyone who asked about the blue.", at(0, 14), "published"),
      seedPost(6, "What I keep on the studio wall: three rules and one bad sketch.", at(1, 9), "published"),
      seedPost(7, "Open studio on Sunday. Bring a mug you made, any mug.", at(0, 17), "published"),
      // The same post on several channels: one cover with every platform's mark.
      ...seedGroup([0, 1, 6, 7], "Winter market this Thursday: twelve makers, hot cider, and the first look at the new ceramics line.", at(1, 11), "published", [0]),
      ...seedGroup([2, 3, 8], "Studio sale this weekend. Seconds and test pieces at half price, while they last.", at(2, 13), "published", [3], { 3: tokenExpired }),
      ...seedGroup([2, 3, 8, 4], "A peek at the new mug shapes, glazed and fired this week.", at(4, 18), "scheduled", [2, 3]),
      ...seedGroup([0, 1, 6, 4], "Taking two commissions for January. Reply or write in if you'd like one.", at(8, 10), "scheduled"),
      // YouTube: a video still going up, one it holds, and one whose thumbnail it refused.
      seedPost(9, "Glazing the winter mugs, start to finish.", at(5, 11), "publishing", [4], { sendFrom: "platform", upload: { sent: 40_000_000, total: 100_000_000 }, settings: { title: "Glazing the winter mugs", privacy: "public", madeForKids: "no", tags: "glaze, winter mugs" } }),
      seedPost(9, "A walk through the studio.", at(6, 11), "scheduled", [4], { releaseUrl: "https://www.youtube.com/watch?v=mock1", settings: { title: "Studio tour", privacy: "public", madeForKids: "no" } }),
      seedPost(9, "How we pack a mug so it arrives whole.", at(0, 10), "published", [5], { releaseUrl: "https://www.youtube.com/watch?v=mock2", note: "the video is on YouTube, but its thumbnail could not be set (Forbidden). Set it in YouTube Studio. Custom thumbnails need a channel verified by phone: youtube.com/verify", settings: { title: "Packing a mug", privacy: "public", madeForKids: "no" } }),
      // Pinterest: a carousel for everyone, and a pin only the owner sees.
      seedPost(10, "Three glazes on the same mug, side by side.", at(3, 9), "scheduled", [0, 1, 2], { settings: { title: "Three winter glazes", board: "910000000000000001", link: "https://www.example.com/shop/mugs" } }),
      seedPost(11, "First pin from Posta, just to see it work.", at(5, 9), "scheduled", [2], { settings: { title: "Trying the test area", board: "910000000000000002" } }),
      ...seedGroup([2, 3], "Holiday opening hours, so nobody comes to a locked door.", at(10, 12), "draft", [6]),
    ].map((p) => {
      // Keep seeded statuses consistent with the real clock.
      const t = new Date(p.publishAt!).getTime();
      if (p.status === "scheduled" && t < Date.now() - 3 * 60 * 60 * 1000) return { ...p, status: "published" as const, publishedAt: p.publishAt };
      if (p.status === "published" && t > Date.now()) return { ...p, status: "scheduled" as const, publishedAt: null, releaseUrl: null };
      return p;
    });

// A scheduled X thread: a root and two replies, 15 and 30 minutes apart.
function seedThread(channelIdx: number, when: Date, parts: string[], gap = 15) {
  if (emptyStart) return;
  const root = seedPost(channelIdx, parts[0], when, "scheduled");
  const made = [root];
  parts.slice(1).forEach((text, i) => {
    const prev = made[made.length - 1];
    made.push({ ...root, id: uuid(), parentId: prev.id, content: text, media: [], publishAt: iso(new Date(when.getTime() + (i + 1) * gap * 60_000)), delayMinutes: gap });
  });
  posts = [...posts, ...made];
}
seedThread(0, at(5, 14), [
  "How we price custom commissions, the short version:",
  "1. Materials and kiln time, at cost. 2. Our hours at a fixed studio rate. 3. A small buffer for the pieces that crack.",
  "We send the breakdown with every quote. Nobody has ever asked us to hide it.",
]);

// A Facebook thread caught halfway: the first post is live, the first reply
// is going out, the last one waits for it (shows each reply's own status).
(function seedPartThread() {
  if (emptyStart) return;
  const start = new Date(Date.now() - 40 * 60_000);
  const root = seedPost(2, "Kiln opening tonight: the celadon batch.", start, "published", [], { publishedAt: iso(start), releaseUrl: "https://www.facebook.com/example" });
  const r1: Post = { ...root, id: uuid(), parentId: root.id, content: "First look: the big bowl survived.", status: "publishing", publishedAt: null, releaseUrl: null, publishAt: iso(new Date(start.getTime() + 30 * 60_000)), delayMinutes: 30 };
  const r2: Post = { ...r1, id: uuid(), parentId: r1.id, content: "Prices go up on the shop page tomorrow.", status: "scheduled", publishAt: iso(new Date(start.getTime() + 90 * 60_000)), delayMinutes: 60 };
  posts = [...posts, root, r1, r2];
})();

// The core's attempt log, per post id.
const attemptLog = new Map<string, Attempt[]>();
for (const p of posts) {
  if (p.status === "failed")
    attemptLog.set(p.id, [
      { attempt: 1, outcome: "retry", message: "X answered 503 (service unavailable). Trying again in 1 minute." },
      { attempt: 2, outcome: "retry", message: "X answered 503 (service unavailable). Trying again in 5 minutes." },
      { attempt: 3, outcome: "failed", message: p.error ?? "Failed" },
    ]);
  if (p.status === "needs_review") attemptLog.set(p.id, [{ attempt: 1, outcome: "unknown", message: "The connection closed before Bluesky answered." }]);
  if (p.status === "published") attemptLog.set(p.id, [{ attempt: 1, outcome: "ok", message: null }]);
}

// ---------------------------------------------------------------- settings and rules

const LATE_KEY = "posta.mock.lateWindowMinutes";

/** Minutes late a post may be and still be sent without asking (core default 10). */
let lateWindowMinutes = (() => {
  try {
    const v = Number(localStorage.getItem(LATE_KEY));
    return Number.isFinite(v) && v > 0 ? v : 10;
  } catch {
    return 10;
  }
})();

/** Posts the user chose to send although they are late. */
const lateOk = new Set<string>();

const dueAt = (p: Post) => (p.publishAt ? new Date(p.publishAt).getTime() : null);
const parentPublished = (p: Post) => !p.parentId || posts.find((x) => x.id === p.parentId)?.status === "published";

const isLate = (p: Post) => {
  const t = dueAt(p);
  return p.status === "scheduled" && t !== null && !lateOk.has(p.id) && parentPublished(p) && t < Date.now() - lateWindowMinutes * 60_000;
};

/** Ids of the replies after `id` in its thread, in order. */
function descendants(id: string): string[] {
  const out: string[] = [];
  let cur = id;
  for (;;) {
    const next = posts.find((p) => p.parentId === cur);
    if (!next) return out;
    out.push(next.id);
    cur = next.id;
  }
}

function requirePost(id: string) {
  const p = posts.find((x) => x.id === id);
  if (!p) throw new Error(`Could not find post ${id}. It may have been deleted.`);
  return p;
}

function requireChannel(id: string) {
  const c = channels.find((x) => x.id === id);
  if (!c) throw new PostaError("not_found", `Could not find channel ${id}. It may have been deleted.`);
  return c;
}

function refsFor(ids: string[] = []): MediaRef[] {
  return ids.map((id) => {
    const m = media.find((x) => x.id === id);
    if (!m) throw new Error(`Could not find media ${id}. It may have been deleted.`);
    return toRef(m);
  });
}

// ---------------------------------------------------------------- change events

const listeners = new Set<() => void>();

/** Mock stand-in for the `posta://changed` event. */
export function onMockChange(cb: () => void): () => void {
  listeners.add(cb);
  return () => listeners.delete(cb);
}

const changed = () => listeners.forEach((cb) => cb());

/** For the 0.13 mocks (composerMock.ts): the media library and the posts. */
export const mockStore = {
  media: (id: string): Media | undefined => media.find((m) => m.id === id),
  setMedia(next: Media) {
    media = media.map((m) => (m.id === next.id ? next : m));
    changed();
  },
  post: (id: string): Post | undefined => posts.find((p) => p.id === id),
  /** For the 0.16 mocks (plugMock.ts). */
  channels: (): Channel[] => channels,
  posts: (): Post[] => posts,
  thread(id: string): Post[] {
    const out: Post[] = [];
    let cur = posts.find((p) => p.id === id);
    while (cur) {
      out.push(cur);
      const parent: Post = cur;
      cur = posts.find((p) => p.parentId === parent.id);
    }
    return out;
  },
};

// ---------------------------------------------------------------- series and library (additions 0.5)

let seriesList: Series[] = [];
/** First posts of occurrences edited on their own. */
const detached = new Set<string>();
let tagList: Omit<Tag, "posts">[] = [];
let templates: Template[] = [];
let signatures: Signature[] = [];
let sets: PostSet[] = [];

const TAG_COLORS = ["#2563eb", "#16a34a", "#d97706", "#db2777", "#7c3aed", "#0891b2"];

function rootOf(id: string): string {
  let p = requirePost(id);
  while (p.parentId) p = requirePost(p.parentId);
  return p.id;
}

function findTag(name: string) {
  return tagList.find((t) => t.name.toLowerCase() === name.trim().toLowerCase());
}

/** Tag names, made to exist, deduplicated (case ignored), in their saved spelling. */
function ensureTags(names: string[]): string[] {
  const out: string[] = [];
  for (const raw of names) {
    const name = raw.trim();
    if (!name) continue;
    let t = findTag(name);
    if (!t) {
      t = { id: uuid(), name, color: TAG_COLORS[tagList.length % TAG_COLORS.length] };
      tagList = [...tagList, t];
    }
    if (!out.includes(t.name)) out.push(t.name);
  }
  return out;
}

function setGroupTags(groupId: string, names: string[]) {
  const tags = ensureTags(names);
  for (const p of posts) if (p.groupId === groupId) p.tags = [...tags];
}

const unsent = (p: Post) => p.status !== "published" && p.status !== "publishing";

/** Creates one occurrence of `s` at `at`; returns its posts. */
function makeOccurrence(s: Series, at: Date): Post[] {
  const made = createPosts({ ...s.post, mode: "schedule", publishAt: iso(at) }, "scheduled", iso(at));
  const groupId = made[0]?.groupId;
  for (const p of made) p.seriesId = s.id;
  if (groupId) setGroupTags(groupId, s.tags);
  s.lastAt = iso(at);
  s.upcoming = upcomingSlots(s.repeat, new Date(s.startsAt), at).map(iso);
  return made;
}

/** Creates occurrences whose time has come (missed ones become late posts, at most 10). */
function materializeSeries(): boolean {
  let any = false;
  const now = new Date();
  for (const s of seriesList) {
    if (s.stoppedAt || new Date(s.lastAt) > now) continue;
    const due: Date[] = [];
    let t = new Date(s.lastAt);
    for (;;) {
      const n = nextSlot(s.repeat, new Date(s.startsAt), t);
      if (!n) break;
      due.push(n);
      if (n > now) break;
      t = n;
      if (due.length > 400) break;
    }
    const future = due.filter((d) => d > now);
    const missed = due.filter((d) => d <= now).slice(-10);
    for (const d of [...missed, ...future]) makeOccurrence(s, d);
    any = any || due.length > 0;
  }
  return any;
}

/** Writes the posts of `args` (already checked). Shared by create_post, series and copies. */
function createPosts(args: NewPost, status: PostStatus, publishAt: string | null): Post[] {
  const thread = args.thread ?? [];
  const rootMedia = refsFor(args.media);
  const threadMedia = thread.map((t) => refsFor(t.media));
  const groupId = uuid();
  const stamp = iso(new Date());
  const created: Post[] = [];
  for (const channelId of args.channelIds) {
    const ch = requireChannel(channelId);
    const override = args.perChannel?.[channelId];
    const root: Post = {
      id: uuid(),
      groupId,
      channelId,
      parentId: null,
      content: override?.content ?? args.content,
      media: rootMedia,
      settings: override?.settings ?? {},
      status,
      publishAt,
      publishedAt: null,
      releaseUrl: null,
      error: null,
      sendFrom: status === "scheduled" && args.mode !== "now" ? planSendFrom(ch.provider, publishAt, thread.length > 0, override?.settings ?? {}) : "this_computer",
      createdAt: stamp,
      updatedAt: stamp,
      delayMinutes: 0,
      tags: [],
    };
    created.push(root);
    let parent = root;
    let at = publishAt ? new Date(publishAt).getTime() : null;
    thread.forEach((item, i) => {
      at = at === null ? null : at + (item.delayMinutes ?? 0) * 60_000;
      const child: Post = { ...root, id: uuid(), parentId: parent.id, content: item.content, media: threadMedia[i], settings: {}, publishAt: at === null ? null : iso(new Date(at)), sendFrom: "this_computer", delayMinutes: item.delayMinutes ?? 0 };
      created.push(child);
      parent = child;
    });
  }
  posts = [...posts, ...created];
  return created;
}

function requireSeries(id: string): Series {
  const s = seriesList.find((x) => x.id === id);
  if (!s) throw new PostaError("not_found", `Could not find recurring post ${id}. It may have been deleted.`);
  return s;
}

/** The upcoming occurrences of a series, sorted into what a series change may touch. */
function upcomingOf(s: Series) {
  const roots = posts.filter((p) => p.seriesId === s.id && !p.parentId && unsent(p));
  return {
    free: roots.filter((p) => !detached.has(p.id) && p.sendFrom !== "platform"),
    onPlatform: roots.filter((p) => p.sendFrom === "platform"),
    keptEdited: roots.filter((p) => detached.has(p.id) && p.sendFrom !== "platform"),
  };
}

function removeOccurrences(roots: Post[]) {
  const gone = new Set(roots.flatMap((r) => [r.id, ...descendants(r.id)]));
  posts = posts.filter((p) => !gone.has(p.id));
}

function nameOk(name: string, what: string) {
  if (!name.trim()) throw new PostaError("invalid", `Give the ${what} a name`);
}

const stampNew = () => {
  const t = iso(new Date());
  return { createdAt: t, updatedAt: t };
};

/** Plays the scheduler: sends due posts that are not too late. */
function schedulerTick() {
  const now = Date.now();
  let any = materializeSeries();
  for (const p of posts) {
    const t = dueAt(p);
    if (p.status !== "scheduled" || t === null || t > now || !parentPublished(p)) continue;
    if (isLate(p)) continue;
    // A turned-off channel sends nothing; its posts wait.
    if (channels.find((c) => c.id === p.channelId)?.disabled) continue;
    const stamp = iso(new Date());
    Object.assign(p, { status: "published", publishedAt: stamp, releaseUrl: "https://example.com/post", error: null, updatedAt: stamp });
    const log = attemptLog.get(p.id) ?? [];
    attemptLog.set(p.id, [...log, { attempt: log.length + 1, outcome: "ok", message: null }]);
    lateOk.delete(p.id);
    any = true;
  }
  if (any) changed();
}

if (typeof window !== "undefined") setInterval(schedulerTick, 2_000);

// ---------------------------------------------------------------- sign-in, hosting, validation

function accountsFor(provider: string): AccountOption[] {
  if (provider === "facebook")
    return [
      { id: "page-1", name: "Lindqvist Studio", username: null },
      { id: "page-2", name: "Winter Market Collective", username: null },
    ];
  if (provider === "instagram" || provider === "instagram-facebook")
    return [
      { id: "ig-1", name: "Lindqvist Studio", username: "lindqvist.studio" },
      { id: "ig-2", name: "Maya makes", username: "maya.makes" },
    ];
  return [];
}

interface MockSession {
  id: string;
  provider: string;
  fields: Record<string, unknown>;
  state: string;
  /** Sign-in choices asked for (`optionalScopes` keys). */
  options?: string[];
  /** Choices the "platform" did not grant (App ID with "decline" in it), kept for the choose step. */
  declined?: DeclinedOption[];
  timer?: ReturnType<typeof setTimeout>;
  outcome?: { ok: ConnectOutcome } | { error: PostaError };
  waiters: { resolve: (r: ConnectOutcome) => void; reject: (e: Error) => void }[];
}

const sessions = new Map<string, MockSession>();
/** App credentials saved per provider after a sign-in (core: oauth-app:<provider>). */
const savedApps = new Map<string, Record<string, unknown>>();
/** The sign-in choices each channel was granted (core granted_options); Threads and unknown channels have none. */
const grantedByChannel = new Map<string, string[]>();

function settled(o: NonNullable<MockSession["outcome"]>): ConnectOutcome {
  if ("error" in o) throw o.error;
  return structuredClone(o.ok);
}

function endedSession(): PostaError {
  return new PostaError("not_found", "Could not find this sign-in session. It may have been deleted.");
}

/** Adds a channel, or updates the one of the same account (that is how a channel is reconnected). */
function connect(provider: string, name: string, username: string | null): Channel {
  // A local name or picture stays: only the platform's are refreshed.
  const existing = channels.find((c) => c.provider === provider && c.platformName === name && c.username === username);
  if (existing) {
    existing.needsReconnect = false;
    return existing;
  }
  const ch = newChannel({ id: uuid(), provider, name, username, avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(new Date()) });
  channels = [...channels, ch];
  return ch;
}

/** The browser came back: decide what the sign-in gave. */
function settleSession(s: MockSession) {
  if (s.outcome) return;
  clearTimeout(s.timer);
  const p = infoOf(s.provider)!;
  const values = Object.values(s.fields).join(" ").toLowerCase();
  if (values.includes("wrong") || values.includes("invalid")) {
    s.outcome = { error: new PostaError("provider_bad_body", `${p.name} said the app keys aren’t valid. Check that you copied the whole ${p.fields[0].label.toLowerCase()}, with no spaces at the ends.`) };
  } else if (p.id === "instagram-facebook" && values.includes("nopages")) {
    // An App ID with "nopages" in it: the sign-in works but shares no Page (seen live, 2026-12-10). Core instagram_facebook.rs list_accounts.
    savedApps.set(p.id, s.fields);
    s.outcome = {
      error: new PostaError(
        "provider_bad_body",
        "Facebook shared no Pages with Posta. Your Instagram account must be linked to a Facebook Page you manage, and that Page must be shared with your app. On Facebook, open Settings & privacy > Settings > Business integrations, choose your app, View and edit, tick the Page and the Instagram account, then sign in again",
      ),
    };
  } else if (values.includes("badscope") && s.options?.length) {
    // An App ID with "badscope" in it: the platform comes back refusing the
    // chosen permissions (core connect.rs callback_error, `sign_in_scope_refused`).
    const chosen = (OPTIONAL_SCOPES[p.id] ?? []).filter((o) => s.options!.includes(o.key));
    const permission = chosen.flatMap((o) => o.scopes).join(" and ");
    const app = chosen[0]?.app || "developer app";
    s.outcome = {
      error: new PostaError("connect", `The sign-in was refused because your ${app} doesn't have ${permission} yet. Add it there first, or connect again without that choice`, {
        code: "sign_in_scope_refused",
        params: { app, permission },
      }),
    };
  } else {
    savedApps.set(p.id, s.fields);
    // An App ID with "decline" in it: the sign-in works, but the chosen
    // permissions are not granted (core connect.rs declined_options).
    const chosen = (OPTIONAL_SCOPES[p.id] ?? []).filter((o) => s.options?.includes(o.key));
    const declined: DeclinedOption[] = values.includes("decline")
      ? chosen.map((o) => {
          const permission = o.scopes.join(" and ");
          const app = o.app || "developer app";
          return {
            key: o.key,
            label: o.label,
            permissions: o.scopes,
            message: `Connected without “${o.label}”: ${permission} was not granted at sign-in. To turn it on later, add ${permission} to your ${app}, then reconnect the channel in Channels with that choice ticked.`,
            messageCoded: { code: "option_not_granted", params: { option: o.label, permission, app } },
          };
        })
      : [];
    s.declined = declined;
    const granted = chosen.map((o) => o.key).filter((k) => !declined.some((d) => d.key === k));
    if (p.accountSelection) {
      s.outcome = { ok: { status: "chooseAccount", sessionId: s.id, accounts: accountsFor(p.id), ...(declined.length ? { declined } : {}) } };
      s.options = granted;
    } else {
      const names: Record<string, [string, string]> = { x: ["Maya Lindqvist", "maya_builds"], linkedin: ["Maya Lindqvist", "maya-lindqvist"], tiktok: ["Lindqvist Studio", "lindqvist.studio"] };
      const [name, username] = names[p.id] ?? [`${p.name} account`, ""];
      const ch = connect(p.id, name, username || null);
      grantedByChannel.set(ch.id, granted);
      s.outcome = { ok: { status: "connected", channel: structuredClone(ch), ...(declined.length ? { declined } : {}) } };
      sessions.delete(s.id);
    }
  }
  const o = s.outcome;
  s.waiters.splice(0).forEach((w) => ("error" in o ? w.reject(o.error) : w.resolve(structuredClone(o.ok))));
  if ("error" in o) sessions.delete(s.id);
}

let bucket: BucketConfig | null = null;

// The relay (0.19): set up with any token except one containing "wrong".
// Its state is declared with planSendFrom, which reads it while seeding.
const relayStatusNow = (): RelayStatus => ({
  setUp: !!relay,
  url: relay?.url ?? null,
  auto: relayAuto,
  deployedVersion: relay?.version ?? null,
  bundledVersion: RELAY_VERSION,
  updateAvailable: !!relay && relay.version < RELAY_VERSION,
  accountName: relay?.account ?? null,
  bucket: relay && bucket?.endpoint.includes("r2.cloudflarestorage.com") ? bucket.bucket : null,
  lastContact: relay?.at ?? null,
  lastProblem: relay ? relayProblem : null,
  postsHeld: posts.filter((p) => p.sendFrom === "relay" && p.relayState).length,
  relay: null,
  nextRun: null,
  dailyRequestsEstimate: 4320,
  freeRequestsPerDay: 100000,
});

function checkBucket(c: BucketConfig) {
  if (c.endpoint.trim() && !/^https?:\/\//.test(c.endpoint.trim())) throw new PostaError("invalid", "The endpoint should be a web address starting with https://");
  if (!c.region.trim()) throw new PostaError("invalid", "Enter the region (auto for Cloudflare R2)");
  if (!c.bucket.trim()) throw new PostaError("invalid", "Enter the bucket name");
  if (!c.accessKeyId.trim()) throw new PostaError("invalid", "Enter the access key ID");
  if (!c.secretAccessKey.trim()) throw new PostaError("invalid", "Enter the secret access key");
  if (c.publicBaseUrl?.trim() && !/^https:\/\//.test(c.publicBaseUrl.trim())) throw new PostaError("invalid", "The public address must start with https://, or Instagram won’t fetch from it");
}

/** The core's check_settings: required, number, on/off, known choice, length. */
function checkSettings(fields: SettingField[], settings: Record<string, unknown>): string | null {
  for (const f of fields) {
    const v = settings[f.key];
    const empty = v === undefined || v === null || (typeof v === "string" && !v.trim()) || (Array.isArray(v) && !v.length);
    if (empty) {
      if (f.required) return `${f.label} is required`;
      continue;
    }
    if (f.kind === "number" && typeof v !== "number") return `${f.label} must be a number`;
    if (f.kind === "checkbox" && typeof v !== "boolean") return `${f.label} must be on or off`;
    if (f.kind === "select" && f.options.length && !f.options.some((o) => o.value === String(v))) return `${f.label} has an unknown choice \`${String(v)}\``;
    if (f.maxLength && typeof v === "string" && [...v].length > f.maxLength) return `${f.label} can be at most ${f.maxLength} characters`;
  }
  return null;
}

/** The checks create_post runs for posts that will be sent (the core's plan_posts). */
function checkPost(args: NewPost, scheduled: boolean) {
  if (!args.channelIds.length) throw new PostaError("invalid", "Pick at least one channel");
  const thread = args.thread ?? [];
  const rootMedia = refsFor(args.media);
  const threadMedia = thread.map((t) => refsFor(t.media));
  const hasMedia = rootMedia.length > 0 || threadMedia.some((m) => m.length > 0);
  for (const channelId of args.channelIds) {
    const ch = channels.find((c) => c.id === channelId);
    if (!ch) throw new PostaError("not_found", `Could not find channel ${channelId}. It may have been deleted.`);
    const info = infoOf(ch.provider);
    if (!info) throw new PostaError("invalid", `Unknown platform \`${ch.provider}\``);
    const override = args.perChannel?.[channelId];
    const content = override?.content ?? args.content;
    if (thread.length && !info.supportsThreads) throw new PostaError("invalid", `${info.name} does not support threads`);
    if (hasMedia && !info.supportsMedia) throw new PostaError("invalid", `${info.name} does not support media`);
    if (!scheduled) continue;
    if (hasMedia && info.needsMediaHost && !bucket)
      throw new PostaError("media_host_required", `${info.name} fetches media from a web address. Connect a storage bucket in Settings first`);
    const problem = checkSettings(info.settingsFields, (override?.settings ?? {}) as Record<string, unknown>);
    if (problem) throw new PostaError("invalid", `${info.name}: ${problem}`);
    for (const text of [content, ...thread.map((t) => t.content)]) {
      const n = countStored(text, { platform: ch.provider, format: info.mentionFormat });
      if (n > info.maxLength) {
        // As the core writes it: "<platform>: <platform> posts can be at most ...", with its code.
        const inner = { code: "posts_too_long", params: { platform: info.name, max: info.maxLength, count: n } };
        throw new PostaError("invalid", `${info.name}: ${info.name} posts can be at most ${info.maxLength} characters (this one has ${n})`, { code: "platform_problem", params: { platform: info.name, detail: inner } });
      }
    }
  }
}

// ---------------------------------------------------------------- commands

// ---------------------------------------------------------------- analytics
//
// Add `?analyticsEmpty` to the URL to see platforms answering with no data.
// Facebook answers with daily series and the previous period, Instagram
// (Lindqvist Studio) was connected without the statistics permission, TikTok
// gives snapshot counts. Additions 0.14: X gives totals over the period's
// posts, Threads daily views plus period totals with the period before,
// Bluesky and Mastodon follower counts as of now; LinkedIn says why it has
// none.

const analyticsEmpty = typeof window !== "undefined" && new URLSearchParams(window.location.search).has("analyticsEmpty");

/** A repeatable wobble from a string, 0..1. */
function noise(seed: string, i: number) {
  let h = 2166136261;
  for (const c of `${seed}:${i}`) h = Math.imul(h ^ c.charCodeAt(0), 16777619);
  return ((h >>> 0) % 1000) / 1000;
}

const ymd = (d: Date) => d.toISOString().slice(0, 10);

function series(seed: string, days: number, offset: number, base: number, spread: number) {
  return Array.from({ length: days }, (_, i) => {
    const day = subDays(now, offset + days - i);
    const weekly = 1 + 0.25 * Math.sin((day.getTime() / 86_400_000) * ((2 * Math.PI) / 7));
    return { date: ymd(day), value: Math.round(base * weekly + spread * noise(seed, offset + days - i)) };
  });
}

function totalOf(m: Pick<AnalyticsMetric, "data" | "aggregation" | "percent">): number | null {
  const v = m.data.map((p) => p.value);
  if (!v.length) return null;
  const sum = v.reduce((a, b) => a + b, 0);
  if (m.aggregation === "latest") return v[v.length - 1];
  if (m.aggregation === "average" || m.percent) return Math.round((sum / v.length) * 100) / 100;
  return sum;
}

function metricOf(label: string, aggregation: AnalyticsMetric["aggregation"], data: AnalyticsMetric["data"], extra: Partial<AnalyticsMetric> = {}): AnalyticsMetric {
  const m = { label, aggregation, data, percent: false, total: null as number | null, ...extra };
  m.total = totalOf(m);
  return m;
}

const single = (label: string, value: number, extra: Partial<AnalyticsMetric> = {}) => metricOf(label, "sum", [{ date: ymd(now), value }], extra);

function facebookPage(channelId: string, days: number): AnalyticsMetric[] {
  const make = (offset: number) => [
    metricOf("Page Impressions", "average", series(`${channelId}imp`, days, offset, 420, 260)),
    metricOf("Media views", "sum", series(`${channelId}views`, days, offset, 900, 700)),
    metricOf("Posts Engagement", "sum", series(`${channelId}eng`, days, offset, 60, 55)),
    metricOf("Page followers", "sum", series(`${channelId}fol`, days, offset, 4, 7)),
  ];
  const cur = make(0);
  const prev = make(days);
  return cur.map((m, i) => ({
    ...m,
    previous: { total: prev[i].total ?? 0, from: ymd(subDays(now, 2 * days)), to: ymd(subDays(now, days)) },
  }));
}

function tiktokAccount(channelId: string): AnalyticsMetric[] {
  const latest = (label: string, value: number) => metricOf(label, "latest", [{ date: ymd(now), value }]);
  const n = (i: number) => noise(channelId, i);
  return [
    latest("Followers", 12_480 + Math.round(n(1) * 300)),
    latest("Following", 182),
    latest("Total Likes", 241_300 + Math.round(n(2) * 2000)),
    latest("Videos", 64),
    latest("Views", 88_420 + Math.round(n(3) * 5000)),
    latest("Recent Likes", 6_310),
    latest("Recent Comments", 412),
    latest("Recent Shares", 287),
  ];
}

/** X: the period's own posts, public_metrics added up (x.rs channel_analytics). */
function xAccount(channelId: string, days: number): AnalyticsMetric[] {
  const n = (i: number) => noise(`${channelId}:${days}`, i);
  const k = days / 7;
  return [
    single("Impressions", Math.round(k * (8_400 + n(1) * 3_000))),
    single("Likes", Math.round(k * (310 + n(2) * 120))),
    single("Reposts", Math.round(k * (42 + n(3) * 20))),
    single("Replies", Math.round(k * (57 + n(4) * 30))),
    single("Quotes", Math.round(k * (6 + n(5) * 6))),
    single("Bookmarks", Math.round(k * (24 + n(6) * 15))),
  ];
}

/** Threads: views per day, the rest as period totals, with the period before (threads.rs). */
function threadsProfile(channelId: string, days: number): AnalyticsMetric[] {
  const make = (offset: number) => {
    const n = (i: number) => noise(`${channelId}:${offset}`, i);
    const k = days / 7;
    return [
      metricOf("Views", "sum", series(`${channelId}views`, days, offset, 260, 240)),
      single("Likes", Math.round(k * (90 + n(1) * 60))),
      single("Replies", Math.round(k * (18 + n(2) * 14))),
      single("Reposts", Math.round(k * (7 + n(3) * 8))),
      single("Quotes", Math.round(k * (2 + n(4) * 4))),
    ];
  };
  const cur = make(0);
  const prev = make(days);
  return cur.map((m, i) => ({
    ...m,
    previous: { total: prev[i].total ?? 0, from: ymd(subDays(now, 2 * days)), to: ymd(subDays(now, days)) },
  }));
}

/** Bluesky and Mastodon: profile counts as of now (bluesky.rs, mastodon.rs). */
function profileCounts(channelId: string, provider: string): AnalyticsMetric[] {
  const latest = (label: string, value: number) => metricOf(label, "latest", [{ date: ymd(now), value }]);
  const n = (i: number) => noise(channelId, i);
  const base = provider === "bluesky" ? 1_520 : 480;
  return [latest("Followers", base + Math.round(n(1) * 60)), latest("Following", provider === "bluesky" ? 310 : 120), latest("Posts", provider === "bluesky" ? 842 : 960)];
}

function channelStats(ch: Channel, days: number): AnalyticsMetric[] {
  switch (ch.provider) {
    case "tiktok":
      return tiktokAccount(ch.id);
    case "x":
      return xAccount(ch.id, days);
    case "threads":
      return threadsProfile(ch.id, days);
    case "bluesky":
    case "mastodon":
      return profileCounts(ch.id, ch.provider);
    default:
      return facebookPage(ch.id, days);
  }
}

function postStats(post: Post, provider: string): AnalyticsMetric[] {
  const n = (i: number) => noise(post.id, i);
  if (provider === "facebook") {
    const like = 20 + Math.round(n(1) * 60);
    const love = Math.round(n(2) * 20);
    const haha = Math.round(n(3) * 6);
    return [
      single("Impressions", 900 + Math.round(n(4) * 2400)),
      single("Reactions", like + love + haha, {
        breakdowns: [{ label: "Reaction", values: [{ label: "Like", value: like }, { label: "Love", value: love }, { label: "Haha", value: haha }, { label: "Wow", value: 0 }, { label: "Sad", value: 0 }, { label: "Angry", value: 0 }] }],
      }),
      single("Clicks", 40 + Math.round(n(5) * 90)),
      single("Clicks by Type", 40 + Math.round(n(5) * 90), {
        breakdowns: [{ label: "Click type", values: [{ label: "Link clicks", value: 22 }, { label: "Photo views", value: 18 + Math.round(n(5) * 90) }, { label: "Video plays", value: 0 }, { label: "Other clicks", value: 0 }] }],
      }),
    ];
  }
  if (provider === "tiktok")
    return [single("Views", 3000 + Math.round(n(1) * 9000)), single("Likes", 200 + Math.round(n(2) * 700)), single("Comments", Math.round(n(3) * 60)), single("Shares", Math.round(n(4) * 40))];
  if (provider === "x")
    return [
      single("Impressions", 1800 + Math.round(n(1) * 4000)),
      single("Likes", 40 + Math.round(n(2) * 90)),
      single("Reposts", Math.round(n(3) * 14)),
      single("Replies", Math.round(n(4) * 20)),
      single("Quotes", Math.round(n(5) * 4)),
      single("Bookmarks", Math.round(n(6) * 12)),
    ];
  if (provider === "threads")
    return [single("Views", 600 + Math.round(n(1) * 1500)), single("Likes", 20 + Math.round(n(2) * 60)), single("Replies", Math.round(n(3) * 12)), single("Reposts", Math.round(n(4) * 6)), single("Quotes", Math.round(n(5) * 3))];
  if (provider === "bluesky")
    return [single("Likes", 12 + Math.round(n(1) * 50)), single("Reposts", Math.round(n(2) * 9)), single("Replies", Math.round(n(3) * 7)), single("Quotes", Math.round(n(4) * 3)), single("Bookmarks", Math.round(n(5) * 5))];
  if (provider === "mastodon") return [single("Favorites", 8 + Math.round(n(1) * 30)), single("Boosts", Math.round(n(2) * 10)), single("Replies", Math.round(n(3) * 6)), single("Quotes", Math.round(n(4) * 2))];
  return [single("Views", 1200 + Math.round(n(1) * 3000)), single("Reach", 900 + Math.round(n(2) * 2000)), single("Likes", 80 + Math.round(n(3) * 200)), single("Comments", Math.round(n(4) * 30)), single("Saves", Math.round(n(5) * 40))];
}

/** The core's Linkedin::analytics_unavailable (linkedin.rs). */
const LINKEDIN_NO_STATS =
  "LinkedIn shares statistics only with apps it has approved for its Community Management API, after a review. Posta connects your personal profile with LinkedIn's self-serve products (Share on LinkedIn and Sign in with LinkedIn), which can publish posts but can't read follower counts or post statistics. Open your post on LinkedIn to see its numbers.";

function analyticsGate(ch: Channel): Pick<ChannelAnalytics, "status" | "reason" | "permission"> | null {
  const p = infoOf(ch.provider);
  const name = p?.name ?? ch.provider;
  const support = ANALYTICS_SUPPORT[ch.provider];
  if (ch.provider === "linkedin") return { status: "notAvailable", reason: LINKEDIN_NO_STATS, permission: null };
  if (!support) return { status: "notAvailable", reason: `Posta can't read statistics from ${name} yet. They are planned for a later version.`, permission: null };
  if (ch.provider === "instagram")
    return {
      status: "needsPermission",
      reason: `Statistics need the ${support.permissions.join(" and ")} permission, which this channel was connected without. Add it to your ${name} developer app, then reconnect the channel in Channels with "Also read statistics (Analytics)" turned on.`,
      permission: { option: "analytics", label: "Also read statistics (Analytics)", permissions: support.permissions },
    };
  return null;
}

export const mock = {
  // The assistant (./agentMock.ts): a scripted turn.
  ...makeAgentMock({ channels: () => channels.filter((c) => !c.disabled) }),
  // AI writing (./aiMock.ts): canned answers.
  ...makeAiMock({
    channel: (id) => channels.find((c) => c.id === id),
    info: (provider) => infoOf(provider),
    importMedia: async (path, mime, size): Promise<Media> => {
      const m: Media = { id: uuid(), path, mime, size, width: null, height: null, alt: null, createdAt: iso(new Date()) };
      media = [m, ...media];
      return structuredClone(m);
    },
  }),

  async providers(): Promise<ProviderInfo[]> {
    await delay();
    return structuredClone(providers.map((p) => (p.authKind === "oauth" ? { ...p, oauth: oauthFor(p.id) } : p)));
  },

  async channels(): Promise<Channel[]> {
    await delay();
    return structuredClone(channels);
  },

  async add_channel(args: { provider: string; fields: Record<string, string> }): Promise<Channel> {
    await delay(900);
    const p = providers.find((x) => x.id === args.provider);
    if (!p) throw new Error(`Unknown provider \`${args.provider}\``);
    for (const f of p.fields) {
      if (!args.fields[f.key]?.trim()) throw new Error(`${f.label} is missing.`);
    }
    const values = Object.values(args.fields).join(" ").toLowerCase();
    if (values.includes("wrong") || values.includes("invalid")) {
      throw new Error(`${p.name} did not accept these details. Check that you copied the whole value, with no spaces at the ends.`);
    }
    const first = args.fields[p.fields[0].key];
    let name = `${p.name} account`;
    let username: string | null = null;
    if (p.id === "mock") {
      name = first;
      username = first.toLowerCase();
    } else if (p.id === "bluesky") {
      username = args.fields.identifier;
      name = username.split(".")[0];
    }
    const existing = channels.find((c) => c.provider === p.id && c.platformName === name && c.username === username);
    if (existing) {
      // Connecting the same account again is how a channel is reconnected.
      existing.needsReconnect = false;
      return structuredClone(existing);
    }
    const ch = newChannel({ id: uuid(), provider: p.id, name, username, avatarUrl: null, disabled: false, needsReconnect: false, createdAt: iso(new Date()) });
    channels = [...channels, ch];
    return structuredClone(ch);
  },

  async remove_channel(args: { id: string }): Promise<void> {
    await mock.disconnect_channel(args);
  },

  /** Like the core: revokes first where the platform has a revoke endpoint (TikTok), then removes. */
  async disconnect_channel(args: { id: string }): Promise<ChannelRemoval> {
    await delay(400);
    const ch = requireChannel(args.id);
    const supported = !!infoOf(ch.provider)?.revokesAccess;
    const stillHeld = await mock.held_count(args);
    channels = channels.filter((c) => c.id !== args.id);
    posts = posts.filter((p) => p.channelId !== args.id);
    return { revokeSupported: supported, revoked: supported, revokeError: null, stillHeld };
  },

  async held_by(args: { id: string }): Promise<Held | null> {
    const p = requirePost(args.id);
    const info = infoOf(requireChannel(p.channelId).provider);
    return p.status === "scheduled" && p.releaseUrl && info ? { platform: info.name, deletedThere: !!info.managesHeld } : null;
  },

  async held_count(args: { id: string }): Promise<number> {
    return posts.filter((p) => p.channelId === args.id && p.status === "scheduled" && p.releaseUrl).length;
  },

  async create_post(args: NewPost): Promise<Post[]> {
    await delay(300);
    if (!args.channelIds.length) throw new Error("Pick at least one channel");
    const now = new Date();
    let status: PostStatus;
    let publishAt: string | null;
    if (args.mode === "draft") {
      status = "draft";
      publishAt = args.publishAt ?? null;
    } else if (args.mode === "now") {
      status = "scheduled";
      publishAt = iso(now);
    } else {
      if (!args.publishAt) throw new Error("A scheduled post needs publishAt");
      if (new Date(args.publishAt).getTime() < now.getTime() - lateWindowMinutes * 60_000) throw new Error("PublishAt is in the past");
      status = "scheduled";
      publishAt = args.publishAt;
    }
    const thread = args.thread ?? [];
    const rootMedia = refsFor(args.media);
    const threadMedia = thread.map((t) => refsFor(t.media));

    // Validate everything before writing anything.
    checkPost(args, status !== "draft");
    const plans = args.channelIds.map((channelId) => {
      const ch = channels.find((c) => c.id === channelId)!;
      const override = args.perChannel?.[channelId];
      return { ch, content: override?.content ?? args.content, settings: override?.settings ?? {} };
    });

    const groupId = uuid();
    const stamp = iso(now);
    const created: Post[] = [];
    for (const { ch, content, settings } of plans) {
      const root: Post = {
        id: uuid(),
        groupId,
        channelId: ch.id,
        parentId: null,
        content,
        media: rootMedia,
        settings,
        status,
        publishAt,
        publishedAt: null,
        releaseUrl: null,
        error: null,
        sendFrom: status === "scheduled" && args.mode !== "now" ? planSendFrom(ch.provider, publishAt, thread.length > 0, settings) : "this_computer",
        createdAt: stamp,
        updatedAt: stamp,
        delayMinutes: 0,
        tags: [],
      };
      created.push(root);
      let parent = root;
      let at = publishAt ? new Date(publishAt).getTime() : null;
      thread.forEach((item, i) => {
        at = at === null ? null : at + (item.delayMinutes ?? 0) * 60_000;
        const child: Post = {
          ...root,
          id: uuid(),
          parentId: parent.id,
          content: item.content,
          media: threadMedia[i],
          settings: {},
          publishAt: at === null ? null : iso(new Date(at)),
          sendFrom: "this_computer",
          delayMinutes: item.delayMinutes ?? 0,
        };
        created.push(child);
        parent = child;
      });
    }
    posts = [...posts, ...created];
    setTimeout(schedulerTick, 1_500);
    return structuredClone(created);
  },

  async update_post(args: { id: string; patch: PostPatch }): Promise<Post> {
    await delay(200);
    const p = requirePost(args.id);
    const patch = args.patch;
    if ((p.status === "publishing" && !p.upload) || p.status === "published") throw new Error(`A ${p.status} post can't be edited`);
    // A held post is changed on the platform first, which takes a moment and can fail (a title with "refuse").
    if (p.upload || (p.releaseUrl && infoOf(requireChannel(p.channelId).provider)?.managesHeld)) {
      await delay(1_500);
      if (/refuse/i.test(String((patch.settings as Record<string, unknown> | undefined)?.title ?? ""))) throw new PostaError("invalid", "nothing was changed: YouTube holds this post and the change could not be made there (the title is not allowed)");
    }
    if (patch.status && patch.status !== "draft" && patch.status !== "scheduled") throw new Error("Status can only be set to draft or scheduled");
    const publishAt = patch.publishAt ?? p.publishAt ?? null;
    if (patch.status === "scheduled" && !publishAt) throw new Error("A scheduled post needs publishAt");
    const next: Post = {
      ...p,
      content: patch.content ?? p.content,
      settings: patch.settings ?? p.settings,
      media: patch.media ? refsFor(patch.media) : p.media,
      publishAt,
      updatedAt: iso(new Date()),
      ...(p.upload ? { status: "scheduled" as const, upload: null } : {}),
    };
    // Like the core: a post set to be sent is checked again, and gets its sendFrom.
    if ((patch.status ?? p.status) === "scheduled" && !p.parentId) {
      checkPost(
        {
          channelIds: [p.channelId],
          content: next.content,
          media: next.media.map((m) => m.id),
          perChannel: { [p.channelId]: { settings: next.settings } },
          publishAt,
          mode: "schedule",
        },
        true,
      );
      next.sendFrom = planSendFrom(requireChannel(p.channelId).provider, publishAt, descendants(p.id).length > 0, next.settings);
    }
    if (patch.publishAt) lateOk.delete(p.id);
    // Editing one occurrence of a recurring post keeps it out of series edits.
    if (p.seriesId) detached.add(rootOf(p.id));
    posts = posts.map((x) => (x.id === p.id ? next : x));
    // Replies keep their wait after the post before them.
    if (patch.publishAt && p.publishAt && !p.parentId) {
      const delta = new Date(patch.publishAt).getTime() - new Date(p.publishAt).getTime();
      for (const id of descendants(p.id)) {
        const x = requirePost(id);
        if (x.publishAt && x.status !== "published" && x.status !== "publishing") x.publishAt = iso(new Date(new Date(x.publishAt).getTime() + delta));
      }
    }
    if (patch.status) {
      for (const id of [p.id, ...descendants(p.id)]) {
        const x = requirePost(id);
        if (x.status === "published" || x.status === "publishing") continue;
        Object.assign(x, { status: patch.status, error: null });
        lateOk.delete(id);
      }
    }
    setTimeout(schedulerTick, 1_500);
    return structuredClone(requirePost(p.id));
  },

  async delete_post(args: { id: string }): Promise<void> {
    await delay();
    const p = requirePost(args.id);
    if (p.status === "publishing" && !p.upload) throw new Error("The post is being sent right now");
    const gone = new Set([p.id, ...descendants(p.id)]);
    posts = posts.filter((x) => !gone.has(x.id));
  },

  async get_post(args: { id: string }): Promise<Post> {
    await delay();
    return structuredClone(requirePost(args.id));
  },

  async list_posts(args: { from?: string | null; to?: string | null; status?: PostStatus | null; tag?: string | null; search?: string | null }): Promise<Post[]> {
    await delay();
    const from = args.from ? new Date(args.from).getTime() : -Infinity;
    const to = args.to ? new Date(args.to).getTime() : Infinity;
    const tag = args.tag?.trim().toLowerCase();
    const words = searchWords(args.search);
    return structuredClone(
      posts.filter((p) => {
        const t = new Date(p.publishAt ?? p.createdAt).getTime();
        return t >= from && t <= to && (!args.status || p.status === args.status) && (!tag || (p.tags ?? []).some((x) => x.toLowerCase() === tag)) && matchesSearch(p, words);
      }),
    );
  },

  async import_media(args: { path: string; mime?: string; size?: number; name?: string }): Promise<Media> {
    await delay(250);
    const m: Media = {
      id: uuid(),
      path: args.path,
      mime: args.mime ?? "image/png",
      size: args.size ?? 0,
      width: null,
      height: null,
      alt: null,
      createdAt: iso(new Date()),
      name: args.name ?? (/^(data|blob):/.test(args.path) ? null : (args.path.split(/[\\/]/).pop() ?? null)),
    };
    media = [m, ...media];
    return structuredClone(m);
  },

  async list_media(): Promise<Media[]> {
    await delay();
    return structuredClone(media);
  },

  /** The file extensions the picker offers (core: media::PICKER_EXTENSIONS). */
  async media_extensions(): Promise<string[]> {
    return ["jpg", "jpeg", "png", "gif", "webp", "mp4", "m4v"];
  },

  async delete_media(args: { id: string }): Promise<void> {
    await delay();
    if (!media.some((m) => m.id === args.id)) throw new Error(`Could not find media ${args.id}. It may have been deleted.`);
    media = media.filter((m) => m.id !== args.id);
  },

  async scheduler_status(): Promise<SchedulerStatus> {
    await delay(60);
    const upcoming = posts
      .filter((p) => p.status === "scheduled" && parentPublished(p) && !isLate(p) && p.publishAt)
      .map((p) => p.publishAt!)
      .sort();
    return { running: true, nextPostAt: upcoming[0] ?? null, lateCount: posts.filter(isLate).length };
  },

  async late_posts(): Promise<Post[]> {
    await delay();
    return structuredClone(posts.filter(isLate));
  },

  async resolve_late(args: { id: string; action: LateAction }): Promise<Post> {
    await delay(400);
    const p = requirePost(args.id);
    if (p.status !== "scheduled") throw new Error(`The post is ${p.status.replace("_", " ")}, not scheduled`);
    const stamp = iso(new Date());
    if (args.action === "send") {
      lateOk.add(p.id);
      p.updatedAt = stamp;
      setTimeout(schedulerTick, 1_500);
    } else {
      for (const id of [p.id, ...descendants(p.id)]) Object.assign(requirePost(id), { status: "draft", updatedAt: stamp });
    }
    return structuredClone(requirePost(p.id));
  },

  async late_window_minutes(): Promise<number> {
    await delay(60);
    return lateWindowMinutes;
  },

  async set_channel_disabled(args: { id: string; disabled: boolean }): Promise<Channel> {
    await delay();
    const ch = channels.find((c) => c.id === args.id);
    if (!ch) throw new Error(`Could not find channel ${args.id}. It may have been deleted.`);
    ch.disabled = args.disabled;
    if (!args.disabled) setTimeout(schedulerTick, 1_500);
    return structuredClone(ch);
  },

  async platform_posts(args: { id: string; goAhead?: boolean; refresh?: boolean }): Promise<PlatformPostList> {
    await delay(500);
    const post = requirePost(args.id);
    const ch = requireChannel(post.channelId);
    const info = infoOf(ch.provider)!;
    const pp = info.platformPosts ?? { available: false, permissions: [] };
    const canLink = post.status !== "publishing" && !(post.status === "published" && post.releaseUrl);
    const base: PlatformPostList = { postId: post.id, channelId: ch.id, provider: ch.provider, platform: info.name, status: "ok", permissions: pp.permissions, option: pp.option, costNote: pp.costNote, posts: [], canLink };
    if (!pp.available) return { ...base, status: "notAvailable", reason: pp.reason };
    if (pp.costNote && !args.goAhead) return { ...base, status: "needsGoAhead", reason: `${info.name} charges for reading your posts, so Posta looks only when you ask` };
    const at = (p: Post) => p.publishedAt ?? p.publishAt ?? p.createdAt;
    const remote = posts
      .filter((p) => p.channelId === ch.id && !p.parentId && (p.status === "published" || p.id === post.id))
      .sort((a, b) => at(b).localeCompare(at(a)))
      .slice(0, 20)
      .map((p) => {
        const rid = `${ch.provider}-${p.id.slice(0, 8)}`;
        return {
          id: rid,
          url: p.status === "published" && p.releaseUrl ? p.releaseUrl : `https://example.com/${rid}`,
          text: previewText(p.content),
          createdAt: p.status === "published" ? at(p) : iso(new Date(new Date(at(p)).getTime() + 60_000)),
          mediaThumb: null,
          matches: p.id === post.id,
          linkedPostId: p.status === "published" ? p.id : null,
        };
      });
    const own = remote.find((r) => r.matches);
    return { ...base, posts: remote, suggestion: canLink && own ? own.id : null, fetchedAt: iso(new Date()) };
  },

  async link_platform_post(args: { id: string; remoteId: string }): Promise<Post> {
    await delay(300);
    const p = requirePost(args.id);
    if (p.status === "publishing") throw new PostaError("invalid", "Posta is sending this post right now. Wait until it is done");
    const stamp = iso(new Date());
    Object.assign(p, { status: "published", publishedAt: stamp, releaseUrl: `https://example.com/${args.remoteId}`, error: null, updatedAt: stamp });
    attemptLog.set(p.id, [...(attemptLog.get(p.id) ?? []), { attempt: (attemptLog.get(p.id)?.length ?? 0) + 1, outcome: "linked", message: `Connected by hand to https://example.com/${args.remoteId}. Posta did not send anything` }]);
    changed();
    return structuredClone(p);
  },

  async mark_not_published(args: { id: string; status: "draft" | "scheduled"; publishAt?: string | null }): Promise<Post> {
    await delay(200);
    const p = requirePost(args.id);
    if (p.status !== "needs_review") throw new PostaError("invalid", `Only a post waiting for review can be marked as not published (this one is ${p.status})`);
    for (const id of [p.id, ...descendants(p.id)]) Object.assign(requirePost(id), { status: args.status, error: null, publishAt: args.publishAt ?? requirePost(id).publishAt, updatedAt: iso(new Date()) });
    attemptLog.set(p.id, [...(attemptLog.get(p.id) ?? []), { attempt: attemptLog.get(p.id)?.length ?? 0, outcome: "not_sent", message: `Marked by hand as not published; now ${args.status}` }]);
    changed();
    return structuredClone(p);
  },

  async edit_live_post(args: { id: string; content: string }): Promise<Post> {
    await delay(600);
    const p = requirePost(args.id);
    const info = infoOf(requireChannel(p.channelId).provider)!;
    if (!info.liveEdit?.available) throw new PostaError("invalid", info.liveEdit?.reason ?? `${info.name} doesn't let apps change a post after it is published`);
    if (p.status !== "published") throw new PostaError("invalid", `Only a published post can be changed on ${info.name} (this one is ${p.status})`);
    Object.assign(p, { content: args.content, updatedAt: iso(new Date()) });
    attemptLog.set(p.id, [...(attemptLog.get(p.id) ?? []), { attempt: attemptLog.get(p.id)?.length ?? 1, outcome: "edited", message: `Changed the text of the live post on ${info.name}` }]);
    changed();
    return structuredClone(p);
  },

  async attempts(args: { id: string }): Promise<Attempt[]> {
    await delay();
    requirePost(args.id);
    return structuredClone(attemptLog.get(args.id) ?? []);
  },

  // -------------------------------------------------------------- posta-core 0.2

  async begin_connect(args: { provider: string; appFields: Record<string, unknown>; options?: string[] }): Promise<ConnectStart> {
    await delay(300);
    const p = infoOf(args.provider);
    if (!p) throw new PostaError("invalid", `Unknown platform \`${args.provider}\``);
    for (const o of args.options ?? []) {
      if (!(OPTIONAL_SCOPES[p.id] ?? []).some((x) => x.key === o)) throw new PostaError("invalid", `${p.name} has no sign-in choice \`${o}\``);
    }
    if (p.authKind !== "oauth") throw new PostaError("invalid", `${p.name} connects with fields, not through the browser`);
    if (SIGN_IN_PAGE_PLATFORMS.includes(p.id) && !signInPage()) throw new PostaError("sign_in_page_missing", `Sign-in for ${p.name} needs Posta's sign-in page, which is not set up yet.`);
    // Empty values fall back to the ones saved from an earlier sign-in (or, like the core, to the platform it shares an app with).
    const fields: Record<string, unknown> = { ...(savedApps.get(p.id) ?? (p.sharesAppWith ? savedApps.get(p.sharesAppWith) : undefined) ?? {}) };
    for (const [k, v] of Object.entries(args.appFields ?? {})) if (typeof v === "string" && v.trim()) fields[k] = v;
    for (const f of p.fields) {
      const v = fields[f.key];
      if (f.required !== false && !(typeof v === "string" && v.trim())) throw new PostaError("invalid", `Enter the ${f.label.toLowerCase()} of your ${p.name} app`);
    }
    const id = uuid();
    const state = uuid().replace(/-/g, "");
    const redirectUri = oauthFor(p.id)!.redirectUri.replace(":*", ":53682");
    const session: MockSession = { id, provider: p.id, fields, state, options: args.options ?? [], waiters: [] };
    sessions.set(id, session);
    // The mock "browser" comes back on its own after a few seconds, unless
    // the App ID has "stuck" in it: then it stays on the platform's page, as
    // when Facebook shows "Invalid Scopes" and never returns.
    const stuck = Object.values(fields).join(" ").toLowerCase().includes("stuck");
    if (!stuck) session.timer = setTimeout(() => settleSession(session), 6_000);
    return {
      sessionId: id,
      redirectUri,
      authUrl: `https://auth.example/${p.id}/authorize?client_id=${encodeURIComponent(String(fields.client_id ?? ""))}&redirect_uri=${encodeURIComponent(redirectUri)}&state=${state}`,
    };
  },

  /**
   * Core begin_server_connect (Mastodon). Like the core: an address on this
   * computer or a local network is refused, and a server with "closed" in
   * its name refuses to register Posta, to show the fallback to a token.
   */
  async begin_server_connect(args: { provider: string; server: string }): Promise<ConnectStart> {
    await delay(500);
    const p = infoOf(args.provider);
    if (!p?.serverSignIn) throw new PostaError("invalid", `${p?.name ?? args.provider} does not sign in on a server you name`);
    const raw = args.server.trim();
    if (!raw) throw new PostaError("invalid", "Enter your server's address, for example mastodon.social");
    const host = (raw.includes("@") && !raw.includes("/") ? raw.split("@").pop()! : raw.replace(/^https:\/\//i, "").replace(/\/$/, "")).toLowerCase();
    if (/^[a-z]+:\/\//.test(host)) throw new PostaError("invalid", "Posta signs in to servers over https:// only");
    if (/[/?#:@]/.test(host)) throw new PostaError("invalid", "Type only the server's name, without a path or anything after it (for example mastodon.social)");
    if (/^[\d.]+$/.test(host) || !host.includes(".") || /\.(local|lan|home|internal|localhost)$/.test(host))
      throw new PostaError("invalid", `${host} is a name on this computer or a local network. Posta signs in only to servers on the internet`);
    if (host.includes("closed"))
      throw new PostaError("provider_bad_body", `${host} did not let Posta register (Registrations are closed). Some servers close this to new apps. Connect with an access token instead (Advanced).`);
    const id = uuid();
    const state = uuid().replace(/-/g, "");
    const session: MockSession = { id, provider: p.id, fields: { server: host }, state, waiters: [] };
    sessions.set(id, session);
    session.timer = setTimeout(() => settleSession(session), 6_000);
    const redirectUri = p.serverSignIn.redirectUri;
    return {
      sessionId: id,
      redirectUri,
      authUrl: `https://${host}/oauth/authorize?response_type=code&client_id=mock&redirect_uri=${encodeURIComponent(redirectUri)}&state=${state}`,
    };
  },

  async finish_connect(args: { sessionId: string }): Promise<ConnectOutcome> {
    const s = sessions.get(args.sessionId);
    if (!s) throw endedSession();
    if (s.outcome) return settled(s.outcome);
    return new Promise<ConnectOutcome>((resolve, reject) => s.waiters.push({ resolve, reject }));
  },

  async finish_connect_with_url(args: { sessionId: string; url: string }): Promise<ConnectOutcome> {
    await delay(400);
    const s = sessions.get(args.sessionId);
    if (!s) throw endedSession();
    const state = /[?&]state=([^&#]*)/.exec(args.url)?.[1];
    if (state !== s.state) throw new PostaError("connect", "That address is not from this sign-in (the state does not match)");
    if (!/[?&]code=/.test(args.url)) throw new PostaError("connect", "The platform sent no sign-in code");
    settleSession(s);
    return settled(s.outcome!);
  },

  async cancel_connect(args: { sessionId: string }): Promise<void> {
    const s = sessions.get(args.sessionId);
    if (!s) return;
    clearTimeout(s.timer);
    sessions.delete(s.id);
    s.waiters.forEach((w) => w.reject(new PostaError("connect", "The sign-in was cancelled", { code: "sign_in_cancelled", params: {} })));
  },

  async granted_options(args: { id: string }): Promise<string[]> {
    await delay(60);
    if (!channels.some((c) => c.id === args.id)) throw new PostaError("not_found", `channel ${args.id} not found`);
    return [...(grantedByChannel.get(args.id) ?? [])];
  },

  async choose_accounts(args: { sessionId: string; accountIds: string[] }): Promise<Channel[]> {
    await delay(500);
    if (!args.accountIds.length) throw new PostaError("invalid", "Pick at least one account");
    const s = sessions.get(args.sessionId);
    if (!s) throw endedSession();
    if (!s.outcome || "error" in s.outcome) throw new PostaError("invalid", "This sign-in has not finished yet");
    const out: Channel[] = [];
    for (const id of args.accountIds) {
      const acct = accountsFor(s.provider).find((a) => a.id === id);
      if (!acct) throw new PostaError("invalid", `Account ${id} is not one of the choices`);
      const ch = connect(s.provider, acct.name, acct.username ?? null);
      grantedByChannel.set(ch.id, s.options ?? []);
      out.push(structuredClone(ch));
    }
    sessions.delete(s.id);
    return out;
  },

  async oauth_app(args: { provider: string }): Promise<AppCredentialStatus> {
    await delay(60);
    const p = infoOf(args.provider);
    if (!p) throw new PostaError("invalid", `Unknown platform \`${args.provider}\``);
    const own = savedApps.get(p.id);
    const shared = !own && p.sharesAppWith ? savedApps.get(p.sharesAppWith) : undefined;
    const saved = own ?? shared;
    const fields: Record<string, unknown> = {};
    for (const f of p.fields) if (saved && f.kind !== "password" && saved[f.key] !== undefined) fields[f.key] = saved[f.key];
    const sharedFrom = shared ? infoOf(p.sharesAppWith!)?.name : undefined;
    return { provider: p.id, configured: !!own, fields, ...(sharedFrom ? { sharedFrom } : {}) };
  },

  async media_bucket(): Promise<BucketConfig | null> {
    await delay();
    return bucket ? { ...bucket, secretAccessKey: "" } : null;
  },

  async set_media_bucket(args: { config: BucketConfig }): Promise<BucketConfig> {
    await delay(300);
    const c = { ...args.config, secretAccessKey: args.config.secretAccessKey || bucket?.secretAccessKey || "" };
    checkBucket(c);
    bucket = c;
    return { ...c, secretAccessKey: "" };
  },

  async test_media_bucket(args: { config?: BucketConfig | null }): Promise<string> {
    await delay(1_200);
    if (!args.config && !bucket) throw new PostaError("media_host_required", "No storage bucket is set up");
    const c = args.config ? { ...args.config, secretAccessKey: args.config.secretAccessKey || bucket?.secretAccessKey || "" } : bucket!;
    checkBucket(c);
    const all = Object.values(c).join(" ").toLowerCase();
    if (all.includes("wrong") || all.includes("denied")) {
      throw new PostaError("invalid", `The bucket refused the test upload: access denied (403). Check that the access key can write to ${c.bucket}`);
    }
    // Like the core: only the host, never the (signed) link.
    const root = c.publicBaseUrl?.trim() || c.endpoint || "https://s3.amazonaws.com";
    try {
      return new URL(root).host;
    } catch {
      return "the bucket's address";
    }
  },

  async clear_media_bucket(): Promise<void> {
    await delay();
    bucket = null;
  },

  async relay_status(): Promise<RelayStatus> {
    await delay();
    return relayStatusNow();
  },

  async relay_setup_guide(): Promise<RelaySetupGuide> {
    await delay(40);
    const keys = encodeURIComponent(JSON.stringify([{ key: "workers_scripts", type: "edit" }, { key: "account_settings", type: "read" }]));
    return {
      privacy:
        "Your relay is a small program that runs in your own Cloudflare account, not on a Posta server: Posta puts there only the posts you schedule for when this computer is off and the sign-ins needed to send them, encrypted. Pictures and videos of those posts go to your own R2 media bucket, if it is in the same account, and are deleted once the post is out. Nobody else, including Posta's makers, can read them, and removing the relay deletes all of it.",
      steps: [
        "Sign in to Cloudflare at dash.cloudflare.com, or create a free account.",
        "Open the token link below. It fills in what Posta needs.",
        'Check that the permissions read "Workers Scripts: Edit" and "Account Settings: Read", then choose Continue to summary and Create Token.',
        "Copy the token, paste it into Posta, and choose Set up relay.",
      ],
      tokenUrl: `https://dash.cloudflare.com/profile/api-tokens?permissionGroupKeys=${keys}&accountId=*&zoneId=all&name=Posta%20Relay`,
      permissions: ["Account · Workers Scripts · Edit", "Account · Account Settings · Read"],
      freePlan: "Cloudflare's free plan is enough: the relay wakes once a minute and uses a few thousand of the 100,000 requests a day the free plan allows. Each picture or video it holds adds a few requests when the platform fetches it; waiting for a platform to process a video adds none.",
    };
  },

  async relay_connect(args: { token: string; accountId?: string | null }): Promise<RelayStatus> {
    await delay(1_500);
    if (!args.token.trim() || args.token.includes("wrong")) {
      throw new PostaError("invalid", "Cloudflare did not accept this token. Copy it again from the Cloudflare page, or create a new one with the link");
    }
    relay = { url: "https://posta-relay.posta-1a2b.workers.dev", account: "My account", at: new Date().toISOString(), version: RELAY_VERSION };
    changed();
    return relayStatusNow();
  },

  async relay_update(): Promise<RelayStatus> {
    await delay(1_000);
    if (!relay) throw new PostaError("invalid", "Your relay is not set up");
    relay = { ...relay, version: RELAY_VERSION, at: new Date().toISOString() };
    return relayStatusNow();
  },

  async relay_check(): Promise<RelayCheck> {
    await delay(800);
    if (!relay) return { ok: false, reached: false, selfTest: false, problem: "no relay is set up", status: relayStatusNow() };
    relay = { ...relay, at: new Date().toISOString() };
    relayProblem = null;
    return { ok: true, reached: true, selfTest: true, problem: null, status: relayStatusNow() };
  },

  async relay_remove(): Promise<void> {
    await delay(800);
    // `?relay=problem`: the relay can't be reached, so "Forget this relay" is offered.
    if (relayScene === "problem" && relay) {
      throw new PostaError("invalid", "your relay holds this post and Posta couldn't reach it. Check the internet connection and try again", { code: "relay_unreachable_change", params: {} });
    }
    for (const p of posts) {
      if (p.sendFrom === "relay") {
        p.sendFrom = "this_computer";
        p.relayState = null;
      }
    }
    relay = null;
    relayAuto = true;
    changed();
  },

  async relay_forget(): Promise<RelayForget> {
    await delay(800);
    const out: RelayForget = { removed: false, problem: "couldn't reach the relay", workerDeleted: false, scheduled: 0, needsReview: 0, replyChannels: 0, repliesUnknown: 0 };
    const soon = Date.now() + 3_600_000;
    for (const p of posts) {
      if (p.sendFrom !== "relay") continue;
      p.sendFrom = "this_computer";
      p.relayState = null;
      if (!p.publishAt || Date.parse(p.publishAt) <= soon) {
        p.status = "needs_review";
        p.error = "This post was sent to its channel, but Posta couldn't confirm it was published. Check the account before posting again, to avoid a duplicate. (your relay held it and was forgotten before it reported back; if that relay is still running, it may have sent it or may still send it)";
        out.needsReview++;
      } else {
        p.relayNote = "your relay was forgotten, so this post is sent from this computer; if that relay is still running somewhere, it may send it too";
        out.scheduled++;
      }
    }
    relay = null;
    relayProblem = null;
    relayAuto = true;
    changed();
    return out;
  },

  async set_relay_auto(args: { on: boolean }): Promise<void> {
    await delay(40);
    relayAuto = args.on;
  },

  async relay_route(args: { id: string }): Promise<RelayRoute> {
    await delay(40);
    const p = posts.find((x) => x.id === args.id);
    if (!p) throw new PostaError("not_found", `Could not find post ${args.id}. It may have been deleted.`);
    if (p.sendFrom === "platform") return { sendFrom: "platform", reason: null };
    if (p.relayState) return { sendFrom: "relay", reason: null };
    if (!relay) return { sendFrom: "this_computer", reason: "no relay is set up" };
    if (!relayAuto) return { sendFrom: "this_computer", reason: '"Use the relay when possible" is turned off' };
    const ch = channels.find((c) => c.id === p.channelId);
    const name = ch ? (infoOf(ch.provider)?.name ?? ch.provider) : "";
    if (ch && !RELAYABLE.has(ch.provider)) return { sendFrom: "this_computer", reason: `your relay can't send ${name} posts yet` };
    if (p.media.length && ch?.provider === "linkedin") {
      return { sendFrom: "this_computer", reason: "your relay sends LinkedIn text posts but not pictures, video or documents yet (LinkedIn has to finish an upload before the post, which Posta waits for on your computer), so this post needs your computer on" };
    }
    if (ch?.provider === "linkedin" && /https?:\/\//.test(p.content)) {
      return { sendFrom: "this_computer", reason: "your relay can't make LinkedIn's link preview (Posta reads the linked page when it sends the post), so a LinkedIn post with a link needs your computer on" };
    }
    if (p.media.length) return { sendFrom: "this_computer", reason: `your relay can't send ${name} posts with pictures or video yet` };
    return { sendFrom: "this_computer", reason: p.relayNote ?? null };
  },

  async validate_post(args: NewPost): Promise<void> {
    await delay(80);
    // Like the core: a draft is checked as if it were being scheduled.
    const schedule = args.mode === "schedule" || (args.mode === "draft" && !!args.publishAt);
    if (schedule && !args.publishAt) throw new PostaError("invalid", "A scheduled post needs publishAt");
    if (schedule && new Date(args.publishAt!).getTime() < Date.now() - lateWindowMinutes * 60_000) throw new PostaError("invalid", "PublishAt is in the past");
    checkPost(args, true);
  },

  async predict_send_from(args: NewPost): Promise<Record<string, SendFrom>> {
    await delay(60);
    const out: Record<string, SendFrom> = {};
    for (const id of args.channelIds) {
      const ch = channels.find((c) => c.id === id);
      if (!ch) throw new PostaError("not_found", `Could not find channel ${id}. It may have been deleted.`);
      const scheduled = args.mode !== "now" && !!args.publishAt;
      out[id] = planSendFrom(ch.provider, scheduled ? args.publishAt : null, (args.thread ?? []).length > 0, args.perChannel?.[id]?.settings ?? {});
    }
    return out;
  },

  /** Sample accounts in the shape of the core's search_mentions (X: exact username; Bluesky: searchActors). */
  async search_mentions(args: { channelId: string; query: string }): Promise<MentionSearch> {
    await delay(250);
    const ch = channels.find((c) => c.id === args.channelId);
    if (!ch) throw new PostaError("not_found", `Could not find channel ${args.channelId}. It may have been deleted.`);
    const info = infoOf(ch.provider)!;
    if (!info.mentionSearch) throw new PostaError("invalid", info.mentionHint ?? `Posta can't search ${info.name} accounts to mention`);
    const q = args.query.trim().replace(/^@/, "").toLowerCase();
    if ([...q].length < 2) return { items: [] };
    // Typing "ratelimit" shows how a platform's refusal reads in the list.
    if (q === "ratelimit") return { items: [], message: `${info.name} is limiting searches right now. Wait a minute, then type again.` };
    if (ch.needsReconnect) throw new PostaError("provider_disconnected", `The ${info.name} sign-in for this channel has expired. Reconnect it in Channels to search again.`);
    const people = MOCK_MENTIONS[ch.provider] ?? [];
    const items = ch.provider === "x" ? people.filter((p) => p.id.toLowerCase() === q) : people.filter((p) => p.label.toLowerCase().includes(q) || p.id.toLowerCase().includes(q));
    return { items: items.slice(0, 10) };
  },

  async run_provider_tool(args: { channelId: string; tool: string; input?: unknown }): Promise<unknown> {
    await delay(300);
    const ch = channels.find((c) => c.id === args.channelId);
    if (!ch) throw new PostaError("not_found", `Could not find channel ${args.channelId}. It may have been deleted.`);
    const info = infoOf(ch.provider)!;
    if (!info.tools.some((t) => t.name === args.tool)) throw new PostaError("invalid", `${info.name} has no tool \`${args.tool}\``);
    if (ch.needsReconnect) throw new PostaError("provider_disconnected", `${info.name} refused the sign-in. Reconnect the channel in Channels.`);
    // Sample answers in the shape of the core's TikTok tools (creator_info query).
    const privacy = opts(["FOLLOWER_OF_CREATOR", "Followers"], ["MUTUAL_FOLLOW_FRIENDS", "Friends (followers you follow back)"], ["SELF_ONLY", "Only me"]);
    if (args.tool === "privacy_levels") return privacy;
    if (args.tool === "boards") {
      if (boardScene === "none") return [];
      if (boardScene === "problem" && boardsAsked++ < 2) throw new PostaError("network", "Could not reach Pinterest. Check your connection.");
      return opts(["910000000000000001", "Mugs and bowls"], ["910000000000000002", "Studio days"], ["910000000000000003", "Winter market 2026"]);
    }
    if (args.tool === "creator_info")
      return {
        nickname: ch.name,
        username: ch.username ?? null,
        avatarUrl: null,
        privacyLevelOptions: privacy,
        commentDisabled: false,
        duetDisabled: true,
        stitchDisabled: true,
        maxVideoPostDurationSec: 600,
      };
    return [];
  },

  /** The core's save_thread: replaces the replies of a saved thread in one step. Returns the whole thread. */
  async save_thread(args: { rootId: string; items: ThreadEdit[] }): Promise<Post[]> {
    await delay(200);
    const root = requirePost(args.rootId);
    if (root.parentId) throw new PostaError("invalid", "Pass the first post of the thread, not a reply");
    const replies = descendants(root.id).map(requirePost);
    const sent = [root, ...replies].find((r) => r.status === "published" || r.status === "publishing");
    if (sent) throw new PostaError("invalid", `This thread can't be changed because part of it is already ${sent.status}`);
    const known = new Set(replies.map((r) => r.id));
    for (const it of args.items) if (it.id && !known.has(it.id)) throw new PostaError("invalid", `Reply ${it.id} is not part of this thread`);
    if (root.seriesId) detached.add(root.id);
    const info = infoOf(requireChannel(root.channelId).provider);
    if (args.items.length && !info?.supportsThreads) throw new PostaError("invalid", `${info?.name ?? "This platform"} does not support threads`);
    if (root.status === "scheduled" && info)
      for (const it of args.items) {
        const n = countStored(it.content);
        if (n > info.maxLength) {
          const inner = { code: "replies_too_long", params: { platform: info.name, max: info.maxLength, count: n } };
          throw new PostaError("invalid", `${info.name}: ${info.name} thread replies can be at most ${info.maxLength} characters (this one has ${n})`, { code: "platform_problem", params: { platform: info.name, detail: inner } });
        }
      }
    const itemMedia = args.items.map((it) => refsFor(it.media));
    const keep = new Set(args.items.map((i) => i.id).filter(Boolean));
    posts = posts.filter((p) => !(known.has(p.id) && !keep.has(p.id)));
    let prev = root;
    let t = root.publishAt ? new Date(root.publishAt).getTime() : null;
    const stamp = iso(new Date());
    args.items.forEach((item, i) => {
      t = t === null ? null : t + item.delayMinutes * 60_000;
      const fields = { parentId: prev.id, content: item.content, media: itemMedia[i], publishAt: t === null ? null : iso(new Date(t)), delayMinutes: item.delayMinutes, updatedAt: stamp };
      const existing = item.id ? posts.find((p) => p.id === item.id) : undefined;
      if (existing) {
        Object.assign(existing, fields);
        prev = existing;
      } else {
        const created: Post = { ...root, ...fields, id: uuid(), settings: {}, sendFrom: "this_computer", error: null, createdAt: stamp, publishedAt: null, releaseUrl: null };
        posts = [...posts, created];
        prev = created;
      }
    });
    if (root.status === "scheduled") root.sendFrom = planSendFrom(requireChannel(root.channelId).provider, root.publishAt, args.items.length > 0, root.settings);
    setTimeout(schedulerTick, 1_500);
    return structuredClone([root, ...descendants(root.id).map(requirePost)]);
  },

  async post_family(args: { id: string }): Promise<PostFamily> {
    await delay();
    let root = requirePost(args.id);
    while (root.parentId) root = requirePost(root.parentId);
    const thread = [root, ...descendants(root.id).map(requirePost)];
    const siblings = posts.filter((p) => p.groupId === root.groupId && !p.parentId && p.id !== root.id);
    return structuredClone({ thread, siblings });
  },

  /** The core's validate_post_all: every problem per channel. */
  async validate_post_all(args: NewPost): Promise<ChannelCheck[]> {
    await delay(80);
    const schedule = args.mode === "schedule" || (args.mode === "draft" && !!args.publishAt);
    if (!args.channelIds.length) throw new PostaError("invalid", "Pick at least one channel");
    if (schedule && args.publishAt && new Date(args.publishAt).getTime() < Date.now() - lateWindowMinutes * 60_000) throw new PostaError("invalid", "PublishAt is in the past");
    return args.channelIds.map((id) => {
      const problems: PostProblem[] = [];
      const thread = args.thread ?? [];
      const one = (post: NewPost, index: number | null) => {
        try {
          checkPost(post, true);
        } catch (e) {
          const err = e as Error;
          problems.push({ code: e instanceof PostaError ? e.code : "invalid", message: err.message, coded: e instanceof PostaError ? e.coded : null, postIndex: index });
        }
      };
      const override = args.perChannel?.[id];
      one({ ...args, channelIds: [id], thread: [], perChannel: override ? { [id]: override } : {} }, 0);
      thread.forEach((t, i) => one({ channelIds: [id], content: t.content, media: t.media, mode: "schedule" }, i + 1));
      if (thread.length && !infoOf(channels.find((c) => c.id === id)?.provider ?? "")?.supportsThreads) {
        const name = infoOf(channels.find((c) => c.id === id)?.provider ?? "")?.name ?? "This platform";
        problems.push({ code: "invalid", message: `${name} does not support threads`, coded: { code: "no_threads", params: { platform: name } }, postIndex: null });
      }
      return { channelId: id, problems };
    });
  },

  async sign_in_page_url(): Promise<string | null> {
    await delay(60);
    return signInPage();
  },

  /** An https:// address, "" to turn the page off, or null to go back to the built-in one. Returns the address in effect. */
  async set_sign_in_page_url(args: { url: string | null }): Promise<string | null> {
    await delay(150);
    const u = args.url === null ? null : args.url.trim();
    if (u) {
      let parsed: URL;
      try {
        parsed = new URL(u);
      } catch {
        throw new PostaError("invalid", "The sign-in page address isn't a web address");
      }
      if (parsed.protocol !== "https:") throw new PostaError("invalid", `The sign-in page must be an https:// address (got \`${u}\`)`);
    }
    savedSignInPage = u;
    try {
      if (u === null) localStorage.removeItem(SIGN_IN_PAGE_KEY);
      else localStorage.setItem(SIGN_IN_PAGE_KEY, u);
    } catch {
      // Not persisted; fine for the preview.
    }
    return signInPage();
  },

  async channel_analytics(args: { channelId: string; days: number; refresh?: boolean }): Promise<ChannelAnalytics> {
    await delay(args.refresh ? 500 : 250);
    const ch = channels.find((c) => c.id === args.channelId);
    if (!ch) throw new PostaError("not_found", "That channel no longer exists");
    const support = ANALYTICS_SUPPORT[ch.provider];
    if (support && !support.days.includes(args.days))
      throw new PostaError("invalid", `${infoOf(ch.provider)?.name} statistics are available for the last ${support.days.join(", ")} days`);
    const out: ChannelAnalytics = {
      channelId: ch.id,
      provider: ch.provider,
      days: args.days,
      status: "ok",
      reason: null,
      permission: null,
      metrics: [],
      from: ymd(subDays(now, args.days)),
      to: ymd(now),
      fetchedAt: iso(new Date()),
      comparesPrevious: support?.previousPeriod ?? false,
    };
    const gate = analyticsGate(ch);
    if (gate) return { ...out, ...gate, fetchedAt: null };
    if (analyticsEmpty) return out;
    out.metrics = channelStats(ch, args.days);
    return out;
  },

  async post_analytics(args: { postId: string; refresh?: boolean }): Promise<PostAnalytics> {
    await delay(args.refresh ? 450 : 200);
    const post = posts.find((p) => p.id === args.postId);
    if (!post) throw new PostaError("not_found", "That post no longer exists");
    const ch = channels.find((c) => c.id === post.channelId);
    if (!ch) throw new PostaError("not_found", "That channel no longer exists");
    const name = infoOf(ch.provider)?.name ?? ch.provider;
    const out: PostAnalytics = { postId: post.id, channelId: ch.id, provider: ch.provider, status: "notAvailable", reason: null, permission: null, metrics: [], fetchedAt: null };
    const gate = analyticsGate(ch);
    if (gate?.status === "notAvailable") return { ...out, reason: ch.provider === "linkedin" ? LINKEDIN_NO_STATS : `Posta can't read post statistics from ${name} yet. They are planned for a later version.` };
    if (post.status !== "published") return { ...out, reason: "Statistics appear once the post is published." };
    if (post.parentId) return { ...out, reason: "Statistics are shown for the first post of a thread." };
    if (gate) return { ...out, ...gate };
    if (analyticsEmpty) return { ...out, status: "ok", fetchedAt: iso(new Date()) };
    return { ...out, status: "ok", metrics: postStats(post, ch.provider), fetchedAt: iso(new Date()) };
  },

  async set_late_window_minutes(args: { minutes: number }): Promise<void> {
    await delay(60);
    if (args.minutes < 0) throw new Error("The window can't be negative");
    lateWindowMinutes = args.minutes;
    try {
      localStorage.setItem(LATE_KEY, String(args.minutes));
    } catch {
      // Not persisted; fine for the preview.
    }
  },

  // ---------------------------------------------------------------- series (additions 0.5)

  async create_series(args: { post: NewPost; repeat: Repeat; tags?: string[] }): Promise<SeriesCreated> {
    await delay(300);
    const problem = repeatProblem(args.repeat);
    if (problem) throw new PostaError("invalid", problem);
    if (args.post.mode !== "schedule" || !args.post.publishAt) throw new PostaError("invalid", "A repeating post needs its first time: schedule it with publishAt");
    if (new Date(args.post.publishAt).getTime() < Date.now() - lateWindowMinutes * 60_000) throw new PostaError("invalid", "PublishAt is in the past");
    if (!args.post.channelIds.length) throw new PostaError("invalid", "Pick at least one channel");
    checkPost(args.post, true);
    const repeat = args.repeat.kind === "weekly" ? { kind: "weekly" as const, weekdays: [...new Set(args.repeat.weekdays)].sort() } : args.repeat;
    const s: Series = {
      id: uuid(),
      repeat,
      post: structuredClone(args.post),
      tags: ensureTags(args.tags ?? []),
      startsAt: args.post.publishAt,
      lastAt: args.post.publishAt,
      upcoming: [],
      stoppedAt: null,
      ...stampNew(),
    };
    seriesList = [...seriesList, s];
    const made = makeOccurrence(s, new Date(args.post.publishAt));
    setTimeout(schedulerTick, 1_500);
    return structuredClone({ series: s, posts: made });
  },

  async get_series(args: { id: string }): Promise<Series> {
    await delay();
    return structuredClone(requireSeries(args.id));
  },

  async list_series(): Promise<Series[]> {
    await delay();
    return structuredClone(seriesList);
  },

  async update_series(args: { id: string; patch: SeriesPatch }): Promise<SeriesChange> {
    await delay(300);
    const s = requireSeries(args.id);
    if (s.stoppedAt) throw new PostaError("invalid", "This recurring post is stopped");
    const { patch } = args;
    if (patch.repeat) {
      const problem = repeatProblem(patch.repeat);
      if (problem) throw new PostaError("invalid", problem);
    }
    if (patch.post) checkPost({ ...patch.post, mode: "schedule" }, true);
    const { free, onPlatform, keptEdited } = upcomingOf(s);
    const nextAt = patch.post?.publishAt ?? free[0]?.publishAt ?? null;
    if (patch.post) s.post = { ...structuredClone(patch.post), mode: "schedule", publishAt: s.post.publishAt };
    if (patch.repeat) s.repeat = patch.repeat;
    if (patch.tags) s.tags = ensureTags(patch.tags);
    if (patch.post?.publishAt) s.startsAt = patch.post.publishAt;
    s.updatedAt = iso(new Date());
    removeOccurrences(free);
    if (free.length || patch.post?.publishAt) {
      const at = nextAt ? new Date(nextAt) : nextSlot(s.repeat, new Date(s.startsAt), new Date());
      if (at) makeOccurrence(s, at);
    } else {
      s.upcoming = upcomingSlots(s.repeat, new Date(s.startsAt), new Date(s.lastAt)).map(iso);
    }
    changed();
    return structuredClone({ series: s, replaced: free.length, onPlatform, keptEdited });
  },

  async stop_series(args: { id: string }): Promise<SeriesChange> {
    await delay(300);
    const s = requireSeries(args.id);
    const { free, onPlatform, keptEdited } = upcomingOf(s);
    // Like the core: posts edited on their own and posts the platform holds stay.
    removeOccurrences(free);
    s.stoppedAt = s.stoppedAt ?? iso(new Date());
    s.upcoming = [];
    s.updatedAt = iso(new Date());
    changed();
    return structuredClone({ series: s, replaced: free.length, onPlatform, keptEdited });
  },

  // ---------------------------------------------------------------- copies and tags (additions 0.5)

  async copy_post(args: { id: string; copy?: CopyPost }): Promise<Post[]> {
    await delay(300);
    const opts = args.copy ?? {};
    const kind = opts.kind ?? "duplicate";
    const src = requirePost(rootOf(args.id));
    if (kind === "republish" && !["published", "failed", "needs_review"].includes(src.status))
      throw new PostaError("invalid", "Only a sent, failed or needs-review post can be published again; duplicate it instead");
    const roots = opts.allChannels ? posts.filter((p) => p.groupId === src.groupId && !p.parentId) : [src];
    const first = roots[0];
    const thread = descendants(first.id).map(requirePost);
    const mode = opts.mode ?? "draft";
    const newPost: NewPost = {
      channelIds: roots.map((r) => r.channelId),
      content: first.content,
      perChannel: Object.fromEntries(roots.map((r) => [r.channelId, { content: r.content, settings: r.settings }])),
      thread: thread.map((t) => ({ content: t.content, media: t.media.map((m) => m.id), delayMinutes: t.delayMinutes ?? 0 })),
      media: first.media.map((m) => m.id),
      publishAt: opts.publishAt ?? null,
      mode,
    };
    if (mode === "schedule" && !opts.publishAt) throw new PostaError("invalid", "A scheduled post needs publishAt");
    if (mode !== "draft") checkPost(newPost, true);
    const status: PostStatus = mode === "draft" ? "draft" : "scheduled";
    const at = mode === "now" ? iso(new Date()) : (opts.publishAt ?? null);
    const made = createPosts(newPost, status, at);
    for (const p of made) Object.assign(p, { sourcePostId: src.id, sourceKind: kind });
    if (made[0]) setGroupTags(made[0].groupId, src.tags ?? []);
    setTimeout(schedulerTick, 1_500);
    return structuredClone(made);
  },

  async set_post_tags(args: { id: string; tags: string[] }): Promise<Post> {
    await delay(150);
    const p = requirePost(args.id);
    setGroupTags(p.groupId, args.tags);
    changed();
    return structuredClone(requirePost(p.id));
  },

  async list_tags(): Promise<Tag[]> {
    await delay();
    const count = (name: string) => new Set(posts.filter((p) => (p.tags ?? []).includes(name)).map((p) => p.groupId)).size;
    return structuredClone(tagList.map((t) => ({ ...t, posts: count(t.name) })).sort((a, b) => a.name.localeCompare(b.name)));
  },

  async save_tag(args: { tag: TagInput }): Promise<Tag> {
    await delay(150);
    const name = args.tag.name.trim();
    nameOk(name, "tag");
    const clash = findTag(name);
    if (clash && clash.id !== args.tag.id) throw new PostaError("invalid", `There is already a tag called ${clash.name}`);
    let t = args.tag.id ? tagList.find((x) => x.id === args.tag.id) : undefined;
    if (args.tag.id && !t) throw new PostaError("not_found", `Could not find tag ${args.tag.id}. It may have been deleted.`);
    if (t) {
      const old = t.name;
      t.name = name;
      t.color = args.tag.color ?? t.color;
      for (const p of posts) p.tags = (p.tags ?? []).map((x) => (x === old ? name : x));
      for (const s of seriesList) s.tags = s.tags.map((x) => (x === old ? name : x));
    } else {
      t = { id: uuid(), name, color: args.tag.color ?? TAG_COLORS[tagList.length % TAG_COLORS.length] };
      tagList = [...tagList, t];
    }
    changed();
    return (await mock.list_tags()).find((x) => x.id === t!.id)!;
  },

  async delete_tag(args: { id: string }): Promise<void> {
    await delay();
    const t = tagList.find((x) => x.id === args.id);
    if (!t) throw new PostaError("not_found", `Could not find tag ${args.id}. It may have been deleted.`);
    tagList = tagList.filter((x) => x.id !== args.id);
    for (const p of posts) p.tags = (p.tags ?? []).filter((x) => x !== t.name);
    for (const s of seriesList) s.tags = s.tags.filter((x) => x !== t.name);
    changed();
  },

  // ---------------------------------------------------------------- library (additions 0.5)

  async list_templates(): Promise<Template[]> {
    await delay();
    return structuredClone([...templates].sort((a, b) => a.name.localeCompare(b.name)));
  },

  async save_template(args: { template: TemplateInput }): Promise<Template> {
    await delay(150);
    nameOk(args.template.name, "template");
    const { id, name, content } = args.template;
    const old = id ? templates.find((x) => x.id === id) : undefined;
    if (id && !old) throw new PostaError("not_found", `Could not find template ${id}. It may have been deleted.`);
    const t: Template = old ? { ...old, name: name.trim(), content, updatedAt: iso(new Date()) } : { id: uuid(), name: name.trim(), content, ...stampNew() };
    templates = [...templates.filter((x) => x.id !== t.id), t];
    return structuredClone(t);
  },

  async delete_template(args: { id: string }): Promise<void> {
    await delay();
    templates = templates.filter((x) => x.id !== args.id);
  },

  async list_signatures(): Promise<Signature[]> {
    await delay();
    return structuredClone([...signatures].sort((a, b) => a.name.localeCompare(b.name)));
  },

  async save_signature(args: { signature: SignatureInput }): Promise<Signature> {
    await delay(150);
    const input = args.signature;
    nameOk(input.name, "signature");
    if (input.channelId) requireChannel(input.channelId);
    const old = input.id ? signatures.find((x) => x.id === input.id) : undefined;
    if (input.id && !old) throw new PostaError("not_found", `Could not find signature ${input.id}. It may have been deleted.`);
    const sig: Signature = {
      ...(old ?? { id: uuid(), ...stampNew() }),
      name: input.name.trim(),
      content: input.content,
      channelId: input.channelId ?? null,
      autoAdd: !!input.autoAdd,
      updatedAt: iso(new Date()),
    };
    // Like Postiz: one auto-added signature per scope.
    if (sig.autoAdd) for (const x of signatures) if ((x.channelId ?? null) === sig.channelId && x.id !== sig.id) x.autoAdd = false;
    signatures = [...signatures.filter((x) => x.id !== sig.id), sig];
    return structuredClone(sig);
  },

  async delete_signature(args: { id: string }): Promise<void> {
    await delay();
    signatures = signatures.filter((x) => x.id !== args.id);
  },

  async list_sets(): Promise<PostSet[]> {
    await delay();
    return structuredClone([...sets].sort((a, b) => a.name.localeCompare(b.name)));
  },

  async save_set(args: { set: PostSetInput }): Promise<PostSet> {
    await delay(150);
    const input = args.set;
    nameOk(input.name, "set");
    const old = input.id ? sets.find((x) => x.id === input.id) : undefined;
    if (input.id && !old) throw new PostaError("not_found", `Could not find set ${input.id}. It may have been deleted.`);
    const set: PostSet = { ...(old ?? { id: uuid(), ...stampNew() }), name: input.name.trim(), post: structuredClone(input.post), updatedAt: iso(new Date()) };
    sets = [...sets.filter((x) => x.id !== set.id), set];
    return structuredClone(set);
  },

  async delete_set(args: { id: string }): Promise<void> {
    await delay();
    sets = sets.filter((x) => x.id !== args.id);
  },

  // -------------------------------------------------------------- channel organization (0.5)

  /** The core's set_channel_name: a local name, or null/blank for the platform's. */
  async set_channel_name(args: { id: string; name: string | null }): Promise<Channel> {
    await delay();
    const ch = requireChannel(args.id);
    const n = args.name?.split(/\s+/).filter(Boolean).join(" ") ?? "";
    if (n.length > 100) throw new PostaError("invalid", "The channel name can be at most 100 characters");
    ch.customName = n || null;
    ch.name = ch.customName ?? ch.platformName;
    changed();
    return structuredClone(ch);
  },

  /** The core's set_channel_picture. In the browser `path` is a data: URL of the picked file; null resets. */
  async set_channel_picture(args: { id: string; path: string | null }): Promise<Channel> {
    await delay();
    const ch = requireChannel(args.id);
    if (args.path !== null && !/^data:image\//.test(args.path)) throw new PostaError("invalid", "This isn't a picture Posta can read (JPEG, PNG, GIF or WebP)");
    ch.customPicture = args.path !== null;
    ch.avatarUrl = args.path ?? ch.platformAvatarUrl ?? null;
    changed();
    return structuredClone(ch);
  },

  /** The core's set_time_slots: minutes after local midnight; null goes back to the defaults. */
  async set_time_slots(args: { id: string; slots: number[] | null }): Promise<Channel> {
    await delay();
    const ch = requireChannel(args.id);
    if (args.slots?.some((m) => !Number.isInteger(m) || m < 0 || m >= 1440)) throw new PostaError("invalid", "A time slot is minutes after midnight, below 1440");
    const slots = args.slots === null ? [...DEFAULT_TIME_SLOTS] : [...new Set(args.slots)].sort((a, b) => a - b);
    if (slots.length > 96) throw new PostaError("invalid", "A channel can have at most 96 time slots");
    ch.timeSlots = slots;
    changed();
    return structuredClone(ch);
  },

  /** The core's next_free_slot: the first slot of the channels, after now, that none of their posts is at. */
  async next_free_slot(args: { channelIds: string[] }): Promise<string> {
    await delay(80);
    const chosen = args.channelIds.length ? args.channelIds.map(requireChannel) : channels.filter((c) => !c.disabled);
    let slots = [...new Set(chosen.flatMap((c) => c.timeSlots))].sort((a, b) => a - b);
    if (!slots.length) slots = [...DEFAULT_TIME_SLOTS];
    const ids = new Set(chosen.map((c) => c.id));
    const taken = new Set(posts.filter((p) => !p.parentId && p.publishAt && ids.has(p.channelId)).map((p) => Math.floor(new Date(p.publishAt!).getTime() / 60_000)));
    const nowMs = Date.now();
    const today = new Date();
    for (let day = 0; day <= 366; day++) {
      // Local dates: a skipped wall time moves forward by the gap, a repeated one is the first (as in the core).
      const moments = [...new Set(slots.map((m) => new Date(today.getFullYear(), today.getMonth(), today.getDate() + day, Math.floor(m / 60), m % 60).getTime()))].sort((a, b) => a - b);
      const free = moments.find((t) => t > nowMs && !taken.has(Math.floor(t / 60_000)));
      if (free !== undefined) return new Date(free).toISOString();
    }
    throw new PostaError("invalid", "Every time slot of the next year is taken");
  },

  async customers(): Promise<Customer[]> {
    await delay(60);
    return customers
      .map((c) => ({ ...c, channelCount: channels.filter((ch) => ch.customerId === c.id).length }))
      .sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
  },

  /** Creates a group, or returns the one with this name (case ignored). */
  async create_customer(args: { name: string }): Promise<Customer> {
    await delay();
    const name = cleanGroupName(args.name);
    let c = customers.find((x) => x.name.toLowerCase() === name.toLowerCase());
    if (!c) {
      c = { id: uuid(), name, createdAt: iso(new Date()) };
      customers = [...customers, c];
      changed();
    }
    return { ...c, channelCount: channels.filter((ch) => ch.customerId === c.id).length };
  },

  async rename_customer(args: { id: string; name: string }): Promise<Customer> {
    await delay();
    const c = requireCustomer(args.id);
    const name = cleanGroupName(args.name);
    if (customers.some((x) => x.id !== c.id && x.name.toLowerCase() === name.toLowerCase())) throw new PostaError("invalid", `There is already a group named ${name}`);
    c.name = name;
    changed();
    return { ...c, channelCount: channels.filter((ch) => ch.customerId === c.id).length };
  },

  /** Deletes a group; its channels stay, without a group. */
  async delete_customer(args: { id: string }): Promise<void> {
    await delay();
    requireCustomer(args.id);
    customers = customers.filter((c) => c.id !== args.id);
    for (const ch of channels) if (ch.customerId === args.id) ch.customerId = null;
    changed();
  },

  async set_channel_customer(args: { id: string; customerId: string | null }): Promise<Channel> {
    await delay();
    const ch = requireChannel(args.id);
    if (args.customerId) requireCustomer(args.customerId);
    ch.customerId = args.customerId;
    changed();
    return structuredClone(ch);
  },

  // ------------------------------------------------------------ calendar views and search (0.9)

  async query_posts(args: { query: PostQuery }): Promise<Page<Post>> {
    await delay();
    const q = args.query ?? {};
    const from = q.from ? new Date(q.from).getTime() : -Infinity;
    const to = q.to ? new Date(q.to).getTime() : Infinity;
    const tag = q.tag?.trim().toLowerCase();
    const words = searchWords(q.search);
    const time = (p: Post) => new Date(p.publishAt ?? p.createdAt).getTime();
    const list = posts
      .filter((p) => {
        const t = time(p);
        return (
          t >= from &&
          t <= to &&
          (!q.status || p.status === q.status) &&
          (!q.channelId || p.channelId === q.channelId) &&
          (!q.rootsOnly || !p.parentId) &&
          (!tag || (p.tags ?? []).some((x) => x.toLowerCase() === tag)) &&
          (!q.needsAttention || p.status === "failed" || p.status === "needs_review" || isLate(p)) &&
          matchesSearch(p, words)
        );
      })
      .sort((a, b) => (q.newestFirst ? time(b) - time(a) : time(a) - time(b)) || a.groupId.localeCompare(b.groupId));
    const offset = q.offset ?? 0;
    const items = q.limit == null ? list.slice(offset) : list.slice(offset, offset + q.limit);
    return structuredClone({ items, total: list.length });
  },

  async move_post(args: { id: string; at: string | null }): Promise<Post> {
    const p = requirePost(args.id);
    if (p.parentId) throw new PostaError("invalid", "A reply moves with its thread. Move the first post of the thread.");
    if (p.status === "publishing" && !p.upload) throw new PostaError("invalid", "The post is being sent right now, so it can't move.");
    if (p.status === "published") throw new PostaError("invalid", "A published post can't move. Use “Publish again” to post it at another time.");
    if (p.status !== "draft" && p.status !== "scheduled")
      throw new PostaError("invalid", `Only scheduled posts and drafts can move; this one is ${p.status.replace("_", " ")}. Open it to send it again.`);
    if (p.status === "scheduled" && !args.at) throw new PostaError("invalid", "A scheduled post needs a time.");
    if (p.status === "scheduled" && args.at && new Date(args.at).getTime() < Date.now())
      throw new PostaError("invalid", "That time has passed. Choose a later time.");
    if (!args.at) {
      await mock.update_post({ id: p.id, patch: {} });
      for (const id of [p.id, ...descendants(p.id)]) requirePost(id).publishAt = null;
      changed();
      return structuredClone(requirePost(p.id));
    }
    const moved = await mock.update_post({ id: p.id, patch: { publishAt: args.at } });
    changed();
    return moved;
  },

  async search_media(args: { search?: string | null; limit?: number | null; offset?: number }): Promise<Page<Media>> {
    await delay();
    const words = searchWords(args.search);
    const list = media.filter((m) => words.every((w) => (m.name ?? "").toLowerCase().includes(w) || (m.alt ?? "").toLowerCase().includes(w)));
    const offset = args.offset ?? 0;
    const items = args.limit == null ? list.slice(offset) : list.slice(offset, offset + args.limit);
    return structuredClone({ items, total: list.length });
  },

  // Automation (0.11), kept in its own file.
  ...makeAutomationMock({
    channelIds: () => channels.map((c) => c.id),
    addMedia: (m) => {
      media = [m, ...media];
    },
    addDraft: (channelId, content) => {
      const p = seedPost(Math.max(0, channels.findIndex((c) => c.id === channelId)), content, new Date(), "draft");
      p.publishAt = null;
      posts = [...posts, p];
      return structuredClone(p);
    },
    changed: () => changed(),
  }),
};

/** The words of a search, lower-cased (the core's calendar::search_words). */
function searchWords(search: string | null | undefined): string[] {
  return (search ?? "").toLowerCase().split(/\s+/).filter(Boolean);
}

/** A post's text as shown, lower-cased: tags removed, common entities decoded (the core's posta_text). */
function plainText(html: string): string {
  return html
    .replace(/<[^>]*>/g, " ")
    .replace(/&nbsp;/g, " ")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&")
    .toLowerCase();
}

/** Like the core: every word in the thread's text on the channel, the channel's name or a tag. */
function matchesSearch(p: Post, words: string[]): boolean {
  if (!words.length) return true;
  const thread = posts.filter((x) => x.groupId === p.groupId && x.channelId === p.channelId).map((x) => plainText(x.content));
  const name = (channels.find((c) => c.id === p.channelId)?.name ?? "").toLowerCase();
  const tags = (p.tags ?? []).map((t) => t.toLowerCase());
  return words.every((w) => thread.some((t) => t.includes(w)) || name.includes(w) || tags.some((t) => t.includes(w)));
}

// Seed the library and one recurring post so the screens have something to show.
(function seedLibrary() {
  if (emptyStart) return;
  tagList = [
    { id: uuid(), name: "Launch", color: "#2563eb" },
    { id: uuid(), name: "Studio", color: "#16a34a" },
    { id: uuid(), name: "Events", color: "#d97706" },
  ];
  const byText = (start: string) => posts.find((p) => p.content.startsWith(start));
  const tagGroup = (start: string, names: string[]) => {
    const p = byText(start);
    if (p) setGroupTags(p.groupId, names);
  };
  tagGroup("Shipping the new export flow", ["Launch"]);
  tagGroup("Behind the scenes", ["Studio"]);
  tagGroup("We’re open late", ["Events"]);
  tagGroup("Closed Saturday", ["Events"]);
  tagGroup("New glaze tests", ["Studio"]);
  const stamp = stampNew();
  templates = [{ id: uuid(), name: "Event announcement", content: "Join us on [day] at [time] for [event]. [Where] — everyone welcome.", ...stamp }];
  signatures = [{ id: uuid(), name: "Studio sign-off", content: "— The studio team", channelId: null, autoAdd: false, ...stamp }];
  const first = channels[0];
  if (first) {
    const at = setMinutes(setHours(addDays(new Date(), 1), 8), 0);
    const s: Series = {
      id: uuid(),
      repeat: { kind: "weekly", weekdays: [0, 3] },
      post: { channelIds: [first.id], content: "Studio hours this week: Monday to Thursday 10–6, Friday 10–4.", mode: "schedule", publishAt: iso(at) },
      tags: ["Studio"],
      startsAt: iso(at),
      lastAt: iso(at),
      upcoming: [],
      stoppedAt: null,
      ...stamp,
    };
    seriesList = [s];
    makeOccurrence(s, at);
    sets = [{ id: uuid(), name: "Shop update", post: { channelIds: channels.slice(0, 3).map((c) => c.id), content: "New in the shop: ", tags: ["Launch"] }, ...stamp }];
  }
})();

function requireCustomer(id: string): MockCustomer {
  const c = customers.find((x) => x.id === id);
  if (!c) throw new PostaError("not_found", `Could not find group ${id}. It may have been deleted.`);
  return c;
}

function cleanGroupName(name: string): string {
  const n = name.split(/\s+/).filter(Boolean).join(" ");
  if (!n) throw new PostaError("invalid", "The group name can't be empty");
  if (n.length > 100) throw new PostaError("invalid", "The group name can be at most 100 characters");
  return n;
}
