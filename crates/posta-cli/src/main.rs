//! `posta`: command-line front for posta-core. Every command goes through
//! the `Posta` facade; this file only parses arguments and prints results.

/// A message for the person on stderr. Unlike `eprintln!` it does not panic
/// when stderr is gone (a closed pipe, a reader that stopped after the
/// sign-in address): the command carries on and still prints its result.
macro_rules! note {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($t)*);
    }};
}

use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use clap::{Args, Parser, Subcommand};
use posta_core::{
    AnalyticsMetric, ConnectOutcome, CopyKind, CopyPost, Fields, FindOptions, LateAction,
    PlatformPostList, PlatformPostsStatus, PostMode, PostQuery, PostStatus, Posta, Repeat,
    SeriesPatch, SignatureInput, TemplateInput, default_data_dir,
};
use serde::Serialize;

mod ai;
mod automation;
mod org;
mod plugs;
mod posts;
mod relay;
mod replies;
mod settings;
mod terminal_command;
mod workspaces;

#[derive(Parser)]
#[command(name = "posta", version, about = "Local-first social media scheduler")]
struct Cli {
    /// Print machine-readable JSON.
    #[arg(long, global = true)]
    json: bool,
    /// Data folder (default: the current workspace's folder under the
    /// platform app-data dir, or POSTA_DATA_DIR). Wins over --workspace.
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    /// Workspace to use, by name or id (default: the current one; see
    /// `posta workspaces`).
    #[arg(long, global = true)]
    workspace: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Manage connected accounts.
    #[command(subcommand)]
    Channels(ChannelsCmd),
    /// List the platforms Posta can post to, and the fields each needs.
    Providers,
    /// Create, list and delete posts.
    #[command(subcommand)]
    Post(PostCmd),
    /// Manage the media library.
    #[command(subcommand)]
    Media(MediaCmd),
    /// The storage bucket some platforms fetch media from (Instagram,
    /// TikTok photos, ...). The secret key is never printed.
    #[command(subcommand)]
    Bucket(BucketCmd),
    /// Statistics read live from the platform (Facebook, Instagram,
    /// TikTok). Others answer "not available".
    #[command(subcommand)]
    Analytics(AnalyticsCmd),
    /// Recurring posts: list, change or stop them. Create one with
    /// `posta post create --at ... --repeat ...`.
    #[command(subcommand)]
    Series(SeriesCmd),
    /// Tags on posts.
    #[command(subcommand)]
    Tags(TagsCmd),
    /// Saved text to start posts from.
    #[command(subcommand)]
    Templates(TemplatesCmd),
    /// Lines added at the end of posts.
    #[command(subcommand)]
    Signatures(SignaturesCmd),
    /// Saved post setups (channels, text, settings, tags).
    #[command(subcommand)]
    Sets(SetsCmd),
    /// Scheduler status: running, next post, late posts.
    Status,
    /// Run the scheduler in the foreground until Ctrl-C.
    Daemon,
    /// Customer groups of channels.
    #[command(subcommand)]
    Groups(org::GroupsCmd),
    /// AI writing with your own key: settings, rewrite, generate, split,
    /// images. Text is sent to the AI service only by these commands.
    #[command(subcommand)]
    Ai(ai::AiCmd),
    /// App settings: the time zone.
    #[command(subcommand)]
    Settings(settings::SettingsCmd),
    /// Publish while your computer is off: a relay in your own Cloudflare
    /// account (status, guide, setup, check, update, remove).
    #[command(subcommand)]
    Relay(relay::RelayCmd),
    /// Post new items of RSS and Atom feeds.
    #[command(subcommand)]
    Feeds(automation::FeedsCmd),
    /// Tell another program when posts are published or fail.
    #[command(subcommand)]
    Webhooks(automation::WebhooksCmd),
    /// Separate workspaces: list, create, rename, delete, use.
    #[command(subcommand)]
    Workspaces(workspaces::WorkspacesCmd),
    /// Make typing `posta` work in a terminal: status, add, remove. The
    /// same as Settings → Assistants in the app.
    #[command(subcommand)]
    Command(terminal_command::CommandCmd),
    /// Repost or reply after likes, and other accounts acting on posts.
    #[command(subcommand)]
    Plugs(plugs::PlugsCmd),
    /// Answer Instagram comments that have certain words, while Posta runs.
    #[command(subcommand)]
    Replies(replies::RepliesCmd),
}

#[derive(Subcommand)]
enum ChannelsCmd {
    List,
    /// Connect an account: `posta channels add bluesky --field identifier=me.bsky.social --field password=...`
    Add {
        provider: String,
        /// key=value, repeatable. Run `posta providers` for the keys.
        #[arg(long = "field", short = 'f', value_parser = parse_kv)]
        fields: Vec<(String, String)>,
    },
    Remove {
        id: String,
    },
    /// Connect an account through the browser (OAuth platforms):
    /// `posta channels connect <provider> --field client_id=...`, or on your
    /// own server: `posta channels connect mastodon --server mastodon.social`.
    /// Prints the sign-in address on stderr and waits for the browser to
    /// come back.
    Connect {
        provider: String,
        /// Mastodon: your server's address (`mastodon.social`). Posta
        /// registers itself there and opens the server's sign-in page; no
        /// developer app or keys needed. If the server does not allow
        /// that, use `posta channels add mastodon` with an access token.
        #[arg(long)]
        server: Option<String>,
        /// App credentials, key=value, repeatable (asked once per platform;
        /// saved for the next account).
        #[arg(long = "field", short = 'f', value_parser = parse_kv)]
        fields: Vec<(String, String)>,
        /// Account to connect when the sign-in offers several, repeatable.
        #[arg(long = "account")]
        accounts: Vec<String>,
        /// Sign-in choice that asks for more permissions, repeatable. For
        /// Facebook and Instagram, `comments` lets thread replies be posted
        /// as comments; `analytics` (Facebook, Instagram, Threads, TikTok)
        /// reads statistics. Add the permissions to your app first: Posta
        /// prints the steps, and the platform refuses the whole sign-in
        /// when one is missing.
        #[arg(long = "option")]
        options: Vec<String>,
        /// Don't wait for the browser: paste the address the browser ended
        /// on (stdin) instead.
        #[arg(long)]
        paste: bool,
        /// Don't open a browser; only print the address.
        #[arg(long)]
        no_browser: bool,
    },
    /// The fields the channel's platform adds to a post (YouTube's title,
    /// Pinterest's board), for `posta post create --set`. With a field's
    /// name: its choices, such as the account's boards.
    Settings {
        id: String,
        key: Option<String>,
    },
    #[command(flatten)]
    Org(org::OrgCmd),
}

#[derive(Subcommand)]
enum PostCmd {
    /// Save, schedule or publish a post on one or more channels:
    /// `posta post create --channel <id> --text "..." --media cake.mp4
    /// --set title="Lemon cake" --at 2026-12-24T09:00:00+01:00`.
    Create(CreateArgs),
    /// Every problem a post would have, per channel, without saving it.
    /// Takes what `create` takes; exits with 1 when there is a problem.
    Check(posts::DraftArgs),
    /// One post in full: text, fields, media, thread, and what went wrong.
    Show {
        id: String,
    },
    /// Change or reschedule a post that has not been sent. What you don't
    /// name stays as it is.
    Edit(posts::EditArgs),
    List {
        /// RFC 3339 start time.
        #[arg(long, value_parser = parse_time)]
        from: Option<DateTime<Utc>>,
        /// RFC 3339 end time.
        #[arg(long, value_parser = parse_time)]
        to: Option<DateTime<Utc>>,
        /// draft, scheduled, publishing, published, failed, needs_review
        #[arg(long, value_parser = parse_status)]
        status: Option<PostStatus>,
        /// Only posts with this tag.
        #[arg(long)]
        tag: Option<String>,
        /// Only posts with these words (any case) in the text, a reply,
        /// the channel's name or a tag.
        #[arg(long)]
        search: Option<String>,
    },
    Delete {
        id: String,
    },
    /// Copy a post as a new one (a draft unless --at or --now): a duplicate,
    /// or with --republish a sent, failed or needs-review post to send again.
    Copy {
        id: String,
        #[arg(long)]
        republish: bool,
        /// Copy it on every channel it was posted to.
        #[arg(long)]
        all_channels: bool,
        #[arg(long, value_parser = parse_time)]
        at: Option<DateTime<Utc>>,
        #[arg(long, conflicts_with = "at")]
        now: bool,
    },
    /// Set a post's tags (replaces them; none clears them).
    Tag {
        id: String,
        #[arg(long = "tag")]
        tags: Vec<String>,
    },
    /// Posts more than the catch-up window late, waiting for a decision.
    Late,
    /// Decide on a late post: send it now or turn it back into a draft.
    Resolve {
        id: String,
        #[arg(value_parser = ["send", "skip"])]
        action: String,
    },
    /// The account's latest posts on the post's platform, with the one that
    /// looks like this post marked. Reads only.
    Find {
        id: String,
        /// Most posts to list (1-100, default 20).
        #[arg(long)]
        limit: Option<usize>,
        /// Read again even if a listing from the last 15 minutes is kept.
        #[arg(long)]
        refresh: bool,
        /// On a platform that charges for every read (X): list anyway.
        #[arg(long)]
        go_ahead: bool,
    },
    /// Record that the post is the one already on the platform with this
    /// id (from `post find`): it becomes published; nothing is sent.
    Link {
        id: String,
        #[arg(long)]
        remote: String,
    },
    /// A post waiting for review did not go out: back to a draft, or
    /// scheduled again with --at.
    NotSent {
        id: String,
        #[arg(long, value_parser = parse_time)]
        at: Option<DateTime<Utc>>,
    },
    /// Change the text of a published post on the platform (Mastodon,
    /// LinkedIn, Facebook Page posts). Sent once.
    EditLive {
        id: String,
        #[arg(long)]
        text: String,
    },
}

#[derive(Args)]
struct CreateArgs {
    #[command(flatten)]
    post: posts::DraftArgs,
    /// Publish right away (sends it before returning).
    #[arg(long, conflicts_with_all = ["at", "draft"])]
    now: bool,
    /// Save as a draft (the default when no time is given). With --at, the
    /// time is only planned: a draft is not published.
    #[arg(long, conflicts_with = "repeat")]
    draft: bool,
    /// Repeat the post (needs --at, the first time): daily, every:<days>,
    /// weekly, biweekly, monthly, or weekly:mon,thu.
    #[arg(long, value_parser = parse_repeat, requires = "at")]
    repeat: Option<Repeat>,
    /// Tag, repeatable.
    #[arg(long = "tag")]
    tags: Vec<String>,
}

/// `post find` as text: one line per platform post, the suggestion marked.
fn platform_posts_text(list: &PlatformPostList) -> String {
    match list.status {
        PlatformPostsStatus::Ok => {}
        PlatformPostsStatus::NeedsGoAhead => {
            return format!(
                "{} {} Run it again with --go-ahead to list anyway.",
                list.reason.clone().unwrap_or_default(),
                list.cost_note.clone().unwrap_or_default()
            );
        }
        _ => return list.reason.clone().unwrap_or_default(),
    }
    if list.posts.is_empty() {
        return format!("No posts found on {}.", list.platform);
    }
    let mut lines: Vec<String> = list
        .posts
        .iter()
        .map(|p| {
            let mark = if list.suggestion.as_deref() == Some(p.post.id.as_str()) {
                "*"
            } else if p.matches {
                "~"
            } else {
                " "
            };
            let when = p
                .post
                .created_at
                .map(|t| t.to_rfc3339())
                .unwrap_or_else(|| "-".into());
            let text: String = p.post.text.chars().take(60).collect();
            let linked = p
                .linked_post_id
                .as_deref()
                .map(|l| format!("  (linked to {l})"))
                .unwrap_or_default();
            format!(
                "{mark} {}  {when}  {}  {text}{linked}",
                p.post.id, p.post.url
            )
        })
        .collect();
    if let Some(s) = &list.suggestion {
        lines.push(format!(
            "* looks like this post. If it is, run: posta post link {} --remote {s}",
            list.post_id
        ));
    }
    lines.join("\n")
}

#[derive(Subcommand)]
enum SeriesCmd {
    List,
    /// Change the text or the rule. Upcoming posts not edited on their own
    /// are replaced.
    Update {
        id: String,
        #[arg(long)]
        text: Option<String>,
        #[arg(long, value_parser = parse_repeat)]
        repeat: Option<Repeat>,
        /// Replaces the tags, repeatable.
        #[arg(long = "tag")]
        tags: Vec<String>,
    },
    /// Stop repeating. Unsent posts are deleted; sent ones stay.
    Stop {
        id: String,
    },
}

#[derive(Subcommand)]
enum TagsCmd {
    List,
    Delete { id: String },
}

#[derive(Subcommand)]
enum TemplatesCmd {
    List,
    Add {
        name: String,
        #[arg(long)]
        text: String,
    },
    Delete {
        id: String,
    },
}

#[derive(Subcommand)]
enum SignaturesCmd {
    List,
    Add {
        name: String,
        #[arg(long)]
        text: String,
        /// Only for this channel (default: every channel).
        #[arg(long)]
        channel: Option<String>,
        /// Add it to new posts on its own.
        #[arg(long)]
        auto_add: bool,
    },
    Delete {
        id: String,
    },
}

#[derive(Subcommand)]
enum SetsCmd {
    List,
    Delete { id: String },
}

#[derive(Subcommand)]
enum MediaCmd {
    Add {
        path: PathBuf,
    },
    /// Describe a file for people who can't see it (--alt), or choose a
    /// video's cover. Posts take these over when they are saved.
    Details(posts::DetailsArgs),
    /// Download an image or video into the library. Addresses on this
    /// computer or a private network need --allow-local (which covers the
    /// address given: a redirect elsewhere must still be public).
    AddUrl {
        url: String,
        #[arg(long)]
        allow_local: bool,
    },
    List {
        /// Only files with these words (any case) in the name or alt text.
        #[arg(long)]
        search: Option<String>,
    },
    Delete {
        id: String,
    },
}

#[derive(Subcommand)]
enum AnalyticsCmd {
    /// A channel's statistics: `posta analytics channel <id> --days 30`.
    Channel {
        id: String,
        /// One of the platform's ranges (`posta providers`, analytics.days).
        #[arg(long, default_value_t = 7)]
        days: u32,
        /// Ask the platform again instead of using an answer from the last hour.
        #[arg(long)]
        refresh: bool,
    },
    /// A published post's statistics.
    Post {
        id: String,
        #[arg(long)]
        refresh: bool,
    },
}

#[derive(Subcommand)]
enum BucketCmd {
    /// Show the saved bucket settings (without the secret key).
    Show,
    /// Save bucket settings. The secret access key is read from
    /// POSTA_BUCKET_SECRET_ACCESS_KEY, or from stdin with
    /// --secret-from-stdin; when neither is given the saved one is kept.
    Set(BucketSetArgs),
    /// Upload a small file, fetch it from the address a platform would get,
    /// and delete it.
    Test,
    /// Forget the bucket settings and the secret key.
    Clear,
}

#[derive(Args)]
struct BucketSetArgs {
    /// S3 API address, for example https://<account>.r2.cloudflarestorage.com.
    /// Leave out for Amazon S3.
    #[arg(long, default_value = "")]
    endpoint: String,
    /// `auto` for Cloudflare R2.
    #[arg(long)]
    region: String,
    #[arg(long)]
    bucket: String,
    #[arg(long)]
    access_key_id: String,
    /// Public address of the bucket (an R2 custom domain or r2.dev address).
    /// Without it Posta hands out signed links valid for 15 minutes.
    #[arg(long)]
    public_base_url: Option<String>,
    /// Use bucket.endpoint/key addresses instead of endpoint/bucket/key.
    #[arg(long)]
    virtual_host_style: Option<bool>,
    /// Read the secret access key from the first line of stdin.
    #[arg(long)]
    secret_from_stdin: bool,
}

/// Bucket settings as printed: everything except the secret key.
fn bucket_view(c: &posta_core::BucketConfig) -> serde_json::Value {
    serde_json::json!({
        "endpoint": c.endpoint,
        "region": c.region,
        "bucket": c.bucket,
        "accessKeyId": c.access_key_id,
        "publicBaseUrl": c.public_base_url,
        "virtualHostStyle": c.virtual_host_style,
        "secretAccessKey": "saved, not shown",
    })
}

fn bucket_lines(c: &posta_core::BucketConfig) -> String {
    format!(
        "Endpoint:      {}\nRegion:        {}\nBucket:        {}\nAccess key id: {}\nPublic URL:    {}\nSecret key:    saved, not shown",
        if c.endpoint.is_empty() {
            "Amazon S3"
        } else {
            &c.endpoint
        },
        c.region,
        c.bucket,
        c.access_key_id,
        c.public_base_url
            .as_deref()
            .unwrap_or("none (signed links valid for 15 minutes)")
    )
}

fn parse_kv(s: &str) -> Result<(String, String), String> {
    s.split_once('=')
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .ok_or_else(|| format!("expected key=value, got `{s}`"))
}

fn parse_time(s: &str) -> Result<DateTime<Utc>, String> {
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|e| format!("not an RFC 3339 time ({e})"))
}

/// `daily`, `every:3`, `weekly`, `biweekly`, `monthly`, `weekly:mon,thu`.
fn parse_repeat(s: &str) -> Result<Repeat, String> {
    const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
    let s = s.trim().to_ascii_lowercase();
    let r = match s.as_str() {
        "daily" => Repeat::Days { every: 1 },
        "weekly" => Repeat::Days { every: 7 },
        "biweekly" => Repeat::Days { every: 14 },
        "monthly" => Repeat::Monthly,
        other => {
            if let Some(n) = other.strip_prefix("every:") {
                Repeat::Days {
                    every: n
                        .parse()
                        .map_err(|_| format!("`{n}` is not a number of days"))?,
                }
            } else if let Some(list) = other.strip_prefix("weekly:") {
                let weekdays = list
                    .split(',')
                    .map(|d| {
                        let d = d.trim();
                        DAYS.iter()
                            .position(|x| d.starts_with(x))
                            .map(|i| i as u8)
                            .ok_or_else(|| format!("unknown day `{d}` (mon..sun)"))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Repeat::Weekly { weekdays }
            } else {
                return Err(format!(
                    "unknown rule `{other}`: daily, every:<days>, weekly, biweekly, monthly or weekly:mon,thu"
                ));
            }
        }
    };
    posta_core::series::check_repeat(&r).map_err(|e| e.to_string())
}

fn series_line(s: &posta_core::Series) -> String {
    let state = match s.stopped_at {
        Some(t) => format!("stopped {}", fmt_time(Some(t))),
        None => format!(
            "next {}",
            fmt_time(
                std::iter::once(s.last_at)
                    .chain(s.upcoming.iter().copied())
                    .find(|t| *t > Utc::now())
            )
        ),
    };
    format!(
        "{}  {:<24} {}  {}",
        s.id,
        posta_core::series::describe(&s.repeat),
        state,
        s.post.content.lines().next().unwrap_or("")
    )
}

fn deleted(out: &Out, id: &str) -> Result<()> {
    out.print(&serde_json::json!({ "deleted": id }), || {
        format!("Deleted {id}")
    })
}

fn parse_status(s: &str) -> Result<PostStatus, String> {
    PostStatus::parse(s).ok_or_else(|| format!("unknown status `{s}`"))
}

struct Out {
    json: bool,
}

impl Out {
    fn print<T: Serialize>(&self, value: &T, human: impl FnOnce() -> String) -> Result<()> {
        if self.json {
            println!("{}", serde_json::to_string_pretty(value)?);
        } else {
            let s = human();
            if !s.is_empty() {
                println!("{s}");
            }
        }
        Ok(())
    }
}

/// One line per metric (its period value, and the previous period's), or
/// the reason there are none.
fn analytics_lines(title: &str, reason: Option<&str>, metrics: &[AnalyticsMetric]) -> String {
    if let Some(r) = reason {
        return r.to_string();
    }
    if metrics.is_empty() {
        return format!("{title}: the platform reported no statistics.");
    }
    let num = |v: f64| {
        if v.fract() == 0.0 {
            format!("{v:.0}")
        } else {
            format!("{v:.2}")
        }
    };
    let mut lines = vec![format!("{title}:")];
    for m in metrics {
        let mut l = format!(
            "  {}: {}{}",
            m.label,
            m.total.map(num).unwrap_or_else(|| "-".into()),
            if m.percent { "%" } else { "" }
        );
        if let Some(p) = &m.previous {
            l.push_str(&format!(" (previous period: {})", num(p.total)));
        }
        lines.push(l);
    }
    lines.join("\n")
}

fn fmt_time(t: Option<DateTime<Utc>>) -> String {
    t.map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_else(|| "-".into())
}

fn post_line(p: &posta_core::Post) -> String {
    let mut s = format!(
        "{}  {:<12} {}  {}",
        p.id,
        p.status.as_str(),
        fmt_time(p.publish_at),
        p.content.lines().next().unwrap_or("")
    );
    if let Some(u) = &p.release_url {
        s.push_str(&format!("\n    {u}"));
    }
    if let Some(e) = &p.error {
        s.push_str(&format!("\n    {e}"));
    }
    s
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let json = cli.json;
    if let Err(e) = run(cli).await {
        if json {
            println!("{}", serde_json::json!({ "error": e.to_string() }));
        } else {
            note!("error: {e:#}");
        }
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    let out = Out { json: cli.json };
    if let Cmd::Workspaces(cmd) = cli.cmd {
        let root = cli.data_dir.unwrap_or_else(default_data_dir);
        return workspaces::run(&root, &out, cmd).await;
    }
    if let Cmd::Command(cmd) = cli.cmd {
        return terminal_command::run(&out, cmd).await;
    }
    let dir = workspaces::data_dir(cli.data_dir, cli.workspace.as_deref())?;
    let posta = match Posta::open(&dir) {
        Ok(p) => p,
        // Said as it is: nothing to add about the folder.
        Err(e @ posta_core::Error::NewerData) => bail!("{e}"),
        Err(e) => return Err(e).with_context(|| format!("opening {}", dir.display())),
    };

    match cli.cmd {
        Cmd::Providers => {
            let ps = posta.providers().await;
            out.print(&ps, || {
                ps.iter()
                    .map(|p| {
                        let fields: Vec<_> = p.fields.iter().map(|f| f.key.as_str()).collect();
                        format!("{:<10} {:<16} fields: {}", p.id, p.name, fields.join(", "))
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })?;
        }
        Cmd::Channels(c) => match c {
            ChannelsCmd::List => {
                let cs = posta.channels().await?;
                out.print(&cs, || {
                    if cs.is_empty() {
                        return "No channels. Add one with `posta channels add`.".into();
                    }
                    cs.iter()
                        .map(|c| {
                            let mut flags = String::new();
                            if c.needs_reconnect {
                                flags.push_str(" [needs reconnect]");
                            }
                            if c.disabled {
                                flags.push_str(" [disabled]");
                            }
                            format!(
                                "{}  {:<10} {} (@{}){flags}",
                                c.id,
                                c.provider,
                                c.name,
                                c.username.as_deref().unwrap_or("-")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })?;
            }
            ChannelsCmd::Settings { id, key } => {
                posts::settings(&posta, &out, &id, key.as_deref()).await?
            }
            ChannelsCmd::Add { provider, fields } => {
                let mut map = Fields::new();
                for (k, v) in fields {
                    map.insert(k, serde_json::Value::String(v));
                }
                let c = posta.add_channel(&provider, map).await?;
                out.print(&c, || {
                    format!("Connected {} as {} ({})", c.provider, c.name, c.id)
                })?;
            }
            ChannelsCmd::Connect {
                provider,
                server,
                fields,
                accounts,
                options,
                paste,
                no_browser,
            } => {
                let start = match server {
                    Some(server) => {
                        if !fields.is_empty() || !options.is_empty() {
                            bail!("--server signs in without --field or --option");
                        }
                        posta.begin_server_connect(&provider, &server).await?
                    }
                    None => {
                        let per_server = posta
                            .providers()
                            .await
                            .into_iter()
                            .any(|p| p.id == provider && p.server_sign_in.is_some());
                        if per_server {
                            bail!(
                                "{provider} signs in on your own server: add --server <address>, for example --server mastodon.social"
                            );
                        }
                        let mut map = Fields::new();
                        for (k, v) in fields {
                            map.insert(k, serde_json::Value::String(v));
                        }
                        // What each chosen option needs in the developer
                        // app, before the browser opens: the platform
                        // refuses the whole sign-in when one is missing.
                        if !options.is_empty() {
                            print_option_steps(&posta, &provider, &options).await;
                        }
                        posta.begin_connect_with(&provider, map, &options).await?
                    }
                };
                let chans = match connect(&posta, start, accounts, paste, no_browser).await {
                    Ok(c) => c,
                    Err(e) => {
                        // A sign-in that did not come back, was cancelled
                        // or refused (not wrong keys or a network problem).
                        let sign_in = e
                            .downcast_ref::<posta_core::Error>()
                            .is_some_and(|e| e.code() == "connect");
                        if sign_in && !options.is_empty() {
                            let flags = options
                                .iter()
                                .map(|o| format!("--option {o}"))
                                .collect::<Vec<_>>()
                                .join(" ");
                            note!(
                                "If the sign-in page said \"Invalid Scopes\" or \"content isn't available\", your app doesn't have a permission an option needs yet: add it (steps above), or run the command again without {flags}."
                            );
                        }
                        return Err(e);
                    }
                };
                out.print(&chans, || {
                    chans
                        .iter()
                        .map(|c| format!("Connected {} as {} ({})", c.provider, c.name, c.id))
                        .collect::<Vec<_>>()
                        .join("\n")
                })?;
            }
            ChannelsCmd::Org(cmd) => org::run_org(&posta, &out, cmd).await?,
            ChannelsCmd::Remove { id } => {
                // The same removal as the app's: the platform is asked to
                // end Posta's access where it documents a way.
                let ch = posta.get_channel(&id).await?;
                let platform = posta
                    .providers()
                    .await
                    .into_iter()
                    .find(|p| p.id == ch.provider)
                    .map(|p| p.name)
                    .unwrap_or_else(|| ch.provider.clone());
                let r = posta.remove_channel(&id).await?;
                if r.still_held > 0 {
                    eprintln!(
                        "Warning: {platform} already holds {} of this channel's scheduled posts and \
                         still publishes them at their time, unless you delete them there.",
                        r.still_held
                    );
                }
                let not_revoked = r.revoke_supported && !r.revoked;
                if not_revoked {
                    // Also in JSON mode: on stderr, so scripts see it too.
                    eprintln!(
                        "Warning: {platform} did not confirm that Posta's access to {} was ended{}. \
                         Remove Posta in the account's settings on {platform}.",
                        ch.name,
                        r.revoke_error
                            .as_deref()
                            .map(|e| format!(" ({})", e.trim_end_matches('.')))
                            .unwrap_or_default()
                    );
                }
                out.print(
                    &serde_json::json!({
                        "removed": id,
                        "revokeSupported": r.revoke_supported,
                        "revoked": r.revoked,
                        "revokeError": r.revoke_error,
                        "stillHeld": r.still_held,
                    }),
                    || {
                        if r.revoked {
                            format!("Removed {id}; {platform} ended Posta's access")
                        } else if not_revoked {
                            format!("Removed {id} from Posta")
                        } else {
                            format!(
                                "Removed {id}. {platform} has no way for Posta to end its access: \
                                 remove Posta in the account's settings on {platform}."
                            )
                        }
                    },
                )?;
            }
        },
        Cmd::Post(p) => match p {
            PostCmd::Check(d) => {
                if !posts::check(&posta, &out, d).await? {
                    // The answer is printed; an error would add to it.
                    std::process::exit(1);
                }
            }
            PostCmd::Show { id } => posts::show(&posta, &out, &id).await?,
            PostCmd::Edit(a) => {
                let p = posts::edit(&posta, a).await?;
                note_upload(&posta, std::slice::from_ref(&p)).await?;
                out.print(&p, || post_line(&p))?;
            }
            PostCmd::Create(a) => {
                let mode = if a.now {
                    PostMode::Now
                } else if a.post.at.is_some() && !a.draft {
                    PostMode::Schedule
                } else {
                    PostMode::Draft
                };
                if let Some(rule) = a.repeat {
                    let made = posts::with_draft(&posta, a.post, |mut new| {
                        new.mode = mode;
                        posta.create_series(new, rule, a.tags)
                    })
                    .await?;
                    out.print(&made, || {
                        format!(
                            "{}\n{}",
                            series_line(&made.series),
                            made.posts
                                .iter()
                                .map(post_line)
                                .collect::<Vec<_>>()
                                .join("\n")
                        )
                    })?;
                    return Ok(());
                }
                let mut posts = posts::with_draft(&posta, a.post, |mut new| {
                    new.mode = mode;
                    posta.create_post(new)
                })
                .await?;
                if !a.tags.is_empty()
                    && let Some(first) = posts.first()
                {
                    posta.set_post_tags(&first.id, a.tags).await?;
                    for p in posts.iter_mut() {
                        *p = posta.get_post(&p.id).await?;
                    }
                }
                if a.now {
                    send_now(&posta, &out, &mut posts).await?;
                } else {
                    note_upload(&posta, &posts).await?;
                }
                out.print(&posts, || {
                    posts.iter().map(post_line).collect::<Vec<_>>().join("\n")
                })?;
                if a.now
                    && let Some(p) = posts.iter().find(|p| p.status != PostStatus::Published)
                {
                    bail!("post {} is {}", p.id, p.status.as_str());
                }
            }
            PostCmd::List {
                from,
                to,
                status,
                tag,
                search,
            } => {
                let posts = posta
                    .query_posts(&PostQuery {
                        from,
                        to,
                        status,
                        tag,
                        search,
                        ..Default::default()
                    })
                    .await?
                    .items;
                out.print(&posts, || {
                    if posts.is_empty() {
                        "No posts.".into()
                    } else {
                        posts.iter().map(post_line).collect::<Vec<_>>().join("\n")
                    }
                })?;
            }
            PostCmd::Delete { id } => {
                let held = posta.held_by(&id).await?;
                posta.delete_post(&id).await?;
                if let posta_core::confirm::HeldBy::PlatformKeeps(platform) = held {
                    note!(
                        "{platform} already holds this post and still publishes it at its time, \
                         unless you delete it there."
                    );
                }
                out.print(&serde_json::json!({ "deleted": id }), || {
                    format!("Deleted {id}")
                })?;
            }
            PostCmd::Copy {
                id,
                republish,
                all_channels,
                at,
                now,
            } => {
                let mode = if now {
                    PostMode::Now
                } else if at.is_some() {
                    PostMode::Schedule
                } else {
                    PostMode::Draft
                };
                let kind = if republish {
                    CopyKind::Republish
                } else {
                    CopyKind::Duplicate
                };
                let posts = posta
                    .copy_post(
                        &id,
                        CopyPost {
                            kind,
                            mode,
                            publish_at: at,
                            all_channels,
                        },
                    )
                    .await?;
                out.print(&posts, || {
                    posts.iter().map(post_line).collect::<Vec<_>>().join("\n")
                })?;
            }
            PostCmd::Tag { id, tags } => {
                let p = posta.set_post_tags(&id, tags).await?;
                out.print(&p, || format!("{}  tags: {}", p.id, p.tags.join(", ")))?;
            }
            PostCmd::Late => {
                let posts = posta.late_posts().await?;
                out.print(&posts, || {
                    if posts.is_empty() {
                        "No late posts.".into()
                    } else {
                        posts.iter().map(post_line).collect::<Vec<_>>().join("\n")
                    }
                })?;
            }
            PostCmd::Resolve { id, action } => {
                let action = match action.as_str() {
                    "send" => LateAction::Send,
                    "skip" => LateAction::Skip,
                    other => return Err(anyhow!("unknown action {other}")),
                };
                let p = posta.resolve_late(&id, action).await?;
                out.print(&p, || post_line(&p))?;
            }
            PostCmd::Find {
                id,
                limit,
                refresh,
                go_ahead,
            } => {
                let list = posta
                    .platform_posts(
                        &id,
                        FindOptions {
                            limit,
                            go_ahead,
                            refresh,
                        },
                    )
                    .await?;
                out.print(&list, || platform_posts_text(&list))?;
            }
            PostCmd::Link { id, remote } => {
                let p = posta.link_platform_post(&id, &remote).await?;
                out.print(&p, || post_line(&p))?;
            }
            PostCmd::NotSent { id, at } => {
                let status = if at.is_some() {
                    PostStatus::Scheduled
                } else {
                    PostStatus::Draft
                };
                let p = posta.mark_not_published(&id, status, at).await?;
                out.print(&p, || post_line(&p))?;
            }
            PostCmd::EditLive { id, text } => {
                let p = posta.edit_live_post(&id, &text).await?;
                out.print(&p, || post_line(&p))?;
            }
        },
        Cmd::Media(m) => match m {
            MediaCmd::Details(a) => posts::details(&posta, &out, a).await?,
            MediaCmd::Add { path } => {
                let m = posta.import_media(&path).await?;
                out.print(&m, || format!("{}  {}  {} bytes", m.id, m.mime, m.size))?;
            }
            MediaCmd::AddUrl { url, allow_local } => {
                automation::add_url(&posta, &out, &url, allow_local).await?
            }
            MediaCmd::List { search } => {
                let ms = posta.search_media(search.as_deref(), None, 0).await?.items;
                out.print(&ms, || {
                    if ms.is_empty() {
                        return "No media.".into();
                    }
                    ms.iter()
                        .map(|m| {
                            let name = m.name.as_deref().unwrap_or(&m.path);
                            format!("{}  {:<10} {}", m.id, m.mime, name)
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })?;
            }
            MediaCmd::Delete { id } => {
                posta.delete_media(&id).await?;
                out.print(&serde_json::json!({ "deleted": id }), || {
                    format!("Deleted {id}")
                })?;
            }
        },
        Cmd::Bucket(b) => match b {
            BucketCmd::Show => {
                let cfg = posta.media_bucket().await?;
                let v = cfg.as_ref().map(bucket_view);
                out.print(&serde_json::json!({ "bucket": v }), || match &cfg {
                    Some(c) => bucket_lines(c),
                    None => "No storage bucket is set up.".into(),
                })?;
            }
            BucketCmd::Set(a) => {
                let secret = if a.secret_from_stdin {
                    let line = tokio::task::spawn_blocking(|| {
                        let mut s = String::new();
                        std::io::stdin().read_line(&mut s).map(|_| s)
                    })
                    .await??;
                    line.trim().to_string()
                } else {
                    std::env::var("POSTA_BUCKET_SECRET_ACCESS_KEY").unwrap_or_default()
                };
                let saved = posta
                    .set_media_bucket(posta_core::BucketConfig {
                        endpoint: a.endpoint,
                        region: a.region,
                        bucket: a.bucket,
                        access_key_id: a.access_key_id,
                        secret_access_key: secret,
                        public_base_url: a.public_base_url,
                        virtual_host_style: a.virtual_host_style,
                    })
                    .await?;
                out.print(
                    &serde_json::json!({ "bucket": bucket_view(&saved) }),
                    || {
                        format!(
                            "Saved. Run `posta bucket test` to check it.\n{}",
                            bucket_lines(&saved)
                        )
                    },
                )?;
            }
            BucketCmd::Test => {
                // Only the host: the link itself is signed and works as a
                // credential until it expires.
                let host = posta.test_media_bucket(None).await?;
                out.print(&serde_json::json!({ "ok": true, "host": host }), || {
                    format!("The bucket works. Posta uploaded a test file, fetched it through a link from {host}, and deleted it.")
                })?;
            }
            BucketCmd::Clear => {
                posta.clear_media_bucket().await?;
                out.print(&serde_json::json!({ "cleared": true }), || {
                    "Forgot the storage bucket settings. The files already in the bucket are not deleted.".into()
                })?;
            }
        },
        Cmd::Analytics(a) => match a {
            AnalyticsCmd::Channel { id, days, refresh } => {
                let a = posta.channel_analytics(&id, days, refresh).await?;
                out.print(&a, || {
                    analytics_lines(
                        &format!("{} to {}", a.from, a.to),
                        a.reason.as_deref(),
                        &a.metrics,
                    )
                })?;
            }
            AnalyticsCmd::Post { id, refresh } => {
                let a = posta.post_analytics(&id, refresh).await?;
                out.print(&a, || {
                    analytics_lines("Post", a.reason.as_deref(), &a.metrics)
                })?;
            }
        },
        Cmd::Series(c) => match c {
            SeriesCmd::List => {
                let all = posta.list_series().await?;
                out.print(&all, || {
                    if all.is_empty() {
                        "No recurring posts.".into()
                    } else {
                        all.iter().map(series_line).collect::<Vec<_>>().join("\n")
                    }
                })?;
            }
            SeriesCmd::Update {
                id,
                text,
                repeat,
                tags,
            } => {
                let post = match text {
                    Some(t) => {
                        let mut p = posta.get_series(&id).await?.post;
                        p.content = t;
                        p.publish_at = None;
                        Some(p)
                    }
                    None => None,
                };
                let r = posta
                    .update_series(
                        &id,
                        SeriesPatch {
                            post,
                            repeat,
                            tags: (!tags.is_empty()).then_some(tags),
                        },
                    )
                    .await?;
                out.print(&r, || {
                    format!(
                        "{}\nReplaced {} upcoming post(s); kept {} edited on its own; {} already on the platform (change it there).",
                        series_line(&r.series),
                        r.replaced,
                        r.kept_edited.len(),
                        r.on_platform.len()
                    )
                })?;
            }
            SeriesCmd::Stop { id } => {
                let r = posta.stop_series(&id).await?;
                out.print(&r, || {
                    format!(
                        "Stopped. Deleted {} unsent post(s); {} already on the platform (delete it there).",
                        r.replaced,
                        r.on_platform.len()
                    )
                })?;
            }
        },
        Cmd::Tags(c) => match c {
            TagsCmd::List => {
                let tags = posta.list_tags().await?;
                out.print(&tags, || {
                    tags.iter()
                        .map(|t| format!("{}  {:<20} {} post(s)", t.id, t.name, t.posts))
                        .collect::<Vec<_>>()
                        .join("\n")
                })?;
            }
            TagsCmd::Delete { id } => {
                posta.delete_tag(&id).await?;
                deleted(&out, &id)?;
            }
        },
        Cmd::Templates(c) => match c {
            TemplatesCmd::List => {
                let all = posta.list_templates().await?;
                out.print(&all, || {
                    all.iter()
                        .map(|t| {
                            format!(
                                "{}  {:<20} {}",
                                t.id,
                                t.name,
                                t.content.lines().next().unwrap_or("")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })?;
            }
            TemplatesCmd::Add { name, text } => {
                let t = posta
                    .save_template(TemplateInput {
                        id: None,
                        name,
                        content: text,
                    })
                    .await?;
                out.print(&t, || format!("{}  {}", t.id, t.name))?;
            }
            TemplatesCmd::Delete { id } => {
                posta.delete_template(&id).await?;
                deleted(&out, &id)?;
            }
        },
        Cmd::Signatures(c) => match c {
            SignaturesCmd::List => {
                let all = posta.list_signatures().await?;
                out.print(&all, || {
                    all.iter()
                        .map(|s| {
                            format!(
                                "{}  {:<20} {}{}  {}",
                                s.id,
                                s.name,
                                s.channel_id.as_deref().unwrap_or("every channel"),
                                if s.auto_add { " [auto]" } else { "" },
                                s.content.lines().next().unwrap_or("")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })?;
            }
            SignaturesCmd::Add {
                name,
                text,
                channel,
                auto_add,
            } => {
                let s = posta
                    .save_signature(SignatureInput {
                        id: None,
                        name,
                        content: text,
                        channel_id: channel,
                        auto_add,
                    })
                    .await?;
                out.print(&s, || format!("{}  {}", s.id, s.name))?;
            }
            SignaturesCmd::Delete { id } => {
                posta.delete_signature(&id).await?;
                deleted(&out, &id)?;
            }
        },
        Cmd::Sets(c) => match c {
            SetsCmd::List => {
                let all = posta.list_sets().await?;
                out.print(&all, || {
                    all.iter()
                        .map(|s| {
                            format!(
                                "{}  {:<20} {} channel(s)",
                                s.id,
                                s.name,
                                s.post.channel_ids.len()
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })?;
            }
            SetsCmd::Delete { id } => {
                posta.delete_set(&id).await?;
                deleted(&out, &id)?;
            }
        },
        Cmd::Status => {
            let s = posta.scheduler_status().await?;
            out.print(&s, || {
                format!(
                    "Scheduler: {}\nNext post: {}\nLate posts: {}",
                    if s.running { "running" } else { "not running" },
                    fmt_time(s.next_post_at),
                    s.late_count
                )
            })?;
        }
        Cmd::Groups(cmd) => org::run_groups(&posta, &out, cmd).await?,
        Cmd::Ai(cmd) => ai::run(&posta, &out, cmd).await?,
        Cmd::Settings(cmd) => settings::run(&posta, &out, cmd).await?,
        Cmd::Relay(cmd) => relay::run(&posta, &out, cmd).await?,
        Cmd::Feeds(cmd) => automation::run_feeds(&posta, &out, cmd).await?,
        Cmd::Webhooks(cmd) => automation::run_webhooks(&posta, &out, cmd).await?,
        Cmd::Workspaces(_) | Cmd::Command(_) => unreachable!("handled above"),
        Cmd::Plugs(cmd) => plugs::run(&posta, &out, cmd).await?,
        Cmd::Replies(cmd) => replies::run(&posta, &out, cmd).await?,
        Cmd::Daemon => {
            // One scheduler per workspace: refuse when the app or another
            // daemon already sends this workspace's posts.
            let Some(lock) = posta.scheduler_lock()? else {
                bail!(posta_core::workspace::SCHEDULER_BUSY);
            };
            if !out.json {
                note!(
                    "Posta scheduler running on {}. Ctrl-C to stop.",
                    dir.display()
                );
            }
            // Stops if scheduler.lock is deleted under it.
            posta
                .run_scheduler_locked(
                    lock,
                    shutdown_signal(),
                    posta_core::workspace::LOCK_CHECK_EVERY,
                )
                .await?;
        }
    }
    // Webhook deliveries started by this command (a post resolved, a daemon
    // run) get up to 20 seconds to finish before the process exits.
    let _ = tokio::time::timeout(std::time::Duration::from_secs(20), posta.flush_webhooks()).await;
    Ok(())
}

/// Says when the upload of a scheduled post starts, if nothing runs that
/// would start it.
async fn note_upload(posta: &Posta, posts: &[posta_core::Post]) -> Result<()> {
    if posta.scheduler_status().await?.running {
        return Ok(());
    }
    for p in posts {
        if posta.uploads_ahead(p).await? {
            note!("The upload starts when Posta or `posta daemon` runs.");
            break;
        }
    }
    Ok(())
}

/// How long `post create --now` waits for a running scheduler to send.
const SEND_NOW_WAIT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// `post create --now`: sends the new posts under the scheduler lock, so
/// they are never sent by two processes. When the app or `posta daemon`
/// holds the lock, the posts (due now) are left to it and this waits for
/// their result; if that scheduler stops meanwhile, this one takes over.
async fn send_now(posta: &Posta, out: &Out, posts: &mut [posta_core::Post]) -> Result<()> {
    async fn refresh(posta: &Posta, posts: &mut [posta_core::Post]) -> Result<()> {
        for p in posts.iter_mut() {
            *p = posta.get_post(&p.id).await?;
        }
        Ok(())
    }
    fn sent(posts: &[posta_core::Post]) -> u64 {
        posts.iter().filter_map(|p| p.upload).map(|u| u.sent).sum()
    }
    let mut deadline = std::time::Instant::now() + SEND_NOW_WAIT;
    let mut told = false;
    let mut lock = None;
    let mut uploaded = 0;
    let mut shown = None;
    loop {
        if lock.is_none() {
            lock = posta.scheduler_lock()?;
        }
        if lock.is_some() {
            // Again while a post is being uploaded or processed.
            posta.tick().await?;
        } else if !told && !out.json {
            note!(
                "The scheduler is running for this workspace (the Posta app or `posta daemon`); it sends the post. Waiting for the result..."
            );
            told = true;
        }
        refresh(posta, posts).await?;
        // An upload that goes on is waited for, however long it takes.
        let now = sent(posts);
        if now != uploaded {
            uploaded = now;
            deadline = std::time::Instant::now() + SEND_NOW_WAIT;
        }
        let total: u64 = posts.iter().filter_map(|p| p.upload).map(|u| u.total).sum();
        let percent = (now * 100).checked_div(total);
        if percent.is_some() && percent != shown && !out.json {
            shown = percent;
            note!("Uploading {}%", percent.unwrap_or_default());
        }
        let waiting = posts.iter().any(|p| match p.status {
            PostStatus::Publishing => true,
            // This program just had its turn: what is left waits for its time.
            PostStatus::Scheduled => lock.is_none(),
            _ => false,
        });
        if !waiting || std::time::Instant::now() >= deadline {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}

/// Browser sign-in, once started: print the address, wait for the redirect
/// (or a pasted address), pick accounts.
async fn connect(
    posta: &Posta,
    start: posta_core::ConnectStart,
    accounts: Vec<String>,
    paste: bool,
    no_browser: bool,
) -> Result<Vec<posta_core::Channel>> {
    note!(
        "Open this address in your browser to sign in:\n{}",
        start.auth_url
    );
    if !no_browser {
        open_browser(&start.auth_url);
    }
    let outcome = if paste {
        note!("Then paste the address the browser ends on and press Enter:");
        let line = tokio::task::spawn_blocking(|| {
            let mut s = String::new();
            std::io::stdin().read_line(&mut s).map(|_| s)
        })
        .await??;
        posta
            .finish_connect_with_url(&start.session_id, line.trim())
            .await?
    } else {
        note!("Waiting for the browser (Ctrl-C to cancel)...");
        tokio::select! {
            r = posta.finish_connect(&start.session_id) => r?,
            _ = tokio::signal::ctrl_c() => {
                posta.cancel_connect(&start.session_id).await?;
                return Err(posta_core::Error::Connect(
                    posta_core::messages::Msg::SignInCancelled.to_string(),
                )
                .into());
            }
        }
    };
    // Choices whose permissions were not granted: connected without them.
    let declined = match &outcome {
        ConnectOutcome::Connected { declined, .. }
        | ConnectOutcome::ChooseAccount { declined, .. } => declined.clone(),
    };
    for d in &declined {
        note!("{}", d.message);
    }
    match outcome {
        ConnectOutcome::Connected { channel, .. } => Ok(vec![channel]),
        ConnectOutcome::ChooseAccount {
            session_id,
            accounts: offered,
            ..
        } => {
            let chosen = if !accounts.is_empty() {
                accounts
            } else if offered.len() == 1 {
                vec![offered[0].id.clone()]
            } else {
                let list = offered
                    .iter()
                    .map(|a| format!("  {}  {}", a.id, a.name))
                    .collect::<Vec<_>>()
                    .join("\n");
                posta.cancel_connect(&session_id).await?;
                bail!("this sign-in has several accounts; run again with --account <id>:\n{list}");
            };
            Ok(posta.choose_accounts(&session_id, chosen).await?)
        }
    }
}

/// Before a sign-in with `--option`: what each chosen option needs in the
/// developer app, in the same steps the app shows (`ScopeOption.steps`).
async fn print_option_steps(posta: &Posta, provider: &str, options: &[String]) {
    let Some(oauth) = posta
        .providers()
        .await
        .into_iter()
        .find(|p| p.id == provider)
        .and_then(|p| p.oauth)
    else {
        return;
    };
    for key in options {
        let Some(o) = oauth.optional_scopes.iter().find(|o| &o.key == key) else {
            continue;
        };
        let app = if o.app.is_empty() {
            "developer app"
        } else {
            o.app.as_str()
        };
        note!(
            "--option {key} ({}) needs {} in your {app}. Do this first:",
            o.label,
            o.scopes.join(" and ")
        );
        for (i, step) in o.steps.iter().enumerate() {
            note!("  {}. {step}", i + 1);
        }
        if !o.guide_anchor.is_empty() {
            note!("  Guide: docs/guides/{}", o.guide_anchor);
        }
    }
}

fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).status();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .status();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let r = std::process::Command::new("xdg-open").arg(url).status();
    if r.map(|s| !s.success()).unwrap_or(true) {
        note!("(Could not open a browser; open the address yourself.)");
    }
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
