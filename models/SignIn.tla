------------------------------- MODULE SignIn -------------------------------
(* Signing in to Spotify and keeping the sign-in: app/src/oauth.rs, sign_in  *)
(* in app/src/run.rs and Spotify::keep in app/src/spotify.rs. Spotify may    *)
(* replace the stored sign-in at every use and refuse the old one from then. *)
EXTENDS Naturals

CONSTANT Last     \* how many sign-ins Spotify hands out in this model

VARIABLES
    pages,        \* sign-in pages being served, which share one port
    page,         \* "none", "waiting", "answered", "traded"
    valid,        \* the sign-in Spotify accepts; 0 before the first
    memory,       \* the sign-in Spindle uses; 0 if none
    disk,         \* the sign-in it would find after a restart
    unsaved,      \* whether Spindle knows that it still has to save
    on,           \* whether Spindle runs
    asks,         \* whether the owner is asked to sign in
    held,         \* how long a silent visitor has kept the page busy
    reading       \* a visitor of the page: "none", "browser", "stranger", "silent"

vars == <<pages, page, valid, memory, disk, unsaved, on, asks, held, reading>>

Init ==
    /\ pages = 0 /\ page = "none" /\ valid = 0 /\ memory = 0 /\ disk = 0 /\ unsaved = FALSE
    /\ on = TRUE /\ asks = TRUE /\ held = 0 /\ reading = "none"

TypeOK ==
    /\ page \in {"none", "waiting", "answered", "traded"}
    /\ reading \in {"none", "browser", "stranger", "silent"}
    /\ held \in 0..1

\* Only keeps the model finite.
More == valid < Last
----------------------------------------------------------------------------
\* BEGIN ACTIONS
\* A second tap finds the page that is already served.
Tap ==
    /\ on
    /\ IF page = "none" THEN page' = "waiting" /\ pages' = pages + 1 ELSE UNCHANGED <<page, pages>>
    /\ UNCHANGED <<valid, memory, disk, unsaved, on, asks, held, reading>>

\* Only the visitor that brings back the secret Spindle made up is believed.
Answer ==
    /\ on
    /\ page = "waiting"
    /\ reading \in {"browser", "stranger"}
    /\ page' = IF reading = "browser" THEN "answered" ELSE "waiting"
    /\ reading' = "none"
    /\ UNCHANGED <<pages, valid, memory, disk, unsaved, on, asks, held>>

GiveUpOnVisitor ==
    /\ on
    /\ reading = "silent"
    /\ held = 1
    /\ reading' = "none"
    /\ held' = 0
    /\ UNCHANGED <<pages, page, valid, memory, disk, unsaved, on, asks>>

Trade ==
    /\ on
    /\ page = "answered"
    /\ More
    /\ valid' = valid + 1
    /\ memory' = valid + 1
    /\ unsaved' = TRUE
    /\ page' = "traded"
    /\ UNCHANGED <<pages, disk, on, asks, held, reading>>

SignedIn ==
    /\ on
    /\ page = "traded"
    /\ page' = "none"
    /\ pages' = pages - 1
    /\ asks' = FALSE
    /\ UNCHANGED <<valid, memory, disk, unsaved, on, held, reading>>

\* Spotify may answer with a new sign-in, which is used from now on, saved or not.
Refresh ==
    /\ on
    /\ memory # 0
    /\ IF memory = valid
       THEN \/ UNCHANGED <<valid, memory, unsaved, asks>>
            \/ /\ More
               /\ valid' = valid + 1
               /\ memory' = valid + 1
               /\ unsaved' = TRUE
               /\ UNCHANGED asks
       ELSE asks' = TRUE /\ UNCHANGED <<valid, memory, unsaved>>
    /\ UNCHANGED <<pages, page, disk, on, held, reading>>

\* Tried again with every request until it works.
Save ==
    /\ on
    /\ unsaved
    /\ disk' = memory
    /\ unsaved' = FALSE
    /\ UNCHANGED <<pages, page, valid, memory, on, asks, held, reading>>

Start ==
    /\ ~on
    /\ on' = TRUE
    /\ memory' = disk
    /\ asks' = (disk = 0)
    /\ UNCHANGED <<pages, page, valid, disk, unsaved, held, reading>>
\* END ACTIONS

Visit(who) ==
    /\ page = "waiting"
    /\ reading = "none"
    /\ reading' = who
    /\ UNCHANGED <<pages, page, valid, memory, disk, unsaved, on, asks, held>>

Patience ==
    /\ reading = "silent"
    /\ held = 0
    /\ held' = 1
    /\ UNCHANGED <<pages, page, valid, memory, disk, unsaved, on, asks, reading>>

\* Ending Spindle ends its page as well.
Ends ==
    /\ on
    /\ on' = FALSE
    /\ page' = "none" /\ pages' = 0 /\ reading' = "none" /\ held' = 0
    /\ unsaved' = FALSE /\ memory' = 0 /\ asks' = FALSE
    /\ UNCHANGED <<valid, disk>>

Next ==
    \/ asks /\ Tap
    \/ Answer \/ GiveUpOnVisitor \/ Trade \/ SignedIn \/ Refresh \/ Save \/ Start
    \/ \E who \in {"browser", "stranger", "silent"}: Visit(who)
    \/ Patience \/ Ends

\* The owner signs in when asked, and saving works at some point.
Fairness ==
    /\ WF_vars(Answer) /\ WF_vars(GiveUpOnVisitor) /\ WF_vars(Patience) /\ SF_vars(Trade)
    /\ WF_vars(SignedIn) /\ SF_vars(Save) /\ WF_vars(Start) /\ SF_vars(Visit("browser")) /\ WF_vars(asks /\ Tap)
    /\ WF_vars(Refresh)

Spec == Init /\ [][Next]_vars /\ Fairness
----------------------------------------------------------------------------
\* The port is never needed twice.
OnePage == pages = (IF page = "none" THEN 0 ELSE 1)

\* Spindle always uses the newest sign-in it was given, and knows when it is not saved yet.
Newest == on /\ memory # 0 /\ memory # disk => unsaved
UsesNewest == on /\ unsaved => memory = valid

\* A sign-in is only asked for when there is none that works.
AskedForAReason == on /\ asks /\ page = "none" => memory = 0 \/ memory # valid

\* Nobody but the browser that Spindle opened can bring a sign-in.
OnlyTheBrowser == [][page' = "answered" /\ page # "answered" => reading = "browser"]_vars
CodeIsUsed == [][
    /\ (page = "answered" => page' \in {"answered", "traded"} \/ ~on')
    /\ (page = "waiting" /\ reading = "browser" /\ reading' = "none" => page' = "answered" \/ ~on')
    /\ (page' = "traded" /\ page # "traded" => memory' = valid' /\ valid' = valid + 1 /\ unsaved')
    /\ (page = "traded" /\ page' = "none" => ~asks' \/ ~on')]_vars

\* What is on disk only moves forward, so a restart never brings back an old one.
Forward == [][disk' >= disk /\ valid' >= valid /\ (disk' # disk => disk' = memory /\ ~unsaved')]_vars

\* A silent visitor cannot block the owner, and what is not saved is saved in the end.
Visitors == /\ (reading = "none" => held = 0)
            /\ (page \in {"answered", "traded"} => reading = "none")
PatientFirst == [][reading = "silent" /\ reading' = "none" => held = 1 \/ ~on']_vars
VisitorLeaves == reading = "silent" ~> reading # "silent"
SavedInTheEnd == unsaved ~> ~unsaved
StartsAgain == ~on ~> on
OldIsRefused == [][memory \notin {0, valid} /\ valid' # valid => page = "answered"]_vars
OldIsNoticed == (on /\ page = "none" /\ memory \notin {0, valid}) ~> (asks \/ ~on \/ memory = valid)
StartsRight == [][~on /\ on' => memory' = disk /\ asks' = (disk = 0)]_vars
RefreshIsQuiet == [][(asks' /\ ~asks /\ on /\ on') => memory # valid]_vars
TapsServed == (on /\ asks /\ page = "none" /\ valid < Last) ~> (page # "none" \/ ~on)
=============================================================================
