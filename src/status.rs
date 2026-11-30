use serde::Deserialize;

pub const STATUS_URL: &str = "https://status.claude.com/api/v2/summary.json";

/// The status page components whose trouble actually breaks a Claude Code
/// session: the API it calls and Claude Code itself.
///
/// Matched by id, not by name. The display names already carry marketing
/// detail ("Claude API (api.anthropic.com)") that is far likelier to be
/// reworded than the Statuspage id is to change. Everything else on the page
/// (claude.ai, the Microsoft 365 add-in, cloud marketplaces) is ignored: the
/// global indicator sits at "minor" for any of those, and an icon lit by an
/// outage that cannot affect you teaches you to ignore it.
const WATCHED: [&str; 2] = ["k8w3r06qmzrp", "yyzkbfz2thpt"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Degraded,
    Outage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub component: String,
    pub status: String,
}

/// What is wrong right now with the watched components. A healthy page is
/// `None`, never an `Outage` with an empty list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outage {
    pub level: Level,
    pub problems: Vec<Problem>,
    /// The first unresolved incident that names a watched component, if the
    /// page has opened one yet. Component status often flips before the
    /// incident text is written.
    pub incident: Option<String>,
}

#[derive(Deserialize)]
struct Summary {
    components: Vec<Component>,
    #[serde(default)]
    incidents: Vec<Incident>,
}

#[derive(Deserialize)]
struct Component {
    id: String,
    name: String,
    status: String,
}

#[derive(Deserialize)]
struct Incident {
    name: String,
    #[serde(default)]
    components: Vec<IncidentComponent>,
}

#[derive(Deserialize)]
struct IncidentComponent {
    id: String,
}

fn label(status: &str) -> &str {
    match status {
        "degraded_performance" => "degradado",
        "partial_outage" => "queda parcial",
        "major_outage" => "fora do ar",
        "under_maintenance" => "em manutenção",
        other => other,
    }
}

/// `Err` when the body is not a summary at all. A summary that lists none of
/// the watched components is also an error, not a healthy reading: it means
/// the ids moved, and silence would look exactly like "all operational".
pub fn parse(body: &[u8]) -> Result<Option<Outage>, String> {
    let summary: Summary = serde_json::from_slice(body).map_err(|e| e.to_string())?;

    let watched: Vec<&Component> = summary
        .components
        .iter()
        .filter(|c| WATCHED.contains(&c.id.as_str()))
        .collect();
    if watched.is_empty() {
        return Err("none of the watched components is on the status page".into());
    }

    let problems: Vec<Problem> = watched
        .iter()
        .filter(|c| c.status != "operational")
        .map(|c| Problem {
            component: c.name.clone(),
            status: label(&c.status).into(),
        })
        .collect();
    if problems.is_empty() {
        return Ok(None);
    }

    let level = if watched.iter().any(|c| c.status == "major_outage") {
        Level::Outage
    } else {
        Level::Degraded
    };
    let incident = summary
        .incidents
        .into_iter()
        .find(|i| {
            i.components
                .iter()
                .any(|c| WATCHED.contains(&c.id.as_str()))
        })
        .map(|i| i.name);

    Ok(Some(Outage {
        level,
        problems,
        incident,
    }))
}

pub fn fetch(agent: &ureq::Agent, url: &str) -> Result<Option<Outage>, String> {
    let body = agent
        .get(url)
        .set("User-Agent", crate::quota::USER_AGENT)
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    parse(body.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(api: &str, code: &str, incidents: &str) -> Vec<u8> {
        format!(
            r#"{{"status":{{"indicator":"minor"}},
               "components":[
                 {{"id":"rwppv331jlwc","name":"claude.ai","status":"major_outage"}},
                 {{"id":"k8w3r06qmzrp","name":"Claude API (api.anthropic.com)","status":"{api}"}},
                 {{"id":"yyzkbfz2thpt","name":"Claude Code","status":"{code}"}}],
               "incidents":[{incidents}]}}"#
        )
        .into_bytes()
    }

    #[test]
    fn an_outage_elsewhere_on_the_page_is_not_ours() {
        let body = page(
            "operational",
            "operational",
            r#"{"name":"M365 add-in missing","components":[{"id":"rwppv331jlwc"}]}"#,
        );
        assert_eq!(parse(&body).unwrap(), None);
    }

    #[test]
    fn a_degraded_watched_component_reports_itself_and_its_incident() {
        let body = page(
            "operational",
            "degraded_performance",
            r#"{"name":"Unrelated","components":[{"id":"rwppv331jlwc"}]},
               {"name":"Elevated errors on Opus 5","components":[{"id":"yyzkbfz2thpt"}]}"#,
        );
        let o = parse(&body).unwrap().unwrap();
        assert_eq!(o.level, Level::Degraded);
        assert_eq!(
            o.problems,
            vec![Problem {
                component: "Claude Code".into(),
                status: "degradado".into()
            }]
        );
        assert_eq!(o.incident.as_deref(), Some("Elevated errors on Opus 5"));
    }

    #[test]
    fn a_major_outage_on_any_watched_component_is_an_outage() {
        let o = parse(&page("major_outage", "partial_outage", ""))
            .unwrap()
            .unwrap();
        assert_eq!(o.level, Level::Outage);
        assert_eq!(o.problems.len(), 2);
        assert_eq!(o.incident, None);
    }

    #[test]
    fn a_page_without_our_components_is_an_error_not_all_clear() {
        let body = br#"{"components":[{"id":"x","name":"claude.ai","status":"operational"}]}"#;
        assert!(parse(body).is_err());
        assert!(parse(b"<html>").is_err());
    }
}
