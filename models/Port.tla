-------------------------------- MODULE Port --------------------------------
(* When Spindle turns the USB-C port around for headphones and when it puts   *)
(* it back (app/src/port.rs). Anything can be plugged in or out, and anything *)
(* can be asked, at any time. `check.py` compares every step here with what   *)
(* the real code does.                                                        *)
EXTENDS Naturals

Doubts == 2      \* looks at something that takes no power before giving up
Patience == 8    \* looks at something with power that is no sound device
Settled == 5     \* looks after which headphones have clearly worked
Early == 3       \* times in a row that headphones may be gone sooner than that

VARIABLES
    stage,      \* "resting" until the owner does something, "waiting" until something else has
                \* gone, "looking", "joining", "attached" or "checking"
    count,      \* how many looks this stage has lasted, where that matters
    early,      \* how many headphones in a row were pulled out before they had clearly worked
    trouble,    \* what the owner is told after checking
    port,       \* what is changed: "usual", "looks", or "turned" with the add-on loaded
    event,      \* what the port was seen to hold, or what was asked
    effects     \* what Spindle did about it

vars == <<stage, count, early, trouble, port, event, effects>>

Plugs == {"empty", "supply", "idle", "powered", "sound"}
Asks == {"look", "free", "busy", "taken", "rest"}
Idle == {"resting", "waiting"}

TypeOK ==
    /\ stage \in {"resting", "waiting", "looking", "joining", "attached", "checking"}
    /\ count \in 0..Patience
    /\ early \in 0..Early - 1
    /\ trouble \in {"none", "unpowered", "silent"}
    /\ port \in {"usual", "looks", "turned"}

Init ==
    /\ stage = "resting" /\ count = 0 /\ early = 0 /\ trouble = "none" /\ port = "usual"
    /\ event = "start" /\ effects = {}

----------------------------------------------------------------------------
\* BEGIN ACTIONS
Go(to, at, why) == stage' = to /\ count' = at /\ trouble' = why
Stay == UNCHANGED <<stage, count, early, trouble, port>> /\ effects' = {}

LetGo(to, why, also) ==
    /\ Go(to, 0, why)
    /\ early' = 0
    /\ port' = "usual"
    /\ effects' = {"let go"} \cup also

\* Pulled out at once: that is tried again, but not for ever.
Again(also) ==
    /\ Go("looking", 0, "none")
    /\ early' = early + 1
    /\ port' = "looks"
    /\ effects' = {"let go", "look"} \cup also

Looking(plug) ==
    /\ stage = "looking"
    /\ CASE plug = "empty" -> Go("looking", 0, "none") /\ effects' = {} /\ UNCHANGED <<port, early>>
         [] plug = "supply" -> LetGo("waiting", "none", {})
         [] plug = "idle" /\ count + 1 < Doubts -> Go("looking", count + 1, "none") /\ effects' = {} /\ UNCHANGED <<port, early>>
         [] plug = "idle" /\ count + 1 >= Doubts -> LetGo("checking", "unpowered", {})
         [] plug \in {"powered", "sound"} -> Go("joining", 0, "none") /\ port' = "turned" /\ effects' = {"join"} /\ UNCHANGED early

Joining(plug) ==
    /\ stage = "joining"
    /\ CASE plug = "sound" -> Go("attached", 0, "none") /\ effects' = {"tell"} /\ UNCHANGED <<port, early>>
         [] plug = "powered" /\ count + 1 < Patience -> Go("joining", count + 1, "none") /\ effects' = {} /\ UNCHANGED <<port, early>>
         [] plug = "powered" /\ count + 1 >= Patience -> LetGo("checking", "silent", {})
         [] plug = "empty" /\ early + 1 < Early -> Again({})
         [] plug = "empty" /\ early + 1 >= Early -> LetGo("checking", "silent", {})
         [] plug \in {"supply", "idle"} -> LetGo("checking", "silent", {})

Attached(plug) ==
    /\ stage = "attached"
    /\ CASE plug = "sound" /\ count + 1 < Settled -> Go("attached", count + 1, "none") /\ effects' = {} /\ UNCHANGED <<port, early>>
         [] plug = "sound" /\ count + 1 = Settled -> Go("attached", Settled, "none") /\ early' = 0 /\ effects' = {} /\ UNCHANGED port
         [] plug = "sound" /\ count = Settled -> Stay
         [] plug # "sound" /\ count = Settled -> Go("looking", 0, "none") /\ port' = "looks" /\ effects' = {"let go", "tell", "look"} /\ UNCHANGED early
         [] plug \in {"empty", "powered"} /\ count < Settled /\ early + 1 < Early -> Again({"tell"})
         [] plug \in {"empty", "powered"} /\ count < Settled /\ early + 1 >= Early -> LetGo("checking", "silent", {"tell"})
         [] plug \in {"supply", "idle"} /\ count < Settled -> LetGo("checking", "silent", {"tell"})

\* A computer also takes power when it is offered some. With everything put back it shows itself.
Checking(plug) ==
    /\ stage = "checking"
    /\ UNCHANGED <<port, early>>
    /\ CASE plug = "supply" -> Go("waiting", 0, "none") /\ effects' = {}
         [] plug # "supply" /\ count = 0 -> Go("checking", 1, trouble) /\ effects' = {}
         [] plug # "supply" /\ count > 0 -> Go("resting", 0, "none") /\ effects' = {IF trouble = "silent" THEN "explain silent" ELSE "explain unpowered"}

See(plug) ==
    /\ event' = plug
    /\ Looking(plug) \/ Joining(plug) \/ Attached(plug) \/ Checking(plug)

Ask(what) ==
    /\ event' = what
    /\ CASE what = "look" /\ stage \in Idle -> Go("looking", 0, "none") /\ port' = "looks" /\ effects' = {"look"} /\ UNCHANGED early
         [] what = "free" /\ stage = "waiting" -> Go("looking", 0, "none") /\ port' = "looks" /\ effects' = {"look"} /\ UNCHANGED early
         [] what = "busy" /\ stage = "resting" -> Go("waiting", 0, "none") /\ effects' = {} /\ UNCHANGED <<port, early>>
         [] what = "look" /\ stage \notin Idle -> Stay
         [] what = "free" /\ stage # "waiting" -> Stay
         [] what = "busy" /\ stage # "resting" -> Stay
         [] what = "taken" /\ stage \in {"resting", "waiting", "attached"} -> Stay
         [] what = "rest" /\ stage = "resting" -> Stay
         [] what = "rest" /\ stage = "waiting" -> Go("resting", 0, "none") /\ effects' = {} /\ UNCHANGED <<port, early>>
         [] what \in {"taken", "rest"} /\ stage = "checking" -> Go("resting", 0, "none") /\ effects' = {} /\ UNCHANGED <<port, early>>
         [] what = "taken" /\ stage \in {"looking", "joining"} -> LetGo("waiting", "none", {})
         [] what = "rest" /\ stage \in {"looking", "joining", "attached"} -> LetGo("resting", "none", {})
\* END ACTIONS

Next == (\E plug \in Plugs: See(plug)) \/ (\E what \in Asks: Ask(what))

\* While something is changed, the port is looked at again and again.
Spec == Init /\ [][Next]_vars /\ WF_vars(\E plug \in Plugs: See(plug))
----------------------------------------------------------------------------
Did(what) == what \in effects'
Poll == event' \in Plugs /\ stage \notin Idle

\* The port is only changed while Spindle looks for headphones or uses them.
AsItWas == port = "usual" <=> stage \in {"resting", "waiting", "checking"}
OnlyThen == port = "turned" <=> stage \in {"joining", "attached"}
Counted ==
    /\ (stage \in Idle => count = 0)
    /\ (stage \in Idle \cup {"checking"} => early = 0)
    /\ (stage = "attached" /\ count = Settled => early = 0)
    /\ (stage = "looking" => count < Doubts)
    /\ (stage = "joining" => count < Patience)
    /\ (trouble # "none" <=> stage = "checking")

\* The port is turned around only for something that takes power from the battery.
OnlyWhenPowered == [][
    port # "turned" /\ port' = "turned" => port = "looks" /\ event' \in {"powered", "sound"}]_vars

\* Whatever looks like a charger or computer gets a port that supplies nothing.
SupplyWins == [][Poll /\ event' = "supply" /\ (stage # "attached" \/ count < Settled) => port' = "usual"]_vars
Unplugged == [][Poll /\ port = "turned" /\ event' \in {"empty", "supply", "idle"} => port' # "turned"]_vars

\* Asleep, nothing that the Kindle reports starts a search.
Sleeps == [][event' = "rest" => port' = "usual" /\ stage' = "resting"]_vars

\* Other headphones end the search, but never the ones in use.
Taken == [][event' = "taken" => IF stage = "attached" THEN stage' = stage ELSE port' = "usual"]_vars

\* What is written down matches what is done.
Matches == [][
    /\ (Did("let go") <=> port # "usual" /\ port' # port /\ port' # "turned")
    /\ (Did("join") <=> port # "turned" /\ port' = "turned")
    /\ (Did("look") <=> port # "looks" /\ port' = "looks")]_vars

\* The rest of Spindle hears of every pair that comes or is pulled out. Before sleep it knows already.
Told == [][
    Did("tell") <=> (stage = "attached") # (stage' = "attached") /\ event' # "rest"]_vars

\* Headphones that do not work are explained once, and never tried again unasked.
Explained == [][
    /\ (Did("explain unpowered") <=> stage = "checking" /\ trouble = "unpowered" /\ count = 1 /\ Poll /\ event' # "supply")
    /\ (Did("explain silent") <=> stage = "checking" /\ trouble = "silent" /\ count = 1 /\ Poll /\ event' # "supply")
    /\ (stage' = "checking" /\ stage # "checking" =>
            trouble' = IF port = "turned" THEN "silent" ELSE "unpowered")]_vars
OnlyWhenAsked == [][
    /\ (Did("explain unpowered") \/ Did("explain silent") => stage' = "resting")
    /\ (stage = "resting" /\ port' # "usual" => event' = "look")
    /\ (stage = "resting" /\ stage' = "waiting" => event' = "busy")
    /\ (stage = "waiting" /\ port' # "usual" => event' \in {"look", "free"})]_vars
Asked == [][
    /\ (event' = "look" /\ stage \in Idle => port' = "looks")
    /\ (event' = "free" /\ stage = "waiting" => port' = "looks")]_vars

\* What had to wait goes on by itself once other headphones or a charger are gone.
Waits == [][
    /\ (event' = "busy" /\ stage \in Idle => stage' = "waiting")
    /\ (event' = "taken" /\ stage \in {"waiting", "looking", "joining"} => stage' = "waiting")
    /\ (Poll /\ event' = "supply" /\ stage \in {"looking", "checking"} => stage' = "waiting")]_vars

\* One odd answer is not enough to give up, and an empty port is watched for as long as it takes.
Patient == [][
    /\ (stage = "looking" /\ Poll /\ event' = "empty" => stage' = "looking" /\ count' = 0)
    /\ (stage = "looking" /\ Poll /\ event' = "idle" /\ count = 0 => stage' = "looking" /\ count' = 1)
    /\ (stage = "joining" /\ Poll /\ event' = "powered" /\ count + 1 < Patience => stage' = "joining" /\ count' = count + 1)
    /\ (stage = "joining" /\ Poll /\ event' = "sound" => stage' = "attached" /\ count' = 0)
    /\ (stage = "looking" /\ Poll /\ event' \in {"powered", "sound"} => stage' = "joining")
    /\ (stage = "attached" /\ Poll /\ event' = "sound" =>
            stage' = "attached" /\ count' = IF count < Settled THEN count + 1 ELSE count)
    /\ (stage = "attached" /\ Poll /\ event' # "sound" /\ count = Settled => stage' = "looking")
    /\ (stage = "attached" /\ Poll /\ event' \in {"supply", "idle"} /\ count < Settled => stage' = "checking")
    /\ (stage' # stage => count' = 0)]_vars

\* Pulled out at once, headphones are looked for again without a word, but not for ever.
Forgiving == [][
    LET gone == /\ Poll
                /\ \/ stage = "joining" /\ event' = "empty"
                   \/ stage = "attached" /\ count < Settled /\ event' \in {"empty", "powered"}
    IN  /\ (gone => stage' = IF early < Early - 1 THEN "looking" ELSE "checking")
        /\ (gone /\ stage' = "looking" => early' = early + 1)
        /\ (~gone => early' \in {0, early})
        /\ (~gone /\ stage' \in {"looking", "joining"} => early' = early)
        /\ (stage' = "attached" /\ count' < Settled => early' = early)]_vars

\* Something that does not work never keeps the port.
Ends == /\ stage = "joining" ~> stage # "joining"
        /\ stage = "checking" ~> stage # "checking"
=============================================================================
