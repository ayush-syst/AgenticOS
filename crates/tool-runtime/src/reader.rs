//! Reads web pages on the appliance, where no Chrome exists. It shows the words and the links of a
//! page, and nothing else. No code of a page runs, nothing is typed or sent, and no website can
//! recognise the user later, because cookies are not kept.
use crate::WRONG_PERMIT;
use crate::browser::{Page, Target, site};
use policy_engine::{Action, Permit, web_place};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// The largest part of a page that we read.
const MOST: u64 = 3 << 20;

pub struct Reader {
    page: Page,
    /// The words of each link, and where it leads.
    links: Vec<(String, String)>,
}

impl Reader {
    pub fn open(_: &Path, _: bool, _: &AtomicBool) -> Result<Reader, String> {
        let (page, links) = read_html("about:blank", "");
        Ok(Reader { page, links })
    }

    pub fn page(&mut self, _: &AtomicBool) -> Result<Page, String> {
        Ok(self.page.clone())
    }

    pub fn go(&mut self, permit: &Permit, stop: &AtomicBool) -> Result<(), String> {
        let url = match permit.action() {
            Action::ReadWeb { url, .. } => url.clone(),
            Action::Search { .. } => return Err("I can't search the whole web here yet. Say \"Research\" and a topic, and I look in Wikipedia.".into()),
            _ => return Err(WRONG_PERMIT.into()),
        };
        // In its own thread, so that "stop" works while a website is slow.
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || drop(tx.send(fetch(&url))));
        loop {
            if stop.load(Ordering::SeqCst) {
                return Err("stopped".into());
            }
            match rx.recv_timeout(Duration::from_millis(40)) {
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("I can't read this page.".into()),
                Ok(got) => {
                    (self.page, self.links) = got?;
                    return Ok(());
                }
            }
        }
    }

    pub fn look_up(&mut self, target: &str, field: bool, _: &AtomicBool) -> Result<Target, String> {
        if field {
            return Err("I can only read pages here. I can't fill in anything yet.".into());
        }
        let want = clean(target).to_lowercase();
        let same = self.links.iter().find(|l| l.0.to_lowercase() == want);
        let found = same.or_else(|| self.links.iter().find(|l| l.0.to_lowercase().contains(&want)));
        let (label, link) = found.ok_or_else(|| format!("I can't find a link called \"{target}\" on this page. I can't press buttons here yet."))?.clone();
        Ok(Target { label, link: Some(link), password: false, card: false, search: None })
    }

    pub fn type_in(&mut self, _: &Permit, _: &AtomicBool) -> Result<(), String> {
        Err("I can only read pages here.".into())
    }

    pub fn press(&mut self, _: &Permit, _: &str, _: &AtomicBool) -> Result<(), String> {
        Err("I can only read pages here.".into())
    }
}

/// A page, and its links.
type Seen = (Page, Vec<(String, String)>);

/// Follows a website that sends us on, but never to this computer or the home network, unless
/// the user agreed to exactly that place.
fn fetch(url: &str) -> Result<Seen, String> {
    let mut at = url.to_string();
    for _ in 0..8 {
        let home = web_place(&at)?;
        if home && site(&at) != site(url) {
            return Err(format!("The page sent me to {at}, which is on this computer or your home network. I left."));
        }
        let http = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(25)))
            .user_agent("MascotPrototype/0.1")
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false);
        let mut reply = worker_adapters::web::visitor(http, home)?.get(&at).header("accept-language", "en").call().map_err(|e| {
            if crate::os::online() { format!("I could not open {}: {e}", site(&at)) } else { "This computer has no internet connection now.".into() }
        })?;
        let head = |name: &str| reply.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let code = reply.status().as_u16();
        if let (301 | 302 | 303 | 307 | 308, to) = (code, head("location")) {
            at = join(&at, &to).ok_or_else(|| format!("{} sent me to an address that I can't open.", site(&at)))?;
            continue;
        }
        if head("cf-mitigated") == "challenge" {
            return Err(format!("{} asks to prove that you are human. I don't do those, so I can't show this page.", site(&at)));
        }
        if !(200..300).contains(&code) {
            let why = if code == 404 { "says that this page does not exist".into() } else { format!("said no (code {code})") };
            return Err(format!("{} {why}.", site(&at)));
        }
        let kind = head("content-type").to_lowercase();
        let what = kind.split(';').next().unwrap_or("").trim().to_string();
        if !(what.is_empty() || what.starts_with("text/") || ["application/xhtml+xml", "application/json"].contains(&&*what)) {
            return Err(format!("This is not a page with words. It is a file of the kind \"{what}\", and I can't show it yet."));
        }
        let mut raw = vec![];
        reply.body_mut().as_reader().take(MOST).read_to_end(&mut raw).map_err(|e| format!("{} stopped in the middle: {e}", site(&at)))?;
        let text = to_text(&raw, &kind);
        if what.contains("html") || what.is_empty() {
            return Ok(read_html(&at, &text));
        }
        let (mut page, links) = read_html(&at, "");
        page.text = text.chars().filter(|c| !c.is_control() || *c == '\n').take(6000).collect();
        return Ok((page, links));
    }
    Err(format!("{} sends me around in circles.", site(url)))
}

/// Nearly every page uses UTF-8. The old western kind needs one more step.
fn to_text(raw: &[u8], kind: &str) -> String {
    let start = String::from_utf8_lossy(&raw[..raw.len().min(1024)]).to_lowercase();
    let old = |t: &str| ["iso-8859-1", "windows-1252"].iter().any(|n| t.contains(&format!("charset={n}")) || t.contains(&format!("charset=\"{n}")));
    if old(kind) || (!kind.contains("charset") && old(&start)) { raw.iter().map(|b| *b as char).collect() } else { String::from_utf8_lossy(raw).into() }
}

fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where a link on the page `base` leads. `None`: not to a web page.
fn join(base: &str, to: &str) -> Option<String> {
    let to = to.split('#').next()?.trim();
    if to.is_empty() {
        return None;
    }
    // Signs that an address can't have, such as letters of other languages.
    let to: String = to.chars().map(|c| if c.is_ascii_graphic() && !"\"<>\\^`{|}".contains(c) { c.to_string() } else { c.to_string().bytes().map(|b| format!("%{b:02X}")).collect() }).collect();
    let end = to.find(['/', '?']).unwrap_or(to.len());
    if to[..end].contains(':') {
        let start = to.to_ascii_lowercase();
        return (start.starts_with("https://") || start.starts_with("http://")).then_some(to);
    }
    let (kind, rest) = base.split_once("://")?;
    if to.starts_with("//") {
        return Some(format!("{kind}:{to}"));
    }
    let host = rest.split(['/', '?', '#']).next()?;
    let path = rest[host.len()..].split(['?', '#']).next()?;
    let full = match &to[..1] {
        "/" => to,
        "?" => format!("{path}{to}"),
        _ => format!("{}/{to}", path.rsplit_once('/').map_or("", |p| p.0)),
    };
    let (path, ask) = full.find('?').map_or((&*full, ""), |n| full.split_at(n));
    let mut parts: Vec<&str> = vec![];
    for p in path.split('/').skip(1) {
        match p {
            "." => {}
            ".." => drop(parts.pop()),
            _ => parts.push(p),
        }
    }
    if path.ends_with("/.") || path.ends_with("/..") {
        parts.push("");
    }
    Some(format!("{kind}://{host}/{}{ask}", parts.join("/")))
}

/// These hold no words for people.
const SILENT: [&str; 7] = ["script", "style", "template", "svg", "iframe", "select", "textarea"];
/// These begin a new line.
const LINES: [&str; 35] = [
    "p", "div", "section", "article", "header", "footer", "main", "nav", "aside", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "li", "table", "tr", "br", "hr",
    "blockquote", "pre", "form", "figure", "figcaption", "dl", "dt", "dd", "address", "details", "summary", "button", "title",
];

/// The words and links of a page. Every text gives an answer, because pages are often wrong.
fn read_html(url: &str, html: &str) -> Seen {
    let small = html.to_ascii_lowercase(); // the same places as in `html`
    let (mut text, mut title, mut base) = (String::new(), String::new(), url.to_string());
    let mut links: Vec<(String, String)> = vec![];
    // The open link: where it leads, where its words begin, and a name for people who can't see.
    let mut open: Option<(String, usize, String)> = None;
    let mut heading = None;
    let mut at = 0;
    while at < html.len() {
        let next = html[at..].find('<').map_or(html.len(), |n| at + n);
        text.extend(decode(&html[at..next]).chars().map(|c| if c.is_whitespace() || c.is_control() { ' ' } else { c }));
        if next == html.len() {
            break;
        }
        at = next + 1;
        if html[at..].starts_with("!--") {
            at = small[at..].find("-->").map_or(html.len(), |n| at + n + 3);
            continue;
        }
        let ends = html[at..].starts_with('/');
        if !html[at + usize::from(ends)..].starts_with(|c: char| c.is_ascii_alphabetic() || (!ends && "!?".contains(c))) {
            text.push('<');
            continue;
        }
        let start = at + usize::from(ends);
        let size = small[start..].find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(html.len() - start);
        let name = &small[start..start + size];
        let settings;
        (settings, at) = read_settings(html, start + size);
        let set = |want: &str| settings.iter().find(|s| s.0.eq_ignore_ascii_case(want)).map(|s| decode(s.1));
        if !ends && (SILENT.contains(&name) || name == "title") {
            let close = small[at..].find(&format!("</{name}")).map_or(html.len(), |n| at + n);
            // Drawings have titles, too. The first one is the title of the page.
            if name == "title" && title.is_empty() {
                title = clean(&decode(&html[at..close]));
            }
            at = close;
            continue;
        }
        if name == "a" {
            if let Some((to, from, other)) = open.take() {
                let words = clean(&text[from..]);
                let words = if words.is_empty() { other } else { words };
                if !words.is_empty() {
                    links.push((words.chars().take(80).collect(), to));
                }
            }
            if !ends && let Some(to) = set("href").and_then(|h| join(&base, &h)) {
                open = Some((to, text.len(), clean(&set("aria-label").or_else(|| set("title")).unwrap_or_default())));
            }
        }
        if name == "base" && let Some(b) = set("href").and_then(|h| join(url, &h)) {
            base = b;
        }
        if name == "h1" {
            heading.get_or_insert(text.len());
        }
        if LINES.contains(&name) {
            text.push('\n');
        }
        match name {
            "li" if !ends => text.push_str("- "),
            "td" | "th" => text.push(' '),
            _ => {}
        }
    }
    // The main heading comes after the menus. Without enough words after it, the page is unusual.
    let article = heading.map(|h| &text[h..]).filter(|t| t.trim().len() > 300).unwrap_or(&text);
    let lines: Vec<_> = article.lines().map(clean).filter(|l| !l.is_empty() && l != "-").collect();
    let mut names: Vec<String> = vec![];
    for (name, _) in &links {
        if names.len() < 80 && !names.contains(name) {
            names.push(name.clone());
        }
    }
    let text = lines.join("\n").chars().take(6000).collect();
    (Page { title, url: url.into(), text, fields: vec![], buttons: vec![], links: names, robot_check: false }, links)
}

/// The settings of a tag, such as href="...", and the place after the tag.
fn read_settings(html: &str, mut at: usize) -> (Vec<(&str, &str)>, usize) {
    let mut out = vec![];
    let find = |from: usize, end: &dyn Fn(char) -> bool| html[from..].find(end).map_or(html.len(), |n| from + n);
    loop {
        at = find(at, &|c| !(c.is_whitespace() || c == '/'));
        if at >= html.len() {
            return (out, at);
        }
        if html[at..].starts_with('>') {
            return (out, at + 1);
        }
        let first = at;
        // The first sign always belongs to the name, so this always moves on.
        let size = html[at..].chars().next().map_or(1, char::len_utf8);
        at = find(at + size, &|c| c.is_whitespace() || "=/>".contains(c));
        let name = &html[first..at];
        let after = find(at, &|c| !c.is_whitespace());
        if !html[after..].starts_with('=') {
            out.push((name, ""));
            continue;
        }
        let from = find(after + 1, &|c| !c.is_whitespace());
        let quote = html[from..].chars().next().filter(|c| "\"'".contains(*c));
        let (from, end) = match quote {
            Some(q) => (from + 1, find(from + 1, &|c| c == q)),
            None => (from, find(from, &|c| c.is_whitespace() || c == '>')),
        };
        out.push((name, &html[from..end]));
        at = (end + usize::from(quote.is_some())).min(html.len());
    }
}

/// "&amp;" is "&", "&#65;" is "A".
fn decode(text: &str) -> String {
    const NAMES: [(&str, &str); 25] = [
        ("amp", "&"), ("lt", "<"), ("gt", ">"), ("quot", "\""), ("apos", "'"), ("nbsp", " "), ("ndash", "–"), ("mdash", "—"), ("lsquo", "‘"), ("rsquo", "’"),
        ("ldquo", "“"), ("rdquo", "”"), ("hellip", "…"), ("copy", "©"), ("reg", "®"), ("trade", "™"), ("bull", "•"), ("middot", "·"), ("laquo", "«"), ("raquo", "»"),
        ("times", "×"), ("deg", "°"), ("euro", "€"), ("pound", "£"), ("rarr", "→"),
    ];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(n) = rest.find('&') {
        out.push_str(&rest[..n]);
        rest = &rest[n + 1..];
        let known = rest.bytes().take(10).position(|b| b == b';').and_then(|end| {
            let name = &rest[..end];
            let number = name.strip_prefix('#').and_then(|n| match n.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => n.parse().ok(),
            });
            let found = number.and_then(char::from_u32).map(String::from);
            Some((found.or_else(|| NAMES.iter().find(|x| x.0 == name).map(|x| x.1.into()))?, end))
        });
        match known {
            Some((sign, end)) => {
                out.push_str(&sign);
                rest = &rest[end + 1..];
            }
            None => out.push('&'),
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    #[test]
    fn a_page_becomes_words_and_links() {
        let html = "<!DOCTYPE html><html><head><TITLE>Tea &amp; Bread</TITLE><style>p{}</style><script>if (1<2) alert('no </p>')</script></head>\
            <body><!-- not <b>this</b> --><h1>Opening  hours</h1><p>9 to 5 &#8211; every\n day, 3 < 4</p><ul><li>Tea<li>Bread</ul>\
            <a class=x HREF='menu.html?a=1&amp;b=2'>The <b>menu</b></a> <a href=//other.org/x>Other</a><a href=\"javascript:bad()\">Bad</a>\
            <a href=\"/top\" aria-label=\"Home\"><svg><title>Drawing</title></svg></a><select><option>One</select>";
        let (page, links) = read_html("https://a.com/shop/index.html", html);
        assert_eq!(page.title, "Tea & Bread");
        assert_eq!(page.text, "Opening hours\n9 to 5 – every day, 3 < 4\n- Tea\n- Bread\nThe menu OtherBad");
        let want = [("The menu", "https://a.com/shop/menu.html?a=1&b=2"), ("Other", "https://other.org/x"), ("Home", "https://a.com/top")];
        assert_eq!(links, want.map(|(a, b)| (a.to_string(), b.to_string())));

        // The menu before a real article is left out. Its links still work.
        let (page, links) = read_html("https://a.com", &format!("<a href=/m>Menu</a><h1>Tea</h1><p>{}", "A drink. ".repeat(50)));
        assert!(page.text.starts_with("Tea\nA drink.") && links[0].0 == "Menu");
    }

    #[test]
    fn broken_pages_do_no_harm() {
        let html = "<a href=\"é&#0;&#xD800;&bad;\" x=>ü</a><p a='<b>\"</p><!-- é";
        for (n, _) in html.char_indices() {
            read_html("https://a.com", &html[n..]);
            read_html("https://a.com", &html[..n]);
        }
        // Much of the same must not take for ever.
        for piece in ["<", "<a ", "<a href=\"", "<!--", "&", "<svg>", "<li><a href=x>y", "<title>"] {
            read_html("https://a.com", &piece.repeat(200_000 / piece.len()));
        }
    }

    #[test]
    fn links_lead_where_a_browser_goes() {
        let base = "https://a.com/x/y/z?q=/1/2";
        for (to, want) in [
            ("b", Some("https://a.com/x/y/b")),
            ("../b?c=../d", Some("https://a.com/x/b?c=../d")),
            ("../../../..", Some("https://a.com/")),
            ("?p=2", Some("https://a.com/x/y/z?p=2")),
            ("/ä b#c", Some("https://a.com/%C3%A4%20b")),
            ("HTTPS://b.org", Some("HTTPS://b.org")),
            ("#top", None),
            ("mailto:asha@example.org", None),
            ("file:///etc/passwd", None),
        ] {
            assert_eq!(join(base, to).as_deref(), want, "{to}");
        }
        assert_eq!(join("https://a.com", "b").as_deref(), Some("https://a.com/b"));
    }

    /// A website on this computer that gives this answer to everything.
    fn website(answer: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let lines = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty());
                assert!(!lines.collect::<String>().to_lowercase().contains("cookie"));
                let _ = s.write_all(answer.as_bytes());
            }
        });
        url
    }

    #[test]
    fn it_says_what_it_can_not_show() {
        for (answer, want) in [
            ("HTTP/1.1 404 No\r\nContent-Length: 0\r\n\r\n", "does not exist"),
            ("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 0\r\n\r\n", "image/png"),
            ("HTTP/1.1 403 No\r\nCf-Mitigated: challenge\r\nContent-Length: 0\r\n\r\n", "human"),
            ("HTTP/1.1 302 Go\r\nLocation: http://192.168.0.1/\r\nSet-Cookie: a=b\r\nContent-Length: 0\r\n\r\n", "home network. I left"),
            ("HTTP/1.1 302 Go\r\nLocation: /again\r\nSet-Cookie: a=b\r\nContent-Length: 0\r\n\r\n", "circles"),
            ("HTTP/1.1 302 Go\r\nLocation: file:///etc/passwd\r\nContent-Length: 0\r\n\r\n", "can't open"),
        ] {
            let e = fetch(&website(answer)).unwrap_err();
            assert!(e.contains(want), "{want}: {e}");
        }
        let (page, _) = fetch(&website("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=ISO-8859-1\r\nConnection: close\r\n\r\n<p>Hi<p>there")).unwrap();
        assert_eq!(page.text, "Hi\nthere");
    }
}
