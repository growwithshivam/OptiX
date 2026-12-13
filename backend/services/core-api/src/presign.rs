//! AWS SigV4 query-string presigning for short-lived preview, download and upload URLs.
//! Works against any S3-compatible endpoint (path-style addressing).

use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone)] // not Debug: it holds the secret key
pub struct S3Presigner {
    /// Browser-reachable endpoint, e.g. `http://127.0.0.1:8333` or `https://<acct>.r2.cloudflarestorage.com`.
    pub endpoint: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    pub region: String,
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    let mut m = HmacSha256::new_from_slice(key).expect("hmac accepts any key length");
    m.update(data.as_bytes());
    m.finalize().into_bytes().to_vec()
}

/// RFC 3986 encoding as required by SigV4 (unreserved chars kept; '/' kept when `keep_slash`).
pub fn uri_encode(s: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b'/' if keep_slash => out.push('/'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Presign one request. `query` adds response overrides; `headers` (lowercase names) must then be
/// sent exactly as signed. `host` and `path` are given explicitly so both path-style
/// and virtual-hosted style can be tested against AWS's published example.
#[allow(clippy::too_many_arguments)]
pub fn presign_raw(
    method: &str,
    query: &[(&'static str, String)],
    headers: &[(&'static str, String)],
    host: &str,
    path: &str,
    access_key: &str,
    secret_key: &str,
    region: &str,
    now: DateTime<Utc>,
    expires_secs: u32,
) -> String {
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date = now.format("%Y%m%d").to_string();
    let scope = format!("{date}/{region}/s3/aws4_request");
    let credential = format!("{access_key}/{scope}");
    let mut signed = vec![("host", host.to_string())];
    signed.extend_from_slice(headers);
    signed.sort_by(|a, b| a.0.cmp(b.0));
    let names = signed.iter().map(|h| h.0).collect::<Vec<_>>().join(";");
    let mut query = query.to_vec();
    query.extend([
        ("X-Amz-Algorithm", "AWS4-HMAC-SHA256".to_string()),
        ("X-Amz-Credential", credential),
        ("X-Amz-Date", amz_date.clone()),
        ("X-Amz-Expires", expires_secs.to_string()),
        ("X-Amz-SignedHeaders", names.clone()),
    ]);
    query.sort_by(|a, b| a.0.cmp(b.0));
    let canonical_query = query
        .iter()
        .map(|(k, v)| format!("{}={}", uri_encode(k, false), uri_encode(v, false)))
        .collect::<Vec<_>>()
        .join("&");
    let canonical_request = format!(
        "{method}\n{}\n{}\n{}\n{names}\nUNSIGNED-PAYLOAD",
        uri_encode(path, true),
        canonical_query,
        signed
            .iter()
            .map(|(k, v)| format!("{k}:{v}\n"))
            .collect::<String>()
    );
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex::encode(Sha256::digest(canonical_request.as_bytes()))
    );
    let k_date = hmac(format!("AWS4{secret_key}").as_bytes(), &date);
    let k_region = hmac(&k_date, region);
    let k_service = hmac(&k_region, "s3");
    let k_signing = hmac(&k_service, "aws4_request");
    let signature = hex::encode(hmac(&k_signing, &string_to_sign));
    format!(
        "{}?{}&X-Amz-Signature={}",
        uri_encode(path, true),
        canonical_query,
        signature
    )
}

impl S3Presigner {
    pub fn presign_get(&self, key: &str, now: DateTime<Utc>, expires_secs: u32) -> String {
        self.presign("GET", key, &[], &[], now, expires_secs)
    }

    pub fn presign(
        &self,
        method: &str,
        key: &str,
        query: &[(&'static str, String)],
        headers: &[(&'static str, String)],
        now: DateTime<Utc>,
        expires_secs: u32,
    ) -> String {
        let (scheme, host) = self
            .endpoint
            .split_once("://")
            .unwrap_or(("https", self.endpoint.as_str()));
        let host = host.trim_end_matches('/');
        let path = format!("/{}/{}", self.bucket, key);
        let pq = presign_raw(
            method,
            query,
            headers,
            host,
            &path,
            &self.access_key,
            &self.secret_key,
            &self.region,
            now,
            expires_secs,
        );
        format!("{scheme}://{host}{pq}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    /// AWS SigV4 documentation example ("Authenticating Requests: Using Query Parameters").
    #[test]
    fn matches_aws_published_example() {
        let now = Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap();
        let url = presign_raw(
            "GET",
            &[],
            &[],
            "examplebucket.s3.amazonaws.com",
            "/test.txt",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "us-east-1",
            now,
            86400,
        );
        assert!(
            url.ends_with(
                "X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"
            ),
            "{url}"
        );
        assert!(url.contains(
            "X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request"
        ));
    }

    #[test]
    fn path_style_url_and_encoding() {
        let p = S3Presigner {
            endpoint: "http://127.0.0.1:8333".into(),
            bucket: "b".into(),
            access_key: "ak".into(),
            secret_key: "sk".into(),
            region: "us-east-1".into(),
        };
        let u = p.presign_get("jobs/x y/v.mp4", Utc::now(), 300);
        assert!(u.starts_with("http://127.0.0.1:8333/b/jobs/x%20y/v.mp4?X-Amz-Algorithm="));
        assert!(u.contains("X-Amz-Expires=300"));
        assert_eq!(uri_encode("a/b+c=", true), "a/b%2Bc%3D");
    }
}
