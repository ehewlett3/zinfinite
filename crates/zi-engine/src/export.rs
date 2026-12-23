//! A finished (or half-finished) adventure as one web page with its pictures inside it.

use crate::store::Store;
use crate::ui::Style;
use anyhow::Result;
use base64::Engine;
use std::path::PathBuf;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn html(s: &Store) -> Result<PathBuf> {
    let title = esc(&s.get("title")?.unwrap_or_default());
    let mut h = format!(
        "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width'>\
         <title>{title}</title><style>body{{background:#111;color:#ddd;font:17px/1.55 ui-monospace,monospace;\
         max-width:44em;margin:2em auto;padding:0 1em}}h1{{font-size:1.4em}}.room{{font-weight:bold;margin-top:1.6em}}\
         .echo{{color:#fff;margin-top:1.6em}}.echo::before{{content:'> '}}.roll,.notice{{color:#999}}\
         p,pre{{white-space:pre-wrap;overflow-wrap:anywhere}}img{{width:100%;image-rendering:auto;margin:1em 0}}</style>\
         <h1>{title}</h1>\n"
    );
    let mut last = String::new();
    for t in s.lineage()? {
        for b in &t.shown {
            let (tag, class) = match b.style {
                Style::Title => ("h2", "title"),
                Style::Room => ("p", "room"),
                Style::Text => ("p", "text"),
                Style::Echo => ("p", "echo"),
                Style::Roll => ("p", "roll"),
                Style::Notice => ("p", "notice"),
                Style::Sheet => ("pre", "sheet"),
            };
            h += &format!("<{tag} class={class}>{}</{tag}>\n", esc(&b.text));
        }
        if !t.picture.is_empty() && t.picture != last {
            if let Ok(b) = std::fs::read(s.images().join(&t.picture)) {
                let kind = if b.starts_with(&[0xff, 0xd8]) { "jpeg" } else { "png" };
                let data = base64::engine::general_purpose::STANDARD.encode(b);
                h += &format!("<img alt=\"{}\" src='data:image/{kind};base64,{data}'>\n", esc(&t.caption));
            }
            last = t.picture;
        }
    }
    let file = s.dir.join("story.html");
    std::fs::write(&file, h)?;
    Ok(file)
}
