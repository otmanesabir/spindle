------------------------------- MODULE SignIn -------------------------------
(* Signing in to Spotify on a computer and keeping the sign-in:              *)
(* app/src/oauth.rs, and redeem, token and keep in app/src/spotify.rs.       *)
(* Spindle keeps a secret on the Kindle and puts a file with its link on the *)
(* drive. The computer puts a code there, which works once, for a short time *)
(* and only with the secret it was made for. Spotify may replace the stored  *)
(* sign-in at every use and refuse the old one from then.                    *)
(* The installer signs in on the computer before Spindle runs. It makes the  *)
(* secret itself and leaves it on the drive together with its code.          *)
EXTENDS Naturals

CONSTANTS
    Last,         \* how many sign-ins Spotify hands out in this model
    Tries         \* how many secrets Spindle and the installer make

VARIABLES
    made,         \* the secrets made so far
    started,      \* the secret kept on the Kindle; 0 if none
    own,          \* whether its code is kept with it, because the installer brought both
    file,         \* the secret whose link is in the file on the drive; 0 without a file
    open,         \* the secret whose page is open on the computer; 0 if none
    code,         \* the secret the code on the drive belongs to; 0 without a code, Junk for others
    pair,         \* the secret the installer left on the drive with its code; 0 if none
    fresh,        \* the secret for which Spotify still accepts a code; 0 if none
    answer,       \* the code Spindle has read, like code
    tidying,      \* the code has been answered, and the files are not deleted yet
    refused,      \* a code was refused, and the owner does not know yet
    asks,         \* what the owner is told: "nothing", "sign in", "too late"
    usb,          \* whether a computer has the drive
    valid,        \* the sign-in Spotify accepts; 0 before the first
    memory,       \* the sign-in Spindle uses; 0 if none
    disk,         \* the sign-in it would find after a restart
    unsaved,      \* whether Spindle knows that it still has to save
    on            \* whether Spindle runs

drive == <<file, code, pair>>
keeping == <<valid, memory, disk, unsaved>>
vars == <<made, started, own, file, open, code, pair, fresh, answer, tidying, refused, asks, usb, valid,
          memory, disk, unsaved, on>>

Junk == Tries + 1

Init ==
    /\ made = 0 /\ started = 0 /\ own = FALSE /\ pair = 0 /\ file = 0 /\ open = 0 /\ code = 0 /\ fresh = 0 /\ answer = 0
    /\ tidying = FALSE /\ refused = FALSE /\ asks = "nothing" /\ usb = FALSE
    /\ valid = 0 /\ memory = 0 /\ disk = 0 /\ unsaved = FALSE /\ on = TRUE

TypeOK ==
    /\ made \in 0..Tries /\ started \in 0..Junk /\ pair \in 0..Junk /\ file \in 0..Tries /\ open \in 0..Tries
    /\ code \in 0..Junk /\ answer \in 0..Junk /\ fresh \in 0..Tries
    /\ asks \in {"nothing", "sign in", "too late"}
    /\ valid \in 0..Last /\ memory \in 0..Last /\ disk \in 0..Last

\* Only keeps the model finite.
More == valid < Last
----------------------------------------------------------------------------
\* BEGIN ACTIONS
\* A sign-in that was started stays the same, so a page that is still open keeps working.
Begin ==
    /\ on /\ ~usb
    /\ asks # "nothing"
    /\ started = 0
    /\ made < Tries
    /\ made' = made + 1
    /\ started' = made + 1
    /\ file' = 0
    /\ code' = 0
    /\ UNCHANGED <<own, open, pair, fresh, answer, tidying, refused, asks, usb, keeping, on>>

WriteFile ==
    /\ on /\ ~usb
    /\ asks # "nothing"
    /\ started # 0
    /\ file # started
    /\ file' = started
    /\ UNCHANGED <<made, started, own, open, code, pair, fresh, answer, tidying, refused, asks, usb, keeping, on>>

Accepted ==
    /\ on
    /\ answer # 0
    /\ answer = started
    /\ fresh = answer
    /\ More
    /\ valid' = valid + 1
    /\ memory' = valid + 1
    /\ unsaved' = TRUE
    /\ fresh' = 0
    /\ answer' = 0
    /\ tidying' = TRUE
    /\ UNCHANGED <<made, started, own, drive, open, refused, asks, usb, disk, on>>

Refused ==
    /\ on
    /\ answer # 0
    /\ (answer # started \/ fresh # answer)
    /\ refused' = TRUE
    /\ answer' = 0
    /\ tidying' = TRUE
    /\ UNCHANGED <<made, started, own, drive, open, fresh, asks, usb, keeping, on>>

\* The secret goes first. Files the computer has at the moment stay and are useless without it.
Tidy ==
    /\ on
    /\ tidying
    /\ started' = 0
    /\ own' = FALSE
    /\ file' = IF usb THEN file ELSE 0
    /\ code' = IF usb THEN code ELSE 0
    /\ tidying' = FALSE
    /\ UNCHANGED <<made, open, pair, fresh, answer, refused, asks, usb, keeping, on>>

\* A request to Spotify. It may answer with a new sign-in, which is used from now on, saved or not.
\* If no sign-in works, the owner is asked, and told when a code has just been refused.
Request ==
    /\ on /\ ~usb
    /\ answer = 0
    /\ ~tidying
    /\ asks = "nothing"
    /\ refused' = FALSE
    /\ IF memory # 0 /\ memory = valid
       THEN \/ UNCHANGED <<valid, memory, unsaved, asks>>
            \/ /\ More
               /\ valid' = valid + 1
               /\ memory' = valid + 1
               /\ unsaved' = TRUE
               /\ UNCHANGED asks
       ELSE /\ asks' = IF refused THEN "too late" ELSE "sign in"
            /\ UNCHANGED <<valid, memory, unsaved>>
    /\ UNCHANGED <<made, started, own, drive, open, fresh, answer, tidying, usb, disk, on>>

\* Tried again with every request until it works.
Save ==
    /\ on
    /\ unsaved
    /\ disk' = memory
    /\ unsaved' = FALSE
    /\ UNCHANGED <<made, started, own, drive, open, fresh, answer, tidying, refused, asks, usb, valid,
                   memory, on>>

\* The first thing Spindle does. It only goes on once the drive no longer has the pair.
Adopt ==
    /\ pair # 0
    /\ started' = pair
    /\ own' = TRUE
    /\ file' = 0
    /\ code' = 0
    /\ on' = FALSE
    /\ usb' = FALSE
    /\ answer' = 0 /\ tidying' = FALSE /\ refused' = FALSE /\ asks' = "nothing"
    /\ memory' = 0 /\ unsaved' = FALSE
    /\ UNCHANGED <<made, open, pair, fresh, valid, disk>>

Erase ==
    /\ ~on
    /\ ~usb
    /\ pair = started
    /\ pair' = 0
    /\ UNCHANGED <<made, started, own, file, open, code, fresh, answer, tidying, refused, asks, usb,
                   keeping, on>>

\* Starting and getting the drive back are the same to Spindle.
SetUp ==
    /\ pair = 0
    /\ on' = TRUE
    /\ usb' = FALSE
    /\ memory' = disk
    /\ unsaved' = FALSE
    /\ answer' = IF own THEN started ELSE IF started # 0 THEN code ELSE 0
    /\ refused' = FALSE
    /\ tidying' = FALSE
    /\ asks' = "nothing"
    /\ UNCHANGED <<made, started, own, drive, open, fresh, valid, disk>>
\* END ACTIONS

\* What a computer and its owner do, at any time and in any order.
Plug ==
    /\ ~usb /\ usb' = TRUE /\ asks' = "nothing"
    /\ UNCHANGED <<made, started, own, drive, open, fresh, answer, tidying, refused, keeping, on>>
OpenFile ==
    /\ usb /\ file # 0 /\ open' = file
    /\ UNCHANGED <<made, started, own, drive, fresh, answer, tidying, refused, asks, usb, keeping, on>>
Agree ==
    /\ usb /\ open # 0 /\ open' = 0 /\ code' = open /\ fresh' = open
    /\ UNCHANGED <<made, started, own, file, pair, answer, tidying, refused, asks, usb, keeping, on>>
\* Any program on the computer can write to the drive.
Meddle ==
    /\ usb
    /\ \/ code' \in {0, Junk} /\ UNCHANGED pair
       \/ pair' \in {0, Junk} /\ UNCHANGED code
    /\ UNCHANGED <<made, started, own, file, open, fresh, answer, tidying, refused, asks, usb, keeping, on>>
\* The installer writes its pair only once Spotify's page has been agreed to.
InstallerSigns ==
    /\ usb /\ made < Tries /\ made' = made + 1 /\ pair' = made + 1 /\ fresh' = made + 1
    /\ UNCHANGED <<started, own, file, open, code, answer, tidying, refused, asks, usb, keeping, on>>
TooLate ==
    /\ fresh # 0 /\ fresh' = 0
    /\ UNCHANGED <<made, started, own, drive, open, answer, tidying, refused, asks, usb, keeping, on>>
\* Spotify has accepted the code, but its answer got lost.
Lost ==
    /\ on /\ answer # 0 /\ answer = started /\ fresh = answer /\ More
    /\ valid' = valid + 1 /\ fresh' = 0
    /\ UNCHANGED <<made, started, own, drive, open, answer, tidying, refused, asks, usb, memory, disk,
                   unsaved, on>>
\* Closed, or without power, at any moment.
Ends ==
    /\ on /\ on' = FALSE
    /\ answer' = 0 /\ tidying' = FALSE /\ refused' = FALSE /\ asks' = "nothing"
    /\ memory' = 0 /\ unsaved' = FALSE
    /\ UNCHANGED <<made, started, own, drive, open, fresh, usb, valid, disk>>

Next ==
    \/ Begin \/ WriteFile \/ Accepted \/ Refused \/ Tidy \/ Request \/ Save
    \/ ((~on \/ usb) /\ (Adopt \/ SetUp)) \/ Erase
    \/ InstallerSigns \/ Plug \/ OpenFile \/ Agree \/ Meddle \/ TooLate \/ Lost \/ Ends

Fairness ==
    /\ WF_vars(Begin) /\ WF_vars(WriteFile) /\ WF_vars(Accepted) /\ WF_vars(Refused) /\ WF_vars(Tidy)
    /\ WF_vars(Request) /\ SF_vars(Save) /\ WF_vars((~on \/ usb) /\ Adopt) /\ SF_vars(Erase)
    /\ SF_vars((~on \/ usb) /\ SetUp)

Spec == Init /\ [][Next]_vars /\ Fairness
----------------------------------------------------------------------------
\* Spindle always uses the newest sign-in it was given, and knows when it is not saved yet.
Newest == on /\ memory # 0 /\ memory # disk => unsaved
UsesNewest == on /\ unsaved => memory # 0 /\ (memory = valid \/ answer # 0 \/ refused \/ tidying)

\* A sign-in is only asked for when there is none that works.
AskedForAReason == asks # "nothing" => on /\ (memory = 0 \/ memory # valid)

\* A new secret never meets an old code or link, unless something else on the computer kept them.
OldFilesGo == [][started' \notin {0, started} => code' = 0 /\ file' = 0]_vars
CodeFits == own => started # 0
FileFits == [][file' # file
    => \/ started # 0 /\ file' = started /\ asks # "nothing" /\ ~usb
       \/ file' = 0 /\ (tidying \/ started' # started)]_vars
NewSecret == [][made' # made \/ (started = 0 /\ started' # 0)
    => \/ made' = made + 1 /\ started' = made' /\ asks # "nothing"
       \/ made' = made + 1 /\ pair' = made' /\ usb /\ started' = started
       \/ made' = made /\ started' = pair]_vars

\* Only the code made for the secret on this Kindle brings a sign-in, and only once.
OnlyOurCode == [][memory' \notin {0, memory, disk}
    => (memory # 0 /\ memory = valid) \/ (answer = started /\ started # 0 /\ fresh = answer /\ fresh' = 0)]_vars
Traded == [][answer # 0 /\ answer' = 0 /\ on' /\ usb' = usb
    => tidying' /\ (refused' \/ (memory' = valid' /\ unsaved'))]_vars
AnsweredOnce == [][~tidying /\ tidying' => answer # 0 /\ answer' = 0]_vars

\* A page the owner has opened works until the code has been answered.
StaysTheSame == [][started # 0 /\ started' # started
    => (tidying /\ started' = 0) \/ (pair # 0 /\ started' = pair)]_vars

\* The secret and its code are together on the drive only while a computer has it, or before
\* Spindle has done anything else.
PairGoes == on /\ ~usb => pair = 0
OnlyWithTheDrive == [][pair # 0 /\ started' # started /\ started' = pair => ~usb']_vars
\* What was only in memory is gone when Spindle does not run.
Off == ~on => ~unsaved /\ ~tidying /\ ~refused /\ answer = 0 /\ memory = 0 /\ asks = "nothing"
PairIsNotOurs == [][pair' # pair => usb \/ (pair' = 0 /\ started = pair /\ own)]_vars
OwnCodeIsKept == [][own /\ ~own' => tidying]_vars

\* The code is not lost while Spotify cannot be reached.
KeptUntilAnswered == [][code # 0 /\ code' # code => usb \/ tidying \/ started = 0 \/ pair # 0]_vars
Reads == [][on' /\ (~on \/ (usb /\ ~usb'))
    => answer' = (IF own THEN started ELSE IF started = 0 THEN 0 ELSE code) /\ memory' = disk /\ asks' = "nothing" /\ ~refused' /\ ~tidying']_vars
Tidied == [][tidying /\ ~tidying' /\ on /\ on' /\ ~usb /\ ~usb' => started' = 0 /\ file' = 0 /\ code' = 0]_vars
LeavesTheComputerAlone == [][tidying /\ ~tidying' /\ on /\ on' /\ usb /\ usb' => UNCHANGED drive]_vars

\* The owner is told why, once.
SaysWhy == [][asks' # asks /\ asks' # "nothing"
    => asks = "nothing" /\ answer = 0 /\ ~tidying
       /\ asks' = (IF refused THEN "too late" ELSE "sign in") /\ ~refused']_vars
RefusedForAReason == [][refused' /\ ~refused => answer # started \/ fresh # answer]_vars

\* What is on disk only moves forward, so a restart never brings back an old one.
Forward == [][disk' >= disk /\ valid' >= valid /\ (disk' # disk => disk' = memory /\ ~unsaved')]_vars

Idle == on /\ ~usb
FileComes == (Idle /\ asks # "nothing" /\ made < Tries) ~> (~Idle \/ (file # 0 /\ file = started))
CodeIsUsed == (Idle /\ answer # 0 /\ More) ~> (~Idle \/ answer = 0)
TidiedInTheEnd == tidying ~> ~tidying
SavedInTheEnd == unsaved ~> ~unsaved
OldIsNoticed == (Idle /\ memory \notin {0, valid}) ~> (~Idle \/ asks # "nothing" \/ memory = valid \/ ~More)
StartsAgain == ~on ~> on
=============================================================================
