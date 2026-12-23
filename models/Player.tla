------------------------------- MODULE Player -------------------------------
(* Starting, restarting and stopping Spotify's player (app/src/engine.rs and *)
(* set_up in app/src/run.rs). Two players must never use the same data       *)
(* folder, and none may be left behind.                                      *)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Players,      \* the players set_up starts, one after another, as numbers from 1
    MaxStarts     \* how often one may start its program before giving up

VARIABLES
    current,      \* the player set_up created last; 0 before the first
    work,         \* what the thread of set_up is doing
    keeper,       \* where the thread that looks after each player is
    stopping,     \* whether each player has been told to stop
    program,      \* the state of each player's program: "none", "runs", "gone"
    child,        \* whether the player still has to clean up after its program
    lock,         \* who holds the lock on `child`: "free", "keeper", "work"
    starts,       \* how often each player started its program
    heard         \* players whose reports the screen has believed

vars == <<current, work, keeper, stopping, program, child, lock, starts, heard>>

Init ==
    /\ current = 0 /\ work = "idle"
    /\ keeper = [p \in Players |-> "none"]
    /\ stopping = [p \in Players |-> FALSE]
    /\ program = [p \in Players |-> "none"]
    /\ child = [p \in Players |-> FALSE]
    /\ lock = [p \in Players |-> "free"]
    /\ starts = [p \in Players |-> 0]
    /\ heard = 0

TypeOK ==
    /\ work \in {"idle", "stop", "finish", "start"}
    /\ \A p \in Players:
        /\ keeper[p] \in {"none", "pause", "start", "spawn", "listen", "finish", "clean", "ended"}
        /\ program[p] \in {"none", "runs", "gone"}
        /\ lock[p] \in {"free", "keeper", "work"}

Running == {p \in Players: program[p] = "runs"}
----------------------------------------------------------------------------
\* BEGIN ACTIONS
\* A tap on Retry, a computer, or the end of Spindle: whatever runs is stopped first.
Replace ==
    /\ work = "idle"
    /\ work' = IF current = 0 THEN "start" ELSE "stop"
    /\ UNCHANGED <<current, keeper, stopping, program, child, lock, starts, heard>>

TellToStop ==
    /\ work = "stop"
    /\ stopping' = [stopping EXCEPT ![current] = TRUE]
    /\ work' = "finish"
    /\ UNCHANGED <<current, keeper, program, child, lock, starts, heard>>

\* `finish` holds the lock until the program is gone.
StopTakesLock ==
    /\ work = "finish"
    /\ lock[current] = "free"
    /\ lock' = [lock EXCEPT ![current] = "work"]
    /\ UNCHANGED <<current, work, keeper, stopping, program, child, starts, heard>>

StopEnds ==
    /\ work = "finish"
    /\ lock[current] = "work"
    /\ program' = [program EXCEPT ![current] = IF child[current] THEN "gone" ELSE @]
    /\ child' = [child EXCEPT ![current] = FALSE]
    /\ lock' = [lock EXCEPT ![current] = "free"]
    /\ work' = "start"
    /\ UNCHANGED <<current, keeper, stopping, starts, heard>>

StartNext ==
    /\ work = "start"
    /\ current + 1 \in Players
    /\ current' = current + 1
    /\ keeper' = [keeper EXCEPT ![current + 1] = "pause"]
    /\ work' = "idle"
    /\ UNCHANGED <<stopping, program, child, lock, starts, heard>>

\* The keeper checks whether to go on, waits longer after every crash, and gives up in the end.
Look(p) ==
    /\ keeper[p] = "pause"
    /\ keeper' = [keeper EXCEPT ![p] =
                    IF stopping[p] \/ starts[p] = MaxStarts THEN "ended" ELSE "start"]
    /\ UNCHANGED <<current, work, stopping, program, child, lock, starts, heard>>

\* Whether to stop is asked again under the lock, because the wait may have been long.
Ask(p) ==
    /\ keeper[p] = "start"
    /\ lock[p] = "free"
    /\ keeper' = [keeper EXCEPT ![p] = IF stopping[p] THEN "ended" ELSE "spawn"]
    /\ lock' = [lock EXCEPT ![p] = IF stopping[p] THEN "free" ELSE "keeper"]
    /\ UNCHANGED <<current, work, stopping, program, child, starts, heard>>

Spawn(p) ==
    /\ keeper[p] = "spawn"
    /\ program' = [program EXCEPT ![p] = "runs"]
    /\ child' = [child EXCEPT ![p] = TRUE]
    /\ starts' = [starts EXCEPT ![p] = @ + 1]
    /\ keeper' = [keeper EXCEPT ![p] = "listen"]
    /\ lock' = [lock EXCEPT ![p] = "free"]
    /\ UNCHANGED <<current, work, stopping, heard>>

\* The connection ends because the program ended, failed to answer, or was told to stop.
ConnectionEnds(p) ==
    /\ keeper[p] = "listen"
    /\ keeper' = [keeper EXCEPT ![p] = "finish"]
    /\ UNCHANGED <<current, work, stopping, program, child, lock, starts, heard>>

FinishTakesLock(p) ==
    /\ keeper[p] = "finish"
    /\ lock[p] = "free"
    /\ lock' = [lock EXCEPT ![p] = "keeper"]
    /\ keeper' = [keeper EXCEPT ![p] = "clean"]
    /\ UNCHANGED <<current, work, stopping, program, child, starts, heard>>

FinishEnds(p) ==
    /\ keeper[p] = "clean"
    /\ program' = [program EXCEPT ![p] = IF child[p] THEN "gone" ELSE @]
    /\ child' = [child EXCEPT ![p] = FALSE]
    /\ lock' = [lock EXCEPT ![p] = "free"]
    /\ keeper' = [keeper EXCEPT ![p] = "pause"]
    /\ UNCHANGED <<current, work, stopping, starts, heard>>

\* Reports are numbered. One that was still on its way from an earlier player is dropped.
Report(p) ==
    /\ heard' = IF p = current THEN p ELSE heard
    /\ UNCHANGED <<current, work, keeper, stopping, program, child, lock, starts>>
\* END ACTIONS

Crash(p) ==
    /\ program[p] = "runs"
    /\ program' = [program EXCEPT ![p] = "gone"]
    /\ UNCHANGED <<current, work, keeper, stopping, child, lock, starts, heard>>

Next ==
    \/ Replace \/ TellToStop \/ StopTakesLock \/ StopEnds \/ StartNext
    \/ \E p \in Players:
        \/ Look(p) \/ Ask(p) \/ Spawn(p) \/ ConnectionEnds(p) \/ FinishTakesLock(p) \/ FinishEnds(p)
        \/ keeper[p] # "none" /\ Report(p)
        \/ Crash(p)

Fairness ==
    /\ WF_vars(TellToStop) /\ SF_vars(StopTakesLock) /\ WF_vars(StopEnds) /\ WF_vars(StartNext)
    /\ \A p \in Players:
        /\ WF_vars(Look(p)) /\ SF_vars(Ask(p)) /\ WF_vars(Spawn(p))
        /\ SF_vars(FinishTakesLock(p)) /\ WF_vars(FinishEnds(p)) /\ WF_vars(keeper[p] # "none" /\ Report(p))
        /\ WF_vars(ConnectionEnds(p) /\ (program[p] # "runs" \/ stopping[p]))

Spec == Init /\ [][Next]_vars /\ Fairness
----------------------------------------------------------------------------
\* The data folder holds the pairing, and two programs would damage it.
OneAtATime == Cardinality(Running) <= 1

\* Whatever runs belongs to the player in charge, or is about to be stopped.
NothingLeftBehind == \A p \in Running: child[p] /\ p <= current

\* A new player starts only when the earlier ones are gone for good.
CleanStart == \A p \in Players: p < current => stopping[p] /\ p \notin Running

\* The screen never believes a player that has been replaced.
RightReports == [][heard' # heard => heard' = current]_vars
ReportsArrive == \A p \in Players: (p = current /\ keeper[p] = "listen") ~> (heard = p \/ current # p)

\* There is no endless restarting, and a crash is followed by a new start until then.
NoRestartLoop == \A p \in Players: starts[p] <= MaxStarts
CountsStarts == [][\A p \in Players:
    program'[p] = "runs" /\ program[p] # "runs" => starts'[p] = starts[p] + 1]_vars
ComesBack == \A p \in Players:
    (keeper[p] = "listen" /\ program[p] = "gone" /\ starts[p] < MaxStarts)
        ~> (program[p] = "runs" \/ stopping[p])

\* Stopping always ends, the lock is always given back, and every keeper thread ends.
StopsInTheEnd == work = "stop" ~> work \in {"start", "idle"}
LockReturned == \A p \in Players: lock[p] # "free" ~> lock[p] = "free"
KeepersEnd == \A p \in Players: stopping[p] ~> keeper[p] = "ended"

\* Every program that was started is cleaned up after, once, by whoever holds the lock.
CleanedUp ==
    /\ \A p \in Players: keeper[p] \in {"none", "pause", "start", "ended"} => ~child[p]
    /\ \A p \in Players: program[p] = "gone" => starts[p] > 0
    /\ (work = "start" /\ current # 0) => ~child[current]
LockNotStolen == [][\A p \in Players: lock[p] # "free" => lock'[p] \in {lock[p], "free"}
    /\ (lock[p] = "work" /\ lock'[p] = "free" => work = "finish" /\ work' = "start")]_vars

\* The lock belongs to the one who cleans up.
LockHeld == \A p \in Players:
    /\ (lock[p] = "keeper" <=> keeper[p] \in {"clean", "spawn"})
    /\ (lock[p] = "work" => work = "finish" /\ p = current)
=============================================================================
