//! Какой сервер за `base_url`: от этого зависят повторы, учёт usage в стриме и TLS.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use snapmatch_core::settings::ApiType;
use url::{Host, Url};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Anthropic,
    OpenRouter,
    OpenAi,
    Chutes,
    Ollama,
    LmStudio,
    OpenAiCompatibleLocal,
    OpenAiCompatible,
}

impl Provider {
    pub fn detect(base_url: &str, api_type: ApiType) -> Self {
        if api_type == ApiType::Anthropic {
            return Self::Anthropic;
        }
        let Ok(url) = parse_base_url(base_url) else {
            return Self::OpenAiCompatible;
        };
        let host = host_string(&url);
        let port = url.port();
        if host.contains("openrouter.ai") {
            Self::OpenRouter
        } else if host.contains("api.openai.com") {
            Self::OpenAi
        } else if host.contains("chutes.ai") {
            Self::Chutes
        } else if host == "localhost" && port == Some(11434) {
            Self::Ollama
        } else if (host == "127.0.0.1" || host == "localhost") && port == Some(1234) {
            Self::LmStudio
        } else if is_local(&url) {
            Self::OpenAiCompatibleLocal
        } else {
            Self::OpenAiCompatible
        }
    }

    /// Имя как в 1.0.x (`_detect_provider`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenRouter => "openrouter",
            Self::OpenAi => "openai",
            Self::Chutes => "chutes",
            Self::Ollama => "ollama",
            Self::LmStudio => "lmstudio",
            Self::OpenAiCompatibleLocal => "openai_compatible_local",
            Self::OpenAiCompatible => "openai_compatible",
        }
    }

    /// Присылает usage последним чанком стрима, если попросить `stream_options.include_usage`.
    pub fn streams_usage(self) -> bool {
        matches!(self, Self::OpenAi | Self::OpenRouter | Self::LmStudio)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadBaseUrl(pub String);

impl std::fmt::Display for BadBaseUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "некорректный base_url модели: {}", self.0)
    }
}

impl std::error::Error for BadBaseUrl {}

/// Только `http(s)://` с хостом.
pub fn parse_base_url(base_url: &str) -> Result<Url, BadBaseUrl> {
    let trimmed = base_url.trim();
    Url::parse(trimmed)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
        .ok_or_else(|| BadBaseUrl(base_url.to_owned()))
}

/// Локальный сервер (LM Studio, Ollama, своя машина в сети): ему можно по http.
pub fn is_local_url(base_url: &str) -> Result<bool, BadBaseUrl> {
    parse_base_url(base_url).map(|u| is_local(&u))
}

fn is_local(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => is_private_or_loopback(IpAddr::V4(ip)),
        Some(Host::Ipv6(ip)) => is_private_or_loopback(IpAddr::V6(ip)),
        None => false,
    }
}

fn host_string(url: &Url) -> String {
    match url.host() {
        Some(Host::Domain(d)) => d.to_lowercase(),
        Some(Host::Ipv4(ip)) => ip.to_string(),
        Some(Host::Ipv6(ip)) => ip.to_string(),
        None => String::new(),
    }
}

/// `is_loopback or is_private or is_unspecified` из модуля `ipaddress` Python 3.13+:
/// «не глобально доступные» сети из реестров IANA, кроме 100.64.0.0/10.
fn is_private_or_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4_private(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return v4_private(v4);
            }
            let s = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || (s[0] & 0xfe00) == 0xfc00 // fc00::/7
                || (s[0] & 0xffc0) == 0xfe80 // fe80::/10
                || (s[0] == 0x2001 && s[1] == 0x0db8) // 2001:db8::/32
                || (s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0) // 100::/64
                || (s[0] == 0x2001 && s[1] < 0x0200) // 2001::/23
                || (s[0] == 0x0064 && s[1] == 0xff9b && s[2] == 0x0001) // 64:ff9b:1::/48
                || s[0] == 0x2002 // 2002::/16
                || (s[0] & 0xfff0) == 0x3ff0 // 3fff::/20 (документация)
                || v6 == Ipv6Addr::UNSPECIFIED
        }
    }
}

fn v4_private(ip: Ipv4Addr) -> bool {
    let [a, b, c, d] = ip.octets();
    a == 0
        || a == 10
        || a == 127
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 0 && c == 0 && !(d == 9 || d == 10))
        || (a == 192 && b == 0 && c == 2)
        || (a == 192 && b == 168)
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
        || a >= 240
}
