//! Reading a creator list that someone else made: CSV or JSON in, clean rows out. No database here.

use std::collections::HashMap;

use serde_json::Value;

/// What a column can hold.
pub const FIELDS: [&str; 15] = [
    "name",
    "instagram",
    "instagram_followers",
    "youtube",
    "youtube_followers",
    "facebook",
    "facebook_followers",
    "city",
    "state",
    "pin_code",
    "languages",
    "niches",
    "phone",
    "email",
    "rate",
];

/// Usual names for each field, lowercase with everything but letters and digits removed.
const ALIASES: [(&str, &[&str]); 15] = [
    (
        "name",
        &[
            "name",
            "creatorname",
            "displayname",
            "fullname",
            "creator",
            "influencername",
        ],
    ),
    (
        "instagram",
        &[
            "instagram",
            "instahandle",
            "instagramhandle",
            "igurl",
            "ig",
            "handle",
            "username",
            "instagramurl",
            "instagramlink",
            "instaid",
            "insta",
        ],
    ),
    (
        "instagram_followers",
        &[
            "followers",
            "igfollowers",
            "instagramfollowers",
            "followercount",
            "instafollowers",
        ],
    ),
    (
        "youtube",
        &[
            "youtube",
            "ytchannel",
            "youtubechannel",
            "youtubeurl",
            "youtubehandle",
            "youtubelink",
            "yt",
        ],
    ),
    (
        "youtube_followers",
        &[
            "subscribers",
            "youtubesubscribers",
            "youtubefollowers",
            "ytsubscribers",
            "subs",
        ],
    ),
    (
        "facebook",
        &[
            "facebook",
            "facebookurl",
            "facebookpage",
            "fb",
            "facebookhandle",
            "fbpage",
        ],
    ),
    ("facebook_followers", &["facebookfollowers", "fbfollowers"]),
    ("city", &["city", "location", "town", "primarycity"]),
    ("state", &["state", "region"]),
    ("pin_code", &["pincode", "pin", "zip", "postalcode"]),
    ("languages", &["language", "languages", "lang"]),
    (
        "niches",
        &["category", "niche", "genre", "niches", "categories"],
    ),
    (
        "phone",
        &[
            "phone",
            "mobile",
            "whatsapp",
            "phonenumber",
            "mobilenumber",
            "whatsappnumber",
            "contactnumber",
        ],
    ),
    ("email", &["email", "emailid", "emailaddress", "mail"]),
    (
        "rate",
        &["price", "rate", "commercials", "rates", "cost", "charges"],
    ),
];

const LANGUAGES: [(&str, &str); 17] = [
    ("hindi", "hi"),
    ("english", "en"),
    ("marathi", "mr"),
    ("bengali", "bn"),
    ("bangla", "bn"),
    ("tamil", "ta"),
    ("telugu", "te"),
    ("kannada", "kn"),
    ("malayalam", "ml"),
    ("gujarati", "gu"),
    ("punjabi", "pa"),
    ("urdu", "ur"),
    ("odia", "or"),
    ("assamese", "as"),
    ("bhojpuri", "bho"),
    ("konkani", "kok"),
    ("nepali", "ne"),
];

/// shortcut: a fixed list of niches; move it to configuration once the owner's own categories are known.
const NICHES: [(&str, &[&str]); 19] = [
    ("automotive", &["auto", "cars", "bikes"]),
    ("beauty", &["makeup", "skincare", "cosmetics", "grooming"]),
    ("business", &["startup", "entrepreneurship", "marketing"]),
    ("comedy", &["humor", "humour", "memes"]),
    ("education", &["learning", "study", "edtech"]),
    ("entertainment", &["movies", "films", "bollywood", "acting"]),
    ("fashion", &["style", "clothing", "apparel"]),
    (
        "finance",
        &["money", "investing", "personalfinance", "stocks"],
    ),
    ("fitness", &["gym", "yoga", "workout"]),
    (
        "food",
        &["cooking", "recipes", "foodblogger", "foodie", "restaurants"],
    ),
    ("gaming", &["games", "esports"]),
    ("health", &["wellness", "nutrition"]),
    ("home", &["homedecor", "decor", "interiors", "diy"]),
    ("lifestyle", &["vlog", "vlogs", "vlogging", "dailylife"]),
    ("music", &["singing", "dance", "dancing"]),
    ("parenting", &["family", "mom", "kids", "momblogger"]),
    ("sports", &["cricket", "football"]),
    ("tech", &["technology", "gadgets", "software", "ai"]),
    ("travel", &["tourism", "traveller", "travelling"]),
];

const CITIES: [(&str, &str); 10] = [
    ("bombay", "Mumbai"),
    ("bangalore", "Bengaluru"),
    ("calcutta", "Kolkata"),
    ("madras", "Chennai"),
    ("poona", "Pune"),
    ("gurgaon", "Gurugram"),
    ("new delhi", "Delhi"),
    ("baroda", "Vadodara"),
    ("trivandrum", "Thiruvananthapuram"),
    ("cochin", "Kochi"),
];

pub struct Table {
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub const MAX_ROWS: usize = 10_000;
/// A narrow limit on purpose: every row is filled up to the width of the heading.
const MAX_COLUMNS: usize = 100;

fn too_many_rows() -> String {
    format!("this file has more than {MAX_ROWS} rows; split it into smaller files")
}

fn too_wide() -> String {
    format!("this file has more than {MAX_COLUMNS} columns; keep the ones about the creators")
}

pub fn read(text: &str) -> Result<Table, String> {
    let text = text.trim_start_matches('\u{feff}');
    let t = if text.trim_start().starts_with(['[', '{']) {
        json(text)?
    } else {
        csv(text)?
    };
    if t.rows.is_empty() {
        return Err("the file has no rows under its heading".into());
    }
    Ok(t)
}

fn json(text: &str) -> Result<Table, String> {
    // Counted before parsing: an empty object is 2 bytes in the file and hundreds in memory.
    let count = |b: &[u8]| text.bytes().filter(|c| b.contains(c)).count();
    if count(b"{") > 2 * MAX_ROWS || count(b",[") > MAX_ROWS * MAX_COLUMNS {
        return Err(too_many_rows());
    }
    let v: Vec<serde_json::Map<String, Value>> = serde_json::from_str(text)
        .map_err(|_| "a JSON file must hold a list of creators, each one an object".to_string())?;
    if v.len() > MAX_ROWS {
        return Err(too_many_rows());
    }
    let mut header: Vec<String> = vec![];
    for k in v.iter().flat_map(|o| o.keys()) {
        if !header.contains(k) {
            if header.len() == MAX_COLUMNS {
                return Err(too_wide());
            }
            header.push(k.clone());
        }
    }
    let cell = |v: Option<&Value>| match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| x.as_str().map_or(x.to_string(), str::to_string))
            .collect::<Vec<_>>()
            .join(","),
        Some(x) => x.to_string(),
    };
    let rows = v
        .iter()
        .map(|o| header.iter().map(|k| cell(o.get(k))).collect())
        .collect();
    Ok(Table { header, rows })
}

fn csv(text: &str) -> Result<Table, String> {
    // Spreadsheets in some regions separate with semicolons or tabs.
    let first = text.lines().next().unwrap_or("");
    let sep = [',', ';', '\t']
        .into_iter()
        .max_by_key(|s| (first.matches(*s).count(), *s == ','))
        .unwrap_or(',');
    let (mut rows, mut row, mut cell, mut quoted) =
        (Vec::<Vec<String>>::new(), vec![], String::new(), false);
    let blank = |r: &[String]| r.iter().all(|c| c.trim().is_empty());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if cell.trim().is_empty() => {
                cell.clear();
                quoted = true;
            }
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                let row = std::mem::take(&mut row);
                if !blank(&row) {
                    rows.push(row);
                }
                // One more than the limit, for the heading.
                if rows.len() > MAX_ROWS + 1 {
                    return Err(too_many_rows());
                }
            }
            '\r' if !quoted => {}
            c if c == sep && !quoted => {
                row.push(std::mem::take(&mut cell));
                if row.len() >= MAX_COLUMNS {
                    return Err(too_wide());
                }
            }
            c => cell.push(c),
        }
    }
    if quoted {
        return Err("a quote is opened and never closed, so the rows cannot be told apart".into());
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        if !blank(&row) {
            rows.push(row);
        }
    }
    if rows.len() > MAX_ROWS + 1 {
        return Err(too_many_rows());
    }
    if rows.is_empty() {
        return Err("the file is empty".into());
    }
    let header: Vec<String> = rows
        .remove(0)
        .iter()
        .map(|h| h.trim().to_string())
        .collect();
    for r in &mut rows {
        r.resize(header.len(), String::new());
    }
    Ok(Table { header, rows })
}

/// Column index to field, for the column names we know. Each field is used once.
pub fn guess(header: &[String]) -> HashMap<usize, &'static str> {
    let mut out: HashMap<usize, &'static str> = HashMap::new();
    for (field, names) in ALIASES {
        if let Some(i) = header
            .iter()
            .position(|h| names.contains(&squash(h).as_str()))
        {
            out.entry(i).or_insert(field);
        }
    }
    out
}

#[derive(Debug, Default, PartialEq)]
pub struct Row {
    pub name: String,
    /// platform, handle, followers
    pub accounts: Vec<(&'static str, String, Option<i64>)>,
    pub city: Option<String>,
    pub state: Option<String>,
    pub pin_code: Option<String>,
    pub languages: Vec<String>,
    pub niches: Vec<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub rate_text: Option<String>,
    pub rate: Option<(i64, i64)>,
    /// Values that were left out, by field. Never the value itself: it may be personal data.
    pub notes: Vec<String>,
}

/// `Err` is why the row cannot be used at all.
pub fn clean(cells: &[String], columns: &HashMap<usize, String>) -> Result<Row, String> {
    let get = |f: &str| {
        columns
            .iter()
            .find(|(_, c)| *c == f)
            .and_then(|(i, _)| cells.get(*i))
            .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|s| {
                !s.is_empty()
                    && !["-", "na", "n/a", "nil", "none", "null"]
                        .contains(&s.to_lowercase().as_str())
            })
    };
    let mut r = Row {
        name: get("name")
            .ok_or("no name")?
            .chars()
            .filter(|c| !c.is_control())
            .take(120)
            .collect(),
        ..Row::default()
    };
    for (p, count) in [
        ("instagram", "instagram_followers"),
        ("youtube", "youtube_followers"),
        ("facebook", "facebook_followers"),
    ] {
        let Some(raw) = get(p) else { continue };
        let Some(h) = handle(p, &raw) else {
            r.notes.push(format!("{p} name not understood"));
            continue;
        };
        let n = get(count).and_then(|v| {
            let n = number(&v);
            if n.is_none() {
                r.notes
                    .push(format!("{} not understood", count.replace('_', " ")));
            }
            n
        });
        r.accounts.push((p, h, n));
    }
    let mut note = |field: &str, found: bool| {
        if !found {
            r.notes.push(format!("{field} not understood"));
        }
    };
    if let Some(v) = get("phone") {
        r.phone = phone(&v);
        note("phone", r.phone.is_some());
    }
    if let Some(v) = get("email") {
        r.email = email(&v);
        note("email", r.email.is_some());
    }
    if let Some(v) = get("pin_code") {
        let d = v.replace(' ', "");
        r.pin_code = (d.len() == 6 && d.bytes().all(|b| b.is_ascii_digit()) && !d.starts_with('0'))
            .then_some(d);
        note("PIN code", r.pin_code.is_some());
    }
    if let Some(v) = get("rate") {
        r.rate = rate(&v);
        note("rate", r.rate.is_some());
        r.rate_text = r.rate.map(|_| v.chars().take(80).collect());
    }
    for v in list(get("languages")) {
        match language(&v) {
            Some(codes) => codes.iter().for_each(|c| push(&mut r.languages, c)),
            None => note("a language", false),
        }
    }
    for v in list(get("niches")) {
        let s = squash(&v);
        match NICHES
            .iter()
            .find(|(n, also)| *n == s || also.contains(&s.as_str()))
        {
            Some((n, _)) => push(&mut r.niches, n),
            None => note("a category", false),
        }
    }
    r.city = get("city").map(|v| {
        let v: String = v
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .chars()
            .take(60)
            .collect();
        let l = v.to_lowercase();
        CITIES
            .iter()
            .find(|(old, _)| *old == l)
            .map_or_else(|| title(&v), |(_, new)| new.to_string())
    });
    r.state = get("state").map(|v| title(&v.chars().take(60).collect::<String>()));
    r.notes.dedup();
    if r.accounts.is_empty() && r.phone.is_none() && r.email.is_none() {
        return Err(
            "no usable account, phone or email, so this creator could not be told apart later"
                .into(),
        );
    }
    Ok(r)
}

fn push(to: &mut Vec<String>, v: &str) {
    if !to.iter().any(|x| x == v) {
        to.push(v.to_string());
    }
}

fn list(v: Option<String>) -> Vec<String> {
    v.unwrap_or_default()
        .split([',', ';', '/', '|', '&', '+'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn title(v: &str) -> String {
    v.split(' ')
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or(String::new(), |f| {
                f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn language(v: &str) -> Option<Vec<&'static str>> {
    let s = squash(v);
    if s == "hinglish" {
        return Some(vec!["hi", "en"]);
    }
    LANGUAGES
        .iter()
        .find(|(name, code)| *name == s || *code == s)
        .map(|(_, code)| vec![*code])
}

/// An account name from "@name", "name" or a link to the account.
pub fn handle(platform: &str, raw: &str) -> Option<String> {
    let raw = raw.trim();
    let lower = raw.to_lowercase();
    let h = if lower.contains("://") || lower.starts_with("www.") || lower.contains(".com/") {
        let rest = raw.split_once("://").map_or(raw, |(_, r)| r);
        let (host, path) = rest.split_once('/')?;
        if !host
            .to_lowercase()
            .trim_end_matches(".com")
            .ends_with(platform)
        {
            return None; // a link to somewhere else
        }
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let mut parts = path.split(['/', '#']).filter(|p| !p.is_empty());
        match parts.next()? {
            "channel" | "c" | "user" if platform == "youtube" => parts.next()?,
            "profile.php" => query.split('&').find_map(|q| q.strip_prefix("id="))?,
            "p" | "reel" | "reels" | "explore" | "watch" | "shorts" | "playlist" => return None, // a post, not a person
            p => p,
        }
    } else {
        raw
    };
    let h = h.trim().trim_start_matches('@');
    let ok = (1..=60).contains(&h.len())
        && h.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    // YouTube channel IDs are the one kind of name where capitals matter.
    let id = platform == "youtube" && h.len() == 24 && h.starts_with("UC");
    ok.then(|| if id { h.to_string() } else { h.to_lowercase() })
}

/// 1200, "1,20,000", "12.5K", "1.2M", "2 lakh".
pub fn number(v: &str) -> Option<i64> {
    let v = v.to_lowercase().replace([',', ' ', '+'], "");
    let end = v
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(v.len());
    let by = match &v[end..] {
        "" => 1.0,
        "k" => 1e3,
        "l" | "lakh" | "lakhs" | "lac" => 1e5,
        "m" | "mn" => 1e6,
        _ => return None,
    };
    let n: f64 = v[..end].parse().ok()?;
    let n = (n * by).round();
    (0.0..1e10).contains(&n).then_some(n as i64)
}

/// The phone number with its country code. Ten digits are taken as Indian.
pub fn phone(v: &str) -> Option<String> {
    if !v
        .chars()
        .all(|c| c.is_ascii_digit() || " +-().".contains(c))
    {
        return None;
    }
    let d: String = v.chars().filter(char::is_ascii_digit).collect();
    let local = |d: &str| d.len() == 10 && d.starts_with(['6', '7', '8', '9']);
    if local(&d) {
        Some(format!("+91{d}"))
    } else if d.len() == 11 && d.starts_with('0') && local(&d[1..]) {
        Some(format!("+91{}", &d[1..]))
    } else if (d.len() == 12 && d.starts_with("91") && local(&d[2..]))
        || (v.trim().starts_with('+') && !d.starts_with("91") && (8..=15).contains(&d.len()))
    {
        Some(format!("+{d}"))
    } else {
        None
    }
}

pub fn email(v: &str) -> Option<String> {
    let v = v.trim().to_lowercase();
    let (name, host) = v.split_once('@')?;
    let ok = !name.is_empty()
        && v.len() <= 254
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains('@')
        && !v.contains(|c: char| c.is_whitespace() || c.is_control() || "<>,;\"()".contains(c));
    ok.then_some(v)
}

/// Lowest and highest price in paise: "5000", "₹5,000 - 8,000", "5k to 8k".
pub fn rate(v: &str) -> Option<(i64, i64)> {
    let v = v
        .to_lowercase()
        .replace('₹', "")
        .replace("rs.", "")
        .replace("inr", "")
        .replace("rs", "")
        .replace("/-", "")
        .replace(" to ", "-")
        .replace('–', "-");
    let n: Vec<i64> = v
        .split('-')
        .map(|p| number(p.trim()))
        .collect::<Option<_>>()?;
    match n[..] {
        [a] => Some((a * 100, a * 100)),
        [a, b] if a <= b => Some((a * 100, b * 100)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_huge_table_is_refused_while_it_is_read() {
        let refused = |text: &str, why: &str| {
            let e = read(text).err().expect("refused");
            assert!(e.contains(why), "{e}");
        };
        refused(&format!("{}\na\n", ",".repeat(1_000)), "columns");
        refused(&format!("name\n{}", "a\n".repeat(MAX_ROWS + 1)), "rows");
        let wide: String = (0..MAX_COLUMNS).map(|i| format!("\"k{i}\":1,")).collect();
        refused(&format!("[{{{wide}\"z\":1}}]"), "columns");
        refused(&format!("[{}{{}}]", "{},".repeat(MAX_ROWS)), "rows");
        refused(&format!("[{}0]", "0,".repeat(2_000_000)), "rows");
        let most = format!("name{}\n{}", ",x".repeat(99), "a\n\n".repeat(MAX_ROWS));
        let t = read(&most).unwrap();
        assert_eq!((t.header.len(), t.rows.len()), (100, MAX_ROWS));
    }

    #[test]
    fn handles_come_from_names_and_links() {
        for (p, raw, want) in [
            ("instagram", "@Priya.Cooks", Some("priya.cooks")),
            (
                "instagram",
                "https://www.instagram.com/Priya.Cooks/?igsh=abc",
                Some("priya.cooks"),
            ),
            ("instagram", "instagram.com/priya", Some("priya")),
            ("instagram", "https://www.instagram.com/reel/Cabc123/", None),
            ("instagram", "https://youtube.com/@priya", None),
            ("instagram", "priya sharma", None),
            (
                "youtube",
                "https://youtube.com/@PriyaCooks",
                Some("priyacooks"),
            ),
            (
                "youtube",
                "https://www.youtube.com/channel/UCabcdefghijklmnopqrstuV/videos",
                Some("UCabcdefghijklmnopqrstuV"),
            ),
            ("youtube", "https://youtube.com/watch?v=abc", None),
            (
                "facebook",
                "https://facebook.com/profile.php?id=1234",
                Some("1234"),
            ),
        ] {
            assert_eq!(handle(p, raw).as_deref(), want, "{raw}");
        }
    }

    #[test]
    fn numbers_phones_and_prices() {
        assert_eq!(number("1,20,000"), Some(120_000));
        assert_eq!(number("12.5K"), Some(12_500));
        assert_eq!(number("2 lakh"), Some(200_000));
        assert_eq!(number("many"), None);
        assert_eq!(phone("98765 43210").as_deref(), Some("+919876543210"));
        assert_eq!(phone("09876543210").as_deref(), Some("+919876543210"));
        assert_eq!(phone("+91-98765-43210").as_deref(), Some("+919876543210"));
        assert_eq!(phone("9.87654E+09"), None); // what Excel makes of a phone number
        assert_eq!(phone("12345"), None);
        assert_eq!(rate("₹5,000 - 8,000"), Some((500_000, 800_000)));
        assert_eq!(rate("5k to 8k"), Some((500_000, 800_000)));
        assert_eq!(rate("8000-5000"), None);
        assert_eq!(rate("on request"), None);
    }

    #[test]
    fn a_csv_with_quotes_semicolons_and_a_bom() {
        let t = read("\u{feff}Name;City\r\n\"Asha; \"\"AK\"\"\";Pune\r\n\r\nRavi").unwrap();
        assert_eq!(t.header, ["Name", "City"]);
        assert_eq!(t.rows, [["Asha; \"AK\"", "Pune"], ["Ravi", ""]]);
        assert!(read("Name\n\"Asha").is_err());
        assert!(read("Name,City\n").is_err());
        assert_eq!(
            read(r#"[{"name":"Asha","languages":["hi","en"],"followers":1200}]"#)
                .unwrap()
                .rows[0]
                .len(),
            3
        );
    }

    #[test]
    fn a_bad_optional_value_is_noted_and_the_row_kept() {
        let t = read("creator_name,insta_handle,followers,City,language,category,mobile,PIN code\nAsha,@asha,12.5k,bombay,Hinglish/Klingon,Skincare,123,4001").unwrap();
        let cols = guess(&t.header)
            .into_iter()
            .map(|(i, f)| (i, f.to_string()))
            .collect();
        let r = clean(&t.rows[0], &cols).unwrap();
        assert_eq!(
            r.accounts,
            [("instagram", "asha".to_string(), Some(12_500))]
        );
        assert_eq!(
            (r.city.as_deref(), r.languages.join(), r.niches.join()),
            (Some("Mumbai"), "hi,en".into(), "beauty".into())
        );
        assert_eq!(
            r.notes,
            [
                "phone not understood",
                "PIN code not understood",
                "a language not understood"
            ]
        );
        assert!(clean(&["Asha".into(), "".into()], &cols).is_err());
        assert!(clean(&["".into(), "@asha".into()], &cols).is_err());
    }

    trait Join {
        fn join(&self) -> String;
    }
    impl Join for Vec<String> {
        fn join(&self) -> String {
            self[..].join(",")
        }
    }
}
