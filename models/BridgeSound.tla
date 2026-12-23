---------------------------- MODULE BridgeSound ----------------------------
(* The sound inside the bridge (Sound, send, receive, close and the stream   *)
(* functions in bridge/src/lib.rs), counted in chunks. The player writes,    *)
(* pauses, flushes and leaves whenever it likes, while Spindle takes sound,  *)
(* hangs or disappears.                                                      *)
EXTENDS Naturals

Limit == 2        \* chunks that Spindle may hold
Writes == 4       \* chunks the player writes in this model

VARIABLES
    left,         \* chunks the player has yet to write
    waiting,      \* written but not sent
    flying,       \* sent and not yet reported as played
    written, played,   \* what the player is told, and paces itself by
    corked, playing,
    link,         \* whether the connection is in use
    app,          \* Spindle: "works", "hangs", "gone"
    reader,       \* the thread that receives: "reads", "fails", "ended"
    caller,       \* the player's thread: "free", "joins", "left"
    lock,         \* who holds the sound: "free", "caller", "reader"
    sent,         \* chunks sent in this step
    report        \* what the player is told in this step

vars == <<left, waiting, flying, written, played, corked, playing, link, app, reader, caller, lock,
          sent, report>>

Init ==
    /\ left = Writes /\ waiting = 0 /\ flying = 0 /\ written = 0 /\ played = 0
    /\ corked \in BOOLEAN /\ playing = FALSE /\ link = TRUE /\ app = "works"
    /\ reader = "reads" /\ caller = "free" /\ lock = "free" /\ sent = 0 /\ report = "none"

TypeOK ==
    /\ waiting \in 0..Writes /\ flying \in 0..Writes /\ written \in 0..Writes /\ played \in 0..Writes
    /\ reader \in {"reads", "fails", "ended"} /\ caller \in {"free", "joins", "left"}
    /\ lock \in {"free", "caller", "reader"}

Least(a, b) == IF a < b THEN a ELSE b
Quiet == sent' = 0 /\ report' = "none"
MayCall == caller = "free" /\ link /\ lock = "free"
----------------------------------------------------------------------------
\* BEGIN ACTIONS
\* `send`: hands on as much as Spindle may hold. A connection that fails is given up at once.
Room(w, f, pause) == IF pause THEN 0 ELSE Least(w, Limit - f)
Empty(w, f, pause) == w = 0 /\ f = 0 /\ ~pause
Send(w, f, pause, was) ==
    /\ sent' = Room(w, f, pause)
    /\ waiting' = w - Room(w, f, pause)
    /\ flying' = f + Room(w, f, pause)
    /\ link' = (Room(w, f, pause) = 0 \/ app = "works")
    /\ playing' = IF Empty(w, f, pause) THEN FALSE ELSE was \/ Room(w, f, pause) > 0
    /\ report' = IF ~link' THEN "failed"
                 ELSE IF Room(w, f, pause) > 0 /\ ~was THEN "started"
                 ELSE IF Empty(w, f, pause) /\ was THEN "ran out" ELSE "none"

Write ==
    /\ MayCall
    /\ left > 0
    /\ left' = left - 1
    /\ written' = written + 1
    /\ Send(waiting + 1, flying, corked, playing)
    /\ UNCHANGED <<played, corked, app, reader, caller, lock>>

Cork(pause) ==
    /\ MayCall
    /\ corked' = pause
    /\ Send(waiting, flying, pause, playing)
    /\ UNCHANGED <<left, written, played, app, reader, caller, lock>>

Flush ==
    /\ MayCall
    /\ written' = written - waiting
    /\ waiting' = 0
    /\ playing' = FALSE
    /\ Quiet
    /\ UNCHANGED <<left, flying, played, corked, link, app, reader, caller, lock>>

Played ==
    /\ reader = "reads"
    /\ link
    /\ lock = "free"
    /\ played' = played + 1
    /\ Send(waiting, flying - 1, corked, playing)
    /\ UNCHANGED <<left, written, corked, app, reader, caller, lock>>

\* The connection has ended, whoever ended it.
ReaderNotices ==
    /\ reader = "reads"
    /\ reader' = "fails"
    /\ Quiet
    /\ UNCHANGED <<left, waiting, flying, written, played, corked, playing, link, app, caller, lock>>

\* The player is only told if the connection was still in use.
ReaderEnds ==
    /\ reader = "fails"
    /\ lock = "free"
    /\ reader' = "ended"
    /\ link' = FALSE
    /\ sent' = 0
    /\ report' = IF link THEN "failed" ELSE "none"
    /\ UNCHANGED <<left, waiting, flying, written, played, corked, playing, app, caller, lock>>

\* Leaving waits for the reader, and must not hold the sound while it does.
Leave ==
    /\ caller = "free"
    /\ lock = "free"
    /\ link' = FALSE
    /\ caller' = "joins"
    /\ lock' = "free"
    /\ Quiet
    /\ UNCHANGED <<left, waiting, flying, written, played, corked, playing, app, reader>>

Joined ==
    /\ caller = "joins"
    /\ reader = "ended"
    /\ caller' = "left"
    /\ lock' = "free"
    /\ Quiet
    /\ UNCHANGED <<left, waiting, flying, written, played, corked, playing, link, app, reader>>
\* END ACTIONS

AppFails ==
    /\ app = "works"
    /\ app' \in {"hangs", "gone"}
    /\ Quiet
    /\ UNCHANGED <<left, waiting, flying, written, played, corked, playing, link, reader, caller, lock>>

Next ==
    \/ Write \/ Cork(TRUE) \/ Cork(FALSE) \/ Flush \/ Leave \/ Joined
    \/ app = "works" /\ flying > 0 /\ Played
    \/ (~link \/ app = "gone") /\ ReaderNotices
    \/ ReaderEnds \/ AppFails

Fairness ==
    /\ WF_vars(app = "works" /\ flying > 0 /\ Played)
    /\ WF_vars((~link \/ app = "gone") /\ ReaderNotices) /\ WF_vars(ReaderEnds) /\ WF_vars(Joined)

Spec == Init /\ [][Next]_vars /\ Fairness
----------------------------------------------------------------------------
Up == link /\ caller = "free"

\* Spindle never holds more than it may, so pausing is quick.
Bounded == flying <= Limit

\* The player's own count is right: what it wrote is waiting, on its way, played or flushed.
Counted == written = played + waiting + flying

\* Nothing is held back while Spindle has room, and nothing is sent after a pause.
NotHeldBack == Up /\ ~corked /\ waiting > 0 => flying = Limit
SilentWhenPaused == [][corked' => sent' = 0]_vars

\* The player hears of every start and every end of the sound, once, also around a pause.
Same == flying' = flying /\ played' = played /\ left' = left /\ corked' = corked
Told == [][link' =>
    /\ (report' = "started" <=> ~playing /\ playing')
    /\ (report' = "ran out" => playing /\ ~playing')
    /\ (playing /\ ~playing' => report' = "ran out" \/ (waiting' = 0 /\ Same))
    /\ (sent' > 0 => playing')]_vars
SoundsWhenPlaying == Up /\ playing /\ ~corked => waiting + flying > 0

\* A lost connection is reported once, and nothing is reported or sent after leaving.
FailsOnce == [][
    /\ (link /\ ~link' => report' = "failed" \/ caller' = "joins")
    /\ (report' = "failed" => link /\ ~link')
    /\ (sent' > 0 /\ app # "works" => ~link')
    /\ (link /\ ~link' => app # "works" \/ caller' = "joins")
    /\ (~link => ~link' /\ sent' = 0 /\ report' = "none")]_vars

\* Leaving happens once and in order.
InOrder == [][
    /\ <<caller, caller'>> \in {<<"free", "free">>, <<"free", "joins">>, <<"joins", "joins">>,
                               <<"joins", "left">>, <<"left", "left">>}
    /\ <<reader, reader'>> \in {<<"reads", "reads">>, <<"reads", "fails">>, <<"fails", "fails">>,
                               <<"fails", "ended">>, <<"ended", "ended">>}]_vars

\* Pauses and flushes do what they say.
Flushes == [][
    /\ (written' < written => waiting' = 0 /\ sent' = 0 /\ report' = "none" /\ ~playing' /\ link')
    /\ (waiting' < waiting => sent' = waiting - waiting' \/ written' < written)
    /\ (left' < left => left' = left - 1 /\ written' = written + 1)
    /\ (played' > played => played' = played + 1 /\ left' = left /\ written' = written)]_vars
FlushedMeansGone == [][played' >= played]_vars

\* What was written is heard, unless the player pauses, flushes or leaves, or Spindle fails.
Heard == (waiting > 0 /\ ~corked) ~> (waiting = 0 \/ corked \/ ~link \/ app # "works")
\* Leaving always ends, also while Spindle hangs, and so does the thread.
Leaves == caller = "joins" ~> caller = "left"
ReaderGone == ~link ~> reader = "ended"
Order == caller = "left" => reader = "ended" /\ ~link
=============================================================================
