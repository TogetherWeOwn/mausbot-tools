use serde_json::{Value, json};

use super::*;

const NOW: u64 = RESET + 8 * DAY;
const WINDOW: Window = Window {
    now: NOW,
    since: NOW - DAY,
};

#[test]
fn wake_outcomes_and_freshness_are_independent() {
    let wake = |kind, at, acted| json!({"kind":kind,"event_ms":at,"sent_ms":at,"acted":acted});
    let mut state = json!({"synced_ms":NOW,"wakes":[
        wake("failed", WINDOW.since, json!(false)),
        wake("cap", WINDOW.since - 1, json!(false)),
        wake("cap", NOW, json!(true)),
        wake("failed", NOW, Value::Null),
        wake("parked", NOW, json!(false))
    ]});
    let inspect = |state: &Value| {
        let mut check = Check::default();
        routing::wakes(
            serde_json::from_value(state.clone()).unwrap(),
            WINDOW,
            &mut check,
        );
        check
    };
    let check = inspect(&state);
    assert_eq!(check.issues.len(), 1);
    assert_eq!(check.issues["review unacted failed wake"], [1]);
    assert_eq!(check.history.values().sum::<usize>(), 1);
    assert!(check.unavailable.is_empty());

    state["synced_ms"] = json!(NOW - 300_001);
    state["wakes"][3]["event_ms"] = json!(NOW - 1_800_000);
    state["wakes"][3]["sent_ms"] = json!(NOW - 1_800_000);
    assert_eq!(inspect(&state).unavailable.len(), 2);
    state["wakes"][0].as_object_mut().unwrap().remove("acted");
    assert!(serde_json::from_value::<routing::State>(state).is_err());
}

#[test]
fn script_limit_counts_bytes_and_only_runner_failures_are_timeouts() {
    let routine = |id, enabled, chars, outcome| {
        json!({
            "id":id, "enabled":enabled, "script":{"code":"é".repeat(chars)},
            "scriptRun":{"at":NOW, "outcome":outcome,"output":"The script ran out of time (30 s).\nmore"}
        })
    };
    let store = json!({"version":1,"runs":[],"routines":[
        routine("a",true,4096,"quiet"), routine("b",false,4097,"failed"),
        routine("c",true,4097,"quiet"), routine("d",true,1,"failed")
    ]});
    let mut check = Check::default();
    automation::routines(serde_json::from_value(store).unwrap(), WINDOW, &mut check);
    assert!(check.unavailable.is_empty());
    assert_eq!(check.issues.len(), 2);
    assert_eq!(check.issues["reduce inline script to 8192 bytes"], [3]);
    assert_eq!(check.issues["script timed out"], [4]);
}

#[test]
fn failed_runs_distinguish_ordinary_errors_timeouts_and_missing_details() {
    let store = json!({"version":1,"routines":[
        {"id":"a","enabled":true}, {"id":"b","enabled":false}
    ],"runs":[
        {"routineId":"a","createdAt":NOW,"status":"failed","error":"private detail"},
        {"routineId":"a","createdAt":NOW,"status":"failed","errorCode":"private.code"},
        {"routineId":"a","createdAt":NOW,"status":"failed","errorCode":"routines.server.overLimit"},
        {"routineId":"a","createdAt":NOW,"status":"failed","errorCode":" ","error":""},
        {"routineId":"a","createdAt":WINDOW.since-1,"status":"failed","error":"private detail"},
        {"routineId":"b","createdAt":NOW,"status":"failed","error":"private detail"}
    ]});
    let mut check = Check::default();
    automation::routines(serde_json::from_value(store).unwrap(), WINDOW, &mut check);
    assert_eq!(check.issues["run failed"], [1, 2]);
    assert_eq!(check.issues["run timed out"], [3]);
    assert_eq!(check.unavailable["missing run failure detail"], [4]);
    assert_eq!(check.history["run failed"], 2);
}

#[test]
fn failed_scripts_are_visible_even_without_a_run_record() {
    let script = |id, output, code| {
        json!({
            "id":id, "enabled":true, "script":{"code":"return 1"},
            "scriptRun":{"at":NOW,"outcome":"failed","output":output,"errorCode":code}
        })
    };
    let store = json!({"version":1,"runs":[],"routines":[
        script("a", Some("private detail"), None),
        script("b", None, Some("private.code")),
        script("c", Some(" "), None)
    ]});
    let mut check = Check::default();
    automation::routines(serde_json::from_value(store).unwrap(), WINDOW, &mut check);
    assert_eq!(check.issues["script failed"], [1, 2]);
    assert_eq!(check.unavailable["missing script failure detail"], [3]);
}

#[test]
fn an_unrelated_conflict_is_not_a_paused_webhook() {
    let attempt = |at, reason| {
        json!({
            "webhookId":"a","statusCode":409,"outcome":"rejected","receivedAt":at,"reason":reason
        })
    };
    let store = json!({"version":1,"webhooks":[{"id":"a","enabled":false}],"attempts":[
        attempt(NOW,"Delivery in progress"), attempt(WINDOW.since-1,"This webhook is paused"),
        attempt(NOW,"This webhook is paused"), attempt(NOW,"")
    ]});
    let mut check = Check::default();
    automation::webhooks(
        serde_json::from_value(store).unwrap(),
        None,
        WINDOW,
        &mut check,
    );
    assert_eq!(check.history.values().sum::<usize>(), 1);
    assert_eq!(check.issues["redirect paused webhook caller"], [3]);
    assert_eq!(check.unavailable["unexplained webhook conflict"], [4]);
}

#[test]
fn reset_applies_only_to_accepted_memory_across_section_shapes() {
    let store = json!({"version":2,"sections":{
        "":[{"status":"accepted","updatedAt":RESET},{"status":"superseded","updatedAt":RESET-1}],
        "team":{"entries":[{"status":"accepted","updatedAt":RESET-1}]}
    }});
    let mut check = Check::default();
    hygiene::memory(serde_json::from_value(store).unwrap(), WINDOW, &mut check);
    assert!(check.unavailable.is_empty());
    assert_eq!(
        check.issues["review accepted memory from before reset"],
        [3]
    );
}
