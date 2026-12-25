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

#[test]
fn outbox_recovery() {
    let dir = PathBuf::from(env::var_os("T3_WAKE_STATE_DIR").expect("scratch directory"));
    let config = Config {
        state_path: dir.join("state.json"),
        heartbeat_path: dir.join("heartbeat"),
        config_dir: dir,
        url: String::new(),
        dry_run: false,
        once: true,
    };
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
