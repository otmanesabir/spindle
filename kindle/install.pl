#!/usr/bin/perl
# Installs Spindle on a Kindle that is connected with its cable. On a Kindle that has Spindle it
# updates or repairs it, signs in again, takes a new key, turns USB-C headphones or updates over Wi-Fi
# on or off, or removes it.
# Runs on a Mac or a Linux desktop and uses only programs they come with.
#
# usage: install.pl [--check | --remove] [--package FOLDER] [--kindle FOLDER]
#   --check            prints what is there and what is missing as JSON, and changes nothing
#   --remove           goes straight to removing Spindle
#   --package FOLDER   uses a built package instead of downloading one
#   --kindle FOLDER    uses this folder as the Kindle's drive

use strict;
use warnings;
use Fcntl qw(O_WRONLY O_CREAT O_EXCL O_NOFOLLOW);
use IO::Socket::INET;

# There is no public download yet. A release sets both: the https address of spindle-kindle.zip
# and its SHA-256 checksum. The whole install is then: perl -e "$(curl -fsSL ADDRESS_OF_THIS_FILE)"
my $address = '';
my $checksum = '';

my $volumes = '/Volumes';
my $mounts = '/proc/self/mounts';
my $usb = '/sys/bus/usb/devices';
my $port = 8898;
my $mac = $^O eq 'darwin';

my $key_page = 'https://developer.spotify.com/dashboard/soloist';
my $app_page = 'https://developer.spotify.com/dashboard/create';
my $apps_page = 'https://developer.spotify.com/dashboard';
my $redirect = 'http://127.0.0.1:8898/callback';
my $jailbreak_page = 'https://kindlemodding.org/jailbreaking/SpiderCat/';
my $scopes = 'playlist-read-private playlist-read-collaborative user-library-read '
    . 'user-read-recently-played user-read-playback-state user-modify-playback-state';

# The fourth to sixth characters of the serial number, as listed by KOReader.
my %paperwhite_11 = map { $_ => 1 } qw(1Q0 1PX 1VD 21A 2BJ 2DK 1LG 219 2BH);
# Models that Spindle should fit, but that nobody has tried yet.
my %untried = (
    (map { $_ => 'paperwhite 10' } qw(0PP 0T1 0T2 0T3 0T4 0T5 0T6 0T7 0TJ 0TK 0TL 0TM 0TN 102 103
        16Q 16R 16S 16T 16U 16V)),
    (map { $_ => 'paperwhite 12' } qw(33W 33X 346 349 3H3 3H5 3H8 3HA 3J5 3JS)),
);
my $tried_firmware = '5.19.2';
my $music_kb = 130_000;
my $code_lasts = 8 * 60;
my ($longest_file, $longest_secret) = (16 << 20, 64 << 10);

my ($task, $given_package, $given_kindle) = ('install');
my ($terminal, $terminal_mode, $download, $state, $connected, @visitors);

sub leave {
    my ($text, $code) = @_;
    print "\n$text\n\n";
    exit $code;
}

END {
    my $code = $?;
    show_typing();
    system('rm', '-rf', $download) if defined $download;
    $? = $code;
}

# ---------------------------------------------------------------- the terminal

# Not the standard input, which may be this program itself.
sub open_terminal {
    open($terminal, '+<', '/dev/tty')
        or leave('This needs a person at a Terminal window. For a check without one, use --check.', 2);
}

sub show_typing {
    return if !defined $terminal_mode;
    system('sh', '-c', 'stty "$1" < /dev/tty', 'sh', $terminal_mode);
    undef $terminal_mode;
}

sub typed {
    my $text = '';
    while ($text !~ /[\r\n]/ && length $text < 20_000) {
        my $count = sysread($terminal, $text, 4096, length $text);
        next if !defined $count && $!{EINTR};
        leave('Stopped.', 1) if !$count;
    }
    $text =~ s/[\r\n].*//s;
    $text =~ s/\e\[20[01]~//g;
    $text =~ s/^\s+|\s+$//g;
    return $text;
}

sub ask {
    my ($question) = @_;
    print "\n$question ";
    return typed();
}

sub agreed {
    return ask("$_[0] [y/n]") =~ /^y(es)?$/i;
}

# The terminal would show the key, and cuts long lines short unless it is told not to.
sub hidden {
    my ($question) = @_;
    print "\n$question ";
    chomp(my $mode = `stty -g < /dev/tty`);
    $terminal_mode = $mode;
    system('stty -icanon -echo < /dev/tty');
    my $text = typed();
    show_typing();
    $text =~ s/[\s[:cntrl:]]//g;
    print 'received ', length $text, " characters\n";
    return $text;
}

sub open_page {
    my ($link) = @_;
    my $child = fork;
    if (defined $child && !$child) {
        POSIX::setsid();
        open(STDIN, '<', '/dev/null');
        open(STDOUT, '>', '/dev/null');
        open(STDERR, '>', '/dev/null');
        exec($mac ? 'open' : 'xdg-open', $link) or POSIX::_exit(1);
    }
    # Some computers keep this program running as long as the browser is open.
    my $failed = !defined $child;
    for (1 .. 20) {
        last if $failed;
        if (waitpid($child, POSIX::WNOHANG())) {
            $failed = $? != 0;
            last;
        }
        select(undef, undef, undef, 0.1);
    }
    print "\nOpen this address in your browser:\n\n$link\n" if $failed;
}

# ---------------------------------------------------------------- files

# A Kindle's drive has no links. One that does could lead to the owner's own files.
sub no_link {
    my ($path) = @_;
    return if !defined $connected || index($path, "$connected/") != 0;
    my $at = $connected;
    for my $name (split m{/}, substr($path, 1 + length $connected)) {
        $at .= "/$name";
        leave("$at is a link to another place. This is not how a Kindle looks, so nothing more was done.", 1) if -l $at;
    }
}

# Anything could have put a huge file on the drive. One counts as empty, so it is replaced.
sub content {
    my ($path) = @_;
    no_link($path);
    return if !-f $path;
    return '' if -s _ > $longest_file;
    open(my $in, '<:raw', $path) or return;
    local $/;
    return scalar <$in>;
}

# Replaces a file in one step, so a cable that comes out never leaves half of it.
sub save {
    my ($path, $text) = @_;
    my $new = "$path.new";
    no_link($path);
    unlink $new;
    my $done = sysopen(my $out, $new, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0600);
    binmode $out if $done;
    $done &&= print $out $text;
    $done &&= $out->flush && $out->sync;
    my $reason = $!;
    if (defined $out && !close($out) && $done) {
        ($done, $reason) = (0, $!);
    }
    $done &&= rename($new, $path) || do { $reason = $!; 0 };
    return if $done;
    unlink $new;
    die $reason == POSIX::ENOSPC() ? "The Kindle is full.\n" : "The Kindle could not be written to ($reason).\n";
}

# macOS may add a `._` file next to each of ours.
sub tidy {
    my ($path) = @_;
    $path =~ s{([^/]+)\z}{._$1};
    unlink $path;
}

sub put {
    my ($path, $text) = @_;
    my $there = content($path);
    return if defined $there && $there eq $text;
    (my $folder = $path) =~ s{/[^/]+\z}{};
    my @missing;
    while (!-d $folder) {
        unshift @missing, $folder;
        $folder =~ s{/[^/]+\z}{} or last;
    }
    mkdir $_ for @missing;
    save($path, $text);
    tidy($path);
}

sub erase {
    my ($path) = @_;
    no_link($path);
    my $size = -s $path;
    $size = $longest_secret if ($size // 0) > $longest_secret;
    if ($size && open(my $out, '+<:raw', $path)) {
        print $out ' ' x $size;
        $out->flush && $out->sync;
        close $out;
    }
    unlink $path;
    tidy($path);
}

sub digests {
    my @paths = @_;
    no_link($_) for @paths;
    my ($tool) = grep { -x "/usr/bin/$_" || -x "/sbin/$_" || -x "/bin/$_" } qw(sha256sum shasum);
    my @command = ($tool || 'shasum') eq 'sha256sum' ? ('sha256sum') : ('shasum', '-a', '256');
    open(my $out, '-|', @command, '--', @paths) or return;
    return map { /^([0-9a-f]{64})/ ? $1 : '' } <$out>;
}

# The files a package lists with their checksums. The program comes last, so a short list is noticed.
sub listed {
    my ($folder) = @_;
    my @lines = split /\n/, content("$folder/SHA256SUMS") // '';
    my @files = map { m{^([0-9a-f]{64})  (\w[\w.+/-]*)$} ? [$2, $1] : () } @lines;
    return if !@files || @files != @lines || $files[-1][0] ne 'spindle' || grep { $_->[0] =~ /\.\./ } @files;
    return @files;
}

sub whole {
    my ($folder) = @_;
    my @files = listed($folder) or return 0;
    return 0 if grep { !-f "$folder/$_->[0]" } @files;
    my @sums = digests(map { "$folder/$_->[0]" } @files);
    return @sums == @files && !grep { $sums[$_] ne $files[$_][1] } 0 .. $#files;
}

# ---------------------------------------------------------------- the package

sub package_folder {
    return $given_package if defined $given_package;
    return if $address eq '';
    chomp($download = `mktemp -d`);
    my $zip = "$download/spindle-kindle.zip";
    print "Downloading Spindle...\n" if $task ne 'check';
    system('curl', '-fsSL', '--proto', '=https', '-o', $zip, $address) == 0
        or leave('Spindle could not be downloaded. Check your internet connection and try again.', 1);
    my ($sum) = digests($zip);
    leave('The download is not the file it should be, so it was not used. Try again later.', 1)
        if ($sum // '') ne $checksum;
    system('unzip', '-q', $zip, '-d', "$download/package") == 0
        or leave('The download could not be unpacked. The program unzip is needed.', 1);
    return "$download/package";
}

sub checked_package {
    my $folder = package_folder()
        // leave("There is no public download of Spindle yet. Build it with `make package`, then run\n"
            . 'perl kindle/install.pl --package target/spindle-kindle', 1);
    leave("The package in $folder is damaged. Build or download it again.", 1)
        if !whole("$folder/spindle/package") || !-f "$folder/documents/Spindle.sh";
    return $folder;
}

# ---------------------------------------------------------------- the Kindle

sub drives {
    return $given_kindle if defined $given_kindle;
    return grep { -d } glob("$volumes/*") if $mac;
    my @found = map { (split / /)[1] } split /\n/, `cat $mounts`;
    s/\\([0-7]{3})/chr oct $1/ge for @found;
    return grep { m{^/(run/)?(media|mnt)/} } @found;
}

sub present {
    my ($drive) = @_;
    return -d "$drive/documents" && -d "$drive/system";
}

sub readable {
    my ($folder) = @_;
    opendir(my $in, $folder) or return !($!{EPERM} || $!{EACCES});
    return defined readdir $in || !($!{EPERM} || $!{EACCES});
}

# Returns the drive, or why there is none.
sub find_kindle {
    my @drives = drives();
    my @kindles = grep { present($_) } @drives;
    return (undef, 'several') if @kindles > 1;
    ($connected) = @kindles;
    return ($connected, '') if @kindles && readable("$connected/documents");
    return (undef, 'no access') if @kindles || grep { /kindle/i && !readable($_) } @drives;
    return (undef, 'not connected');
}

# The serial number tells Kindles apart. It is not shown or saved.
sub serial {
    my @serials;
    if ($mac) {
        for my $device (split /\+-o /, `ioreg -p IOUSB -l -w 0 2> /dev/null`) {
            next if $device !~ /"idVendor" = 6473\b/;
            push @serials, $1 if $device =~ /"(?:USB Serial Number|kUSBSerialNumberString)" = "(\w+)"/;
        }
    } else {
        for my $device (glob "$usb/*") {
            next if (content("$device/idVendor") // '') !~ /^1949\b/;
            push @serials, content("$device/serial") // '';
        }
    }
    return @serials == 1 && $serials[0] =~ /^(G\w{5,})/ ? $1 : '';
}

sub model {
    my $serial = serial();
    return 'unknown' if $serial eq '';
    my $code = substr($serial, 3, 3);
    return $paperwhite_11{$code} ? 'paperwhite 11' : $untried{$code} // 'other';
}

# Called after each question and before each change, because another Kindle may be connected by then.
sub same_kindle {
    my ($mine) = @_;
    die "The Kindle was disconnected.\n" if !present($connected);
    my $serial = serial();
    $mine->{serial} //= $serial;
    return if $serial eq $mine->{serial} && ($serial ne '' || !$mine->{away});
    die "This may be another Kindle than before, so nothing more was written to it.\n";
}

sub free_kb {
    my ($drive) = @_;
    open(my $out, '-|', 'df', '-P', '-k', $drive) or return 0;
    my @lines = <$out>;
    return @lines > 1 && $lines[-1] =~ /\s(\d+)\s+\d+%\s/ ? $1 : 0;
}

sub entered {
    my ($drive) = @_;
    my %value;
    for (split /\r?\n/, content("$drive/spindle/setup.txt") // '') {
        $value{$1} = $2 if /^\s*(client_id|soloist_key)\s*=\s*([\x21-\x7e]{1,4096})\s*$/;
    }
    return \%value;
}

sub changed_files {
    my ($drive, $package) = @_;
    my @names = ('documents/Spindle.sh', 'spindle/Uninstall Spindle.sh',
        map { "spindle/package/$_" } (map { $_->[0] } listed("$package/spindle/package")), 'SHA256SUMS');
    return grep { (content("$drive/$_") // '') ne content("$package/$_") } @names;
}

# Everything that can be known about the Kindle without changing it.
sub look {
    my ($drive, $package, $took_key) = @_;
    my $folder = "$drive/spindle";
    my %seen = (drive => $drive, model => model(), free => free_kb($drive));
    ($seen{firmware}) = (content("$drive/system/version.txt") // '') =~ /^Kindle (\d+(?:\.\d+)+)/;
    $seen{jailbreak} = grep { -e "$drive/$_" } qw(libkh privesc_marker.txt mkk extensions);
    $seen{copied} = -f "$folder/package/SHA256SUMS";
    $seen{entered} = entered($drive);
    # The key is written before the package. If only the package is left, Spindle has taken the key.
    # With an empty setup file next to it, only the owner knows: copying by hand brings one back.
    $seen{asks} = -f "$folder/Sign in to Spotify.command";
    $seen{key} = $seen{entered}{soloist_key} ? 'waiting' : !$seen{copied} ? 'missing'
        : $seen{asks} || !-e "$folder/setup.txt" ? 'used'
        : defined $took_key ? ($took_key ? 'used' : 'missing') : 'unclear';
    # The add-on for USB-C headphones fits this model with this software only.
    $seen{untried} = $seen{model} =~ /^paperwhite 1[02]$/;
    $seen{usb_c} = $seen{untried} || $seen{model} eq 'other' || ($seen{firmware} // '') ne $tried_firmware ? 'not possible'
        : -f "$folder/usb-c.txt" ? 'on' : 'off';
    $seen{updates} = -f "$folder/wifi-updates.txt" ? 'on' : 'off';
    $seen{signed} = -f "$folder/sign-in.txt" || -f "$folder/sign-in-code.txt";
    my $need = $seen{key} =~ /used|unclear/ ? 1000 : $music_kb + 1000;
    if (defined $package) {
        $seen{changed} = [changed_files($drive, $package)];
        $need += int((-s "$package/$_") / 1024) + 32 for @{$seen{changed}};
    } else {
        $need += 5000 if !$seen{copied};
    }
    $seen{missing} = $need > $seen{free} ? $need - $seen{free} : 0;
    $seen{spindle} = !$seen{copied} ? 'not installed'
        : !whole("$folder/package") || !-f "$drive/documents/Spindle.sh" ? 'incomplete'
        : @{$seen{changed} // []} ? 'another version' : 'installed';
    return \%seen;
}

sub mb { return int(($_[0] + 1023) / 1024) }

sub space_text {
    my ($seen) = @_;
    return 'The Kindle is ' . mb($seen->{missing}) . " MB short of free space. Delete something you no longer need\n"
        . "from it. Nothing is deleted for you. If you filled the Kindle to block updates before the\n"
        . "jailbreak, its guide says whether those filler files may go now:\n$jailbreak_page";
}

my $jailbreak_text = "Spindle needs a jailbroken Kindle, and this one shows no sign of it. Jailbreaking is your own\n"
    . "decision and has risks. The guide is here:\n$jailbreak_page";
my $access_text = $mac
    ? "Terminal may not look at the Kindle. Open System Settings, Privacy & Security, Files and\n"
        . 'Folders, and allow Removable Volumes for Terminal. Then run the command again.'
    : 'You may not read the Kindle\'s drive. Open it in your file manager first, then run the command again.';

# ---------------------------------------------------------------- --check

sub json {
    my ($value) = @_;
    return $$value if ref $value;
    $value =~ s/(["\\])/\\$1/g;
    $value =~ s/\n/ /g;
    $value =~ s/[^\x20-\x7e]/?/g;
    return "\"$value\"";
}

sub check {
    my $package = defined $given_package || $address ne '' ? checked_package() : undef;
    my ($drive, $why) = find_kindle();
    my @facts = (package => defined $package ? 'ok' : 'none', kindle => $drive ? 'connected' : $why);
    my @next;
    if (!$drive) {
        @next = $why eq 'no access' ? ('allow access', $access_text)
            : $why eq 'several' ? ('connect one', 'Leave only one Kindle connected.')
            : ('connect', 'Connect the Kindle with its cable.');
    } else {
        my $seen = look($drive, $package);
        my $sign_in = $seen->{asks} ? 'asked for' : $seen->{signed} ? 'waiting for the kindle' : 'unknown';
        push @facts, model => $seen->{model}, firmware => $seen->{firmware} // 'unknown',
            model_tried => \($seen->{model} eq 'paperwhite 11' ? 'true' : 'false'),
            firmware_tried => \(($seen->{firmware} // '') eq $tried_firmware ? 'true' : 'false'),
            jailbreak => $seen->{jailbreak} ? 'signs found' : 'no signs found',
            free_mb => \int($seen->{free} / 1024), missing_mb => \mb($seen->{missing}),
            spindle => $seen->{spindle}, key => $seen->{key}, sign_in => $sign_in, usb_c => $seen->{usb_c},
            wifi_updates => $seen->{updates};
        @next = $seen->{model} eq 'other' ? ('stop', 'Spindle does not support this Kindle model.')
            : !$seen->{jailbreak} && $seen->{key} ne 'used' ? ('jailbreak', $jailbreak_text)
            : $seen->{missing} ? ('free space', space_text($seen))
            : $seen->{spindle} ne 'installed' || $seen->{key} eq 'missing' ? ('install', 'Run the installer in a Terminal.')
            : $seen->{asks} ? ('sign in', 'Run the installer in a Terminal to sign in to Spotify.')
            : ('open', 'Eject the Kindle and tap Spindle in its library.');
    }
    push @facts, next => $next[0], say => $next[1];
    my @pairs;
    while (my ($name, $value) = splice @facts, 0, 2) {
        push @pairs, json($name) . ': ' . json($value);
    }
    print '{', join(', ', @pairs), "}\n";
}

# ---------------------------------------------------------------- Spotify

sub random_text {
    open(my $in, '<:raw', '/dev/urandom') or leave('This computer has no random numbers.', 1);
    read($in, my $bytes, 32) == 32 or leave('This computer has no random numbers.', 1);
    return base64url($bytes);
}

sub base64url {
    my $text = substr(pack('u', $_[0]), 1);
    chomp $text;
    $text =~ tr{` -_}{AA-Za-z0-9\-_};
    return substr($text, 0, int((length($_[0]) * 8 + 5) / 6));
}

sub escaped {
    my ($text) = @_;
    $text =~ s/([^\w.~-])/sprintf '%%%02X', ord $1/ge;
    return $text;
}

# The verifier goes through a pipe, because other users of this computer can see arguments.
sub challenge {
    my ($verifier) = @_;
    my $tool = -x '/usr/bin/sha256sum' ? 'sha256sum' : 'shasum -a 256';
    pipe(my $read, my $write) or leave("$!", 1);
    my $child = open(my $out, '-|') // leave("$!", 1);
    if (!$child) {
        close $write;
        open(STDIN, '<&', $read);
        exec $tool or POSIX::_exit(1);
    }
    close $read;
    print $write $verifier;
    close $write;
    my ($hex) = (<$out> // '') =~ /^([0-9a-f]{64})/ or leave('This computer has no SHA-256 program.', 1);
    return base64url(pack 'H*', $hex);
}

# A visitor and the first line of its request, or nothing after a second. Reads from all visitors
# at once, because browsers also open connections that stay silent. `$other` is returned as it is.
sub request {
    my ($listener, $other) = @_;
    my $ready = '';
    vec($ready, fileno $_, 1) = 1 for $listener, $other // (), map { $_->[0] } @visitors;
    return if select($ready, undef, undef, 1) < 1;
    return $other if defined $other && vec($ready, fileno $other, 1);
    for my $at (grep { vec($ready, fileno $visitors[$_][0], 1) } 0 .. $#visitors) {
        my $visitor = $visitors[$at];
        my $more = sysread($visitor->[0], $visitor->[1], 1024, length $visitor->[1]);
        next if $more && $visitor->[1] !~ /\r\n\r\n/ && length $visitor->[1] < 8192;
        splice @visitors, $at, 1;
        return ($visitor->[0], $visitor->[1] =~ /^(.*?)\r\n/ ? $1 : '');
    }
    if (vec($ready, fileno $listener, 1) && (my $visitor = $listener->accept)) {
        shift @visitors if @visitors >= 50;
        push @visitors, [$visitor, ''];
    }
    return;
}

# What Spotify sent back: a code, or undef if the owner refused. Empty for any other visitor.
sub answer {
    my ($query) = $_[0] =~ m{^GET /callback\?(\S*)} or return;
    my %value;
    for (split /&/, $query) {
        my ($name, $value) = split /=/, $_, 2;
        next if !defined $value || exists $value{$name};
        $value =~ s/%([0-9A-Fa-f]{2})/chr hex $1/ge;
        $value{$name} = $value;
    }
    return if ($value{state} // '') ne $state;
    my $code = $value{code} // '';
    return $code =~ /^[\x21-\x7e]{1,2048}\z/ ? $code : undef;
}

sub reply {
    my ($visitor, $status, $text) = @_;
    my $page = "<!doctype html><meta charset=utf-8><title>Spindle</title>"
        . "<body style=\"font:1.5em serif;margin:3em\">$text";
    print $visitor "HTTP/1.1 $status\r\nContent-Type: text/html; charset=utf-8\r\n"
        . "Content-Length: " . length($page) . "\r\nConnection: close\r\n\r\n$page";
    close $visitor;
}

# Waits for Spotify's answer or for something typed. Returns the code, or undef and what was typed.
sub wait_for_code {
    my ($link) = @_;
    ($state) = $link =~ /&state=([\w-]+)/;
    my $listener = IO::Socket::INET->new(
        LocalAddr => '127.0.0.1', LocalPort => $port, Listen => 5, ReuseAddr => 1,
    );
    if (!$listener) {
        print "\nAnother program on this computer uses port $port. If another sign-in window is open, close it.\n";
        return (undef, ask('Press Return to try again, or type s and Return to sign in later.'));
    }
    open_page($link);
    my $end = time + 10 * 60;
    @visitors = ();
    while (time < $end) {
        my ($visitor, $request) = request($listener, $terminal) or next;
        return (undef, typed()) if $visitor == $terminal;
        my @answer = answer($request);
        if (!@answer) {
            reply($visitor, '404 Not Found', 'Nothing here.');
        } elsif (defined $answer[0]) {
            reply($visitor, '200 OK', 'Thank you. Go back to the Terminal window.');
            return $answer[0];
        } else {
            reply($visitor, '200 OK', 'You are not signed in. Go back to the Terminal window.');
            return (undef, ask('You are not signed in. Press Return to try again, or type s and Return to sign in later.'));
        }
    }
    print "\nNothing came back from Spotify in ten minutes.\n";
    return (undef, 's');
}

# The link Spindle has made on the Kindle and its Client ID. Anything could have written that file,
# so the link must ask for exactly what Spindle needs.
sub kindles_link {
    my ($drive) = @_;
    my ($link, $query) = (content("$drive/spindle/Sign in to Spotify.command") // '')
        =~ m{^my \$link = '(https://accounts\.spotify\.com/authorize\?([\w%&=.~-]+))';$}m or return;
    my %given;
    for (split /&/, $query, -1) {
        my ($name, $value) = /^(\w+)=([\w%.~-]+)\z/ or return;
        return if exists $given{$name};
        $given{$name} = $value;
    }
    my %wanted = (response_type => 'code', code_challenge_method => 'S256',
        scope => escaped($scopes), redirect_uri => escaped($redirect));
    return if grep { ($given{$_} // '') ne $wanted{$_} } keys %wanted;
    return if ($given{client_id} // '') !~ /^[\w-]{8,64}\z/ || ($given{state} // '') !~ /^[\w-]{8,128}\z/
        || ($given{code_challenge} // '') !~ /^[\w-]{43}\z/ || keys %given != 7;
    return ($link, $given{client_id});
}

# Signs in with the Kindle's own link if it has made one: then its secret never leaves it. That link
# is for the Spotify app Spindle knows, so the owner can enter another one instead.
sub sign_in {
    my ($seen, $mine) = @_;
    my $folder = "$seen->{drive}/spindle";
    my ($asked, $client) = $mine->{another_app} ? () : kindles_link($seen->{drive});
    if (!$mine->{code} || time - $mine->{code_at} > $code_lasts) {
        delete $mine->{code};
        return if $mine->{later} || !(defined $asked || $mine->{client});
        $client //= $mine->{client};
        print "\nNow sign in to Spotify in your browser and press Agree, so your library shows up on the\n",
            "Kindle. Your password goes to Spotify only. The app's Client ID is $client.\n",
            defined $asked ? "It comes from the Kindle's drive. Go on only if it is your own app's.\n" : '', "\n",
            "  Page closed?                      Press Return here to open it again.\n",
            "  \"Invalid client\", or not yours?   Type c and Return to enter the Client ID again.\n",
            "  Redirect address is wrong?        Add $redirect to your app at\n",
            "                                    developer.spotify.com/dashboard\n",
            "  Sign in later, or not at all?     Type s and Return. Music you choose on your phone plays anyway.\n";
        while (!$mine->{code}) {
            my ($link, $verifier) = $asked;
            if (!defined $link) {
                ($verifier, my $random) = (random_text(), random_text());
                $link = 'https://accounts.spotify.com/authorize?response_type=code&client_id='
                    . escaped($mine->{client}) . '&scope=' . escaped($scopes) . '&redirect_uri=' . escaped($redirect)
                    . "&state=$random&code_challenge_method=S256&code_challenge=" . challenge($verifier);
            }
            my ($code, $typed) = wait_for_code($link);
            if (defined $code) {
                @$mine{qw(code code_at verifier)} = ($code, time, $verifier);
            } elsif ($typed =~ /^s/i) {
                $mine->{later} = 1;
                return;
            } elsif ($typed =~ /^c/i) {
                undef $asked;
                $mine->{another_app} = 1;
                delete $mine->{client};
                ask_client($mine);
                write_setup($folder, $mine) if defined $mine->{key};
            }
        }
    }
    same_kindle($mine);
    if (defined $mine->{verifier}) {
        put("$folder/sign-in.txt", "client_id = $mine->{client}\ncode = $mine->{code}\nverifier = $mine->{verifier}\n");
    } else {
        put("$folder/sign-in-code.txt", "$mine->{code}\n");
    }
    $mine->{signed} = 1;
}

sub ask_key {
    my ($mine, $kept) = @_;
    print "\nSpotify's own player runs on the Kindle and needs a key. In the page that opens, sign in to\n",
        "Spotify, read and accept the terms if you agree, and create a key. Copy it, then paste it here.\n",
        "It stays invisible.\n" if !defined $kept;
    print "\nThe Kindle still has the key from last time. If Spindle said that the key was not accepted,\n",
        "make a new one at $key_page and paste it.\n",
        "Otherwise just press Return.\n" if defined $kept;
    open_page($key_page) if !defined $kept;
    while (!defined $mine->{key}) {
        my $key = hidden('Key:');
        if ($key eq '' && defined $kept) {
            $mine->{key} = $kept;
        } elsif ($key =~ /^[\x21-\x7e]{16,4096}$/ && $key !~ /^(https?:|ssh|curl|perl)/) {
            $mine->{key} = $key;
        } else {
            print "That does not look like the key. Copy it on Spotify's page and paste it again.\n";
        }
    }
}

sub ask_client {
    my ($mine) = @_;
    print "\nSpindle needs the Client ID of the Spotify app you made for it, not of another one. In the page\n",
        "that opens, choose your app. The Client ID is under Basic Information. If you have deleted the app,\n",
        "create a new one there with the Redirect URI $redirect.\n" if $mine->{choice} ne 'install';
    print "\nSpindle also needs a Spotify app of your own. In the page that opens, fill in:\n\n",
        "  App name        Spindle\n",
        "  Description     A music player for my Kindle\n",
        "  Redirect URI    $redirect   (then press Add)\n\n",
        "Accept the terms if you agree, save, and copy the Client ID.\n" if $mine->{choice} eq 'install';
    open_page($mine->{choice} eq 'install' ? $app_page : $apps_page);
    while (!defined $mine->{client}) {
        my $client = ask('Client ID:');
        if ($client =~ /^[\w-]{8,64}$/ && $client ne ($mine->{key} // '')) {
            $mine->{client} = $client;
        } else {
            print "That does not look like a Client ID. It is on your app's page, under Basic Information.\n";
        }
    }
}

sub write_setup {
    my ($folder, $mine) = @_;
    same_kindle($mine);
    my $client = defined $mine->{client} ? "client_id = $mine->{client}\n" : '';
    put("$folder/setup.txt", "soloist_key = $mine->{key}\n$client");
}

# ---------------------------------------------------------------- installing

sub wait_for_kindle {
    my $told = '';
    while (1) {
        my ($drive, $why) = find_kindle();
        return $drive if $drive;
        leave($access_text, 1) if $why eq 'no access';
        my $text = $why eq 'several' ? 'More than one Kindle is connected. Leave only one.'
            : 'Connect your Kindle with its cable and wake it up.';
        print "\n$text\n" if $told ne $text;
        $told = $text;
        sleep 1;
    }
}

# On a Kindle that has Spindle. An install that was interrupted goes on without this.
sub choose {
    my ($seen, $mine) = @_;
    my $usb_c = $seen->{usb_c} eq 'on' ? 'Turn off USB-C headphones'
        : $seen->{usb_c} eq 'off' ? 'Turn on USB-C headphones (experimental)'
        : "USB-C headphones (only possible on a Paperwhite 11 with software $tried_firmware)";
    print "\n", $seen->{spindle} eq 'installed' ? 'Spindle is already on it and complete.'
        : $seen->{spindle} eq 'incomplete' ? 'The copy of Spindle on it is incomplete.'
        : 'Another version of Spindle is on it.', "\n\n",
        '  1  Update or repair Spindle', $seen->{asks} ? ', and sign in' : '', "\n",
        "  2  Sign in to Spotify again\n",
        "  3  $usb_c\n",
        "  4  Enter a new key for Spotify's player\n",
        '  5  Turn ', $seen->{updates} eq 'on' ? 'off' : 'on', " updates over Wi-Fi\n",
        "  6  Remove Spindle\n";
    while (!defined $mine->{choice}) {
        my $typed = ask('Type a number and press Return. Return alone is 1:');
        if ($typed eq '' || $typed eq '1') {
            $mine->{choice} = 'update';
        } elsif ($typed eq '2') {
            $mine->{choice} = 'sign in';
        } elsif ($typed eq '3' && $seen->{usb_c} ne 'not possible') {
            $mine->{usb_c} = 'off';
            ask_usb_c($mine) if $seen->{usb_c} eq 'off';
            $mine->{choice} = 'update' if $mine->{usb_c} ne $seen->{usb_c};
        } elsif ($typed eq '4') {
            $mine->{choice} = 'new key';
        } elsif ($typed eq '5') {
            $mine->{updates} = 'off';
            ask_updates($mine) if $seen->{updates} eq 'off';
            $mine->{choice} = 'update' if $mine->{updates} ne $seen->{updates};
        } elsif ($typed eq '6') {
            $mine->{choice} = 'remove';
        }
    }
}

sub approve {
    my ($seen, $mine) = @_;
    return if $mine->{approved};
    my $firmware = $seen->{firmware} // 'unknown';
    print "\nFound a Kindle, software $firmware, with ", int($seen->{free} / 1024), " MB free.\n";
    print "Spindle has only been tried with $tried_firmware on the Paperwhite 11.\n" if $firmware ne $tried_firmware;
    if ($seen->{model} eq 'other') {
        leave('Spindle does not support this Kindle model. Nothing was changed.', 1);
    }
    if ($seen->{key} eq 'used') {
        choose($seen, $mine);
        return if $mine->{choice} eq 'remove';
    } else {
        $mine->{choice} = 'install';
        $seen->{model} ne 'unknown'
            or agreed('Is it a Paperwhite of the 11th generation, from 2021, with a 6.8 inch screen?')
            or leave('Spindle was made for that model only. Nothing was changed.', 1);
        if ($seen->{untried}) {
            print "\nThis is a \u$seen->{model}. Nobody has tried Spindle on one yet. It may not open or play.\n";
            agreed('Install it anyway?') or leave('Nothing was changed.', 1);
        }
        print "\n$jailbreak_text\n" if !$seen->{jailbreak};
        $seen->{jailbreak} or agreed('Is this Kindle already jailbroken?') or leave('Nothing was changed.', 1);
    }
    while ($seen->{missing}) {
        print "\n", space_text($seen), "\n";
        ask('Press Return to check again, or Control-C to stop.');
        leave('The Kindle was disconnected. Nothing was changed.', 1) if !present($seen->{drive});
        $seen = look($seen->{drive}, $mine->{package}, $mine->{took_key});
    }
    if ($mine->{choice} eq 'install') {
        print "\nThis copies Spindle to the Kindle: the folder spindle and documents/Spindle.sh. Your books are not\n",
            "touched, and this installer can remove Spindle again.\n";
        ask_usb_c($mine) if $seen->{usb_c} eq 'off';
        ask_updates($mine) if $seen->{updates} eq 'off';
        ask('Press Return to go on, or Control-C to stop.');
    }
    $mine->{approved} = 1;
}

sub ask_usb_c {
    my ($mine) = @_;
    print "\nUSB-C headphones are an experiment. The Kindle has no support for them, so Spindle loads an add-on\n",
        "into its memory while it is open. No system file is changed. It was tried on one Paperwhite of the\n",
        "11th generation with $tried_firmware, for a few seconds. Bluetooth works without it.\n";
    $mine->{usb_c} = agreed('Turn on USB-C headphones?') ? 'on' : 'off';
}

sub set_usb_c {
    my ($drive, $mine) = @_;
    my $file = "$drive/spindle/usb-c.txt";
    return erase($file) if $mine->{usb_c} ne 'on';
    put($file, "USB-C headphones are turned on. To turn them off, delete this file or run the installer again.\n");
}

sub ask_updates {
    my ($mine) = @_;
    print "\nSpindle can also update over Wi-Fi, when you tap Update Spindle in its library. The recommended setup\n",
        "is without: then Spindle never replaces itself, and you update with this installer and the cable.\n";
    $mine->{updates} = agreed('Turn on updates over Wi-Fi? Return means no.') ? 'on' : 'off';
}

sub set_updates {
    my ($drive, $mine) = @_;
    my $file = "$drive/spindle/wifi-updates.txt";
    return erase($file) if $mine->{updates} ne 'on';
    put($file, "Updates over Wi-Fi are turned on. To turn them off, delete this file or run the installer again.\n");
}

sub copy_package {
    my ($seen, $package) = @_;
    my @changed = changed_files($seen->{drive}, $package);
    print "\nCopying Spindle...\n" if @changed;
    # The list of checksums comes after the files it lists, and what is tapped comes last.
    my $order = sub { $_[0] =~ /Spindle\.sh$/ ? 2 : $_[0] =~ /SHA256SUMS$/ ? 1 : 0 };
    for (sort { $order->($a) <=> $order->($b) } @changed) {
        put("$seen->{drive}/$_", content("$package/$_"));
    }
    whole("$seen->{drive}/spindle/package") && !changed_files($seen->{drive}, $package)
        or die "The copy on the Kindle is not complete.\n";
}

sub eject {
    my ($drive) = @_;
    system('sync');
    die "The Kindle was disconnected too early.\n" if !present($drive);
    for (1 .. 5) {
        if ($mac) {
            system('sh', '-c', 'diskutil eject "$1" > /dev/null 2>&1', 'sh', $drive);
        } else {
            system('sh', '-c', 'gio mount -e "$1" > /dev/null 2>&1', 'sh', $drive);
        }
        return if !present($drive);
        sleep 1;
    }
    print "\nEject the Kindle yourself now, as you eject any drive.\n";
    sleep 1 while present($drive);
}

sub install_on {
    my ($drive, $mine) = @_;
    same_kindle($mine);
    my $seen = look($drive, $mine->{package}, $mine->{took_key});
    if ($seen->{key} eq 'unclear') {
        $mine->{took_key} = agreed('Spindle is already on this Kindle. Has it played music there before?') ? 1 : 0;
        $seen = look($drive, $mine->{package}, $mine->{took_key});
    }
    approve($seen, $mine);
    return remove_from($drive, $mine) if $mine->{choice} eq 'remove';
    same_kindle($mine);
    erase("$drive/spindle/$_.new") for 'setup.txt', 'sign-in.txt', 'sign-in-code.txt';
    if ($seen->{key} eq 'used' && $mine->{choice} ne 'new key') {
        erase("$drive/spindle/setup.txt");
        ask_client($mine) if $mine->{choice} eq 'sign in' && !defined $mine->{client} && !kindles_link($drive);
    } else {
        ask_key($mine, $seen->{entered}{soloist_key}) if !defined $mine->{key};
        # Spindle knows its app already, and keeps it.
        if ($mine->{choice} ne 'new key') {
            $mine->{client} //= $seen->{entered}{client_id};
            ask_client($mine) if !defined $mine->{client};
        }
        write_setup("$drive/spindle", $mine);
    }
    same_kindle($mine);
    copy_package($seen, $mine->{package});
    set_usb_c($drive, $mine) if defined $mine->{usb_c};
    set_updates($drive, $mine) if defined $mine->{updates};
    sign_in($seen, $mine);
    eject($drive);
}

sub remove_from {
    my ($drive, $mine) = @_;
    my $folder = "$drive/spindle";
    same_kindle($mine);
    $mine->{script} //= content("$folder/Uninstall Spindle.sh")
        // content(($mine->{package} // checked_package()) . '/spindle/Uninstall Spindle.sh');
    if (!$mine->{agreed}) {
        agreed("This removes Spindle, Spotify's player and your sign-in from the Kindle. Your books stay. Go on?")
            or leave('Nothing was changed.', 1);
        $mine->{agreed} = 1;
    }
    same_kindle($mine);
    put("$drive/documents/Uninstall Spindle.sh", $mine->{script});
    erase("$folder/$_"), erase("$folder/$_.new") for 'setup.txt', 'sign-in.txt', 'sign-in-code.txt';
    eject($drive);
}

# Does everything with a connected Kindle, and goes on where it was when the cable comes out.
sub with_kindle {
    my ($mine, $work) = @_;
    while (1) {
        my $drive = wait_for_kindle();
        return if eval { $work->($drive); 1 };
        my $reason = $@;
        # The drive disappears a moment after the first error.
        sleep 1;
        leave("$reason\nRun the command again to go on.", 1) if present($drive);
        $mine->{away} = 1;
        print "\nThe Kindle was disconnected. Connect it again and this goes on by itself.\n";
    }
}

sub work {
    my %mine = $task eq 'remove' ? (choice => 'remove') : (package => checked_package());
    with_kindle(\%mine, sub { ($mine{choice} // '') eq 'remove' ? remove_from($_[0], \%mine) : install_on($_[0], \%mine) });
    leave("The Kindle is ejected. Unplug it and tap Uninstall Spindle in its library. That removes the\n"
        . 'rest, including the sign-in, which no computer can reach.', 0) if $mine{choice} eq 'remove';
    my @left = ('Unplug the Kindle and tap Spindle in its library'
        . ($mine{signed} ? " now. The sign-in only\n     works for a few minutes." : '.'));
    push @left, "Wait a minute while it downloads Spotify's player.",
        'On your phone, in the same Wi-Fi, start a song in Spotify and choose Spindle as the device.'
        if $mine{choice} eq 'install';
    push @left, 'Plug in your USB-C headphones while Spindle is open. Start with a low volume.'
        if ($mine{usb_c} // '') eq 'on';
    print "\nThe Kindle is ejected. What is left to do:\n\n";
    print "  $_. $left[$_ - 1]\n" for 1 .. @left;
    print "\n";
}

sub main {
    while (defined(my $argument = shift @ARGV)) {
        if ($argument =~ /^--(check|remove)$/ && $task eq 'install') {
            $task = $1;
        } elsif ($argument =~ /^--(package|kindle)$/ && @ARGV) {
            my $folder = shift @ARGV;
            $1 eq 'package' ? $given_package = $folder : ($given_kindle = $folder);
        } else {
            leave('usage: install.pl [--check | --remove] [--package FOLDER] [--kindle FOLDER]', 2);
        }
    }
    require POSIX;
    $| = 1;
    $SIG{PIPE} = 'IGNORE';
    return check() if $task eq 'check';
    $SIG{INT} = $SIG{TERM} = $SIG{HUP} = sub { leave('Stopped. Run the command again to go on.', 130) };
    open_terminal();
    work();
}

main();
