#!/bin/sh
# Embedded in Drops via include_str!. All paths come from the running app.
# Wait for the old process to release its single-instance lock before launch.
set -eu
pid=$1
target=$2
stage=$3
new_id=$4
old_id=$5
stage_id=$6

case "$target" in /*.[aA][pP][pP]) ;; *) exit 1 ;; esac
case "$stage" in "${target%/*}"/.drops-update-*) ;; *) exit 1 ;; esac

identity() { /usr/bin/stat -f '%d:%i' "$1"; }
unchanged() {
    [ "$(identity "$target")" = "$new_id" ] &&
    [ "$(identity "$stage")" = "$stage_id" ] &&
    [ "$(identity ./Drops.app)" = "$old_id" ]
}

cd -P "$stage"
while kill -0 "$pid" 2>/dev/null; do /bin/sleep 0.2; done
unchanged || exit 1
if /usr/bin/open -n "$target"; then
    unchanged || exit 1
    /bin/rm -rf ./Drops.app
else
    # A failed launch (e.g. denied by Gatekeeper) must not strand the user.
    unchanged || exit 1
    /bin/mv -n "$target" ./rejected
    if ! /bin/mv -n ./Drops.app "$target"; then
        /bin/mv -n ./rejected "$target"
        exit 1
    fi
    [ "$(identity "$target")" = "$old_id" ] || exit 1
    /usr/bin/open -n "$target"
    [ "$(identity ./rejected)" = "$new_id" ] || exit 1
    /bin/rm -rf ./rejected
fi
cd /
[ "$(identity "$stage")" = "$stage_id" ] && /bin/rmdir "$stage"
