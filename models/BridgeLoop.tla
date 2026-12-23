---------------------------- MODULE BridgeLoop ----------------------------
(* Who runs the events of the main loop (MainLoop in bridge/src/lib.rs and   *)
(* LoopLock in bridge/src/sync.rs). Soloist's threads post events with the   *)
(* lock held and may wait for the answer; the thread that receives from      *)
(* Spindle posts without it. An event must never be left lying while         *)
(* everybody sleeps, and none may run once the loop was stopped.             *)
EXTENDS Naturals, FiniteSets

Callers == {"a", "b"}
Limit == 2          \* events that may be pending at a time

VARIABLES
    owner,          \* who holds the lock: a caller, "loop" or "nobody"
    answers,        \* pending events whose callback signals
    others,         \* pending events whose callback does not
    loop,           \* "asleep", "woken", "wants lock", "running", "ended"
    at,             \* each caller: "away", "holds", "looks", "runs", "gives way", "sleeps", "woken"
    signalled,      \* callers that were signalled since they began to wait
    ran,            \* whose callback began in this step, "nobody", or "posted" if an event was added
    stop            \* "no", "asked" (stopping is set), "joined", "returned"

vars == <<owner, answers, others, loop, at, signalled, ran, stop>>
Pending == answers + others

TypeOK ==
    /\ owner \in Callers \cup {"loop", "nobody"}
    /\ answers \in 0..Limit /\ others \in 0..Limit
    /\ loop \in {"asleep", "woken", "wants lock", "running", "ended"}
    /\ at \in [Callers -> {"away", "holds", "looks", "runs", "gives way", "sleeps", "woken"}]
    /\ signalled \subseteq Callers
    /\ stop \in {"no", "asked", "joined", "returned"}

Init ==
    /\ owner = "nobody" /\ answers = 0 /\ others = 0 /\ loop = "asleep"
    /\ at = [c \in Callers |-> "away"] /\ signalled = {} /\ ran = "nobody" /\ stop = "no"

Waiting == {c \in Callers: at[c] \in {"looks", "runs", "gives way", "sleeps"}}
Notified == IF loop = "asleep" THEN "woken" ELSE loop
Asleep == [c \in Callers |-> IF at[c] = "sleeps" THEN "woken" ELSE at[c]]

----------------------------------------------------------------------------
\* BEGIN ACTIONS
Lock(c) ==
    /\ at[c] = "away"
    /\ owner = "nobody"
    /\ owner' = c
    /\ at' = [at EXCEPT ![c] = "holds"]
    /\ ran' = "nobody"
    /\ UNCHANGED <<answers, others, loop, signalled, stop>>

\* MainLoop::post by whoever holds the lock.
Ask(c, kind) ==
    /\ at[c] = "holds"
    /\ Pending < Limit
    /\ answers' = IF kind = "answer" THEN answers + 1 ELSE answers
    /\ others' = IF kind = "other" THEN others + 1 ELSE others
    /\ ran' = "posted"
    /\ UNCHANGED <<owner, loop, at, signalled, stop>>

\* MainLoop::post by the thread that receives from Spindle.
Receive ==
    /\ Pending < Limit
    /\ others' = others + 1
    /\ loop' = Notified
    /\ ran' = "posted"
    /\ UNCHANGED <<owner, answers, at, signalled, stop>>

Unlock(c) ==
    /\ at[c] = "holds"
    /\ owner' = "nobody"
    /\ at' = [at EXCEPT ![c] = "away"]
    /\ loop' = IF Pending > 0 THEN Notified ELSE loop
    /\ ran' = "nobody"
    /\ UNCHANGED <<answers, others, signalled, stop>>

\* MainLoop::wait
Wait(c) ==
    /\ at[c] = "holds"
    /\ at' = [at EXCEPT ![c] = "looks"]
    /\ signalled' = signalled \ {c}
    /\ ran' = "nobody"
    /\ UNCHANGED <<owner, answers, others, loop, stop>>

Take(kind) ==
    /\ IF kind = "answer" THEN answers > 0 ELSE others > 0
    /\ answers' = IF kind = "answer" THEN answers - 1 ELSE answers
    /\ others' = IF kind = "other" THEN others - 1 ELSE others

RunsItself(c, kind) ==
    /\ at[c] = "looks"
    /\ c \notin signalled
    /\ stop = "no"
    /\ Take(kind)
    /\ at' = IF kind = "answer" THEN [Asleep EXCEPT ![c] = "runs"] ELSE [at EXCEPT ![c] = "runs"]
    /\ signalled' = IF kind = "answer" THEN signalled \cup Waiting ELSE signalled
    /\ ran' = c
    /\ UNCHANGED <<owner, loop, stop>>

\* LoopLock::let_others_in
Ran(c) ==
    /\ at[c] = "runs"
    /\ at' = [at EXCEPT ![c] = "gives way"]
    /\ owner' = "nobody"
    /\ ran' = "nobody"
    /\ UNCHANGED <<answers, others, loop, signalled, stop>>

TakesBack(c) ==
    /\ at[c] = "gives way"
    /\ owner = "nobody"
    /\ owner' = c
    /\ at' = [at EXCEPT ![c] = "looks"]
    /\ ran' = "nobody"
    /\ UNCHANGED <<answers, others, loop, signalled, stop>>

Answered(c) ==
    /\ at[c] = "looks"
    /\ c \in signalled
    /\ at' = [at EXCEPT ![c] = "holds"]
    /\ ran' = "nobody"
    /\ UNCHANGED <<owner, answers, others, loop, signalled, stop>>

\* LoopLock::wait lets go of the lock and sleeps in one step.
Sleep(c) ==
    /\ at[c] = "looks"
    /\ c \notin signalled
    /\ Pending = 0 \/ stop # "no"
    /\ at' = [at EXCEPT ![c] = "sleeps"]
    /\ owner' = "nobody"
    /\ ran' = "nobody"
    /\ UNCHANGED <<answers, others, loop, signalled, stop>>

Wake(c) ==
    /\ at[c] = "woken"
    /\ owner = "nobody"
    /\ owner' = c
    /\ at' = [at EXCEPT ![c] = "holds"]
    /\ ran' = "nobody"
    /\ UNCHANGED <<answers, others, loop, signalled, stop>>

\* MainLoop::wait_for_event
LoopLooks ==
    /\ loop = "woken"
    /\ loop' = IF stop # "no" THEN "ended" ELSE IF Pending > 0 THEN "wants lock" ELSE "asleep"
    /\ ran' = "nobody"
    /\ UNCHANGED <<owner, answers, others, at, signalled, stop>>

LoopRuns(kind) ==
    /\ loop = "wants lock"
    /\ owner = "nobody"
    /\ Take(kind)
    /\ owner' = "loop"
    /\ loop' = "running"
    /\ at' = IF kind = "answer" THEN Asleep ELSE at
    /\ signalled' = IF kind = "answer" THEN signalled \cup Waiting ELSE signalled
    /\ ran' = "loop"
    /\ UNCHANGED stop

\* A caller that waited was faster.
LoopFindsNothing ==
    /\ loop = "wants lock"
    /\ owner = "nobody"
    /\ Pending = 0
    /\ loop' = "woken"
    /\ ran' = "nobody"
    /\ UNCHANGED <<owner, answers, others, at, signalled, stop>>

LoopRan ==
    /\ loop = "running"
    /\ owner' = "nobody"
    /\ loop' = "woken"
    /\ ran' = "nobody"
    /\ UNCHANGED <<answers, others, at, signalled, stop>>

\* pa_threaded_mainloop_stop
StopAsks ==
    /\ stop = "no"
    /\ stop' = "asked"
    /\ loop' = Notified
    /\ ran' = "nobody"
    /\ UNCHANGED <<owner, answers, others, at, signalled>>

StopJoins ==
    /\ stop = "asked"
    /\ loop = "ended"
    /\ stop' = "joined"
    /\ ran' = "nobody"
    /\ UNCHANGED <<owner, answers, others, loop, at, signalled>>

StopReturns ==
    /\ stop = "joined"
    /\ owner = "nobody"
    /\ stop' = "returned"
    /\ ran' = "nobody"
    /\ UNCHANGED <<owner, answers, others, loop, at, signalled>>
\* END ACTIONS

LoopRunsOne == \E kind \in {"answer", "other"}: LoopRuns(kind)
Caller(c) == Unlock(c) \/ Ran(c) \/ Answered(c) \/ Sleep(c)
    \/ \E kind \in {"answer", "other"}: RunsItself(c, kind)

Next ==
    \/ \E c \in Callers: Lock(c) \/ Wait(c) \/ Wake(c) \/ TakesBack(c) \/ Caller(c) \/ \E kind \in {"answer", "other"}: Ask(c, kind)
    \/ Receive \/ LoopLooks \/ LoopFindsNothing \/ LoopRunsOne \/ LoopRan
    \/ StopAsks \/ StopJoins \/ StopReturns

\* Nobody who wants the lock is passed over for ever.
Spec == Init /\ [][Next]_vars
    /\ WF_vars(LoopLooks \/ LoopRan) /\ SF_vars(LoopRunsOne \/ LoopFindsNothing)
    /\ \A c \in Callers: WF_vars(Caller(c)) /\ SF_vars(TakesBack(c) \/ Wake(c))
    /\ WF_vars(StopJoins) /\ SF_vars(StopReturns)
----------------------------------------------------------------------------
\* Callbacks and calls never overlap: whoever is inside holds the lock.
OneInside ==
    /\ \A c \in Callers: at[c] \in {"holds", "looks", "runs"} <=> owner = c
    /\ loop = "running" <=> owner = "loop"

\* What is pending has somebody who is up and will see to it.
NothingForgotten ==
    Pending > 0 /\ stop = "no" => loop \in {"woken", "wants lock", "running"} \/ owner \in Callers
        \/ \E c \in Callers: at[c] = "gives way"

\* A caller that waits only goes on after a signal, and a signal is never missed.
OnlyWhenSignalled == [][\A c \in Callers:
    /\ at[c] \in {"looks", "runs", "gives way", "sleeps", "woken"} /\ at'[c] = "holds" => c \in signalled
    /\ at'[c] = "woken" => c \in signalled'
    /\ at'[c] = "sleeps" => c \notin signalled'
    /\ at[c] = "away" => at'[c] \in {"away", "holds"}]_vars
EveryoneHears == [][answers' < answers => Waiting \subseteq signalled' /\ \A c \in Callers: at'[c] # "sleeps"]_vars

\* An event runs once, by somebody who holds the lock, and somebody who waits is not woken for it.
Rightly == [][
    /\ (ran' \in Callers \cup {"loop"} => owner' = ran' /\ Pending' = Pending - 1)
    /\ (ran' = "posted" => Pending' = Pending + 1)
    /\ (ran' = "nobody" => Pending' = Pending)
    /\ (ran' \in Callers => loop' = loop /\ at[ran'] = "looks")
    /\ (loop' = "wants lock" /\ loop # loop' => Pending > 0)
    /\ (loop = "asleep" /\ loop' # "asleep" => Pending' > 0 \/ stop' # "no")]_vars

\* The loop is left asleep while whoever holds the lock can still do the work.
Undisturbed == [][\A c \in Callers: owner = c /\ owner' = c /\ Pending' > Pending /\ loop' # loop
    => others' = others + 1]_vars

\* Once stop has returned, no callback runs and none begins.
StoppedMeansStopped == stop = "returned" => loop = "ended" /\ \A c \in Callers: at[c] # "runs"
NoneAfterStop == [][
    /\ (ran' \in Callers \cup {"loop"} => stop \in {"no", "asked"})
    /\ (stop = "returned" => stop' = stop)]_vars

\* Everything pending gets its turn, everybody answered goes on, and stopping ends.
Emptied == Pending = Limit ~> Pending < Limit \/ stop # "no"
GoesOn == \A c \in Callers: c \in signalled /\ at[c] \in {"looks", "runs", "gives way", "sleeps", "woken"} ~> at[c] = "holds"
StopEnds == stop = "asked" ~> stop = "returned"
=============================================================================
