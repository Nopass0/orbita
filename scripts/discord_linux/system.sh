#!/bin/bash
# Run only in the clean build container. The vendor package never enters it.
set -euo pipefail
cd /
export DEBIAN_FRONTEND=noninteractive
apt-get -o Acquire::Retries=2 update
apt-get -o Acquire::Retries=2 install -y --no-install-recommends \
  cpio hostname python3-pil sway grim dbus-daemon dbus-bin \
  fonts-dejavu-core libgtk-3-0t64 libnss3 libasound2t64 libgbm1 libxss1 \
  libcups2t64 libxtst6 libx11-xcb1 libgl1-mesa-dri libdrm2 libxkbcommon0
# The RAM root uses no disk modules or container-specific boot hooks.
kernel=$(apt-cache depends linux-image-amd64 | awk '/Depends: linux-image-[0-9]/ {print $2}')
[[ "$kernel" == linux-image-[0-9]*-amd64 ]]
(
  cd /tmp
  apt-get -o Acquire::Retries=2 download "$kernel"
  dpkg-deb -x linux-image-*.deb kernel
  install -m 0644 kernel/boot/vmlinuz-* /out/kernel
)
mkdir -p /var/cache/fontconfig
install -m 0755 /control/init.sh /init
install -m 0644 /control/guest.py /guest.py
install -m 0644 /control/processes.py /usr/lib/python3/dist-packages/orbita_reference_processes.py
install -m 0644 /control/sway.conf /sway.conf
printf 'orbita:x:1000:1000:Control:/home:/bin/sh\n' >> /etc/passwd
printf 'orbita:x:1000:\n' >> /etc/group
# Keep the runtime only. Never copy container credentials, configuration
# from the network, procfs, logs, a package cache or a preexisting profile.
(
  printf '%s\0' dev proc sys run tmp home var var/cache var/lib var/lib/dbus opt
  find bin sbin lib lib64 usr etc var/cache/fontconfig init guest.py sway.conf \
    \( -path usr/lib/modules -o -path usr/share/doc -o -path usr/share/man \
       -o -path etc/apt -o -path etc/shadow -o -path etc/gshadow \
       -o -path etc/ssl/private -o -path etc/hostname -o -path etc/hosts \
       -o -path etc/resolv.conf -o -path etc/machine-id \) -prune -o -print0
) | cpio --null --quiet -o -H newc --owner=0:0 | gzip -1 > /out/base.gz
chmod 0644 /out/base.gz
