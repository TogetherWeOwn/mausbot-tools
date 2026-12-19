use std::collections::HashSet;
use std::io::Write;
use std::process::{Command, Stdio};

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::model::{Content, Item, Page, Project, Result, State, permitted};

const PROJECT: &str = r#"
fragment Project on ProjectV2 {
  id
  field(name:"Status") { ... on ProjectV2SingleSelectField { id options { id name } } }
}"#;

const ITEM: &str = r#"
fragment Item on ProjectV2Item {
  id isArchived
  status:fieldValueByName(name:"Status") {
    ... on ProjectV2ItemFieldSingleSelectValue { id:optionId name }
  }
  content {
    __typename
    ... on Issue {
      id number state repository { nameWithOwner }
      labels(first:20) { totalCount nodes { name } pageInfo { hasNextPage endCursor } }
      blockedBy(first:20) { totalCount nodes { id state } pageInfo { hasNextPage endCursor } }
      issueDependenciesSummary { blockedBy totalBlockedBy }
    }
  }
}"#;

const BOARD: &str = r#"
query Board($after:String) {
  organization(login:"TogetherWeOwn") {
    projectV2(number:1) {
      ...Project
      items(first:50, after:$after) { totalCount nodes { ...Item } pageInfo { hasNextPage endCursor } }
    }
  }
}"#;

const REFRESH: &str = r#"
query Refresh($item:ID!) {
  node(id:$item) { ... on ProjectV2Item { ...Item project { ...Project } } }
}"#;

const UPDATE: &str = r#"
mutation SetStatus($project:ID!, $item:ID!, $field:ID!, $option:String!) {
  updateProjectV2ItemFieldValue(input:{
    projectId:$project itemId:$item fieldId:$field value:{singleSelectOptionId:$option}
  }) { projectV2Item { id } }
}"#;

const COMMENT: &str = r#"
mutation Comment($issue:ID!, $body:String!) {
  addComment(input:{subjectId:$issue body:$body}) { commentEdge { node { id } } }
}"#;

pub struct Github(String);

#[derive(Deserialize)]
struct Comment {
    id: String,
    body: String,
}

fn decode<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| "missing or invalid GitHub data".into())
}

impl Github {
    pub fn connect() -> Result<Self> {
        let failed = "gh-app-token failed";
        let result = Command::new("gh-app-token").output().map_err(|_| failed)?;
        let token = String::from_utf8(result.stdout).map_err(|_| failed)?;
        if !result.status.success() || token.split_whitespace().count() != 1 {
            return Err(failed.into());
        }
        Ok(Self(token))
    }

    fn call(&self, query: &str, variables: Value) -> Result<Value> {
        let mut child = Command::new("gh")
            .args(["api", "graphql", "--hostname", "github.com", "--input", "-"])
            .env("GH_TOKEN", self.0.trim())
            .env_remove("GH_DEBUG")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "cannot launch gh")?;
        let body = json!({"query":query,"variables":variables}).to_string();
        let sent = child
            .stdin
            .take()
            .expect("piped stdin")
            .write_all(body.as_bytes());
        let reply = child.wait_with_output().map_err(|_| "gh failed")?;
        if sent.is_err() || !reply.status.success() {
            return Err("gh api graphql failed (check access and connectivity)".into());
        }
        let mut envelope: Value =
            serde_json::from_slice(&reply.stdout).map_err(|_| "invalid gh response")?;
        if envelope.get("errors").is_some_and(|v| v != &json!([])) || !envelope["data"].is_object()
        {
            return Err("GraphQL errors or missing data".into());
        }
        Ok(envelope["data"].take())
    }

    pub fn board(&self) -> Result<(Project, Vec<Item>)> {
        let query = [BOARD, PROJECT, ITEM].concat();
        let fetch = |after: Option<&str>| -> Result<(Project, Page<Item>)> {
            let mut data = self.call(&query, json!({"after":after}))?;
            let project = data
                .pointer_mut("/organization/projectV2")
                .filter(|p| p.is_object())
                .ok_or("project inaccessible")?;
            let page = decode(project["items"].take())?;
            Ok((decode(project.take())?, page))
        };
        let (project, mut page) = fetch(None)?;
        page.complete(
            |i| &i.id,
            |cursor| {
                let (current, next) = fetch(Some(cursor))?;
                if current != project {
                    return Err("project changed during pagination".into());
                }
                Ok(next)
            },
        )?;
        Ok((project, page.nodes))
    }

    pub fn refresh(&self, project: &Project, original: &Item) -> Result<Item> {
        let mut data = self.call(
            &[REFRESH, PROJECT, ITEM].concat(),
            json!({"item":original.id}),
        )?;
        let current: Project = decode(
            data.pointer_mut("/node/project")
                .ok_or("item inaccessible")?
                .take(),
        )?;
        let item: Item = decode(data["node"].take())?;
        let before = original.issue().ok_or("expected issue")?;
        let after = item.issue().ok_or("issue no longer accessible")?;
        if project != &current
            || original.id != item.id
            || before.id != after.id
            || before.number != after.number
            || before.repository.name_with_owner != after.repository.name_with_owner
            || item.is_archived
            || after.state != State::Open
        {
            return Err("project item changed, archived or closed".into());
        }
        Ok(item)
    }

    fn connection<T: DeserializeOwned>(
        &self,
        issue: &str,
        field: &str,
        selection: &str,
        after: Option<&str>,
    ) -> Result<Page<T>> {
        let query = format!(
            r#"
query More($issue:ID!, $after:String) {{
  node(id:$issue) {{ ... on Issue {{ id {field}(first:100, after:$after) {{
    totalCount nodes {{ {selection} }} pageInfo {{ hasNextPage endCursor }}
  }} }} }}
}}"#
        );
        let mut data = self.call(&query, json!({"issue":issue, "after":after}))?;
        if data["node"]["id"] != issue {
            return Err("issue missing or changed".into());
        }
        decode(data["node"][field].take())
    }

    pub fn allowed(&self, project: &Project, item: &mut Item, target: &str) -> Result<bool> {
        let status = item.status.as_ref().ok_or("item has no Status")?;
        if project.option(&status.name)? != status.id {
            return Err("Status option changed".into());
        }
        let Content::Issue(issue) = &mut item.content else {
            return Err("expected issue".into());
        };
        if item.is_archived
            || issue.state != State::Open
            || issue.id.trim().is_empty()
            || issue.number == 0
            || issue.repository.name_with_owner.trim().is_empty()
        {
            return Err("archived, closed or invalid issue".into());
        }
        issue.labels.complete(
            |l| &l.name,
            |cursor| self.connection(&issue.id, "labels", "name", Some(cursor)),
        )?;
        issue.blocked_by.complete(
            |d| &d.id,
            |cursor| self.connection(&issue.id, "blockedBy", "id state", Some(cursor)),
        )?;
        permitted(
            &status.name,
            target,
            &issue.labels.nodes,
            &issue.blocked_by.nodes,
            &issue.issue_dependencies_summary,
        )
    }

    pub fn set_status(&self, project: &Project, item: &mut Item, name: &str) -> Result<()> {
        let option = project.option(name)?;
        if item.status() == Some(name) {
            return Ok(());
        }
        let data = self.call(
            UPDATE,
            json!({
                "project":project.id, "field":project.field.id, "item":item.id, "option":option
            }),
        )?;
        if data["updateProjectV2ItemFieldValue"]["projectV2Item"]["id"] != item.id {
            return Err("unexpected status mutation response".into());
        }
        *item = self.refresh(project, item)?;
        if !item
            .status
            .as_ref()
            .is_some_and(|s| s.id == option && s.name == name)
        {
            return Err("Status read-back mismatch".into());
        }
        Ok(())
    }

    fn comments(&self, issue: &str) -> Result<Vec<Comment>> {
        let fetch =
            |after: Option<&str>| self.connection::<Comment>(issue, "comments", "id body", after);
        let mut page = fetch(None)?;
        page.complete(|c| &c.id, |cursor| fetch(Some(cursor)))?;
        Ok(page.nodes)
    }

    pub fn ensure_comment(
        &self,
        project: &Project,
        item: &mut Item,
        target: &str,
        body: &str,
    ) -> Result<()> {
        if !self.allowed(project, item, target)? {
            return Err("owner hold after Status change".into());
        }
        let issue = &item.issue().ok_or("expected issue")?.id;
        let matches = |c: &Comment| c.body.trim().lines().eq(body.lines());
        if self.comments(issue)?.iter().any(matches) {
            return Ok(());
        }
        let data = self.call(COMMENT, json!({"issue":issue, "body":body}))?;
        let id = data["addComment"]["commentEdge"]["node"]["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("missing comment id")?;
        if !self
            .comments(issue)?
            .iter()
            .any(|c| c.id == id && matches(c))
        {
            return Err("comment read-back mismatch".into());
        }
        Ok(())
    }
}

impl<T> Page<T> {
    fn complete(
        &mut self,
        key: fn(&T) -> &str,
        mut next: impl FnMut(&str) -> Result<Page<T>>,
    ) -> Result<()> {
        let mut cursors = HashSet::new();
        while self.page_info.has_next_page {
            let cursor = self.page_info.end_cursor.take().ok_or("missing cursor")?;
            if cursor.is_empty()
                || !cursors.insert(cursor.clone())
                || self.nodes.len() >= self.total_count
            {
                return Err("invalid pagination".into());
            }
            let page = next(&cursor)?;
            if self.total_count != page.total_count || page.nodes.is_empty() {
                return Err("connection changed during pagination".into());
            }
            self.nodes.extend(page.nodes);
            self.page_info = page.page_info;
        }
        let mut keys = HashSet::new();
        if self.nodes.len() != self.total_count
            || self
                .nodes
                .iter()
                .map(key)
                .any(|k| k.trim().is_empty() || !keys.insert(k))
        {
            return Err("incomplete or duplicate connection data".into());
        }
        Ok(())
    }
}
