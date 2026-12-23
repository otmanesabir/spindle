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
    song,       \* whether a song is known, so that there is something to show
    sounds,     \* whether music plays here, chosen on a phone
    event,
    effects

music == <<song, sounds>>
vars == <<stage, screen, ports, song, sounds, event, effects>>

Message(at) == IF at = "done" THEN "library" ELSE at
\* Messages with nothing to tap go away by themselves.
Buttons(shown) == IF shown \in {"keys", "failed", "outdated", "report saved"} THEN {"retry"}
                  ELSE IF shown = "broken" \/ shown = "report failed" THEN {"report"}
                  ELSE IF shown = "no sign-in file" THEN {"sign in"} ELSE {}

TypeOK ==
    /\ stage \in Stages
    /\ screen \in (Stages \ {"done"})
           \cup {"library", "playing", "report saved", "report failed", "sign-in refused",
                 "no sign-in file"}
    /\ ports \in BOOLEAN /\ song \in BOOLEAN /\ sounds \in BOOLEAN

Init == stage = "starting" /\ screen = "starting" /\ ports = FALSE
        /\ song = FALSE /\ sounds = FALSE /\ event = "start" /\ effects = {}

----------------------------------------------------------------------------
\* BEGIN ACTIONS
Ports(to) == IF stage = "pairing" /\ to # "pairing" THEN {"close ports"}
             ELSE IF to = "pairing" THEN {"open ports"} ELSE {}

Shows(to) == IF to = "done" /\ stage # "done" THEN {"load"}
             ELSE IF to = "signin" /\ stage # "signin" THEN {"sign in"} ELSE {}

Enter(to) ==
    /\ stage' = to
    /\ screen' = IF to = stage THEN screen ELSE Message(to)
    /\ ports' = (to = "pairing")

SetupSays(what) ==
    /\ event' = what
    /\ Enter(what)
    /\ effects' = Ports(what)
    /\ UNCHANGED music

Unpaired ==
    /\ event' = "unpaired"
    /\ Enter("pairing")
    /\ effects' = {"open ports"}
    /\ UNCHANGED music

Paired ==
    /\ event' = "paired"
    /\ IF stage \in {"starting", "unreachable", "pairing"}
       THEN Enter("done") /\ effects' = Ports("done") \cup Shows("done")
       ELSE effects' = {} /\ UNCHANGED <<stage, screen, ports>>
    /\ UNCHANGED music

Expired ==
    /\ event' = "expired"
    /\ Enter("outdated")
    /\ effects' = Ports("outdated")
    /\ sounds' = FALSE
    /\ UNCHANGED song

Unreachable ==
    /\ event' = "unreachable"
    /\ Enter("unreachable")
    /\ effects' = Ports("unreachable")
    /\ sounds' = FALSE
    /\ UNCHANGED song

\* Setup itself needs Spotify, for the download. Nothing has been started that would go on.
Waits ==
    /\ event' = "waits for spotify"
    /\ Enter("unreachable")
    /\ effects' = Ports("unreachable")
    /\ UNCHANGED music

Reachable(which, work) ==
    /\ event' = which
    /\ IF stage = "unreachable"
       THEN Enter("starting") /\ effects' = {work}
       ELSE effects' = {} /\ UNCHANGED <<stage, screen, ports>>
    /\ UNCHANGED music

Broken ==
    /\ event' = "broken"
    /\ Enter("broken")
    /\ effects' = Ports("broken")
    /\ sounds' = FALSE
    /\ UNCHANGED song

SignInNeeded ==
    /\ event' = "sign-in expired"
    /\ Enter("signin")
    /\ effects' = Ports("signin") \cup Shows("signin")
    /\ UNCHANGED music

\* The code from the computer came too late or was used before.
SignInRefused ==
    /\ event' = "sign-in refused"
    /\ stage' = "signin"
    /\ screen' = IF stage = "signin" THEN screen ELSE "sign-in refused"
    /\ ports' = FALSE
    /\ effects' = Ports("signin") \cup Shows("signin")
    /\ UNCHANGED music

FileSaved ==
    /\ event' = "sign-in file saved"
    /\ effects' = {}
    /\ UNCHANGED <<stage, screen, ports, music>>

FileNotSaved ==
    /\ event' = "no sign-in file"
    /\ screen' = IF stage = "signin" /\ screen # "playing" THEN "no sign-in file" ELSE screen
    /\ effects' = {}
    /\ UNCHANGED <<stage, ports, music>>

\* Music needs no sign-in: it is chosen on a phone, and its first song comes on screen.
MusicStarts ==
    /\ event' = "music starts"
    /\ song' = TRUE
    /\ sounds' = TRUE
    /\ screen' = IF stage = "signin" /\ ~sounds THEN "playing" ELSE screen
    /\ effects' = {"stay awake"}
    /\ UNCHANGED <<stage, ports>>

NextSong ==
    /\ sounds
    /\ event' = "next song"
    /\ effects' = {"stay awake"}
    /\ UNCHANGED <<stage, screen, ports, music>>

MusicStops ==
    /\ sounds
    /\ event' = "music stops"
    /\ sounds' = FALSE
    /\ effects' = {}
    /\ UNCHANGED <<stage, screen, ports, song>>

TapMusic ==
    /\ event' = "tap music"
    /\ screen' = "playing"
    /\ effects' = {}
    /\ UNCHANGED <<stage, ports, music>>

\* Without a sign-in there is no library to go back to.
TapLibrary ==
    /\ event' = "tap library"
    /\ screen' = "signin"
    /\ effects' = {"sign in"}
    /\ UNCHANGED <<stage, ports, music>>

ComputerConnected ==
    /\ event' = "computer connected"
    /\ Enter("computer")
    /\ effects' = Ports("computer") \cup {"release"}
    /\ sounds' = FALSE
    /\ UNCHANGED song

ComputerGone ==
    /\ event' = "computer gone"
    /\ IF stage \in {"computer", "keys"}
       THEN Enter("starting") /\ effects' = {"set up"}
       ELSE effects' = {} /\ UNCHANGED <<stage, screen, ports>>
    /\ UNCHANGED music

TapRetry ==
    /\ event' = "tap retry"
    /\ stage' = "starting"
    /\ screen' = "starting"
    /\ ports' = FALSE
    /\ effects' = Ports("starting") \cup (IF stage = "outdated" THEN {"update"} ELSE {"set up"})
    /\ UNCHANGED music

TapSignIn ==
    /\ event' = "tap sign in"
    /\ screen' = "signin"
    /\ effects' = {"sign in"}
    /\ UNCHANGED <<stage, ports, music>>

TapReport ==
    /\ event' = "tap report"
    /\ effects' = {"save report"}
    /\ UNCHANGED <<stage, screen, ports, music>>

ReportDone(saved) ==
    /\ event' = saved
    /\ screen' = saved
    /\ effects' = {}
    /\ UNCHANGED <<stage, ports, music>>
\* END ACTIONS

\* Setup work, Soloist and the network answer in any order, even long after they were asked.
Next ==
    \/ \E what \in {"keys", "download", "failed", "starting"}: SetupSays(what)
    \/ Unpaired \/ Paired \/ Unreachable \/ Expired \/ Broken \/ SignInNeeded \/ SignInRefused
    \/ Waits \/ Reachable("spotify is back", "set up") \/ Reachable("back for the update", "update")
    \/ FileSaved \/ FileNotSaved \/ MusicStarts \/ NextSong \/ MusicStops
    \/ ComputerConnected \/ ComputerGone
    \/ stage = "signin" /\ screen # "playing" /\ song /\ TapMusic
    \/ screen = "playing" /\ TapLibrary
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

\* The owner can always go on: there is a button, or something is under way that ends. Signing in
\* goes on when the computer is connected.
UnderWay == {"download", "starting", "unreachable", "pairing", "computer", "library", "signin",
             "sign-in refused", "playing"}
AlwaysAWay == Buttons(screen) # {} \/ screen \in UnderWay

\* The screen tells what is really missing.
Honest == [][
    /\ (event' \in {"unpaired", "expired", "broken", "unreachable", "waits for spotify",
                   "sign-in expired", "sign-in refused", "computer connected"}
            => stage' = CASE event' = "unpaired" -> "pairing" [] event' = "expired" -> "outdated"
                        [] event' = "broken" -> "broken" [] event' \in {"unreachable", "waits for spotify"} -> "unreachable"
                        [] event' \in {"sign-in expired", "sign-in refused"} -> "signin"
                        [] OTHER -> "computer")
    /\ (event' \in {"keys", "download", "failed", "starting"} => stage' = event')
    /\ (event' = "paired" => stage' = IF stage \in {"starting", "unreachable", "pairing"} THEN "done" ELSE stage)
    /\ (stage' # stage => screen' = IF event' = "sign-in refused" THEN event' ELSE Message(stage'))
    /\ (screen' = "no sign-in file" /\ screen # screen' => event' = screen' /\ stage = "signin")
    /\ (event' = "no sign-in file" /\ stage = "signin" /\ screen # "playing" => screen' = event')
    /\ (stage' = stage /\ screen' # screen
            => event' \in {"no sign-in file", "tap retry", "tap sign in", "tap library", "tap music",
                          "music starts", "report saved", "report failed"})
    /\ (event' \in {"sign-in file saved", "no sign-in file", "music starts", "next song", "music stops",
                    "tap music", "tap library", "tap sign in", "tap report"} => UNCHANGED stage)
    /\ (event' \in {"report saved", "report failed"} => screen' = event' /\ UNCHANGED stage)]_vars

\* Every tap and every return from a computer does something.
Answered == [][
    /\ (event' = "tap retry" => stage' = "starting" /\ screen' = "starting"
            /\ (IF stage = "outdated" THEN "update" ELSE "set up") \in effects')
    /\ (event' \in {"spotify is back", "back for the update"} =>
            IF stage = "unreachable"
            THEN stage' = "starting"
                 /\ effects' = {IF event' = "spotify is back" THEN "set up" ELSE "update"}
            ELSE effects' = {} /\ UNCHANGED <<stage, screen>>)
    /\ (event' \in {"tap sign in", "tap library"} => screen' = "signin")
    /\ (event' = "tap music" => screen' = "playing")
    /\ (event' = "tap report" => "save report" \in effects')
    /\ (event' = "computer connected" => "release" \in effects')
    /\ (event' = "computer gone" /\ stage \in {"computer", "keys"}
            => "set up" \in effects' /\ stage' = "starting")
    /\ (event' = "computer gone" /\ stage \notin {"computer", "keys"}
            => effects' = {} /\ UNCHANGED <<stage, screen>>)]_vars

\* Without a sign-in, music from a phone comes on screen when it starts, and only then.
MusicWithoutSignIn == screen = "playing" => stage = "signin" /\ song
MusicIsShown == [][
    /\ (event' = "music starts" => song' /\ sounds' /\ "stay awake" \in effects'
            /\ (stage = "signin" /\ ~sounds => screen' = "playing")
            /\ (stage # "signin" \/ sounds => UNCHANGED screen))
    /\ (event' = "next song" => sounds /\ "stay awake" \in effects')]_vars

\* A sign-in screen leaves the music alone. It ends only with the player.
MusicGoesOn == [][
    /\ (event' \in {"expired", "broken", "unreachable", "computer connected", "music stops"} => ~sounds')
    /\ (sounds /\ ~sounds'
            => event' \in {"expired", "broken", "unreachable", "computer connected", "music stops"})
    /\ (~sounds /\ sounds' => event' = "music starts")
    /\ (event' = "music stops" => sounds)
    /\ (song => song')
    /\ (~song /\ song' => event' = "music starts")]_vars

\* The library is fetched and the sign-in file written when they come up, and nothing is done for
\* no reason.
Quiet == [][
    /\ ("load" \in effects' <=> stage' = "done" /\ stage # "done")
    /\ ("sign in" \in effects' <=> (stage' = "signin" /\ stage # "signin")
            \/ event' \in {"tap sign in", "tap library"})
    /\ ("stay awake" \in effects' => sounds')
    /\ ("set up" \in effects' => event' \in {"tap retry", "computer gone", "spotify is back"})
    /\ ("update" \in effects' => (event' = "tap retry" /\ stage = "outdated")
            \/ event' = "back for the update")
    /\ ("release" \in effects' => event' = "computer connected")]_vars
=============================================================================
