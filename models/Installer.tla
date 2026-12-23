----------------------------- MODULE Installer -----------------------------
(* Installing, updating, repairing, opening and removing Spindle             *)
(* (kindle/Spindle.sh and kindle/Uninstall Spindle.sh), with what the        *)
(* computer does to the drive (kindle/install.pl). Power can be lost         *)
(* between any two steps, and whatever was written since the last sync may    *)
(* then be damaged.                                                          *)

Files == {"program", "library"}
Versions == {"v1", "v2"}
Places == {"home", "drive"}

VARIABLES
    package,   \* the version in the Spindle folder; "bad" when it is damaged
    space,     \* "plenty", "some" (enough for an update but not for music) or "none"
    book,      \* whether Spindle.sh is in the library
    setup,     \* the setup file: "none", "there", or "stored" once the key was taken from it
    usb,       \* whether the drive has the file that turns USB-C headphones on
    file,      \* the installed files
    new,       \* the copies next to them that wait to replace them
    place,     \* where the library is
    folder,    \* what the file `player-folder` says
    list,      \* what the file `installed` says
    disk,      \* what `installed` says if power is lost now
    draft,     \* a small file that is being replaced
    step,      \* where the script is; "off" when it is not running
    left       \* what the uninstaller still has to remove

script == <<file, new, place, folder, list, disk, draft>>
owner == <<package, space, book, setup, usb>>
vars == <<owner, script, step, left>>

Nothing == [is |-> "none", safe |-> TRUE]
Written(content) == [is |-> content, safe |-> FALSE]
Synced(content) == [is |-> content.is, safe |-> TRUE]

TypeOK ==
    /\ \A f \in Files:
        /\ file[f].is \in Versions \cup {"none", "torn"}
        /\ new[f].is \in Versions \cup {"none", "torn"}
    /\ folder.is \in Places \cup {"none", "torn"}
    /\ {list.is, disk.is} \subseteq Versions \cup {"none", "torn"}

Init ==
    /\ package = "v1" /\ space = "plenty" /\ book = TRUE /\ setup = "there" /\ usb = FALSE
    /\ file = [f \in Files |-> Nothing] /\ new = [f \in Files |-> Nothing]
    /\ place = "none" /\ folder = Nothing /\ list = Nothing /\ disk = Nothing /\ draft = Nothing
    /\ step = "off" /\ left = {}

\* What `finish` checks before Spindle is opened.
Whole ==
    /\ folder.is \in Places
    /\ list.is \in Versions
    /\ \A f \in Files: file[f].is = list.is

Finishable(f) ==
    folder.is \in Places /\ list.is \in Versions /\ file[f].is # list.is /\ new[f].is = list.is

\* Whether tapping Spindle leads to a working one, without the package and without any space, also
\* if power is lost first.
Openable ==
    /\ folder.is \in Places
    /\ \A l \in {list.is, disk.is}:
        l \in Versions /\ \A f \in Files: Synced([is |-> l]) \in {file[f], new[f]}

On(f, p) == f = "library" /\ place = p

Gone ==
    /\ package = "none" /\ setup = "none" /\ ~book /\ ~usb
    /\ folder.is = "none" /\ list.is = "none" /\ place = "none"
    /\ \A f \in Files: file[f].is = "none" /\ new[f].is = "none"

----------------------------------------------------------------------------
\* BEGIN ACTIONS
Finish(f) ==
    /\ step \in {"check", "finish"}
    /\ Finishable(f)
    /\ file' = [file EXCEPT ![f] = new[f]]
    /\ new' = [new EXCEPT ![f] = Nothing]
    /\ UNCHANGED <<owner, place, folder, list, disk, draft, step, left>>

Checked ==
    /\ step = "check"
    /\ \A f \in Files: ~Finishable(f)
    /\ step' = IF Whole /\ package \in {list.is, "none"} THEN "setup" ELSE "verify"
    /\ UNCHANGED <<owner, script, left>>

\* However installing went, only a whole version is opened.
Finished ==
    /\ step = "finish"
    /\ \A f \in Files: ~Finishable(f)
    /\ step' = IF Whole THEN "setup" ELSE "failed"
    /\ UNCHANGED <<owner, script, left>>

Verify ==
    /\ step = "verify"
    /\ step' = IF package \in Versions THEN "space" ELSE "finish"
    /\ UNCHANGED <<owner, script, left>>

Space ==
    /\ step = "space"
    /\ step' = IF list.is # "none" \/ space = "plenty" THEN "clear" ELSE "finish"
    /\ UNCHANGED <<owner, script, left>>

Clear ==
    /\ step = "clear"
    /\ new' = [f \in Files |-> Nothing]
    /\ step' = IF folder.is \in Places THEN "copy" ELSE "choose"
    /\ UNCHANGED <<owner, file, place, folder, list, disk, draft, left>>

Choose(p) ==
    /\ step = "choose"
    /\ place \in {p, "none"}
    /\ draft' = Written(p)
    /\ step' = "sync folder"
    /\ UNCHANGED <<owner, file, new, place, folder, list, disk, left>>

Copy(f) ==
    /\ step = "copy"
    /\ file[f].is # package
    /\ new[f].is # package
    /\ new' = [new EXCEPT ![f] = Written(package)]
    /\ place' = folder.is
    /\ UNCHANGED <<owner, file, folder, list, disk, draft, step, left>>

CopyFails ==
    /\ step = "copy"
    /\ space = "none"
    /\ new' = [f \in Files |-> Nothing]
    /\ step' = "finish"
    /\ UNCHANGED <<owner, file, place, folder, list, disk, draft, left>>

\* The new list is written next to the old one.
Copied ==
    /\ step = "copy"
    /\ \A f \in Files: package \in {file[f].is, new[f].is}
    /\ draft' = Written(package)
    /\ step' = "sync list"
    /\ UNCHANGED <<owner, file, new, place, folder, list, disk, left>>

SyncAll ==
    /\ new' = [f \in Files |-> Synced(new[f])]
    /\ draft' = Synced(draft)
    /\ disk' = list
    /\ UNCHANGED <<owner, file, place, folder, list, left>>

SyncFolder ==
    /\ step = "sync folder"
    /\ step' = "keep folder"
    /\ SyncAll

SyncList ==
    /\ step = "sync list"
    /\ step' = "keep list"
    /\ SyncAll

SyncRename ==
    /\ step = "sync"
    /\ step' = "finish"
    /\ SyncAll

KeepFolder ==
    /\ step = "keep folder"
    /\ folder' = draft
    /\ draft' = Nothing
    /\ step' = "copy"
    /\ UNCHANGED <<owner, file, new, place, list, disk, left>>

\* From here on the new version counts, and neither the package nor any space is needed.
KeepList ==
    /\ step = "keep list"
    /\ list' = draft
    /\ draft' = Nothing
    /\ step' = "sync"
    /\ UNCHANGED <<owner, file, new, place, folder, disk, left>>

Setup ==
    /\ step = "setup"
    /\ setup' = IF setup = "none" THEN "there" ELSE setup
    /\ step' = "open"
    /\ UNCHANGED <<package, space, book, usb, script, left>>

Open ==
    /\ step = "open"
    /\ step' = "shown"
    /\ UNCHANGED <<owner, script, left>>

\* The book goes first, so that tapping it cannot install Spindle again halfway.
RemoveBook ==
    /\ step = "remove"
    /\ "book" \in left
    /\ left' = left \ {"book"}
    /\ book' = FALSE
    /\ UNCHANGED <<package, space, setup, usb, script, step>>

RemoveDrive ==
    /\ step = "remove"
    /\ left = {"drive", "home"}
    /\ left' = {"home"}
    /\ package' = "none"
    /\ usb' = FALSE
    /\ setup' = IF setup = "stored" THEN "stored" ELSE "none"
    /\ file' = [f \in Files |-> IF On(f, "drive") THEN Nothing ELSE file[f]]
    /\ new' = [f \in Files |-> IF On(f, "drive") THEN Nothing ELSE new[f]]
    /\ place' = IF place = "drive" THEN "none" ELSE place
    /\ UNCHANGED <<space, book, folder, list, disk, draft, step>>

RemoveHome ==
    /\ step = "remove"
    /\ left = {"home"}
    /\ left' = {}
    /\ setup' = IF setup = "stored" THEN "none" ELSE setup
    /\ file' = [f \in Files |-> IF On(f, "drive") THEN file[f] ELSE Nothing]
    /\ new' = [f \in Files |-> IF On(f, "drive") THEN new[f] ELSE Nothing]
    /\ place' = IF place = "home" THEN "none" ELSE place
    /\ folder' = Nothing
    /\ list' = Nothing
    /\ disk' = Nothing
    /\ UNCHANGED <<package, space, book, usb, draft, step>>

Removed ==
    /\ step = "remove"
    /\ left = {}
    /\ step' = IF Gone THEN "removed" ELSE "still there"
    /\ UNCHANGED <<owner, script, left>>
\* END ACTIONS

\* rm did not work, for the folder on the drive or the private one.
Stuck(item) ==
    /\ step = "remove"
    /\ item \in left
    /\ item # "home" \/ left = {"home"}
    /\ item = "home" \/ "book" \notin left
    /\ left' = left \ {item}
    /\ UNCHANGED <<owner, script, step>>

Torn == [is |-> "torn", safe |-> TRUE]
AfterLoss(content) == {Synced(content)} \cup (IF content.safe THEN {} ELSE {Torn})
\* A damaged copy is never used, just like one that is not there.
CopyAfterLoss(content) == {Synced(content)} \cup (IF content.safe THEN {} ELSE {Nothing})

PowerLoss ==
    /\ step # "off"
    /\ step' = "off"
    /\ left' = {}
    /\ file' \in {[f \in Files |-> IF f = "program" THEN a ELSE b] :
                    a \in AfterLoss(file["program"]), b \in AfterLoss(file["library"])}
    /\ new' \in {[f \in Files |-> IF f = "program" THEN a ELSE b] :
                    a \in CopyAfterLoss(new["program"]), b \in CopyAfterLoss(new["library"])}
    /\ folder' \in AfterLoss(folder)
    /\ list' \in AfterLoss(list) \cup {disk}
    /\ disk' = list'
    /\ draft' = Nothing
    /\ space' = "plenty"
    /\ UNCHANGED <<package, book, setup, usb, place>>

\* A missing file is treated like a damaged one.
Damage ==
    /\ step = "off"
    /\ Whole
    /\ \A f \in Files: new[f] = Nothing
    /\ \/ \E f \in Files: file' = [file EXCEPT ![f] = Torn] /\ UNCHANGED <<folder, list, disk>>
       \/ folder' = Torn /\ UNCHANGED <<file, list, disk>>
       \/ list' = Torn /\ disk' = Torn /\ UNCHANGED <<file, folder>>
    /\ UNCHANGED <<owner, new, place, draft, step, left>>

\* How much room there is matters only while the script runs.
Tap ==
    /\ step = "off"
    /\ book
    /\ step' = "check"
    /\ space' \in {"plenty", "some", "none"}
    /\ UNCHANGED <<package, book, setup, usb, script, left>>

TapUninstall ==
    /\ step = "off"
    /\ step' = "remove"
    /\ left' = {"book", "drive", "home"}
    /\ UNCHANGED <<owner, script>>

Close ==
    /\ step \in {"shown", "failed", "removed", "still there"}
    /\ step' = "off"
    /\ space' = "plenty"
    /\ UNCHANGED <<package, book, setup, usb, script, left>>

\* The program takes the key from the setup file and deletes that file.
TakeKey ==
    /\ step = "shown"
    /\ setup = "there"
    /\ setup' = "stored"
    /\ UNCHANGED <<package, space, book, usb, script, step, left>>

\* The computer copies the checksums after the files they list, and what is tapped comes last. A
\* cable that comes out earlier leaves a package that ChangeDrive calls bad.
CopyPackage ==
    /\ step = "off"
    /\ package' = "v2"
    /\ setup' = IF setup = "stored" THEN "stored" ELSE "there"
    /\ UNCHANGED <<space, book, usb, script, step, left>>

CopyBook ==
    /\ step = "off"
    /\ package = "v2"
    /\ book' = TRUE
    /\ UNCHANGED <<package, space, setup, usb, script, step, left>>

\* The owner's choice in the installer.
SwitchUsb ==
    /\ step = "off"
    /\ package = "v2"
    /\ usb' = ~usb
    /\ UNCHANGED <<package, space, book, setup, script, step, left>>

\* Everything else that happens to the drive over USB.
ChangeDrive ==
    /\ step = "off"
    /\ \/ package' \in {"bad", "none"} /\ UNCHANGED setup
       \/ setup # "stored" /\ setup' = "none" /\ UNCHANGED package
    /\ UNCHANGED <<space, book, usb, script, step, left>>

Script ==
    \/ Checked \/ Finished \/ Verify \/ Space \/ Clear \/ CopyFails \/ Copied
    \/ SyncFolder \/ SyncList \/ SyncRename \/ KeepFolder \/ KeepList \/ Setup \/ Open
    \/ RemoveBook \/ RemoveDrive \/ RemoveHome \/ Removed
    \/ \E f \in Files: Finish(f) \/ Copy(f)
    \/ \E p \in Places: Choose(p)

Next ==
    \/ Script \/ PowerLoss \/ Damage \/ Tap \/ TapUninstall \/ Close \/ TakeKey \/ CopyPackage
    \/ CopyBook \/ SwitchUsb \/ ChangeDrive \/ \E item \in {"drive", "home"}: Stuck(item)

Spec ==
    /\ Init /\ [][Next]_vars
    /\ WF_vars(Script) /\ WF_vars(Tap) /\ WF_vars(TapUninstall) /\ WF_vars(Close)
----------------------------------------------------------------------------
\* Only a whole version is ever opened.
OpensWhole == step \in {"setup", "open", "shown"} => Whole

NoDrafts == step \notin {"sync folder", "keep folder", "sync list", "keep list"} => draft = Nothing

\* Nothing is written before it is known where to.
Inside == step = "copy" => folder.is \in Places

\* Spotify's player is downloaded into the library's folder, so that one never moves.
Stays == [][place # "none" /\ place' # place => step = "remove"]_vars
KeepsFolder ==
    [][folder.is \in Places /\ folder'.is # folder.is => step = "remove" \/ Damage]_vars
Placed == file["library"] # Nothing \/ new["library"] # Nothing => place \in Places

\* Nothing the scripts do, and no power loss, takes a working version away.
StaysOpenable == [][Openable => Openable' \/ step = "remove" \/ Damage]_vars

\* Only a version that is not there is given up.
GivesUp == [][step' = "failed" /\ step # "failed" => ~Openable]_vars

\* An install that worked leaves no copies behind.
NoLeftovers ==
    [][step = "finish" /\ step' = "setup" /\ package = list.is =>
        \A f \in Files: new[f] = Nothing]_vars

\* The first install wants room for music.
RoomForMusic == [][list.is = "none" /\ space # "plenty" => list'.is = "none"]_vars

\* What is already installed is not installed again.
NotAgain == [][step = "check" /\ Whole /\ package = list.is => step' # "verify"]_vars

\* The key stays until the very end, and so does what the owner typed. Only the program stores one.
KeepsKey == [][setup = "stored" /\ left # {"home"} => setup' = "stored"]_vars
KeepsSetup ==
    [][setup = "there" /\ step \notin {"off", "remove"} => setup' \in {"there", "stored"}]_vars
StoresKey == [][setup # "stored" /\ setup' = "stored" => step = "shown"]_vars

\* Installing and updating leave USB-C headphones as the owner has set them.
KeepsUsb == [][usb' # usb => step = "off" \/ (step = "remove" /\ ~usb')]_vars

\* While a key is missing there is a file to fill in.
CanFill == step \in {"open", "shown"} => setup # "none"

\* The uninstaller says what is true, after trying everything.
Honest ==
    /\ step = "removed" => Gone
    /\ step = "still there" => ~Gone
    /\ step \in {"removed", "still there"} => left = {}
BookFirst ==
    [][step = "remove" /\ <<package, file, list>>' # <<package, file, list>>
        => "book" \notin left]_vars
HomeLast ==
    [][step = "remove" /\ left # {"home"} =>
        /\ <<file["program"], list, folder>>' = <<file["program"], list, folder>>
        /\ place = "home" => <<file, place>>' = <<file, place>>]_vars

\* From some point on nothing goes wrong and the owner keeps tapping Spindle.
Calm == <>[][Script \/ Tap \/ Close \/ TakeKey]_vars
Fits == space = "plenty" \/ (space = "some" /\ list.is # "none")

Installs ==
    Calm /\ <>[](book /\ package \in Versions /\ Fits)
        => []<>(step = "shown") /\ <>[](list.is = package)

\* When nothing refuses to go, uninstalling removes everything.
Uninstalls == <>[][Script \/ TapUninstall \/ Close]_vars => <>[]Gone

\* Neither the package nor any space is needed to open what is there.
StillOpens == Calm /\ <>[](book /\ Openable) => []<>(step = "shown")
=============================================================================
