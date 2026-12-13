//! Step tags, and which steps a run selects: `--tags`, `--skip-tags`, `--start-at-step`.

use crate::config::types::{Plan, Step};
use crate::error::GlideshError;

/// A step tagged `always` runs even when `--tags` does not name it, or comes before
/// `--start-at-step`, so steps that register variables for later ones can keep a partial run
/// working. `--skip-tags always` still skips it.
pub const ALWAYS: &str = "always";

/// Parse a comma-separated tag list, as written in `tags=` or on the command line.
pub fn parse_list(list: &str, what: &str) -> Result<Vec<String>, GlideshError> {
    let mut tags = Vec::new();
    for tag in list.split(',').map(str::trim) {
        if tag.is_empty() || tag.contains(char::is_whitespace) {
            return Err(GlideshError::ConfigParse {
                message: format!(
                    "{what}: invalid tag list '{list}' (expected names separated by commas, \
                     like \"web,deploy\")"
                ),
            });
        }
        if !tags.iter().any(|t| t == tag) {
            tags.push(tag.to_string());
        }
    }
    Ok(tags)
}

/// `own` followed by the tags of `extra` it lacks, in order.
pub fn merge(own: &[String], extra: &[String]) -> Vec<String> {
    let mut tags = own.to_vec();
    for tag in extra {
        if !tags.contains(tag) {
            tags.push(tag.clone());
        }
    }
    tags
}

/// Which steps a run selects. Empty selects every step.
#[derive(Debug, Clone, Default)]
pub struct StepFilter {
    /// `--tags`: only steps carrying one of these (or `always`) run.
    pub only: Vec<String>,
    /// `--skip-tags`: steps carrying any of these never run; wins over everything else.
    pub skip: Vec<String>,
    /// `--start-at-step`: the steps before this one do not run, unless tagged `always`.
    pub start_at: Option<String>,
}

impl StepFilter {
    pub fn from_args(
        tags: Option<&str>,
        skip_tags: Option<&str>,
        start_at: Option<&str>,
    ) -> Result<Self, GlideshError> {
        Ok(Self {
            only: tags
                .map(|t| parse_list(t, "--tags"))
                .transpose()?
                .unwrap_or_default(),
            skip: skip_tags
                .map(|t| parse_list(t, "--skip-tags"))
                .transpose()?
                .unwrap_or_default(),
            start_at: start_at.map(str::to_string),
        })
    }

    /// Why step `idx` of `steps` (a plan's steps, in order) is left out of the run, or `None`
    /// when it runs. A plan without the `--start-at-step` step runs none of its steps but its
    /// `always` ones: with several plans in one run, that one has nothing to resume.
    pub fn excludes(&self, steps: &[&Step], idx: usize) -> Option<String> {
        let tags = &steps[idx].tags;
        self.by_tags(tags).or_else(|| {
            let start = self.start_at.as_ref()?;
            if tags.iter().any(|t| t == ALWAYS) {
                return None;
            }
            match steps.iter().position(|s| &s.name == start) {
                Some(at) if idx < at => Some(format!("before --start-at-step \"{start}\"")),
                Some(_) => None,
                None => Some(format!(
                    "no step \"{start}\" in this plan (--start-at-step)"
                )),
            }
        })
    }

    /// Why `--tags` / `--skip-tags` leave out a step with these tags.
    fn by_tags(&self, step_tags: &[String]) -> Option<String> {
        if let Some(tag) = step_tags.iter().find(|t| self.skip.contains(t)) {
            return Some(format!("--skip-tags {tag}"));
        }
        let selected = self.only.is_empty()
            || step_tags
                .iter()
                .any(|t| t == ALWAYS || self.only.contains(t));
        (!selected).then(|| format!("not in --tags {}", self.only.join(",")))
    }

    /// Fail on a tag no step carries, or a `--start-at-step` no step is named. A typo in
    /// `--tags` would silently run nothing, one in `--skip-tags` would run the very steps it
    /// was meant to hold back, and one in `--start-at-step` would skip every step.
    pub fn check_known<'a>(
        &self,
        plans: impl Iterator<Item = &'a Plan>,
    ) -> Result<(), GlideshError> {
        let mut known: Vec<&str> = Vec::new();
        let mut names: Vec<&str> = Vec::new();
        for plan in plans {
            for step in plan.steps() {
                known.extend(step.tags.iter().map(String::as_str));
                names.push(step.name.as_str());
            }
        }
        if let Some(start) = &self.start_at
            && !names.contains(&start.as_str())
        {
            let hint = match crate::config::prompts::closest(start, names.iter().copied()) {
                Some(meant) => format!(" (did you mean \"{meant}\"?)"),
                None => String::new(),
            };
            return Err(GlideshError::Other(format!(
                "--start-at-step: no step is named \"{start}\"{hint}"
            )));
        }
        let unknown: Vec<&str> = self
            .only
            .iter()
            .chain(&self.skip)
            .map(String::as_str)
            .filter(|t| !known.contains(t))
            .collect();
        if unknown.is_empty() {
            return Ok(());
        }
        known.sort_unstable();
        known.dedup();
        let known = if known.is_empty() {
            "no step has tags".to_string()
        } else {
            format!("tags in use: {}", known.join(", "))
        };
        Err(GlideshError::Other(format!(
            "no step is tagged {} ({known})",
            unknown
                .iter()
                .map(|t| format!("'{t}'"))
                .collect::<Vec<_>>()
                .join(", ")
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| t.to_string()).collect()
    }

    fn filter(only: Option<&str>, skip: Option<&str>) -> StepFilter {
        StepFilter::from_args(only, skip, None).unwrap()
    }

    #[test]
    fn a_list_is_trimmed_and_deduplicated() {
        assert_eq!(
            parse_list(" web, db ,web", "x").unwrap(),
            tags(&["web", "db"])
        );
    }

    #[test]
    fn an_empty_or_spaced_tag_is_rejected() {
        for bad in ["", "web,", ",web", "web,,db", "my tag"] {
            assert!(parse_list(bad, "x").is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn no_filter_runs_everything() {
        let f = StepFilter::default();
        assert_eq!(f.by_tags(&[]), None);
        assert_eq!(f.by_tags(&tags(&["web"])), None);
    }

    #[test]
    fn tags_select_only_steps_carrying_one_of_them() {
        let f = filter(Some("web,db"), None);
        assert_eq!(f.by_tags(&tags(&["db", "slow"])), None);
        assert_eq!(
            f.by_tags(&tags(&["cache"])).as_deref(),
            Some("not in --tags web,db")
        );
        assert!(f.by_tags(&[]).is_some(), "an untagged step is not selected");
    }

    #[test]
    fn always_runs_unless_skipped_by_name() {
        assert_eq!(filter(Some("web"), None).by_tags(&tags(&[ALWAYS])), None);
        assert!(
            filter(None, Some(ALWAYS))
                .by_tags(&tags(&[ALWAYS]))
                .is_some()
        );
    }

    #[test]
    fn skip_tags_win_over_tags() {
        let f = filter(Some("web"), Some("slow"));
        assert_eq!(
            f.by_tags(&tags(&["web", "slow"])).as_deref(),
            Some("--skip-tags slow")
        );
        assert_eq!(filter(None, Some("slow")).by_tags(&[]), None);
    }

    /// With inventory `plan=`s, several plans run at once; a tag any of them uses is known.
    #[test]
    fn a_tag_is_known_if_any_plan_that_runs_uses_it() {
        let web =
            crate::config::parse_plan(r#"plan "web" { step "a" tags="web" { shell "true" } }"#)
                .unwrap();
        let db = crate::config::parse_plan(r#"plan "db" { step "b" tags="db" { shell "true" } }"#)
            .unwrap();
        assert!(
            filter(Some("web,db"), None)
                .check_known([&web, &db].into_iter())
                .is_ok()
        );
    }

    #[test]
    fn with_no_tags_anywhere_the_error_says_so() {
        let plan = crate::config::parse_plan(r#"plan "p" { step "a" { shell "true" } }"#).unwrap();
        let err = filter(None, Some("slow"))
            .check_known([&plan].into_iter())
            .unwrap_err()
            .to_string();
        assert!(err.contains("no step has tags"), "{err}");
    }

    #[test]
    fn a_tag_no_step_carries_is_an_error() {
        let plan = crate::config::parse_plan(
            r#"plan "p" {
                step "a" tags="web" { shell "true" }
                step "b" tags="db,web" { shell "true" }
            }"#,
        )
        .unwrap();
        assert!(
            filter(Some("web"), Some("db"))
                .check_known([&plan].into_iter())
                .is_ok()
        );
        let err = filter(Some("wbe"), None)
            .check_known([&plan].into_iter())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("'wbe'") && err.contains("tags in use: db, web"),
            "{err}"
        );
    }

    fn start_at(name: &str, tags: Option<&str>) -> StepFilter {
        StepFilter::from_args(tags, None, Some(name)).unwrap()
    }

    fn plan(kdl: &str) -> Plan {
        crate::config::parse_plan(kdl).unwrap()
    }

    /// The reason each step is left out, `None` for those that run.
    fn reasons(filter: &StepFilter, plan: &Plan) -> Vec<Option<String>> {
        let steps = plan.steps();
        (0..steps.len())
            .map(|i| filter.excludes(&steps, i))
            .collect()
    }

    const THREE: &str = r#"plan "p" {
        step "Build" { shell "true" }
        step "Deploy" { shell "true" }
        step "Check" { shell "true" }
    }"#;

    #[test]
    fn steps_before_the_start_do_not_run() {
        assert_eq!(
            reasons(&start_at("Deploy", None), &plan(THREE)),
            [
                Some(r#"before --start-at-step "Deploy""#.to_string()),
                None,
                None
            ]
        );
    }

    #[test]
    fn an_always_step_before_the_start_still_runs_unless_skipped() {
        let p = plan(
            r#"plan "p" {
                step "Facts" tags="always" { shell "true" }
                step "Deploy" { shell "true" }
            }"#,
        );
        assert_eq!(reasons(&start_at("Deploy", None), &p), [None, None]);
        let skipped = StepFilter::from_args(None, Some(ALWAYS), Some("Deploy")).unwrap();
        assert_eq!(
            reasons(&skipped, &p),
            [Some("--skip-tags always".to_string()), None]
        );
    }

    #[test]
    fn tags_still_apply_from_the_start_on() {
        let p = plan(
            r#"plan "p" {
                step "Build" tags="web" { shell "true" }
                step "Deploy" tags="web" { shell "true" }
                step "Migrate" tags="db" { shell "true" }
            }"#,
        );
        let r = reasons(&start_at("Deploy", Some("web")), &p);
        assert!(r[0].as_deref().unwrap().starts_with("before"), "{r:?}");
        assert_eq!(r[1], None);
        assert_eq!(r[2].as_deref(), Some("not in --tags web"));
    }

    /// With inventory `plan=`s, another plan may lack the step: it has nothing to resume.
    #[test]
    fn a_plan_without_the_start_step_runs_only_its_always_steps() {
        let other = plan(
            r#"plan "db" {
                step "Facts" tags="always" { shell "true" }
                step "Migrate" { shell "true" }
            }"#,
        );
        let f = start_at("Deploy", None);
        assert!(f.check_known([&plan(THREE), &other].into_iter()).is_ok());
        assert_eq!(
            reasons(&f, &other),
            [
                None,
                Some(r#"no step "Deploy" in this plan (--start-at-step)"#.to_string())
            ]
        );
    }

    #[test]
    fn a_start_step_no_plan_has_is_an_error_with_a_suggestion() {
        let err = start_at("Deploi", None)
            .check_known([&plan(THREE)].into_iter())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(r#"no step is named "Deploi""#)
                && err.contains(r#"did you mean "Deploy"?"#),
            "{err}"
        );
    }
}
