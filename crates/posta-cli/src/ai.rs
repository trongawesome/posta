//! `posta ai`: AI writing with your own key (posta-core 0.10). The key is
//! read from stdin or `POSTA_AI_API_KEY`, never from a flag, and is never
//! printed. Text is sent to the AI service only by `test`, `write`,
//! `generate`, `split` and `image`.

use std::io::Read;

use anyhow::{Result, bail};
use clap::{Subcommand, ValueEnum};
use posta_core::{
    AiGenerate, AiImageRequest, AiProvider, AiRewrite, AiSettings, AiSettingsInput, AiSplit,
    ImageAiInput, Posta, RewriteAction,
};

use crate::Out;

#[derive(Clone, Copy, ValueEnum)]
pub enum ProviderArg {
    /// Anthropic (Claude).
    Anthropic,
    /// Any OpenAI-compatible service at an address you give.
    Openai,
    /// A model app on this computer (Ollama, LM Studio, Jan, llama.cpp):
    /// no key, nothing sent off the computer. `--base-url` defaults to
    /// Ollama's http://127.0.0.1:11434/v1; `posta ai detect` lists what runs.
    Local,
    /// Apple Intelligence, on a Mac that has it.
    Apple,
    /// Your own Claude Code, with its sign-in: the text goes to Anthropic
    /// through it and counts against your plan. `--model` optional.
    ClaudeCode,
    /// Your own Codex, with its sign-in (text goes to OpenAI through it).
    Codex,
    /// Your own Gemini CLI (text goes to Google through it).
    GeminiCli,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ActionArg {
    Improve,
    Shorten,
    Lengthen,
    Fix,
    Tone,
    Translate,
}

#[derive(Subcommand)]
pub enum AiCmd {
    /// Show the AI settings (never the key).
    Show,
    /// Save the AI settings. The key is read from stdin with
    /// `--key-from-stdin`, or from `POSTA_AI_API_KEY`; without either the
    /// saved key is kept.
    Set {
        #[arg(long, value_enum, default_value = "anthropic")]
        provider: ProviderArg,
        /// Model id. Anthropic default: claude-sonnet-5-5.
        #[arg(long)]
        model: Option<String>,
        /// Address of an OpenAI-compatible service, e.g.
        /// https://api.openai.com/v1 or http://localhost:11434/v1.
        #[arg(long)]
        base_url: Option<String>,
        #[arg(long)]
        key_from_stdin: bool,
    },
    /// Send a tiny request to check the saved settings.
    Test,
    /// Look for model apps on this computer (Ollama, LM Studio, Jan,
    /// llama.cpp) and Apple Intelligence. Asks 127.0.0.1 and ::1 on their
    /// usual ports only, and sends no text.
    Detect,
    /// Forget the AI settings and keys.
    Clear,
    /// Rewrite text: `posta ai write shorten "text"` (stdin when no text).
    Write {
        #[arg(value_enum)]
        action: ActionArg,
        text: Option<String>,
        /// friendly, professional or playful (for `tone`).
        #[arg(long)]
        tone: Option<String>,
        /// Language to translate into (for `translate`).
        #[arg(long)]
        language: Option<String>,
        /// Keep the result within this many characters.
        #[arg(long)]
        max: Option<usize>,
        /// Keep the result within these channels' limit (repeatable).
        #[arg(long = "channel")]
        channels: Vec<String>,
    },
    /// Write a draft post per platform: `posta ai generate "our spring sale" --channel <id>`.
    Generate {
        topic: String,
        #[arg(long)]
        tone: Option<String>,
        #[arg(long)]
        audience: Option<String>,
        #[arg(long = "channel")]
        channels: Vec<String>,
    },
    /// Split long text into a thread that fits the channels' limit (stdin when no text).
    Split {
        text: Option<String>,
        #[arg(long = "channel")]
        channels: Vec<String>,
        #[arg(long)]
        max: Option<usize>,
    },
    /// Save image settings (an OpenAI-compatible images endpoint). The key
    /// as for `set`; an empty key keeps the saved one.
    ImageSet {
        #[arg(long)]
        base_url: String,
        #[arg(long)]
        model: String,
        #[arg(long)]
        key_from_stdin: bool,
    },
    /// Make a picture and add it to the media library.
    Image {
        prompt: String,
        /// 1024x1024, 1024x1536 or 1536x1024.
        #[arg(long)]
        size: Option<String>,
    },
}

async fn read_stdin() -> Result<String> {
    Ok(tokio::task::spawn_blocking(|| {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s).map(|_| s)
    })
    .await??)
}

async fn key(from_stdin: bool) -> Result<Option<String>> {
    let k = if from_stdin {
        read_stdin().await?
    } else {
        std::env::var("POSTA_AI_API_KEY").unwrap_or_default()
    };
    let k = k.trim().to_string();
    Ok((!k.is_empty()).then_some(k))
}

async fn text_or_stdin(text: Option<String>) -> Result<String> {
    match text {
        Some(t) => Ok(t),
        None => read_stdin().await,
    }
}

fn settings_lines(s: &AiSettings) -> String {
    let mut lines = vec![match s.provider {
        AiProvider::Anthropic => "Provider: Anthropic (Claude)".to_string(),
        AiProvider::Openai => "Provider: OpenAI-compatible".to_string(),
        AiProvider::Local => {
            "Provider: a model on this computer (nothing is sent anywhere)".to_string()
        }
        AiProvider::Apple => {
            "Provider: Apple Intelligence on this Mac (nothing is sent anywhere)".to_string()
        }
        p => {
            let t = p.tool().expect("a tool");
            format!(
                "Provider: {} on this computer, with your own sign-in (text goes to {})",
                t.name(),
                t.vendor()
            )
        }
    }];
    lines.push(format!(
        "Model:    {}",
        if s.model.is_empty() { "-" } else { &s.model }
    ));
    if let Some(b) = &s.base_url {
        lines.push(format!("Address:  {b}"));
    }
    if !s.provider.on_this_computer() && s.provider.tool().is_none() {
        lines.push(format!(
            "Key:      {}",
            if s.has_key {
                "saved, not shown"
            } else {
                "none"
            }
        ));
    }
    if s.image.ready {
        lines.push(format!(
            "Images:   {} at {}",
            s.image.model.as_deref().unwrap_or("-"),
            s.image.base_url.as_deref().unwrap_or("-")
        ));
    }
    if !s.ready {
        lines.push("Not ready: run `posta ai set` with a key.".into());
    }
    lines.join("\n")
}

pub async fn run(posta: &Posta, out: &Out, cmd: AiCmd) -> Result<()> {
    match cmd {
        AiCmd::Show => {
            let s = posta.ai_settings().await?;
            out.print(&s, || settings_lines(&s))?;
        }
        AiCmd::Set {
            provider,
            model,
            base_url,
            key_from_stdin,
        } => {
            let s = posta
                .set_ai_settings(AiSettingsInput {
                    provider: match provider {
                        ProviderArg::Anthropic => AiProvider::Anthropic,
                        ProviderArg::Openai => AiProvider::Openai,
                        ProviderArg::Local => AiProvider::Local,
                        ProviderArg::Apple => AiProvider::Apple,
                        ProviderArg::ClaudeCode => AiProvider::ClaudeCode,
                        ProviderArg::Codex => AiProvider::Codex,
                        ProviderArg::GeminiCli => AiProvider::GeminiCli,
                    },
                    model,
                    base_url,
                    api_key: key(key_from_stdin).await?,
                })
                .await?;
            out.print(&s, || {
                format!(
                    "Saved. Run `posta ai test` to check it.\n{}",
                    settings_lines(&s)
                )
            })?;
        }
        AiCmd::Test => {
            let r = posta.test_ai(None).await?;
            out.print(&r, || r.message.clone())?;
        }
        AiCmd::Detect => {
            let (tools, found, apple) = tokio::join!(
                posta.detect_ai_tools(),
                posta.detect_local_ai(),
                posta.apple_ai_status()
            );
            let v = serde_json::json!({ "tools": tools, "local": found, "apple": apple });
            out.print(&v, || {
                let mut lines = Vec::new();
                for t in &tools.tools {
                    let mut l = format!(
                        "{} {} ({})",
                        t.name,
                        t.version.as_deref().unwrap_or(""),
                        t.place
                    );
                    l.push_str(match t.signed_in {
                        Some(true) => ": signed in",
                        Some(false) => ": not signed in",
                        None => ": sign-in unknown (run `posta ai test`)",
                    });
                    if let Some(p) = &t.plan {
                        l.push_str(&format!(", plan {p}"));
                    }
                    if let Some(u) = &t.usage {
                        l.push_str(&format!(", {:.0}% used", u.used_percent));
                    }
                    lines.push(l);
                }
                if !tools.missing.is_empty() {
                    lines.push(format!("Not installed: {}", tools.missing.join(", ")));
                }
                for s in &found.servers {
                    let models = if s.needs_key {
                        "asks for an API key".to_string()
                    } else if s.models.is_empty() {
                        "no models installed".to_string()
                    } else {
                        s.models
                            .iter()
                            .map(|m| m.id.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    lines.push(format!("{} at {}: {models}", s.name, s.base_url));
                }
                if found.servers.is_empty() {
                    lines.push("No model app is running on this computer (looked for Ollama, LM Studio, Jan and llama.cpp).".into());
                }
                match (&apple.available, &apple.message) {
                    (true, _) => lines.push("Apple Intelligence: available on this Mac.".into()),
                    (false, Some(m)) if apple.reason != Some(posta_core::ai_apple::AppleUnavailable::NotMac) => {
                        lines.push(format!("Apple Intelligence: {m}"))
                    }
                    _ => {}
                }
                lines.push("Use one: `posta ai set --provider claude-code|codex|gemini-cli [--model <name>]`, `posta ai set --provider local --model <name> [--base-url <address>]` or `posta ai set --provider apple`.".into());
                lines.join("\n")
            })?;
        }
        AiCmd::Clear => {
            posta.clear_ai_settings().await?;
            out.print(&serde_json::json!({ "cleared": true }), || {
                "Forgot the AI settings and keys.".into()
            })?;
        }
        AiCmd::Write {
            action,
            text,
            tone,
            language,
            max,
            channels,
        } => {
            let text = text_or_stdin(text).await?;
            let mut limit = max;
            let mut platforms = Vec::new();
            let infos = posta.providers().await;
            for id in &channels {
                let ch = posta.get_channel(id).await?;
                if let Some(p) = infos.iter().find(|p| p.id == ch.provider) {
                    if p.max_length > 0 {
                        limit = Some(limit.map_or(p.max_length, |l| l.min(p.max_length)));
                    }
                    if !platforms.contains(&p.name) {
                        platforms.push(p.name.clone());
                    }
                }
            }
            let answer = posta
                .ai_rewrite(AiRewrite {
                    text,
                    action: match action {
                        ActionArg::Improve => RewriteAction::Improve,
                        ActionArg::Shorten => RewriteAction::Shorten,
                        ActionArg::Lengthen => RewriteAction::Lengthen,
                        ActionArg::Fix => RewriteAction::Fix,
                        ActionArg::Tone => RewriteAction::Tone,
                        ActionArg::Translate => RewriteAction::Translate,
                    },
                    tone,
                    language,
                    max_length: limit,
                    platforms,
                    partial: false,
                })
                .await?;
            out.print(&serde_json::json!({ "text": answer }), || answer.clone())?;
        }
        AiCmd::Generate {
            topic,
            tone,
            audience,
            channels,
        } => {
            let drafts = posta
                .ai_generate(AiGenerate {
                    topic,
                    tone,
                    audience,
                    channel_ids: channels,
                })
                .await?;
            out.print(&drafts, || {
                drafts
                    .iter()
                    .map(|d| {
                        let limit = d
                            .max_length
                            .map(|m| format!(", {} of {m} characters", d.count))
                            .unwrap_or_default();
                        format!("# {}{limit}\n{}", d.platform, d.text)
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n")
            })?;
        }
        AiCmd::Split {
            text,
            channels,
            max,
        } => {
            let text = text_or_stdin(text).await?;
            if channels.is_empty() && max.is_none() {
                bail!("give --channel or --max so Posta knows the limit");
            }
            let t = posta
                .ai_split(AiSplit {
                    text,
                    channel_ids: channels,
                    max_length: max,
                })
                .await?;
            out.print(&t, || {
                let mut s = t
                    .posts
                    .iter()
                    .enumerate()
                    .map(|(i, p)| format!("# {}/{}\n{p}", i + 1, t.posts.len()))
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if t.adjusted {
                    s.push_str(
                        "\n\n(Posta adjusted the split so every post fits and no words changed.)",
                    );
                }
                s
            })?;
        }
        AiCmd::ImageSet {
            base_url,
            model,
            key_from_stdin,
        } => {
            let s = posta
                .set_image_ai_settings(ImageAiInput {
                    base_url,
                    model,
                    api_key: key(key_from_stdin).await?,
                })
                .await?;
            out.print(&s, || settings_lines(&s))?;
        }
        AiCmd::Image { prompt, size } => {
            let m = posta.ai_image(AiImageRequest { prompt, size }).await?;
            out.print(&m, || {
                format!("Added to the media library: {}  {}", m.id, m.path)
            })?;
        }
    }
    Ok(())
}
