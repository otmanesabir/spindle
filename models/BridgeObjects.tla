--------------------------- MODULE BridgeObjects ---------------------------
(* Who may still be called, and what is still kept, when Soloist ends its sound (bridge/src/lib.rs). *)
(* Calls into the library and callbacks out of it never overlap, because both need the main loop's   *)
(* lock. A callback may itself call the library, which is why taking an event and finishing it are   *)
(* separate steps. The thread that receives from the app does not wait for the lock. An event may run  *)
(* in the main loop's thread or in a caller that waits, which is all the same here: see BridgeLoop.   *)
EXTENDS Naturals, Sequences

Ops == {"stream op", "context op"}

VARIABLES
    held,      \* what the caller still has a reference to
    loop,      \* the main loop's thread: "on" or "stopped"
    context,   \* "connecting", "ready", "ended"
    stream,    \* "new", "creating", "ready", "ended"
    linked,    \* whether each still has its callbacks and place in the lists
    link,      \* the connection to the app is open, with a thread receiving from it
    queue,     \* events for the main loop
    running,   \* the event whose callback is being run, or "none"
    op,        \* the state of one operation of each kind, "none" when the caller has none
    last,      \* what the last step did: whose data it called back with, and what a write returned
    gone,      \* whose callback data the caller has freed
    alive      \* the app is there

vars == <<held, loop, context, stream, linked, link, queue, running, op, last, gone, alive>>

Nothing == [called |-> {}, wrote |-> "nothing", frees |-> 0]
Called(who) == [Nothing EXCEPT !.called = who]

Front == IF queue = <<>> THEN "none" ELSE Head(queue)
Rest == IF queue = <<>> THEN <<>> ELSE Tail(queue)
Waiting == {queue[i]: i \in DOMAIN queue}
About(event) == IF event \in {"ready", "context op"} THEN "context" ELSE "stream"

TypeOK ==
    /\ held \subseteq {"context", "stream"}
    /\ linked \subseteq {"context", "stream"}
    /\ op \in [Ops -> {"none", "running", "done", "cancelled"}]
    /\ link \in BOOLEAN
    /\ gone \subseteq {"context", "stream"}

Init ==
    /\ held = {"context", "stream"} /\ linked = {"context", "stream"}
    /\ loop = "on" /\ context = "connecting" /\ stream = "new" /\ link = FALSE
    /\ queue = <<"ready">> /\ running = "none" /\ op = [k \in Ops |-> "none"]
    /\ last = Nothing /\ gone = {} /\ alive = TRUE

----------------------------------------------------------------------------
\* BEGIN ACTIONS
\* MainLoop::cancel. An operation that is being reported right now is no longer in the queue.
Without(who) == SelectSeq(queue, LAMBDA event: About(event) \notin who)
Cancelled(who) == [k \in Ops |-> IF k \in Waiting /\ About(k) \in who THEN "cancelled" ELSE op[k]]

\* MainLoop::run. The event is only taken once the lock is held.
Takes(event) ==
    /\ loop = "on"
    /\ running = "none"
    /\ Front = event

RunReady ==
    /\ Takes("ready")
    /\ running' = "ready"
    /\ context' = "ready"
    /\ last' = Called({"context"})
    /\ queue' = Rest
    /\ UNCHANGED <<held, loop, stream, linked, link, op, gone, alive>>

RunOpen ==
    /\ Takes("open")
    /\ running' = "open"
    /\ alive
    /\ stream' = "ready"
    /\ link' = TRUE
    /\ last' = Called({"stream"})
    /\ queue' = Rest
    /\ UNCHANGED <<held, loop, context, linked, op, gone, alive>>

\* The stream ended or could not be opened: one callback says so, and none follow.
RunEnd ==
    /\ Takes("end") \/ (Takes("open") /\ ~alive)
    /\ running' = "end"
    /\ stream' = "ended"
    /\ linked' = linked \ {"stream"}
    /\ last' = Called({"stream"})
    /\ queue' = Without({"stream"})
    /\ op' = Cancelled({"stream"})
    /\ UNCHANGED <<held, loop, context, link, gone, alive>>

\* The sound started or ran out.
RunNotice ==
    /\ Takes("notice")
    /\ running' = "notice"
    /\ last' = Called({"stream"})
    /\ queue' = Rest
    /\ UNCHANGED <<held, loop, context, stream, linked, link, op, gone, alive>>

RunOp(k) ==
    /\ Takes(k)
    /\ running' = k
    /\ last' = Called({About(k)})
    /\ queue' = Rest
    /\ UNCHANGED <<held, loop, context, stream, linked, link, op, gone, alive>>

Finish ==
    /\ running # "none"
    /\ op' = [k \in Ops |-> IF k = running THEN "done" ELSE op[k]]
    /\ running' = "none"
    /\ last' = Nothing
    /\ UNCHANGED <<held, loop, context, stream, linked, link, queue, gone, alive>>

\* The receiving thread, or a write, finds the connection closed.
Fail ==
    /\ link
    /\ link' = FALSE
    /\ queue' = Append(queue, "end")
    /\ last' = Nothing
    /\ UNCHANGED <<held, loop, context, stream, linked, running, op, gone, alive>>

Notice ==
    /\ link
    /\ queue' = Append(queue, "notice")
    /\ last' = Nothing
    /\ UNCHANGED <<held, loop, context, stream, linked, link, running, op, gone, alive>>

ConnectStream ==
    /\ stream = "new"
    /\ context = "ready"
    /\ stream' = "creating"
    /\ queue' = Append(queue, "open")
    /\ last' = Nothing
    /\ UNCHANGED <<held, loop, context, linked, link, running, op, gone, alive>>

\* Refused operations return NULL, so nothing is left to call back.
Asks(k) ==
    /\ op' = [op EXCEPT ![k] = "running"]
    /\ queue' = Append(queue, k)
    /\ last' = Nothing
    /\ UNCHANGED <<held, loop, context, stream, linked, link, running, gone, alive>>

AskStream ==
    /\ link
    /\ Asks("stream op")

AskContext ==
    /\ context = "ready"
    /\ Asks("context op")

Write ==
    /\ last' = [called |-> {}, wrote |-> IF link THEN "accepted" ELSE "refused", frees |-> IF link THEN 1 ELSE 0]
    /\ UNCHANGED <<held, loop, context, stream, linked, link, queue, running, op, gone, alive>>

\* Everything else about the stream is over at once. Its end is reported from the main loop.
DisconnectStream ==
    /\ link \/ stream = "creating"
    /\ link' = FALSE
    /\ queue' = Append(Without({"stream"}), "end")
    /\ op' = Cancelled({"stream"})
    /\ last' = Nothing
    /\ UNCHANGED <<held, loop, context, stream, linked, running, gone, alive>>

\* Context::unlink. The stream hears of its end during the call.
Heard == IF "stream" \in linked THEN {"stream"} ELSE {}

DisconnectContext ==
    /\ context \in {"connecting", "ready"}
    /\ context' = "ended"
    /\ stream' = IF Heard # {} THEN "ended" ELSE stream
    /\ last' = Called({"context"} \cup Heard)
    /\ link' = FALSE
    /\ linked' = {}
    /\ queue' = Without({"context", "stream"})
    /\ op' = Cancelled({"context", "stream"})
    /\ UNCHANGED <<held, loop, running, gone, alive>>

UnrefContext ==
    /\ held' = held \ {"context"}
    /\ stream' = IF Heard # {} THEN "ended" ELSE stream
    /\ last' = Called(Heard)
    /\ link' = FALSE
    /\ linked' = {}
    /\ queue' = Without({"context", "stream"})
    /\ op' = Cancelled({"context", "stream"})
    /\ UNCHANGED <<loop, context, running, gone, alive>>

\* Letting go of a stream ends it without a word.
UnrefStream ==
    /\ held' = held \ {"stream"}
    /\ link' = FALSE
    /\ linked' = linked \ {"stream"}
    /\ queue' = Without({"stream"})
    /\ op' = Cancelled({"stream"})
    /\ last' = Nothing
    /\ UNCHANGED <<loop, context, stream, running, gone, alive>>

\* END ACTIONS

\* The caller waits for the thread to end, so it cannot be in the middle of a callback.
StopLoop ==
    /\ loop = "on" /\ running = "none"
    /\ loop' = "stopped"
    /\ last' = Nothing
    /\ UNCHANGED <<held, context, stream, linked, link, queue, running, op, gone, alive>>

UnrefOp(k) ==
    /\ op[k] \in {"done", "cancelled"}
    /\ op' = [op EXCEPT ![k] = "none"]
    /\ last' = Nothing
    /\ UNCHANGED <<held, loop, context, stream, linked, link, queue, running, gone, alive>>

\* The caller frees what it gave to callbacks once it was told of the end or has let go.
FreeData(who) ==
    /\ who \notin gone
    /\ \/ who \notin held
       \/ context = "ended"
       \/ "context" \notin held
       \/ who = "stream" /\ stream = "ended"
    /\ gone' = gone \cup {who}
    /\ last' = Nothing
    /\ UNCHANGED <<held, loop, context, stream, linked, link, queue, running, op, alive>>

AppDies ==
    /\ alive
    /\ alive' = FALSE
    /\ last' = Nothing
    /\ UNCHANGED <<held, loop, context, stream, linked, link, queue, running, op, gone>>

Over == held = {} /\ gone = {"context", "stream"} /\ running = "none" /\ UNCHANGED vars

\* What the caller may do with what it still has. It disconnects a stream only once.
Connects == "stream" \in held /\ ConnectStream
Writes == "stream" \in held /\ Write
AsksStream == "stream" \in held \ gone /\ op["stream op"] = "none" /\ AskStream
AsksContext == "context" \in held \ gone /\ op["context op"] = "none" /\ AskContext
DisconnectsStream == "stream" \in held /\ "end" \notin Waiting /\ DisconnectStream
DisconnectsContext == "context" \in held /\ DisconnectContext
LetsGoOfStream == "stream" \in held /\ UnrefStream
LetsGoOfContext == "context" \in held /\ UnrefContext

\* The app's sound makes notices. One at a time is enough to have one in every place.
Notices == "notice" \notin Waiting /\ Notice
Fails == ~alive /\ Fail

Loop == RunReady \/ RunOpen \/ RunEnd \/ RunNotice \/ (\E k \in Ops: RunOp(k)) \/ Finish

Next ==
    \/ Connects \/ Writes \/ AsksStream \/ AsksContext \/ DisconnectsStream \/ DisconnectsContext \/ LetsGoOfStream \/ LetsGoOfContext
    \/ StopLoop \/ (\E k \in Ops: UnrefOp(k)) \/ (\E who \in {"context", "stream"}: FreeData(who))
    \/ Loop \/ Notices \/ Fails \/ AppDies \/ Over

Spec == Init /\ [][Next]_vars /\ WF_vars(Loop) /\ WF_vars(Fails)
----------------------------------------------------------------------------
\* No callback is given data that the caller has freed.
OnlyLiving == last.called \cap gone = {}

\* What the caller wrote is freed for it exactly once, and stays the caller's if refused.
FreedOnce ==
    /\ last.wrote = "accepted" => last.frees = 1
    /\ last.wrote = "refused" => last.frees = 0

\* A write is taken exactly while the stream is playing to the app.
Accepting == [][last'.wrote # "nothing" => (last'.wrote = "accepted") = link]_vars

\* An operation is running exactly while the main loop still has to report it.
Reported == \A k \in Ops: op[k] = "running" <=> k \in Waiting \/ k = running

\* An operation is only done once its callback ran, and one that was cancelled is never called.
Answered == [][\A k \in Ops: op[k] = "running" /\ op'[k] = "done" => running = k]_vars

\* The caller hears of a stream's end once, unless it let go of the stream first.
EndHeard == [][stream # "ended" /\ stream' = "ended" => "stream" \in last'.called]_vars
EndOnce == [][stream = "ended" => stream' = "ended" /\ "stream" \notin last'.called]_vars
ContextEndHeard == [][context # "ended" /\ context' = "ended" => "context" \in last'.called]_vars
ContextEndOnce == [][context = "ended" => context' = "ended" /\ "context" \notin last'.called]_vars

\* The main loop calls back whoever the event is about. The only other callbacks report an end.
Rightly == [][IF running = "none" /\ running' # "none" THEN last'.called = {About(running')}
              ELSE /\ "context" \in last'.called => context' = "ended"
                   /\ "stream" \in last'.called => stream' = "ended" /\ (context' = "ended" \/ "context" \notin held')]_vars
Stopped == loop = "stopped" => running = "none"

\* Only what is ready is used, and only an app that is there can be connected to.
Asked == [][/\ op["stream op"] # "running" /\ op'["stream op"] = "running" => link
            /\ op["context op"] # "running" /\ op'["context op"] = "running" => context = "ready"
            /\ stream # "creating" /\ stream' = "creating" => context = "ready"
            /\ ~link /\ link' => alive]_vars
WriteOnly == [][last'.wrote # "nothing" => UNCHANGED <<stream, link, queue, op, running, held, loop, gone, alive>>]_vars

\* After a callback there is nothing more to say about something that ended.
Silent ==
    /\ context = "ended" \/ "context" \notin held => queue = <<>> /\ linked = {}
    /\ stream = "ended" => ~link /\ \A event \in Waiting: About(event) # "stream"

\* A connection belongs to a stream that is ready and wanted.
Belongs == link => stream = "ready" /\ "stream" \in held /\ "context" \in held

StreamKept == "stream" \in held \/ link \/ \E event \in Waiting \cup {running}: event # "none" /\ About(event) = "stream"
ContextKept == "context" \in held \/ StreamKept \/ Waiting # {} \/ running # "none"

\* What the caller let go of is freed, even if the main loop was stopped before.
StreamFreed == "stream" \notin held ~> ~StreamKept
ContextFreed == held = {} ~> ~ContextKept

\* Events are not forgotten, and a dead app or a disconnect ends the stream.
Settled == \A k \in Ops: op[k] = "running" ~> op[k] # "running" \/ loop = "stopped"
Opened == stream = "creating" ~> stream # "creating" \/ loop = "stopped" \/ "stream" \notin held
Ends == stream = "ready" /\ ~link ~> stream = "ended" \/ loop = "stopped" \/ "stream" \notin held
Noticed == link /\ ~alive ~> ~link
=============================================================================
