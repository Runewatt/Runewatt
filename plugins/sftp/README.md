# SFTP

Keeps Runewatt's off-site backup copies on a NAS or any machine on your network that runs an
SSH server (OpenSSH 6.5 or later, Dropbear 2020.79 or later). See
[docs/backups.md](../../docs/backups.md).

1. Make an account on the server for the copies (or use your own).
2. Install the plugin and enter the server's address and the account. The first start makes
   a sign-in key and stops with a line like
   `ssh-ed25519 AAAAC3Nza… runewatt`: add it to that account's `~/.ssh/authorized_keys`, then
   restart the plugin. (A password works instead, if the server allows passwords.)
3. Under **Settings → Backups → Copy each backup to**, choose **SFTP (a plugin)**.

Copies go into `runewatt-backups` in the account's home folder unless you choose another
folder. Each is written as `name.part` and renamed when every byte is there.

The server's host key is trusted on the first connection and checked on every one after; to
pin it from the start, enter its fingerprint under **Host key** (`ssh-keygen -lf
/etc/ssh/ssh_host_ed25519_key.pub` on the server). If the key changes, the plugin stops and
says so; enter the new fingerprint under Host key if the change was expected.

What it speaks: curve25519-sha256 key exchange with strict key exchange, `ssh-ed25519` host
keys, `chacha20-poly1305@openssh.com`, SFTP version 3. A server with only RSA or ECDSA host
keys won't do. The address must be on your network (`lan:tcp` grants never reach the
internet). A server elsewhere, a Tailscale address included, works when Runewatt is started
with `--lan-extra-host` naming it.
