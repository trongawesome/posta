//! `serialize(parseFragment(html))` from parse5 6.0.1: parse an HTML fragment
//! the way a browser does (WHATWG tree building, `<template>` as the context
//! element, scripting on), then write it back out. html5ever implements the
//! same standard; the serializer here follows parse5 6's rules.

use html5ever::tendril::TendrilSink;
use html5ever::{local_name, ns, parse_fragment, ParseOpts, QualName};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

const VOID: &[&str] = &[
    "area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input",
    "keygen", "link", "meta", "param", "source", "track", "wbr",
];

const RAW_TEXT_PARENTS: &[&str] = &[
    "style",
    "script",
    "xmp",
    "iframe",
    "noembed",
    "noframes",
    "plaintext",
    "noscript",
];

fn escape(out: &mut String, text: &str, attr: bool) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '\u{A0}' => out.push_str("&nbsp;"),
            '"' if attr => out.push_str("&quot;"),
            '<' if !attr => out.push_str("&lt;"),
            '>' if !attr => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
}

fn is_html(name: &QualName) -> bool {
    name.ns == ns!(html)
}

fn serialize_children(out: &mut String, parent: &Handle) {
    let parent_raw = match &parent.data {
        NodeData::Element { name, .. } => is_html(name) && RAW_TEXT_PARENTS.contains(&&*name.local),
        _ => false,
    };
    for child in parent.children.borrow().iter() {
        match &child.data {
            NodeData::Element {
                name,
                attrs,
                template_contents,
                ..
            } => {
                out.push('<');
                out.push_str(&name.local);
                for attr in attrs.borrow().iter() {
                    out.push(' ');
                    if let Some(prefix) = &attr.name.prefix {
                        out.push_str(prefix);
                        out.push(':');
                    }
                    out.push_str(&attr.name.local);
                    out.push_str("=\"");
                    escape(out, &attr.value, true);
                    out.push('"');
                }
                out.push('>');
                if is_html(name) && VOID.contains(&&*name.local) {
                    continue;
                }
                match template_contents.borrow().as_ref() {
                    Some(content) if is_html(name) && name.local == local_name!("template") => {
                        serialize_children(out, content)
                    }
                    _ => serialize_children(out, child),
                }
                out.push_str("</");
                out.push_str(&name.local);
                out.push('>');
            }
            NodeData::Text { contents } => {
                if parent_raw {
                    out.push_str(&contents.borrow());
                } else {
                    escape(out, &contents.borrow(), false);
                }
            }
            NodeData::Comment { contents } => {
                out.push_str("<!--");
                out.push_str(contents);
                out.push_str("-->");
            }
            NodeData::Doctype { name, .. } => {
                out.push_str("<!DOCTYPE ");
                out.push_str(name);
                out.push('>');
            }
            NodeData::Document | NodeData::ProcessingInstruction { .. } => {}
        }
    }
}

/// parse5's `serialize(parseFragment(html))`: the fragment as a browser
/// would rebuild it (tags closed, entities decoded then re-escaped, `&nbsp;`
/// for U+00A0, attributes double-quoted).
pub fn normalize_fragment(html: &str) -> String {
    let context = QualName::new(None, ns!(html), local_name!("template"));
    let dom = parse_fragment(
        RcDom::default(),
        ParseOpts::default(),
        context,
        vec![],
        false,
    )
    .one(html);
    let mut out = String::with_capacity(html.len() + 16);
    // html5ever puts the fragment's nodes under one <html> root element
    for root in dom.document.children.borrow().iter() {
        serialize_children(&mut out, root);
    }
    out
}
