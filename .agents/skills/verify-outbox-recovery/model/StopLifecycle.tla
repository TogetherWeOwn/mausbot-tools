---- MODULE StopLifecycle ----
EXTENDS Integers

\* Abstract protocol model of two reportable stops (1 and 2) on one thread for one non-fresh bot.
\* Correspondence to crates/t3-wake/src/main.rs and store.rs:
\*   PollStop            -> drain() + state.save() advancing state.cursors with queued stop
\*   PollHoldCursor      -> drain() queueing stop 1 while a deferred sibling holds state.cursors
\*   PollTruncated       -> drain() seeing poll.truncated or poll error and setting state.gap_from_ms
\*   ReconcileGap        -> reconcile_gap() queueing missed stops and clearing state.gap_from_ms
\*   CheckpointSendNew   -> boundary::checkpoint_batch() with To::New and !state.opening()
\*   CheckpointSendSaved -> boundary::checkpoint_batch() with To::Saved after state.conversations
\*   WireDeliverOk       -> boundary::deliver_checkpointed() accepted by OpenMausBot before save
\*   WireArrivedLost     -> OpenMausBot accepts and opens conv, answer lost (cli::unanswered)
\*   WireUnreachable     -> OpenMausBot unreachable (cli::unanswered, never arrived)
\*   WireRefused         -> OpenMausBot refuses; delivery_failed() records Escalate/Unresolved
\*   CommitDelivered     -> InFlightBatch::record_delivered() + remember_conversation() + state.save()
\*   CrashAndRestart     -> process dies mid-send or before post-send save; only disk state survives

Stops == {1, 2}

VARIABLES
    diskCursor,     \* 0 = before both, 1 = past stop 1, 2 = past both (state.cursors)
    diskGap,        \* BOOLEAN: state.gap_from_ms.is_some()
    diskOutbox,     \* [Stops -> {"none", "queued", "opening", "saved"}]
    diskWake,       \* [Stops -> {"none", "delivered", "recorded"}]
    diskConv,       \* BOOLEAN: state.conversations has this (bot, thread)
    inFlight,       \* 0 or s \in Stops: stop currently crossing deliver()
    pendingAck,     \* 0 or s \in Stops: stop accepted by OpenMausBot awaiting post-send save
    serverArrived,  \* SUBSET Stops: send IDs that reached OpenMausBot (deduped by send_id)
    serverConvs     \* 0..2: distinct conversations OpenMausBot opened for (bot, thread)

vars == <<diskCursor, diskGap, diskOutbox, diskWake, diskConv,
          inFlight, pendingAck, serverArrived, serverConvs>>

OpeningOther(s) ==
    \E o \in Stops : o /= s /\ diskOutbox[o] = "opening"

Idle == inFlight = 0 /\ pendingAck = 0

AllHandled ==
    /\ diskCursor = 2
    /\ ~diskGap
    /\ Idle
    /\ \A s \in Stops : diskWake[s] /= "none"

Init ==
    /\ diskCursor = 0
    /\ diskGap = FALSE
    /\ diskOutbox = [s \in Stops |-> "none"]
    /\ diskWake = [s \in Stops |-> "none"]
    /\ diskConv = FALSE
    /\ inFlight = 0
    /\ pendingAck = 0
    /\ serverArrived = {}
    /\ serverConvs = 0

\* drain() reads next stop in order, skips if already_sent, and saves cursor + outbox together.
PollStop ==
    /\ Idle
    /\ diskCursor < 2
    /\ LET s == diskCursor + 1 IN
       /\ diskCursor' = s
       /\ diskOutbox' = IF diskWake[s] = "none" /\ diskOutbox[s] = "none"
                        THEN [diskOutbox EXCEPT ![s] = "queued"]
                        ELSE diskOutbox
       /\ UNCHANGED <<diskGap, diskWake, diskConv, inFlight, pendingAck, serverArrived, serverConvs>>

\* drain() queues stop 1 while stop 2 defers the batch, leaving diskCursor at 0 for replay.
PollHoldCursor ==
    /\ Idle
    /\ diskCursor = 0
    /\ diskOutbox[1] = "none"
    /\ diskWake[1] = "none"
    /\ diskOutbox' = [diskOutbox EXCEPT ![1] = "queued"]
    /\ UNCHANGED <<diskCursor, diskGap, diskWake, diskConv, inFlight, pendingAck, serverArrived, serverConvs>>

\* drain() sees a truncated poll or error: cursor moves past unread stops and marks gap_from_ms.
PollTruncated ==
    /\ Idle
    /\ diskCursor < 2
    /\ diskCursor' = 2
    /\ diskGap' = TRUE
    /\ UNCHANGED <<diskOutbox, diskWake, diskConv, inFlight, pendingAck, serverArrived, serverConvs>>

\* reconcile_gap() queues every stop not already in wakes or outbox and closes the gap.
ReconcileGap ==
    /\ Idle
    /\ diskGap
    /\ diskOutbox' = [s \in Stops |->
        IF diskWake[s] = "none" /\ diskOutbox[s] = "none" THEN "queued" ELSE diskOutbox[s]]
    /\ diskGap' = FALSE
    /\ UNCHANGED <<diskCursor, diskWake, diskConv, inFlight, pendingAck, serverArrived, serverConvs>>

\* boundary::checkpoint_batch() for To::New (initial or unanswered repeat), guarded by State::opening().
CheckpointSendNew(s) ==
    /\ Idle
    /\ diskOutbox[s] \in {"queued", "opening"}
    /\ (~diskConv \/ diskOutbox[s] = "opening")
    /\ ~OpeningOther(s)
    /\ diskOutbox' = [diskOutbox EXCEPT ![s] = "opening"]
    /\ inFlight' = s
    /\ UNCHANGED <<diskCursor, diskGap, diskWake, diskConv, pendingAck, serverArrived, serverConvs>>

\* boundary::checkpoint_batch() for To::Saved once state.conversations remembers the conversation.
CheckpointSendSaved(s) ==
    /\ Idle
    /\ diskConv
    /\ diskOutbox[s] \in {"queued", "saved"}
    /\ diskOutbox' = [diskOutbox EXCEPT ![s] = "saved"]
    /\ inFlight' = s
    /\ UNCHANGED <<diskCursor, diskGap, diskWake, diskConv, pendingAck, serverArrived, serverConvs>>

\* OpenMausBot accepts the send and answers Ok(conv). Repeated send_id opens no second conversation.
WireDeliverOk ==
    /\ inFlight /= 0
    /\ pendingAck = 0
    /\ LET s == inFlight
           opens == diskOutbox[s] = "opening" /\ s \notin serverArrived
       IN
       /\ serverArrived' = serverArrived \cup {s}
       /\ serverConvs' = IF opens THEN serverConvs + 1 ELSE serverConvs
       /\ pendingAck' = s
       /\ inFlight' = 0
       /\ UNCHANGED <<diskCursor, diskGap, diskOutbox, diskWake, diskConv>>

\* OpenMausBot accepts the send, but the answer is lost (cli::unanswered). Outbox keeps attempt.
WireArrivedLost ==
    /\ inFlight /= 0
    /\ pendingAck = 0
    /\ LET s == inFlight
           opens == diskOutbox[s] = "opening" /\ s \notin serverArrived
       IN
       /\ serverArrived' = serverArrived \cup {s}
       /\ serverConvs' = IF opens THEN serverConvs + 1 ELSE serverConvs
       /\ inFlight' = 0
       /\ UNCHANGED <<diskCursor, diskGap, diskOutbox, diskWake, diskConv, pendingAck>>

\* OpenMausBot is unreachable (cli::unanswered, never arrived). Outbox keeps attempt.
WireUnreachable ==
    /\ inFlight /= 0
    /\ pendingAck = 0
    /\ inFlight' = 0
    /\ UNCHANGED <<diskCursor, diskGap, diskOutbox, diskWake, diskConv, pendingAck, serverArrived, serverConvs>>

\* OpenMausBot refuses the send; delivery_failed() records Escalate or Unresolved in state.wakes.
WireRefused ==
    /\ inFlight /= 0
    /\ pendingAck = 0
    /\ inFlight \notin serverArrived
    /\ diskWake' = [diskWake EXCEPT ![inFlight] = "recorded"]
    /\ diskOutbox' = [diskOutbox EXCEPT ![inFlight] = "none"]
    /\ inFlight' = 0
    /\ UNCHANGED <<diskCursor, diskGap, diskConv, pendingAck, serverArrived, serverConvs>>

\* Post-send save: record delivered wake and remember opened conversation on disk.
CommitDelivered ==
    /\ pendingAck /= 0
    /\ LET s == pendingAck IN
       /\ diskWake' = [diskWake EXCEPT ![s] = "delivered"]
       /\ diskOutbox' = [diskOutbox EXCEPT ![s] = "none"]
       /\ diskConv' = TRUE
       /\ pendingAck' = 0
       /\ UNCHANGED <<diskCursor, diskGap, inFlight, serverArrived, serverConvs>>

\* Process dies mid-send or before post-send save; only disk state survives.
CrashAndRestart ==
    /\ ~Idle
    /\ inFlight' = 0
    /\ pendingAck' = 0
    /\ UNCHANGED <<diskCursor, diskGap, diskOutbox, diskWake, diskConv, serverArrived, serverConvs>>

Done ==
    /\ AllHandled
    /\ UNCHANGED vars

Next ==
    \/ PollStop
    \/ PollHoldCursor
    \/ PollTruncated
    \/ ReconcileGap
    \/ \E s \in Stops : CheckpointSendNew(s)
    \/ \E s \in Stops : CheckpointSendSaved(s)
    \/ WireDeliverOk
    \/ WireArrivedLost
    \/ WireUnreachable
    \/ WireRefused
    \/ CommitDelivered
    \/ CrashAndRestart
    \/ Done

TypeOK ==
    /\ diskCursor \in 0..2
    /\ diskGap \in BOOLEAN
    /\ diskOutbox \in [Stops -> {"none", "queued", "opening", "saved"}]
    /\ diskWake \in [Stops -> {"none", "delivered", "recorded"}]
    /\ diskConv \in BOOLEAN
    /\ inFlight \in {0, 1, 2}
    /\ pendingAck \in {0, 1, 2}
    /\ serverArrived \subseteq Stops
    /\ serverConvs \in 0..2

NoSilentDrop ==
    \A s \in Stops :
        s > diskCursor \/ diskGap \/ diskOutbox[s] /= "none" \/ diskWake[s] /= "none"

AtMostOneConversation ==
    serverConvs <= 1

PreSendDurable ==
    inFlight /= 0 => diskOutbox[inFlight] \in {"opening", "saved"}

NoGhostDelivery ==
    \A s \in Stops :
        /\ (diskWake[s] = "delivered" => s \in serverArrived)
        /\ (diskWake[s] /= "none" => diskOutbox[s] = "none")
====
