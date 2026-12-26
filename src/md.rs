//! GitHub-flavoured Markdown to sanitized HTML.

pub fn render(text: &str, hard_breaks: bool) -> String {
    let mut o = comrak::Options::default();
    o.extension.strikethrough = true;
    o.extension.table = true;
    o.extension.autolink = true;
    o.extension.tasklist = true;
    o.extension.footnotes = true;
    o.extension.alerts = true;
    o.extension.shortcodes = true;
    o.extension.header_id_prefix = Some("md-".into());
    o.render.hardbreaks = hard_breaks;
    o.render.r#unsafe = true; // raw HTML is allowed through and then sanitized below
    let html = comrak::markdown_to_html(text, &o);
    ammonia::Builder::default()
        .add_tags(["input", "section"])
        .add_tag_attributes("input", ["type", "checked", "disabled"])
        .add_generic_attributes(["align", "id", "class"])
        .add_tag_attributes("img", ["width", "height"])
        .link_rel(Some("noopener noreferrer"))
        .url_relative(ammonia::UrlRelative::PassThrough)
        .attribute_filter(|el, attr, val| match (el, attr) {
            // Only checkboxes, only markdown's own class and id names: page styles stay out of reach.
            ("input", "type") => (val == "checkbox").then(|| val.into()),
            (_, "class") => {
                let keep: Vec<&str> = val
                    .split_whitespace()
                    .filter(|c| c.starts_with("language-") || c.starts_with("markdown-alert") || c.starts_with("footnote"))
                    .collect();
                (!keep.is_empty()).then(|| keep.join(" ").into())
            }
            (_, "id") => (val.starts_with("md-") || val.starts_with("fn")).then(|| val.into()),
            _ => Some(val.into()),
        })
        .clean(&html)
        .to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn strips_scripts() {
        let h = super::render("# Hi\n<script>alert(1)</script><img src=x onerror=alert(1)> [a](javascript:alert(1)) <a class='btn' href='/x'>k</a>\n\n- [x] done", false);
        assert!(!h.contains("<script") && !h.contains("href=\"javascript") && !h.contains("onerror") && !h.contains("btn"), "{h}");
        assert!(h.contains("checkbox") && h.contains("md-hi"), "{h}");
    }
}
