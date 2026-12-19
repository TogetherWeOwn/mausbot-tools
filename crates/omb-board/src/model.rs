use serde::Deserialize;

pub type Result<T> = std::result::Result<T, String>;
pub const TARGETS: [&str; 5] = ["Ready", "In progress", "Review", "Blocked", "Verified"];

pub struct Key {
    repo: String,
    number: u32,
}

impl Key {
    pub fn parse(value: &str) -> Result<Self> {
        let invalid = "expected [owner/]repo#number";
        let (repo, number) = value.split_once('#').ok_or(invalid)?;
        let (owner, name) = repo.split_once('/').unwrap_or(("TogetherWeOwn", repo));
        for part in [owner, name] {
            if matches!(part, "" | "." | "..")
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            {
                return Err(invalid.into());
            }
        }
        let n = number.parse::<u32>().map_err(|_| invalid)?;
        if n == 0 || n.to_string() != number {
            return Err(invalid.into());
        }
        Ok(Self {
            repo: format!("{owner}/{name}"),
            number: n,
        })
    }

    pub fn matches(&self, issue: &Issue) -> bool {
        issue.number == self.number
            && self
                .repo
                .eq_ignore_ascii_case(&issue.repository.name_with_owner)
    }
}

#[derive(Deserialize, PartialEq)]
pub struct Project {
    pub id: String,
    pub field: Field,
}

#[derive(Deserialize, PartialEq)]
pub struct Field {
    pub id: String,
    pub options: Vec<Choice>,
}

#[derive(Deserialize, PartialEq)]
pub struct Choice {
    pub id: String,
    pub name: String,
}

impl Project {
    pub fn option(&self, name: &str) -> Result<&str> {
        let options = &self.field.options;
        let mut matches = options.iter().filter(|o| o.name == name);
        let option = matches.next().ok_or("missing Status option")?;
        if matches.next().is_some()
            || options.iter().any(|o| o.id == option.id && o.name != name)
            || name.trim().is_empty()
            || option.id.trim().is_empty()
            || self.id.trim().is_empty()
            || self.field.id.trim().is_empty()
        {
            return Err("invalid or ambiguous Status option".into());
        }
        Ok(&option.id)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub total_count: usize,
    pub nodes: Vec<T>,
    pub page_info: PageInfo,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageInfo {
    pub has_next_page: bool,
    pub end_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub is_archived: bool,
    pub status: Option<Choice>,
    pub content: Content,
}

#[derive(Deserialize)]
#[serde(tag = "__typename")]
pub enum Content {
    Issue(Box<Issue>),
    PullRequest,
    DraftIssue,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    pub id: String,
    pub repository: Repository,
    pub number: u32,
    pub state: State,
    pub labels: Page<Label>,
    pub blocked_by: Page<Dependency>,
    pub issue_dependencies_summary: Summary,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repository {
    pub name_with_owner: String,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "UPPERCASE")]
pub enum State {
    Open,
    Closed,
}

#[derive(Deserialize)]
pub struct Label {
    pub name: String,
}

#[derive(Deserialize)]
pub struct Dependency {
    pub id: String,
    pub state: State,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub blocked_by: usize,
    pub total_blocked_by: usize,
}

impl Item {
    pub fn issue(&self) -> Option<&Issue> {
        match &self.content {
            Content::Issue(issue) => Some(issue),
            _ => None,
        }
    }

    pub fn status(&self) -> Option<&str> {
        self.status.as_ref().map(|s| s.name.as_str())
    }

    pub fn candidate(&self, include_ready: bool) -> bool {
        !self.is_archived
            && self.issue().is_some_and(|i| i.state == State::Open)
            && (self.status() == Some("Blocked")
                || (include_ready && self.status() == Some("Ready")))
    }
}

pub fn permitted(
    status: &str,
    target: &str,
    labels: &[Label],
    deps: &[Dependency],
    summary: &Summary,
) -> Result<bool> {
    let open = deps.iter().filter(|d| d.state == State::Open).count();
    if summary.total_blocked_by != deps.len() || summary.blocked_by != open {
        return Err("incomplete or changed dependencies".into());
    }
    let held = labels
        .iter()
        .any(|l| l.name.eq_ignore_ascii_case("needs-owner-approval"));
    Ok(!held && (status != "Blocked" || target == "Blocked" || (!deps.is_empty() && open == 0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_nonempty_fully_closed_list_releases_a_block() {
        let closed = Dependency {
            id: "a".into(),
            state: State::Closed,
        };
        let open = Dependency {
            id: "b".into(),
            state: State::Open,
        };
        let none = Summary {
            blocked_by: 0,
            total_blocked_by: 0,
        };
        let one = Summary {
            blocked_by: 0,
            total_blocked_by: 1,
        };
        let mixed = Summary {
            blocked_by: 1,
            total_blocked_by: 2,
        };
        let hold = Label {
            name: "Needs-Owner-Approval".into(),
        };
        assert_eq!(permitted("Ready", "Ready", &[], &[], &none), Ok(true));
        assert_eq!(permitted("Blocked", "Ready", &[], &[], &none), Ok(false));
        assert!(permitted("Blocked", "Ready", &[], &[], &one).is_err());
        let deps = std::slice::from_ref(&closed);
        assert_eq!(permitted("Blocked", "Ready", &[], deps, &one), Ok(true));
        assert_eq!(
            permitted("Blocked", "Ready", &[hold], deps, &one),
            Ok(false)
        );
        assert_eq!(
            permitted("Blocked", "Ready", &[], &[closed, open], &mixed),
            Ok(false)
        );
    }
}
