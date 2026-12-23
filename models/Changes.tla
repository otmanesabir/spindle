------------------------------ MODULE Changes ------------------------------
(* What Spindle changes on the Kindle and has to put back (app/src/kindle.rs, *)
(* Changes). Each step below is one that power loss or a kill can follow.     *)
EXTENDS FiniteSets

Things == {"door", "bluetooth", "looking", "host"}

VARIABLES
    made,    \* what is really changed on the Kindle
    disk,    \* what the changes file says
    known,   \* what the running program believes it changed
    step,    \* where the program is; "off" when it is not running
    thing    \* what it is working on

vars == <<made, disk, known, step, thing>>

TypeOK ==
    /\ made \subseteq Things /\ disk \subseteq Things /\ known \subseteq Things
    /\ step \in {"off", "idle", "write", "make", "undo", "forget"}

Init == made = {} /\ disk = {} /\ known = {} /\ step = "off" /\ thing \in Things

----------------------------------------------------------------------------
\* BEGIN ACTIONS
\* Starting reads the file and puts everything back before doing anything else.
Start ==
    /\ step = "off"
    /\ known' = disk
    /\ step' = "undo"
    /\ UNCHANGED <<made, disk, thing>>

Want(t) ==
    /\ step = "idle"
    /\ t \notin known
    /\ known' = known \cup {t}
    /\ thing' = t
    /\ step' = "write"
    /\ UNCHANGED <<made, disk>>

Write ==
    /\ step = "write"
    /\ disk' = known
    /\ step' = "make"
    /\ UNCHANGED <<made, known, thing>>

\* The disk is full: nothing is changed that is not written down.
WriteFails ==
    /\ step = "write"
    /\ known' = known \ {thing}
    /\ step' = "idle"
    /\ UNCHANGED <<made, disk, thing>>

Make ==
    /\ step = "make"
    /\ made' = made \cup {thing}
    /\ step' = "idle"
    /\ UNCHANGED <<disk, known, thing>>

Finish ==
    /\ step = "idle"
    /\ step' = "undo"
    /\ UNCHANGED <<made, disk, known, thing>>

Undo(t) ==
    /\ step = "undo"
    /\ t \in known
    /\ made' = made \ {t}
    /\ known' = known \ {t}
    /\ UNCHANGED <<disk, step, thing>>

\* A service that does not answer leaves the change where it was. The program goes on, and what
\* is still in `known` stays in the file.
Forget ==
    /\ step = "undo"
    /\ disk' = known
    /\ step' = "forget"
    /\ UNCHANGED <<made, known, thing>>

GoOn ==
    /\ step = "forget"
    /\ step' \in {"idle", "off"}
    /\ UNCHANGED <<made, disk, known, thing>>

\* END ACTIONS

\* The disk is full: the file keeps more than is still in effect, which is harmless.
ForgetFails ==
    /\ step = "undo"
    /\ step' = "forget"
    /\ UNCHANGED <<made, disk, known, thing>>

Killed ==
    /\ step # "off"
    /\ step' = "off"
    /\ UNCHANGED <<made, disk, known, thing>>

\* Firewall rules and the add-on never outlive a restart of the Kindle. The other changes may.
Restarted ==
    /\ step' = "off"
    /\ made' \in {made \cap {"bluetooth", "looking"}, {}}
    /\ UNCHANGED <<disk, known, thing>>


Next ==
    \/ Start \/ Write \/ WriteFails \/ Make \/ Finish \/ Forget \/ ForgetFails \/ GoOn \/ Killed \/ Restarted
    \/ \E t \in Things: Want(t) \/ Undo(t)

\* The guard, or the next start, always gets to run, the owner closes Spindle at some point, and
\* services answer in the end.
Fairness ==
    /\ WF_vars(Start) /\ WF_vars(Write) /\ WF_vars(Make) /\ WF_vars(GoOn) /\ SF_vars(Finish)
    /\ \A t \in Things: SF_vars(Undo(t))

Spec == Init /\ [][Next]_vars /\ Fairness
----------------------------------------------------------------------------
\* Whatever happens, a change that is in effect can be found in the file.
Remembered == made \subseteq disk

\* A program at rest knows about every change that is in effect, so that it can undo it.
Known == step = "idle" => made \subseteq known /\ known \subseteq disk

\* Asking for a change makes it, unless it could not be written down.
Obeying ==
    step \in {"write", "make"} /\ step' = "idle" =>
        \/ thing \in made' /\ thing \in known'
        \/ step = "write" /\ thing \notin made' /\ thing \notin known'
Obeyed == [][Obeying]_vars

\* Everything known is put back before the program ends by itself.
Tried == [][step = "forget" => made \subseteq known]_vars

\* What was put back is no longer something to put back.
Clearing == \A t \in Things: step = "undo" /\ t \in made \ made' => t \notin known' \/ step' = "off"
Cleared == [][Clearing]_vars

\* Only what Spindle changed is put back, and a running program is not started again.
OnlyOwn == [][
    /\ (step = "undo" /\ step' = "undo" => made \ made' \subseteq known)
    /\ (step \notin {"off", "idle", "undo"} => step' # "undo")
    /\ (step = "undo" /\ disk' # disk => step' = "forget")]_vars

\* The file is only ever shortened once the change itself is gone.
NeverForgottenEarly == [][\A t \in disk \ disk': t \notin made']_vars

\* Nothing keeps a change in effect for good.
PutBack == \A t \in Things: t \in disk ~> t \notin made
=============================================================================
