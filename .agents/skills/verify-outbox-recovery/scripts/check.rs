include!(env!("T3_WAKE_SOURCE"));

fn questions(destinations: &[&str]) -> State {
    let mut state = State::default();
    state
        .cursors
        .insert("thread.needs_input".into(), "after".into());
    let start = now_ms() - 1_000;
    for (i, &conversation) in destinations.iter().enumerate() {
        state.queue(Queued {
            wake: Wake {
                project_id: "p-1".into(),
                kind: WakeKind::Question,
                bot: "bot-driver".into(),
                via: Some(Via::Driver),
                thread_id: format!("thread-{i}"),
                run_id: None,
                request_id: Some(format!("q{i}")),
                conversation: Some(conversation.into()),
                send_id: format!("question-{i:08}"),
                text: format!("Question {i}"),
            },
            event_ms: start + i as i64,
            notice: false,
            attempts: 0,
            sent_as: None,
            attempt: None,
        });
    }
    state
}

fn wake_ids(state: &State) -> Vec<&str> {
    let queued = state.outbox.iter().map(|q| q.wake.send_id.as_str());
    let sent = state.wakes.iter().map(|w| w.send_id.as_str());
    let mut ids: Vec<_> = queued.chain(sent).collect();
    ids.sort_unstable();
    ids
}

fn sequences<T: Copy>(choices: &[T], len: usize) -> Vec<Vec<T>> {
    if len == 0 {
        return vec![vec![]];
    }
    let mut result = Vec::new();
    for prefix in sequences(choices, len - 1) {
        for &choice in choices {
            let mut next = prefix.clone();
            next.push(choice);
            result.push(next);
        }
    }
    result
}

#[derive(Clone, Copy, Debug)]
enum Reply {
    Success,
    Timeout,
}

fn snapshot(
    config: &Config,
    mcp: &Mcp,
    mut state: State,
    prior: &[Reply],
    batches: usize,
) -> (String, State) {
    State::default()
        .save(&config.state_path, now_ms())
        .expect("reset scratch state");
    let index = std::cell::Cell::new(0);
    let at_send = std::cell::OnceCell::new();
    let attempted = std::cell::RefCell::new(HashMap::new());
    let send = |_: &str, task: Task, send_id: &str, _: &str| {
        let Task::Existing(id) = task else {
            panic!("expected a driver conversation")
        };
        let i = index.get();
        index.set(i + 1);
        let mut attempted = attempted.borrow_mut();
        attempted.insert(id.to_owned(), send_id.to_owned());
        if i == prior.len() {
            let saved = State::load(&config.state_path).expect("reload at send");
            for queued in &saved.outbox {
                let conversation = queued.wake.conversation.as_ref().expect("driver");
                assert_eq!(queued.sent_as.as_ref(), attempted.get(conversation));
                assert_eq!(
                    queued.attempt.is_some(),
                    attempted.contains_key(conversation),
                    "pre-send checkpoint must record attempt alongside sent_as"
                );
            }
            at_send.set((id.to_owned(), saved)).expect("one snapshot");
        }
        match prior.get(i) {
            Some(Reply::Timeout) => Err("openmausbot timed out after 60s".into()),
            _ => Ok(id.to_owned()),
        }
    };
    let mut routes = Routes::default();
    routes.bots.insert("driver".into(), "bot-driver".into());
    // Timeouts in a row pause sending. The next flush starts after it, with the other messages.
    while index.get() < batches {
        let sent = index.get();
        state.send_after_ms = 0;
        flush_outbox(config, mcp, &routes, &mut state, send);
        assert!(index.get() > sent, "the flush sent nothing");
    }
    assert_eq!(index.get(), batches, "check the grouping assumption");
    at_send.into_inner().expect("expected send did not happen")
}

fn scratch_config(name: &str) -> Config {
    let dir = PathBuf::from(env::var_os("T3_WAKE_STATE_DIR").expect("scratch directory")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create scratch subdir");
    Config {
        state_path: dir.join("state.json"),
        heartbeat_path: dir.join("heartbeat"),
        config_dir: dir,
        url: String::new(),
        dry_run: false,
        once: true,
    }
}

fn clear_waits(state: &mut State) {
    state.send_after_ms = 0;
    for q in &mut state.outbox {
        if let Some(a) = &mut q.attempt {
            a.retry_ms = 0;
        }
    }
    for w in &mut state.wakes {
        if let Some(r) = &mut w.recovery
            && let Some(a) = &mut r.attempt
        {
            a.retry_ms = 0;
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Wire {
    ArrivedOk,
    ArrivedCrashBeforeSave,
    ArrivedLost,
    Unreachable,
    Refused,
}

#[derive(Default)]
struct IdempotentBot {
    opened: std::cell::RefCell<HashMap<(String, String), String>>,
    by_send_id: std::cell::RefCell<HashMap<String, (String, String, String, String)>>,
    conversations_for_pair: std::cell::RefCell<HashMap<String, Vec<String>>>,
}

impl IdempotentBot {
    fn deliver(
        &self,
        bot: &str,
        task: Task,
        send_id: &str,
        text: &str,
        wire: Wire,
    ) -> Result<String, String> {
        let task_desc = format!("{task:?}");
        if let Some(prev) = self.by_send_id.borrow().get(send_id) {
            assert_eq!(
                (bot, task_desc.as_str(), text),
                (prev.0.as_str(), prev.1.as_str(), prev.2.as_str()),
                "repeat of {send_id} changed destination, task, or text"
            );
        }
        match wire {
            Wire::Unreachable => {
                Err("openmausbot exited exit status: 5: cannot reach OpenMausBot".into())
            }
            Wire::Refused if !self.by_send_id.borrow().contains_key(send_id) => {
                Err("openmausbot exited exit status: 5: not allowed".into())
            }
            Wire::ArrivedOk
            | Wire::ArrivedCrashBeforeSave
            | Wire::ArrivedLost
            | Wire::Refused => {
                let conv = if let Some(prev) = self.by_send_id.borrow().get(send_id) {
                    prev.3.clone()
                } else {
                    let conv = match task {
                        Task::Existing(id) => id.to_owned(),
                        Task::New { .. } => {
                            let mut list = self.conversations_for_pair.borrow_mut();
                            let convs = list.entry(bot.to_owned()).or_default();
                            let id = format!("conv-{bot}-{}", convs.len() + 1);
                            convs.push(id.clone());
                            id
                        }
                    };
                    self.opened
                        .borrow_mut()
                        .insert((bot.to_owned(), send_id.to_owned()), conv.clone());
                    self.by_send_id.borrow_mut().insert(
                        send_id.to_owned(),
                        (bot.to_owned(), task_desc, text.to_owned(), conv.clone()),
                    );
                    conv
                };
                match wire {
                    Wire::ArrivedLost => Err("openmausbot timed out after 60s".into()),
                    _ => Ok(conv),
                }
            }
        }
    }

    fn opened_count(&self, bot: &str) -> usize {
        self.conversations_for_pair
            .borrow()
            .get(bot)
            .map_or(0, Vec::len)
    }
}

fn thread_wake(id: &str, kind: WakeKind, event_ms: i64) -> Queued {
    let run_id = matches!(kind, WakeKind::Parked | WakeKind::Failed)
        .then(|| format!("run:thread:t-1:ordinal:{id}"));
    let request_id = matches!(kind, WakeKind::Question | WakeKind::Approval)
        .then(|| format!("req-{id}"));
    Queued {
        wake: Wake {
            project_id: "p-1".into(),
            bot: "bot-lead".into(),
            via: (kind != WakeKind::Approval).then_some(Via::Lead),
            kind,
            thread_id: "t-1".into(),
            run_id,
            request_id,
            send_id: format!("stop-{id}"),
            text: format!("[t3-wake] stop {id}"),
            conversation: None,
        },
        event_ms,
        notice: false,
        attempts: 0,
        sent_as: None,
        attempt: None,
    }
}

#[test]
fn outbox_recovery() {
    let config = scratch_config("driver-batches");
    let mcp = Mcp::new(String::new(), String::new());
    let mut checks = 0;
    let mut violations = 0;
    for destinations in (1..=4).flat_map(|len| sequences(&["a", "b", "c", "d"], len)) {
        let batches = destinations.iter().collect::<HashSet<_>>().len();
        let initial = questions(&destinations);
        let expected = wake_ids(&initial);
        assert_eq!(expected.len(), destinations.len());
        for prior in (0..batches).flat_map(|n| sequences(&[Reply::Success, Reply::Timeout], n)) {
            let (id, saved) = snapshot(&config, &mcp, initial.clone(), &prior, batches);
            assert_eq!(
                saved.cursors, initial.cursors,
                "check the cursor assumption"
            );
            checks += 1;
            let actual = wake_ids(&saved);
            if actual == expected {
                continue;
            }
            violations += 1;
            if violations == 1 {
                eprintln!(
                    "queue={destinations:?} prior={prior:?} before send {} to {id}",
                    prior.len() + 1
                );
                eprintln!(
                    "cursor={:?} expected={expected:?} recovered={actual:?}",
                    saved.cursors
                );
            }
        }
    }
    eprintln!("{violations} violations in {checks} send boundaries");
    assert_eq!(checks, 1948, "incomplete exploration");
    assert_eq!(violations, 0);
}

#[test]
fn opening_and_restart_conservation() {
    let config = scratch_config("opening-restart");
    let mcp = Mcp::new(String::new(), String::new());
    let routes = Routes {
        approval: Some("bot-lead".into()),
        escalation: Some("bot-alert".into()),
        projects: HashMap::from([(
            "p-1".to_owned(),
            decide::Route {
                bot: "bot-lead".into(),
                name: Some("P1".into()),
            },
        )]),
        ..Routes::default()
    };
    let outcomes = [
        Wire::ArrivedOk,
        Wire::ArrivedCrashBeforeSave,
        Wire::ArrivedLost,
        Wire::Unreachable,
        Wire::Refused,
    ];
    let mut checked = 0;
    for first_wire in outcomes {
        for second_wire in outcomes {
            for same_batch_split in [true, false] {
                let bot = IdempotentBot::default();
                let mut state = State::default();
                let now = now_ms() - 120_000;
                state.queue(thread_wake(
                    "1",
                    if same_batch_split {
                        WakeKind::Approval
                    } else {
                        WakeKind::Failed
                    },
                    now,
                ));
                if same_batch_split {
                    state.queue(thread_wake("2", WakeKind::Question, now + 1));
                }
                let mut added_second = same_batch_split;
                let expected = vec!["stop-1", "stop-2"];
                let step = std::cell::Cell::new(0usize);
                let crashed = std::cell::Cell::new(false);
                state.save(&config.state_path, now_ms()).expect("init save");
                for _ in 0..8 {
                    let mut current = State::load(&config.state_path).expect("reload");
                    clear_waits(&mut current);
                    if !added_second && step.get() > 0 {
                        current.queue(thread_wake("2", WakeKind::Parked, now + 1));
                        added_second = true;
                    }
                    let want: Vec<&str> = if added_second {
                        expected.clone()
                    } else {
                        vec!["stop-1"]
                    };
                    crashed.set(false);
                    flush_outbox(&config, &mcp, &routes, &mut current, |dest, task, id, text| {
                        assert!(!crashed.get(), "another send ran after the simulated crash");
                        let saved = State::load(&config.state_path).expect("disk at send");
                        assert_eq!(
                            wake_ids(&saved),
                            want,
                            "stop lost or duplicated on disk before send {id}"
                        );
                        let inflight = saved
                            .outbox
                            .iter()
                            .find(|q| q.sent_as.as_deref() == Some(id))
                            .expect("in-flight stop must be on disk");
                        let attempt = inflight
                            .attempt
                            .as_ref()
                            .expect("attempt must be persisted before send");
                        assert_eq!(attempt.target.bot, dest);
                        match task {
                            Task::New { .. } => assert_eq!(attempt.target.conversation, None),
                            Task::Existing(c) => {
                                assert_eq!(attempt.target.conversation.as_deref(), Some(c))
                            }
                        }
                        let n = step.get();
                        step.set(n + 1);
                        let wire = match n {
                            0 => first_wire,
                            1 => second_wire,
                            _ => Wire::ArrivedOk,
                        };
                        if matches!(wire, Wire::ArrivedCrashBeforeSave) {
                            // End this pass before a sibling can checkpoint the accepted send.
                            clock::skip_ms(SEND_PASS_MS);
                            crashed.set(true);
                        }
                        bot.deliver(dest, task, id, text, wire)
                    });
                    if !crashed.get() {
                        current.save(&config.state_path, now_ms()).expect("post-tick save");
                    }
                    let disk = State::load(&config.state_path).expect("check done");
                    if added_second && disk.outbox.is_empty() && disk.wakes.len() == 2 {
                        break;
                    }
                }
                let final_state = State::load(&config.state_path).expect("final");
                assert_eq!(
                    wake_ids(&final_state),
                    expected,
                    "missing stop for {first_wire:?}/{second_wire:?} split={same_batch_split}"
                );
                assert!(
                    final_state.outbox.is_empty(),
                    "outbox did not drain for {first_wire:?}/{second_wire:?}"
                );
                assert!(
                    bot.opened_count("bot-lead") <= 1,
                    "opened {} conversations for {first_wire:?}/{second_wire:?} split={same_batch_split}",
                    bot.opened_count("bot-lead")
                );
                for w in &final_state.wakes {
                    assert!(
                        !w.undelivered || w.recovery.is_some(),
                        "undelivered stop missing recorded reason: {w:?}"
                    );
                }
                checked += 1;
            }
        }
    }
    eprintln!("opening_and_restart_conservation: 0 violations in {checked} scenarios");
    assert_eq!(checked, 50);
}

#[test]
fn feed_cursor_gap_replay() {
    use serde_json::{Value, json};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let config = scratch_config("feed-gap-replay");
    let now = now_ms();
    let run1 = "run:thread:t-gap:ordinal:1";
    let run2 = "run:thread:t-gap:ordinal:2";
    let settled1 = format_iso(now - 90_000);
    let settled2 = format_iso(now - 60_000);
    let mode = Arc::new(AtomicUsize::new(0));
    let mode_srv = mode.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    thread::spawn(move || {
        let tool = |v: Value| json!({"content": [{"type": "text", "text": v.to_string()}]});
        for mut stream in listener.incoming().flatten() {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let body = loop {
                let n = stream.read(&mut chunk).unwrap_or(0);
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).into_owned();
                if let Some((h, b)) = text.split_once("\r\n\r\n") {
                    let len = h
                        .to_lowercase()
                        .split("content-length: ")
                        .nth(1)
                        .and_then(|r| r.split("\r\n").next()?.parse::<usize>().ok())
                        .unwrap_or(0);
                    if b.len() >= len || n == 0 {
                        break b.to_owned();
                    }
                } else if n == 0 {
                    break String::new();
                }
            };
            let req: Value = serde_json::from_str(&body).unwrap_or_default();
            let m = mode_srv.load(Ordering::SeqCst);
            let (status, reply) = if req["method"] == "events/poll" && m == 1 {
                ("503 Service Unavailable", "down".to_owned())
            } else {
                let result = match req["method"].as_str().unwrap_or_default() {
                    "events/poll" => {
                        let truncated = m == 2 && req["params"]["cursor"] == "c1";
                        let events = if m == 0 {
                            vec![
                                json!({"eventId": "e1", "name": "thread.run_settled", "data": {
                                    "threadId": "t-gap", "projectId": "p-1", "runId": run1,
                                    "outcome": "completed", "occurredAt": settled1
                                }}),
                                json!({"eventId": "e2", "name": "thread.run_settled", "data": {
                                    "threadId": "t-other", "projectId": "p-1",
                                    "runId": "run:thread:t-other:ordinal:1",
                                    "outcome": "completed", "occurredAt": format_iso(now_ms())
                                }}),
                            ]
                        } else {
                            vec![]
                        };
                        json!({"cursor": "c2", "events": events, "truncated": truncated, "hasMore": false, "nextPollMs": 30000})
                    }
                    _ => match req["params"]["name"].as_str().unwrap_or_default() {
                        "t3_thread_list" if req["params"]["arguments"]["statuses"][0] == "completed" => tool(json!({
                            "threads": [{
                                "threadId": "t-gap", "projectId": "p-1", "status": "completed",
                                "latestRunId": run2, "updatedAt": settled2,
                                "relationshipToParent": null, "itemCount": 2
                            }]
                        })),
                        "t3_thread_list" => tool(json!({"threads": []})),
                        "list_thread_pull_requests" => tool(json!({"pullRequests": []})),
                        _ => {
                            let tid = req["params"]["arguments"]["threadId"].as_str().unwrap_or("t-gap");
                            let (latest, run_count, at) = if m == 0 {
                                (run1, 1, &settled1)
                            } else {
                                (run2, 2, &settled2)
                            };
                            tool(json!({
                                "hasMore": false,
                                "thread": {
                                    "threadId": tid, "projectId": "p-1", "title": "Gap",
                                    "status": "completed", "latestRunId": latest,
                                    "activeRunId": null, "pendingRequestCount": 0,
                                    "pendingBackgroundTasks": [], "blockedOnThreadWait": false,
                                    "pullRequests": [], "runCount": run_count
                                },
                                "recentRuns": [{"runId": latest, "status": "completed", "completedAt": at}],
                                "items": [{"position": 1, "type": "assistant_message", "runId": latest, "text": "Done."}]
                            }))
                        }
                    },
                };
                (
                    "200 OK",
                    json!({"jsonrpc": "2.0", "id": 1, "result": result}).to_string(),
                )
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            );
        }
    });

    let routes = Routes {
        projects: HashMap::from([(
            "p-1".to_owned(),
            decide::Route {
                bot: "bot-lead".into(),
                name: Some("P1".into()),
            },
        )]),
        ..Routes::default()
    };
    let mcp = Mcp::new(url, "token".into());
    let bot = IdempotentBot::default();

    let mut state = State::default();
    state.cursors.insert("thread.run_settled".into(), "c1".into());
    let (_, done) = drain(
        &mcp,
        &routes,
        &mut state,
        &mut HashMap::new(),
        &mut HashSet::new(),
        "thread.run_settled",
    )
    .unwrap();
    assert!(!done);
    assert_eq!(state.cursors["thread.run_settled"], "c1");
    flush_outbox(&config, &mcp, &routes, &mut state, |b, t, id, txt| {
        bot.deliver(b, t, id, txt, Wire::ArrivedOk)
    });
    state.save(&config.state_path, now_ms()).unwrap();
    let mut restarted = State::load(&config.state_path).unwrap();
    let _ = drain(
        &mcp,
        &routes,
        &mut restarted,
        &mut HashMap::new(),
        &mut HashSet::new(),
        "thread.run_settled",
    )
    .unwrap();
    assert!(restarted.outbox.is_empty(), "replay must dedupe delivered stop 1");
    assert_eq!(bot.opened_count("bot-lead"), 1);

    for fault_mode in [1usize, 2usize] {
        let bot = IdempotentBot::default();
        let mut state = State {
            synced_ms: Some(now - 600_000),
            ..State::default()
        };
        state.cursors.insert("thread.run_settled".into(), "c1".into());
        state.add_wake(WakeRecord {
            send_id: decide::send_id(WakeKind::Parked, "t-gap", run1),
            thread_id: "t-gap".into(),
            kind: "parked".into(),
            bot: "bot-lead".into(),
            run_ordinal: Some(1),
            event_ms: now - 90_000,
            sent_ms: now - 10_000,
            ..WakeRecord::default()
        });
        mode.store(fault_mode, Ordering::SeqCst);
        let _ = drain(
            &mcp,
            &routes,
            &mut state,
            &mut HashMap::new(),
            &mut HashSet::new(),
            "thread.run_settled",
        );
        assert!(state.gap_from_ms.is_some(), "mode {fault_mode} must mark gap");
        state.save(&config.state_path, now_ms()).unwrap();
        let mut restarted = State::load(&config.state_path).unwrap();
        mode.store(3, Ordering::SeqCst);
        drain(
            &mcp,
            &routes,
            &mut restarted,
            &mut HashMap::new(),
            &mut HashSet::new(),
            "thread.run_settled",
        )
        .unwrap();
        reconcile_gap(&mcp, &routes, &mut restarted, &mut HashMap::new(), now_ms()).unwrap();
        flush_outbox(&config, &mcp, &routes, &mut restarted, |b, t, id, txt| {
            bot.deliver(b, t, id, txt, Wire::ArrivedOk)
        });
        let want = decide::send_id(WakeKind::Parked, "t-gap", run2);
        assert!(restarted.already_sent(&want), "mode {fault_mode} lost run 2");
        assert_eq!(bot.opened_count("bot-lead"), 1);
    }
    eprintln!("feed_cursor_gap_replay: 0 violations in 3 replay/gap scenarios");
}

#[test]
fn recovery_checkpoint_and_restart() {
    let config = scratch_config("recovery-checkpoint");
    let mcp = Mcp::new(String::new(), String::new());
    let bots = Directory::fixture();
    let routes = Routes {
        escalation: Some("bot-alert".into()),
        projects: HashMap::from([(
            "p-1".to_owned(),
            decide::Route {
                bot: "bot-lead".into(),
                name: Some("P1".into()),
            },
        )]),
        ..Routes::default()
    };
    let stages = [
        (Phase::Waiting, 0u8, "bot-lead", "stop-1-retry-1"),
        (Phase::Waiting, 2u8, "bot-alert", "stop-1-escalation"),
        (
            Phase::Escalate("delivery failed".into()),
            0u8,
            "bot-alert",
            "stop-1-escalation",
        ),
    ];
    let outcomes = [
        Wire::ArrivedOk,
        Wire::ArrivedCrashBeforeSave,
        Wire::ArrivedLost,
        Wire::Unreachable,
        Wire::Refused,
    ];
    let mut checked = 0;
    for (phase, retries, want_bot, want_id) in stages {
        for first_wire in outcomes {
            let bot = IdempotentBot::default();
            let mut wake = record(
                &thread_wake("1", WakeKind::Failed, now_ms() - FOLLOWUP_MS),
                now_ms() - FOLLOWUP_MS,
                Some(phase.clone()),
            );
            wake.undelivered = true;
            let rec = wake.recovery.as_mut().unwrap();
            rec.retries = retries;
            rec.next_ms = now_ms() - 1;
            let mut state = State::default();
            state.add_wake(wake);
            state.save(&config.state_path, now_ms()).unwrap();
            let calls = std::cell::Cell::new(0usize);
            let crashed = std::cell::Cell::new(false);
            for _ in 0..4 {
                let mut current = State::load(&config.state_path).unwrap();
                clear_waits(&mut current);
                crashed.set(false);
                follow_up(&config, &mcp, &routes, &mut current, &bots, |dest, task, id, text| {
                    let saved = State::load(&config.state_path).expect("disk at recovery send");
                    let saved_rec = saved.wakes[0]
                        .recovery
                        .as_ref()
                        .expect("recovery must be on disk before send");
                    let saved_attempt = saved_rec
                        .attempt
                        .as_ref()
                        .expect("recovery attempt must be persisted before send");
                    assert_eq!(saved_attempt.target.bot, dest);
                    let n = calls.get();
                    calls.set(n + 1);
                    if n == 0 {
                        assert_eq!(dest, want_bot);
                        assert_eq!(id, want_id);
                    }
                    let wire = if n == 0 { first_wire } else { Wire::ArrivedOk };
                    if matches!(wire, Wire::ArrivedCrashBeforeSave) {
                        crashed.set(true);
                    }
                    bot.deliver(dest, task, id, text, wire)
                });
                if !crashed.get() {
                    current.save(&config.state_path, now_ms()).unwrap();
                }
            }
            let final_state = State::load(&config.state_path).unwrap();
            let final_rec = final_state.wakes[0].recovery.as_ref().unwrap();
            assert_eq!(final_rec.attempt, None);
            assert!(bot.opened_count(want_bot) <= 1);
            if want_bot == "bot-lead" && matches!(first_wire, Wire::Refused) {
                assert_eq!(final_rec.phase, Phase::Escalated("bot-alert".into()));
                assert!(bot.opened_count("bot-alert") <= 1);
            } else if want_bot == "bot-lead" {
                assert_eq!(final_rec.retries, 1);
            } else if matches!(first_wire, Wire::Refused) {
                assert!(matches!(final_rec.phase, Phase::Unresolved(_)));
            } else {
                assert_eq!(final_rec.phase, Phase::Escalated("bot-alert".into()));
            }
            checked += 1;
        }
    }
    eprintln!("recovery_checkpoint_and_restart: 0 violations in {checked} recovery scenarios");
    assert_eq!(checked, 15);
}
