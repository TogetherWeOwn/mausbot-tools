#![cfg(unix)]

// Exercise the shipped binary with only two fake executables on PATH. The replies
// follow GitHub's connection and mutation shapes, with synthetic values throughout.
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

fn replay(args: &[&str], replies: &[Value], success: bool) -> (String, Vec<Value>) {
    static RUN: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "omb-board-{}-{}",
        std::process::id(),
        RUN.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).expect("create replay directory");
    let script = |name: &str, body: &str| {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write fake command");
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).expect("make fake executable");
    };
    script("gh-app-token", "echo placeholder");
    script(
        "gh",
        r#"
[ "$GH_TOKEN" = placeholder ] && [ "$1 $2" = "api graphql" ] || exit 1
i=0
while [ -f "request$i" ]; do i=$((i+1)); done
IFS= read -r request
printf '%s' "$request" > "request$i"
IFS= read -r response < "reply$i" || exit 1
printf '%s' "$response"
"#,
    );
    for (n, reply) in replies.iter().enumerate() {
        fs::write(dir.join(format!("reply{n}")), format!("{reply}\n")).expect("write response");
    }
    let output = Command::new(env!("CARGO_BIN_EXE_omb-board"))
        .env_clear()
        .env("PATH", &dir)
        .current_dir(&dir)
        .args(args)
        .output()
        .expect("run binary");
    let requests: Vec<Value> = (0..)
        .map_while(|i| fs::read(dir.join(format!("request{i}"))).ok())
        .map(|bytes| serde_json::from_slice(&bytes).expect("decode request"))
        .collect();
    fs::remove_dir_all(dir).expect("remove replay directory");
    let stderr = String::from_utf8(output.stderr).expect("stderr");
    let stdout = String::from_utf8(output.stdout).expect("stdout");
    assert!(
        !stderr.contains("placeholder")
            && !stderr.contains("private")
            && !stderr.contains("panicked")
    );
    assert_eq!(output.status.success(), success, "{stderr}");
    assert_eq!(requests.len(), replies.len(), "{stderr}");
    if !success {
        assert!(stdout.is_empty());
    }
    (if success { stdout } else { stderr }, requests)
}

fn page(nodes: Value) -> Value {
    json!({"totalCount":nodes.as_array().expect("connection nodes").len(),"nodes":nodes,
           "pageInfo":{"hasNextPage":false,"endCursor":null}})
}

fn first(nodes: Value) -> Value {
    json!({"totalCount":2,"nodes":nodes,"pageInfo":{"hasNextPage":true,"endCursor":"next"}})
}

fn last(nodes: Value) -> Value {
    let mut result = page(nodes);
    result["totalCount"] = json!(2);
    result
}

fn project() -> Value {
    json!({"id":"board","field":{"id":"status","options":[
        {"id":"r","name":"Ready"},{"id":"b","name":"Blocked"},{"id":"p","name":"In progress"},
        {"id":"v","name":"Verified"},{"id":"review","name":"Review"}]}})
}

fn item(n: u32, status: &str, states: &[&str]) -> Value {
    let deps: Vec<_> = states
        .iter()
        .enumerate()
        .map(|(i, s)| json!({"id":format!("dep{i}"),"state":s}))
        .collect();
    let choice = project()["field"]["options"]
        .as_array()
        .expect("options")
        .iter()
        .find(|o| o["name"] == status)
        .expect("test Status option")
        .clone();
    json!({"id":format!("item{n}"),"isArchived":false,"status":choice,"content":{
        "__typename":"Issue","id":format!("issue{n}"),"number":n,"repository":{"nameWithOwner":"example/tools"},
        "state":"OPEN","labels":page(json!([])),"blockedBy":page(json!(deps)),
        "issueDependenciesSummary":{"totalBlockedBy":states.len(),"blockedBy":states.iter().filter(|s| **s=="OPEN").count()}
    }})
}

fn board(items: Value) -> Value {
    let mut data = project();
    data["items"] = items;
    json!({"data":{"organization":{"projectV2":data}}})
}

fn refresh(mut item: Value) -> Value {
    item["project"] = project();
    json!({"data":{"node":item}})
}

fn updated() -> Value {
    json!({"data":{"updateProjectV2ItemFieldValue":{"projectV2Item":{"id":"item1"}}}})
}

#[test]
fn ready_checks_every_page_and_filters_nonissues_holds_and_manual_blocks() {
    let mut held = item(1, "Ready", &[]);
    held["content"]["labels"] = first(json!([{"name":"other"}]));
    let mut eligible = item(2, "Blocked", &["CLOSED", "CLOSED"]);
    eligible["content"]["blockedBy"] = first(json!([{"id":"a","state":"CLOSED"}]));
    let mut closed = item(3, "Ready", &[]);
    closed["content"]["state"] = json!("CLOSED");
    let mut archived = item(4, "Ready", &[]);
    archived["isArchived"] = json!(true);
    let mut pr = item(5, "Ready", &[]);
    pr["content"] = json!({"__typename":"PullRequest"});
    let mut draft = item(6, "Ready", &[]);
    draft["content"] = json!({"__typename":"DraftIssue"});
    let mut a = first(json!([held, closed, pr, archived, draft]));
    let mut b = last(json!([
        eligible,
        item(7, "Blocked", &[]),
        item(8, "Blocked", &["CLOSED", "OPEN"]),
        item(9, "Ready", &[]),
        item(10, "Review", &[])
    ]));
    a["totalCount"] = json!(10);
    b["totalCount"] = json!(10);
    let (out, calls) = replay(
        &["ready"],
        &[
            board(a),
            board(b),
            json!({"data":{"node":{"id":"issue1","labels":last(json!([{"name":"needs-owner-approval"}]))}}}),
            json!({"data":{"node":{"id":"issue2","blockedBy":last(json!([{"id":"b","state":"CLOSED"}]))}}}),
        ],
        true,
    );
    assert_eq!(out, "example/tools#2\nexample/tools#9\n");
    for call in &calls[1..] {
        assert_eq!(call["variables"]["after"], "next");
    }
    assert!(calls.iter().all(|c| {
        c["query"]
            .as_str()
            .unwrap()
            .trim_start()
            .starts_with("query")
    }));
}

#[test]
fn incomplete_or_inaccessible_data_never_grants_permission() {
    let ok = item(1, "Blocked", &["CLOSED"]);
    let mut partial = board(page(json!([ok])));
    partial["errors"] = json!([{"message":"private"}]);
    let mut truncated = ok.clone();
    truncated["content"]["blockedBy"]["nodes"] = json!([]);
    let mut missing = ok.clone();
    missing["content"]["labels"] = Value::Null;
    let mut hidden = ok.clone();
    hidden["content"]["blockedBy"]["nodes"][0] = Value::Null;
    let mut looping = first(json!([ok]));
    looping["pageInfo"]["endCursor"] = Value::Null;
    for reply in [
        partial,
        json!({"data":{"organization":null}}),
        board(page(json!([missing]))),
        board(page(json!([truncated]))),
        board(page(json!([hidden]))),
        board(looping),
    ] {
        replay(&["unblock"], &[reply], false);
    }
}

#[test]
fn unblock_rechecks_then_verifies_and_is_idempotent() {
    let eligible = item(1, "Blocked", &["CLOSED"]);
    let before = board(page(json!([eligible])));
    let ready = item(1, "Ready", &["CLOSED"]);
    let mut hold = eligible.clone();
    hold["content"]["labels"] = page(json!([{"name":"needs-owner-approval"}]));
    for stale in [
        item(1, "Blocked", &["OPEN"]),
        item(1, "Blocked", &[]),
        item(1, "Review", &["CLOSED"]),
        hold,
    ] {
        let (out, _) = replay(&["unblock"], &[before.clone(), refresh(stale)], true);
        assert!(out.is_empty());
    }
    let (out, calls) = replay(
        &["unblock"],
        &[before, refresh(eligible), updated(), refresh(ready.clone())],
        true,
    );
    assert_eq!(
        calls[2]["variables"],
        json!({"project":"board","item":"item1","field":"status","option":"r"})
    );
    assert_eq!(out, "example/tools#1 Ready\n");
    replay(&["unblock"], &[board(page(json!([ready])))], true);
}

#[test]
fn transition_uses_exact_ids_checks_writes_and_recovers_an_uncertain_comment() {
    let args = [
        "transition",
        "example/tools#1",
        "In progress",
        "--comment",
        "verification details",
    ];
    let ready = item(1, "Ready", &[]);
    let progress = item(1, "In progress", &[]);
    let mut other = item(2, "Ready", &[]);
    other["content"]["number"] = json!(1);
    other["content"]["repository"]["nameWithOwner"] = json!("other/tools");
    let before = board(page(json!([other, ready])));
    let comments = |nodes: Value| json!({"data":{"node":{"id":"issue1","comments":nodes}}});
    let empty = comments(page(json!([])));
    let old = comments(first(json!([{"id":"old","body":"other"}])));
    let posted = comments(last(json!([{"id":"new","body":"verification details"}])));
    let added = json!({"data":{"addComment":{"commentEdge":{"node":{"id":"new"}}}}});
    let mut replies = vec![before, refresh(ready.clone()), updated(), refresh(ready)];
    let (err, _) = replay(&args, &replies, false);
    assert!(err.contains("Status unconfirmed"));
    replies[3] = refresh(progress.clone());
    replies.extend([empty.clone(), added, empty]);
    let (err, _) = replay(&args, &replies, false);
    assert!(err.contains("Status In progress verified, comment unconfirmed"));
    let retry = [
        board(page(json!([progress]))),
        refresh(progress),
        old.clone(),
        posted.clone(),
    ];
    let (_, calls) = replay(&args, &retry, true);
    assert!(
        calls
            .iter()
            .all(|c| !c["query"].as_str().unwrap().contains("mutation"))
    );
    replies.pop();
    replies.extend([old, posted]);
    let (_, calls) = replay(&args, &replies, true);
    assert_eq!(
        calls[2]["variables"],
        json!({"project":"board","item":"item1","field":"status","option":"p"})
    );
    assert!(
        calls[2]["query"]
            .as_str()
            .unwrap()
            .contains("updateProjectV2ItemFieldValue")
    );
    assert_eq!(
        calls[5]["variables"],
        json!({"issue":"issue1","body":"verification details"})
    );
    assert!(calls[5]["query"].as_str().unwrap().contains("addComment"));
}

#[test]
fn transition_refuses_holds_ambiguous_targets_and_manual_releases_but_can_retry_a_block() {
    let args = ["transition", "example/tools#1", "Ready"];
    let manual = item(1, "Blocked", &[]);
    let mut held = item(1, "Review", &[]);
    held["content"]["labels"] = page(json!([{"name":"needs-owner-approval"}]));
    let mut duplicate = item(2, "Review", &[]);
    duplicate["content"]["number"] = json!(1);
    for items in [json!([held]), json!([manual]), json!([duplicate, manual])] {
        replay(&args, &[board(page(items))], false);
    }
    let current = item(1, "Review", &[]);
    let mut ambiguous = project();
    ambiguous["field"]["options"][1]["name"] = json!("Ready");
    let mut data = board(page(json!([current])));
    data["data"]["organization"]["projectV2"]["field"] = ambiguous["field"].clone();
    let mut fresh = refresh(current);
    fresh["data"]["node"]["project"] = ambiguous;
    replay(&args, &[data, fresh], false);

    let (_, calls) = replay(
        &[
            "transition",
            "example/tools#1",
            "Blocked",
            "--comment",
            "waiting",
        ],
        &[
            board(page(json!([manual]))),
            refresh(manual),
            json!({"data":{"node":{"id":"issue1","comments":page(json!([{"id":"note","body":"waiting"}]))}}}),
        ],
        true,
    );
    assert!(
        calls
            .iter()
            .all(|c| !c["query"].as_str().unwrap().contains("mutation"))
    );
}
