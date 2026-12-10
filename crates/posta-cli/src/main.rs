//! `posta`: command-line front for posta-core. Every command goes through
//! the `Posta` facade; this file only parses arguments and prints results.

use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use clap::{Args, Parser, Subcommand};
use posta_core::{
    AnalyticsMetric, ConnectOutcome, Fields, LateAction, NewPost, PostMode, PostStatus, Posta,
    default_data_dir,
};
use serde::Serialize;

#[derive(Parser)]
#[command(name = "posta", version, about = "Local-first social media scheduler")]
struct Cli {
    /// Print machine-readable JSON.
    #[arg(long, global = true)]
    json: bool,
    /// Data folder (default: platform app-data dir, or POSTA_DATA_DIR).
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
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
    /// Scheduler status: running, next post, late posts.
    Status,
    /// Run the scheduler in the foreground until Ctrl-C.
    Daemon,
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
    /// `posta channels connect <provider> --field client_id=...`. Prints the
    /// sign-in address on stderr and waits for the browser to come back.
    Connect {
        provider: String,
        /// App credentials, key=value, repeatable (asked once per platform;
        /// saved for the next account).
        #[arg(long = "field", short = 'f', value_parser = parse_kv)]
        fields: Vec<(String, String)>,
        /// Account to connect when the sign-in offers several, repeatable.
        #[arg(long = "account")]
        accounts: Vec<String>,
        /// Sign-in choice that asks for more permissions, repeatable. For
        /// Facebook and Instagram, `comments` lets thread replies be posted
        /// as comments (add those permissions to your app first).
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
}

#[derive(Subcommand)]
enum PostCmd {
    Create(CreateArgs),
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
    },
    Delete {
        id: String,
    },
    /// Posts more than the catch-up window late, waiting for a decision.
    Late,
    /// Decide on a late post: send it now or turn it back into a draft.
    Resolve {
        id: String,
        #[arg(value_parser = ["send", "skip"])]
        action: String,
    },
}

#[derive(Args)]
#[command(group = clap::ArgGroup::new("when").args(["at", "now", "draft"]))]
struct CreateArgs {
    /// Channel id, repeatable.
    #[arg(long = "channel", required = true)]
    channels: Vec<String>,
    #[arg(long)]
    text: String,
    /// File to attach (imported into the media library), repeatable.
    #[arg(long)]
    media: Vec<PathBuf>,
    /// Publish time, RFC 3339 (for example 2026-12-24T09:00:00+01:00).
    #[arg(long, value_parser = parse_time)]
    at: Option<DateTime<Utc>>,
    /// Publish right away (sends it before returning).
    #[arg(long)]
    now: bool,
    /// Save as a draft (the default when no time is given).
    #[arg(long)]
    draft: bool,
}

#[derive(Subcommand)]
enum MediaCmd {
    Add { path: PathBuf },
    List,
    Delete { id: String },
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
            eprintln!("error: {e:#}");
        }
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    let dir = cli.data_dir.unwrap_or_else(default_data_dir);
    let posta = Posta::open(&dir).with_context(|| format!("opening {}", dir.display()))?;
    let out = Out { json: cli.json };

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
                fields,
                accounts,
                options,
                paste,
                no_browser,
            } => {
                let chans = connect(
                    &posta, &provider, fields, accounts, &options, paste, no_browser,
                )
                .await?;
                out.print(&chans, || {
                    chans
                        .iter()
                        .map(|c| format!("Connected {} as {} ({})", c.provider, c.name, c.id))
                        .collect::<Vec<_>>()
                        .join("\n")
                })?;
            }
            ChannelsCmd::Remove { id } => {
                posta.remove_channel(&id).await?;
                out.print(&serde_json::json!({ "removed": id }), || {
                    format!("Removed {id}")
                })?;
            }
        },
        Cmd::Post(p) => match p {
            PostCmd::Create(a) => {
                let mut media = Vec::new();
                for path in &a.media {
                    media.push(posta.import_media(path).await?.id);
                }
                let mode = if a.now {
                    PostMode::Now
                } else if a.at.is_some() && !a.draft {
                    PostMode::Schedule
                } else {
                    PostMode::Draft
                };
                let mut posts = posta
                    .create_post(NewPost {
                        channel_ids: a.channels,
                        content: a.text,
                        media,
                        publish_at: a.at,
                        mode,
                        ..Default::default()
                    })
                    .await?;
                if a.now {
                    posta.tick().await?;
                    for p in posts.iter_mut() {
                        *p = posta.get_post(&p.id).await?;
                    }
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
            PostCmd::List { from, to, status } => {
                let posts = posta.list_posts(from, to, status).await?;
                out.print(&posts, || {
                    if posts.is_empty() {
                        "No posts.".into()
                    } else {
                        posts.iter().map(post_line).collect::<Vec<_>>().join("\n")
                    }
                })?;
            }
            PostCmd::Delete { id } => {
                posta.delete_post(&id).await?;
                out.print(&serde_json::json!({ "deleted": id }), || {
                    format!("Deleted {id}")
                })?;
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
        },
        Cmd::Media(m) => match m {
            MediaCmd::Add { path } => {
                let m = posta.import_media(&path).await?;
                out.print(&m, || format!("{}  {}  {} bytes", m.id, m.mime, m.size))?;
            }
            MediaCmd::List => {
                let ms = posta.list_media().await?;
                out.print(&ms, || {
                    ms.iter()
                        .map(|m| format!("{}  {:<10} {}", m.id, m.mime, m.path))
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
        Cmd::Daemon => {
            if !out.json {
                eprintln!(
                    "Posta scheduler running on {}. Ctrl-C to stop.",
                    dir.display()
                );
            }
            posta.run_scheduler(shutdown_signal()).await?;
        }
    }
    Ok(())
}

/// Browser sign-in: print the address, wait for the redirect (or a pasted
/// address), pick accounts.
async fn connect(
    posta: &Posta,
    provider: &str,
    fields: Vec<(String, String)>,
    accounts: Vec<String>,
    options: &[String],
    paste: bool,
    no_browser: bool,
) -> Result<Vec<posta_core::Channel>> {
    let mut map = Fields::new();
    for (k, v) in fields {
        map.insert(k, serde_json::Value::String(v));
    }
    let start = posta.begin_connect_with(provider, map, options).await?;
    eprintln!(
        "Open this address in your browser to sign in:\n{}",
        start.auth_url
    );
    if !no_browser {
        open_browser(&start.auth_url);
    }
    let outcome = if paste {
        eprintln!("Then paste the address the browser ends on and press Enter:");
        let line = tokio::task::spawn_blocking(|| {
            let mut s = String::new();
            std::io::stdin().read_line(&mut s).map(|_| s)
        })
        .await??;
        posta
            .finish_connect_with_url(&start.session_id, line.trim())
            .await?
    } else {
        eprintln!("Waiting for the browser (Ctrl-C to cancel)...");
        tokio::select! {
            r = posta.finish_connect(&start.session_id) => r?,
            _ = tokio::signal::ctrl_c() => {
                posta.cancel_connect(&start.session_id).await?;
                bail!("the sign-in was cancelled");
            }
        }
    };
    match outcome {
        ConnectOutcome::Connected { channel } => Ok(vec![channel]),
        ConnectOutcome::ChooseAccount {
            session_id,
            accounts: offered,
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
        eprintln!("(Could not open a browser; open the address yourself.)");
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
