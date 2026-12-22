use std::collections::HashMap;
use std::io::Write as _;

use anyhow::{Context as _, Result};
use bytes::Bytes;
use flate2::Compression;
use flate2::write::GzEncoder;
use http_body_util::Full;
use hyper::header::{
    ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_TYPE, ETAG, HeaderName, HeaderValue, IF_NONE_MATCH,
    VARY,
};
use hyper::{HeaderMap, StatusCode};

use super::Response;
use super::headers::{HOST_PREFIX, SHELL_PREFIX};
use crate::encryption::file_tag;
use crate::json::Json;
use crate::language;

/// The files that come with the host: `shell/`, `lib/` and `config/language.yaml`.
/// `build.rs` puts them here.
pub const OWN_FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/own_files.rs"));

/// Those files, ready to send.
#[derive(Debug)]
pub struct Files {
    shell_page: File,
    /// The rest, by address.
    others: HashMap<String, File>,
}

#[derive(Debug)]
struct File {
    kind: &'static str,
    /// A weak tag, because the compressed file has it too.
    tag: HeaderValue,
    body: Bytes,
    /// The same compressed, unless that is no smaller.
    packed: Option<Bytes>,
}

impl Files {
    /// Reads and compresses everything once.
    ///
    /// # Errors
    ///
    /// If the shell's page is missing or its texts cannot be read.
    pub fn read(source: &[(&str, &[u8])]) -> Result<Self> {
        let mut shell_page = None;
        let mut others = HashMap::new();
        for &(name, body) in source {
            if name == "shell/index.html" {
                shell_page = Some(File::new(name, body)?);
            } else if name == "config/language.yaml" {
                let texts = language::read(str::from_utf8(body)?).context(name.to_owned())?;
                let name = "language.json";
                let file = File::new(name, Json::Object(texts).to_string().as_bytes())?;
                others.insert(format!("{SHELL_PREFIX}{name}"), file);
            } else {
                others.insert(format!("{HOST_PREFIX}{name}"), File::new(name, body)?);
            }
        }
        Ok(Self { shell_page: shell_page.context("shell/index.html is missing")?, others })
    }

    /// Answers with the shell's one HTML file.
    pub(super) fn shell_page(&self, asked: &HeaderMap) -> Response {
        self.shell_page.send(asked)
    }

    /// Answers with one file of the shell or of the library for pages, if there is
    /// one at the address.
    pub(super) fn own(&self, path: &str, asked: &HeaderMap) -> Option<Response> {
        let file = self.others.get(path)?;
        let known = list(asked, &IF_NONE_MATCH).any(|tag| tag.as_bytes() == file.tag.as_bytes());
        let mut response = if known {
            let mut unchanged = Response::default();
            *unchanged.status_mut() = StatusCode::NOT_MODIFIED;
            unchanged
        } else {
            file.send(asked)
        };
        response.headers_mut().insert(ETAG, file.tag.clone());
        Some(response)
    }
}

impl File {
    fn new(name: &str, body: &[u8]) -> Result<Self> {
        let mut packer = GzEncoder::new(Vec::new(), Compression::best());
        packer.write_all(body)?;
        let packed = packer.finish()?;
        Ok(Self {
            kind: kind_of(name),
            tag: HeaderValue::from_str(&format!("W/\"{}\"", file_tag(body)))?,
            body: Bytes::copy_from_slice(body),
            packed: (packed.len() < body.len() / 10 * 9).then(|| packed.into()),
        })
    }

    fn send(&self, asked: &HeaderMap) -> Response {
        let packed = self.packed.as_ref().filter(|_| takes_gzip(asked));
        let mut response = Response::new(Full::new(packed.unwrap_or(&self.body).clone()));
        let headers = response.headers_mut();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static(self.kind));
        if self.packed.is_some() {
            headers.insert(VARY, HeaderValue::from_static("Accept-Encoding"));
        }
        if packed.is_some() {
            headers.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        }
        response
    }
}

fn kind_of(name: &str) -> &'static str {
    match name.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// The parts of a header that is a list, from every line of it.
fn list<'a>(headers: &'a HeaderMap, name: &HeaderName) -> impl Iterator<Item = &'a str> {
    let lines = headers.get_all(name).into_iter().filter_map(|value| value.to_str().ok());
    lines.flat_map(|line| line.split(',')).map(str::trim)
}

fn takes_gzip(asked: &HeaderMap) -> bool {
    list(asked, &ACCEPT_ENCODING).any(|part| {
        let (name, weight) = part.split_once(';').unwrap_or((part, "q=1"));
        let weight = weight.trim().strip_prefix("q=").and_then(|weight| weight.parse().ok());
        name.trim().eq_ignore_ascii_case("gzip") && weight.is_none_or(|weight: f32| weight > 0.0)
    })
}
