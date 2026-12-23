-------------------------------- MODULE Sink --------------------------------
(* Feeding the Kindle's sound program (app/src/audio.rs, serve). The Kindle  *)
(* may refuse the sound, end the program or leave it hanging at any moment.  *)
EXTENDS Naturals

MaxFailures == 3
Idle == 2         \* how long the program stays open after a pause

VARIABLES
    program,      \* the Kindle's sound program: "none", "works", "stuck", "ended"
    order,        \* what the player asked for: "none", "play", "pause"
    block,        \* the sound in hand: "none", "new", "retry", "wait", "lost"
    failures,     \* in a row
    lasted,       \* whether the program has worked for a second
    corked,       \* whether the player has paused, and for how long
    told,         \* whether the owner has been told that there is no sound
    answered      \* whether the player has been told that its sound was played

vars == <<program, order, block, failures, lasted, corked, told, answered>>

Init ==
    /\ program = "none" /\ order = "none" /\ block = "none" /\ failures = 0 /\ lasted = FALSE
    /\ corked = 0 /\ told = FALSE /\ answered = TRUE

TypeOK ==
    /\ program \in {"none", "works", "stuck", "ended"}
    /\ order \in {"none", "play", "pause"}
    /\ block \in {"none", "new", "retry", "wait", "lost"}
    /\ corked \in 0..Idle
----------------------------------------------------------------------------
\* BEGIN ACTIONS
Take ==
    /\ order = "play"
    /\ block = "none"
    /\ block' = "new"
    /\ order' = "none"
    /\ corked' = 0
    /\ UNCHANGED <<program, failures, lasted, told, answered>>

Cork ==
    /\ order = "pause"
    /\ block = "none"
    /\ order' = "none"
    /\ corked' = 1
    /\ UNCHANGED <<program, block, failures, lasted, told, answered>>

Open ==
    /\ block \in {"new", "retry"}
    /\ program = "none"
    /\ program' \in {"works", "ended"}
    /\ lasted' = FALSE
    /\ UNCHANGED <<order, block, failures, corked, told, answered>>

Write ==
    /\ block \in {"new", "retry"}
    /\ program = "works"
    /\ block' = "none"
    /\ failures' = IF lasted THEN 0 ELSE failures
    /\ answered' = TRUE
    /\ UNCHANGED <<program, order, lasted, corked, told>>

\* The program has ended, or has taken nothing for three seconds. It is closed either way.
WriteFails ==
    /\ block \in {"new", "retry"}
    /\ program \in {"ended", "stuck"}
    /\ program' = "none"
    /\ block' = IF failures + 1 = MaxFailures THEN "lost" ELSE "retry"
    /\ failures' = IF failures + 1 = MaxFailures THEN 0 ELSE failures + 1
    /\ told' = (failures + 1 = MaxFailures \/ told)
    /\ UNCHANGED <<order, lasted, corked, answered>>

\* Lost sound takes as long as it would have been heard, or the song would race ahead.
Skip ==
    /\ block = "lost"
    /\ block' = "none"
    /\ answered' = TRUE
    /\ UNCHANGED <<program, order, failures, lasted, corked, told>>

\* The Kindle can only sleep once its sound program has ended.
CloseWhenIdle ==
    /\ block = "none"
    /\ order = "none"
    /\ corked = Idle
    /\ program # "none"
    /\ program' = "none"
    /\ UNCHANGED <<order, block, failures, lasted, corked, told, answered>>
\* END ACTIONS

\* The player sends its next block only after an answer.
PlayerSends ==
    /\ order = "none"
    /\ answered
    /\ order' = "play"
    /\ answered' = FALSE
    /\ told' = FALSE
    /\ UNCHANGED <<program, block, failures, lasted, corked>>

PlayerPauses ==
    /\ order = "none"
    /\ order' = "pause"
    /\ UNCHANGED <<program, block, failures, lasted, corked, told, answered>>

TimePasses ==
    \/ corked = 1 /\ corked' = 2 /\ UNCHANGED <<program, order, block, failures, lasted, told, answered>>
    \/ program = "works" /\ ~lasted /\ lasted' = TRUE
        /\ UNCHANGED <<program, order, block, failures, corked, told, answered>>

KindleFails ==
    /\ program = "works"
    /\ program' \in {"ended", "stuck"}
    /\ UNCHANGED <<order, block, failures, lasted, corked, told, answered>>

Next ==
    \/ Take \/ Cork \/ Open \/ Write \/ WriteFails \/ Skip \/ CloseWhenIdle
    \/ PlayerSends \/ PlayerPauses \/ TimePasses \/ KindleFails

Fairness ==
    WF_vars(Take \/ Cork \/ Open \/ Write \/ WriteFails \/ Skip \/ CloseWhenIdle) /\ WF_vars(TimePasses)

Spec == Init /\ [][Next]_vars /\ Fairness
----------------------------------------------------------------------------
\* Every block is answered, whatever the Kindle does, so the player never hangs.
AlwaysAnswered == ~answered ~> answered

\* The answer comes after the sound was taken or given up, never before.
AnswerIsTrue == [][answered' /\ ~answered => block # "none" /\ block' = "none" /\ (program = "works" \/ block = "lost")]_vars

\* The Kindle gets three chances in a row before the owner is told, and is told then.
ToldInTime == [][
    /\ (told' /\ ~told => failures = MaxFailures - 1 /\ block' = "lost")
    /\ (block' = "lost" /\ block # "lost" => told')
    /\ (failures' < failures => told' \/ (lasted /\ program = "works"))
    /\ (failures' > failures => failures' = failures + 1 /\ program' = "none")
    /\ (block \in {"new", "retry"} /\ program = "works" /\ program' = "works" /\ lasted /\ block' = "none"
            => failures' = 0)]_vars
NeverMore == failures < MaxFailures

\* Sound that was given up is never sent after all, and a program that failed is not used again.
NoZombie == [][
    /\ (program \in {"ended", "stuck"} => program' \in {program, "none"})
    /\ (block = "none" => block' \in {"none", "new"} /\ failures' = failures)
    /\ (block = "lost" => block' \in {"lost", "none"} /\ program' = program)
    /\ (program = "none" /\ program' # "none" => block \in {"new", "retry"} /\ ~lasted')]_vars

\* After a pause without new sound the Kindle's program ends, so that the Kindle can sleep.
Sleeps == (corked = Idle /\ block = "none" /\ order = "none") ~> (program = "none" \/ order # "none")
NotCutShort == [][program' = "none" /\ program = "works" => corked = Idle /\ order = "none"]_vars

\* The player's wishes are followed one at a time.
Orders == [][
    /\ (order = "pause" /\ order' = "none" => corked' = 1)
    /\ (order = "play" /\ order' = "none" => corked' = 0 /\ block' = "new")
    /\ (order # "none" /\ order' = "none" => block = "none")]_vars
=============================================================================
