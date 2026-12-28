//! Safe Goal-Driven Headless Browser Agent (`Goal -> Navigate -> Observe -> Act -> Done`)
//!
//! Pure-safe-Rust (`#![forbid(unsafe_code)]`) lightweight web navigation agent designed for
//! fetching public Malaysian archival pages (e.g., `arkib.gov.my`, `dbp.gov.my`, `ms.wikipedia.org`)
//! with strict SSRF protection, domain allowlisting, bounded step budgets (`max_steps <= 10`),
//! and full step-by-step audit tracing. Exposed via `POST /v1/browser-agent/run`.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
pub struct BrowserAgentRequest {
    pub goal: String,
    pub start_url: String,
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    #[serde(default = "default_max_steps")]
    pub max_steps: usize,
}

fn default_max_steps() -> usize {
    4
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BrowserAction {
    Navigate { url: String },
    FollowLink { label: String, url: String },
    Done { reason: String },
    Blocked { reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserStepTrace {
    pub step: usize,
    pub url: String,
    pub title: String,
    pub status_code: u16,
    pub relevance_score: f64,
    pub links_found: usize,
    pub snippet: String,
    pub action: BrowserAction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserAgentResult {
    pub status: String, // "done" | "max_steps_reached" | "blocked" | "error"
    pub goal: String,
    pub visited_urls: Vec<String>,
    pub best_url: String,
    pub best_title: String,
    pub extracted_summary: String,
    pub steps: Vec<BrowserStepTrace>,
}

/// Extract host (lowercase, without port) from an `http://` or `https://` URL.
pub fn extract_url_host(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    if host_port.starts_with('[') {
        // IPv6 literal like [::1]:8080
        let end = host_port.find(']')?;
        return Some(host_port[1..end].to_ascii_lowercase());
    }
    let host = host_port.split(':').next()?.trim().to_ascii_lowercase();
    if host.is_empty() { None } else { Some(host) }
}

/// Strict SSRF & scheme guard: blocks `file://`, loopback, RFC1918 private IPs, and link-local hosts.
pub fn validate_browser_url(url: &str, allowed_domains: &[String]) -> Result<String, String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return Err("Only http:// and https:// URLs are permitted".into());
    }
    let host = extract_url_host(trimmed).ok_or_else(|| "Invalid URL host".to_string())?;

    let is_private_or_loopback = host == "localhost"
        || host.ends_with(".localhost")
        || host == "::1"
        || host.starts_with("127.")
        || host.starts_with("10.")
        || host.starts_with("169.254.")
        || host.starts_with("192.168.")
        || host == "0.0.0.0"
        || (host.starts_with("172.") && {
            host.split('.')
                .nth(1)
                .and_then(|oct| oct.parse::<u8>().ok())
                .is_some_and(|n| (16..=31).contains(&n))
        });

    if is_private_or_loopback {
        return Err(format!("SSRF guard blocked private/loopback host '{host}'"));
    }

    if !allowed_domains.is_empty() {
        let allowed = allowed_domains.iter().any(|d| {
            let dl = d.trim().to_ascii_lowercase();
            !dl.is_empty() && (host == dl || host.ends_with(&format!(".{dl}")))
        });
        if !allowed {
            return Err(format!(
                "Host '{host}' is outside allowed_domains ({allowed_domains:?})"
            ));
        }
    }
    Ok(host)
}

fn title_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").expect("valid title regex"))
}

fn script_style_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?is)<(script|style|noscript)[^>]*>.*?</(script|style|noscript)>")
            .expect("valid strip regex")
    })
}

fn tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<[^>]+>").expect("valid tag regex"))
}

fn link_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?is)<a\s+[^>]*href\s*=\s*["']([^"']+)["'][^>]*>(.*?)</a>"#)
            .expect("valid link regex")
    })
}

/// Resolve a relative href against a base `http(s)://` URL.
pub fn resolve_href(base_url: &str, href: &str) -> Option<String> {
    let h = href.trim();
    if h.is_empty()
        || h.starts_with('#')
        || h.starts_with("javascript:")
        || h.starts_with("mailto:")
    {
        return None;
    }
    if h.starts_with("http://") || h.starts_with("https://") {
        return Some(h.to_string());
    }
    let scheme = if base_url.starts_with("https://") {
        "https://"
    } else if base_url.starts_with("http://") {
        "http://"
    } else {
        return None;
    };
    let rest = &base_url[scheme.len()..];
    let authority = rest.split(['/', '?', '#']).next()?;
    if h.starts_with("//") {
        return Some(format!("{scheme}{}", h.trim_start_matches('/')));
    }
    if h.starts_with('/') {
        return Some(format!("{scheme}{authority}{h}"));
    }
    let path_part = rest.split(['?', '#']).next().unwrap_or(authority);
    let dir = match path_part.rfind('/') {
        Some(idx) if idx >= authority.len() => &path_part[..=idx],
        _ => return Some(format!("{scheme}{authority}/{h}")),
    };
    Some(format!("{scheme}{dir}{h}"))
}

/// Parse HTML into `(title, clean_text, links)` where each link is `(label, resolved_url)`.
pub fn observe_html_page(base_url: &str, html: &str) -> (String, String, Vec<(String, String)>) {
    let title = title_re()
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();

    let mut links = Vec::new();
    for cap in link_re().captures_iter(html) {
        let Some(href_m) = cap.get(1) else { continue };
        let Some(lbl_m) = cap.get(2) else { continue };
        let label = tag_re()
            .replace_all(lbl_m.as_str(), " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if label.is_empty() {
            continue;
        }
        if let Some(resolved) = resolve_href(base_url, href_m.as_str()) {
            links.push((label, resolved));
        }
    }

    let no_scripts = script_style_re().replace_all(html, " ");
    let plain = tag_re()
        .replace_all(&no_scripts, " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    (title, plain, links)
}

fn goal_keywords(goal: &str) -> Vec<String> {
    goal.to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric() && !('\u{0600}'..='\u{077F}').contains(&c))
        .filter(|w| w.len() >= 3)
        .map(str::to_string)
        .collect()
}

/// Score text relevance against goal keywords in `[0.0, 1.0]`.
pub fn score_goal_match(goal: &str, text: &str) -> f64 {
    let kws = goal_keywords(goal);
    if kws.is_empty() {
        return 0.0;
    }
    let hay = text.to_ascii_lowercase();
    let hits = kws.iter().filter(|kw| hay.contains(kw.as_str())).count();
    (hits as f64) / (kws.len() as f64)
}

/// Decide next browser action given current page observation and unvisited links.
pub fn decide_next_action(
    goal: &str,
    page_relevance: f64,
    links: &[(String, String)],
    visited: &HashSet<String>,
    allowed_domains: &[String],
    step: usize,
    max_steps: usize,
) -> BrowserAction {
    if page_relevance >= 0.70 {
        return BrowserAction::Done {
            reason: format!("Goal satisfied on current page (relevance={:.2})", page_relevance),
        };
    }
    if step >= max_steps {
        return BrowserAction::Done {
            reason: format!("Step budget reached ({step}/{max_steps})"),
        };
    }
    let mut best_link: Option<(f64, String, String)> = None;
    for (lbl, url) in links {
        if visited.contains(url) {
            continue;
        }
        if validate_browser_url(url, allowed_domains).is_err() {
            continue;
        }
        let sc = score_goal_match(goal, &format!("{lbl} {url}"));
        if sc > 0.0
            && best_link
                .as_ref()
                .is_none_or(|(b_sc, _, _)| sc > *b_sc)
        {
            best_link = Some((sc, lbl.clone(), url.clone()));
        }
    }
    if let Some((_, label, url)) = best_link {
        BrowserAction::FollowLink { label, url }
    } else {
        BrowserAction::Done {
            reason: "No higher-relevance allowed links remaining".into(),
        }
    }
}

/// Execute the bounded `Goal -> Navigate -> Observe -> Act -> Done` browser agent loop over HTTP.
pub async fn run_browser_agent(req: BrowserAgentRequest) -> BrowserAgentResult {
    let max_steps = req.max_steps.clamp(1, 10);
    let mut allowed_domains = req.allowed_domains.clone();
    if allowed_domains.is_empty()
        && let Some(start_host) = extract_url_host(&req.start_url)
    {
        allowed_domains.push(start_host);
    }

    if let Err(reason) = validate_browser_url(&req.start_url, &allowed_domains) {
        return BrowserAgentResult {
            status: "blocked".into(),
            goal: req.goal,
            visited_urls: Vec::new(),
            best_url: String::new(),
            best_title: String::new(),
            extracted_summary: reason.clone(),
            steps: vec![BrowserStepTrace {
                step: 0,
                url: req.start_url,
                title: String::new(),
                status_code: 0,
                relevance_score: 0.0,
                links_found: 0,
                snippet: String::new(),
                action: BrowserAction::Blocked { reason },
            }],
        };
    }

    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent("ArkibVision-BrowserAgent/2.0 (ANM Archival Research)")
        .build()
    else {
        return BrowserAgentResult {
            status: "error".into(),
            goal: req.goal,
            visited_urls: Vec::new(),
            best_url: String::new(),
            best_title: String::new(),
            extracted_summary: "Failed to initialize HTTP client".into(),
            steps: Vec::new(),
        };
    };

    let mut current_url = req.start_url.clone();
    let mut visited: HashSet<String> = HashSet::new();
    let mut visited_order: Vec<String> = Vec::new();
    let mut steps: Vec<BrowserStepTrace> = Vec::new();
    let mut best_score = -1.0f64;
    let mut best_url = String::new();
    let mut best_title = String::new();
    let mut best_summary = String::new();

    for step in 1..=max_steps {
        if let Err(reason) = validate_browser_url(&current_url, &allowed_domains) {
            steps.push(BrowserStepTrace {
                step,
                url: current_url.clone(),
                title: String::new(),
                status_code: 0,
                relevance_score: 0.0,
                links_found: 0,
                snippet: String::new(),
                action: BrowserAction::Blocked { reason },
            });
            break;
        }
        visited.insert(current_url.clone());
        visited_order.push(current_url.clone());

        let resp = match client.get(&current_url).send().await {
            Ok(r) => r,
            Err(e) => {
                steps.push(BrowserStepTrace {
                    step,
                    url: current_url.clone(),
                    title: String::new(),
                    status_code: 0,
                    relevance_score: 0.0,
                    links_found: 0,
                    snippet: format!("Fetch error: {e}"),
                    action: BrowserAction::Done {
                        reason: format!("HTTP fetch failed: {e}"),
                    },
                });
                break;
            }
        };
        let status_code = resp.status().as_u16();
        let html = resp.text().await.unwrap_or_default();
        let (title, plain, links) = observe_html_page(&current_url, &html);
        let rel = score_goal_match(&req.goal, &format!("{title} {plain}"));
        let snippet: String = plain.chars().take(360).collect();

        if rel > best_score {
            best_score = rel;
            best_url = current_url.clone();
            best_title = title.clone();
            best_summary = plain.chars().take(1200).collect();
        }

        let action = decide_next_action(
            &req.goal,
            rel,
            &links,
            &visited,
            &allowed_domains,
            step,
            max_steps,
        );

        let next_url = match &action {
            BrowserAction::FollowLink { url, .. } | BrowserAction::Navigate { url } => {
                Some(url.clone())
            }
            BrowserAction::Done { .. } | BrowserAction::Blocked { .. } => None,
        };

        steps.push(BrowserStepTrace {
            step,
            url: current_url.clone(),
            title,
            status_code,
            relevance_score: (rel * 1000.0).round() / 1000.0,
            links_found: links.len(),
            snippet,
            action,
        });

        match next_url {
            Some(u) => current_url = u,
            None => break,
        }
    }

    let final_status = if best_score >= 0.70 {
        "done"
    } else if steps.len() >= max_steps {
        "max_steps_reached"
    } else {
        "done"
    };

    BrowserAgentResult {
        status: final_status.into(),
        goal: req.goal,
        visited_urls: visited_order,
        best_url,
        best_title,
        extracted_summary: best_summary,
        steps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_browser_agent_goal_navigate_done_and_ssrf_guard() {
        // 1. SSRF guard blocks loopback, private RFC1918, metadata IP, and file://
        assert!(validate_browser_url("http://127.0.0.1:8005/health", &[]).is_err());
        assert!(validate_browser_url("http://localhost:3080/", &[]).is_err());
        assert!(validate_browser_url("http://169.254.169.254/latest/meta-data", &[]).is_err());
        assert!(validate_browser_url("http://192.168.1.1/admin", &[]).is_err());
        assert!(validate_browser_url("file:///etc/passwd", &[]).is_err());

        // 2. Domain allowlist permits public archive host & rejects external host
        let allow = vec!["arkib.gov.my".to_string()];
        assert!(validate_browser_url("https://www.arkib.gov.my/koleksi-jawi", &allow).is_ok());
        assert!(validate_browser_url("https://evil.example.com/phish", &allow).is_err());

        // 3. Observe + Decide multi-hop navigation: Landing page -> follows Jawi archive link -> Done
        let landing_html = r#"
            <html><head><title>Arkib Negara Portal</title></head>
            <body>
              <a href="/berita">Berita Terkini</a>
              <a href="/koleksi/manuskrip-jawi">Koleksi Manuskrip Jawi Lama</a>
            </body></html>
        "#;
        let (t1, p1, links1) = observe_html_page("https://www.arkib.gov.my/", landing_html);
        assert_eq!(t1, "Arkib Negara Portal");
        let mut visited = HashSet::new();
        visited.insert("https://www.arkib.gov.my/".to_string());
        let goal = "manuskrip jawi kemerdekaan 1957 perjanjian";
        let rel1 = score_goal_match(goal, &format!("{t1} {p1}"));
        let act1 = decide_next_action(
            goal,
            rel1,
            &links1,
            &visited,
            &allow,
            1,
            4,
        );
        assert_eq!(
            act1,
            BrowserAction::FollowLink {
                label: "Koleksi Manuskrip Jawi Lama".into(),
                url: "https://www.arkib.gov.my/koleksi/manuskrip-jawi".into(),
            }
        );

        // 4. Target page satisfies goal -> Done
        let target_html = r#"
            <html><head><title>Manuskrip Jawi Kemerdekaan 1957</title></head>
            <body>Koleksi manuskrip jawi lama berkaitan perjanjian sejarah kemerdekaan Tanah Melayu 1957.</body></html>
        "#;
        let (t2, p2, links2) =
            observe_html_page("https://www.arkib.gov.my/koleksi/manuskrip-jawi", target_html);
        visited.insert("https://www.arkib.gov.my/koleksi/manuskrip-jawi".to_string());
        let rel2 = score_goal_match(goal, &format!("{t2} {p2}"));
        let act2 = decide_next_action(
            goal,
            rel2,
            &links2,
            &visited,
            &allow,
            2,
            4,
        );
        assert!(matches!(act2, BrowserAction::Done { .. }));
    }
}
