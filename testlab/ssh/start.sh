#!/bin/sh
# Copies the keys, so that the owner is right, and serves until stopped.
set -eu
use_key() {
    cp "/keys/$1" /etc/ssh/lab_host_key
    chmod 600 /etc/ssh/lab_host_key
}
use_key "$HOST_KEY"
cat /keys/client_*.pub >/etc/ssh/lab_authorized_keys
exec /usr/sbin/sshd -D -e
