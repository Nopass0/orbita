#!/bin/sh
# PID 1 in the disposable Linux control, with a fresh RAM filesystem.
set -eu
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
mount -t devtmpfs devtmpfs /dev
exec </dev/null >/dev/null 2>&1
chmod 0600 /dev/ttyS0
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mkdir -p /dev/shm /dev/pts /run/user/1000 /run/dbus /run/compositor
mount -t devpts devpts /dev/pts
mount -t tmpfs -o mode=1777,nosuid,nodev tmpfs /dev/shm
mount -t tmpfs -o mode=1777,nosuid,nodev tmpfs /tmp
chmod 0700 /run/user/1000 /run/compositor /home
chown 1000:1000 /run/user/1000 /run/compositor /home
# Optional aggregate counters in this offline RAM guest only. Leave the
# application's sandbox and the host kernel untouched. Never enable a log.
if grep -qwE 'reference_layout=(core|node|bundled|files|files_crashpad)' /proc/cmdline; then
  mkdir -m 0700 /run/core-check
  mount -t tracefs -o nodev,nosuid,noexec,mode=0700 tracefs /run/core-check || true
fi
hostname control
printf '127.0.0.1 localhost control\n' > /etc/hosts
dbus-uuidgen > /etc/machine-id
exec /usr/bin/python3 -IB /guest.py
