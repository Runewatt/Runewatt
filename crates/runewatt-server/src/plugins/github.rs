//! Plugins installed straight from a GitHub repository's releases (docs/plugins.md, "Install
//! from GitHub"). The person types `owner/repo` or a release link; Runewatt reads the release
//! from GitHub's API, downloads its one `.rwp`, and checks the build attestation embedded in it
//! against that repository. The repository and workflow are remembered per plugin, so a later
//! release built anywhere else is refused.
//!
//! Private repositories need a GitHub sign-in: a token with read access to the repository's
//! contents, kept in the plugins folder (left out of backups) and sent only to GitHub's API.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// GitHub's REST API.
pub const API: &str = "https://api.github.com";
/// Where installs remember the repository each plugin came from (in the plugins folder).
pub const RECORDS_FILE: &str = "github.json";
/// Downloads waiting to be installed (in the plugins folder; left out of backups).
pub const DOWNLOADS_DIR: &str = "downloads";
/// Prefix of the package refs these installs use in `inspect`, `plan` and `install`.
pub const REF_PREFIX: &str = "github:";
/// The GitHub sign-in (in the plugins folder; left out of backups).
pub const AUTH_FILE: &str = "github-auth.json";
/// GitHub REST API version these calls are written against.
const API_VERSION: &str = "2022-11-28";

/// A repository, and the release tag if the link named one (else the latest release).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoRef {
    pub repo: String,
    pub tag: Option<String>,
}

fn name_ok(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn tag_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && !s.contains("..")
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
}

/// Parse what someone pasted: `owner/repo`, `github.com/owner/repo`, a repository link, or a
/// link to one of its releases (`/releases/tag/v1.2.0`, `/releases/latest`,
/// `/releases/download/v1.2.0/x.rwp`).
pub fn parse(input: &str) -> Result<RepoRef, String> {
    let bad = || format!("\"{}\" isn't a GitHub repository. Use owner/repo or a link to it.", input.trim());
    let mut s = input.trim().trim_end_matches('/');
    let had_scheme = s.starts_with("https://") || s.starts_with("http://");
    s = s.trim_start_matches("https://").trim_start_matches("http://");
    s = s.strip_prefix("www.").unwrap_or(s);
    match s.split_once('/') {
        Some((host, rest)) if host.eq_ignore_ascii_case("github.com") => s = rest,
        _ if had_scheme => return Err(bad()),
        _ => {}
    }
    let s = s.split(['?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = s.split('/').collect();
    let (owner, repo) = match parts.as_slice() {
        [o, r, ..] => (*o, r.strip_suffix(".git").unwrap_or(r)),
        _ => return Err(bad()),
    };
    if !name_ok(owner) || !name_ok(repo) {
        return Err(bad());
    }
    let tag = match &parts[2..] {
        ["releases", "tag" | "download", t, ..] => {
            if !tag_ok(t) {
                return Err(format!("\"{t}\" isn't a release tag Runewatt can read."));
            }
            Some((*t).to_string())
        }
        _ => None,
    };
    Ok(RepoRef { repo: format!("{owner}/{repo}"), tag })
}

/// The API address of the release.
pub fn release_url(api: &str, r: &RepoRef) -> String {
    match &r.tag {
        Some(t) => format!("{api}/repos/{}/releases/tags/{t}", r.repo),
        None => format!("{api}/repos/{}/releases/latest", r.repo),
    }
}

/// The parts of GitHub's repository object shown before an install: whether it's a fork (and
/// of what) and whether its owner archived it.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RepoInfo {
    #[serde(default)]
    pub fork: bool,
    #[serde(default)]
    pub parent: Option<Parent>,
    #[serde(default)]
    pub archived: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Parent {
    pub full_name: String,
}

pub fn repo_url(api: &str, repo: &str) -> String {
    format!("{api}/repos/{repo}")
}

/// The parts of GitHub's release object used here.
#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
    /// The API address of the file, which a token can download from a private repository.
    #[serde(default)]
    pub url: String,
}

/// The release's plugin package: exactly one `.rwp` file, downloaded from the repository itself.
pub fn pick_asset<'a>(api: &str, repo: &str, rel: &'a Release) -> Result<&'a Asset, String> {
    let rwp: Vec<&Asset> = rel.assets.iter().filter(|a| a.name.to_ascii_lowercase().ends_with(".rwp")).collect();
    let a = match rwp.as_slice() {
        [a] => *a,
        [] => {
            return Err(format!(
                "Release {} of github.com/{repo} has no .rwp file. Attach the package your build makes to the release.",
                rel.tag_name
            ));
        }
        more => {
            return Err(format!(
                "Release {} of github.com/{repo} has more than one .rwp file ({}). Keep one per release.",
                rel.tag_name,
                more.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
            ));
        }
    };
    // Release files live under the repository on github.com (a test server stands in for both).
    let base = if api == API { "https://github.com".to_string() } else { api.to_string() };
    let want = format!("{base}/{repo}/releases/download/").to_ascii_lowercase();
    if !a.browser_download_url.to_ascii_lowercase().starts_with(&want) {
        return Err(format!("{} isn't a release file of github.com/{repo}", a.browser_download_url));
    }
    Ok(a)
}

/// Where to download the release's package from. Signed in, that's the API address of the
/// file (the only one a private repository's files can be read from with a token, as
/// `application/octet-stream`); otherwise the public download link.
pub fn download_url(api: &str, repo: &str, asset: &Asset, signed_in: bool) -> Result<String, String> {
    if !signed_in {
        return Ok(asset.browser_download_url.clone());
    }
    let want = format!("{api}/repos/{repo}/releases/assets/").to_ascii_lowercase();
    let id = asset.url.get(want.len()..).unwrap_or_default();
    if !asset.url.to_ascii_lowercase().starts_with(&want) || id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("{} isn't a release file of github.com/{repo}", asset.url));
    }
    Ok(asset.url.clone())
}

/// A GitHub sign-in: the token and whose it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Auth {
    pub token: String,
    /// The GitHub account the token belongs to.
    pub login: String,
    /// How it was made: `token` (pasted by an admin).
    pub kind: String,
}

/// Headers for a call to GitHub's API, signed in or not; `accept` is the media type wanted.
pub fn headers(auth: Option<&Auth>, accept: &str) -> Vec<(&'static str, String)> {
    let mut h = vec![("Accept", accept.to_string()), ("X-GitHub-Api-Version", API_VERSION.to_string())];
    if let Some(a) = auth {
        h.push(("Authorization", format!("Bearer {}", a.token)));
    }
    h
}

/// A token as pasted: GitHub's tokens are short runs of letters, digits and `_`.
pub fn token_ok(t: &str) -> bool {
    (20..=255).contains(&t.len()) && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// GitHub's `/user` answer, which names the account a token belongs to.
#[derive(Debug, Deserialize)]
pub struct User {
    pub login: String,
}

pub fn load_auth(plugins: &Path) -> Option<Auth> {
    std::fs::read(plugins.join(AUTH_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

pub fn save_auth(plugins: &Path, auth: &Auth) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(auth).map_err(std::io::Error::other)?;
    super::write_private(&plugins.join(AUTH_FILE), &bytes)
}

pub fn forget_auth(plugins: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(plugins.join(AUTH_FILE)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Whether release `latest` is newer than `installed` (tags, with or without a leading `v`). Tags
/// that aren't versions count as newer when they differ, since GitHub calls `latest` the latest.
pub fn newer(installed: &str, latest: &str) -> bool {
    let v = |t: &str| semver::Version::parse(t.trim_start_matches(['v', 'V'])).ok();
    match (v(installed), v(latest)) {
        (Some(a), Some(b)) => b > a,
        _ => installed.trim_start_matches(['v', 'V']) != latest.trim_start_matches(['v', 'V']),
    }
}

/// What an install from GitHub remembers about a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// `owner/repo` as the person typed it (GitHub ignores case).
    pub repo: String,
    /// The workflow whose attestation verified, if the release had one. Once set, releases
    /// without one, or built by another workflow, are refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    /// The release tag installed.
    pub tag: String,
}

pub type Records = BTreeMap<String, Record>;

pub fn load(plugins: &Path) -> Records {
    std::fs::read(plugins.join(RECORDS_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(plugins: &Path, records: &Records) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(records).map_err(std::io::Error::other)?;
    super::write_private(&plugins.join(RECORDS_FILE), &bytes)
}

/// Refuse a release that breaks what an earlier install from GitHub established: a plugin
/// keeps to the repository it came from, and once it came with a verified build, later
/// releases must be built by the same workflow of that repository.
pub fn check_pin(before: Option<&Record>, repo: &str, workflow: Option<&str>) -> Result<(), String> {
    let Some(b) = before else { return Ok(()) };
    let same_repo = b.repo.eq_ignore_ascii_case(repo);
    // Another repository publishing a package with the same id doesn't take the plugin over,
    // verified build or not (v0.4 review).
    if !same_repo && b.workflow.is_none() {
        return Err(format!(
            "This plugin came from github.com/{}; this release is from github.com/{repo}. \
             Remove the plugin first if you mean to switch.",
            b.repo
        ));
    }
    let Some(pinned) = &b.workflow else { return Ok(()) };
    match workflow {
        Some(w) if same_repo && w == pinned => Ok(()),
        Some(w) => Err(format!(
            "This plugin was built by {pinned} in github.com/{}; this release was built by {w} in github.com/{repo}. \
             Remove the plugin first if you mean to switch.",
            b.repo
        )),
        None => Err(format!(
            "This plugin came with a verified build from github.com/{}, and this release has none. \
             Remove the plugin first if you mean to install it anyway.",
            b.repo
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(repo: &str, tag: Option<&str>) -> RepoRef {
        RepoRef { repo: repo.into(), tag: tag.map(Into::into) }
    }

    #[test]
    fn reads_what_people_paste() {
        for s in [
            "alice/thermo",
            " alice/thermo/ ",
            "github.com/alice/thermo",
            "https://github.com/alice/thermo",
            "https://www.github.com/alice/thermo.git",
            "https://github.com/alice/thermo/releases",
            "https://github.com/alice/thermo/releases/latest",
            "https://github.com/alice/thermo/tree/main/src",
            "https://github.com/alice/thermo?tab=readme",
        ] {
            assert_eq!(parse(s).unwrap(), r("alice/thermo", None), "{s}");
        }
        assert_eq!(
            parse("https://github.com/alice/thermo/releases/tag/v1.2.0").unwrap(),
            r("alice/thermo", Some("v1.2.0"))
        );
        assert_eq!(
            parse("https://github.com/alice/thermo/releases/download/v1.2.0/thermo-1.2.0.rwp").unwrap(),
            r("alice/thermo", Some("v1.2.0"))
        );
        for s in ["", "alice", "https://gitlab.com/alice/thermo", "alice/../x", "alice/thermo bad", "a b/c"] {
            assert!(parse(s).is_err(), "{s}");
        }
        assert!(parse("alice/thermo/releases/tag/v1..2").is_err());
        assert_eq!(release_url(API, &r("a/b", None)), "https://api.github.com/repos/a/b/releases/latest");
        assert_eq!(release_url(API, &r("a/b", Some("v1"))), "https://api.github.com/repos/a/b/releases/tags/v1");
    }

    fn rel(names: &[(&str, &str)]) -> Release {
        Release {
            tag_name: "v1.0.0".into(),
            draft: false,
            assets: names
                .iter()
                .map(|(n, u)| Asset { name: (*n).into(), browser_download_url: (*u).into(), url: String::new() })
                .collect(),
        }
    }

    #[test]
    fn picks_the_one_package() {
        let ok = "https://github.com/Alice/Thermo/releases/download/v1.0.0/t.rwp";
        let one = rel(&[
            ("t.rwp", ok),
            ("entry.json", "https://github.com/alice/thermo/releases/download/v1.0.0/entry.json"),
        ]);
        assert_eq!(pick_asset(API, "alice/thermo", &one).unwrap().name, "t.rwp");
        assert!(pick_asset(API, "alice/thermo", &rel(&[])).unwrap_err().contains("no .rwp"));
        assert!(
            pick_asset(API, "alice/thermo", &rel(&[("a.rwp", ok), ("b.RWP", ok)]))
                .unwrap_err()
                .contains("more than one")
        );
        // Somewhere else entirely, or another repository's release.
        for u in ["https://evil.example/t.rwp", "https://github.com/mallory/thermo/releases/download/v1/t.rwp"] {
            assert!(pick_asset(API, "alice/thermo", &rel(&[("t.rwp", u)])).is_err(), "{u}");
        }
        let test_api = "http://127.0.0.1:9";
        let local = rel(&[("t.rwp", "http://127.0.0.1:9/alice/thermo/releases/download/v1.0.0/t.rwp")]);
        assert!(pick_asset(test_api, "alice/thermo", &local).is_ok());
    }

    #[test]
    fn signed_in_downloads_come_from_the_api() {
        let mut a = Asset {
            name: "t.rwp".into(),
            browser_download_url: "https://github.com/alice/thermo/releases/download/v1/t.rwp".into(),
            url: "https://api.github.com/repos/Alice/Thermo/releases/assets/123".into(),
        };
        assert_eq!(download_url(API, "alice/thermo", &a, false).unwrap(), a.browser_download_url);
        assert_eq!(download_url(API, "alice/thermo", &a, true).unwrap(), a.url);
        for u in [
            "https://api.github.com/repos/mallory/thermo/releases/assets/123",
            "https://api.github.com/repos/alice/thermo/releases/assets/",
            "https://api.github.com/repos/alice/thermo/releases/assets/1/../../x",
            "https://evil.example/repos/alice/thermo/releases/assets/1",
            "",
        ] {
            a.url = u.into();
            assert!(download_url(API, "alice/thermo", &a, true).is_err(), "{u}");
        }
    }

    #[test]
    fn auth_round_trip_and_headers() {
        let d = tempfile::tempdir().unwrap();
        assert!(load_auth(d.path()).is_none());
        forget_auth(d.path()).unwrap();
        let a = Auth { token: "github_pat_0123456789abcdefghij".into(), login: "alice".into(), kind: "token".into() };
        assert!(token_ok(&a.token));
        assert!(
            !token_ok("short")
                && !token_ok("ghp_has spaces in it 0123456789")
                && !token_ok(
                    "ghp_
0123456789012345678"
                )
        );
        save_auth(d.path(), &a).unwrap();
        assert_eq!(load_auth(d.path()), Some(a.clone()));
        let h = headers(Some(&a), "application/octet-stream");
        assert!(h.contains(&("Authorization", "Bearer github_pat_0123456789abcdefghij".to_string())));
        assert!(h.contains(&("Accept", "application/octet-stream".to_string())));
        assert!(!headers(None, "application/json").iter().any(|(k, _)| *k == "Authorization"));
        forget_auth(d.path()).unwrap();
        assert!(load_auth(d.path()).is_none());
    }

    #[test]
    fn keeps_to_the_first_verified_build() {
        let wf = ".github/workflows/release.yml";
        assert!(check_pin(None, "a/b", None).is_ok());
        let unpinned = Record { repo: "a/b".into(), workflow: None, tag: "v1".into() };
        assert!(check_pin(Some(&unpinned), "A/b", None).is_ok());
        assert!(check_pin(Some(&unpinned), "a/b", Some(wf)).is_ok(), "a verified build may come later");
        let moved = check_pin(Some(&unpinned), "c/d", None).unwrap_err();
        assert!(moved.ends_with("from github.com/c/d. Remove the plugin first if you mean to switch."), "{moved}");
        assert!(check_pin(Some(&unpinned), "c/d", Some(wf)).is_err());
        let pinned = Record { repo: "A/B".into(), workflow: Some(wf.into()), tag: "v1".into() };
        assert!(check_pin(Some(&pinned), "a/b", Some(wf)).is_ok());
        assert!(check_pin(Some(&pinned), "a/b", None).unwrap_err().contains("has none"));
        assert!(check_pin(Some(&pinned), "a/b", Some(".github/workflows/other.yml")).is_err());
        assert!(check_pin(Some(&pinned), "c/b", Some(wf)).is_err());
    }

    #[test]
    fn knows_a_newer_release() {
        assert!(newer("v1.0.0", "v1.1.0"));
        assert!(newer("1.0.0", "v1.0.1"));
        assert!(!newer("v1.1.0", "1.1.0"));
        assert!(!newer("v1.2.0", "v1.1.0"));
        assert!(newer("v1.0.0-beta.1", "v1.0.0"));
        assert!(newer("nightly-1", "nightly-2"));
        assert!(!newer("nightly-2", "nightly-2"));
    }

    #[test]
    fn records_round_trip() {
        let d = tempfile::tempdir().unwrap();
        assert!(load(d.path()).is_empty());
        let mut recs = Records::new();
        recs.insert("x.y".into(), Record { repo: "a/b".into(), workflow: None, tag: "v1".into() });
        save(d.path(), &recs).unwrap();
        assert_eq!(load(d.path()), recs);
    }
}
