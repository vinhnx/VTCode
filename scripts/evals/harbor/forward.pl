#!/usr/bin/env perl
# Forward 127.0.0.1:LOCAL_PORT to REMOTE_HOST:REMOTE_PORT inside a benchmark container.
#
# VT Code accepts plain HTTP only for loopback addresses, and Harbor's egress filter checks the Host header against its
# allowlist. So this listens on loopback and rewrites that header. One request per connection, as the meter speaks
# HTTP/1.0. Perl because every Debian-based task image has it.
use strict;
use warnings;
use IO::Select;
use IO::Socket::INET;

my ($local_port, $remote_host, $remote_port) = @ARGV;
$SIG{CHLD} = 'IGNORE';
$SIG{PIPE} = 'IGNORE';
my $server = IO::Socket::INET->new(
    LocalAddr => '127.0.0.1', LocalPort => $local_port, Listen => 16, ReuseAddr => 1,
) or die "listen: $@";

sub write_all {
    my ($socket, $data) = @_;
    while (length $data) {
        my $written = syswrite($socket, $data) or return 0;
        substr($data, 0, $written, '');
    }
    return 1;
}

while (1) {
    my $client = $server->accept or next;
    if (fork) { close $client; next; }
    close $server;
    my $head = '';
    while ($head !~ /\r\n\r\n/) {
        sysread($client, $head, 65536, length $head) or exit;
    }
    $head =~ s/^Host:[^\r\n]*/Host: $remote_host:$remote_port/mi;
    my $remote = IO::Socket::INET->new(PeerAddr => $remote_host, PeerPort => $remote_port) or die "connect: $@";
    write_all($remote, $head) or exit;
    my $select = IO::Select->new($client, $remote);
    while (1) {
        for my $from ($select->can_read) {
            my $to = $from == $client ? $remote : $client;
            sysread($from, my $chunk, 65536) or exit;
            write_all($to, $chunk) or exit;
        }
    }
}
