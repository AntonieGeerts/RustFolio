# Security policy

## Supported versions

RustFolio is experimental (0.0.x). Security fixes go into the latest release and `main` only.

| Version | Supported |
|---|---|
| 0.0.x (latest) | yes |
| older | no |

## Reporting a vulnerability

Please **do not open a public issue** for security problems. Report them privately through
GitHub's **[private vulnerability reporting](https://github.com/AntonieGeerts/RustFolio/security/advisories/new)**
(Security tab → "Report a vulnerability").

Include what you found, how to reproduce it (requests, configuration, version or commit), and the
impact you expect. You will get an answer within a week. Please give us a reasonable time to fix
the issue before disclosing it; we will credit you in the advisory unless you prefer otherwise.

In scope: the `rustfolio` server and its crates, the container image, and the packaging files in
this repository. Out of scope: WordPress' own JavaScript/CSS in `web/` unless RustFolio's handling
makes a problem exploitable (report WordPress bugs to WordPress), and denial of service by sheer
request volume.

If an issue also affects PHP WordPress (for example a flaw in ported logic), please report it to
WordPress as well: https://hackerone.com/wordpress

## Hardening notes for operators

* Run RustFolio as an unprivileged user (the systemd unit and the container image do) behind a
  TLS-terminating proxy, and list only that proxy in `RUSTFOLIO_TRUSTED_PROXIES`.
* `wp-config.php` is written with mode 0640 and never served; keep it outside the web root
  (`RUSTFOLIO_CONFIG`) if you can.
* The mail log contains password-reset links; it is created with mode 0600 outside the web root.
  Configure SMTP so that mail is delivered instead of logged.
* Keep backups of the database and uploads; RustFolio is young software.
