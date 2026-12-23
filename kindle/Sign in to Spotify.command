#!/usr/bin/perl
# Signs Spindle in to Spotify. Spindle puts this file on your Kindle, and its installer reads the
# link below without running anything here. Prefer that: any computer the Kindle was connected to
# could have changed this file.
#
# On its own it opens Spotify's page in your browser, waits for the answer on this Mac only, and saves a
# one-time code next to this file. The code is useless without a secret that stays on the Kindle.

use strict;
use warnings;
use Cwd 'abs_path';
use File::Basename 'dirname';
use IO::Socket::INET;

my $link = '@LINK@';
my $minutes = 10;
my ($state) = $link =~ /&state=([\w-]+)/ or finish("This file is damaged. Tap Spindle on your Kindle to get a new one.", 1);
my $file = dirname(abs_path($0)) . '/sign-in-code.txt';
my @visitors;
$SIG{PIPE} = 'IGNORE';
$| = 1;

sub finish {
    my ($text, $code) = @_;
    print "\n$text\n\n";
    exit $code;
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

sub save {
    my ($code) = @_;
    open(my $out, '>', $file) or return "$!";
    my $written = print $out "$code\n";
    return '' if close($out) && $written;
    my $reason = "$!";
    unlink $file;
    return $reason;
}

sub reply {
    my ($visitor, $status, $text) = @_;
    my $page = "<!doctype html><meta charset=utf-8><title>Spindle</title>"
        . "<body style=\"font:1.5em serif;margin:3em\">$text";
    print $visitor "HTTP/1.1 $status\r\nContent-Type: text/html; charset=utf-8\r\n"
        . "Content-Length: " . length($page) . "\r\nConnection: close\r\n\r\n$page";
    close $visitor;
}

my $listener = IO::Socket::INET->new(
    LocalAddr => '127.0.0.1', LocalPort => 8898, Listen => 5, ReuseAddr => 1,
) or finish("Another program on this Mac uses port 8898 ($!). If another sign-in window is open, "
    . "close it. Then open this file again.", 1);

print "Spotify's page opens in your browser. Sign in there and press Agree.\n";
print "If Spotify says that the redirect address is wrong, open your app on\n",
    "developer.spotify.com/dashboard and add http://127.0.0.1:8898/callback\n";
system('open', $link) == 0 or print "\nOpen this address in your browser:\n\n$link\n";

my $end = time + $minutes * 60;
while (time < $end) {
    my ($visitor, $request) = request($listener) or next;
    my @answer = answer($request);
    if (!@answer) {
        reply($visitor, '404 Not Found', 'Nothing here.');
        next;
    }
    my $problem = defined $answer[0] ? save($answer[0]) : 'refused';
    my $text = $problem eq '' ? 'Eject your Kindle now. Spindle signs in and shows your library.'
        : $problem eq 'refused' ? 'You are not signed in. To try again, open the file on your Kindle once more.'
        : "The sign-in could not be saved on your Kindle ($problem). Check that it is still connected "
            . 'and not full, then open the file once more.';
    reply($visitor, '200 OK', $text);
    finish($text, $problem eq '' ? 0 : 1);
}
finish("Nothing came back from Spotify in $minutes minutes. Open this file again.", 1);
