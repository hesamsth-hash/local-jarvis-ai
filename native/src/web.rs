// The two internet tools: a web search and a weather report.
//
// Both need outbound HTTPS, which the brain client does not do — it speaks plain
// HTTP to a local model. Rather than add a TLS crate, the requests go through
// curl.exe, which ships with Windows 10 and later:
//
//   web search   api.duckduckgo.com (instant answer), then en.wikipedia.org
//   weather      geocoding-api.open-meteo.com and api.open-meteo.com
//
// No key is needed for any of them, and nothing but the words of the question is
// sent. DuckDuckGo's HTML pages answer bots with a puzzle, so the JSON instant
// answer is used instead; it covers facts, places, people and definitions, which
// is what a spoken question usually asks for. Without internet each tool says so.

use std::process::{Command, Stdio};

use serde_json::Value;

/// A GET through curl, with a browser user agent.
fn get(url: &str) -> Result<String, String> {
    let mut command = Command::new("curl.exe");
    command.args([
        "-sL",
        "--connect-timeout",
        "10",
        "--max-time",
        "25",
        "-A",
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
        url,
    ]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command
        .output()
        .map_err(|e| format!("curl is missing, so there is no web access ({e})."))?;
    if !output.status.success() {
        return Err(format!("Couldn't reach {url} — is the internet up?"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Percent-encode the words of a query for a URL.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.trim().as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn tidy(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// DuckDuckGo's instant answer: one paragraph, then a few related lines.
fn instant_answer(query: &str) -> Option<String> {
    let body = get(&format!(
        "https://api.duckduckgo.com/?q={}&format=json&no_html=1&skip_disambig=1",
        encode(query)
    ))
    .ok()?;
    let value: Value = serde_json::from_str(&body).ok()?;

    let mut out = String::new();
    let heading = value.get("Heading").and_then(Value::as_str).unwrap_or("");
    let abstract_text = value.get("AbstractText").and_then(Value::as_str).unwrap_or("");
    let abstract_url = value.get("AbstractURL").and_then(Value::as_str).unwrap_or("");

    if !abstract_text.is_empty() {
        if !heading.is_empty() {
            out.push_str(&format!("{heading}: "));
        }
        out.push_str(&tidy(abstract_text));
        if !abstract_url.is_empty() {
            out.push_str(&format!("\n{abstract_url}"));
        }
    }

    if let Some(topics) = value.get("RelatedTopics").and_then(Value::as_array) {
        let mut lines: Vec<String> = Vec::new();
        for topic in topics {
            let Some(text) = topic.get("Text").and_then(Value::as_str) else {
                continue;
            };
            let url = topic.get("FirstURL").and_then(Value::as_str).unwrap_or("");
            let short: String = tidy(text).chars().take(180).collect();
            if url.is_empty() {
                lines.push(format!("- {short}"));
            } else {
                lines.push(format!("- {short} ({url})"));
            }
            if lines.len() == 4 {
                break;
            }
        }
        if !lines.is_empty() {
            out.push_str("\nRelated:\n");
            out.push_str(&lines.join("\n"));
        }
    }

    if out.trim().is_empty() {
        None
    } else {
        Some(out.trim().to_string())
    }
}

/// Wikipedia search, used when the instant answer has nothing.
fn wikipedia(query: &str) -> String {
    let Ok(body) = get(&format!(
        "https://en.wikipedia.org/w/api.php?action=query&list=search&srsearch={}&format=json&srlimit=4",
        encode(query)
    )) else {
        return String::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&body) else {
        return String::new();
    };
    let Some(items) = value
        .get("query")
        .and_then(|q| q.get("search"))
        .and_then(Value::as_array)
    else {
        return String::new();
    };
    let mut lines: Vec<String> = Vec::new();
    for item in items {
        let Some(title) = item.get("title").and_then(Value::as_str) else {
            continue;
        };
        let raw = item.get("snippet").and_then(Value::as_str).unwrap_or("");
        let plain = raw.replace("<span class=\"searchmatch\">", "").replace("</span>", "");
        let short: String = tidy(&plain).chars().take(200).collect();
        lines.push(format!(
            "- {title}: {short}\n  https://en.wikipedia.org/wiki/{}",
            encode(&title.replace(' ', "_"))
        ));
    }
    if lines.is_empty() {
        String::new()
    } else {
        format!("Wikipedia results for \"{query}\":\n{}", lines.join("\n"))
    }
}

pub fn search(query: &str) -> Result<String, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("Usage: /search <words>".to_string());
    }
    if let Some(answer) = instant_answer(query) {
        return Ok(answer);
    }
    let wiki = wikipedia(query);
    if !wiki.is_empty() {
        return Ok(wiki);
    }
    Err("No answer found. The internet may be down, or the search service refused the request.".to_string())
}

/// Whole degrees, without the "-0" that rounding a value like -0.4 gives.
fn degrees(value: f64) -> f64 {
    let rounded = value.round();
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

fn weather_word(code: i64) -> &'static str {
    match code {
        0 => "clear sky",
        1 | 2 => "mostly clear",
        3 => "overcast",
        45 | 48 => "fog",
        51 | 53 | 55 | 56 | 57 => "drizzle",
        61 | 63 | 65 | 66 | 67 => "rain",
        71 | 73 | 75 | 77 => "snow",
        80 | 81 | 82 => "rain showers",
        85 | 86 => "snow showers",
        95 | 96 | 99 => "thunderstorm",
        _ => "unsettled",
    }
}

pub fn weather(place: &str) -> Result<String, String> {
    let place = place.trim();
    if place.is_empty() {
        return Err("Usage: /weather <city>".to_string());
    }
    let geo = get(&format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language=en&format=json",
        encode(place)
    ))?;
    let geo: Value =
        serde_json::from_str(&geo).map_err(|e| format!("Odd answer from the place lookup ({e})."))?;
    let Some(result) = geo
        .get("results")
        .and_then(Value::as_array)
        .and_then(|list| list.first())
    else {
        return Err(format!("I couldn't find a place called \"{place}\"."));
    };
    let name = result.get("name").and_then(Value::as_str).unwrap_or(place);
    let country = result.get("country").and_then(Value::as_str).unwrap_or("");
    let latitude = result.get("latitude").and_then(Value::as_f64).unwrap_or(0.0);
    let longitude = result.get("longitude").and_then(Value::as_f64).unwrap_or(0.0);

    let body = get(&format!(
        "https://api.open-meteo.com/v1/forecast?latitude={latitude}&longitude={longitude}\
         &current=temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,wind_speed_10m\
         &daily=temperature_2m_max,temperature_2m_min&forecast_days=1&timezone=auto"
    ))?;
    let body: Value = serde_json::from_str(&body)
        .map_err(|e| format!("Odd answer from the weather service ({e})."))?;
    let current = body.get("current").cloned().unwrap_or(Value::Null);
    let number = |value: &Value, key: &str| value.get(key).and_then(Value::as_f64);

    let temperature = number(&current, "temperature_2m");
    let feels = number(&current, "apparent_temperature");
    let humidity = number(&current, "relative_humidity_2m");
    let wind = number(&current, "wind_speed_10m");
    let code = current.get("weather_code").and_then(Value::as_i64).unwrap_or(-1);

    let daily = body.get("daily").cloned().unwrap_or(Value::Null);
    let high = daily
        .get("temperature_2m_max")
        .and_then(Value::as_array)
        .and_then(|list| list.first())
        .cloned()
        .and_then(|value| value.as_f64());
    let low = daily
        .get("temperature_2m_min")
        .and_then(Value::as_array)
        .and_then(|list| list.first())
        .cloned()
        .and_then(|value| value.as_f64());

    let mut out = name.to_string();
    if !country.is_empty() {
        out.push_str(&format!(", {country}"));
    }
    out.push_str(&format!(": {}", weather_word(code)));
    if let Some(value) = temperature {
        out.push_str(&format!(", {:.0} °C", degrees(value)));
    }
    if let Some(value) = feels {
        out.push_str(&format!(" (feels like {:.0} °C)", degrees(value)));
    }
    if let (Some(high), Some(low)) = (high, low) {
        out.push_str(&format!(
            "\nToday: {:.0} to {:.0} °C",
            degrees(low),
            degrees(high)
        ));
    }
    if let Some(value) = humidity {
        out.push_str(&format!(" · humidity {value:.0}%"));
    }
    if let Some(value) = wind {
        out.push_str(&format!(" · wind {value:.0} km/h"));
    }
    out.push_str("\nSource: open-meteo.com (no key needed)");
    Ok(out)
}
