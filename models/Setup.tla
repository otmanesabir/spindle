------------------------------- MODULE Setup -------------------------------
(* What the owner has to do before music plays, and when the pairing ports   *)
(* are open: the other half of app/src/app.rs. `check.py` compares every     *)
(* step here with what the real code does.                                   *)

Stages == {"keys", "download", "failed", "outdated", "starting", "unreachable", "pairing", "signin",
           "broken", "computer", "done"}

VARIABLES
    stage,      \* what is still missing
    screen,     \* a message with or without a button, or the library
    ports,      \* whether the firewall has been told to let phones in
    event,
    effects

vars == <<stage, screen, ports, event, effects>>

Message(at) == IF at = "done" THEN "library" ELSE at
\* Messages with nothing to tap go away by themselves.
Buttons(shown) == IF shown \in {"keys", "failed", "outdated", "report saved"} THEN {"retry"}
                  ELSE IF shown = "broken" \/ shown = "report failed" THEN {"report"}
                  ELSE IF shown \in {"signin", "sign-in failed"} THEN {"sign in"} ELSE {}

TypeOK ==
    /\ stage \in Stages
    /\ screen \in (Stages \ {"done"})
           \cup {"library", "report saved", "report failed", "sign-in failed"}
    /\ ports \in BOOLEAN

Init == stage = "starting" /\ screen = "starting" /\ ports = FALSE /\ event = "start" /\ effects = {}

----------------------------------------------------------------------------
\* BEGIN ACTIONS
Ports(to) == IF stage = "pairing" /\ to # "pairing" THEN {"close ports"}
             ELSE IF to = "pairing" THEN {"open ports"} ELSE {}

Shows(to) == IF to = "done" /\ stage # "done" THEN {"load"} ELSE {}

Enter(to) ==
    /\ stage' = to
    /\ screen' = IF to = stage THEN screen ELSE Message(to)
    /\ ports' = (to = "pairing")

SetupSays(what) ==
    /\ event' = what
    /\ Enter(what)
    /\ effects' = Ports(what)

Unpaired ==
    /\ event' = "unpaired"
    /\ Enter("pairing")
    /\ effects' = {"open ports"}

Paired ==
    /\ event' = "paired"
    /\ IF stage \in {"starting", "unreachable", "pairing"}
       THEN Enter("done") /\ effects' = Ports("done") \cup Shows("done")
       ELSE effects' = {} /\ UNCHANGED <<stage, screen, ports>>

Expired ==
    /\ event' = "expired"
    /\ Enter("outdated")
    /\ effects' = Ports("outdated")

Unreachable ==
    /\ event' = "unreachable"
    /\ Enter("unreachable")
    /\ effects' = Ports("unreachable")

Broken ==
    /\ event' = "broken"
    /\ Enter("broken")
    /\ effects' = Ports("broken")

SignInNeeded ==
    /\ event' = "sign-in expired"
    /\ Enter("signin")
    /\ effects' = Ports("signin")

SignedIn ==
    /\ event' = "signed in"
    /\ Enter("done")
    /\ effects' = Ports("done") \cup Shows("done") \cup {"come forward"}

SignInFails ==
    /\ event' = "sign-in fails"
    /\ screen' = IF stage = "signin" THEN "sign-in failed" ELSE screen
    /\ effects' = {"come forward"}
    /\ UNCHANGED <<stage, ports>>

ComputerConnected ==
    /\ event' = "computer connected"
    /\ Enter("computer")
    /\ effects' = Ports("computer") \cup {"release"}

ComputerGone ==
    /\ event' = "computer gone"
    /\ IF stage \in {"computer", "keys"}
       THEN Enter("starting") /\ effects' = {"set up"}
       ELSE effects' = {} /\ UNCHANGED <<stage, screen, ports>>

TapRetry ==
    /\ event' = "tap retry"
    /\ stage' = "starting"
    /\ screen' = "starting"
    /\ ports' = FALSE
    /\ effects' = Ports("starting") \cup (IF stage = "outdated" THEN {"update"} ELSE {"set up"})

TapSignIn ==
    /\ event' = "tap sign in"
    /\ effects' = {"sign in"}
    /\ UNCHANGED <<stage, screen, ports>>

TapReport ==
    /\ event' = "tap report"
    /\ effects' = {"save report"}
    /\ UNCHANGED <<stage, screen, ports>>

ReportDone(saved) ==
    /\ event' = saved
    /\ screen' = saved
    /\ effects' = {}
    /\ UNCHANGED <<stage, ports>>
\* END ACTIONS

\* Setup work, Soloist and the network answer in any order, even long after they were asked.
Next ==
    \/ \E what \in {"keys", "download", "failed", "starting"}: SetupSays(what)
    \/ Unpaired \/ Paired \/ Unreachable \/ Expired \/ Broken \/ SignInNeeded \/ SignedIn \/ SignInFails
    \/ ComputerConnected \/ ComputerGone
    \/ "retry" \in Buttons(screen) /\ TapRetry
    \/ "sign in" \in Buttons(screen) /\ TapSignIn
    \/ "report" \in Buttons(screen) /\ TapReport
    \/ \E saved \in {"report saved", "report failed"}: ReportDone(saved)

Spec == Init /\ [][Next]_vars
----------------------------------------------------------------------------
\* The firewall lets phones in while pairing and at no other time.
PortsOnlyWhilePairing == ports = (stage = "pairing")

\* What the firewall is told always matches, and every new player start asks again.
PortsToldRight == [][
    /\ (ports' /\ ~ports => "open ports" \in effects')
    /\ (ports /\ ~ports' => "close ports" \in effects')
    /\ (event' = "unpaired" => "open ports" \in effects')
    /\ ("open ports" \in effects' => ports')
    /\ ("close ports" \in effects' => ports /\ ~ports')]_vars

\* The owner can always go on: there is a button, or something is under way that ends.
UnderWay == {"download", "starting", "unreachable", "pairing", "computer", "library"}
AlwaysAWay == Buttons(screen) # {} \/ screen \in UnderWay

\* The screen tells what is really missing.
Honest == [][
    /\ (event' \in {"unpaired", "expired", "broken", "unreachable", "sign-in expired", "computer connected"}
            => stage' = CASE event' = "unpaired" -> "pairing" [] event' = "expired" -> "outdated"
                        [] event' = "broken" -> "broken" [] event' = "unreachable" -> "unreachable"
                        [] event' = "sign-in expired" -> "signin"
                        [] OTHER -> "computer")
    /\ (event' \in {"keys", "download", "failed", "starting"} => stage' = event')
    /\ (event' = "signed in" => stage' = "done")
    /\ (event' = "paired" => stage' = IF stage \in {"starting", "unreachable", "pairing"} THEN "done" ELSE stage)
    /\ (stage' # stage => screen' = Message(stage'))
    /\ (screen' = "sign-in failed" /\ screen # screen' => event' = "sign-in fails" /\ stage = "signin")
    /\ (event' = "sign-in fails" /\ stage = "signin" => screen' = "sign-in failed")
    /\ (stage' = stage /\ screen' # screen
            => event' \in {"sign-in fails", "tap retry", "report saved", "report failed"})
    /\ (event' \in {"tap sign in", "tap report"} => UNCHANGED <<stage, screen>>)
    /\ (event' = "paired" /\ stage' = stage => UNCHANGED screen)
    /\ (event' \in {"report saved", "report failed"} => screen' = event' /\ UNCHANGED stage)]_vars

\* Every tap and every return from a computer does something.
Answered == [][
    /\ (event' = "tap retry" => stage' = "starting" /\ screen' = "starting"
            /\ (IF stage = "outdated" THEN "update" ELSE "set up") \in effects')
    /\ (event' = "tap sign in" => "sign in" \in effects')
    /\ (event' = "tap report" => "save report" \in effects')
    /\ (event' = "computer connected" => "release" \in effects')
    /\ (event' = "computer gone" /\ stage \in {"computer", "keys"}
            => "set up" \in effects' /\ stage' = "starting")
    /\ (event' = "computer gone" /\ stage \notin {"computer", "keys"}
            => effects' = {} /\ UNCHANGED <<stage, screen>>)
    /\ (event' \in {"signed in", "sign-in fails"} => "come forward" \in effects')]_vars

\* The library is fetched when it comes up, and nothing is fetched or changed for no reason.
Quiet == [][
    /\ ("load" \in effects' <=> stage' = "done" /\ stage # "done")
    /\ ("set up" \in effects' => event' \in {"tap retry", "computer gone"})
    /\ ("update" \in effects' => event' = "tap retry" /\ stage = "outdated")
    /\ ("release" \in effects' => event' = "computer connected")]_vars
=============================================================================
