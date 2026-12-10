//! RSS 2.0, RSS 1.0 (RDF) and Atom feeds, read into [`ParsedFeed`].
//!
//! `quick-xml` reads the document without a DTD: entities other than the
//! five XML ones, character references and a few common HTML names are kept
//! as written, and nothing is ever fetched (no external entities). Element
//! names are compared without their prefix, so `content:encoded` and
//! `atom:link` are found whatever prefix a feed uses.

use chrono::{DateTime, Utc};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

/// Deeper nesting than this is not a feed.
const MAX_DEPTH: usize = 64;
/// Items read from one document; the rest are ignored.
pub const MAX_ITEMS: usize = 500;
/// Longest summary kept, in characters.
pub const MAX_SUMMARY: usize = 500;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedFeed {
    pub title: String,
    pub items: Vec<FeedItem>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FeedItem {
    /// `guid` (RSS) or `id` (Atom); empty when the feed gives none.
    pub id: String,
    pub title: String,
    pub link: String,
    /// Plain text: tags dropped, entities decoded, spaces collapsed, cut to
    /// [`MAX_SUMMARY`] characters.
    pub summary: String,
    pub published: Option<DateTime<Utc>>,
}

impl FeedItem {
    /// What Posta remembers the item by: its id, else its link, else its
    /// title and date.
    pub fn key(&self) -> String {
        if !self.id.trim().is_empty() {
            return format!("id:{}", self.id.trim());
        }
        if !self.link.trim().is_empty() {
            return format!("link:{}", self.link.trim());
        }
        let date = self.published.map(|d| d.to_rfc3339()).unwrap_or_default();
        format!("title:{}|{date}", self.title.trim())
    }
}

/// A small element tree: enough of the document to read a feed.
#[derive(Debug, Default)]
struct Node {
    name: String,
    attrs: Vec<(String, String)>,
    text: String,
    children: Vec<Node>,
}

impl Node {
    fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }
    fn child_text(&self, names: &[&str]) -> String {
        names
            .iter()
            .filter_map(|n| self.child(n))
            .map(|c| c.text.trim().to_string())
            .find(|t| !t.is_empty())
            .unwrap_or_default()
    }
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

fn local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase()
}

fn element(e: &BytesStart) -> Node {
    Node {
        name: local(e.name().into_inner()),
        attrs: e
            .attributes()
            .flatten()
            .map(|a| {
                let v = a
                    .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                    .map(|v| v.into_owned())
                    .unwrap_or_else(|_| a.value.to_string());
                (local(a.key.into_inner()), v)
            })
            .collect(),
        ..Default::default()
    }
}

fn entity(name: &str) -> Option<&'static str> {
    Some(match name {
        "lt" => "<",
        "gt" => ">",
        "amp" => "&",
        "apos" => "'",
        "quot" => "\"",
        "nbsp" => "\u{a0}",
        "hellip" => "…",
        "mdash" => "—",
        "ndash" => "–",
        "rsquo" => "’",
        "lsquo" => "‘",
        "rdquo" => "”",
        "ldquo" => "“",
        "copy" => "©",
        _ => return None,
    })
}

fn parse_tree(text: &str) -> Result<Node, String> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().check_end_names = false;
    let mut stack: Vec<Node> = vec![Node::default()];
    loop {
        let ev = reader
            .read_event()
            .map_err(|e| format!("the feed is not valid XML ({e})"))?;
        match ev {
            Event::Start(e) => {
                if stack.len() > MAX_DEPTH {
                    return Err("the feed nests too deeply".into());
                }
                stack.push(element(&e));
            }
            Event::Empty(e) => {
                let n = element(&e);
                if let Some(top) = stack.last_mut() {
                    top.children.push(n);
                }
            }
            Event::End(_) => {
                if stack.len() > 1 {
                    let n = stack.pop().expect("len > 1");
                    if let Some(top) = stack.last_mut() {
                        top.children.push(n);
                    }
                }
            }
            Event::Text(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.xml10_content());
                }
            }
            Event::CData(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.into_inner());
                }
            }
            Event::GeneralRef(r) => {
                if let Some(top) = stack.last_mut() {
                    match r.resolve_char_ref() {
                        Ok(Some(c)) => top.text.push(c),
                        _ => {
                            let name = r.into_inner();
                            match entity(&name) {
                                Some(s) => top.text.push_str(s),
                                None => {
                                    top.text.push('&');
                                    top.text.push_str(&name);
                                    top.text.push(';');
                                }
                            }
                        }
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    // Close anything left open (a cut-off document).
    while stack.len() > 1 {
        let n = stack.pop().expect("len > 1");
        if let Some(top) = stack.last_mut() {
            top.children.push(n);
        }
    }
    Ok(stack.pop().unwrap_or_default())
}

/// Reads an RSS or Atom document.
pub fn parse(bytes: &[u8]) -> Result<ParsedFeed, String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    let doc = parse_tree(text)?;
    let root = doc
        .children
        .iter()
        .find(|c| matches!(c.name.as_str(), "rss" | "rdf" | "feed"))
        .ok_or_else(|| "this address is not an RSS or Atom feed".to_string())?;
    let mut out = ParsedFeed::default();
    if root.name == "feed" {
        out.title = line(&root.child_text(&["title"]), 200);
        for e in root.children.iter().filter(|c| c.name == "entry") {
            out.items.push(atom_entry(e));
            if out.items.len() >= MAX_ITEMS {
                break;
            }
        }
    } else {
        let channel = root.child("channel");
        out.title = line(
            &channel
                .map(|c| c.child_text(&["title"]))
                .unwrap_or_default(),
            200,
        );
        // RSS 2.0 keeps items in <channel>; RSS 1.0 next to it.
        let items = channel
            .into_iter()
            .flat_map(|c| c.children.iter())
            .chain(root.children.iter())
            .filter(|c| c.name == "item");
        for i in items {
            out.items.push(rss_item(i));
            if out.items.len() >= MAX_ITEMS {
                break;
            }
        }
    }
    Ok(out)
}

fn rss_item(i: &Node) -> FeedItem {
    let mut link = i.child_text(&["link"]);
    if link.is_empty() {
        // <atom:link href="..."/> inside an RSS item.
        link = i
            .children
            .iter()
            .filter(|c| c.name == "link")
            .find_map(|c| c.attr("href").map(str::to_string))
            .unwrap_or_default();
    }
    let id = i
        .child_text(&["guid"])
        .or_else_empty(|| i.attr("about").unwrap_or_default().to_string());
    FeedItem {
        id,
        title: line(&i.child_text(&["title"]), 300),
        link: link.trim().to_string(),
        summary: plain(
            &i.child_text(&["description", "encoded", "summary"]),
            MAX_SUMMARY,
        ),
        published: date(&i.child_text(&["pubdate", "date", "published", "updated"])),
    }
}

fn atom_entry(e: &Node) -> FeedItem {
    let links: Vec<&Node> = e.children.iter().filter(|c| c.name == "link").collect();
    let link = links
        .iter()
        .find(|l| l.attr("rel").is_none_or(|r| r == "alternate"))
        .or(links.first())
        .and_then(|l| l.attr("href"))
        .unwrap_or_default()
        .trim()
        .to_string();
    FeedItem {
        id: e.child_text(&["id"]),
        title: line(&e.child_text(&["title"]), 300),
        link,
        summary: plain(&e.child_text(&["summary", "content"]), MAX_SUMMARY),
        published: date(&e.child_text(&["published", "updated"])),
    }
}

trait OrElseEmpty {
    fn or_else_empty(self, f: impl FnOnce() -> String) -> String;
}
impl OrElseEmpty for String {
    fn or_else_empty(self, f: impl FnOnce() -> String) -> String {
        if self.is_empty() { f() } else { self }
    }
}

fn date(s: &str) -> Option<DateTime<Utc>> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(s)
        .or_else(|_| DateTime::parse_from_rfc2822(s))
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

/// HTML to one line of plain text, at most `max` characters.
pub fn plain(s: &str, max: usize) -> String {
    line(&posta_text::striptags(s, &[]), max)
}

/// Text (titles are not HTML) to one line, at most `max` characters.
pub fn line(s: &str, max: usize) -> String {
    let decoded = decode_entities(s);
    let one_line = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate(&one_line, max)
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    // End on a word where one is near.
    let cut = match cut.rfind(' ') {
        Some(i) if i > max / 2 => cut[..i].to_string(),
        _ => cut,
    };
    format!("{}…", cut.trim_end())
}

/// Longest entity name looked at, `;` excluded (`#x10FFFF` is 8).
const MAX_ENTITY: usize = 10;

/// Decodes the entities left in HTML text (descriptions are often HTML
/// escaped once more inside the XML). Linear: the `;` ending an entity is
/// looked for in the next [`MAX_ENTITY`] + 1 bytes only.
fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let window = &after.as_bytes()[..after.len().min(MAX_ENTITY + 1)];
        // `;` is ASCII, so its position is a character boundary.
        let end = window.iter().position(|b| *b == b';');
        let decoded = end.and_then(|e| {
            let name = &after[..e];
            let c = if let Some(num) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                u32::from_str_radix(num, 16).ok().and_then(char::from_u32)
            } else if let Some(num) = name.strip_prefix('#') {
                num.parse().ok().and_then(char::from_u32)
            } else {
                None
            };
            c.map(String::from)
                .or_else(|| entity(name).map(String::from))
                .map(|d| (d, e))
        });
        match decoded {
            Some((d, e)) => {
                out.push_str(&d);
                rest = &after[e + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace('\u{a0}', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const RSS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/" xmlns:atom="http://www.w3.org/2005/Atom">
<channel>
  <title>My &amp; Blog</title>
  <item>
    <title>First &lt;post&gt;</title>
    <link>https://blog.example/first</link>
    <guid isPermaLink="false">post-1</guid>
    <description><![CDATA[<p>Hello <b>world</b> &amp; friends</p>]]></description>
    <pubDate>Tue, 08 Dec 2026 10:00:00 +0000</pubDate>
  </item>
  <item>
    <title>No guid</title>
    <atom:link href="https://blog.example/second"/>
    <content:encoded>&lt;p&gt;Encoded&amp;nbsp;body&lt;/p&gt;</content:encoded>
  </item>
</channel>
</rss>"#;

    const ATOM: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title type="text">Atom site</title>
  <entry>
    <title>Entry one</title>
    <link rel="self" href="https://a.example/self/1"/>
    <link rel="alternate" type="text/html" href="https://a.example/1"/>
    <id>urn:uuid:1</id>
    <updated>2026-12-09T08:30:00Z</updated>
    <summary type="html">A &lt;em&gt;short&lt;/em&gt; summary</summary>
  </entry>
  <entry>
    <title>Entry two</title>
    <link href="https://a.example/2"/>
    <id>urn:uuid:2</id>
    <content type="html">Body two</content>
  </entry>
</feed>"#;

    #[test]
    fn reads_rss() {
        let f = parse(RSS.as_bytes()).unwrap();
        assert_eq!(f.title, "My & Blog");
        assert_eq!(f.items.len(), 2);
        let a = &f.items[0];
        assert_eq!(a.title, "First <post>");
        assert_eq!(a.link, "https://blog.example/first");
        assert_eq!(a.id, "post-1");
        assert_eq!(a.summary, "Hello world & friends");
        assert_eq!(
            a.published.unwrap().to_rfc3339(),
            "2026-12-08T10:00:00+00:00"
        );
        assert_eq!(a.key(), "id:post-1");
        let b = &f.items[1];
        assert_eq!(b.link, "https://blog.example/second");
        assert_eq!(b.summary, "Encoded body");
        assert_eq!(b.key(), "link:https://blog.example/second");
    }

    #[test]
    fn reads_atom() {
        let f = parse(ATOM.as_bytes()).unwrap();
        assert_eq!(f.title, "Atom site");
        assert_eq!(f.items.len(), 2);
        assert_eq!(f.items[0].link, "https://a.example/1");
        assert_eq!(f.items[0].summary, "A short summary");
        assert_eq!(f.items[0].key(), "id:urn:uuid:1");
        assert!(f.items[0].published.is_some());
        assert_eq!(f.items[1].link, "https://a.example/2");
        assert_eq!(f.items[1].summary, "Body two");
    }

    #[test]
    fn reads_rss_one() {
        let rdf = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns="http://purl.org/rss/1.0/">
          <channel rdf:about="x"><title>RDF</title></channel>
          <item rdf:about="https://r.example/1"><title>One</title><link>https://r.example/1</link></item>
        </rdf:RDF>"#;
        let f = parse(rdf.as_bytes()).unwrap();
        assert_eq!(f.title, "RDF");
        assert_eq!(f.items[0].id, "https://r.example/1");
    }

    #[test]
    fn refuses_what_is_not_a_feed() {
        assert!(parse(b"<html><body>hi</body></html>").is_err());
        assert!(parse(b"not xml at all").is_err());
    }

    #[test]
    fn external_entities_are_not_expanded() {
        let doc = r#"<?xml version="1.0"?>
<!DOCTYPE rss [<!ENTITY xxe SYSTEM "file:///etc/passwd">]>
<rss><channel><title>&xxe;</title><item><title>t</title><link>https://x.example</link></item></channel></rss>"#;
        let f = parse(doc.as_bytes()).unwrap();
        assert_eq!(f.title, "&xxe;");
    }

    /// Review finding: each `&` searched the rest of the text for `;`, so a
    /// title of a million `&` took minutes.
    #[test]
    fn entity_decoding_is_linear() {
        let doc = format!(
            "<rss><channel><title>t</title><item><title><![CDATA[{}]]></title>\
             <description><![CDATA[{}]]></description></item></channel></rss>",
            "&".repeat(1_000_000),
            "&".repeat(1_000_000)
        );
        let t = std::time::Instant::now();
        let f = parse(doc.as_bytes()).unwrap();
        assert!(f.items[0].title.starts_with("&&&"));
        assert!(
            t.elapsed() < std::time::Duration::from_secs(5),
            "took {:?}",
            t.elapsed()
        );
        // Entities are still decoded, and only near their `&`.
        assert_eq!(decode_entities("a &amp; b &#x41;&#66; &lt;"), "a & b AB <");
        assert_eq!(
            decode_entities("&verylongname; &amp"),
            "&verylongname; &amp"
        );
        assert_eq!(decode_entities("é&amp;é"), "é&é");
    }

    #[test]
    fn long_summaries_are_cut() {
        let long = "word ".repeat(400);
        let s = plain(&long, MAX_SUMMARY);
        assert!(s.chars().count() <= MAX_SUMMARY);
        assert!(s.ends_with('…'));
    }
}
