------------------------------ MODULE Playback ------------------------------
(* When Spindle plays, pauses, stays awake, hides and quits: the part of      *)
(* app/src/app.rs that follows a paired and signed-in player. Anything can    *)
(* happen at any time, in any order. `check.py` compares every step here with *)
(* what the real code does.                                                   *)
EXTENDS Naturals

Outputs == {"nothing", "bluetooth", "usb"}
Playbacks == {"playing", "loading", "paused", "stopped"}

VARIABLES
    output,     \* where sound goes; "unknown" until the Kindle says so
    active,     \* whether music plays on this device rather than another one
    asked,      \* "Play here" was tapped a moment ago
    playback,   \* what the screen says
    elsewhere,  \* the screen offers "Play here"
    quiet,      \* periods of five minutes since music was heard or asked for; "2" is the limit
    hidden,     \* closed by the owner while music plays
    seen,       \* the window can be seen
    event,      \* what just happened
    effects     \* what Spindle did about it

vars == <<output, active, asked, playback, elsewhere, quiet, hidden, seen, event, effects>>

TypeOK ==
    /\ output \in Outputs \cup {"unknown"}
    /\ active \in BOOLEAN /\ asked \in BOOLEAN /\ elsewhere \in BOOLEAN
    /\ hidden \in BOOLEAN /\ seen \in BOOLEAN
    /\ playback \in Playbacks
    /\ quiet \in {"no", "0", "1", "2"}

Init ==
    /\ output = "unknown" /\ active = FALSE /\ asked = FALSE /\ playback = "stopped"
    /\ elsewhere = FALSE /\ quiet = "no" /\ hidden = FALSE /\ seen = TRUE
    /\ event = "start" /\ effects = {}

Sounding == active /\ playback \in {"playing", "loading"}
MaySleep == IF quiet = "no" THEN ~Sounding ELSE quiet = "2"
Running == "quit" \notin effects

\* Spindle's clock only runs while there is something to wait for.
Ticking == hidden \/ ~MaySleep

----------------------------------------------------------------------------
\* BEGIN ACTIONS
Since(age) == IF age = "no" THEN "0" ELSE age

Pause ==
    /\ playback' = "paused"
    /\ quiet' = "0"

SetOutput(to) ==
    /\ event' = to
    /\ output' = to
    /\ IF Sounding /\ to # output /\ (to = "nothing" \/ output \in {"bluetooth", "usb"})
       THEN Pause /\ effects' = {"pause"}
       ELSE effects' = {} /\ UNCHANGED <<playback, quiet>>
    /\ UNCHANGED <<active, asked, elsewhere, hidden, seen>>

TapPlay ==
    /\ event' = "tap play"
    /\ IF Sounding
       THEN Pause /\ effects' = {"pause"}
       ELSE IF output = "nothing"
       THEN effects' = {"listen"} /\ UNCHANGED <<playback, quiet>>
       ELSE effects' = {"resume"} /\ playback' = "loading" /\ quiet' = "0"
    /\ UNCHANGED <<output, active, asked, elsewhere, hidden, seen>>

TapSong ==
    /\ event' = "tap song"
    /\ IF output = "nothing"
       THEN effects' = {"listen"} /\ UNCHANGED <<playback, quiet>>
       ELSE effects' = {"play"} /\ playback' = "loading" /\ quiet' = "0"
    /\ UNCHANGED <<output, active, asked, elsewhere, hidden, seen>>

TapPlayHere ==
    /\ event' = "tap play here"
    /\ IF output = "nothing"
       THEN effects' = {"listen"} /\ UNCHANGED <<asked, playback, quiet>>
       ELSE effects' = {"activate"} /\ asked' = TRUE /\ playback' = "loading" /\ quiet' = "0"
    /\ UNCHANGED <<output, active, elsewhere, hidden, seen>>

TapClose ==
    /\ event' = "tap close"
    /\ IF Sounding
       THEN effects' = {"hide"} /\ hidden' = TRUE /\ seen' = FALSE
       ELSE effects' = {"quit"} /\ UNCHANGED <<hidden, seen>>
    /\ UNCHANGED <<output, active, asked, playback, elsewhere, quiet>>

TapBook ==
    /\ event' = "tap book"
    /\ effects' = {"come forward"}
    /\ hidden' = FALSE
    /\ seen' = TRUE
    /\ UNCHANGED <<output, active, asked, playback, elsewhere, quiet>>

NowActive ==
    /\ event' = "active"
    /\ active' = TRUE
    /\ elsewhere' = FALSE
    /\ asked' = FALSE
    /\ IF output = "nothing" /\ playback \in {"playing", "loading"}
       THEN Pause /\ effects' = {"pause"}
       ELSE effects' = (IF asked THEN {"resume"} ELSE {}) /\ UNCHANGED <<playback, quiet>>
    /\ UNCHANGED <<output, hidden, seen>>

NowInactive ==
    /\ event' = "inactive"
    /\ active' = FALSE
    /\ IF active
       THEN playback' = "paused" /\ elsewhere' = TRUE /\ effects' = {"find active device"}
            /\ quiet' = Since(quiet)
       ELSE effects' = {} /\ UNCHANGED <<playback, elsewhere, quiet>>
    /\ UNCHANGED <<output, asked, hidden, seen>>

NowSounding(what) ==
    /\ event' = what
    /\ UNCHANGED <<output, active, asked, elsewhere, hidden, seen>>
    /\ IF output = "nothing"
       THEN Pause /\ effects' = {"pause"}
       ELSE /\ playback' = what
            /\ quiet' = IF what = "playing" THEN "no" ELSE Since(quiet)
            /\ effects' = IF MaySleep' THEN {} ELSE {"stay awake"}

NowQuiet(what) ==
    /\ event' = what
    /\ playback' = what
    /\ quiet' = Since(quiet)
    /\ effects' = {}
    /\ UNCHANGED <<output, active, asked, elsewhere, hidden, seen>>

Refused ==
    /\ event' = "refused"
    /\ asked' = FALSE
    /\ playback' = IF playback = "loading" THEN "paused" ELSE playback
    /\ effects' = {}
    /\ UNCHANGED <<output, active, elsewhere, quiet, hidden, seen>>

NoSound ==
    /\ event' = "no sound"
    /\ Pause
    /\ effects' = {"pause"}
    /\ UNCHANGED <<output, active, asked, elsewhere, hidden, seen>>

BatteryEmpty ==
    /\ event' = "battery empty"
    /\ IF Sounding THEN Pause /\ effects' = {"pause"}
                   ELSE effects' = {} /\ UNCHANGED <<playback, quiet>>
    /\ UNCHANGED <<output, active, asked, elsewhere, hidden, seen>>

ReadyToSleep ==
    /\ event' = "ready to sleep"
    /\ effects' = IF MaySleep THEN {} ELSE {"stay awake"}
    /\ UNCHANGED <<output, active, asked, playback, elsewhere, quiet, hidden, seen>>

\* Five minutes in which nothing else happens, and then a tick.
Older(age) == IF age = "0" THEN "1" ELSE IF age = "1" THEN "2" ELSE age
Wait ==
    /\ event' = "wait"
    /\ quiet' = Older(quiet)
    /\ asked' = FALSE
    /\ UNCHANGED <<output, active, playback, elsewhere, hidden, seen>>
    /\ effects' = IF hidden /\ MaySleep' THEN {"quit"} ELSE IF MaySleep' THEN {} ELSE {"stay awake"}
\* END ACTIONS

\* Another window, such as the book the owner reads, covers Spindle or goes away.
Cover ==
    /\ event' = "cover"
    /\ seen' = (~seen /\ ~hidden)
    /\ effects' = {}
    /\ UNCHANGED <<output, active, asked, playback, elsewhere, quiet, hidden>>

Next ==
    /\ Running
    /\ \/ \E to \in Outputs: SetOutput(to)
       \/ \E what \in {"playing", "loading"}: NowSounding(what)
       \/ \E what \in {"paused", "stopped"}: NowQuiet(what)
       \/ ~hidden /\ (TapPlay \/ TapSong \/ TapClose)
       \/ ~hidden /\ elsewhere /\ TapPlayHere
       \/ TapBook \/ NowActive \/ NowInactive \/ Refused \/ NoSound \/ BatteryEmpty
       \/ ReadyToSleep \/ Cover
       \/ Ticking /\ Wait

Spec == Init /\ [][Next]_vars
----------------------------------------------------------------------------
Heard == active /\ playback = "playing"
Did(what) == what \in effects'
Same(value) == value' = value

\* Losing the output, or having it replaced, stops the music in the same step.
NoSurprise == [][
    (Sounding /\ event' \in Outputs /\ output' # output /\ (output # "unknown" \/ output' = "nothing"))
        => Did("pause") /\ ~Sounding']_vars

\* Music never goes on into nothing, not even when it is started from a phone.
NeverIntoNothing == output = "nothing" => ~Sounding

\* Only a tap makes music start.
OnlyByTap == [][
    /\ (Did("resume") => event' = "tap play" \/ (event' = "active" /\ asked))
    /\ (Did("play") => event' = "tap song")
    /\ (Did("activate") => event' = "tap play here")
    /\ (asked' /\ ~asked => event' = "tap play here")]_vars

\* A tap is answered: by music, by silence, or by looking for headphones.
TapsAnswered == [][
    /\ (event' = "tap play" /\ Sounding => Did("pause") /\ playback' = "paused")
    /\ (event' = "tap play" /\ ~Sounding /\ output # "nothing" => Did("resume") /\ playback' = "loading")
    /\ (event' = "tap song" /\ output # "nothing" => Did("play") /\ playback' = "loading")
    /\ (event' \in {"tap play", "tap song", "tap play here"} /\ ~Sounding /\ output = "nothing"
            => Did("listen") /\ Same(playback) /\ Same(quiet))
    /\ (event' = "tap play here" /\ output # "nothing" => Did("activate") /\ asked' /\ playback' = "loading")
    /\ (event' = "active" /\ asked /\ output # "nothing" => Did("resume"))]_vars

\* What Soloist says is what the screen shows.
Truthful == [][
    /\ (event' \in Playbacks /\ ~(event' \in {"playing", "loading"} /\ output = "nothing")
            => playback' = event')
    /\ (event' \in {"active", "inactive"} => active' = (event' = "active"))
    /\ (event' \in Outputs => output' = event')
    /\ (event' = "refused" => playback' # "loading" /\ ~asked')
    /\ (event' = "refused" /\ playback # "loading" => Same(playback))
    /\ (event' \in {"wait", "ready to sleep", "tap book", "tap close"} => Same(playback))
    /\ (event' = "active" => ~elsewhere' /\ ~asked' /\ (Did("pause") \/ Same(playback)))
    /\ (event' = "inactive" /\ active => playback' = "paused" /\ elsewhere')]_vars

\* "Play here" is offered exactly while another device has taken over.
Offered == elsewhere => ~active

\* A flat battery and missing sound stop the music and nothing else does without being asked.
Stops == [][
    /\ (event' = "battery empty" /\ Sounding => Did("pause") /\ playback' = "paused")
    /\ (event' = "no sound" => Did("pause") /\ playback' = "paused")
    /\ (Did("pause") => event' \in Outputs \cup {"tap play", "no sound", "battery empty", "playing", "loading", "active"})
    /\ (Did("pause") /\ event' \in {"playing", "loading", "active"} => output = "nothing")
    /\ (Did("pause") /\ event' \in Outputs \cup {"battery empty"} => Sounding)
    /\ (event' = "inactive" /\ ~active => effects' = {} /\ Same(playback) /\ Same(elsewhere))]_vars

\* The Kindle stays awake for music and for ten minutes after, and then sleeps.
Awake == [][
    /\ (event' \in {"ready to sleep", "wait", "playing"} /\ Heard' => Did("stay awake"))
    /\ (event' = "loading" /\ ~Did("pause") /\ quiet' # "2" => Did("stay awake"))
    /\ (Did("stay awake") => ~MaySleep')
    /\ (event' = "ready to sleep" /\ quiet \in {"0", "1"} => Did("stay awake"))
    /\ (event' = "wait" => quiet' = Older(quiet) /\ ~asked')]_vars

\* While anything still has to happen by itself, the clock runs.
ClockRuns == Running /\ (hidden \/ Heard \/ quiet \in {"0", "1"}) => Ticking

\* While the owner reads, Spindle draws nothing.
OutOfTheWay == hidden => ~seen

\* Music that is heard is never counted as quiet, and anything else is once it has begun.
QuietWhenQuiet == (playback = "playing" => quiet = "no") /\ (quiet = "no" => playback \in {"playing", "stopped"})

\* The quiet time starts with a pause, a tap or a lost connection and lasts until music is heard.
Counting == [][
    /\ (Did("pause") \/ (Did("resume") /\ event' = "tap play") \/ Did("play") \/ Did("activate")
            => quiet' = "0")
    /\ (event' \in {"paused", "stopped", "loading"} /\ ~Did("pause") => quiet' = Since(quiet))
    /\ (event' = "inactive" /\ active => quiet' = Since(quiet))
    /\ (event' \in {"paused", "stopped", "inactive"} /\ quiet # "no" => Same(quiet))
    /\ (event' = "wait" => <<quiet, quiet'>> \in {<<"no", "no">>, <<"0", "1">>, <<"1", "2">>, <<"2", "2">>})
    /\ (event' = "playing" /\ output # "nothing" => quiet' = "no")]_vars

\* Closing hides Spindle while it plays and ends it when it is quiet. Hidden and quiet, it ends
\* by itself, and never while it can be seen.
Closing == [][
    /\ (event' = "tap close" /\ Sounding => Did("hide") /\ hidden' /\ ~seen')
    /\ (event' = "tap close" /\ ~Sounding => Did("quit"))
    /\ (Did("quit") => event' = "tap close" \/ (event' = "wait" /\ hidden /\ ~Heard))
    /\ (event' = "wait" /\ hidden /\ MaySleep' => Did("quit"))
    /\ (event' = "tap book" => Did("come forward") /\ ~hidden' /\ seen')
    /\ (hidden' # hidden => event' \in {"tap close", "tap book"})
    /\ (seen' # seen => event' \in {"tap close", "tap book", "cover"})]_vars
=============================================================================
