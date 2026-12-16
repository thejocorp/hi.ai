//! What the signed catalog (data/catalog.json, local.rs) offers beyond local models: free and credit providers (S106),
//! subscription plans with the harnesses that may use them (S107, read by S109), the harnesses' endpoints and
//! identity (S109, S116), cloud speech to text (S111) and the community links (S114). GET /setup/offers.json serves
//! these sections as they are in the catalog. Every section may be missing, so a catalog without them, the built-in
//! one today, still loads in this build, and older builds ignore them.
//! Every fact group carries its own source_url and checked date (YYYY-MM-DD), because limits, data terms, prices and
//! harness terms often sit on different pages and are checked on different days. Shape only in this commit.

use axum::{response::IntoResponse, response::Response, Json};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Offers {
    #[serde(default)]
    pub free: Vec<Free>,
    #[serde(default)]
    pub plans: Vec<Plan>,
    #[serde(default)]
    pub harnesses: Vec<Harness>,
    /// programs that are not agents: git, gh, the mesh tools S113 probes, later voice engines
    #[serde(default)]
    pub tools: Vec<Tool>,
    #[serde(default)]
    pub voice_cloud: Vec<VoiceCloud>,
    #[serde(default)]
    pub community: Option<Community>,
    /// an entry whose checked date is older than this shows "last checked <date>"
    #[serde(default)]
    pub stale_after_days: Option<u32>,
}

/// a provider with free models or free credits over an OpenAI compatible API; sorted by ease in the catalog
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Free {
    pub id: String,
    pub name: String,
    /// withdrawn: no longer free; kept so the app can say so with its checked date
    pub state: Listed,
    pub kind: FreeKind,
    /// free only with a card on file; null where the provider does not say
    pub needs_card: Option<bool>,
    /// free only in this region, as the provider names it; null for everywhere or not stated
    pub region: Option<String>,
    /// the one-time credit; null for a renewing tier
    pub credit: Option<Credit>,
    pub sign_up_url: String,
    pub key_url: String,
    pub base_url: String,
    /// 1 is an email and a key in a minute, 5 a cloud console with a billing account
    pub ease: u8,
    pub models: Vec<FreeModel>,
    pub data_terms: Terms,
    /// for state, kind, card, region and the three addresses
    pub source_url: String,
    pub checked: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Listed {
    Listed,
    Withdrawn,
}

/// renewing: requests or tokens per day that come back; credit: an amount that runs out
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FreeKind {
    Renewing,
    Credit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Credit {
    /// as the provider states it, with its currency
    pub amount: String,
    pub expires_days: Option<u32>,
    pub source_url: String,
    pub checked: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FreeModel {
    /// the model id the API takes
    pub id: String,
    pub context_tokens: Option<u64>,
    /// what it does well, in a few words
    pub good_for: String,
    pub jobs: Vec<Job>,
    pub limits: Limits,
}

/// per model; each limit is null where the provider states none
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub requests_per_minute: Option<u64>,
    pub requests_per_day: Option<u64>,
    pub tokens_per_minute: Option<u64>,
    pub tokens_per_day: Option<u64>,
    pub source_url: String,
    pub checked: String,
}

/// the hi.ai jobs a model can serve: the idea box, the enhance helper, reports (agents.json's judge), brain summaries, board tasks
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Job {
    Idea,
    Enhance,
    Judge,
    Brain,
    Board,
}

/// what the provider's own terms say about prompts, with the sentence and its page
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Terms {
    pub says: DataTerms,
    /// null when says is unknown
    pub quote: Option<String>,
    pub source_url: Option<String>,
    pub checked: String,
}

/// May train on your prompts, No training, Unknown
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataTerms {
    MayTrain,
    NoTraining,
    Unknown,
}

/// a paid plan and what it unlocks inside hi.ai
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub id: String,
    pub provider: String,
    pub name: String,
    pub includes: Includes,
    /// the bin of the plan's own agent CLI, a catalog.rs entry; null when the plan has none
    pub agent: Option<String>,
    /// the command that signs that agent in, typed in the terminal drawer
    pub sign_in: Option<String>,
    /// the OpenAI or Anthropic compatible address its key works with; null without a key
    pub base_url: Option<String>,
    pub price: Price,
    pub jobs: Vec<Job>,
    /// the S107 mapping: every harness that can use this plan and on what terms; a not_allowed row stays and says so
    pub harnesses: Vec<PlanHarness>,
    pub source_url: String,
    pub checked: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Includes {
    Agent,
    Key,
    Both,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Price {
    pub usd_month: Option<f64>,
    /// the usage limits as the provider states them
    pub limits: Option<String>,
    pub source_url: String,
    pub checked: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanHarness {
    /// a catalog.rs bin
    pub bin: String,
    pub how: How,
    pub provider_terms: HarnessTerms,
    pub quote: Option<String>,
    pub source_url: Option<String>,
    pub checked: String,
}

/// runs_own_cli: the harness starts the plan's own unmodified CLI; plan_sign_in: the harness signs in with the plan
/// itself; plan_key: an API key that comes with the plan
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    RunsOwnCli,
    PlanSignIn,
    PlanKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessTerms {
    Allowed,
    NotAllowed,
    NotStated,
}

/// a CLI agent as S109 ranks it and S116 recognises it
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Harness {
    /// a catalog.rs bin
    pub bin: String,
    /// the API shapes it can be pointed at with any address; empty for an agent tied to its maker's service; null
    /// until its docs are checked
    pub endpoints: Option<Vec<Endpoint>>,
    #[serde(flatten)]
    pub recognise: Recognise,
    pub source_url: String,
    pub checked: String,
}

/// a program S116 checks that is not an agent
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub bin: String,
    #[serde(flatten)]
    pub recognise: Recognise,
    pub source_url: String,
    pub checked: String,
}

/// how S116 knows a program on PATH is the one meant, for agents and tools alike
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recognise {
    /// words its version output holds (any one, case ignored); S116 counts the program only when one is there. Empty
    /// for a program whose output names nothing: it counts when its first line is the version and nothing else
    pub identity: Vec<String>,
    /// the arguments that print the version, run with no input
    pub version_args: Vec<String>,
    /// the version is the first dotted number after this text (case ignored); null: the first dotted number at all
    pub version_after: Option<String>,
}

impl Recognise {
    /// the identity check and the version from a program's version output
    pub fn read(&self, out: &str) -> (bool, Option<String>) {
        // ASCII lowercase keeps every byte where it was, so an index in `low` is one in `out`
        let low = out.to_ascii_lowercase();
        let from = match &self.version_after {
            Some(a) => low.find(&a.to_ascii_lowercase()).map(|i| i + a.len()),
            None => Some(0),
        };
        let words = from.and_then(|i| out.get(i..)).map(|rest| rest.split(|c: char| !(c.is_ascii_digit() || c == '.')));
        let version = words.and_then(|w| w.map(|w| w.trim_matches('.')).find(|w| w.contains('.') && w.split('.').all(|p| !p.is_empty())));
        let first = out.lines().next().unwrap_or_default().trim();
        let known = match self.identity.is_empty() {
            true => version.is_some_and(|v| first.starts_with(v) && !first.contains(char::is_whitespace)),
            false => self.identity.iter().any(|w| low.contains(&w.to_ascii_lowercase())),
        };
        (known, version.map(String::from))
    }
}

impl Offers {
    /// the one lookup by program name, over agents and tools
    pub fn recognise(&self, bin: &str) -> Option<&Recognise> {
        self.harnesses.iter().map(|h| (&h.bin, &h.recognise)).chain(self.tools.iter().map(|t| (&t.bin, &t.recognise))).find(|(b, _)| *b == bin).map(|(_, r)| r)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Endpoint {
    Openai,
    Anthropic,
}

/// a cloud speech to text service for the Voice step
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceCloud {
    pub id: String,
    pub name: String,
    pub base_url: String,
    /// the transcription path under base_url
    pub path: String,
    /// it takes the common multipart transcription request (file, model) and answers {"text": ...}
    pub openai_shape: bool,
    pub key_url: String,
    pub price: VoicePrice,
    pub data_terms: Terms,
    pub source_url: String,
    pub checked: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoicePrice {
    pub usd_per_hour: Option<f64>,
    pub source_url: String,
    pub checked: String,
}

/// the links of the Updates and community panel
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Community {
    /// the bug report form
    pub bug_url: String,
    /// the "Report outdated" form; the page adds provider, model, app version and catalog date as query fields, nothing else
    pub outdated_url: String,
    pub share_url: Option<String>,
    /// where to donate; the page hides donating while it is null
    pub donate: Option<Vec<Link>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub name: String,
    pub url: String,
}

/// GET /setup/offers.json: the catalog's offer sections, as the app loads them
pub async fn get() -> Response {
    match tokio::task::spawn_blocking(crate::verify::offers).await {
        Ok(o) => Json(o).into_response(),
        Err(_) => (axum::http::StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error": "The catalog did not load."}))).into_response(),
    }
}

/// this module's routes; main.rs merges them into the listener, behind its doors
pub(crate) fn routes() -> axum::Router<std::sync::Arc<crate::App>> {
    use axum::routing::get;
    axum::Router::new().route("/setup/offers.json", get(self::get))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_fits_the_shape() {
        let o: Offers = crate::fixture::round_trip("contracts/setup/offers.json");
        assert!(!o.free.is_empty() && !o.plans.is_empty() && !o.harnesses.is_empty() && !o.voice_cloud.is_empty() && o.community.is_some());
        assert!(o.free.iter().any(|f| f.state == Listed::Withdrawn), "the fixture shows a withdrawn entry");
        assert!(o.plans.iter().flat_map(|p| &p.harnesses).any(|h| h.provider_terms == HarnessTerms::NotAllowed), "and a not_allowed row");
        // made-up names only: a fixture never holds a fact that looks real
        let text = serde_json::to_string(&o).unwrap();
        for url in text.split('"').filter(|s| s.starts_with("http")) {
            assert!(url.split('/').nth(2).is_some_and(|h| h.ends_with(".example")), "{url} is not a made-up address");
        }
    }

    #[test]
    fn one_lookup_finds_agents_and_tools() {
        let o: Offers = crate::fixture::round_trip("contracts/setup/offers.json");
        assert!(!o.tools.is_empty());
        for bin in o.harnesses.iter().map(|h| &h.bin).chain(o.tools.iter().map(|t| &t.bin)) {
            assert!(o.recognise(bin).is_some(), "{bin}");
        }
        assert_eq!(o.recognise("not-listed"), None);
        let tool = o.recognise("tool-a").unwrap();
        assert_eq!(tool.read("tool-a version 2.47.1\n"), (true, Some("2.47.1".into())));
        assert_eq!(tool.read("other 9.9 version 1.0"), (false, Some("1.0".into())), "the number after the marker, and no identity");
        let agent = o.recognise("agent-c").unwrap();
        assert_eq!(agent.version_after, None);
        assert_eq!(agent.read("Agent C v0.12.3 (build 2026-11-01)"), (true, Some("0.12.3".into())), "the first dotted number");
        assert_eq!(agent.read("agent-c: no version here 7"), (true, None), "a bare number is not a version");
        assert_eq!(agent.read("agent-c 1. 2"), (true, None));
        let bare = Recognise { identity: vec![], version_args: vec!["--version".into()], version_after: None };
        assert_eq!(bare.read("1.5.9\n"), (true, Some("1.5.9".into())), "an output that is only the version");
        assert_eq!(bare.read("2026.11.13-eacade1\n"), (true, Some("2026.11.13".into())), "with a build suffix");
        for other in ["Python 3.14.9", "1.5.9 (other)", "v1.5.9", "", "\n1.5.9"] {
            assert!(!bare.read(other).0, "{other:?} is another program's answer");
        }
    }

    /// every real entry is proven by a version output captured on a real install, and every capture has its entry
    #[test]
    fn the_built_in_entries_read_the_captured_outputs() {
        let o: Offers = serde_json::from_str(include_str!("../data/catalog.json")).unwrap();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/verify/outputs");
        let mut seen = std::collections::BTreeMap::new();
        for f in std::fs::read_dir(&dir).unwrap() {
            let name = f.unwrap().file_name().into_string().unwrap();
            let Some(bin) = name.strip_suffix(".txt") else { continue };
            let bin = bin.strip_suffix(".desktop").unwrap_or(bin);
            let r = o.recognise(bin).unwrap_or_else(|| panic!("{bin} has a capture but no entry"));
            let (known, version) = r.read(&std::fs::read_to_string(dir.join(&name)).unwrap());
            assert!(known, "{name} is not recognised");
            seen.insert(name.clone(), version.unwrap_or_else(|| panic!("no version in {name}")));
        }
        for bin in o.harnesses.iter().map(|h| &h.bin).chain(o.tools.iter().map(|t| &t.bin)) {
            assert!(seen.contains_key(&format!("{bin}.txt")), "{bin} has an entry but no captured output");
        }
        // the numbers the outputs show, where another dotted number is near
        for (name, v) in [("claude.txt", "2.1.325"), ("hermes.txt", "0.21.6"), ("hermes.desktop.txt", "0.23.1"), ("copilot.txt", "1.0.98"), ("gh.desktop.txt", "2.46.0"), ("crush.txt", "0.101.0")] {
            assert_eq!(seen[name], v, "{name}");
        }
        // another program installs itself under the same name and prints a bare version: it is not the Gitea CLI
        assert!(!o.recognise("gt").unwrap().read(include_str!("../tests/fixtures/verify/pending/gt-graphite.txt")).0);
        let agents: Vec<&str> = crate::catalog::all().iter().map(|c| c.bin).collect();
        for h in &o.harnesses {
            assert!(agents.contains(&h.bin.as_str()), "{} is not an agent in the app's table", h.bin);
            assert_eq!(h.endpoints, None, "{}: endpoints wait for a check of its docs", h.bin);
        }
    }

    /// every free row of the built-in catalog cites a source, a real calendar day and one of the three data terms
    #[test]
    fn the_built_in_free_rows_have_sources_days_and_terms() {
        let o: Offers = serde_json::from_str(include_str!("../data/catalog.json")).unwrap();
        assert!(!o.free.is_empty());
        let is_day = |s: &str| {
            let p: Vec<u32> = s.split('-').filter_map(|x| x.parse().ok()).collect();
            let leap = p.first().is_some_and(|y| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0));
            let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
            s.len() == 10 && p.len() == 3 && (1..=12).contains(&p[1]) && (1..=days[p[1] as usize - 1]).contains(&p[2])
        };
        for f in &o.free {
            assert!(!f.source_url.is_empty() && is_day(&f.checked), "{}", f.id);
            assert!(f.models.iter().all(|m| is_day(&m.limits.checked) && !m.limits.source_url.is_empty()), "{}", f.id);
            assert!(is_day(&f.data_terms.checked) && f.data_terms.source_url.is_some(), "{}", f.id);
            assert!(matches!(f.data_terms.says, DataTerms::MayTrain | DataTerms::NoTraining | DataTerms::Unknown), "{}", f.id);
            assert!(f.credit.as_ref().is_none_or(|c| is_day(&c.checked) && !c.source_url.is_empty()), "{}", f.id);
        }
    }

    #[test]
    fn the_built_in_catalog_holds_only_checked_offers() {
        let o: Offers = serde_json::from_str(include_str!("../data/catalog.json")).unwrap();
        // plans and voice_cloud wait for the provider research; each fact goes in with its source and day
        assert!(o.plans.is_empty() && o.voice_cloud.is_empty());
        let c = o.community.unwrap();
        assert_eq!(c.share_url, None, "no share link yet");
        assert_eq!(c.donate.unwrap(), [Link { name: "Liberapay".into(), url: "https://liberapay.com/jocor/".into() }]);
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let publish = std::fs::read_to_string(root.join("tools/publish-releases-repo")).unwrap();
        for url in [c.bug_url, c.outdated_url] {
            let form = url.strip_prefix("https://github.com/thejocorp/hi.ai-releases/issues/new?template=").unwrap_or_else(|| panic!("{url}"));
            let text = std::fs::read_to_string(root.join("tools/issue-forms").join(form)).unwrap();
            assert!(publish.contains(&format!("tools/issue-forms/{form})\" .github/ISSUE_TEMPLATE/{form}")), "{form} is published");
            let ids: Vec<&str> = text.lines().filter_map(|l| l.trim().strip_prefix("id: ")).collect();
            assert!(ids.iter().all(|i| i.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))), "{form}: {ids:?}");
            assert!(ids.iter().enumerate().all(|(n, i)| !ids[..n].contains(i)), "{form}: ids are unique");
            if form == "outdated.yml" {
                // the page fills these by their ids and nothing else
                assert_eq!(ids[..4], ["provider", "model", "version", "catalog"]);
            }
        }
    }
}
