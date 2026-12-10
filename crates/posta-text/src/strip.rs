//! Composer HTML to what each platform takes, as Postiz's
//! `libraries/helpers/src/utils/strip.html.validation.ts`.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::js::{ci, re, replace_ci, DOT, SPACE_CLASS};
use crate::links::{boundary, fancy, url_source};
use crate::striptags::striptags;

/// The output a platform's editor takes (Postiz's `editor` on each provider).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editor {
    /// Text with every tag and entity removed (`'none'`, the calendar preview).
    None,
    /// Plain text with paragraphs as new lines, `<strong>` and `<u>` turned
    /// into Unicode bold and underlined letters (`'normal'`: LinkedIn, Bluesky,
    /// Threads, Mastodon, ...).
    Normal,
    /// Markdown (`'markdown'`: Discord, Medium, dev.to, Hashnode, Whop).
    Markdown,
    /// HTML limited to the composer's tags (`'html'`: Telegram, WordPress,
    /// Listmonk, X articles).
    Html,
}

/// A platform's mention syntax: gets the mention's id and its text.
pub type MentionFn<'a> = &'a dyn Fn(&str, &str) -> String;

/// The options of `stripHtmlValidation`, named.
#[derive(Clone, Copy, Default)]
pub struct StripOptions<'a> {
    /// `replaceBold`: in [`Editor::Normal`], turn bold and underlined text into
    /// Unicode look-alikes and links into their URL.
    pub replace_bold: bool,
    /// `none`: in [`Editor::Normal`], drop every tag (wins over `replace_bold`).
    pub none: bool,
    /// `plain`: return the input untouched (Postiz sets it when the content has
    /// no tag at all).
    pub plain: bool,
    /// `convertMentionFunction`: how a mention is written for the platform.
    pub mention: Option<MentionFn<'a>>,
    /// `inlineImages`: in [`Editor::Html`], keep `<img>` with an http(s) source.
    pub inline_images: bool,
}

const BOLD: &str = "𝗮𝗯𝗰𝗱𝗲𝗳𝗴𝗵𝗶𝗷𝗸𝗹𝗺𝗻𝗼𝗽𝗾𝗿𝘀𝘁𝘂𝘃𝘄𝘅𝘆𝘇𝗔𝗕𝗖𝗗𝗘𝗙𝗚𝗛𝗜𝗝𝗞𝗟𝗠𝗡𝗢𝗣𝗤𝗥𝗦𝗧𝗨𝗩𝗪𝗫𝗬𝗭𝟭𝟮𝟯𝟰𝟱𝟲𝟳𝟴𝟵𝟬";
const PLAIN: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ1234567890";

fn bold_char(c: char, out: &mut String) {
    match PLAIN.find(c) {
        Some(i) => out.push(BOLD.chars().nth(i).unwrap_or(c)),
        None => out.push(c),
    }
}

fn underline_char(c: char, out: &mut String) {
    out.push(c);
    if c.is_ascii_alphanumeric() {
        out.push('\u{332}');
    }
}

/// parse5 leaves `<` and `>` as they are inside attribute values, where the
/// patterns below would read them as tags (`escapeAttributes`, line 135).
fn escape_attributes(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut in_quote = false;
    for c in html.chars() {
        if in_quote {
            in_quote = c != '"';
            match c {
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                _ => out.push(c),
            }
            continue;
        }
        if in_tag {
            in_quote = c == '"';
            in_tag = c != '>';
        } else {
            in_tag = c == '<';
        }
        out.push(c);
    }
    out
}

/// Replaces every match of `pattern` with what `f` returns (JS `replace(/../g, fn)`).
fn replace_with(value: &str, pattern: &Regex, f: impl Fn(&Captures) -> String) -> String {
    pattern.replace_all(value, |c: &Captures| f(c)).into_owned()
}

fn group<'a>(c: &'a Captures, i: usize) -> &'a str {
    c.get(i).map_or("", |m| m.as_str())
}

/// The trailing entity decoding shared by `none` and `html`.
fn decode_entities(value: &str) -> String {
    let mut s = replace_ci(value, "&gt;", ">");
    s = replace_ci(&s, "&lt;", "<");
    s = replace_ci(&s, "&amp;", "&");
    s = replace_ci(&s, "&nbsp;", " ");
    s = replace_ci(&s, "&quot;", "\"");
    replace_ci(&s, "&#39;", "'")
}

fn decode_lt_gt(value: &str) -> String {
    replace_ci(&replace_ci(value, "&gt;", ">"), "&lt;", "<")
}

static LI_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| re(&format!("{}[^>]*>(?s:.*?){}", ci("<li"), ci("</li>"))));
static BR: LazyLock<Regex> = LazyLock::new(|| re(&format!("{}[^>]*>", ci("<br"))));
static LI_INNER: LazyLock<Regex> =
    LazyLock::new(|| re(&format!("<li{DOT}*?>((?s:.*?))</li{DOT}*?>")));
static ANCHOR: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        "<a{DOT}*?href=\"((?s:.*?))\"{DOT}*?>((?s:.*?))</a>"
    ))
});
static HAS_P: LazyLock<Regex> = LazyLock::new(|| re(&format!("{}[{SPACE_CLASS}>]", ci("<p"))));
static MENTION: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        "{}{DOT}*?{}((?s:.*?))\"(?s:.*?)>((?s:.*?)){}",
        ci("<span"),
        ci("data-mention-id=\""),
        ci("</span>")
    ))
});

fn heading(value: &str, level: u8) -> String {
    let pattern = re(&format!("(?s)<h{level}[^>]*>(.*?)</h{level}>"));
    let hashes = "#".repeat(level as usize);
    replace_with(value, &pattern, |c| {
        format!("<h{level}>{hashes} {}</h{level}>\n", group(c, 1))
    })
}

/// Converts composer HTML for a platform (`stripHtmlValidation`, line 155).
///
/// The input is first normalised by an HTML5 parser, as Postiz does with
/// parse5. Behaviour, quirks included, follows the original; see the crate
/// docs for the ones worth knowing.
pub fn strip_html_validation(editor: Editor, val: &str, opts: StripOptions<'_>) -> String {
    if opts.plain {
        return val.to_string();
    }

    let serialized = escape_attributes(&crate::html::normalize_fragment(val));
    let value = if editor == Editor::Html {
        serialized
    } else {
        let flattened = replace_with(&serialized, &LI_BLOCK, |c| {
            BR.replace_all(group(c, 0), " ").into_owned()
        });
        BR.replace_all(&flattened, "\n").into_owned()
    };

    match editor {
        Editor::None => return decode_entities(&striptags(&value, &[])),
        Editor::Html => {
            let images = if opts.inline_images {
                convert_images(&value)
            } else {
                value
            };
            let mut allowed = vec!["ul", "li", "h1", "h2", "h3", "p", "strong", "u", "a", "br"];
            if opts.inline_images {
                allowed.push("img");
            }
            return decode_entities(&striptags(
                &convert_mention(&images, opts.mention),
                &allowed,
            ));
        }
        Editor::Markdown => {
            let mut s = heading(&value, 1);
            s = replace_ci(&s, "&amp;", "&");
            s = replace_ci(&s, "&nbsp;", " ");
            s = replace_ci(&s, "&quot;", "\"");
            s = replace_ci(&s, "&#39;", "'");
            s = heading(&s, 2);
            s = heading(&s, 3);
            s = replace_with(&s, &re("(?s)<u>(.*?)</u>"), |c| {
                format!("<u>__{}__</u>", group(c, 1))
            });
            s = replace_with(&s, &re("(?s)<strong>(.*?)</strong>"), |c| {
                format!("<strong>**{}**</strong>", group(c, 1))
            });
            s = replace_with(&s, &LI_INNER, |c| {
                format!("<li>- {}</li>", group(c, 1).replace('\n', ""))
            });
            s = replace_with(&s, &re("(?s)<p[^>]*>(.*?)</p>"), |c| {
                format!("<p>{}</p>\n", group(c, 1))
            });
            s = replace_with(&s, &ANCHOR, |c| {
                let (href, text) = (group(c, 1), group(c, 2));
                format!("<a href=\"{href}\">[{text}]({href})</a>")
            });
            return decode_lt_gt(&striptags(&convert_mention(&s, opts.mention), &[]));
        }
        Editor::Normal => {}
    }

    if !HAS_P.is_match(&value) && !opts.none {
        return value;
    }

    let mut html = replace_ci(&value, "&amp;", "&");
    html = replace_ci(&html, "&nbsp;", " ");
    html = replace_ci(&html, "&quot;", "\"");
    html = replace_ci(&html, "&#39;", "'");
    html = re(&format!("^{}[^>]*>", ci("<p")))
        .replace(&html, "")
        .into_owned();
    html = re(&format!("{}[^>]*>", ci("<p")))
        .replace_all(&html, "\n")
        .into_owned();
    html = replace_ci(&html, "</p>", "");

    if opts.none {
        return decode_lt_gt(&striptags(&html, &[]));
    }

    if opts.replace_bold {
        let mut s = replace_with(&html, &ANCHOR, |c| {
            let href = group(c, 1);
            format!("<a href=\"{href}\">{href}</a>")
        });
        s = s.replacen("<ul>", "\n<ul>", 1);
        s = s.replacen("</ul>\n", "</ul>", 1);
        s = replace_with(&s, &LI_INNER, |c| {
            format!("<li><p>- {}\n</p></li>", group(c, 1).replace('\n', ""))
        });
        let processed = convert_mention(&convert_to_ascii(&s), opts.mention);
        let mut out = decode_lt_gt(&striptags(&processed, &[]));
        out = out.replace("&𝗹𝘁;", "<").replace("&𝗴𝘁;", ">");
        out = re(&format!("{}\u{332}{}\u{332};", ci("&g"), ci("t")))
            .replace_all(&out, ">")
            .into_owned();
        out = re(&format!("{}\u{332}{}\u{332};", ci("&l"), ci("t")))
            .replace_all(&out, "<")
            .into_owned();
        return out;
    }

    decode_lt_gt(&striptags(&html, &["ul", "li", "h1", "h2", "h3"]))
}

/// Keeps only an http(s) `src` and the `alt` of each `<img>`, and drops a
/// picture without one (`convertImages`, line 309). A value holding `&quot;`
/// is dropped, since it is decoded afterwards and would close the attribute.
pub fn convert_images(value: &str) -> String {
    static IMG: LazyLock<Regex> =
        LazyLock::new(|| re(&format!("{}(?:>|[^A-Za-z0-9_>][^>]*>)", ci("<img"))));
    static SRC: LazyLock<Regex> = LazyLock::new(|| {
        re(&format!(
            "[{SPACE_CLASS}]{}({}?{}[^\"]*)\"",
            ci("src=\""),
            ci("https"),
            "://"
        ))
    });
    static ALT: LazyLock<Regex> =
        LazyLock::new(|| re(&format!("[{SPACE_CLASS}]{}([^\"]*)\"", ci("alt=\""))));
    replace_with(value, &IMG, |c| {
        let tag = group(c, 0);
        let src = SRC.captures(tag).map(|m| group(&m, 1).to_string());
        let alt = ALT.captures(tag).map(|m| group(&m, 1).to_string());
        match src {
            Some(src) if !src.is_empty() && !src.contains("&quot;") => {
                let alt = match alt {
                    Some(a) if !a.is_empty() && !a.contains("&quot;") => format!(" alt=\"{a}\""),
                    _ => String::new(),
                };
                format!("<img src=\"{src}\"{alt}>")
            }
            _ => String::new(),
        }
    })
}

/// Rewrites each mention span with the platform's format (`convertMention`,
/// line 325). `format` gets the `data-mention-id` and the span's text.
pub fn convert_mention(value: &str, format: Option<MentionFn<'_>>) -> String {
    let Some(format) = format else {
        return value.to_string();
    };
    replace_with(value, &MENTION, |c| {
        format!("<span>{}</span>", format(group(c, 1), group(c, 2)))
    })
}

/// Tags, anchors, mentions and links keep their characters; everything else
/// is mapped (`convertText`, line 343).
fn convert_text(text: &str, map: fn(char, &mut String)) -> String {
    static SPLIT: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
        let b = boundary();
        fancy(&format!(
            "(?i)<a{b}[^>]*>[\\s\\S]*?</a>|<span{b}[^>]*data-mention-id[^>]*>[\\s\\S]*?</span>|<[^>]*>|{}",
            url_source()
        ))
    });
    let mut out = String::with_capacity(text.len() * 2);
    let mut last = 0;
    for m in SPLIT.find_iter(text).flatten() {
        for c in text[last..m.start()].chars() {
            map(c, &mut out);
        }
        out.push_str(m.as_str());
        last = m.end();
    }
    for c in text[last..].chars() {
        map(c, &mut out);
    }
    out
}

/// Turns `<strong>` text into Unicode sans-serif bold and `<u>` text into
/// letters with a combining low line, leaving tags, links and mentions alone
/// (`convertToAscii`, line 362).
pub fn convert_to_ascii(value: &str) -> String {
    static STRONG: LazyLock<Regex> =
        LazyLock::new(|| re(&format!("{}((?s:.+?)){}", ci("<strong>"), ci("</strong>"))));
    static U: LazyLock<Regex> =
        LazyLock::new(|| re(&format!("{}((?s:.+?)){}", ci("<u>"), ci("</u>"))));
    let bold = replace_with(value, &STRONG, |c| {
        format!("<strong>{}</strong>", convert_text(group(c, 1), bold_char))
    });
    replace_with(&bold, &U, |c| {
        format!("<u>{}</u>", convert_text(group(c, 1), underline_char))
    })
}
