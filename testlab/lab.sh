#!/usr/bin/env bash
# Disposable MySQL and SSH servers for tests. See docs/testing.md.
set -euo pipefail
cd "$(dirname "$0")"

usage='Usage: testlab/lab.sh <command>

  up                    Start every server and wait until all are ready
  down                  Stop them and remove everything they left
  env                   Print the settings that tests read
  mysql SERVER [SQL]    Run SQL as root on a server such as mysql84
  load-large SERVER     Add 5,000 tables with 100,000 columns
  rotate-host-key       Give `ssh` another host key
  restore-host-key      Give it the first one again
  drop-ssh SERVER       Cut every open SSH connection to ssh, jump or inner
  stop SERVER           Stop a server without warning
  start SERVER          Start it again
  capture-start         Record traffic from `ssh` to the databases
  capture-stop          Stop, and write it to testlab/run/capture.pcap'

# Pinned by digest, so every run uses the same servers.
export MYSQL80='mysql:8.0@sha256:7dcddc01f13bab2f15cde676d44d01f61fc9f99fe7785e86196dfc07d358ae2b'
export MYSQL84='mysql:8.4@sha256:40cbe63f35f4ebcf8261d4bf3eceabce8a7d0043fef38b36315206a0c91a60ea'
export MYSQL97='mysql:9.7@sha256:5f4a2cb7e07ec00c119d129fea05b4f6013017ff1967eec9754c33dbb076be96'
export ALPINE='alpine:3.23@sha256:469c9ea410b9215eaee7976ba6c0639039b444be8e5d638f7abbada189971eb2'
export COMPOSE_PROJECT_NAME=raptor-testlab

compose() { docker compose -f compose.yml "$@"; }

keys() {
    rm -rf run
    mkdir -p run/tls run/ssh
    local out=run/tls
    # Reads the names a certificate is for from its argument.
    certificate() {
        openssl req -newkey rsa:2048 -nodes -keyout "$out/$1.key" -out "$out/$1.csr" \
            -subj "/CN=$1" 2>/dev/null
        printf 'subjectAltName=%s\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n' "$2" >"$out/$1.ext"
        openssl x509 -req -in "$out/$1.csr" -CA "$out/ca.pem" -CAkey "$out/ca.key" -set_serial "$3" \
            -days 7 -sha256 -extfile "$out/$1.ext" -out "$out/$1.pem" 2>/dev/null
    }
    openssl req -x509 -newkey rsa:2048 -nodes -keyout "$out/ca.key" -out "$out/ca.pem" -days 7 \
        -sha256 -subj "/CN=Raptor test lab" 2>/dev/null
    certificate server "DNS:localhost,IP:127.0.0.1,DNS:mysql80,DNS:mysql84,DNS:mysql97,DNS:hidden,DNS:lowercase" 2
    certificate wrong "DNS:somewhere-else.example" 3
    # The servers read them as another user.
    chmod 644 "$out"/*
    for name in host_key host_key_2 client_plain; do
        ssh-keygen -q -t ed25519 -N '' -C lab -f "run/ssh/$name"
    done
    ssh-keygen -q -t ed25519 -N 'lab-key-passphrase' -C lab -f run/ssh/client_locked
    ssh-keygen -q -t rsa -b 3072 -N '' -C lab -f run/ssh/client_rsa
}

port() { compose port "$1" "$2" | sed 's/.*://'; }

write_env() {
    {
        echo "LAB_DIR=$PWD"
        for server in mysql80 mysql84 mysql97 notls wronghost lowercase; do
            echo "LAB_$(echo "$server" | tr '[:lower:]' '[:upper:]')=$(port "$server" 3306)"
        done
        echo "LAB_SSH=$(port ssh 22)"
        echo "LAB_JUMP=$(port jump 22)"
    } >run/env
}

restart_ssh() {
    compose exec -T ssh sh -c "cp /keys/$1 /etc/ssh/lab_host_key && kill -HUP 1"
}

case "${1:-}" in
up)
    docker info >/dev/null 2>&1 || { echo "Docker is not running, and the test lab needs it." >&2; exit 1; }
    if [ -n "$(compose ps -q 2>/dev/null)" ]; then
        echo "A lab is running already. Stop it with: testlab/lab.sh down" >&2
        exit 1
    fi
    keys
    compose up --detach --build --quiet-pull --wait --wait-timeout 180
    write_env
    ;;
down) compose down --volumes --remove-orphans --timeout 1 ;;
env) cat run/env ;;
mysql)
    server=$2
    shift 2
    if [ $# -gt 0 ]; then set -- -e "$1"; fi
    compose exec -T -e MYSQL_PWD=lab-root-password "$server" mysql -uroot "$@"
    ;;
load-large) python3 large.py | "$PWD/lab.sh" mysql "$2" ;;
rotate-host-key) restart_ssh host_key_2 ;;
restore-host-key) restart_ssh host_key ;;
drop-ssh) compose exec -T "$2" sh -c 'pkill -KILL -f "^sshd(-session)?: tester" || true' ;;
stop) compose kill "$2" ;;
start)
    compose up --detach --no-recreate --wait "$2"
    write_env
    ;;
capture-start)
    compose exec -T ssh sh -c 'rm -f /captures/* && (tcpdump -i any -U --immediate-mode -w /captures/c.pcap tcp port 3306 2>/captures/log & ) && until grep -q listening /captures/log; do sleep 0.1; done'
    ;;
capture-stop)
    compose exec -T ssh sh -c 'sleep 0.5; pkill -INT tcpdump; while pgrep tcpdump >/dev/null; do sleep 0.1; done'
    compose cp ssh:/captures/c.pcap run/capture.pcap
    ;;
*)
    echo "$usage"
    [ "${1:-}" = help ] || exit 2
    ;;
esac
