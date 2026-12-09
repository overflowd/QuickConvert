//! Tier 1 pure-Rust markup, structured data, and PDF-to-TXT converters.

use lopdf::Document;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use qc_core::converter::{ConversionError, ConversionJob, Converter, EngineId};
use qc_core::format::Format;
use qc_core::output::{AtomicOutputFile, ConversionOutput};
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event as XmlEvent};
use quick_xml::{Reader as XmlReader, Writer as XmlWriter, XmlVersion};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Pure-Rust converter for `MD/HTML/TXT`, `JSON/YAML/CSV/XML`, and `PDF -> TXT`.
#[derive(Debug, Default, Clone, Copy)]
pub struct Tier1DataConverter;

impl Converter for Tier1DataConverter {
    fn requirement(&self, src: Format, dst: Format) -> Option<EngineId> {
        if src == dst || dst.is_input_only() {
            return None;
        }
        let supported = (is_markup(src) && is_markup(dst))
            || (is_structured(src) && is_structured(dst))
            || (src == Format::Pdf && dst == Format::Txt);
        supported.then_some(EngineId::Builtin)
    }

    fn convert(
        &self,
        job: &ConversionJob,
        cancel: &AtomicBool,
        on_progress: &dyn Fn(f32),
    ) -> Result<ConversionOutput, ConversionError> {
        check_cancelled(cancel)?;
        let src = Format::from_path(&job.source).ok_or_else(|| {
            ConversionError::InvalidInput(format!(
                "unrecognized document/data format for {}",
                job.source.display()
            ))
        })?;
        if self.requirement(src, job.target).is_none() {
            return Err(ConversionError::UnsupportedConversion {
                src,
                dst: job.target,
            });
        }

        on_progress(0.1);
        let output_text = if src == Format::Pdf && job.target == Format::Txt {
            extract_pdf_text(&job.source, cancel, on_progress)?
        } else {
            let input_text = read_utf8_text(&job.source)?;
            check_cancelled(cancel)?;
            if is_markup(src) && is_markup(job.target) {
                convert_markup(src, job.target, &input_text)
            } else {
                convert_structured(src, job.target, &input_text)?
            }
        };

        check_cancelled(cancel)?;
        let staged = AtomicOutputFile::new_near(&job.source, job.target.extension())?;
        {
            let file = File::create(staged.temp_path())?;
            let mut writer = BufWriter::new(file);
            writer.write_all(output_text.as_bytes())?;
            writer.flush()?;
        }
        check_cancelled(cancel)?;
        let path = staged.commit()?;
        on_progress(1.0);
        Ok(ConversionOutput::SingleFile(path))
    }
}

fn is_markup(fmt: Format) -> bool {
    matches!(fmt, Format::Md | Format::Html | Format::Txt)
}

fn is_structured(fmt: Format) -> bool {
    matches!(fmt, Format::Json | Format::Yaml | Format::Csv | Format::Xml)
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), ConversionError> {
    if cancel.load(Ordering::Relaxed) {
        Err(ConversionError::Cancelled)
    } else {
        Ok(())
    }
}

fn read_utf8_text(path: &Path) -> Result<String, ConversionError> {
    let bytes = std::fs::read(path)?;
    let raw = String::from_utf8(bytes)
        .map_err(|e| ConversionError::InvalidInput(format!("input is not valid UTF-8: {e}")))?;
    Ok(raw.strip_prefix('\u{FEFF}').unwrap_or(&raw).to_string())
}

fn extract_pdf_text(
    path: &Path,
    cancel: &AtomicBool,
    on_progress: &dyn Fn(f32),
) -> Result<String, ConversionError> {
    let bytes = std::fs::read(path)?;
    check_cancelled(cancel)?;

    let doc = Document::load_mem(&bytes)
        .map_err(|e| ConversionError::InvalidInput(format!("invalid PDF: {e}")))?;
    if doc.is_encrypted() {
        return Err(ConversionError::InvalidInput(
            "encrypted PDF text extraction is not supported".into(),
        ));
    }

    let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    if pages.is_empty() {
        return Err(ConversionError::InvalidInput(
            "PDF contains no pages".into(),
        ));
    }

    let mut out = String::new();
    for (idx, page_num) in pages.iter().enumerate() {
        check_cancelled(cancel)?;
        let page_text = doc
            .extract_text(&[*page_num])
            .map_err(|e| ConversionError::InvalidInput(format!("PDF text error: {e}")))?;
        let trimmed = page_text.trim();
        if !trimmed.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(trimmed);
        }
        on_progress(0.15 + 0.75 * ((idx + 1) as f32 / pages.len() as f32));
    }
    if !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

fn convert_markup(src: Format, dst: Format, input: &str) -> String {
    match (src, dst) {
        (Format::Md, Format::Html) => markdown_to_html(input),
        (Format::Md, Format::Txt) => markdown_to_txt(input),
        (Format::Html, Format::Txt) => html_to_txt(input),
        (Format::Html, Format::Md) => html_to_md(input),
        (Format::Txt, Format::Html) => txt_to_html(input),
        (Format::Txt, Format::Md) => input.replace("\r\n", "\n").replace('\r', "\n"),
        _ => input.to_string(),
    }
}

fn markdown_to_html(md: &str) -> String {
    let parser = Parser::new_ext(md, Options::all());
    let mut body = String::new();
    pulldown_cmark::html::push_html(&mut body, parser);
    wrap_html_document(&body)
}

fn wrap_html_document(body: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n{body}</body>\n</html>\n"
    )
}

fn markdown_to_txt(md: &str) -> String {
    let parser = Parser::new_ext(md, Options::all());
    let mut out = String::new();

    for event in parser {
        match event {
            Event::Text(text) | Event::Code(text) => out.push_str(&text),
            Event::SoftBreak | Event::HardBreak => out.push('\n'),
            Event::Rule => push_newline_block(&mut out, "---\n\n"),
            Event::Start(Tag::Item) => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str("- ");
            }
            Event::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::BlockQuote(_) | TagEnd::CodeBlock,
            ) => ensure_double_newline(&mut out),
            Event::End(TagEnd::Item | TagEnd::TableRow) => ensure_single_newline(&mut out),
            Event::End(TagEnd::TableCell) if !out.ends_with('\t') && !out.ends_with('\n') => {
                out.push('\t');
            }
            _ => {}
        }
    }

    normalize_trailing_newline(&out)
}

fn txt_to_html(txt: &str) -> String {
    let normalized = txt.replace("\r\n", "\n").replace('\r', "\n");
    let mut body = String::new();
    for para in normalized.split("\n\n") {
        let trimmed = para.trim();
        if trimmed.is_empty() {
            continue;
        }
        body.push_str("<p>");
        let escaped = escape_html(trimmed).replace('\n', "<br>\n");
        body.push_str(&escaped);
        body.push_str("</p>\n");
    }
    wrap_html_document(&body)
}

fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

fn html_to_txt(html: &str) -> String {
    html_convert_tokens(html, false)
}

fn html_to_md(html: &str) -> String {
    html_convert_tokens(html, true)
}

fn html_convert_tokens(html: &str, as_markdown: bool) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    let bytes = html.as_bytes();
    let mut skip_until: Option<&str> = None;
    let mut link_href_stack: Vec<String> = Vec::new();
    let mut in_pre = false;

    while i < bytes.len() {
        if let Some(close_tag) = skip_until {
            if let Some(rel) = find_ascii_case_insensitive(&html[i..], close_tag) {
                i += rel + close_tag.len();
                skip_until = None;
                continue;
            } else {
                break;
            }
        }

        if bytes[i] == b'<' {
            if html[i..].starts_with("<!--") {
                if let Some(end) = html[i + 4..].find("-->") {
                    i += 4 + end + 3;
                    continue;
                } else {
                    break;
                }
            }
            if let Some(rel_end) = html[i + 1..].find('>') {
                if let Some(inner_lt) = html[i + 1..i + 1 + rel_end].find('<') {
                    append_html_text(&html[i..i + 1 + inner_lt], in_pre, &mut out);
                    i += 1 + inner_lt;
                    continue;
                }
                let raw_tag = html[i + 1..i + 1 + rel_end].trim();
                i += 1 + rel_end + 1;

                let is_closing = raw_tag.starts_with('/');
                let is_self_closing = raw_tag.ends_with('/');
                let name_raw = raw_tag
                    .trim_start_matches('/')
                    .split(|c: char| c.is_whitespace() || c == '/')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();

                if !is_closing && !is_self_closing {
                    match name_raw.as_str() {
                        "script" => {
                            skip_until = Some("</script>");
                            continue;
                        }
                        "style" => {
                            skip_until = Some("</style>");
                            continue;
                        }
                        "head" => {
                            skip_until = Some("</head>");
                            continue;
                        }
                        _ => {}
                    }
                }

                handle_html_tag(
                    &name_raw,
                    raw_tag,
                    is_closing,
                    as_markdown,
                    &mut out,
                    &mut link_href_stack,
                    &mut in_pre,
                );
                continue;
            }
            append_html_text(&html[i..], in_pre, &mut out);
            break;
        }

        let next_lt = html[i..].find('<').map_or(html.len(), |p| i + p);
        append_html_text(&html[i..next_lt], in_pre, &mut out);
        i = next_lt;
    }

    normalize_trailing_newline(&out)
}

fn append_html_text(chunk: &str, in_pre: bool, out: &mut String) {
    let decoded = decode_html_entities(chunk);
    if in_pre {
        out.push_str(&decoded);
    } else {
        for ch in decoded.chars() {
            if matches!(ch, '\n' | '\r' | '\t' | ' ') {
                if !out.ends_with(' ') && !out.ends_with('\n') && !out.is_empty() {
                    out.push(' ');
                }
            } else {
                out.push(ch);
            }
        }
    }
}

fn handle_html_tag(
    name: &str,
    raw_tag: &str,
    is_closing: bool,
    as_markdown: bool,
    out: &mut String,
    link_href_stack: &mut Vec<String>,
    in_pre: &mut bool,
) {
    match name {
        "br" => out.push('\n'),
        "hr" => {
            if as_markdown {
                push_newline_block(out, "---\n\n");
            } else {
                ensure_double_newline(out);
            }
        }
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            if is_closing {
                ensure_double_newline(out);
            } else {
                ensure_double_newline(out);
                if as_markdown {
                    let level = name[1..].parse::<usize>().unwrap_or(1);
                    out.push_str(&"#".repeat(level));
                    out.push(' ');
                }
            }
        }
        "p" | "div" | "section" | "article" | "blockquote" => {
            ensure_double_newline(out);
            if as_markdown && !is_closing && name == "blockquote" {
                out.push_str("> ");
            }
        }
        "li" => {
            if is_closing {
                ensure_single_newline(out);
            } else {
                ensure_single_newline(out);
                out.push_str("- ");
            }
        }
        "tr" => {
            if is_closing {
                ensure_single_newline(out);
            }
        }
        "td" | "th" => {
            if is_closing && !out.ends_with('\t') && !out.ends_with('\n') {
                out.push('\t');
            }
        }
        "strong" | "b" if as_markdown => out.push_str("**"),
        "em" | "i" if as_markdown => out.push('*'),
        "code" if as_markdown && !*in_pre => out.push('`'),
        "pre" => {
            if is_closing {
                *in_pre = false;
                if as_markdown {
                    ensure_single_newline(out);
                    out.push_str("```\n\n");
                } else {
                    ensure_double_newline(out);
                }
            } else {
                *in_pre = true;
                ensure_double_newline(out);
                if as_markdown {
                    out.push_str("```\n");
                }
            }
        }
        "a" if as_markdown => {
            if is_closing {
                let href = link_href_stack.pop().unwrap_or_default();
                out.push(']');
                if !href.is_empty() {
                    out.push('(');
                    out.push_str(&href);
                    out.push(')');
                }
            } else {
                let href = extract_html_attr(raw_tag, "href").unwrap_or_default();
                link_href_stack.push(href);
                out.push('[');
            }
        }
        _ => {}
    }
}

fn extract_html_attr(raw_tag: &str, attr_name: &str) -> Option<String> {
    let lower = raw_tag.to_ascii_lowercase();
    let needle = format!("{attr_name}=");
    let pos = lower.find(&needle)? + needle.len();
    let rest = raw_tag[pos..].trim_start();
    if let Some(stripped) = rest.strip_prefix('"') {
        let end = stripped.find('"')?;
        Some(decode_html_entities(&stripped[..end]))
    } else if let Some(stripped) = rest.strip_prefix('\'') {
        let end = stripped.find('\'')?;
        Some(decode_html_entities(&stripped[..end]))
    } else {
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        Some(decode_html_entities(&rest[..end]))
    }
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let h_lower = haystack.to_ascii_lowercase();
    h_lower.find(&needle.to_ascii_lowercase())
}

fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while let Some(rel) = input[i..].find('&') {
        out.push_str(&input[i..i + rel]);
        let rest = &input[i + rel..];
        if let Some(semi) = rest.find(';') {
            let entity = &rest[1..semi];
            if let Some(decoded) = resolve_html_entity(entity) {
                out.push_str(&decoded);
                i += rel + semi + 1;
                continue;
            }
        }
        out.push('&');
        i += rel + 1;
    }
    out.push_str(&input[i..]);
    out
}

fn resolve_html_entity(entity: &str) -> Option<String> {
    match entity {
        "amp" => Some("&".into()),
        "lt" => Some("<".into()),
        "gt" => Some(">".into()),
        "quot" => Some("\"".into()),
        "apos" | "#39" => Some("'".into()),
        "nbsp" => Some(" ".into()),
        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
            u32::from_str_radix(&entity[2..], 16)
                .ok()
                .and_then(char::from_u32)
                .map(|c| c.to_string())
        }
        _ if entity.starts_with('#') => entity[1..]
            .parse::<u32>()
            .ok()
            .and_then(char::from_u32)
            .map(|c| c.to_string()),
        _ => None,
    }
}

fn push_newline_block(out: &mut String, block: &str) {
    ensure_double_newline(out);
    out.push_str(block);
}

fn ensure_single_newline(out: &mut String) {
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn ensure_double_newline(out: &mut String) {
    let trimmed_spaces = out.trim_end_matches(' ').len();
    out.truncate(trimmed_spaces);
    if out.is_empty() {
        return;
    }
    if out.ends_with("\n\n") {
        return;
    }
    if out.ends_with('\n') {
        out.push('\n');
    } else {
        out.push_str("\n\n");
    }
}

fn normalize_trailing_newline(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}\n")
    }
}

fn convert_structured(src: Format, dst: Format, input: &str) -> Result<String, ConversionError> {
    if input.trim().is_empty() {
        return Err(ConversionError::InvalidInput(
            "structured data input is empty".into(),
        ));
    }

    let value = match src {
        Format::Json => serde_json::from_str::<Value>(input)
            .map_err(|e| ConversionError::InvalidInput(format!("invalid JSON: {e}")))?,
        Format::Yaml => serde_yaml_ng::from_str::<Value>(input)
            .map_err(|e| ConversionError::InvalidInput(format!("invalid YAML: {e}")))?,
        Format::Csv => parse_csv_to_value(input)?,
        Format::Xml => parse_xml_to_value(input)?,
        _ => {
            return Err(ConversionError::UnsupportedConversion { src, dst });
        }
    };

    match dst {
        Format::Json => {
            let mut s = serde_json::to_string_pretty(&value)
                .map_err(|e| ConversionError::InvalidInput(format!("JSON encode error: {e}")))?;
            s.push('\n');
            Ok(s)
        }
        Format::Yaml => serde_yaml_ng::to_string(&value)
            .map_err(|e| ConversionError::InvalidInput(format!("YAML encode error: {e}"))),
        Format::Csv => value_to_csv(&value),
        Format::Xml => value_to_xml(&value),
        _ => Err(ConversionError::UnsupportedConversion { src, dst }),
    }
}

fn parse_csv_to_value(input: &str) -> Result<Value, ConversionError> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .from_reader(input.as_bytes());
    let headers = reader
        .headers()
        .map_err(|e| ConversionError::InvalidInput(format!("invalid CSV headers: {e}")))?
        .clone();
    if headers.is_empty() {
        return Err(ConversionError::InvalidInput(
            "CSV has no header columns".into(),
        ));
    }

    let mut rows = Vec::new();
    for result in reader.records() {
        let record = result
            .map_err(|e| ConversionError::InvalidInput(format!("invalid CSV record: {e}")))?;
        let mut obj = Map::new();
        for (idx, header) in headers.iter().enumerate() {
            let cell = record.get(idx).unwrap_or_default().to_string();
            obj.insert(header.to_string(), Value::String(cell));
        }
        rows.push(Value::Object(obj));
    }
    Ok(Value::Array(rows))
}

fn value_to_csv(value: &Value) -> Result<String, ConversionError> {
    let unwrapped = unwrap_single_key_for_csv(value);
    let mut writer = csv::Writer::from_writer(Vec::new());

    match unwrapped {
        Value::Array(items) => {
            if items.is_empty() {
                return Err(ConversionError::InvalidInput(
                    "cannot convert empty array to CSV".into(),
                ));
            }
            if items.iter().all(Value::is_object) {
                let mut columns = Vec::new();
                let mut seen = HashSet::new();
                for item in items {
                    if let Value::Object(map) = item {
                        for key in map.keys() {
                            if seen.insert(key.clone()) {
                                columns.push(key.clone());
                            }
                        }
                    }
                }
                writer
                    .write_record(&columns)
                    .map_err(|e| ConversionError::InvalidInput(format!("CSV write error: {e}")))?;
                for item in items {
                    if let Value::Object(map) = item {
                        let row: Vec<String> = columns
                            .iter()
                            .map(|col| map.get(col).map_or_else(String::new, format_csv_cell))
                            .collect();
                        writer.write_record(&row).map_err(|e| {
                            ConversionError::InvalidInput(format!("CSV write error: {e}"))
                        })?;
                    }
                }
            } else {
                writer
                    .write_record(["value"])
                    .map_err(|e| ConversionError::InvalidInput(format!("CSV write error: {e}")))?;
                for item in items {
                    writer.write_record([format_csv_cell(item)]).map_err(|e| {
                        ConversionError::InvalidInput(format!("CSV write error: {e}"))
                    })?;
                }
            }
        }
        Value::Object(map) => {
            if map.is_empty() {
                return Err(ConversionError::InvalidInput(
                    "cannot convert empty object to CSV".into(),
                ));
            }
            let columns: Vec<&str> = map.keys().map(String::as_str).collect();
            let row: Vec<String> = map.values().map(format_csv_cell).collect();
            writer
                .write_record(&columns)
                .map_err(|e| ConversionError::InvalidInput(format!("CSV write error: {e}")))?;
            writer
                .write_record(&row)
                .map_err(|e| ConversionError::InvalidInput(format!("CSV write error: {e}")))?;
        }
        _ => {
            return Err(ConversionError::InvalidInput(
                "CSV conversion requires an array or object".into(),
            ));
        }
    }

    let bytes = writer
        .into_inner()
        .map_err(|e| ConversionError::InvalidInput(format!("CSV flush error: {e}")))?;
    String::from_utf8(bytes)
        .map_err(|e| ConversionError::InvalidInput(format!("CSV UTF-8 error: {e}")))
}

fn unwrap_single_key_for_csv(mut value: &Value) -> &Value {
    while let Value::Object(map) = value {
        if map.len() != 1 {
            break;
        }
        let Some(inner) = map.values().next() else {
            break;
        };
        if matches!(inner, Value::Array(_) | Value::Object(_)) {
            value = inner;
        } else {
            break;
        }
    }
    value
}

fn format_csv_cell(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(_) | Value::Object(_) => serde_json::to_string(value).unwrap_or_default(),
    }
}

struct XmlNodeBuilder {
    tag: String,
    attrs: Map<String, Value>,
    children: Vec<(String, Value)>,
    text: String,
}

impl XmlNodeBuilder {
    fn from_start(elem: &BytesStart<'_>) -> Result<Self, ConversionError> {
        let tag = elem.name().as_ref().to_owned();
        let mut attrs = Map::new();
        for attr_res in elem.attributes() {
            let attr = attr_res.map_err(|e| {
                ConversionError::InvalidInput(format!("invalid XML attribute: {e}"))
            })?;
            let key = attr.key.as_ref().to_owned();
            let val = attr
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|e| ConversionError::InvalidInput(format!("invalid XML attr value: {e}")))?
                .into_owned();
            attrs.insert(format!("@{key}"), Value::String(val));
        }
        Ok(Self {
            tag,
            attrs,
            children: Vec::new(),
            text: String::new(),
        })
    }

    fn into_value(self) -> Value {
        if self.attrs.is_empty() && self.children.is_empty() {
            return Value::String(self.text.trim().to_string());
        }

        let mut map = self.attrs;
        for (key, val) in self.children {
            match map.get_mut(&key) {
                Some(Value::Array(arr)) => arr.push(val),
                Some(existing) => {
                    let prev = existing.take();
                    *existing = Value::Array(vec![prev, val]);
                }
                None => {
                    map.insert(key, val);
                }
            }
        }
        let trimmed = self.text.trim();
        if !trimmed.is_empty() {
            map.insert("#text".into(), Value::String(trimmed.to_string()));
        }
        Value::Object(map)
    }
}

fn parse_xml_to_value(input: &str) -> Result<Value, ConversionError> {
    let mut reader = XmlReader::from_str(input);
    let mut stack: Vec<XmlNodeBuilder> = Vec::new();
    let mut root: Option<(String, Value)> = None;

    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(elem)) => {
                stack.push(XmlNodeBuilder::from_start(&elem)?);
            }
            Ok(XmlEvent::Empty(elem)) => {
                let node = XmlNodeBuilder::from_start(&elem)?;
                let tag = node.tag.clone();
                let val = node.into_value();
                if let Some(parent) = stack.last_mut() {
                    parent.children.push((tag, val));
                } else if root.is_none() {
                    root = Some((tag, val));
                } else {
                    return Err(ConversionError::InvalidInput(
                        "XML contains multiple root elements".into(),
                    ));
                }
            }
            Ok(XmlEvent::End(elem)) => {
                let close_tag = elem.name().as_ref().to_owned();
                let Some(node) = stack.pop() else {
                    return Err(ConversionError::InvalidInput(format!(
                        "unexpected closing XML tag </{close_tag}>"
                    )));
                };
                if node.tag != close_tag {
                    return Err(ConversionError::InvalidInput(format!(
                        "mismatched XML closing tag: expected </{}>, found </{close_tag}>",
                        node.tag
                    )));
                }
                let tag = node.tag.clone();
                let val = node.into_value();
                if let Some(parent) = stack.last_mut() {
                    parent.children.push((tag, val));
                } else if root.is_none() {
                    root = Some((tag, val));
                } else {
                    return Err(ConversionError::InvalidInput(
                        "XML contains multiple root elements".into(),
                    ));
                }
            }
            Ok(XmlEvent::Text(text)) => {
                if let Some(node) = stack.last_mut() {
                    node.text
                        .push_str(&text.xml_content(XmlVersion::Implicit1_0));
                }
            }
            Ok(XmlEvent::CData(cdata)) => {
                if let Some(node) = stack.last_mut() {
                    node.text
                        .push_str(&cdata.xml_content(XmlVersion::Implicit1_0));
                }
            }
            Ok(XmlEvent::GeneralRef(entity)) => {
                if let Some(node) = stack.last_mut() {
                    let raw: &str = &entity;
                    if let Some(ch) = entity.resolve_char_ref().map_err(|e| {
                        ConversionError::InvalidInput(format!("invalid XML char ref: {e}"))
                    })? {
                        node.text.push(ch);
                    } else if let Some(resolved) = quick_xml::escape::resolve_predefined_entity(raw)
                    {
                        node.text.push_str(resolved);
                    } else {
                        node.text.push('&');
                        node.text.push_str(raw);
                        node.text.push(';');
                    }
                }
            }
            Ok(XmlEvent::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return Err(ConversionError::InvalidInput(format!("invalid XML: {e}")));
            }
        }
    }

    if !stack.is_empty() {
        return Err(ConversionError::InvalidInput(
            "unclosed XML element before EOF".into(),
        ));
    }

    let Some((root_tag, root_val)) = root else {
        return Err(ConversionError::InvalidInput(
            "XML contains no root element".into(),
        ));
    };
    let mut map = Map::new();
    map.insert(root_tag, root_val);
    Ok(Value::Object(map))
}

fn value_to_xml(value: &Value) -> Result<String, ConversionError> {
    let mut writer = XmlWriter::new_with_indent(Vec::new(), b' ', 2);
    writer
        .write_event(XmlEvent::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))
        .map_err(xml_write_err)?;

    match value {
        Value::Object(map) if map.len() == 1 => {
            if let Some((key, val)) = map.iter().next() {
                if !val.is_array() {
                    write_xml_element(&mut writer, key, val)?;
                } else {
                    write_xml_element(&mut writer, "root", value)?;
                }
            }
        }
        Value::Array(items) => {
            writer
                .write_event(XmlEvent::Start(BytesStart::new("root")))
                .map_err(xml_write_err)?;
            for item in items {
                write_xml_element(&mut writer, "item", item)?;
            }
            writer
                .write_event(XmlEvent::End(BytesEnd::new("root")))
                .map_err(xml_write_err)?;
        }
        _ => {
            write_xml_element(&mut writer, "root", value)?;
        }
    }

    let mut out = String::from_utf8(writer.into_inner())
        .map_err(|e| ConversionError::InvalidInput(format!("XML UTF-8 error: {e}")))?;
    if !out.ends_with('\n') {
        out.push('\n');
    }
    Ok(out)
}

fn write_xml_element(
    writer: &mut XmlWriter<Vec<u8>>,
    raw_tag: &str,
    value: &Value,
) -> Result<(), ConversionError> {
    let tag = sanitize_xml_tag(raw_tag);

    match value {
        Value::Array(items) => {
            writer
                .write_event(XmlEvent::Start(BytesStart::new(&tag)))
                .map_err(xml_write_err)?;
            for item in items {
                write_xml_element(writer, "item", item)?;
            }
            writer
                .write_event(XmlEvent::End(BytesEnd::new(&tag)))
                .map_err(xml_write_err)?;
            Ok(())
        }
        Value::Object(map) => {
            let mut start = BytesStart::new(&tag);
            let mut children = Vec::new();
            let mut text_content: Option<String> = None;

            for (k, v) in map {
                if let Some(attr_name) = k.strip_prefix('@') {
                    let attr_key = sanitize_xml_tag(attr_name);
                    let attr_val = format_csv_cell(v);
                    start.push_attribute((attr_key.as_str(), attr_val.as_str()));
                } else if k == "#text" {
                    text_content = Some(format_csv_cell(v));
                } else {
                    children.push((k.as_str(), v));
                }
            }

            if children.is_empty() && text_content.is_none() {
                writer
                    .write_event(XmlEvent::Empty(start))
                    .map_err(xml_write_err)?;
            } else {
                writer
                    .write_event(XmlEvent::Start(start))
                    .map_err(xml_write_err)?;
                if let Some(txt) = text_content {
                    writer
                        .write_event(XmlEvent::Text(BytesText::new(&txt)))
                        .map_err(xml_write_err)?;
                }
                for (child_key, child_val) in children {
                    if let Value::Array(items) = child_val {
                        let item_tag = if raw_tag == "root" && child_key.is_empty() {
                            "item"
                        } else {
                            child_key
                        };
                        for item in items {
                            write_xml_element(writer, item_tag, item)?;
                        }
                    } else {
                        write_xml_element(writer, child_key, child_val)?;
                    }
                }
                writer
                    .write_event(XmlEvent::End(BytesEnd::new(&tag)))
                    .map_err(xml_write_err)?;
            }
            Ok(())
        }
        Value::Null => {
            writer
                .write_event(XmlEvent::Empty(BytesStart::new(&tag)))
                .map_err(xml_write_err)?;
            Ok(())
        }
        other => {
            let text = format_csv_cell(other);
            writer
                .write_event(XmlEvent::Start(BytesStart::new(&tag)))
                .map_err(xml_write_err)?;
            if !text.is_empty() {
                writer
                    .write_event(XmlEvent::Text(BytesText::new(&text)))
                    .map_err(xml_write_err)?;
            }
            writer
                .write_event(XmlEvent::End(BytesEnd::new(&tag)))
                .map_err(xml_write_err)?;
            Ok(())
        }
    }
}

fn sanitize_xml_tag(raw: &str) -> String {
    let mut clean: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty()
        || clean
            .chars()
            .next()
            .is_some_and(|c| !c.is_ascii_alphabetic() && c != '_')
    {
        clean.insert(0, '_');
    }
    clean
}

fn xml_write_err(err: std::io::Error) -> ConversionError {
    ConversionError::InvalidInput(format!("XML write error: {err}"))
}
